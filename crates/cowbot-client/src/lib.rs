//! Transport-neutral client boundary for CowBot.
//!
//! Local mode calls the core in-process; remote mode (`RemoteClient`) speaks to
//! `cowbot-server` over HTTP and WebSocket behind the same [`Client`] trait, so
//! the desktop UI and CLI never depend on storage or service types directly
//! (ADR-0001, ADR-0007, ADR-0045).

use async_trait::async_trait;
use cowbot_core::agent::{AgentId, AgentProfile};
use cowbot_core::approval::{Approval, ApprovalId, ApprovalLevel, BypassCritical, WorkspacePolicy};
use cowbot_core::assignment::{Assignment, AssignmentEvent, AssignmentId};
use cowbot_core::audit::AuditEvent;
pub use cowbot_core::automation::PrecheckOutcome;
use cowbot_core::automation::{
    Automation, AutomationId, AutomationPrecheck, AutomationRun, AutomationRunId, AutomationUpdate,
    NewAutomation,
};
use cowbot_core::channel::{Channel, ChannelId, ChannelMessage};
use cowbot_core::conversation::{
    ChannelParticipant, ConversationContext, ConversationSettings, ConversationSettingsUpdate,
    ConversationTurn, TurnId,
};
use cowbot_core::error::CowResult;
use cowbot_core::event::Event;
use cowbot_core::identity::{Role, UserId, Workspace};
use cowbot_core::integration::{IntegrationId, IntegrationKind};
use cowbot_core::memory::{MemoryEntry, MemorySettings, Note};
use cowbot_core::permission::{PermissionRule, RuleDecision};
use cowbot_core::prompt_snapshot::{
    PromptSnapshotDetail, PromptSnapshotSettings, PromptSnapshotSummary,
};
use cowbot_core::run::{Run, RunId, ToolCallRecord};
use cowbot_core::task::{Task, TaskId};
use cowbot_core::template::TemplateDocument;
use cowbot_core::tool::ToolDefinition;
use cowbot_core::usage::{UsageGroupBy, UsageRange, UsageReport};
use cowbot_core::worktree::TaskWorktree;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

mod local;
mod remote;

pub use cowbot_package::MAX_PACKAGE_BYTES;
pub use cowbot_service::{
    AgentUpdate, ConversationPreview, MemoryFilter, MemorySave, MemorySettingsUpdate, MemoryUpdate,
    NewMemory, NoteSave, RecalledMemory, TaskRunPreview,
};
pub use local::{
    database_schema, latest_database_schema_version, DatabaseSchema, LocalAutomationRuntime,
    LocalClient,
};
pub use remote::RemoteClient;

/// User identity as seen by the client.
///
/// Credentials never cross this boundary; a remote implementation receives a
/// session token instead of a password hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClientUser {
    pub id: UserId,
    pub name: String,
    pub email: String,
    /// A `data:` URL, or empty for no avatar. Normalised by `cowbot_core`.
    #[serde(default)]
    pub avatar: String,
}

/// The authenticated user and workspace a client operates in.
#[derive(Debug, Clone, Serialize)]
pub struct ClientSession {
    pub user: ClientUser,
    pub workspace: Workspace,
    /// What this account may do in `workspace`.
    ///
    /// A local workspace has one person at [`Role::Owner`], which is what
    /// `bootstrap_local_named` writes, so this is a real answer in both modes
    /// rather than a server-only field.
    pub role: Role,
    /// The roles [`ClientSession::role`] may hand out, strongest first.
    ///
    /// The screen hides the member list from a plain member and offers only
    /// these roles in a picker; both come from the server, so neither is a
    /// second copy of the policy.
    pub grantable_roles: Vec<Role>,
}

/// A workspace a remote account can enter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RemoteWorkspace {
    pub id: String,
    pub name: String,
    pub role: Role,
}

/// One member of the current workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MemberView {
    pub user_id: UserId,
    pub name: String,
    pub email: String,
    pub role: Role,
    /// Whether this caller may change or remove them.
    ///
    /// The server weighs the caller's role against this one, so the screen does
    /// not have to — and a "last owner" refusal can still arrive on top of a
    /// `true`, which is worth showing rather than predicting.
    pub manageable: bool,
}

/// An invitation that has not been redeemed yet. The token is not part of it:
/// the server keeps only a hash and returns the plain token exactly once, when
/// the invitation is created.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InviteView {
    pub id: String,
    pub role: Role,
    pub expires_at: chrono::DateTime<chrono::Utc>,
}

