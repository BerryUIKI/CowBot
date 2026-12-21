use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use cowbot_agent::{AgentInstance, Crew};
use cowbot_bus::EventBus;
use cowbot_core::agent::{AgentId, AgentProfile};
use cowbot_core::approval::ApprovalLevel;
use cowbot_core::assignment::{
    Assignment, AssignmentId, AssignmentOrigin, AssignmentRequester, AssignmentStatus,
};
use cowbot_core::automation::{Automation, AutomationId};
use cowbot_core::channel::{Channel, ChannelId, ChannelMessage, Sender};
use cowbot_core::conversation::CompactionOutcome;
use cowbot_core::error::{CowError, CowResult};
use cowbot_core::identity::{Role, UserId, WorkspaceId};
use cowbot_core::integration::{IntegrationBinding, IntegrationId};
use cowbot_core::run::ToolCallRecord;
use cowbot_core::task::{Task, TaskId};
use cowbot_core::tool::ToolGate;
use cowbot_core::worktree::{TaskWorktree, TaskWorktreeDiff};
use cowbot_llm::LlmProvider;
use cowbot_service::{
    bootstrap_local, bootstrap_local_named, AgentService, ApprovalService, AssignmentScheduler,
    AssignmentService, AutomationEngine, AutomationHost, AutomationRunState, AutomationService,
    ChannelAgentService, ChannelService, ChannelTurnOptions, ChannelTurnReport, CompactionLocks,
    ConversationService, CrewRunOptions, CrewRunner, LocalContext, MemoryService,
    PermissionService, PreviewService, PromptSnapshotService, ScopedApprovalGate, SessionDecisions,
    SideAnswer, TaskService, TemplateService, WorktreeService, AUTOMATION_ORIGIN,
};
use cowbot_store::Store;
use cowbot_tools::ToolRegistry;
use tracing::warn;

mod client;
#[cfg(test)]
mod tests;

/// Schema state of a local workspace database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DatabaseSchema {
    /// Newest migration recorded in the database; `None` for a new database.
    pub current: Option<i64>,
    /// Newest migration this build provides.
    pub target: i64,
}

impl DatabaseSchema {
    /// Whether opening this database would apply one or more migrations.
    pub fn needs_upgrade(self) -> bool {
        self.current.is_none_or(|current| current < self.target)
    }

    /// Whether the database was migrated by a newer build.
    pub fn is_newer(self) -> bool {
        self.current.is_some_and(|current| current > self.target)
    }
}

/// Read a local database's schema state without opening or migrating it.
///
/// A caller uses this to warn before a one-way upgrade or to refuse a database
/// that a newer build already migrated.
pub async fn database_schema(path: impl AsRef<Path>) -> CowResult<DatabaseSchema> {
    Ok(DatabaseSchema {
        current: cowbot_store::database_version(path).await?,
        target: latest_database_schema_version(),
    })
}

/// The newest database schema version this build provides.
pub fn latest_database_schema_version() -> i64 {
    cowbot_store::latest_version()
}

use crate::{
    AskerView, BindingView, ClientSession, ClientUser, ExternalBotImport, WorkspaceImport,
};

/// The model provider and tool registry a local automation run uses.
///
/// Supplied by the runtime that owns them (the desktop's window session, or a
/// test), so an automation runs with the same model and tools as an interactive
/// task (ADR-0090). The default is the offline mock model and an empty tool
/// registry, which is what the CLI and tests get.
pub struct LocalAutomationRuntime {
    pub llm: Arc<dyn LlmProvider>,
    pub tools: ToolRegistry,
    pub model: String,
    pub use_model_permissions: bool,
    pub precheck_dir: Option<std::path::PathBuf>,
}

impl Default for LocalAutomationRuntime {
    fn default() -> Self {
        Self {
            llm: Arc::new(cowbot_llm::MockLlmProvider::echo()),
            tools: ToolRegistry::new(),
            model: "mock".to_string(),
            use_model_permissions: false,
            precheck_dir: None,
        }
    }
}

/// In-process client backed by `cowbot-store` and `cowbot-service`.
pub struct LocalClient {
    store: Store,
    bus: EventBus,
    session: ClientSession,
    channels: ChannelService,
    channel_agents: ChannelAgentService,
    conversations: ConversationService,
    templates: TemplateService,
    tasks: TaskService,
    assignments: AssignmentService,
    approvals: ApprovalService,
    agents: AgentService,
    permissions: PermissionService,
    memory: MemoryService,
    preview: PreviewService,
    prompt_snapshots: PromptSnapshotService,
    session_decisions: Arc<SessionDecisions>,
    worktrees: WorktreeService,
    automations: AutomationService,
    /// Replaced by the desktop runtime with its active provider (ADR-0090).
    automation_runtime: Arc<std::sync::RwLock<LocalAutomationRuntime>>,
    automation_state: AutomationRunState,
}

