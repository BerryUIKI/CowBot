use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};

use async_trait::async_trait;
use chrono::Utc;
use cowbot_agent::AgentInstance;
use cowbot_bus::EventBus;
use cowbot_core::agent::{AgentId, AgentProfile};
use cowbot_core::approval::ApprovalLevel;
use cowbot_core::assignment::{
    Assignment, AssignmentEventKind, AssignmentId, AssignmentOrigin, AssignmentOutcome,
    AssignmentRequester, AssignmentStatus,
};
use cowbot_core::channel::ChannelId;
use cowbot_core::conversation::TurnId;
use cowbot_core::error::{CowError, CowResult};
use cowbot_core::event::{Event, EventPayload};
use cowbot_core::identity::WorkspaceId;
use cowbot_core::run::{Run, RunId, RunStatus, ToolCallRecord};
use cowbot_core::task::{Task, TaskId, TaskSource};
use cowbot_core::tool::{ToolCall, ToolCallRecorder, ToolGate, ToolResult};
use cowbot_core::turn::TurnControl;
use cowbot_core::turn::TurnTarget;
use cowbot_core::usage::{LlmCallRecord, LlmCallUsage, LlmUsageRecorder};
use cowbot_core::worktree::WorktreeStatus;
use cowbot_llm::{ChatMessage, LlmProvider};
use cowbot_store::Store;
use cowbot_tools::ToolRegistry;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::approvals::{ApprovalService, ScopedApprovalGate};
use crate::ask_requester::{AskRequesterTool, ASK_REQUESTER_TOOL_NAME};
use crate::assignments::AssignmentService;
use crate::delegate::{DelegateTool, DELEGATE_TOOL_NAME};
use crate::memory::MemoryService;
use crate::permissions::ModelPermissionEvaluator;
use crate::prompt_snapshots::{seal_with_context, PromptSnapshotService, SnapshotContext};
use crate::remember::{RememberTool, REMEMBER_TOOL_NAME};
use crate::session_decisions::SessionDecisions;
use crate::turns::{ReplyCleanup, TurnCompletion, TurnRunner, TurnSink, TurnSpec};
use crate::worktrees::{
    rooted_worktree_tools, EnableWorktreeTool, WorktreeService, WorktreeStatusTool,
    ENABLE_WORKTREE_TOOL_NAME, WORKTREE_STATUS_TOOL_NAME,
};

/// Instruction prepended to a Plan-mode run. Mutating tools are denied by the
/// approval policy; the agent is asked to finish with the plan itself.
pub(crate) const PLAN_MODE_INSTRUCTION: &str = "You are in Plan mode. Do not change files, run state-changing commands, or call tools that modify the workspace; those calls are denied. Investigate with read-only tools, then answer with a concrete, numbered plan that the user can approve. Your answer is stored with the task as its plan.";

/// A conversation turn whose model request is assembled before the assignment
/// is enqueued. The per-agent context branch receives the assistant and tool
/// messages the agent produces.
#[derive(Clone)]
struct PreparedConversationTurn {
    messages: Vec<ChatMessage>,
    channel_id: ChannelId,
    agent_id: AgentId,
    /// Prompt slots and memory selection behind `messages` (ADR-0037).
    snapshot_context: SnapshotContext,
    /// Write the assistant text into the participant's context branch.
    ///
    /// Channel mention turns do not: their branch is not used by the next
    /// round, so only user-created conversations and task runs record it.
    record_context: bool,
    /// The names a group reply is cleaned against, when cleaning is on.
    cleanup: Option<crate::turns::ReplyCleanup>,
}

/// A conversation turn's prepared model request and recording rules.
#[derive(Clone)]
pub struct ConversationTurnRequest {
    /// The assembled model request.
    pub messages: Vec<ChatMessage>,
    pub channel_id: ChannelId,
    pub agent_id: AgentId,
    /// Prompt slots and memory selection behind `messages` (ADR-0037).
    pub snapshot_context: SnapshotContext,
    /// Append the assistant text to the participant's context branch.
    pub record_context: bool,
    /// The names a group reply is cleaned against, when cleaning is on.
    pub cleanup: Option<ReplyCleanup>,
}

/// Options for one scheduled crew run.
#[derive(Debug, Clone)]
pub struct CrewRunOptions {
    /// Approval policy applied to every root assignment.
    pub approval_level: ApprovalLevel,
    /// Channel the root tasks belong to, when they were created in one.
    pub channel_id: Option<ChannelId>,
    /// Maximum number of assignments that may execute at the same time.
    pub max_concurrency: usize,
    /// Let Auto mode ask the active model for permission decisions.
    pub use_model_permissions: bool,
    /// Capture this task's Plan-mode output as its plan. Crew runs that plan
    /// with one agent set the planning task; pipeline runs leave it unset so
    /// coder and reviewer outputs are not shown as plans.
    pub capture_plan_task: Option<TaskId>,
    /// How long an approval may wait for a person (ADR-0060).
    ///
    /// `None` keeps the service's own five-minute default, which is right for a
    /// desktop where the card is on screen. A deployment that asks over a
    /// messaging app needs longer, and sets it here.
    pub approval_timeout: Option<std::time::Duration>,
}

impl Default for CrewRunOptions {
    fn default() -> Self {
        Self {
            approval_level: ApprovalLevel::Ask,
            channel_id: None,
            max_concurrency: 4,
            use_model_permissions: false,
            capture_plan_task: None,
            approval_timeout: None,
        }
    }
}

/// Reusable execution handles for one registered agent.
#[derive(Clone)]
struct AgentExecution {
    profile: AgentProfile,
    llm: Arc<dyn LlmProvider>,
    tools: ToolRegistry,
    model: String,
}

/// The handles one assignment execution needs beyond its agent.
struct Execution<'a> {
    task: &'a Task,
    context: &'a [String],
    bus: &'a EventBus,
    gate: Arc<dyn ToolGate>,
    recorder: Arc<dyn ToolCallRecorder>,
    usage_recorder: Arc<dyn LlmUsageRecorder>,
    conversation: Option<Vec<ChatMessage>>,
    plan_mode: bool,
    memory: Option<String>,
    /// The turn's cancellation scope; a stopped turn aborts the model request
    /// and keeps the partial text (ADR-0041).
    cancel: cowbot_core::cancel::CancelSignal,
    /// The turn the agent reports deltas and tool progress to.
    observer: Option<Arc<dyn cowbot_agent::TurnObserver>>,
}