/// A freshly created invitation, including the token to hand out.
///
/// This is the only time the token exists outside the person it is given to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InviteGrant {
    pub id: String,
    pub role: Role,
    pub expires_at: chrono::DateTime<chrono::Utc>,
    pub token: String,
}

/// One remembered session approval decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionDecisionView {
    pub key: String,
    pub decision: String,
}

/// The account's prepaid wallet (ADR-0077).
///
/// A deployment that charges nothing answers [`CreditView::free`], so the same
/// screen works in local mode: nothing to top up, and sending always allowed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CreditView {
    pub balance_usd: f64,
    pub reserved_usd: f64,
    pub available_usd: f64,
    pub can_call: bool,
}

impl CreditView {
    /// The answer for a wallet that is never charged.
    pub fn free() -> Self {
        Self {
            balance_usd: 0.0,
            reserved_usd: 0.0,
            available_usd: 0.0,
            can_call: true,
        }
    }
}

/// One movement of credit, as the wallet screen lists it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LedgerEntryView {
    pub id: String,
    pub amount_usd: f64,
    /// `signup`, `redeem`, `manual`, `usage`, or `adjust`.
    pub kind: String,
    pub note: Option<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// A wallet plus a page of its ledger.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CreditStatement {
    pub credit: CreditView,
    pub total: u64,
    pub entries: Vec<LedgerEntryView>,
}

/// An IM integration as a client sees it (ADR-0056).
///
/// Deliberately without its configuration: the bot token crosses into the server
/// once when an integration is created and never comes back out, so there is no
/// field here that could carry one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IntegrationView {
    pub id: IntegrationId,
    pub workspace_id: String,
    pub kind: IntegrationKind,
    pub label: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub revoked_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Whether the server this client speaks to can run the kind, so the
    /// desktop can say "this deployment cannot start it" rather than offering a
    /// toggle that silently does nothing.
    pub supported: bool,
    pub binding_count: usize,
}

/// One platform conversation feeding a CowBot channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BindingView {
    pub integration_id: IntegrationId,
    pub external_id: String,
    pub channel_id: ChannelId,
    pub agent_id: Option<AgentId>,
    /// What the adapter said about reaching this conversation, when a bind asked.
    ///
    /// `None` on a list, because checking every binding would turn a cheap read
    /// into N round trips; the startup check posts a notice into the channel
    /// instead.
    pub health: Option<BindingHealthView>,
    /// Everyone allowed to ask through this binding (ADR-0091): the workspace
    /// owner, then the named askers.
    pub askers: Vec<AskerView>,
}

/// One person allowed to ask through a binding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AskerView {
    pub user_id: UserId,
    pub name: String,
    /// True for the workspace owner, who is always allowed.
    pub owner: bool,
}

/// An adapter's verdict on one binding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BindingHealthView {
    /// `"reachable"`, `"unreachable"`, or `"unknown"`.
    pub status: String,
    /// Why, for the two that are not reachable.
    pub detail: Option<String>,
}

/// A request to create an integration.
#[derive(Debug, Clone, Serialize)]
pub struct NewIntegrationRequest {
    pub kind: IntegrationKind,
    pub label: String,
    /// Adapter configuration: endpoint, bot token, signing secret. Its shape is
    /// the adapter's, so it is passed through as JSON.
    pub config: serde_json::Value,
}

/// A request to bind one platform conversation to a channel.
#[derive(Debug, Clone, Serialize)]
pub struct NewBinding {
    /// The platform's own conversation id.
    pub external_id: String,
    pub channel_id: ChannelId,
    /// The agent a mention of the bot addresses, for a group channel.
    pub agent_id: Option<AgentId>,
}

/// Result of a confirmed external bot folder import (ADR-0094).
#[derive(Debug, Clone, Serialize)]
pub struct ExternalBotImport {
    pub plan: cowbot_core::external_bot::ExternalBotPlan,
    pub result: cowbot_core::external_bot::ExternalBotImportResult,
}

/// Summary of a workspace imported from a `.cowpkg` package.
#[derive(Debug, Clone, Serialize)]
pub struct WorkspaceImport {
    pub workspace_id: String,
    pub workspace_name: String,
    pub channels: usize,
    pub messages: usize,
    pub agents: usize,
    pub tasks: usize,
    pub runs: usize,
    pub audit_events: usize,
}