impl LocalClient {
    /// Open (or create) the local SQLite workspace at `path`.
    pub async fn open(path: impl AsRef<Path>) -> CowResult<Self> {
        let store = Store::connect(path).await?;
        Self::initialize(store, EventBus::default_bus()).await
    }

    /// Open an in-memory workspace, primarily for tests and embedded use.
    pub async fn open_in_memory() -> CowResult<Self> {
        let store = Store::connect_in_memory().await?;
        Self::initialize(store, EventBus::default_bus()).await
    }

    async fn initialize(store: Store, bus: EventBus) -> CowResult<Self> {
        store.migrate().await?;
        let context = bootstrap_local(&store).await?;
        Self::build(store, bus, context).await
    }

    async fn build(store: Store, bus: EventBus, context: LocalContext) -> CowResult<Self> {
        let session_decisions = SessionDecisions::new();
        let assignments = AssignmentService::new(store.clone(), bus.clone());
        assignments.reconcile_on_startup().await?;
        let approvals =
            ApprovalService::new(store.clone(), bus.clone(), context.workspace.id.clone())
                .with_session_decisions(Some(session_decisions.clone()));
        approvals.reconcile_on_startup().await?;

        let worktrees = WorktreeService::new(store.clone(), bus.clone()).with_repo_options(
            Arc::new(Self::worktree_options_resolver(Default::default())),
        );
        worktrees.reconcile().await?;
        let channels = ChannelService::new(store.clone(), bus.clone());
        let compaction_locks = Arc::new(CompactionLocks::new());
        let channel_agents =
            ChannelAgentService::new(store.clone(), bus.clone(), context.workspace.id.clone())
                .with_session_decisions(Some(session_decisions.clone()))
                .with_compaction_locks(compaction_locks.clone())
                .with_worktrees(worktrees.clone());
        let conversations =
            ConversationService::new(store.clone(), bus.clone(), context.workspace.id.clone())
                .with_session_decisions(Some(session_decisions.clone()))
                .with_compaction_locks(compaction_locks)
                .with_worktrees(worktrees.clone());
        let templates = TemplateService::new(store.clone(), context.workspace.id.clone());
        let tasks = TaskService::new(store.clone(), bus.clone());
        let agents = AgentService::new(store.clone(), bus.clone());
        let permissions = PermissionService::new(store.clone(), context.workspace.id.clone());
        let memory = MemoryService::new(store.clone(), context.workspace.id.clone());
        let preview = PreviewService::new(store.clone(), context.workspace.id.clone());
        let prompt_snapshots =
            PromptSnapshotService::new(store.clone(), context.workspace.id.clone());
        // Expired evidence is deleted on open; a failure must not block the
        // workspace from loading.
        if let Err(error) = prompt_snapshots.sweep().await {
            warn!(error = %error, "Failed to sweep expired prompt snapshots");
        }
        let automations = AutomationService::new(store.clone(), bus.clone());
        // A local workspace has one person, and bootstrap writes that person as
        // its Owner, so the role is read rather than assumed. A database that
        // predates the membership row still behaves like an owner: there is
        // nobody else in it to be responsible for.
        let role = store
            .get_membership(&context.user.id, &context.workspace.id)
            .await?
            .map(|membership| membership.role)
            .unwrap_or(Role::Owner);
        let session = ClientSession {
            user: ClientUser {
                id: context.user.id,
                name: context.user.name,
                email: context.user.email,
                avatar: context.user.avatar,
            },
            workspace: context.workspace,
            role,
            grantable_roles: role.grantable(),
        };

        Ok(Self {
            store,
            bus,
            session,
            channels,
            channel_agents,
            conversations,
            templates,
            tasks,
            assignments,
            approvals,
            agents,
            permissions,
            memory,
            preview,
            prompt_snapshots,
            session_decisions,
            worktrees,
            automations,
            automation_runtime: Arc::new(std::sync::RwLock::new(LocalAutomationRuntime::default())),
            automation_state: AutomationRunState::default(),
        })
    }

    /// Set the model provider and tools local automation runs use.
    pub fn set_automation_runtime(&self, runtime: LocalAutomationRuntime) {
        *self
            .automation_runtime
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = runtime;
    }

