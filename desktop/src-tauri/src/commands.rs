use chrono::{DateTime, Utc};
use cowbot_agent::{AgentInstance, Crew, StandardRoles};
use cowbot_client::{
    AgentUpdate, AskerView, BindingView, Client, ConversationSummary, IntegrationView, InviteGrant,
    InviteView, MemberView, MemoryFilter, MemoryNotes, MemorySave, MemorySettingsUpdate,
    MemoryUpdate, NewBinding, NewConversation, NewIntegrationRequest, NewMemory, NewTask, NoteSave,
    RecalledMemory,
};
use cowbot_core::agent::{AgentId, AgentProfile};
use cowbot_core::approval::{Approval, ApprovalId, ApprovalLevel, BypassCritical, WorkspacePolicy};
use cowbot_core::assignment::{
    Assignment, AssignmentEvent, AssignmentEventKind, AssignmentId, AssignmentOutcome,
    AssignmentStatus,
};
use cowbot_core::audit::AuditEvent;
use cowbot_core::automation::{
    Automation, AutomationId, AutomationRun, AutomationUpdate, NewAutomation,
};
use cowbot_core::channel::{Channel, ChannelId, ChannelMessage};
use cowbot_core::command::{
    command_catalogue, parse_command as command_parse, CommandParse, CommandSpec,
};
use cowbot_core::conversation::{
    context_usage_state, usable_window, CacheUsageSummary, ChannelParticipant, CompactionOutcome,
    ContextProjection, ContextUsageState, ConversationContext, ConversationSettingsUpdate,
    ConversationTurn, RoutingMode, TurnId,
};
use cowbot_core::identity::{Role, UserId, WorkspaceId};
use cowbot_core::integration::{IntegrationId, IntegrationKind};
use cowbot_core::memory::{MemoryEntry, MemoryKind, MemorySettings, MemoryStatus};
use cowbot_core::permission::{PermissionRule, RuleDecision};
use cowbot_core::prompt::{PromptKind, PromptPlan};
use cowbot_core::prompt_snapshot::{
    PromptSnapshotDetail, PromptSnapshotSettings, PromptSnapshotSummary,
};
use cowbot_core::run::{Run, RunId, ToolCallRecord};
use cowbot_core::session_status::{
    derive_session_status, message_marks_unread, SessionFlags, SessionStatus, SessionStatusInput,
};
use cowbot_core::task::{Task, TaskId};
use cowbot_core::template::TemplateDocument;
use cowbot_core::tool::ToolDefinition;
use cowbot_core::usage::{TokenSource, UsageGroupBy, UsageRange, UsageReport};
use cowbot_core::worktree::{TaskWorktree, TaskWorktreeDiff, WorktreeStatus};
use cowbot_llm::{token_counter_for_model, ChatCompletionRequest, ChatMessage, LlmProvider};
use cowbot_service::{ChannelTurnOptions, ParticipantCapacity};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::sessions::{DevicePaths, Session, WindowSession};
use crate::{config, official, pricing, rooted_tools, sessions, skins, startup};

/// Payload emitted on `cowbot-run-finished` when a crew run settles.
#[derive(Debug, Clone, Serialize)]
pub struct RunFinished {
    pub task_id: String,
    pub ok: bool,
    pub error: Option<String>,
}

/// Payload emitted on `cowbot-channel-reply` when a channel turn settles.
#[derive(Debug, Clone, Serialize)]
pub struct ChannelReplyFinished {
    pub message_id: String,
    pub reply_count: usize,
    pub error: Option<String>,
    /// Group responders whose answer was posted.
    pub replied: Vec<String>,
    /// Group responders whose task failed.
    pub failed: Vec<String>,
    /// Group responders skipped because their branch was full.
    pub skipped: Vec<String>,
    /// Responders selected by mention, router, or default resolution.
    pub selected: Vec<String>,
    /// Route source of a group turn (`mention`, `router`, `default`, ...).
    pub route: Option<String>,
    /// Persisted group turn row.
    pub turn_id: Option<String>,
}

/// The client as a local runtime, for operations that need files, a worktree,
/// or an in-process crew. Server mode answers with a clear error instead of
/// pretending the operation worked.
fn local(state: &WindowSession) -> Result<&cowbot_client::LocalClient, String> {
    state.local_client.as_deref().ok_or_else(|| {
        "this action needs the local runtime and is not available in server mode".to_string()
    })
}

#[cfg(test)]
mod tests;

mod app;
mod approvals;
mod audit;
mod channels;
mod comms;
mod conversations;
mod integrations;
mod memory;
mod models;
mod official_cmds;
mod overview;
mod previews;
mod projects;
mod server;
mod tasks;
mod team;
mod workflow;
mod workspace;

pub use app::*;
pub use approvals::*;
pub use audit::*;
pub use channels::*;
pub use comms::*;
pub use conversations::*;
pub use integrations::*;
pub use memory::*;
pub use models::*;
pub use official_cmds::*;
pub use overview::*;
pub use previews::*;
pub use projects::*;
pub use server::*;
pub use tasks::*;
pub use team::*;
pub use workflow::*;
pub use workspace::*;