/// Parameters for creating a task and its root assignment.
#[derive(Debug, Clone)]
pub struct NewTask {
    pub description: String,
    pub expected_output: String,
    pub assignee: AgentId,
    pub channel_id: Option<ChannelId>,
    pub approval_level: ApprovalLevel,
}

impl NewTask {
    pub fn new(
        description: impl Into<String>,
        expected_output: impl Into<String>,
        assignee: AgentId,
    ) -> Self {
        Self {
            description: description.into(),
            expected_output: expected_output.into(),
            assignee,
            channel_id: None,
            approval_level: ApprovalLevel::Ask,
        }
    }

    pub fn in_channel(mut self, channel_id: ChannelId) -> Self {
        self.channel_id = Some(channel_id);
        self
    }

    pub fn with_approval_level(mut self, approval_level: ApprovalLevel) -> Self {
        self.approval_level = approval_level;
        self
    }
}

/// Parameters for creating a user-created conversation.
#[derive(Debug, Clone, Serialize)]
pub struct NewConversation {
    pub title: Option<String>,
    /// Participants in selection order; one makes a single conversation.
    pub agent_ids: Vec<AgentId>,
    pub provider_id: Option<String>,
    pub model: String,
    /// Route unaddressed group messages with the model; single ignores it.
    #[serde(default)]
    pub router_enabled: bool,
    /// Participant that answers unaddressed group messages.
    #[serde(default)]
    pub default_responder: Option<AgentId>,
    /// Run turns in a worktree of this registered project (ADR-0092).
    #[serde(default)]
    pub worktree_project_id: Option<String>,
}

impl NewConversation {
    /// A single-agent conversation.
    pub fn single(
        title: Option<String>,
        agent_id: AgentId,
        provider_id: Option<String>,
        model: impl Into<String>,
    ) -> Self {
        Self {
            title,
            agent_ids: vec![agent_id],
            provider_id,
            model: model.into(),
            router_enabled: false,
            default_responder: None,
            worktree_project_id: None,
        }
    }
}

/// A conversation channel with its fixed settings and participant profiles.
#[derive(Debug, Clone, Serialize)]
pub struct ConversationSummary {
    pub channel: Channel,
    pub settings: ConversationSettings,
    pub participants: Vec<AgentProfile>,
}

/// The workspace note and, when one conversation is selected, its note.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct MemoryNotes {
    pub workspace: Option<Note>,
    pub conversation: Option<Note>,
}

/// A live stream of platform events for the UI.
pub struct EventStream {
    receiver: mpsc::Receiver<Event>,
}
impl EventStream {
    pub(crate) fn new(receiver: mpsc::Receiver<Event>) -> Self {
        Self { receiver }
    }

    /// Wait for the next event. Returns `None` once the stream is closed.
    ///
    /// A remote stream that reconnects keeps the same `EventStream`; a
    /// connection drop surfaces as a notice rather than ending it, so a caller
    /// written for local mode does not stop listening in server mode.
    pub async fn recv(&mut self) -> Option<Event> {
        self.receiver.recv().await
    }
}

/// Unified client interface for local and future remote modes.
#[async_trait]
pub trait Client: Send + Sync {
    /// The local user and workspace this client is bound to.
    async fn session(&self) -> CowResult<ClientSession>;

    /// Change the account's own name, email, and avatar.
    ///
    /// `avatar` is `None` to keep the picture the account has, or `Some("")` to
    /// remove it. The same shape as an omitted field elsewhere: a caller that
    /// only renamed somebody must not clear their picture by accident.
    async fn update_user_profile(
        &self,
        name: &str,
        email: &str,
        avatar: Option<&str>,
    ) -> CowResult<ClientSession>;

    /// Subscribe to live platform events.
    ///
    /// Local mode starts a forwarding task, so call this from within a Tokio
    /// runtime context.
    fn subscribe(&self) -> EventStream;