    fn automation_runtime(&self) -> LocalAutomationRuntime {
        let guard = self
            .automation_runtime
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        LocalAutomationRuntime {
            llm: guard.llm.clone(),
            tools: guard.tools.clone(),
            model: guard.model.clone(),
            use_model_permissions: guard.use_model_permissions,
            precheck_dir: guard.precheck_dir.clone(),
        }
    }

    /// The engine that runs automations in this local process.
    pub fn automation_engine(&self) -> AutomationEngine {
        AutomationEngine::with_state(
            self.store.clone(),
            self.bus.clone(),
            Arc::new(LocalAutomationHost {
                client: self.clone_for_host(),
            }),
            self.automation_state.clone(),
        )
    }

    /// A cheap clone that shares every service and the runtime holder.
    fn clone_for_host(&self) -> LocalClient {
        LocalClient {
            store: self.store.clone(),
            bus: self.bus.clone(),
            session: self.session.clone(),
            channels: self.channels.clone(),
            channel_agents: self.channel_agents.clone(),
            conversations: self.conversations.clone(),
            templates: self.templates.clone(),
            tasks: self.tasks.clone(),
            assignments: self.assignments.clone(),
            approvals: self.approvals.clone(),
            agents: self.agents.clone(),
            permissions: self.permissions.clone(),
            memory: self.memory.clone(),
            preview: self.preview.clone(),
            prompt_snapshots: self.prompt_snapshots.clone(),
            session_decisions: self.session_decisions.clone(),
            worktrees: self.worktrees.clone(),
            automations: self.automations.clone(),
            automation_runtime: self.automation_runtime.clone(),
            automation_state: self.automation_state.clone(),
        }
    }

    /// Tick local automations once at `now`, waiting for the runs to finish.
    ///
    /// The desktop's local ticker calls this; tests use it directly.
    pub async fn tick_automations(&self, now: chrono::DateTime<chrono::Utc>) -> CowResult<usize> {
        self.automation_engine().tick(now).await
    }