/// What one agent execution produced, whatever its outcome.
struct ExecutionResult {
    /// The final answer, or the failure that ended the agent loop.
    output: CowResult<String>,
    /// Text the model produced before the loop ended.
    ///
    /// A stopped or failed turn persists this instead of losing what the user
    /// already saw.
    draft: String,
    /// Messages the turn appended to its context branch, when it recorded them.
    recorded: Option<Vec<ChatMessage>>,
}

impl AgentExecution {
    /// Execute one assignment on a fresh agent instance.
    ///
    /// A new instance per call keeps assignment execution independent, which
    /// lets independent roots run concurrently.
    async fn execute(&self, execution: Execution<'_>) -> ExecutionResult {
        let Execution {
            task,
            context,
            bus,
            gate,
            recorder,
            usage_recorder,
            conversation,
            plan_mode,
            memory,
            cancel,
            observer,
        } = execution;
        let mut agent = AgentInstance::new(
            self.profile.clone(),
            self.llm.clone(),
            self.tools.clone(),
            &self.model,
        );
        agent.set_tool_gate(Some(gate));
        agent.set_tool_recorder(Some(recorder));
        agent.set_usage_recorder(Some(usage_recorder));
        agent.set_memory_block(memory);
        agent.set_cancel(cancel);
        agent.set_observer(observer);
        if plan_mode {
            agent.set_mode_instruction(Some(PLAN_MODE_INSTRUCTION.to_string()));
        }

        match conversation {
            Some(messages) => {
                let collector = Arc::new(CollectingConversation::new());
                agent.set_conversation_recorder(Some(collector.clone()));
                let output = agent.execute_messages(task, messages, bus).await;
                ExecutionResult {
                    output,
                    draft: agent.draft().to_string(),
                    recorded: Some(collector.messages()),
                }
            }
            None => {
                let output = agent.execute_task(task, context, bus).await;
                ExecutionResult {
                    output,
                    draft: agent.draft().to_string(),
                    recorded: None,
                }
            }
        }
    }
}

/// Collects the messages an agent appends during a conversation turn.
///
/// The scheduler writes them to the context branch only after the turn
/// succeeds, so a failed turn never leaves an assistant tool call without its
/// tool results in the branch.
struct CollectingConversation {
    messages: StdMutex<Vec<ChatMessage>>,
}

impl CollectingConversation {
    fn new() -> Self {
        Self {
            messages: StdMutex::new(Vec::new()),
        }
    }

    fn messages(&self) -> Vec<ChatMessage> {
        self.messages
            .lock()
            .map(|messages| messages.clone())
            .unwrap_or_default()
    }
}

#[async_trait]
impl cowbot_agent::ConversationRecorder for CollectingConversation {
    async fn record_message(&self, message: &ChatMessage) -> CowResult<()> {
        if let Ok(mut messages) = self.messages.lock() {
            messages.push(message.clone());
        }
        Ok(())
    }
}

/// What one execution of an assignment produced, as far as the run is
/// concerned.
struct ExecutedAssignment {
    /// The task id and its answer, when the assignment settled as completed.
    ///
    /// `None` when the assignment parked: the work is not done, so there is no
    /// result to record against the run yet.
    output: Option<(TaskId, String)>,
    /// Whether the assignment reached a terminal status in this execution.
    ///
    /// A parked assignment is still `waiting` and will settle on a later
    /// execution, so its task is not reported as settled now (ADR-0086).
    settled: bool,
}

/// One finished execution: its root, its task, the execution result, and
/// whether the task settled or the assignment parked.
///
/// A parked assignment returns `Ok(None)` and `false`: its turn ended, but the
/// task is still the children's to complete (ADR-0086).
type SettledRoot = (
    AssignmentId,
    TaskId,
    CowResult<Option<(TaskId, String)>>,
    bool,
);

/// Offer one per-execution tool to the model by adding its name to the copy of
/// the profile the execution runs with.
///
/// Tool definitions are filtered by `profile.tools`, so registering a tool in
/// the registry alone leaves the model unable to call it. The copy is the
/// execution's own: nothing is written back, so the workspace agent keeps the
/// tools the user gave it.
fn offer_tool(profile: &mut AgentProfile, name: &str) {
    if !profile.tools.iter().any(|tool| tool == name) {
        profile.tools.push(name.to_string());
    }
}

/// Dispatches queued and resumed assignments until no work is left.
///
/// The scheduler is the single wake path described by ADR-0006: it picks up
/// queued roots and resumed parents, runs assignments concurrently across
/// roots, and serializes the assignments of one root.
#[derive(Clone)]
pub struct AssignmentScheduler {
    assignments: AssignmentService,
    approvals: ApprovalService,
    workspace_id: WorkspaceId,
    memory: MemoryService,
    executions: HashMap<AgentId, AgentExecution>,
    max_concurrency: usize,
    /// Inject notes and recalled memory into task executions.
    task_memory: bool,
    /// When set, only assignments rooted in a task enqueued here are claimed.
    scope: Option<Arc<StdMutex<HashSet<AssignmentId>>>>,
    /// Ask the active model for Auto-mode permission decisions.
    use_model_permissions: bool,
    /// Human decisions remembered for this process.
    session_decisions: Option<Arc<SessionDecisions>>,
    /// How long an approval waits for a person, when the caller set one.
    approval_timeout: Option<std::time::Duration>,
    /// Model requests prepared for conversation turns, keyed by task id.
    prepared: Arc<StdMutex<HashMap<TaskId, PreparedConversationTurn>>>,
    /// Tasks whose completed Plan-mode output becomes their stored plan.
    plan_tasks: Arc<StdMutex<HashSet<TaskId>>>,
    /// One lifecycle owner for every turn this scheduler runs (ADR-0041).
    turns: Arc<TurnRunner>,
    /// Local worktree engine, when the caller wired one (ADR-0092).
    worktrees: Option<WorktreeService>,
}

enum Claim {
    Run(Assignment),
    Fail(Assignment, String),
}

enum DependencyState {
    Ready,
    Blocked,
    Failed(String),
}

impl AssignmentScheduler {
    pub fn new(
        store: Store,
        bus: EventBus,
        workspace_id: WorkspaceId,
        max_concurrency: usize,
    ) -> Self {
        let assignments = AssignmentService::new(store.clone(), bus.clone());
        let approvals = ApprovalService::new(store, bus.clone(), workspace_id.clone());
        let memory = MemoryService::new(assignments.store().clone(), workspace_id.clone());
        let turns = Arc::new(TurnRunner::new(assignments.store().clone(), bus));
        Self {
            assignments,
            approvals,
            memory,
            workspace_id,
            executions: HashMap::new(),
            max_concurrency,
            task_memory: false,
            scope: None,
            use_model_permissions: false,
            session_decisions: None,
            approval_timeout: None,
            prepared: Arc::new(StdMutex::new(HashMap::new())),
            plan_tasks: Arc::new(StdMutex::new(HashSet::new())),
            turns,
            worktrees: None,
        }
    }

