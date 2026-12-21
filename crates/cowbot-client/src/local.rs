use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use cowbot_agent::{AgentInstance, Crew};
use cowbot_bus::EventBus;
use cowbot_core::agent::{AgentId, AgentProfile};
use cowbot_core::approval::{
    Approval, ApprovalId, ApprovalLevel, ApprovalStatus, BypassCritical, WorkspacePolicy,
};
use cowbot_core::assignment::{
    Assignment, AssignmentEvent, AssignmentId, AssignmentOrigin, AssignmentRequester,
    AssignmentStatus,
};
use cowbot_core::audit::AuditEvent;
use cowbot_core::automation::{
    Automation, AutomationId, AutomationRun, AutomationUpdate, NewAutomation,
};
use cowbot_core::channel::{Channel, ChannelId, ChannelMessage, Sender};
use cowbot_core::conversation::{
    ChannelParticipant, CompactionOutcome, ConversationContext, ConversationSettings,
    ConversationSettingsUpdate, ConversationTurn, TurnId,
};
use cowbot_core::error::{CowError, CowResult};
use cowbot_core::identity::{Role, UserId, WorkspaceId};
use cowbot_core::integration::{IntegrationBinding, IntegrationId, NewIntegration};
use cowbot_core::memory::{MemoryEntry, MemorySettings};
use cowbot_core::permission::{PermissionRule, RuleDecision};
use cowbot_core::prompt_snapshot::{
    PromptSnapshotDetail, PromptSnapshotSettings, PromptSnapshotSummary,
};
use cowbot_core::run::{Run, RunId, ToolCallRecord};
use cowbot_core::task::{Task, TaskId};
use cowbot_core::template::TemplateDocument;
use cowbot_core::tool::{ToolDefinition, ToolGate};
use cowbot_core::usage::{UsageGroupBy, UsageRange, UsageReport};
use cowbot_core::worktree::{TaskWorktree, TaskWorktreeDiff};
use cowbot_llm::LlmProvider;
use cowbot_service::{
    bootstrap_local, bootstrap_local_named, AgentService, ApprovalService, AssignmentScheduler,
    AssignmentService, AutomationEngine, AutomationHost, AutomationRunState, AutomationService,
    ChannelAgentService, ChannelService, ChannelTurnOptions, ChannelTurnReport, CompactionLocks,
    ConversationPreview, ConversationService, CrewRunOptions, CrewRunner, LocalContext,
    MemoryService, PermissionService, PreviewService, PromptSnapshotService, ScopedApprovalGate,
    SessionDecisions, SideAnswer, TaskRunPreview, TaskService, TemplateService, WorktreeService,
    AUTOMATION_ORIGIN,
};
use cowbot_store::Store;
use cowbot_tools::ToolRegistry;
use tokio::sync::{broadcast, mpsc};
use tracing::warn;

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
    AgentUpdate, AskerView, BindingView, Client, ClientSession, ClientUser, ConversationSummary,
    CreditStatement, CreditView, EventStream, ExternalBotImport, IntegrationView, InviteGrant,
    InviteView, MemberView, MemoryFilter, MemoryNotes, MemorySave, MemorySettingsUpdate,
    MemoryUpdate, NewBinding, NewConversation, NewIntegrationRequest, NewMemory, NewTask, NoteSave,
    RecalledMemory, RemoteWorkspace, SessionDecisionView, WorkspaceImport,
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

#[async_trait]
impl Client for LocalClient {
    async fn session(&self) -> CowResult<ClientSession> {
        let user_id = self.session.user.id.clone();
        let user = self
            .store
            .get_user(&user_id)
            .await?
            .ok_or_else(|| CowError::Storage(format!("user '{}' was not found", user_id.0)))?;
        Ok(ClientSession {
            user: ClientUser {
                id: user.id,
                name: user.name,
                email: user.email,
                avatar: user.avatar,
            },
            workspace: self.session.workspace.clone(),
            role: self.session.role,
            grantable_roles: self.session.grantable_roles.clone(),
        })
    }

    async fn update_user_profile(
        &self,
        name: &str,
        email: &str,
        avatar: Option<&str>,
    ) -> CowResult<ClientSession> {
        let name = cowbot_core::avatar::normalize_display_name(name)?;
        let email = cowbot_core::avatar::normalize_email(email)?;
        if let Some(existing) = self.store.get_user_by_email(&email).await? {
            if existing.id != self.session.user.id {
                return Err(CowError::Config(
                    "That email is already used by another local user.".to_string(),
                ));
            }
        }
        // `None` keeps the picture the account already has, so a rename does
        // not silently drop it.
        let avatar = match avatar {
            Some(value) => cowbot_core::avatar::normalize_avatar(value)?,
            None => self.session.user.avatar.clone(),
        };

        self.store
            .update_user(&self.session.user.id, &name, &email, &avatar)
            .await?;

        Ok(ClientSession {
            user: ClientUser {
                id: self.session.user.id.clone(),
                name,
                email,
                avatar,
            },
            workspace: self.session.workspace.clone(),
            role: self.session.role,
            grantable_roles: self.session.grantable_roles.clone(),
        })
    }