    /// Tick local automations once at `now` without waiting for the runs.
    ///
    /// The desktop's per-window local ticker uses this so one slow run never
    /// holds up the next tick.
    pub async fn tick_automations_detached(
        &self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> CowResult<usize> {
        self.automation_engine().tick_detached(now).await
    }

    /// Start local automation ticks in the background until the returned task
    /// is aborted. Only the desktop runs this: the CLI is not a daemon.
    pub fn spawn_automation_ticker(
        &self,
        interval: std::time::Duration,
    ) -> tokio::task::JoinHandle<()> {
        let engine = self.automation_engine();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticker.tick().await;
                if let Err(error) = engine.tick_detached(chrono::Utc::now()).await {
                    warn!(%error, "local automation tick failed");
                }
            }
        })
    }

    /// This client as the automation host.
    pub fn automation_host(self: &Arc<Self>) -> Arc<dyn AutomationHost> {
        Arc::new(LocalAutomationHost {
            client: self.clone_for_host(),
        })
    }

    fn user_sender(&self) -> Sender {
        Sender::User(self.session.user.id.0.clone())
    }

    /// Refuse an automation that belongs to another workspace, the same 404
    /// shape every other local read uses for a missing id.
    async fn require_automation(&self, id: &AutomationId) -> CowResult<Automation> {
        match self.automations.get(id).await? {
            Some(automation) if automation.workspace_id == self.session.workspace.id => {
                Ok(automation)
            }
            _ => Err(CowError::NotFound(format!(
                "automation '{id}' was not found"
            ))),
        }
    }

    /// Whether this session may answer an assignment's question.
    ///
    /// The rule is the one approval cards already use: whoever the work was
    /// asked for decides, and a workspace administrator may decide for them.
    /// A question asked on behalf of an agent — a delegated child's — is
    /// answered by that coordinator's turn, not by the user, so the local
    /// session is refused it rather than speaking for an agent (ADR-0086).
    fn may_answer(&self, assignment: &Assignment) -> bool {
        if self.session.role.can_administer() {
            return true;
        }
        matches!(
            &assignment.requester,
            AssignmentRequester::User(user) if user == &self.session.user.id.0
        )
    }

    /// Read another bot application's folder and return a grouped review
    /// plan without writing anything (ADR-0094).
    pub async fn preview_external_bot(
        &self,
        folder: impl AsRef<Path>,
    ) -> CowResult<cowbot_core::external_bot::ExternalBotPlan> {
        let service = cowbot_service::ExternalBotService::new(
            self.store.clone(),
            self.bus.clone(),
            self.session.workspace.id.clone(),
        );
        service.plan(folder.as_ref()).await
    }

    /// Apply a reviewed external bot import, keeping user edits and creating
    /// automations paused (ADR-0094).
    pub async fn apply_external_bot(
        &self,
        folder: impl AsRef<Path>,
    ) -> CowResult<cowbot_core::external_bot::ExternalBotImportResult> {
        let service = cowbot_service::ExternalBotService::new(
            self.store.clone(),
            self.bus.clone(),
            self.session.workspace.id.clone(),
        );
        service
            .apply(folder.as_ref(), &self.session.user.id.0)
            .await
    }

    /// Export the current workspace as a `.cowpkg` archive.
    pub async fn export_workspace(&self) -> CowResult<Vec<u8>> {
        cowbot_package::export_workspace(&self.store, &self.session.workspace.id)
            .await
            .map_err(|error| CowError::Package(error.to_string()))
    }

    /// Import another bot application's folder into this workspace after the
    /// user confirmed the plan (ADR-0094).
    ///
    /// Returns the review plan and the import outcome. Nothing is written when
    /// the plan has nothing to create or change, apart from the refresh of
    /// bookkeeping fingerprints for unchanged items.
    pub async fn import_external_bot(
        &self,
        folder: impl AsRef<Path>,
    ) -> CowResult<ExternalBotImport> {
        let service = cowbot_service::ExternalBotService::new(
            self.store.clone(),
            self.bus.clone(),
            self.session.workspace.id.clone(),
        );
        let plan = service.plan(folder.as_ref()).await?;
        let result = service
            .apply(folder.as_ref(), &self.session.user.id.0)
            .await?;
        Ok(ExternalBotImport { plan, result })
    }

    /// Create a new local database from a `.cowpkg` archive.
    ///
    /// Import keeps the package's entity ids, so callers must pass a fresh
    /// database path. Bootstrap reuses the imported owner and workspace, and
    /// the returned summary describes what was written.
    pub async fn create_from_package(
        path: impl AsRef<Path>,
        bytes: &[u8],
    ) -> CowResult<(Self, WorkspaceImport)> {
        let store = Store::connect(path).await?;
        store.migrate().await?;
        let summary = cowbot_package::import_workspace(&store, bytes)
            .await
            .map_err(|error| CowError::Package(error.to_string()))?;
        let context = bootstrap_local(&store).await?;
        let client = Self::build(store, EventBus::default_bus(), context).await?;

        Ok((
            client,
            WorkspaceImport {
                workspace_id: summary.workspace_id.0,
                workspace_name: summary.workspace_name,
                channels: summary.channels,
                messages: summary.messages,
                agents: summary.agents,
                tasks: summary.tasks,
                runs: summary.runs,
                audit_events: summary.audit_events,
            },
        ))
    }

    /// Create a new local database with an empty workspace named `name`.
    pub async fn create_workspace_database(path: impl AsRef<Path>, name: &str) -> CowResult<Self> {
        let name = name.trim();
        if name.is_empty() {
            return Err(CowError::Config("workspace name is required".to_string()));
        }
        if name.chars().count() > 80 {
            return Err(CowError::Config(
                "workspace names are limited to 80 characters".to_string(),
            ));
        }

        let store = Store::connect(path).await?;
        store.migrate().await?;
        let context = bootstrap_local_named(&store, "Local Owner", name).await?;
        Self::build(store, EventBus::default_bus(), context).await
    }

    /// Execute a sequential crew through the local assignment runtime.
    ///
    /// Local-only: the crew carries in-process LLM and tool handles, so remote
    /// execution needs a server-side API (Phase 2.3) rather than this method.
    pub async fn run_crew(
        &self,
        crew: &mut Crew,
        approval_level: ApprovalLevel,
    ) -> CowResult<HashMap<TaskId, String>> {
        self.run_crew_with_options(
            crew,
            CrewRunOptions {
                approval_level,
                ..CrewRunOptions::default()
            },
        )
        .await
    }

    /// Execute a crew with explicit scheduling options.
    ///
    /// Local-only for the same reason as [`Self::run_crew`].
    pub async fn run_crew_with_options(
        &self,
        crew: &mut Crew,
        options: CrewRunOptions,
    ) -> CowResult<HashMap<TaskId, String>> {
        CrewRunner::new(self.store.clone(), self.bus.clone())
            .with_session_decisions(self.session_decisions.clone())
            .with_turns(self.channel_agents.turns())
            .run_with_options(
                crew,
                &self.session.workspace.id,
                AssignmentRequester::User(self.session.user.id.0.clone()),
                AssignmentOrigin::User,
                options,
            )
            .await
    }

    /// Execute an existing stored task with its assignee through the
    /// assignment scheduler.
    ///
    /// Used by the desktop for Plan-mode runs and for "Approve plan and
    /// continue": the task keeps its identity, status, plan, and history
    /// instead of spawning a fresh crew. The caller supplies the agent
    /// instance because the LLM and tool handles live in the desktop runtime.
    pub async fn run_existing_task(
        &self,
        task: &Task,
        agent: AgentInstance,
        options: CrewRunOptions,
    ) -> CowResult<String> {
        let stored = self
            .store
            .get_task(&task.id)
            .await?
            .ok_or_else(|| CowError::Task(format!("task '{}' was not found", task.id)))?;
        if stored.assigned_agent.as_ref() != Some(&agent.profile.id) {
            return Err(CowError::Task(format!(
                "task '{}' is not assigned to agent '{}'",
                stored.id, agent.profile.id
            )));
        }

        // A task created from the desktop already has a queued root. Reuse it
        // but apply the approval level the user selected for this run.
        let queued = self
            .store
            .list_assignments_for_task(&stored.id)
            .await?
            .into_iter()
            .find(|assignment| {
                assignment.parent_id.is_none() && assignment.status == AssignmentStatus::Queued
            });
        if let Some(queued) = queued {
            if queued.approval_level != options.approval_level {
                self.store
                    .set_assignment_approval_level(&queued.id, options.approval_level)
                    .await?;
            }
        }

        self.execute_existing_task(
            &stored,
            agent,
            options,
            AssignmentRequester::User(self.session.user.id.0.clone()),
            AssignmentOrigin::User,
        )
        .await
    }

    /// Execute a stored task through a one-agent scheduler.
    ///
    /// Shared by [`Self::run_existing_task`] and the local automation host:
    /// the requester and origin are the only difference between work a person
    /// asked for and work an automation enqueued (ADR-0090).
    pub(crate) async fn execute_existing_task(
        &self,
        stored: &Task,
        agent: AgentInstance,
        options: CrewRunOptions,
        requester: AssignmentRequester,
        origin: AssignmentOrigin,
    ) -> CowResult<String> {
        let mut scheduler = AssignmentScheduler::new(
            self.store.clone(),
            self.bus.clone(),
            self.session.workspace.id.clone(),
            1,
        )
        .with_scope()
        .with_model_permissions(options.use_model_permissions)
        .with_session_decisions(Some(self.session_decisions.clone()))
        .with_task_memory()
        .with_turns(self.channel_agents.turns());
        scheduler.register_instance(&agent);
        scheduler
            .enqueue(stored, requester, origin, &options)
            .await?;
        let completed = scheduler.run_until_idle().await?;
        completed
            .get(&stored.id)
            .cloned()
            .ok_or_else(|| CowError::Task(format!("task '{}' did not complete", stored.id)))
    }

    /// Ensure every workspace agent has a direct conversation channel.
    ///
    /// Idempotent: existing conversations are reused, missing ones are created
    /// and published on the bus. The desktop shell calls this at startup and
    /// after instantiating agents from a template.
    pub async fn ensure_agent_channels(&self) -> CowResult<Vec<Channel>> {
        let workspace_id = &self.session.workspace.id;
        let agents = self.store.list_agents(workspace_id).await?;
        self.channels
            .ensure_agent_channels(workspace_id, &agents)
            .await?;
        self.channels.list_channels(workspace_id).await
    }

    /// Create the built-in primary assistant in an empty workspace.
    ///
    /// Returns the created agents — empty when the workspace already has any
    /// agent — and provisions a direct conversation for each. The default keeps
    /// a new workspace usable without visiting the template list; it never
    /// recreates an assistant after the user has built their own team.
    pub async fn ensure_main_agent(&self) -> CowResult<Vec<AgentProfile>> {
        let workspace_id = &self.session.workspace.id;
        let added = self.templates.ensure_main_agent(workspace_id).await?;
        if !added.is_empty() {
            self.channels
                .ensure_agent_channels(workspace_id, &added)
                .await?;
        }
        Ok(added)
    }

    /// Answer a channel message on behalf of every agent it mentions.
    ///
    /// The caller posts the message first; this method routes it through the
    /// assignment scheduler and writes each agent's answer back to the
    /// timeline. Local-only for the same reason as [`Self::run_crew`].
    pub async fn reply_to_mentions(
        &self,
        channel_id: &ChannelId,
        message: &ChannelMessage,
        llm: Arc<dyn LlmProvider>,
        tools: ToolRegistry,
        model: &str,
        options: ChannelTurnOptions,
    ) -> CowResult<ChannelTurnReport> {
        self.channel_agents
            .reply(channel_id, message, llm, tools, model, &options)
            .await
    }

    /// Answer a `/btw` side question without touching the conversation.
    ///
    /// Nothing is posted, no context entry is appended, and no routing turn is
    /// recorded; the answer returns to the caller, which shows it in an
    /// ephemeral panel. Local-only for the same reason as
    /// [`Self::reply_to_mentions`]: the LLM handle lives in the desktop runtime.
    #[allow(clippy::too_many_arguments)]
    pub async fn ask_side_question(
        &self,
        channel_id: &ChannelId,
        agent_id: Option<&AgentId>,
        question: &str,
        model: &str,
        llm: Arc<dyn LlmProvider>,
        tools: ToolRegistry,
        gate: Option<Arc<dyn ToolGate>>,
        options: ChannelTurnOptions,
    ) -> CowResult<SideAnswer> {
        self.channel_agents
            .ask_side_question(
                channel_id, agent_id, question, model, llm, tools, gate, &options,
            )
            .await
    }

    /// A tool gate scoped to one side-question assignment.
    ///
    /// The service creates the assignment a side question hangs from, so the
    /// desktop does not build this gate itself. Kept for callers that already
    /// hold the id (ADR-0070).
    pub fn side_question_gate(&self, assignment_id: AssignmentId) -> Arc<dyn ToolGate> {
        Arc::new(ScopedApprovalGate::new(
            self.approvals.clone(),
            assignment_id,
        ))
    }

    /// Compact a conversation context with the caller's fixed model client.
    ///
    /// Local-only for the same reason as [`Self::reply_to_mentions`]: the LLM
    /// handle lives in the desktop runtime, not in the workspace database.
    pub async fn compact_conversation(
        &self,
        channel_id: &ChannelId,
        llm: Arc<dyn LlmProvider>,
        model: &str,
    ) -> CowResult<CompactionOutcome> {
        self.conversations.compact(channel_id, llm, model).await
    }

    /// Compact one participant's branch with the caller's fixed model client.
    pub async fn compact_conversation_agent(
        &self,
        channel_id: &ChannelId,
        agent_id: &AgentId,
        llm: Arc<dyn LlmProvider>,
        model: &str,
    ) -> CowResult<CompactionOutcome> {
        self.conversations
            .compact_participant(channel_id, agent_id, llm, model)
            .await
    }

    /// Record that a task wants a git worktree.
    ///
    /// Local-only: the checkout lives on this machine and is not part of the
    /// transport-neutral protocol.
    pub async fn request_worktree(
        &self,
        task_id: &TaskId,
        project_id: &str,
        project_path: &str,
        base_branch: &str,
    ) -> CowResult<TaskWorktree> {
        self.worktrees
            .request(task_id, project_id, project_path, base_branch)
            .await
    }

    /// Create the branch and checkout for a requested worktree.
    pub async fn prepare_worktree(&self, task_id: &TaskId) -> CowResult<TaskWorktree> {
        self.worktrees.prepare(task_id).await
    }

    pub async fn task_worktree(&self, task_id: &TaskId) -> CowResult<Option<TaskWorktree>> {
        self.worktrees.get(task_id).await
    }

    pub async fn list_worktrees(&self) -> CowResult<Vec<TaskWorktree>> {
        self.worktrees.list().await
    }

    pub async fn discard_worktree(&self, task_id: &TaskId) -> CowResult<TaskWorktree> {
        self.worktrees.discard(task_id).await
    }

    pub async fn worktree_diff(&self, task_id: &TaskId) -> CowResult<TaskWorktreeDiff> {
        self.worktrees.diff(task_id).await
    }

    pub async fn reconcile_worktrees(&self) -> CowResult<Vec<TaskWorktree>> {
        self.worktrees.reconcile().await
    }

    /// Store a free-text checkpoint on a worktree record (ADR-0092).
    pub async fn set_worktree_status_comment(
        &self,
        task_id: &TaskId,
        comment: &str,
    ) -> CowResult<TaskWorktree> {
        self.worktrees.set_status_comment(task_id, comment).await
    }

    /// Build the worktree environment options for a workspace project.
    pub fn worktree_options_resolver(
        config_path: PathBuf,
    ) -> impl Fn(&str, &str) -> cowbot_service::WorktreeRepoOptions + Send + Sync + 'static {
        move |project_id, project_path| {
            parse_worktree_options(&config_path, project_id, project_path)
        }
    }

    /// Install the desktop configuration path whose per-project shared dirs
    /// and scripts feed worktree preparation (ADR-0092), together with the
    /// registered projects a conversation worktree can target.
    pub fn set_worktree_config_path(&self, config_path: PathBuf) {
        self.worktrees
            .set_repo_options(Some(Arc::new(Self::worktree_options_resolver(
                config_path.clone(),
            ))));
        self.worktrees
            .set_project_resolver(Some(Arc::new(move |id_or_name| {
                resolve_worktree_project(&config_path, id_or_name)
            })));
    }

    /// Assignments of a run, including its crew tasks.
    pub async fn list_run_assignments(&self, task_id: &TaskId) -> CowResult<Vec<Assignment>> {
        self.store.list_assignments_for_run(task_id).await
    }

    /// Newest tool call in a run, used by background task cards.
    pub async fn latest_tool_call_for_task(
        &self,
        task_id: &TaskId,
    ) -> CowResult<Option<ToolCallRecord>> {
        self.store.latest_tool_call_for_task(task_id).await
    }
}