    /// Share the local worktree service, so a turn can record checkpoints and
    /// enable a worktree for its conversation (ADR-0092).
    pub fn with_worktrees(mut self, worktrees: Option<WorktreeService>) -> Self {
        self.worktrees = worktrees;
        self
    }

    /// Enable model-decided Auto mode for assignments run by this scheduler.
    pub fn with_model_permissions(mut self, enabled: bool) -> Self {
        self.use_model_permissions = enabled;
        self
    }

    /// Inject notes and recalled memory into every task execution.
    ///
    /// The block uses the assignee and the task description as the query, and
    /// the task channel scopes the conversation note and its entries.
    /// Conversation turns assemble memory into their own request, so the
    /// schedulers that run them leave this off.
    pub fn with_task_memory(mut self) -> Self {
        self.task_memory = true;
        self
    }

    /// Share the process-lifetime session approval decisions.
    pub fn with_session_decisions(mut self, decisions: Option<Arc<SessionDecisions>>) -> Self {
        self.session_decisions = decisions;
        self
    }

    /// Set how long an approval waits for a person before it expires.
    pub fn with_approval_timeout(mut self, timeout: Option<std::time::Duration>) -> Self {
        self.approval_timeout = timeout;
        self
    }

    /// Limit this scheduler to the roots enqueued through it.
    ///
    /// Without a scope, [`Self::run_until_idle`] drains every queued assignment
    /// in the database, which lets two schedulers started from different
    /// callers race for the same work. A scoped scheduler only claims roots it
    /// enqueued, so independent background runs (such as channel turns) stay
    /// separate from each other and from visible crew runs.
    pub fn with_scope(mut self) -> Self {
        self.scope = Some(Arc::new(StdMutex::new(HashSet::new())));
        self
    }

    /// Stop a running turn.
    ///
    /// Idempotent: an unknown or already finished turn reports `false` and does
    /// nothing. The runner aborts the upstream request and stores the partial
    /// text with the stopped marker (ADR-0041).
    pub fn cancel_turn(&self, turn: &TurnId) -> bool {
        self.turns.cancel(turn)
    }

    /// The runner this scheduler publishes turn events through.
    ///
    /// Sharing it with the caller lets a service cancel any turn it spawned,
    /// wherever that turn is running.
    pub fn turns(&self) -> Arc<TurnRunner> {
        Arc::clone(&self.turns)
    }

    /// Run with a shared turn registry instead of a private one.
    ///
    /// Services that spawn several schedulers pass the registry here so one
    /// `cancel_turn` reaches every turn.
    pub fn with_turns(mut self, turns: Arc<TurnRunner>) -> Self {
        self.turns = turns;
        self
    }

    fn tracks(&self, root_id: &AssignmentId) -> bool {
        match &self.scope {
            None => true,
            Some(scope) => scope
                .lock()
                .map(|scope| scope.contains(root_id))
                .unwrap_or(false),
        }
    }

    pub fn register_agent(
        &mut self,
        profile: AgentProfile,
        llm: Arc<dyn LlmProvider>,
        tools: ToolRegistry,
        model: impl Into<String>,
    ) {
        self.executions.insert(
            profile.id.clone(),
            AgentExecution {
                profile,
                llm,
                tools,
                model: model.into(),
            },
        );
    }

    /// Register the agent held by a crew instance.
    pub fn register_instance(&mut self, agent: &AgentInstance) {
        self.register_agent(
            agent.profile.clone(),
            agent.llm.clone(),
            agent.tools.clone(),
            agent.model.clone(),
        );
    }

    /// Persist the task when needed and enqueue its root assignment.
    pub async fn enqueue(
        &self,
        task: &Task,
        requester: AssignmentRequester,
        origin: AssignmentOrigin,
        options: &CrewRunOptions,
    ) -> CowResult<Assignment> {
        if options.capture_plan_task.as_ref() == Some(&task.id) {
            if let Ok(mut plan_tasks) = self.plan_tasks.lock() {
                plan_tasks.insert(task.id.clone());
            }
        }
        let assignment = self
            .enqueue_untracked(task, requester, origin, options)
            .await?;
        if let Some(scope) = &self.scope {
            if let Ok(mut scope) = scope.lock() {
                scope.insert(assignment.root_id.clone());
            }
        }
        Ok(assignment)
    }

    /// Enqueue a conversation turn that runs against a caller-assembled request.
    ///
    /// The assistant and tool messages produced by the turn are appended to the
    /// conversation's context branch when the assignment completes, unless the
    /// caller asked for a channel mention turn that keeps its history in the
    /// message timeline.
    pub async fn enqueue_conversation_turn(
        &self,
        task: &Task,
        turn: ConversationTurnRequest,
        requester: AssignmentRequester,
        origin: AssignmentOrigin,
        options: &CrewRunOptions,
    ) -> CowResult<Assignment> {
        let ConversationTurnRequest {
            messages,
            channel_id,
            agent_id,
            snapshot_context,
            record_context,
            cleanup,
        } = turn;
        if let Ok(mut prepared) = self.prepared.lock() {
            prepared.insert(
                task.id.clone(),
                PreparedConversationTurn {
                    messages,
                    channel_id,
                    agent_id,
                    snapshot_context,
                    record_context,
                    cleanup,
                },
            );
        }

        match self.enqueue(task, requester, origin, options).await {
            Ok(assignment) => Ok(assignment),
            Err(error) => {
                if let Ok(mut prepared) = self.prepared.lock() {
                    prepared.remove(&task.id);
                }
                Err(error)
            }
        }
    }

    async fn enqueue_untracked(
        &self,
        task: &Task,
        requester: AssignmentRequester,
        origin: AssignmentOrigin,
        options: &CrewRunOptions,
    ) -> CowResult<Assignment> {
        let assignee = task
            .assigned_agent
            .clone()
            .ok_or_else(|| CowError::Task(format!("task '{}' has no assigned agent", task.id)))?;

        let existing = self
            .assignments
            .store()
            .list_assignments_for_task(&task.id)
            .await?
            .into_iter()
            .find(|assignment| assignment.parent_id.is_none() && !assignment.is_terminal());
        if let Some(existing) = existing {
            return Ok(existing);
        }

        if self.assignments.store().get_task(&task.id).await?.is_none() {
            self.assignments
                .store()
                .create_task(&self.workspace_id, options.channel_id.as_ref(), task)
                .await?;
        }

        self.assignments
            .enqueue_root(task, origin, requester, assignee, options.approval_level)
            .await
    }