    fn subscribe(&self) -> EventStream {
        let mut broadcast_rx = self.bus.subscribe();
        let (tx, rx) = mpsc::channel(256);

        tokio::spawn(async move {
            loop {
                match broadcast_rx.recv().await {
                    Ok(event) => {
                        if tx.send(event).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        warn!(skipped, "client event stream lagged; events were skipped");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        EventStream::new(rx)
    }

    async fn list_channels(&self) -> CowResult<Vec<Channel>> {
        self.channels
            .list_channels(&self.session.workspace.id)
            .await
    }

    async fn get_channel(&self, channel_id: &ChannelId) -> CowResult<Option<Channel>> {
        self.store.get_channel(channel_id).await
    }

    async fn create_channel(&self, name: &str, topic: &str) -> CowResult<Channel> {
        self.channels
            .create_channel(&self.session.workspace.id, name, topic)
            .await
    }

    async fn rename_channel(
        &self,
        channel_id: &ChannelId,
        name: &str,
        topic: &str,
    ) -> CowResult<Channel> {
        self.channels
            .rename_channel(&self.session.workspace.id, channel_id, name, topic)
            .await
    }

    async fn delete_channel(&self, channel_id: &ChannelId) -> CowResult<Channel> {
        self.channels.delete_channel(channel_id).await
    }

    async fn set_channel_pinned(&self, channel_id: &ChannelId, pinned: bool) -> CowResult<Channel> {
        self.channels.set_channel_pinned(channel_id, pinned).await
    }

    async fn clear_channel_messages(&self, channel_id: &ChannelId) -> CowResult<u64> {
        // A reply still streaming into this channel would land in the history
        // the user just cleared, so stop the channel's turns first (ADR-0041).
        self.channel_agents.cancel_channel_turns(channel_id);
        self.channels.clear_channel_messages(channel_id).await
    }

    async fn post_message(
        &self,
        channel_id: &ChannelId,
        content: &str,
    ) -> CowResult<ChannelMessage> {
        self.channels
            .post_message(channel_id, self.user_sender(), content)
            .await
    }

    async fn post_thread_message(
        &self,
        channel_id: &ChannelId,
        content: &str,
        thread_id: &str,
    ) -> CowResult<ChannelMessage> {
        self.channels
            .post_thread_message(
                channel_id,
                self.user_sender(),
                content,
                Some(thread_id.to_string()),
            )
            .await
    }

    async fn list_messages(
        &self,
        channel_id: &ChannelId,
        limit: u32,
    ) -> CowResult<Vec<ChannelMessage>> {
        self.channels.list_messages(channel_id, limit).await
    }

    async fn create_conversation(&self, conversation: &NewConversation) -> CowResult<Channel> {
        match conversation.agent_ids.as_slice() {
            [agent_id] => {
                let channel = self
                    .conversations
                    .create(
                        conversation.title.as_deref(),
                        agent_id,
                        conversation.provider_id.clone(),
                        &conversation.model,
                    )
                    .await?;
                if let Some(project_id) = conversation
                    .worktree_project_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                {
                    self.conversations
                        .update_settings(
                            &channel.id,
                            &ConversationSettingsUpdate {
                                worktree_enabled: Some(true),
                                worktree_project_id: Some(project_id.to_string()),
                                ..Default::default()
                            },
                        )
                        .await?;
                }
                Ok(channel)
            }
            _ => {
                self.conversations
                    .create_group_in_worktree(
                        conversation.title.as_deref(),
                        &conversation.agent_ids,
                        conversation.provider_id.clone(),
                        &conversation.model,
                        conversation.default_responder.clone(),
                        conversation.worktree_project_id.as_deref(),
                    )
                    .await
            }
        }
    }

    async fn list_conversation_summaries(&self) -> CowResult<Vec<ConversationSummary>> {
        let channels = self
            .channels
            .list_channels(&self.session.workspace.id)
            .await?;
        let mut summaries = Vec::new();
        for channel in channels
            .into_iter()
            .filter(|channel| channel.is_conversation())
        {
            let Some(settings) = self.store.get_conversation_settings(&channel.id).await? else {
                continue;
            };
            let mut participants = Vec::new();
            for link in self.store.list_channel_participants(&channel.id).await? {
                if let Some(agent) = self.store.get_agent(&link.agent_id).await? {
                    participants.push(agent);
                }
            }
            summaries.push(ConversationSummary {
                channel,
                settings,
                participants,
            });
        }
        Ok(summaries)
    }

    async fn list_conversation_participants(
        &self,
        channel_id: &ChannelId,
    ) -> CowResult<Vec<ChannelParticipant>> {
        self.store.list_channel_participants(channel_id).await
    }

    async fn list_conversation_turns(
        &self,
        channel_id: &ChannelId,
        limit: u32,
    ) -> CowResult<Vec<ConversationTurn>> {
        self.store.list_conversation_turns(channel_id, limit).await
    }

    async fn conversation_settings(
        &self,
        channel_id: &ChannelId,
    ) -> CowResult<ConversationSettings> {
        self.conversations.settings(channel_id).await
    }

    async fn update_conversation_settings(
        &self,
        channel_id: &ChannelId,
        update: &ConversationSettingsUpdate,
    ) -> CowResult<ConversationSettings> {
        self.conversations.update_settings(channel_id, update).await
    }

    async fn conversation_context(&self, channel_id: &ChannelId) -> CowResult<ConversationContext> {
        self.conversations.context(channel_id).await
    }

    async fn conversation_context_preview(
        &self,
        channel_id: &ChannelId,
        agent_id: &AgentId,
        draft: Option<&str>,
        platform_context: Option<&str>,
        plan_mode: bool,
        tools: &[ToolDefinition],
    ) -> CowResult<ConversationPreview> {
        self.preview
            .conversation(
                channel_id,
                agent_id,
                draft,
                platform_context,
                plan_mode,
                tools,
            )
            .await
    }

    async fn task_run_context_preview(
        &self,
        run_id: &RunId,
        model: &str,
        tools: &[ToolDefinition],
    ) -> CowResult<Option<TaskRunPreview>> {
        self.preview.task_run(run_id, model, tools).await
    }

    async fn list_run_prompt_snapshots(
        &self,
        run_id: &RunId,
    ) -> CowResult<Vec<PromptSnapshotSummary>> {
        self.prompt_snapshots.list_for_run(run_id).await
    }

    async fn list_recent_prompt_snapshots(
        &self,
        limit: u32,
    ) -> CowResult<Vec<PromptSnapshotSummary>> {
        self.prompt_snapshots.list_recent(limit).await
    }

    async fn prompt_snapshot(&self, llm_call_id: &str) -> CowResult<Option<PromptSnapshotDetail>> {
        self.prompt_snapshots.detail(llm_call_id).await
    }

    async fn prompt_snapshot_settings(&self) -> CowResult<PromptSnapshotSettings> {
        self.prompt_snapshots.settings().await
    }

    async fn update_prompt_snapshot_settings(
        &self,
        enabled: Option<bool>,
        retention_days: Option<u32>,
    ) -> CowResult<PromptSnapshotSettings> {
        self.prompt_snapshots
            .update_settings(enabled, retention_days)
            .await
    }

    async fn purge_prompt_snapshots(&self) -> CowResult<u64> {
        self.prompt_snapshots.sweep().await
    }

    async fn clear_conversation_context(&self, channel_id: &ChannelId) -> CowResult<u64> {
        // A turn in flight would append to the branch just excluded.
        self.channel_agents.cancel_channel_turns(channel_id);
        self.conversations.clear_context(channel_id).await
    }

    async fn clear_conversation_participant_context(
        &self,
        channel_id: &ChannelId,
        agent_id: &AgentId,
    ) -> CowResult<u64> {
        self.conversations
            .clear_participant_context(channel_id, agent_id)
            .await
    }

    async fn memory_notes(&self, channel_id: Option<&ChannelId>) -> CowResult<MemoryNotes> {
        let (workspace, conversation) = self.memory.notes(channel_id).await?;
        Ok(MemoryNotes {
            workspace,
            conversation,
        })
    }

    async fn save_workspace_note(&self, content: &str) -> CowResult<NoteSave> {
        self.memory.save_workspace_note(content).await
    }

    async fn save_conversation_note(
        &self,
        channel_id: &ChannelId,
        content: &str,
    ) -> CowResult<NoteSave> {
        self.memory
            .save_conversation_note(channel_id, content)
            .await
    }

    async fn delete_conversation_note(&self, channel_id: &ChannelId) -> CowResult<u64> {
        self.memory.delete_conversation_note(channel_id).await
    }

    async fn memory_settings(&self) -> CowResult<MemorySettings> {
        self.memory.settings().await
    }

    async fn update_memory_settings(
        &self,
        update: &MemorySettingsUpdate,
    ) -> CowResult<MemorySettings> {
        self.memory.update_settings(update).await
    }

    async fn list_memory_entries(&self, filter: &MemoryFilter) -> CowResult<Vec<MemoryEntry>> {
        self.memory.list_entries(filter).await
    }

    async fn add_memory_entry(&self, new: NewMemory) -> CowResult<MemorySave> {
        self.memory.add_entry(new).await
    }

    async fn update_memory_entry(&self, id: &str, update: &MemoryUpdate) -> CowResult<MemorySave> {
        self.memory.update_entry(id, update).await
    }

    async fn approve_memory_entry(&self, id: &str) -> CowResult<MemoryEntry> {
        self.memory.approve_entry(id).await
    }

    async fn dismiss_memory_entry(&self, id: &str) -> CowResult<MemoryEntry> {
        self.memory.dismiss_entry(id).await
    }

    async fn archive_memory_entry(&self, id: &str) -> CowResult<MemoryEntry> {
        self.memory.archive_entry(id).await
    }

    async fn delete_memory_entry(&self, id: &str) -> CowResult<u64> {
        self.memory.delete_entry(id).await
    }

    async fn preview_memory_recall(
        &self,
        channel_id: Option<&ChannelId>,
        agent_id: &AgentId,
        query: &str,
    ) -> CowResult<Option<RecalledMemory>> {
        self.memory
            .preview_recall(channel_id, agent_id, query)
            .await
    }

    async fn create_task(&self, task: &NewTask) -> CowResult<Task> {
        let mut model = Task::new(task.description.clone(), task.expected_output.clone())
            .assign_to(task.assignee.clone());
        if let Some(channel_id) = &task.channel_id {
            model = model.with_channel(channel_id.clone());
        }
        self.tasks
            .create(
                &self.session.workspace.id,
                task.channel_id.as_ref(),
                &model,
                AssignmentRequester::User(self.session.user.id.0.clone()),
                task.approval_level,
            )
            .await?;
        Ok(model)
    }

    async fn list_tasks(&self) -> CowResult<Vec<Task>> {
        self.tasks.list(&self.session.workspace.id).await
    }

    async fn list_run_tasks(&self, task_id: &TaskId) -> CowResult<Vec<Task>> {
        self.tasks.list_run_tasks(task_id).await
    }

    async fn get_task(&self, task_id: &TaskId) -> CowResult<Option<Task>> {
        self.tasks.get(task_id).await
    }

    async fn cancel_task(&self, task_id: &TaskId, reason: &str) -> CowResult<()> {
        self.tasks.cancel(task_id, reason).await
    }

    async fn cancel_turn(&self, turn_id: &TurnId) -> CowResult<bool> {
        // Every turn the client starts — conversation, group, channel, and task
        // run — registers with this one runner, so one lookup covers them all.
        Ok(self.channel_agents.cancel_turn(turn_id))
    }

    async fn archive_task(&self, task_id: &TaskId) -> CowResult<Task> {
        self.tasks.set_archived(task_id, true).await
    }

    async fn unarchive_task(&self, task_id: &TaskId) -> CowResult<Task> {
        self.tasks.set_archived(task_id, false).await
    }

    async fn approve_task_plan(&self, task_id: &TaskId) -> CowResult<Task> {
        self.tasks.approve_plan(task_id).await
    }

    async fn answer_question(
        &self,
        assignment_id: &AssignmentId,
        answer: &str,
    ) -> CowResult<Assignment> {
        let answer = answer.trim();
        if answer.is_empty() {
            return Err(CowError::Task(
                "an answer cannot be empty; cancel the task instead".to_string(),
            ));
        }
        // The question is in the assignment's last `needs_input` event, and the
        // answer goes back through the same resume the scheduler's wake path
        // uses, so a parked agent continues on a new attempt with it in context
        // (ADR-0086).
        let assignment = self.assignments.get(assignment_id).await?.ok_or_else(|| {
            CowError::NotFound(format!("assignment '{assignment_id}' was not found"))
        })?;
        if assignment.status != AssignmentStatus::NeedsInput {
            return Err(CowError::Task(format!(
                "assignment '{}' is not waiting for an answer",
                assignment.id
            )));
        }
        if !self.may_answer(&assignment) {
            return Err(CowError::Config(
                "only the person or agent this task was asked for can answer it".to_string(),
            ));
        }
        self.assignments
            .resume(assignment_id, Some(answer.to_string()))
            .await
    }

    async fn list_assignments(&self, task_id: &TaskId) -> CowResult<Vec<Assignment>> {
        self.assignments.list_for_task(task_id).await
    }

    async fn list_runs(&self, task_id: &TaskId) -> CowResult<Vec<Run>> {
        self.store.list_runs(task_id).await
    }

    async fn get_run(&self, run_id: &RunId) -> CowResult<Option<Run>> {
        self.store.get_run(run_id).await
    }

    async fn list_tool_calls(&self, run_id: &RunId) -> CowResult<Vec<ToolCallRecord>> {
        self.store.list_tool_calls(run_id).await
    }

    async fn list_assignment_events(
        &self,
        assignment_id: &AssignmentId,
    ) -> CowResult<Vec<AssignmentEvent>> {
        self.assignments.events(assignment_id).await
    }

    async fn list_audit_events(
        &self,
        limit: u32,
        source: Option<&str>,
    ) -> CowResult<Vec<AuditEvent>> {
        self.store
            .list_audit_events_by_source(&self.session.workspace.id, source, limit)
            .await
    }

    async fn usage_report(
        &self,
        range: UsageRange,
        group_by: UsageGroupBy,
    ) -> CowResult<UsageReport> {
        self.store
            .usage_report(&self.session.workspace.id, range, group_by)
            .await
    }

    async fn list_permission_rules(&self) -> CowResult<Vec<PermissionRule>> {
        self.permissions.list().await
    }

    async fn create_permission_rule(
        &self,
        tool: &str,
        command: Option<&str>,
        decision: RuleDecision,
    ) -> CowResult<PermissionRule> {
        self.permissions.create(tool, command, decision).await
    }

    async fn set_permission_rule_enabled(
        &self,
        id: &str,
        enabled: bool,
    ) -> CowResult<PermissionRule> {
        self.permissions.set_enabled(id, enabled).await
    }

    async fn delete_permission_rule(&self, id: &str) -> CowResult<()> {
        self.permissions.delete(id).await
    }

    async fn workspace_policy(&self) -> CowResult<WorkspacePolicy> {
        self.permissions.policy().await
    }

    async fn set_bypass_critical(
        &self,
        bypass_critical: BypassCritical,
    ) -> CowResult<WorkspacePolicy> {
        self.permissions.set_bypass_critical(bypass_critical).await
    }

    async fn pending_approvals(&self) -> CowResult<Vec<Approval>> {
        self.approvals.pending_for_workspace().await
    }

    async fn decide_approval(
        &self,
        approval_id: &ApprovalId,
        approved: bool,
    ) -> CowResult<Approval> {
        let status = if approved {
            ApprovalStatus::Approved
        } else {
            ApprovalStatus::Rejected
        };
        self.approvals
            .decide(approval_id, status, &self.session.user.id.0)
            .await
    }

    async fn decide_approval_for_session(
        &self,
        approval_id: &ApprovalId,
        approved: bool,
    ) -> CowResult<Approval> {
        let status = if approved {
            ApprovalStatus::Approved
        } else {
            ApprovalStatus::Rejected
        };
        let (approval, _remembered) = self
            .approvals
            .decide_for_session(approval_id, status, &self.session.user.id.0)
            .await?;
        Ok(approval)
    }

    async fn session_decisions(&self) -> CowResult<Vec<SessionDecisionView>> {
        Ok(self
            .session_decisions
            .entries()
            .into_iter()
            .map(|entry| SessionDecisionView {
                key: entry.key,
                decision: entry.decision,
            })
            .collect())
    }

    async fn clear_session_decisions(&self) -> CowResult<()> {
        self.session_decisions.clear();
        Ok(())
    }

    async fn list_templates(&self) -> CowResult<Vec<TemplateDocument>> {
        self.templates.list().await
    }

    async fn get_template(&self, id: &str) -> CowResult<Option<TemplateDocument>> {
        self.templates.get(id).await
    }

    async fn save_template(&self, document: &TemplateDocument) -> CowResult<()> {
        self.templates.save(document).await
    }

    async fn delete_template(&self, id: &str) -> CowResult<()> {
        self.templates.delete(id).await
    }

    async fn import_template(&self, json: &str) -> CowResult<TemplateDocument> {
        self.templates.import_json(json).await
    }

    async fn export_template(&self, id: &str) -> CowResult<String> {
        let document = self
            .templates
            .get(id)
            .await?
            .ok_or_else(|| CowError::Config(format!("template '{id}' was not found")))?;
        TemplateService::export_json(&document)
    }

    async fn instantiate_agents(&self, template_id: &str) -> CowResult<Vec<AgentProfile>> {
        self.templates
            .instantiate_agents(&self.session.workspace.id, template_id)
            .await
    }

    async fn request_task_worktree(
        &self,
        task_id: &TaskId,
        project_id: &str,
        project_path: &str,
        base_branch: &str,
    ) -> CowResult<TaskWorktree> {
        self.request_worktree(task_id, project_id, project_path, base_branch)
            .await
    }

    async fn set_worktree_status_comment(
        &self,
        task_id: &TaskId,
        comment: &str,
    ) -> CowResult<TaskWorktree> {
        self.worktrees.set_status_comment(task_id, comment).await
    }

    async fn list_agents(&self) -> CowResult<Vec<AgentProfile>> {
        self.store.list_agents(&self.session.workspace.id).await
    }

    async fn update_agent(&self, update: &AgentUpdate) -> CowResult<AgentProfile> {
        self.agents
            .update_agent(&self.session.workspace.id, update)
            .await
    }

    async fn list_members(&self) -> CowResult<Vec<MemberView>> {
        // One person, and the membership row bootstrap wrote says so. Reading
        // it beats returning an empty list, which would look like a workspace
        // nobody can be in.
        let mut members = Vec::new();
        for membership in self.store.list_members(&self.session.workspace.id).await? {
            let Some(user) = self.store.get_user(&membership.user_id).await? else {
                continue;
            };
            members.push(MemberView {
                user_id: user.id,
                name: user.name,
                email: user.email,
                role: membership.role,
                // There is nobody else here to manage.
                manageable: false,
            });
        }
        Ok(members)
    }

    async fn set_member_role(&self, user_id: &UserId, role: Role) -> CowResult<MemberView> {
        // A local workspace has exactly one member, so changing a role is never
        // a thing to do here: refusing names the reason instead of pretending.
        let _ = (user_id, role);
        Err(no_members_to_manage())
    }

    async fn remove_member(&self, user_id: &UserId) -> CowResult<()> {
        let _ = user_id;
        Err(no_members_to_manage())
    }

    async fn list_invites(&self) -> CowResult<Vec<InviteView>> {
        // Unlike the writes below, an empty list is true: nobody is invited to
        // a workspace with one person in it.
        Ok(Vec::new())
    }

    async fn create_invite(&self, role: Role) -> CowResult<InviteGrant> {
        let _ = role;
        Err(no_invites())
    }

    async fn revoke_invite(&self, invite_id: &str) -> CowResult<()> {
        let _ = invite_id;
        Err(no_invites())
    }

    async fn accept_invite(&self, token: &str) -> CowResult<RemoteWorkspace> {
        let _ = token;
        Err(no_invites())
    }

    async fn list_integrations(&self) -> CowResult<Vec<IntegrationView>> {
        let records = self
            .store
            .list_integrations(&self.session.workspace.id)
            .await?;
        let mut views = Vec::with_capacity(records.len());
        for record in records {
            views.push(IntegrationView {
                supported: supported_locally(record.kind),
                binding_count: self
                    .store
                    .list_integration_bindings(&record.id)
                    .await?
                    .len(),
                id: record.id,
                workspace_id: record.workspace_id.0,
                kind: record.kind,
                label: record.label,
                created_at: record.created_at,
                revoked_at: record.revoked_at,
            });
        }
        Ok(views)
    }

    async fn create_integration(
        &self,
        request: &NewIntegrationRequest,
    ) -> CowResult<IntegrationView> {
        let label = request.label.trim();
        if label.is_empty() {
            return Err(CowError::Config("an integration needs a label".into()));
        }
        if !request.config.is_object() {
            return Err(CowError::Config(
                "config must be a JSON object; its shape depends on the adapter".into(),
            ));
        }
        let new = NewIntegration::new(
            &self.session.workspace.id,
            request.kind,
            label,
            request.config.to_string(),
        );
        self.store.create_integration(&new).await?;
        let record = self
            .store
            .get_integration(&new.id)
            .await?
            .ok_or_else(|| CowError::NotFound("the integration was not found".into()))?;
        Ok(IntegrationView {
            supported: supported_locally(record.kind),
            binding_count: 0,
            id: record.id,
            workspace_id: record.workspace_id.0,
            kind: record.kind,
            label: record.label,
            created_at: record.created_at,
            revoked_at: record.revoked_at,
        })
    }

    async fn revoke_integration(&self, id: &IntegrationId) -> CowResult<()> {
        let Some(record) = self.store.get_integration(id).await? else {
            return Err(CowError::NotFound("the integration was not found".into()));
        };
        if record.workspace_id != self.session.workspace.id {
            return Err(CowError::NotFound("the integration was not found".into()));
        }
        self.store.revoke_integration(id).await?;
        Ok(())
    }

    async fn list_integration_bindings(&self, id: &IntegrationId) -> CowResult<Vec<BindingView>> {
        let bindings = self.store.list_integration_bindings(id).await?;
        let mut views = Vec::with_capacity(bindings.len());
        for binding in bindings {
            views.push(self.binding_view_with_askers(binding).await?);
        }
        Ok(views)
    }

    async fn bind_integration_channel(
        &self,
        id: &IntegrationId,
        binding: &NewBinding,
    ) -> CowResult<BindingView> {
        let Some(record) = self.store.get_integration(id).await? else {
            return Err(CowError::NotFound("the integration was not found".into()));
        };
        if record.workspace_id != self.session.workspace.id {
            return Err(CowError::NotFound("the integration was not found".into()));
        }
        let external_id = binding.external_id.trim();
        if external_id.is_empty() {
            return Err(CowError::Config(
                "a binding needs the platform's conversation id".into(),
            ));
        }
        // A binding is a write path into a channel, so it may only point at a
        // channel this workspace owns.
        let channel_workspace = self.store.channel_workspace(&binding.channel_id).await?;
        if channel_workspace.as_ref() != Some(&self.session.workspace.id) {
            return Err(CowError::NotFound("the channel was not found".into()));
        }
        if let Some(agent_id) = &binding.agent_id {
            if !self
                .store
                .agent_in_workspace(agent_id, &self.session.workspace.id)
                .await?
            {
                return Err(CowError::NotFound("the agent was not found".into()));
            }
        }

        let stored = IntegrationBinding {
            integration_id: id.clone(),
            external_id: external_id.to_string(),
            channel_id: binding.channel_id.clone(),
            agent_id: binding.agent_id.clone(),
        };
        self.store.bind_integration_channel(&stored).await?;
        self.binding_view_with_askers(stored).await
    }

    async fn unbind_integration_channel(
        &self,
        id: &IntegrationId,
        external_id: &str,
    ) -> CowResult<()> {
        if !self
            .store
            .unbind_integration_channel(id, external_id)
            .await?
        {
            return Err(CowError::NotFound("the binding was not found".into()));
        }
        Ok(())
    }

    async fn list_integration_askers(
        &self,
        id: &IntegrationId,
        external_id: &str,
    ) -> CowResult<Vec<AskerView>> {
        self.require_binding(id, external_id).await?;
        self.asker_views(&self.session.workspace.id, id, external_id)
            .await
    }

    async fn add_integration_asker(
        &self,
        id: &IntegrationId,
        external_id: &str,
        user_id: &UserId,
    ) -> CowResult<Vec<AskerView>> {
        self.require_binding(id, external_id).await?;
        self.require_workspace_member(user_id).await?;
        self.store
            .add_integration_asker(id, external_id, user_id)
            .await?;
        self.asker_views(&self.session.workspace.id, id, external_id)
            .await
    }

    async fn remove_integration_asker(
        &self,
        id: &IntegrationId,
        external_id: &str,
        user_id: &UserId,
    ) -> CowResult<Vec<AskerView>> {
        self.require_binding(id, external_id).await?;
        let owner = self.store.first_owner(&self.session.workspace.id).await?;
        if owner.as_ref() == Some(user_id) {
            return Err(CowError::Config(
                "the workspace owner always may ask and cannot be removed".into(),
            ));
        }
        if !self
            .store
            .remove_integration_asker(id, external_id, user_id)
            .await?
        {
            return Err(CowError::NotFound("that asker was not on the list".into()));
        }
        self.asker_views(&self.session.workspace.id, id, external_id)
            .await
    }

    async fn list_automations(&self) -> CowResult<Vec<Automation>> {
        self.automations.list(&self.session.workspace.id).await
    }

    async fn get_automation(&self, id: &AutomationId) -> CowResult<Option<Automation>> {
        match self.automations.get(id).await? {
            Some(automation) if automation.workspace_id == self.session.workspace.id => {
                Ok(Some(automation))
            }
            _ => Ok(None),
        }
    }

    async fn create_automation(&self, new: &NewAutomation) -> CowResult<Automation> {
        self.automations
            .create(
                &self.session.workspace.id,
                new.clone(),
                self.session.user.id.0.clone(),
            )
            .await
    }

    async fn update_automation(
        &self,
        id: &AutomationId,
        update: &AutomationUpdate,
    ) -> CowResult<Automation> {
        self.require_automation(id).await?;
        self.automations.update(id, update).await
    }

    async fn delete_automation(&self, id: &AutomationId) -> CowResult<()> {
        self.require_automation(id).await?;
        self.automations.delete(id).await
    }

    async fn list_automation_runs(
        &self,
        id: &AutomationId,
        limit: u32,
    ) -> CowResult<Vec<AutomationRun>> {
        self.require_automation(id).await?;
        self.automations.runs(id, limit).await
    }

    async fn run_automation_now(&self, id: &AutomationId) -> CowResult<AutomationRun> {
        self.require_automation(id).await?;
        self.automation_engine().run_now(id).await
    }

    /// A local workspace charges nobody, so its wallet is always free.
    ///
    /// Answering rather than erroring keeps the credits screen's code path one
    /// shape; the desktop hides the screen in local mode because the wallet it
    /// draws has no meaning there.
    async fn credit(&self, _limit: u32, _offset: u32) -> CowResult<CreditStatement> {
        Ok(CreditStatement {
            credit: CreditView::free(),
            total: 0,
            entries: Vec::new(),
        })
    }

    /// There is no wallet to top up locally, and saying so is clearer than
    /// pretending a code was applied.
    async fn redeem_code(&self, _code: &str) -> CowResult<CreditView> {
        Err(CowError::Config(
            "a local workspace has no credit to redeem".into(),
        ))
    }
}

fn binding_view(binding: IntegrationBinding) -> BindingView {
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
fn supported_locally(_kind: cowbot_core::integration::IntegrationKind) -> bool {
    false
}

/// Why a local workspace cannot manage its membership.
///
/// It has one person, so there is no role to change and nobody to remove.
/// Reporting that is more useful than a silent success over a set of one.
fn no_members_to_manage() -> CowError {
    CowError::Config(
        "a local workspace has one person, so there are no roles or removals to make; \
         connect to a server workspace to manage members"
            .into(),
    )
}

/// Why a local workspace cannot send or redeem invitations.
fn no_invites() -> CowError {
    CowError::Config(
        "a local workspace has one person and no server to join it, so invitations need \
         a server workspace"
            .into(),
    )
}

fn parse_worktree_options(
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
fn resolve_worktree_project(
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

#[cfg(test)]
mod tests {
    use super::*;
    use cowbot_core::agent::AgentId;
    use cowbot_core::approval::{Approval, ApprovalLevel, ApprovalStatus};
    use cowbot_core::assignment::{
        AssignmentEventKind, AssignmentMode, AssignmentOrigin, ReplyMode,
    };
    use cowbot_core::conversation::{ConversationMode, RouteSource};
    use cowbot_core::integration::IntegrationKind;
    use cowbot_core::run::RunStatus;
    use cowbot_core::task::{Task, TaskStatus};
    use cowbot_llm::MockLlmProvider;
    use serde_json::json;

    #[tokio::test]
    async fn a_local_client_creates_lists_and_retires_an_integration() {
        let store = Store::connect_in_memory().await.unwrap();
        let client = LocalClient::initialize(store, EventBus::default_bus())
            .await
            .unwrap();

        let created = client
            .create_integration(&NewIntegrationRequest {
                kind: IntegrationKind::Slack,
                label: "Support bot".into(),
                config: json!({ "bot_token": "xoxb-secret" }),
            })
            .await
            .unwrap();
        assert_eq!(created.label, "Support bot");
        // A local workspace starts no integration, so it must not claim it can.
        assert!(!created.supported);

        let listed = client.list_integrations().await.unwrap();
        assert_eq!(listed.len(), 1);

        client.revoke_integration(&created.id).await.unwrap();
        let listed = client.list_integrations().await.unwrap();
        assert!(listed[0].revoked_at.is_some());
    }

    #[tokio::test]
    async fn a_local_client_refuses_a_configuration_that_is_not_an_object() {
        let store = Store::connect_in_memory().await.unwrap();
        let client = LocalClient::initialize(store, EventBus::default_bus())
            .await
            .unwrap();

        let error = client
            .create_integration(&NewIntegrationRequest {
                kind: IntegrationKind::Telegram,
                label: "Bot".into(),
                config: json!("not an object"),
            })
            .await
            .unwrap_err();
        assert!(error.to_string().contains("JSON object"));
    }

    #[tokio::test]
    async fn a_local_client_binds_and_unbinds_a_conversation() {
        let store = Store::connect_in_memory().await.unwrap();
        let client = LocalClient::initialize(store, EventBus::default_bus())
            .await
            .unwrap();
        let workspace_id = client.session().await.unwrap().workspace.id;
        let channel = client.create_channel("support", "").await.unwrap();

        let integration = client
            .create_integration(&NewIntegrationRequest {
                kind: IntegrationKind::Mattermost,
                label: "Bot".into(),
                config: json!({}),
            })
            .await
            .unwrap();

        let binding = client
            .bind_integration_channel(
                &integration.id,
                &NewBinding {
                    external_id: "town-square".into(),
                    channel_id: channel.id.clone(),
                    agent_id: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(binding.external_id, "town-square");
        assert_eq!(binding.channel_id, channel.id);

        let listed = client
            .list_integration_bindings(&integration.id)
            .await
            .unwrap();
        assert_eq!(listed.len(), 1);

        client
            .unbind_integration_channel(&integration.id, "town-square")
            .await
            .unwrap();
        assert!(client
            .list_integration_bindings(&integration.id)
            .await
            .unwrap()
            .is_empty());
        let _ = workspace_id;
    }

    #[tokio::test]
    async fn a_local_client_manages_a_bindings_asker_list() {
        let store = Store::connect_in_memory().await.unwrap();
        let client = LocalClient::initialize(store, EventBus::default_bus())
            .await
            .unwrap();
        let workspace_id = client.session.workspace.id.clone();
        let integration = client
            .create_integration(&NewIntegrationRequest {
                kind: IntegrationKind::Slack,
                label: "Bot".into(),
                config: json!({ "bot_token": "xoxb-secret" }),
            })
            .await
            .unwrap();
        let channel = client.create_channel("support", "").await.unwrap();
        let binding = client
            .bind_integration_channel(
                &integration.id,
                &NewBinding {
                    external_id: "C024".into(),
                    channel_id: channel.id.clone(),
                    agent_id: None,
                },
            )
            .await
            .unwrap();
        // The owner is listed first and is the only default asker.
        assert_eq!(binding.askers.len(), 1);
        assert!(binding.askers[0].owner);
        assert_eq!(binding.askers[0].user_id, client.session.user.id);

        // A second member can be added and removed.
        let member = cowbot_core::identity::User::new("Grace", "grace@example.test", "");
        client.store.create_user(&member).await.unwrap();
        client
            .store
            .add_member(&cowbot_core::identity::Membership::new(
                member.id.clone(),
                workspace_id,
                cowbot_core::identity::Role::Member,
            ))
            .await
            .unwrap();
        let listed = client
            .add_integration_asker(&integration.id, "C024", &member.id)
            .await
            .unwrap();
        assert_eq!(listed.len(), 2);
        let grace = listed
            .iter()
            .find(|asker| asker.user_id == member.id)
            .expect("the added asker is listed");
        assert_eq!(grace.name, "Grace");
        assert!(!grace.owner);

        // The owner cannot be removed.
        let error = client
            .remove_integration_asker(&integration.id, "C024", &client.session.user.id)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("owner"), "{error}");

        let listed = client
            .remove_integration_asker(&integration.id, "C024", &member.id)
            .await
            .unwrap();
        assert_eq!(listed.len(), 1);
        assert!(listed[0].owner);
    }

    #[tokio::test]
    async fn a_local_client_refuses_to_bind_another_workspaces_channel() {
        let store = Store::connect_in_memory().await.unwrap();
        let client = LocalClient::initialize(store, EventBus::default_bus())
            .await
            .unwrap();

        let other = cowbot_core::identity::Workspace::new("Other");
        client.store.create_workspace(&other).await.unwrap();
        let foreign = Channel::new("theirs", "");
        client
            .store
            .create_channel(&other.id, &foreign)
            .await
            .unwrap();

        let integration = client
            .create_integration(&NewIntegrationRequest {
                kind: IntegrationKind::Feishu,
                label: "Bot".into(),
                config: json!({}),
            })
            .await
            .unwrap();

        let error = client
            .bind_integration_channel(
                &integration.id,
                &NewBinding {
                    external_id: "oc_123".into(),
                    channel_id: foreign.id,
                    agent_id: None,
                },
            )
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("channel was not found"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn initialize_expires_orphaned_approvals() {
        let store = Store::connect_in_memory().await.unwrap();
        store.migrate().await.unwrap();
        let context = bootstrap_local(&store).await.unwrap();
        let task = Task::new("Pending approval", "Output");
        store
            .create_task(&context.workspace.id, None, &task)
            .await
            .unwrap();
        let approval = Approval::new(task.id.clone(), "call-1");
        store.create_approval(&approval).await.unwrap();

        let client = LocalClient::initialize(store.clone(), EventBus::default_bus())
            .await
            .unwrap();

        assert!(store
            .list_pending_approvals(&task.id)
            .await
            .unwrap()
            .is_empty());
        let stored = store.get_approval(&approval.id).await.unwrap().unwrap();
        assert_eq!(stored.status, ApprovalStatus::Expired);
        assert_eq!(client.session().await.unwrap().user.name, "Local Owner");
    }

    #[tokio::test]
    async fn client_lists_and_decides_pending_approvals() {
        let store = Store::connect_in_memory().await.unwrap();
        let client = LocalClient::initialize(store, EventBus::default_bus())
            .await
            .unwrap();
        let workspace_id = client.session().await.unwrap().workspace.id;
        let task = Task::new("Approval task", "Output");
        client
            .store
            .create_task(&workspace_id, None, &task)
            .await
            .unwrap();
        let approval = Approval::new(task.id.clone(), "call-1");
        client.store.create_approval(&approval).await.unwrap();

        let pending = client.pending_approvals().await.unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, approval.id);

        let decided = client.decide_approval(&approval.id, true).await.unwrap();
        assert_eq!(decided.status, ApprovalStatus::Approved);
        assert_eq!(
            decided.decided_by,
            Some(client.session().await.unwrap().user.id.0)
        );
        assert!(client.pending_approvals().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn client_reads_run_and_audit_history() {
        let store = Store::connect_in_memory().await.unwrap();
        let client = LocalClient::initialize(store, EventBus::default_bus())
            .await
            .unwrap();
        let session = client.session().await.unwrap();
        let workspace_id = session.workspace.id;
        let agent = AgentId::new("agent-1");

        let task = Task::new("History task", "Output");
        client
            .store
            .create_task(&workspace_id, None, &task)
            .await
            .unwrap();
        let assignment = Assignment::new_root(
            task.id.clone(),
            AssignmentOrigin::User,
            AssignmentRequester::User(session.user.id.0.clone()),
            agent.clone(),
            AssignmentMode::Work,
            ReplyMode::Resume,
            ApprovalLevel::Ask,
        );
        client.store.create_assignment(&assignment).await.unwrap();

        let run = Run::new(task.id.clone(), agent);
        client.store.create_run(&run).await.unwrap();
        client
            .store
            .update_run_status(&run.id, RunStatus::Completed, None)
            .await
            .unwrap();

        let mut record = ToolCallRecord::new(
            run.id.clone(),
            "read_file",
            json!({ "path": "src/main.rs" }),
        );
        record.result = Some(json!({ "success": true, "output": "ok" }));
        client.store.record_tool_call(&record).await.unwrap();

        client
            .store
            .append_audit_event(&AuditEvent::new(
                workspace_id.clone(),
                "system",
                "test.action",
                "target",
            ))
            .await
            .unwrap();

        let runs = client.list_runs(&task.id).await.unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].status, RunStatus::Completed);
        assert_eq!(client.get_run(&run.id).await.unwrap().unwrap().id, run.id);

        let calls = client.list_tool_calls(&run.id).await.unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].id, record.id);

        let events = client.list_assignment_events(&assignment.id).await.unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, AssignmentEventKind::Enqueued);

        let audit = client.list_audit_events(10, None).await.unwrap();
        assert!(audit.iter().any(|event| event.action == "test.action"));
    }

    #[tokio::test]
    async fn workspace_package_round_trips_into_a_new_database() {
        let client = LocalClient::open_in_memory().await.unwrap();
        client.create_channel("general", "General").await.unwrap();
        let bytes = client.export_workspace().await.unwrap();

        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("imported.db");
        let (imported, summary) = LocalClient::create_from_package(&path, &bytes)
            .await
            .unwrap();

        assert_eq!(summary.channels, 1);
        assert!(summary.workspace_name.ends_with("(imported)"));

        let session = imported.session().await.unwrap();
        assert_eq!(session.workspace.id.0, summary.workspace_id);
        assert_eq!(session.workspace.name, summary.workspace_name);

        let channels = imported.list_channels().await.unwrap();
        assert!(channels.iter().any(|channel| channel.name == "general"));
    }

    #[tokio::test]
    async fn update_agent_roundtrips_through_the_client() {
        let client = LocalClient::open_in_memory().await.unwrap();
        let added = client
            .instantiate_agents("builtin-general-assistant")
            .await
            .unwrap();
        let agent = added.first().unwrap();

        let updated = client
            .update_agent(&AgentUpdate {
                id: agent.id.clone(),
                name: "chief".to_string(),
                role: "Chief of Staff".to_string(),
                tools: vec!["read_file".to_string()],
                avatar: None,
            })
            .await
            .unwrap();
        assert_eq!(updated.name, "chief");

        let channels = client.list_channels().await.unwrap();
        assert!(channels.iter().any(|channel| {
            channel.agent_id.as_ref() == Some(&agent.id) && channel.name == "chief"
        }));
    }

    #[tokio::test]
    async fn a_local_workspace_reports_its_one_person_and_no_invitations() {
        let client = LocalClient::open_in_memory().await.unwrap();

        let session = client.session().await.unwrap();
        assert_eq!(session.role, Role::Owner);
        assert_eq!(
            session.grantable_roles,
            vec![Role::Owner, Role::Admin, Role::Member]
        );

        // The membership row bootstrap wrote is a real answer, not an empty
        // list: there is a person here, and the screen may say so.
        let members = client.list_members().await.unwrap();
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].role, Role::Owner);
        assert_eq!(members[0].email, "local@cowbot.local");

        // No invitations is true; minting one is not something to pretend.
        assert!(client.list_invites().await.unwrap().is_empty());
        let error = client
            .create_invite(Role::Member)
            .await
            .expect_err("a local workspace has no server to invite into");
        assert!(
            error.to_string().contains("server workspace"),
            "got {error}"
        );
        let error = client
            .set_member_role(&members[0].user_id, Role::Admin)
            .await
            .expect_err("the one member is already the owner");
        assert!(
            error.to_string().contains("no roles or removals"),
            "got {error}"
        );
    }

    #[tokio::test]
    async fn channel_management_roundtrips_through_the_client() {
        let client = LocalClient::open_in_memory().await.unwrap();
        let channel = client.create_channel("general", "").await.unwrap();
        assert!(!channel.pinned);

        let renamed = client
            .rename_channel(&channel.id, "ops", "Operations")
            .await
            .unwrap();
        assert_eq!(renamed.name, "ops");
        assert_eq!(renamed.topic, "Operations");

        let pinned = client.set_channel_pinned(&channel.id, true).await.unwrap();
        assert!(pinned.pinned);

        client.post_message(&channel.id, "hello").await.unwrap();
        assert_eq!(client.clear_channel_messages(&channel.id).await.unwrap(), 1);

        client.delete_channel(&channel.id).await.unwrap();
        assert!(client.list_channels().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn ensure_main_agent_creates_cowbot_with_a_direct_conversation() {
        let client = LocalClient::open_in_memory().await.unwrap();

        let added = client.ensure_main_agent().await.unwrap();
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].name, "CowBot");

        let channels = client.list_channels().await.unwrap();
        assert_eq!(channels.len(), 1);
        assert_eq!(channels[0].agent_id.as_ref(), Some(&added[0].id));

        assert!(client.ensure_main_agent().await.unwrap().is_empty());
        assert_eq!(client.list_agents().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn ensure_agent_channels_provisions_one_conversation_per_agent() {
        let store = Store::connect_in_memory().await.unwrap();
        store.migrate().await.unwrap();
        let context = bootstrap_local(&store).await.unwrap();
        let agent = AgentProfile::new("Planner", "Architect", "Plan", "Careful");
        store
            .upsert_agent(&context.workspace.id, &agent)
            .await
            .unwrap();

        let client = LocalClient::initialize(store, EventBus::default_bus())
            .await
            .unwrap();

        let channels = client.ensure_agent_channels().await.unwrap();
        assert_eq!(channels.len(), 1);
        assert_eq!(channels[0].agent_id.as_ref(), Some(&agent.id));

        let again = client.ensure_agent_channels().await.unwrap();
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].id, channels[0].id);
    }

    #[tokio::test]
    async fn worktree_operations_roundtrip_through_the_client() {
        use cowbot_core::worktree::WorktreeStatus;

        let client = LocalClient::open_in_memory().await.unwrap();
        let workspace_id = client.session().await.unwrap().workspace.id;

        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "-b", "main"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);
        // Never sign: this repository is a throwaway, and a hardware-backed
        // signing key is another machine's business.
        git(&["config", "commit.gpgsign", "false"]);
        std::fs::write(repo.join("README.md"), "initial\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-m", "initial"]);

        let task = Task::new("Client worktree", "Output");
        client
            .store
            .create_task(&workspace_id, None, &task)
            .await
            .unwrap();

        let requested = client
            .request_worktree(&task.id, "project-1", repo.to_str().unwrap(), "main")
            .await
            .unwrap();
        assert_eq!(requested.status, WorktreeStatus::Requested);

        let ready = client.prepare_worktree(&task.id).await.unwrap();
        assert_eq!(ready.status, WorktreeStatus::Ready);
        assert_eq!(
            client
                .task_worktree(&task.id)
                .await
                .unwrap()
                .unwrap()
                .branch,
            ready.branch
        );

        let diff = client.worktree_diff(&task.id).await.unwrap();
        assert!(diff.status.is_empty());
        assert!(!diff.truncated);
        assert_eq!(client.list_worktrees().await.unwrap().len(), 1);

        let removed = client.discard_worktree(&task.id).await.unwrap();
        assert_eq!(removed.status, WorktreeStatus::Removed);
        assert!(!std::path::Path::new(&ready.worktree_path).exists());
    }

    #[tokio::test]
    async fn new_workspace_databases_use_the_requested_name() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("team.db");

        let client = LocalClient::create_workspace_database(&path, "Team Workspace")
            .await
            .unwrap();
        let session = client.session().await.unwrap();

        assert_eq!(session.workspace.name, "Team Workspace");
        assert_eq!(session.user.name, "Local Owner");
        assert!(client.list_channels().await.unwrap().is_empty());
        assert!(LocalClient::create_workspace_database(&path, "  ")
            .await
            .is_err());
    }

    #[tokio::test]
    async fn conversation_operations_roundtrip_through_the_client() {
        let client = LocalClient::open_in_memory().await.unwrap();
        let added = client
            .instantiate_agents("builtin-general-assistant")
            .await
            .unwrap();
        let agent = added.first().unwrap();

        let channel = client
            .create_conversation(&NewConversation::single(
                Some("Design review".to_string()),
                agent.id.clone(),
                Some("provider-1".to_string()),
                "mock-model",
            ))
            .await
            .unwrap();
        assert_eq!(
            channel.kind,
            cowbot_core::conversation::ChannelKind::Conversation
        );
        assert_eq!(
            client.get_channel(&channel.id).await.unwrap().unwrap().kind,
            cowbot_core::conversation::ChannelKind::Conversation
        );

        let settings = client.conversation_settings(&channel.id).await.unwrap();
        assert_eq!(settings.model, "mock-model");
        assert_eq!(settings.provider_id.as_deref(), Some("provider-1"));
        assert!(!settings.auto_compact);

        let updated = client
            .update_conversation_settings(
                &channel.id,
                &cowbot_core::conversation::ConversationSettingsUpdate {
                    auto_compact: Some(true),
                    compact_threshold: Some(70),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(updated.auto_compact);
        assert_eq!(updated.compact_threshold, 70);

        let message = client
            .post_message(&channel.id, "hello there")
            .await
            .unwrap();
        let report = client
            .reply_to_mentions(
                &channel.id,
                &message,
                Arc::new(MockLlmProvider::echo()),
                ToolRegistry::new(),
                "mock-model",
                ChannelTurnOptions::default(),
            )
            .await
            .unwrap();
        assert_eq!(report.agents, vec![agent.id.clone()]);

        let context = client.conversation_context(&channel.id).await.unwrap();
        assert_eq!(context.agent_id, agent.id);
        assert_eq!(context.projection.active_entries, 2);
        assert!(context.projection.total_tokens() > 0);

        let cleared = client
            .clear_conversation_context(&channel.id)
            .await
            .unwrap();
        assert!(cleared >= 2);
        let context = client.conversation_context(&channel.id).await.unwrap();
        assert_eq!(context.projection.active_entries, 0);
    }

    #[tokio::test]
    async fn group_conversations_roundtrip_through_the_client() {
        let client = LocalClient::open_in_memory().await.unwrap();
        let agents = client
            .instantiate_agents("builtin-software-team")
            .await
            .unwrap();
        assert!(
            agents.len() >= 2,
            "the software team template needs two agents"
        );
        let participants = vec![agents[0].id.clone(), agents[1].id.clone()];

        let channel = client
            .create_conversation(&NewConversation {
                title: Some("Build crew".to_string()),
                agent_ids: participants.clone(),
                provider_id: Some("provider-1".to_string()),
                model: "mock-model".to_string(),
                router_enabled: false,
                default_responder: Some(participants[1].clone()),
                worktree_project_id: None,
            })
            .await
            .unwrap();
        assert!(channel.is_conversation());

        let settings = client.conversation_settings(&channel.id).await.unwrap();
        assert_eq!(settings.mode, ConversationMode::Group);
        assert_eq!(settings.default_responder.as_ref(), Some(&participants[1]));

        let stored = client
            .list_conversation_participants(&channel.id)
            .await
            .unwrap();
        assert_eq!(
            stored
                .iter()
                .map(|participant| participant.agent_id.clone())
                .collect::<Vec<_>>(),
            participants
        );
        assert_eq!(
            stored
                .iter()
                .map(|participant| participant.position)
                .collect::<Vec<_>>(),
            vec![0, 1]
        );

        let summaries = client.list_conversation_summaries().await.unwrap();
        let summary = summaries
            .iter()
            .find(|summary| summary.channel.id == channel.id)
            .expect("the group conversation is summarized");
        assert_eq!(summary.participants.len(), 2);
        assert_eq!(summary.settings.mode, ConversationMode::Group);

        let message = client
            .post_message(&channel.id, "@team status")
            .await
            .unwrap();
        let report = client
            .reply_to_mentions(
                &channel.id,
                &message,
                Arc::new(MockLlmProvider::echo()),
                ToolRegistry::new(),
                "mock-model",
                ChannelTurnOptions::default(),
            )
            .await
            .unwrap();
        assert_eq!(report.agents.len(), 2);
        assert_eq!(report.route, Some(RouteSource::Mention));

        let turns = client
            .list_conversation_turns(&channel.id, 10)
            .await
            .unwrap();
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].message_id, message.id);
        assert_eq!(turns[0].source, RouteSource::Mention);

        let cleared = client
            .clear_conversation_participant_context(&channel.id, &participants[0])
            .await
            .unwrap();
        assert!(cleared > 0);
        let cleared_branch = client
            .store
            .list_context_entries(&channel.id, &participants[0])
            .await
            .unwrap();
        assert!(cleared_branch.iter().all(|entry| entry.excluded));
        let other_branch = client
            .store
            .list_context_entries(&channel.id, &participants[1])
            .await
            .unwrap();
        assert!(other_branch.iter().any(|entry| !entry.excluded));
    }

    #[tokio::test]
    async fn run_existing_task_uses_its_assignee_and_captures_the_plan() {
        let store = Store::connect_in_memory().await.unwrap();
        let client = LocalClient::initialize(store, EventBus::default_bus())
            .await
            .unwrap();
        let session = client.session().await.unwrap();
        let workspace_id = session.workspace.id;
        let user_id = session.user.id.0;
        let profile = AgentProfile::new("Tester", "Engineer", "Ship", "Terse");
        client
            .store
            .upsert_agent(&workspace_id, &profile)
            .await
            .unwrap();

        let task = Task::new("Do the work", "Output").assign_to(profile.id.clone());
        client
            .store
            .create_task(&workspace_id, None, &task)
            .await
            .unwrap();
        let output = client
            .run_existing_task(
                &task,
                AgentInstance::new(
                    profile.clone(),
                    Arc::new(MockLlmProvider::echo()),
                    ToolRegistry::new(),
                    "mock-model",
                ),
                CrewRunOptions {
                    approval_level: ApprovalLevel::Ask,
                    ..CrewRunOptions::default()
                },
            )
            .await
            .unwrap();
        assert!(output.starts_with("Mock response to:"));
        let completed = client.store.get_task(&task.id).await.unwrap().unwrap();
        assert!(matches!(completed.status, TaskStatus::Completed { .. }));

        let plan_task = Task::new("Plan the work", "A plan").assign_to(profile.id.clone());
        client
            .store
            .create_task(&workspace_id, None, &plan_task)
            .await
            .unwrap();
        let queued = Assignment::new_root(
            plan_task.id.clone(),
            AssignmentOrigin::User,
            AssignmentRequester::User(user_id),
            profile.id.clone(),
            AssignmentMode::Work,
            ReplyMode::Resume,
            ApprovalLevel::Ask,
        );
        client.store.create_assignment(&queued).await.unwrap();
        client
            .run_existing_task(
                &plan_task,
                AgentInstance::new(
                    profile,
                    Arc::new(MockLlmProvider::echo()),
                    ToolRegistry::new(),
                    "mock-model",
                ),
                CrewRunOptions {
                    approval_level: ApprovalLevel::PlanOnly,
                    capture_plan_task: Some(plan_task.id.clone()),
                    ..CrewRunOptions::default()
                },
            )
            .await
            .unwrap();
        let planned = client.store.get_task(&plan_task.id).await.unwrap().unwrap();
        assert!(planned.plan.is_some());
        assert!(!planned.plan_approved);
        let updated = client
            .store
            .get_assignment(&queued.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(updated.approval_level, ApprovalLevel::PlanOnly);
    }

    #[tokio::test]
    async fn desktop_config_feeds_worktree_options_and_project_resolution() {
        let client = LocalClient::open_in_memory().await.unwrap();
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "-b", "main"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "commit.gpgsign", "false"]);
        std::fs::write(repo.join("README.md"), "initial\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-m", "initial"]);
        let repo = repo.canonicalize().unwrap();

        let config_path = root.path().join("config.json");
        let config = serde_json::json!({
            "version": 1,
            "projects": [{
                "id": "project-1",
                "name": "demo",
                "path": repo.to_str().unwrap(),
                "worktree_shared_dirs": ["node_modules"],
                "worktree_setup": "echo setup",
                "worktree_archive": "echo archive",
            }],
        });
        std::fs::write(&config_path, serde_json::to_string(&config).unwrap()).unwrap();
        client.set_worktree_config_path(config_path.clone());

        let options = parse_worktree_options(&config_path, "project-1", repo.to_str().unwrap());
        assert_eq!(options.shared_dirs, vec!["node_modules"]);
        assert_eq!(options.setup.as_deref(), Some("echo setup"));
        assert_eq!(options.archive.as_deref(), Some("echo archive"));
        let missing = parse_worktree_options(&config_path, "other", "/tmp/elsewhere");
        assert!(missing.shared_dirs.is_empty());
        let resolved = client
            .worktrees
            .resolve_project("demo")
            .expect("registered project resolves by name");
        assert_eq!(resolved.project_id, "project-1");
        assert_eq!(resolved.path, repo.to_str().unwrap());
        assert_eq!(resolved.base_branch, "main");
        assert!(client.worktrees.resolve_project("missing").is_none());

        // The status comment setter forwards through the Client trait.
        let workspace_id = client.session().await.unwrap().workspace.id;
        let task = Task::new("Comment worktree", "Output");
        client
            .store
            .create_task(&workspace_id, None, &task)
            .await
            .unwrap();
        client
            .request_worktree(&task.id, "project-1", repo.to_str().unwrap(), "main")
            .await
            .unwrap();
        client.prepare_worktree(&task.id).await.unwrap();
        let updated = client
            .set_worktree_status_comment(&task.id, "in-review")
            .await
            .unwrap();
        assert_eq!(updated.status_comment.as_deref(), Some("in-review"));
    }
}