/// Executes automation runs in the local process (ADR-0090).
struct LocalAutomationHost {
    client: LocalClient,
}

#[async_trait]
impl AutomationHost for LocalAutomationHost {
    async fn execute_task(
        &self,
        workspace_id: &WorkspaceId,
        task: &Task,
        approval_level: ApprovalLevel,
        requester: AssignmentRequester,
    ) -> CowResult<String> {
        if workspace_id != &self.client.session.workspace.id {
            return Err(CowError::NotFound(format!(
                "workspace '{}' is not open in this runtime",
                workspace_id
            )));
        }
        let stored = self
            .client
            .store
            .get_task(&task.id)
            .await?
            .ok_or_else(|| CowError::Task(format!("task '{}' was not found", task.id)))?;
        let assignee = stored
            .assigned_agent
            .clone()
            .ok_or_else(|| CowError::Task(format!("task '{}' has no assignee", stored.id)))?;
        let profile = self
            .client
            .store
            .get_agent(&assignee)
            .await?
            .ok_or_else(|| CowError::Task(format!("agent '{}' was not found", assignee.0)))?;
        let runtime = self.client.automation_runtime();
        let agent = AgentInstance::new(profile, runtime.llm, runtime.tools, &runtime.model);
        let options = CrewRunOptions {
            approval_level,
            channel_id: stored.channel_id.clone(),
            max_concurrency: 1,
            use_model_permissions: runtime.use_model_permissions,
            capture_plan_task: None,
            approval_timeout: None,
        };
        self.client
            .execute_existing_task(&stored, agent, options, requester, AUTOMATION_ORIGIN)
            .await
    }