    async fn list_channels(&self) -> CowResult<Vec<Channel>>;
    async fn get_channel(&self, channel_id: &ChannelId) -> CowResult<Option<Channel>>;
    async fn create_channel(&self, name: &str, topic: &str) -> CowResult<Channel>;
    async fn rename_channel(
        &self,
        channel_id: &ChannelId,
        name: &str,
        topic: &str,
    ) -> CowResult<Channel>;
    async fn delete_channel(&self, channel_id: &ChannelId) -> CowResult<Channel>;
    async fn set_channel_pinned(&self, channel_id: &ChannelId, pinned: bool) -> CowResult<Channel>;
    async fn clear_channel_messages(&self, channel_id: &ChannelId) -> CowResult<u64>;
    async fn post_message(
        &self,
        channel_id: &ChannelId,
        content: &str,
    ) -> CowResult<ChannelMessage>;
    async fn post_thread_message(
        &self,
        channel_id: &ChannelId,
        content: &str,
        thread_id: &str,
    ) -> CowResult<ChannelMessage>;
    async fn list_messages(
        &self,
        channel_id: &ChannelId,
        limit: u32,
    ) -> CowResult<Vec<ChannelMessage>>;

    /// Create a user-created conversation with one to eight participants.
    ///
    /// One participant creates a single conversation; two or more create a
    /// group whose membership is fixed. `provider_id` is the configured
    /// provider that supplies `model`; the pair stays fixed for the
    /// conversation.
    async fn create_conversation(&self, conversation: &NewConversation) -> CowResult<Channel>;
    /// Conversations with their fixed settings and participant profiles.
    async fn list_conversation_summaries(&self) -> CowResult<Vec<ConversationSummary>>;
    /// Persisted participants of a conversation, in participant order.
    async fn list_conversation_participants(
        &self,
        channel_id: &ChannelId,
    ) -> CowResult<Vec<ChannelParticipant>>;
    /// Persisted routing decisions of a conversation, most recent first.
    async fn list_conversation_turns(
        &self,
        channel_id: &ChannelId,
        limit: u32,
    ) -> CowResult<Vec<ConversationTurn>>;
    async fn conversation_settings(
        &self,
        channel_id: &ChannelId,
    ) -> CowResult<ConversationSettings>;
    async fn update_conversation_settings(
        &self,
        channel_id: &ChannelId,
        update: &ConversationSettingsUpdate,
    ) -> CowResult<ConversationSettings>;
    /// Token breakdown and cache summaries of a conversation context.
    async fn conversation_context(&self, channel_id: &ChannelId) -> CowResult<ConversationContext>;
    /// The exact request one participant's next turn would send.
    ///
    /// The preview never writes: no context entry, recall statistic, or LLM
    /// call. `draft` is the composer's pending message; `platform_context` is
    /// the caller's extra environment text; `plan_mode` adds the Plan-mode
    /// instruction a turn in that mode carries; `tools` are the schemas the
    /// caller would send.
    async fn conversation_context_preview(
        &self,
        channel_id: &ChannelId,
        agent_id: &AgentId,
        draft: Option<&str>,
        platform_context: Option<&str>,
        plan_mode: bool,
        tools: &[ToolDefinition],
    ) -> CowResult<ConversationPreview>;
    /// The request a task run started with, rebuilt from stored data.
    async fn task_run_context_preview(
        &self,
        run_id: &RunId,
        model: &str,
        tools: &[ToolDefinition],
    ) -> CowResult<Option<TaskRunPreview>>;
    /// The redacted prompt snapshots recorded for a run, oldest first.
    ///
    /// Unlike a preview, a snapshot is the request that was actually sent and
    /// cannot be rebuilt (ADR-0037).
    async fn list_run_prompt_snapshots(
        &self,
        run_id: &RunId,
    ) -> CowResult<Vec<PromptSnapshotSummary>>;
    /// The newest prompt snapshots in the workspace, for the audit view.
    async fn list_recent_prompt_snapshots(
        &self,
        limit: u32,
    ) -> CowResult<Vec<PromptSnapshotSummary>>;
    /// One stored prompt snapshot with the call links it belongs to.
    async fn prompt_snapshot(&self, llm_call_id: &str) -> CowResult<Option<PromptSnapshotDetail>>;
    /// The workspace prompt-snapshot settings.
    async fn prompt_snapshot_settings(&self) -> CowResult<PromptSnapshotSettings>;
    /// Change whether snapshots are stored and how long they are kept.
    ///
    /// The new retention window applies immediately, so lowering it deletes
    /// the snapshots that just fell outside it.
    async fn update_prompt_snapshot_settings(
        &self,
        enabled: Option<bool>,
        retention_days: Option<u32>,
    ) -> CowResult<PromptSnapshotSettings>;
    /// Delete expired snapshots now and report how many went.
    async fn purge_prompt_snapshots(&self) -> CowResult<u64>;
    /// Exclude every active context entry; display messages are kept.
    async fn clear_conversation_context(&self, channel_id: &ChannelId) -> CowResult<u64>;
    /// Exclude one participant's active context entries.
    async fn clear_conversation_participant_context(
        &self,
        channel_id: &ChannelId,
        agent_id: &AgentId,
    ) -> CowResult<u64>;