    /// Dispatch assignments until no queued or resumed work remains.
    pub async fn run_until_idle(&self) -> CowResult<HashMap<TaskId, String>> {
        self.run_until_idle_inner(None).await
    }

    /// Dispatch until idle, reporting each settled task as it settles.
    ///
    /// [`Self::run_until_idle`] waits for every root before returning. This
    /// variant sends each task id to `settled` once its assignment is terminal
    /// (completed or failed), so a caller can post replies while slower
    /// participants are still running. The returned map and error behavior are
    /// unchanged.
    pub async fn run_until_idle_observed(
        &self,
        settled: tokio::sync::mpsc::UnboundedSender<TaskId>,
    ) -> CowResult<HashMap<TaskId, String>> {
        self.run_until_idle_inner(Some(settled)).await
    }

    async fn run_until_idle_inner(
        &self,
        settled: Option<tokio::sync::mpsc::UnboundedSender<TaskId>>,
    ) -> CowResult<HashMap<TaskId, String>> {
        let semaphore = Arc::new(Semaphore::new(self.max_concurrency.max(1)));
        let mut running: JoinSet<SettledRoot> = JoinSet::new();
        let mut active_roots: HashSet<AssignmentId> = HashSet::new();
        let mut completed: HashMap<TaskId, String> = HashMap::new();
        let mut first_error: Option<CowError> = None;

        loop {
            let mut progressed = false;
            for claim in self.claimable(&active_roots).await? {
                match claim {
                    Claim::Run(assignment) => {
                        let Ok(permit) = Arc::clone(&semaphore).try_acquire_owned() else {
                            break;
                        };
                        let root_id = assignment.root_id.clone();
                        let task_id = assignment.task_id.clone();
                        active_roots.insert(root_id.clone());
                        let scheduler = self.clone();
                        running.spawn(async move {
                            let finished = scheduler.execute_assignment(assignment).await;
                            drop(permit);
                            let (result, settled_now) = match finished {
                                Ok(outcome) => (Ok(outcome.output), outcome.settled),
                                Err(error) => (Err(error), true),
                            };
                            (root_id, task_id, result, settled_now)
                        });
                        progressed = true;
                    }
                    Claim::Fail(assignment, reason) => {
                        if first_error.is_none() {
                            first_error = Some(CowError::Task(reason.clone()));
                        }
                        let task_id = assignment.task_id.clone();
                        let attempt = assignment.executions;
                        match self.assignments.fail(&assignment.id, attempt, reason).await {
                            Ok(_) => {
                                progressed = true;
                                if let Some(sender) = &settled {
                                    let _ = sender.send(task_id);
                                }
                            }
                            Err(error) => {
                                if first_error.is_none() {
                                    first_error = Some(error);
                                }
                            }
                        }
                    }
                }
            }

            if running.is_empty() {
                if progressed {
                    // A failure may have woken a parent or failed a
                    // dependency; scan again before declaring the run idle.
                    continue;
                }
                break;
            }

            let Some(joined) = running.join_next().await else {
                break;
            };
            match joined {
                Ok((root_id, task_id, result, settled_now)) => {
                    active_roots.remove(&root_id);
                    match result {
                        Ok(Some((task_id, output))) => {
                            completed.insert(task_id, output);
                        }
                        Ok(None) => {}
                        Err(error) => {
                            if first_error.is_none() {
                                first_error = Some(error);
                            }
                        }
                    }
                    // A parked assignment is not settled: it is waiting for
                    // children that will complete it on a later attempt
                    // (ADR-0086). Reporting it here would tell a reply poster
                    // the task finished while it reads `in_progress`.
                    if settled_now {
                        if let Some(sender) = &settled {
                            let _ = sender.send(task_id);
                        }
                    }
                }
                Err(error) => {
                    return Err(CowError::Task(format!("scheduler task failed: {error}")));
                }
            }
        }

        match first_error {
            Some(error) => Err(error),
            None => Ok(completed),
        }
    }

    async fn claimable(&self, active_roots: &HashSet<AssignmentId>) -> CowResult<Vec<Claim>> {
        let mut claims = Vec::new();
        for status in [AssignmentStatus::Queued, AssignmentStatus::Resume] {
            for assignment in self
                .assignments
                .store()
                .list_assignments_by_status(status)
                .await?
            {
                if active_roots.contains(&assignment.root_id) {
                    continue;
                }
                if !self.tracks(&assignment.root_id) {
                    continue;
                }

                if !self.executions.contains_key(&assignment.assignee) {
                    let reason =
                        format!("no executor registered for agent '{}'", assignment.assignee);
                    claims.push(Claim::Fail(assignment, reason));
                    continue;
                }

                let Some(task) = self
                    .assignments
                    .store()
                    .get_task(&assignment.task_id)
                    .await?
                else {
                    let reason = format!("task '{}' was not found", assignment.task_id);
                    claims.push(Claim::Fail(assignment, reason));
                    continue;
                };

                let dependency = self.dependency_state(&task).await?;
                match dependency {
                    DependencyState::Blocked => continue,
                    DependencyState::Failed(reason) => {
                        claims.push(Claim::Fail(assignment, reason));
                        continue;
                    }
                    DependencyState::Ready => {}
                }

                if status == AssignmentStatus::Resume {
                    let children = self
                        .assignments
                        .store()
                        .list_child_assignments(&assignment.id)
                        .await?;
                    if children.iter().any(|child| !child.is_terminal()) {
                        continue;
                    }
                }

                claims.push(Claim::Run(assignment));
            }
        }
        Ok(claims)
    }