    fn precheck_dir(&self, _workspace_id: &WorkspaceId) -> Option<std::path::PathBuf> {
        self.client.automation_runtime().precheck_dir
    }
}

pub(crate) fn binding_view(binding: IntegrationBinding) -> BindingView {
    BindingView {
        integration_id: binding.integration_id,
        external_id: binding.external_id,
        channel_id: binding.channel_id,
        agent_id: binding.agent_id,
        // A local workspace starts no adapter, so there is nothing to ask.
        health: None,
        askers: Vec::new(),
    }
}

impl LocalClient {
    async fn binding_view_with_askers(
        &self,
        binding: IntegrationBinding,
    ) -> CowResult<BindingView> {
        let askers = self
            .asker_views(
                &self.session.workspace.id,
                &binding.integration_id,
                &binding.external_id,
            )
            .await?;
        Ok(BindingView {
            askers,
            ..binding_view(binding)
        })
    }

    async fn asker_views(
        &self,
        workspace_id: &WorkspaceId,
        integration_id: &IntegrationId,
        external_id: &str,
    ) -> CowResult<Vec<AskerView>> {
        let mut views = Vec::new();
        if let Some(owner_id) = self.store.first_owner(workspace_id).await? {
            let name = self
                .store
                .get_user(&owner_id)
                .await?
                .map(|user| user.name)
                .unwrap_or_else(|| owner_id.0.clone());
            views.push(AskerView {
                user_id: owner_id,
                name,
                owner: true,
            });
        }
        for user_id in self
            .store
            .list_integration_askers(integration_id, external_id)
            .await?
        {
            let name = self
                .store
                .get_user(&user_id)
                .await?
                .map(|user| user.name)
                .unwrap_or_else(|| user_id.0.clone());
            views.push(AskerView {
                user_id,
                name,
                owner: false,
            });
        }
        Ok(views)
    }