    /// The workspace note and, when a conversation is selected, its note.
    async fn memory_notes(&self, channel_id: Option<&ChannelId>) -> CowResult<MemoryNotes>;
    /// Save the workspace note, redacting credential-shaped content.
    async fn save_workspace_note(&self, content: &str) -> CowResult<NoteSave>;
    /// Save a conversation note; only user-created conversations accept one.
    async fn save_conversation_note(
        &self,
        channel_id: &ChannelId,
        content: &str,
    ) -> CowResult<NoteSave>;
    async fn delete_conversation_note(&self, channel_id: &ChannelId) -> CowResult<u64>;
    async fn memory_settings(&self) -> CowResult<MemorySettings>;
    async fn update_memory_settings(
        &self,
        update: &MemorySettingsUpdate,
    ) -> CowResult<MemorySettings>;
    /// Entries matching the optional status and exact scope filters.
    async fn list_memory_entries(&self, filter: &MemoryFilter) -> CowResult<Vec<MemoryEntry>>;
    /// Create an entry after validating its content and scope.
    async fn add_memory_entry(&self, new: NewMemory) -> CowResult<MemorySave>;
    /// Edit the content, kind, or pinning of an entry.
    async fn update_memory_entry(&self, id: &str, update: &MemoryUpdate) -> CowResult<MemorySave>;
    /// Approve a pending extraction candidate.
    async fn approve_memory_entry(&self, id: &str) -> CowResult<MemoryEntry>;
    /// Dismiss a pending candidate, keeping it visible as archived.
    async fn dismiss_memory_entry(&self, id: &str) -> CowResult<MemoryEntry>;
    async fn archive_memory_entry(&self, id: &str) -> CowResult<MemoryEntry>;
    async fn delete_memory_entry(&self, id: &str) -> CowResult<u64>;
    /// What the next turn would inject, without touching recall statistics.
    async fn preview_memory_recall(
        &self,
        channel_id: Option<&ChannelId>,
        agent_id: &AgentId,
        query: &str,
    ) -> CowResult<Option<RecalledMemory>>;

    async fn create_task(&self, task: &NewTask) -> CowResult<Task>;
    async fn list_tasks(&self) -> CowResult<Vec<Task>>;
    /// Tasks created by the run that `task_id` started.
    async fn list_run_tasks(&self, task_id: &TaskId) -> CowResult<Vec<Task>>;
    async fn get_task(&self, task_id: &TaskId) -> CowResult<Option<Task>>;
    async fn cancel_task(&self, task_id: &TaskId, reason: &str) -> CowResult<()>;
    /// Stop a running turn: a conversation reply, a group reply, or a task run.
    ///
    /// Idempotent: an unknown or already finished turn returns `false` and does
    /// nothing. A stopped turn keeps the text it produced, stored with a
    /// stopped marker (ADR-0041).
    async fn cancel_turn(&self, turn_id: &TurnId) -> CowResult<bool>;
    async fn archive_task(&self, task_id: &TaskId) -> CowResult<Task>;
    async fn unarchive_task(&self, task_id: &TaskId) -> CowResult<Task>;
    /// Approve the Plan-mode artifact stored with a task.
    async fn approve_task_plan(&self, task_id: &TaskId) -> CowResult<Task>;
    /// Answer a question an agent asked with `ask_requester` (ADR-0086).
    ///
    /// `assignment_id` is the parked assignment the question came from: its
    /// `needs_input` event carries the question, and this resume carries the
    /// answer back into the model's next prompt. The caller is whoever may act
    /// on that assignment — the requester it was parked for, or a workspace
    /// administrator.
    ///
    /// Server mode refuses it: a question is parked in the local scheduler,
    /// which the server does not host.
    async fn answer_question(
        &self,
        assignment_id: &AssignmentId,
        answer: &str,
    ) -> CowResult<Assignment>;
    async fn list_assignments(&self, task_id: &TaskId) -> CowResult<Vec<Assignment>>;