    async fn dependency_state(&self, task: &Task) -> CowResult<DependencyState> {
        for dependency in &task.context_tasks {
            let assignments = self
                .assignments
                .store()
                .list_assignments_for_task(dependency)
                .await?;
            if assignments.is_empty() {
                if self
                    .assignments
                    .store()
                    .get_task(dependency)
                    .await?
                    .is_none()
                {
                    continue;
                }
                return Ok(DependencyState::Blocked);
            }
            if assignments
                .iter()
                .any(|assignment| assignment.status == AssignmentStatus::Completed)
            {
                continue;
            }
            if let Some(settled) = assignments
                .iter()
                .find(|assignment| assignment.is_terminal())
            {
                let reason = match &settled.outcome {
                    Some(AssignmentOutcome::Failed { error }) => {
                        format!("dependency task '{dependency}' failed: {error}")
                    }
                    Some(AssignmentOutcome::Cancelled { reason }) => {
                        format!("dependency task '{dependency}' was cancelled: {reason}")
                    }
                    _ => format!("dependency task '{dependency}' did not complete"),
                };
                return Ok(DependencyState::Failed(reason));
            }
            return Ok(DependencyState::Blocked);
        }
        Ok(DependencyState::Ready)
    }

    async fn execute_assignment(&self, assignment: Assignment) -> CowResult<ExecutedAssignment> {
        let Some(task) = self
            .assignments
            .store()
            .get_task(&assignment.task_id)
            .await?
        else {
            let reason = format!("task '{}' was not found", assignment.task_id);
            self.assignments
                .fail(&assignment.id, assignment.executions, reason.clone())
                .await?;
            return Err(CowError::Task(reason));
        };
        let Some(mut executor) = self.executions.get(&assignment.assignee).cloned() else {
            let reason = format!("no executor registered for agent '{}'", assignment.assignee);
            self.assignments
                .fail(&assignment.id, assignment.executions, reason.clone())
                .await?;
            return Err(CowError::Agent(reason));
        };
        // A conversation turn that runs in a worktree gets its host file and
        // command tools rooted at that checkout. The caller's registry stays
        // the base for the workspace tools and for every other turn (ADR-0092).
        if let Some(record) = self.worktree_record(&task).await? {
            if record.status == WorktreeStatus::Ready && !record.worktree_path.is_empty() {
                executor.tools =
                    rooted_worktree_tools(&executor.tools, Path::new(&record.worktree_path));
            }
        }
        // `remember` is scoped to this assignment: the entry belongs to the
        // calling agent and to the task's channel. Agents that do not list the
        // tool never see it because definitions follow the profile's tools.
        if executor
            .profile
            .tools
            .iter()
            .any(|tool| tool == REMEMBER_TOOL_NAME)
        {
            executor.tools.register(Arc::new(RememberTool::new(
                self.assignments.store().clone(),
                self.workspace_id.clone(),
                assignment.assignee.clone(),
                task.channel_id.clone(),
            )));
        }
        // `delegate` is offered to an agent whose profile allows delegation.
        // `allow_delegation` is the grant: it is the flag the profile editor
        // and every built-in template carry, and the one the capability
        // paragraph describes. Tool definitions follow `profile.tools`, and the
        // tool exists only inside this execution, so no workspace catalogue can
        // list it to be granted; the name is added to this execution's copy of
        // the profile for that reason, which is also what tells the model it
        // has the tool.
        //
        // It is bound to this assignment's id, so the model names an assignee
        // and never its own parent, which is what keeps the depth, ancestor,
        // and budget rails meaningful (ADR-0086).
        if executor.profile.allow_delegation {
            executor.tools.register(Arc::new(DelegateTool::new(
                self.assignments.clone(),
                self.workspace_id.clone(),
                assignment.id.clone(),
                assignment.assignee.clone(),
                assignment.approval_level,
                task.channel_id.clone(),
                task.run_group.clone(),
            )));
            offer_tool(&mut executor.profile, DELEGATE_TOOL_NAME);
        }
        // `ask_requester` is offered whenever the assignment has somebody to
        // ask: it needs no grant, it changes no workspace state, and a
        // coordinator that cannot ask is the assignment that hangs instead
        // (ADR-0086). A `System` requester has no one, so the tool is not
        // offered at all rather than offered and always refused.
        if !matches!(assignment.requester, AssignmentRequester::System) {
            executor.tools.register(Arc::new(AskRequesterTool::new(
                self.assignments.clone(),
                assignment.id.clone(),
                assignment.assignee.clone(),
                assignment.requester.clone(),
            )));
            offer_tool(&mut executor.profile, ASK_REQUESTER_TOOL_NAME);
        }
        // A turn or task that runs in a worktree can record a short status
        // checkpoint for its sidebar card. The tool is bound to the task that
        // owns the record and is offered only while that record exists
        // (ADR-0092); it changes no repository state and no permission mode.
        if let Some((owner, conversation)) = self.worktree_owner(&task).await? {
            if self
                .assignments
                .store()
                .get_worktree(&owner)
                .await?
                .is_some()
            {
                let tool = match conversation.clone() {
                    Some(channel_id) => WorktreeStatusTool::for_conversation(
                        self.assignments.store().clone(),
                        self.assignments.bus().clone(),
                        channel_id,
                        owner,
                    ),
                    None => WorktreeStatusTool::new(
                        self.assignments.store().clone(),
                        self.assignments.bus().clone(),
                        owner,
                    ),
                };
                executor.tools.register(Arc::new(tool));
                offer_tool(&mut executor.profile, WORKTREE_STATUS_TOOL_NAME);
            }
        }
        // A conversation participant whose profile grants `enable_worktree` can
        // turn a worktree on for its own session. The tool changes only the
        // conversation's worktree settings; the permission mode stays the
        // conversation's own choice (ADR-0092). A task with no conversation has
        // nothing to enable. The shared registry entry is a catalogue stub, so
        // this execution registers the conversation-bound one it offers.
        if let (Some(worktrees), Some(channel_id)) = (&self.worktrees, &task.channel_id) {
            let granted = executor
                .profile
                .tools
                .iter()
                .any(|tool| tool == ENABLE_WORKTREE_TOOL_NAME);
            if granted
                && self
                    .assignments
                    .store()
                    .get_channel(channel_id)
                    .await?
                    .is_some_and(|channel| channel.is_conversation())
            {
                executor.tools.register(Arc::new(EnableWorktreeTool::new(
                    worktrees.clone(),
                    Some(channel_id.clone()),
                )));
            }
        }
        let context = self.context_for(&assignment, &task).await?;
        let prepared = self
            .prepared
            .lock()
            .ok()
            .and_then(|mut prepared| prepared.remove(&task.id));

        // Task executions get their own memory block as a system message before
        // the task instructions. Prepared conversation turns already assembled
        // memory into their request, so they are skipped here.
        let memory = if self.task_memory && prepared.is_none() {
            self.memory
                .recall_for_prompt(
                    task.channel_id.as_ref(),
                    &assignment.assignee,
                    &task.description,
                )
                .await
        } else {
            None
        };

        self.assignments.start(&assignment.id).await?;
        // The attempt this execution is, read straight back from `start`. The
        // receipt below carries it so a superseded attempt cannot settle the
        // assignment that replaced it (ADR-0086).
        let attempt = self
            .assignments
            .get(&assignment.id)
            .await?
            .map(|started| started.executions)
            .unwrap_or(assignment.executions + 1);

        let run = Run::new(task.id.clone(), assignment.assignee.clone())
            .with_agent_profile(executor.profile.clone());
        self.assignments.store().create_run(&run).await?;

        let mut approvals = self
            .approvals
            .clone()
            .with_session_decisions(self.session_decisions.clone());
        if let Some(timeout) = self.approval_timeout {
            approvals = approvals.with_timeout(timeout);
        }
        if self.use_model_permissions {
            approvals = approvals.with_evaluator(Some(Arc::new(ModelPermissionEvaluator::new(
                executor.llm.clone(),
                executor.model.clone(),
            ))));
        }
        let gate = Arc::new(ScopedApprovalGate::new(approvals, assignment.id.clone()));
        let recorder = Arc::new(RunToolCallRecorder {
            store: self.assignments.store().clone(),
            run_id: run.id.clone(),
        });
        let capture_prompts = self
            .assignments
            .store()
            .get_prompt_snapshot_settings(&self.workspace_id)
            .await
            .map(|settings| settings.enabled)
            .unwrap_or(false);
        let usage_recorder = Arc::new(RunUsageRecorder {
            store: self.assignments.store().clone(),
            workspace_id: self.workspace_id.clone(),
            run_id: run.id.clone(),
            task_id: task.id.clone(),
            agent_id: assignment.assignee.clone(),
            channel_id: task.channel_id.clone(),
            capture_prompts,
            snapshot_context: prepared
                .as_ref()
                .map(|turn| turn.snapshot_context.clone())
                .unwrap_or_default(),
        });

        let messages = prepared.as_ref().map(|turn| turn.messages.clone());
        let plan_mode = assignment.approval_level == ApprovalLevel::PlanOnly;

        // Every assignment runs inside a turn and the runner owns its
        // lifecycle, so chat, group, and task paths stop and settle the same
        // way (ADR-0041).
        //
        // A channel or direct-chat reply is a `Conversation` turn even though
        // it reuses the task pipeline: the target is what a client places the
        // stream by, and the desktop draws a bubble only for a turn that names
        // the channel it has open. Publishing a task target here sent the
        // deltas into a turn no chat rendered, so the reply arrived in one
        // block when the stored message landed (ADR-0075). The sink stays
        // `Caller` because the assignment service stores the output and
        // `post_outcome` posts it; letting the runner store it too would post
        // the reply twice.
        let (spec, channel_id) = match &prepared {
            Some(turn) => (
                TurnSpec {
                    target: TurnTarget::Conversation {
                        channel_id: turn.channel_id.clone(),
                        agent_id: turn.agent_id.clone(),
                        message_id: String::new(),
                    },
                    agent_ids: vec![assignment.assignee.clone()],
                    sink: TurnSink::Conversation {
                        channel_id: turn.channel_id.clone(),
                        agent_id: turn.agent_id.clone(),
                        agent_name: executor.profile.name.clone(),
                        record_context: turn.record_context,
                        cleanup: turn.cleanup.clone(),
                    },
                },
                Some(turn.channel_id.clone()),
            ),
            None => {
                let target = match (&task.channel_id, task.source) {
                    (Some(channel_id), TaskSource::ChannelTurn) => TurnTarget::Conversation {
                        channel_id: channel_id.clone(),
                        agent_id: assignment.assignee.clone(),
                        message_id: String::new(),
                    },
                    _ => TurnTarget::Task {
                        task_id: task.id.clone(),
                        agent_id: assignment.assignee.clone(),
                        run_id: run.id.clone(),
                    },
                };
                (
                    TurnSpec {
                        target,
                        agent_ids: vec![assignment.assignee.clone()],
                        // The assignment service stores the task output, so the
                        // runner only publishes the terminal event.
                        sink: TurnSink::Caller,
                    },
                    task.channel_id.clone(),
                )
            }
        };
        let turn = self.turns.start(spec, channel_id);
        let turn_id = turn.clone();
        let result = executor
            .execute(Execution {
                task: &task,
                context: &context,
                bus: self.assignments.bus(),
                gate,
                recorder,
                usage_recorder,
                conversation: messages,
                plan_mode,
                memory,
                cancel: self.turns.turn(&turn_id),
                observer: Some(self.turns.observer(&turn_id)),
            })
            .await;

        let ExecutionResult {
            output,
            draft,
            recorded,
        } = result;

        match output {
            Ok(output) => {
                // A parked execution ends its turn but settles nothing: the
                // children will complete it on a later attempt, and reporting
                // the task as settled now would stand its partial text in as
                // the run's result (ADR-0086).
                if self.parked_status(&assignment).await? != AssignmentStatus::Running {
                    self.assignments
                        .store()
                        .update_run_status(&run.id, RunStatus::Completed, Some(Utc::now()))
                        .await?;
                    self.finish_turn(&turn_id, TurnCompletion::done(output.clone()))
                        .await;
                    return Ok(ExecutedAssignment {
                        output: None,
                        settled: false,
                    });
                }
                if let (Some(turn), Some(messages)) = (&prepared, recorded) {
                    if turn.record_context {
                        let entries = context_entries_from_messages(
                            &turn.channel_id,
                            &turn.agent_id,
                            &messages,
                        );
                        if let Err(error) = self
                            .assignments
                            .store()
                            .append_context_entries(&entries)
                            .await
                        {
                            self.assignments
                                .store()
                                .update_run_status(&run.id, RunStatus::Failed, Some(Utc::now()))
                                .await?;
                            self.assignments
                                .fail(&assignment.id, attempt, error.to_string())
                                .await?;
                            self.finish_turn(
                                &turn_id,
                                TurnCompletion::failed(error.to_string(), ""),
                            )
                            .await;
                            return Err(error);
                        }
                    }
                }
                self.assignments
                    .store()
                    .update_run_status(&run.id, RunStatus::Completed, Some(Utc::now()))
                    .await?;
                self.assignments
                    .complete(&assignment.id, attempt, &output)
                    .await?;
                if self
                    .plan_tasks
                    .lock()
                    .map(|tasks| tasks.contains(&task.id))
                    .unwrap_or(false)
                    && assignment.approval_level == ApprovalLevel::PlanOnly
                    && !output.trim().is_empty()
                {
                    self.assignments
                        .store()
                        .set_task_plan(&task.id, &output)
                        .await?;
                    if let Some(updated) = self.assignments.store().get_task(&task.id).await? {
                        self.assignments
                            .bus()
                            .publish(Event::new(EventPayload::TaskUpdated(updated)));
                    }
                }
                self.finish_turn(&turn_id, TurnCompletion::done(output.clone()))
                    .await;
                Ok(ExecutedAssignment {
                    output: Some((task.id.clone(), output)),
                    settled: true,
                })
            }
            Err(error) => {
                // A stopped or failed execution settles nothing when it parked
                // itself: the question it asked, or the child it started, is
                // why it ended, and the wake comes on a later attempt
                // (ADR-0086).
                let parked = self.parked_status(&assignment).await?;
                if parked == AssignmentStatus::NeedsInput {
                    // Parking is not stopping: the run produced its question
                    // and ended normally, so the turn reports what it said.
                    self.assignments
                        .store()
                        .update_run_status(&run.id, RunStatus::Completed, Some(Utc::now()))
                        .await?;
                    self.finish_turn(&turn_id, TurnCompletion::done(draft.trim().to_string()))
                        .await;
                    return Ok(ExecutedAssignment {
                        output: None,
                        settled: false,
                    });
                }
                if parked != AssignmentStatus::Running {
                    self.assignments
                        .store()
                        .update_run_status(&run.id, RunStatus::Cancelled, Some(Utc::now()))
                        .await?;
                    self.finish_turn(&turn_id, TurnCompletion::stopped(draft.trim().to_string()))
                        .await;
                    return Ok(ExecutedAssignment {
                        output: None,
                        settled: false,
                    });
                }
                // A stopped turn keeps the text it produced; a failed turn
                // persists its partial reply too, so a reload shows what the
                // user already saw (ADR-0041).
                let partial = draft.trim().to_string();
                let stopped = matches!(error, CowError::Cancelled);
                let completion = if stopped {
                    TurnCompletion::stopped(partial.clone())
                } else {
                    TurnCompletion::failed(error.to_string(), partial.clone())
                };

                // A stop with text keeps the partial reply as the assignment's
                // cancellation reason, so task history shows what was produced
                // without claiming the work finished: the run, the assignment,
                // and the task all read as cancelled, which is what happened.
                // A stop without text, or a failure, fails it.
                if stopped && !partial.is_empty() {
                    let partial_output = crate::turns::stopped_text(&partial);
                    self.assignments
                        .store()
                        .update_run_status(&run.id, RunStatus::Cancelled, Some(Utc::now()))
                        .await?;
                    self.assignments
                        .cancel(&assignment.id, partial_output)
                        .await?;
                } else {
                    self.assignments
                        .store()
                        .update_run_status(&run.id, RunStatus::Failed, Some(Utc::now()))
                        .await?;
                    let failure = if stopped {
                        "the turn was stopped".to_string()
                    } else {
                        error.to_string()
                    };
                    self.assignments
                        .fail(&assignment.id, attempt, failure)
                        .await?;
                }
                self.finish_turn(&turn_id, completion).await;
                Err(error)
            }
        }
    }