    async fn require_binding(&self, id: &IntegrationId, external_id: &str) -> CowResult<()> {
        if self
            .store
            .integration_binding(id, external_id)
            .await?
            .is_none()
        {
            return Err(CowError::NotFound("the binding was not found".into()));
        }
        Ok(())
    }

    async fn require_workspace_member(&self, user_id: &UserId) -> CowResult<()> {
        let member = self
            .store
            .get_membership(user_id, &self.session.workspace.id)
            .await?;
        if member.is_none() {
            return Err(CowError::NotFound("the member was not found".into()));
        }
        Ok(())
    }
}

/// Whether this build compiles in an adapter for `kind`.
///
/// The desktop in local mode starts no integration — a local workspace has no
/// always-on process to run one in — so every kind reports false. Saying so is
/// more useful than reporting true and offering a control that does nothing.
pub(crate) fn supported_locally(_kind: cowbot_core::integration::IntegrationKind) -> bool {
    false
}

/// Why a local workspace cannot manage its membership.
///
/// It has one person, so there is no role to change and nobody to remove.
/// Reporting that is more useful than a silent success over a set of one.
pub(crate) fn no_members_to_manage() -> CowError {
    CowError::Config(
        "a local workspace has one person, so there are no roles or removals to make; \
         connect to a server workspace to manage members"
            .into(),
    )
}