    async fn list_runs(&self, task_id: &TaskId) -> CowResult<Vec<Run>>;
    async fn get_run(&self, run_id: &RunId) -> CowResult<Option<Run>>;
    async fn list_tool_calls(&self, run_id: &RunId) -> CowResult<Vec<ToolCallRecord>>;
    async fn list_assignment_events(
        &self,
        assignment_id: &AssignmentId,
    ) -> CowResult<Vec<AssignmentEvent>>;
    async fn list_audit_events(
        &self,
        limit: u32,
        source: Option<&str>,
    ) -> CowResult<Vec<AuditEvent>>;

    /// Token totals for one window, grouped and per day.
    ///
    /// This is a read of what `llm_calls` already recorded (ADR-0029): it never
    /// writes, never changes a turn, and costs no model call. A caller that
    /// wants cost must price the tokens itself, because a price lives in the
    /// device's provider configuration and not in the workspace.
    async fn usage_report(
        &self,
        range: UsageRange,
        group_by: UsageGroupBy,
    ) -> CowResult<UsageReport>;

    /// Workspace-level allow / ask / deny rules for tool calls.
    async fn list_permission_rules(&self) -> CowResult<Vec<PermissionRule>>;
    async fn create_permission_rule(
        &self,
        tool: &str,
        command: Option<&str>,
        decision: RuleDecision,
    ) -> CowResult<PermissionRule>;
    async fn set_permission_rule_enabled(
        &self,
        id: &str,
        enabled: bool,
    ) -> CowResult<PermissionRule>;
    async fn delete_permission_rule(&self, id: &str) -> CowResult<()>;
    async fn workspace_policy(&self) -> CowResult<WorkspacePolicy>;
    async fn set_bypass_critical(
        &self,
        bypass_critical: BypassCritical,
    ) -> CowResult<WorkspacePolicy>;

    async fn pending_approvals(&self) -> CowResult<Vec<Approval>>;
    async fn decide_approval(
        &self,
        approval_id: &ApprovalId,
        approved: bool,
    ) -> CowResult<Approval>;
    /// Decide an approval and remember it for the rest of this process.
    async fn decide_approval_for_session(
        &self,
        approval_id: &ApprovalId,
        approved: bool,
    ) -> CowResult<Approval>;
    async fn session_decisions(&self) -> CowResult<Vec<SessionDecisionView>>;
    async fn clear_session_decisions(&self) -> CowResult<()>;

    async fn list_templates(&self) -> CowResult<Vec<TemplateDocument>>;
    async fn get_template(&self, id: &str) -> CowResult<Option<TemplateDocument>>;
    async fn save_template(&self, document: &TemplateDocument) -> CowResult<()>;
    async fn delete_template(&self, id: &str) -> CowResult<()>;
    async fn import_template(&self, json: &str) -> CowResult<TemplateDocument>;
    async fn export_template(&self, id: &str) -> CowResult<String>;
    async fn instantiate_agents(&self, template_id: &str) -> CowResult<Vec<AgentProfile>>;
    /// Request a git worktree for a task.
    ///
    /// Local mode prepares one on disk; server mode has no filesystem to
    /// prepare it on and reports that plainly.
    async fn request_task_worktree(
        &self,
        task_id: &TaskId,
        project_id: &str,
        project_path: &str,
        base_branch: &str,
    ) -> CowResult<TaskWorktree>;
    /// Store a free-text checkpoint on a worktree record (ADR-0092).
    ///
    /// Local mode updates the record and publishes `WorktreeUpdated`; server
    /// mode has no worktree on this machine and reports that plainly.
    async fn set_worktree_status_comment(
        &self,
        task_id: &TaskId,
        comment: &str,
    ) -> CowResult<TaskWorktree>;

    async fn list_agents(&self) -> CowResult<Vec<AgentProfile>>;
    async fn update_agent(&self, update: &AgentUpdate) -> CowResult<AgentProfile>;

    /// Everyone in the current workspace.
    ///
    /// A local workspace has exactly one person, which is a real answer rather
    /// than an empty list: the membership row exists.
    async fn list_members(&self) -> CowResult<Vec<MemberView>>;
    /// Change a member's role. The server decides whether this caller may.
    async fn set_member_role(&self, user_id: &UserId, role: Role) -> CowResult<MemberView>;
    /// Remove a member. Their account and their past messages stay.
    async fn remove_member(&self, user_id: &UserId) -> CowResult<()>;
    /// Invitations that are still redeemable, without their tokens.
    async fn list_invites(&self) -> CowResult<Vec<InviteView>>;
    /// Mint an invitation. The returned token is the only copy.
    async fn create_invite(&self, role: Role) -> CowResult<InviteGrant>;
    /// Cancel an invitation that has not been redeemed.
    async fn revoke_invite(&self, invite_id: &str) -> CowResult<()>;
    /// Join a workspace this account was invited to.
    ///
    /// Needs a session, so it is for someone who already has an account; an
    /// invitation for someone who does not is redeemed through
    /// [`RemoteClient::redeem`](crate::RemoteClient::redeem), which creates one.
    async fn accept_invite(&self, token: &str) -> CowResult<RemoteWorkspace>;