    /// The task whose worktree record this assignment's turn belongs to.
    ///
    /// A conversation turn uses the conversation's shared checkout owner
    /// (ADR-0092); a task run uses its run group, or itself when it is no
    /// group's member.
    async fn worktree_owner(&self, task: &Task) -> CowResult<Option<(TaskId, Option<ChannelId>)>> {
        if let Some(channel_id) = &task.channel_id {
            if let Some(channel) = self.assignments.store().get_channel(channel_id).await? {
                if channel.is_conversation() {
                    let settings = self
                        .assignments
                        .store()
                        .get_conversation_settings(channel_id)
                        .await?;
                    return Ok(settings
                        .filter(|settings| settings.worktree_enabled)
                        .and_then(|settings| settings.worktree_task_id)
                        .map(|owner| (owner, Some(channel_id.clone()))));
                }
            }
        }
        Ok(Some((
            task.run_group.clone().unwrap_or_else(|| task.id.clone()),
            None,
        )))
    }

    /// The worktree record a conversation turn runs in, when one exists.
    async fn worktree_record(
        &self,
        task: &Task,
    ) -> CowResult<Option<cowbot_core::worktree::TaskWorktree>> {
        let Some((owner, _)) = self.worktree_owner(task).await? else {
            return Ok(None);
        };
        self.assignments.store().get_worktree(&owner).await
    }