/// Why a local workspace cannot send or redeem invitations.
pub(crate) fn no_invites() -> CowError {
    CowError::Config(
        "a local workspace has one person and no server to join it, so invitations need \
         a server workspace"
            .into(),
    )
}

pub(crate) fn parse_worktree_options(
    config_path: &Path,
    project_id: &str,
    project_path: &str,
) -> cowbot_service::WorktreeRepoOptions {
    let Ok(contents) = std::fs::read_to_string(config_path) else {
        return cowbot_service::WorktreeRepoOptions::default();
    };
    let Ok(config) = serde_json::from_str::<serde_json::Value>(&contents) else {
        return cowbot_service::WorktreeRepoOptions::default();
    };
    let Some(project) = config
        .get("projects")
        .and_then(|projects| projects.as_array())
        .and_then(|projects| {
            projects.iter().find(|project| {
                project.get("id").and_then(|id| id.as_str()) == Some(project_id)
                    || project.get("path").and_then(|path| path.as_str()) == Some(project_path)
            })
        })
    else {
        return cowbot_service::WorktreeRepoOptions::default();
    };
    let shared_dirs = project
        .get("worktree_shared_dirs")
        .and_then(|dirs| dirs.as_array())
        .map(|dirs| {
            dirs.iter()
                .filter_map(|dir| dir.as_str().map(ToString::to_string))
                .collect()
        })
        .unwrap_or_default();
    let setup = project
        .get("worktree_setup")
        .and_then(|value| value.as_str())
        .map(ToString::to_string);
    let archive = project
        .get("worktree_archive")
        .and_then(|value| value.as_str())
        .map(ToString::to_string);
    cowbot_service::WorktreeRepoOptions {
        shared_dirs,
        setup,
        archive,
        setup_timeout_seconds: None,
        archive_timeout_seconds: None,
    }
}

/// Resolve a registered project from the desktop's `config.json` for
/// conversation worktrees (ADR-0092).
pub(crate) fn resolve_worktree_project(
    config_path: &Path,
    id_or_name: &str,
) -> Option<cowbot_service::WorktreeProjectRef> {
    let contents = std::fs::read_to_string(config_path).ok()?;
    let config = serde_json::from_str::<serde_json::Value>(&contents).ok()?;
    let projects = config.get("projects")?.as_array()?;
    let project = projects.iter().find(|project| {
        let id = project.get("id").and_then(|value| value.as_str());
        let name = project.get("name").and_then(|value| value.as_str());
        [id, name]
            .into_iter()
            .flatten()
            .any(|candidate| candidate.eq_ignore_ascii_case(id_or_name))
    })?;
    let id = project.get("id").and_then(|value| value.as_str())?;
    let path = project.get("path").and_then(|value| value.as_str())?;
    let base_branch = git_current_branch(Path::new(path))?;
    Some(cowbot_service::WorktreeProjectRef {
        project_id: id.to_string(),
        path: path.to_string(),
        base_branch,
    })
}

/// The branch a repository currently has checked out.
fn git_current_branch(repo: &Path) -> Option<String> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["symbolic-ref", "--short", "HEAD"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let branch = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!branch.is_empty()).then_some(branch)
}
