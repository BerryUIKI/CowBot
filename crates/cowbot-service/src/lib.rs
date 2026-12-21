//! Application services for the local CowBot runtime.
//!
//! This crate contains the local bootstrap flow and the channel/message
//! services that keep SQLite persistence and the event bus in sync.

mod agents;
mod approvals;
mod ask_requester;
mod assignments;
mod automations;
mod bootstrap;
mod channel_agents;
mod channels;
mod compaction_locks;
mod conversations;
mod credit;
mod crew_runner;
mod delegate;
mod external_bot;
mod memory;
mod permissions;
mod permissions_rules;
mod preview;
mod prompt_snapshots;
mod remember;
mod scheduler;
mod session_decisions;
mod task_service;
mod templates;
mod turns;
mod worktrees;

pub use agents::{AgentService, AgentUpdate};
pub use approvals::{
    decision_for, decision_for_call, ApprovalDecision, ApprovalService, ScopedApprovalGate,
};
pub use ask_requester::{AskRequesterTool, ASK_REQUESTER_TOOL_NAME};
pub use assignments::AssignmentService;
pub use automations::{
    next_occurrence, run_precheck, AutomationEngine, AutomationHost, AutomationRunState,
    AutomationService, ConnectorEvent, ConnectorEvents, EngineEventHook, NoAutomationHost,
    PrecheckResult, AUTOMATION_ORIGIN, MAX_PRECHECK_OUTPUT_CHARS,
};
pub use bootstrap::{bootstrap_local, bootstrap_local_named, LocalContext};
pub use channel_agents::{
    ChannelAgentService, ChannelTurnOptions, ChannelTurnReport, ParticipantCapacity, SideAnswer,
    WhereFrom,
};
pub use channels::ChannelService;
pub use compaction_locks::{CompactionGuard, CompactionLocks};
pub use conversations::ConversationService;
pub use credit::{
    hash_code, post_credit_notice, random_code, CreditPolicy, CreditService, Redeemed, Reservation,
    TurnUsage,
};
pub use crew_runner::CrewRunner;
pub use delegate::{DelegateTool, DELEGATE_TOOL_NAME};
pub use external_bot::ExternalBotService;
pub use memory::{
    parse_extraction_response, ExtractionCandidate, MemoryFilter, MemorySave, MemoryService,
    MemorySettingsUpdate, MemoryUpdate, NewMemory, NoteSave, RecalledMemory,
};
pub use permissions::{
    ModelPermissionEvaluator, PermissionDecision, PermissionDecisionKind, PermissionEvaluator,
    PermissionRequest,
};
pub use permissions_rules::PermissionService;
pub use preview::{ConversationPreview, PreviewService, TaskRunPreview};
pub use prompt_snapshots::PromptSnapshotService;
pub use remember::{RememberTool, REMEMBER_TOOL_NAME};
pub use scheduler::{AssignmentScheduler, ConversationTurnRequest, CrewRunOptions};
pub use session_decisions::{SessionDecisionEntry, SessionDecisions};
pub use task_service::TaskService;
pub use templates::{builtin_templates, TemplateService, MAIN_AGENT_TEMPLATE_ID};
pub use turns::{stopped_text, TurnCompletion, TurnRunner, TurnSink, TurnSpec, STOPPED_MARKER};
pub use worktrees::{
    rooted_worktree_tools, slug_for, worktree_checkout_note, EnableWorktreeTool,
    WorktreeProjectRef, WorktreeRepoOptions, WorktreeService, WorktreeStatusTool,
    ENABLE_WORKTREE_TOOL_NAME, WORKTREE_STATUS_TOOL_NAME,
};