    /// Park this execution instead of settling it, when the model handed work
    /// off or asked a question.
    ///
    /// Two things park an assignment, and both happen *inside* the agent loop:
    /// a `delegate` call enqueues a child, and an `ask_requester` call sets the
    /// status to `NeedsInput` itself. The loop then keeps going and returns an
    /// answer, which would settle an assignment whose work is not done — a
    /// parent would complete before its child ran, and a questioner would
    /// finish before its question was answered.
    ///
    /// So after the loop, before any settlement, this asks the row what
    /// happened:
    ///
    /// - `NeedsInput` — the question is the reason the turn ended. Left as it
    ///   is; the answer resumes it.
    /// - `Running` with a non-terminal child — the model delegated. Park as
    ///   `Waiting`; `wake_parent` turns the last child's settlement into a
    ///   `Resume` and re-enters this assignment with the children's outputs.
    ///
    /// Returns the status the assignment is in now, or `Running` to settle
    /// normally.
    async fn parked_status(&self, assignment: &Assignment) -> CowResult<AssignmentStatus> {
        let Some(current) = self.assignments.get(&assignment.id).await? else {
            return Ok(AssignmentStatus::Running);
        };
        if current.status == AssignmentStatus::NeedsInput {
            return Ok(AssignmentStatus::NeedsInput);
        }
        if current.status != AssignmentStatus::Running {
            return Ok(current.status);
        }
        let children = self
            .assignments
            .store()
            .list_child_assignments(&assignment.id)
            .await?;
        if children.iter().all(|child| child.is_terminal()) {
            return Ok(AssignmentStatus::Running);
        }
        let parked = self.assignments.mark_waiting(&assignment.id).await?;
        Ok(parked.status)
    }

    /// Publish a turn's terminal event after its reply is stored.
    async fn finish_turn(&self, turn: &TurnId, completion: TurnCompletion) {
        self.turns.finish(turn, completion).await;
    }