    /// The workspace's IM integrations, including retired ones (ADR-0056).
    ///
    /// The configuration is never part of the answer: a bot token crosses into
    /// the server once when an integration is created and never comes back out.
    async fn list_integrations(&self) -> CowResult<Vec<IntegrationView>>;
    /// Create one, storing its adapter configuration.
    async fn create_integration(
        &self,
        request: &NewIntegrationRequest,
    ) -> CowResult<IntegrationView>;
    /// Retire one. Its bindings stay readable and it is no longer started.
    async fn revoke_integration(&self, id: &IntegrationId) -> CowResult<()>;
    /// The external conversations that feed this integration's channels.
    async fn list_integration_bindings(&self, id: &IntegrationId) -> CowResult<Vec<BindingView>>;
    /// Bind a platform conversation to a channel in this workspace.
    async fn bind_integration_channel(
        &self,
        id: &IntegrationId,
        binding: &NewBinding,
    ) -> CowResult<BindingView>;
    /// Remove one binding.
    async fn unbind_integration_channel(
        &self,
        id: &IntegrationId,
        external_id: &str,
    ) -> CowResult<()>;
    /// The people allowed to ask through one binding (ADR-0091).
    async fn list_integration_askers(
        &self,
        id: &IntegrationId,
        external_id: &str,
    ) -> CowResult<Vec<AskerView>>;
    /// Add one workspace member to a binding's asker list.
    async fn add_integration_asker(
        &self,
        id: &IntegrationId,
        external_id: &str,
        user_id: &UserId,
    ) -> CowResult<Vec<AskerView>>;
    /// Remove one asker from a binding's asker list.
    async fn remove_integration_asker(
        &self,
        id: &IntegrationId,
        external_id: &str,
        user_id: &UserId,
    ) -> CowResult<Vec<AskerView>>;

    /// The workspace's automations (ADR-0090).
    async fn list_automations(&self) -> CowResult<Vec<Automation>>;
    /// One automation by id.
    async fn get_automation(&self, id: &AutomationId) -> CowResult<Option<Automation>>;
    /// Validate and create an automation.
    async fn create_automation(&self, new: &NewAutomation) -> CowResult<Automation>;
    /// Apply a partial update.
    async fn update_automation(
        &self,
        id: &AutomationId,
        update: &AutomationUpdate,
    ) -> CowResult<Automation>;
    /// Delete an automation and its run history.
    async fn delete_automation(&self, id: &AutomationId) -> CowResult<()>;
    /// Newest runs of one automation first.
    async fn list_automation_runs(
        &self,
        id: &AutomationId,
        limit: u32,
    ) -> CowResult<Vec<AutomationRun>>;
    /// Run an automation once now, bypassing the precheck.
    ///
    /// Local mode runs it in this process; the server runs it itself, so both
    /// transports answer with the recorded run.
    async fn run_automation_now(&self, id: &AutomationId) -> CowResult<AutomationRun>;
    /// Retry posting a run's stored output after a failed channel delivery
    /// (issue #375).
    async fn retry_automation_delivery(
        &self,
        id: &AutomationId,
        run_id: &AutomationRunId,
    ) -> CowResult<AutomationRun>;
    /// Run one precheck command without scheduling an automation (issue #367).
    async fn test_automation_precheck(
        &self,
        precheck: &AutomationPrecheck,
    ) -> CowResult<PrecheckOutcome>;

    /// The account's wallet and the newest ledger rows.
    ///
    /// Local mode answers a free wallet: nothing is charged, and the desktop
    /// hides the credits screen rather than offering a top-up that cannot work.
    async fn credit(&self, limit: u32, offset: u32) -> CowResult<CreditStatement>;
    /// Apply a prepaid code to the account's wallet.
    async fn redeem_code(&self, code: &str) -> CowResult<CreditView>;
}