    async fn context_for(&self, assignment: &Assignment, task: &Task) -> CowResult<Vec<String>> {
        let mut context = self.task_context_outputs(task).await?;
        if assignment.status == AssignmentStatus::Resume {
            for child in self
                .assignments
                .store()
                .list_child_assignments(&assignment.id)
                .await?
            {
                if let Some(AssignmentOutcome::Completed { output }) = child.outcome {
                    context.push(output);
                }
            }
            // A resume that followed a question carries its answer in the
            // `Resumed` event. This is the only place it reaches the model: an
            // answer is not a message, a memory entry, or a child output
            // (ADR-0086).
            if let Some(answer) = self.answer_for(&assignment.id).await? {
                context.push(format!("Answer to your question:\n{answer}"));
            }
        }
        // An approved plan is the instruction for the follow-up Manual run.
        if assignment.approval_level != ApprovalLevel::PlanOnly && task.plan_approved {
            if let Some(plan) = task.plan.as_deref().filter(|plan| !plan.trim().is_empty()) {
                context.push(format!("Approved plan to implement:\n{plan}"));
            }
        }
        Ok(context)
    }

    /// The answer a `NeedsInput` resume carried, if the last wake was one.
    ///
    /// The event before a `Resumed` says what the assignment was doing: a wake
    /// from `NeedsInput` is an answer, and a wake from `Waiting` is a child
    /// settling. Nothing is added to the stored detail, so the desktop shows
    /// the question and the answer as they were written (ADR-0086).
    async fn answer_for(&self, assignment_id: &AssignmentId) -> CowResult<Option<String>> {
        let events = self.assignments.events(assignment_id).await?;
        let Some(last) = events
            .iter()
            .rposition(|event| event.kind == AssignmentEventKind::Resumed)
        else {
            return Ok(None);
        };
        let asked = events[..last]
            .iter()
            .rev()
            .find(|event| {
                !matches!(
                    event.kind,
                    AssignmentEventKind::Waiting | AssignmentEventKind::Started
                )
            })
            .map(|event| event.kind == AssignmentEventKind::NeedsInput)
            .unwrap_or(false);
        if !asked {
            return Ok(None);
        }
        Ok(events[last]
            .detail
            .as_deref()
            .map(str::trim)
            .filter(|detail| !detail.is_empty())
            .map(str::to_string))
    }

    async fn task_context_outputs(&self, task: &Task) -> CowResult<Vec<String>> {
        let mut outputs = Vec::new();
        for dependency in &task.context_tasks {
            let assignments = self
                .assignments
                .store()
                .list_assignments_for_task(dependency)
                .await?;
            if let Some(completed) = assignments
                .iter()
                .find(|assignment| assignment.status == AssignmentStatus::Completed)
            {
                if let Some(AssignmentOutcome::Completed { output }) = &completed.outcome {
                    outputs.push(output.clone());
                }
            }
        }
        Ok(outputs)
    }
}

/// Persists tool calls under the run that produced them.
struct RunToolCallRecorder {
    store: Store,
    run_id: RunId,
}

#[async_trait]
impl ToolCallRecorder for RunToolCallRecorder {
    async fn record_tool_call(
        &self,
        call: &ToolCall,
        result: &ToolResult,
        approved_by: Option<&str>,
    ) -> CowResult<()> {
        let mut record = ToolCallRecord::new(
            self.run_id.clone(),
            call.name.clone(),
            call.arguments.clone(),
        );
        record.id = call.id.clone();
        record.result = Some(serde_json::to_value(result)?);
        record.approved_by = approved_by.map(str::to_string);
        self.store.record_tool_call(&record).await
    }
}

/// Persists LLM usage under the run that produced it.
struct RunUsageRecorder {
    store: Store,
    workspace_id: WorkspaceId,
    run_id: RunId,
    task_id: TaskId,
    agent_id: AgentId,
    channel_id: Option<ChannelId>,
    /// Whether the workspace stored snapshots when this run started.
    capture_prompts: bool,
    /// Prompt slots and memory selection the turn was assembled from, when the
    /// caller prepared the request.
    snapshot_context: SnapshotContext,
}

#[async_trait]
impl LlmUsageRecorder for RunUsageRecorder {
    fn records_prompts(&self) -> bool {
        self.capture_prompts
    }

    async fn record_llm_call(&self, call: &LlmCallUsage) -> CowResult<()> {
        let mut record = LlmCallRecord::new(call.call_kind, call.model.clone());
        record.run_id = Some(self.run_id.clone());
        record.task_id = Some(self.task_id.clone());
        record.channel_id = self.channel_id.clone();
        record.agent_id = Some(self.agent_id.clone());
        record.usage = call.usage.clone();
        record.raw_usage = call.raw_usage.clone();
        self.store.record_llm_call(&record).await?;

        // The snapshot is evidence beside the usage row, never a reason to
        // fail the call that produced it.
        if let Some(snapshot) = &call.snapshot {
            let snapshots =
                PromptSnapshotService::new(self.store.clone(), self.workspace_id.clone());
            let sealed = seal_with_context(snapshot.clone(), &self.snapshot_context);
            if let Err(error) = snapshots.record(&record.id, &sealed).await {
                tracing::warn!(error = %error, "Failed to record a prompt snapshot");
            }
        }
        Ok(())
    }
}

/// Convert the messages an agent appended into context branch entries.
fn context_entries_from_messages(
    channel_id: &ChannelId,
    agent_id: &AgentId,
    messages: &[ChatMessage],
) -> Vec<cowbot_core::conversation::ContextEntry> {
    messages
        .iter()
        .map(|message| {
            let role = match message.role {
                cowbot_llm::ChatRole::System => cowbot_core::conversation::ContextRole::System,
                cowbot_llm::ChatRole::User => cowbot_core::conversation::ContextRole::User,
                cowbot_llm::ChatRole::Assistant => {
                    cowbot_core::conversation::ContextRole::Assistant
                }
                cowbot_llm::ChatRole::Tool => cowbot_core::conversation::ContextRole::Tool,
            };
            let mut entry = cowbot_core::conversation::ContextEntry::new(
                channel_id.clone(),
                agent_id.clone(),
                role,
                message.content.clone(),
            );
            entry.tool_calls = message.tool_calls.as_ref().map(|calls| {
                calls
                    .iter()
                    .map(|call| cowbot_core::conversation::ContextToolCall {
                        id: call.id.clone(),
                        name: call.name.clone(),
                        arguments: call.arguments.clone(),
                    })
                    .collect()
            });
            entry.tool_call_id = message.tool_call_id.clone();
            entry.recount();
            entry
        })
        .collect()
}
