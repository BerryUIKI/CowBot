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

#[tauri::command]
pub async fn get_session(state: Session) -> Result<cowbot_client::ClientSession, String> {
    state
        .client
        .session()
        .await
        .map_err(|error| error.to_string())
}

/// Every workspace this device can switch to, whichever backend it is in.
///
/// One command rather than two, because the picker shows one list. A device is
/// in exactly one mode (ADR-0053), so the list never mixes the two: local mode
/// answers with the registered local databases, server mode with the account's
/// workspaces. `kind` says which, so the caller knows how to switch.
#[tauri::command]
pub async fn list_workspace_choices(state: Session) -> Result<Vec<WorkspaceChoiceView>, String> {
    match state.backend {
        config::BackendMode::Server => {
            let Some(client) = state.server_client.clone() else {
                return Err("This device is not connected to a server.".to_string());
            };
            let open = client.workspace_id();
            let workspaces = client
                .account_workspaces()
                .await
                .map_err(|error| error.to_string())?;
            Ok(workspaces
                .into_iter()
                .map(|workspace| WorkspaceChoiceView {
                    active: workspace.id == open,
                    id: workspace.id,
                    name: workspace.name,
                    role: Some(workspace.role),
                    kind: "server".to_string(),
                    open: false,
                })
                .collect())
        }
        config::BackendMode::Local => {
            let config = load_config(&state)?;
            // The profile this window shows is its own current one; the stored
            // choice is only what the next launch starts with (ADR-0089).
            let active = if config.open_profiles_in_windows {
                state.active_database.clone()
            } else {
                config
                    .active_workspace_database
                    .clone()
                    .unwrap_or_else(|| config::DEFAULT_DATABASE.to_string())
            };
            // With profile windows on, a profile the device already shows is
            // marked as open so the list can call focusing it what it is
            // (ADR-0089). Off, there is one window and nothing to mark.
            let open = if config.open_profiles_in_windows {
                state.sessions().open_databases()
            } else {
                Vec::new()
            };
            Ok(config
                .workspaces
                .iter()
                .filter(|entry| {
                    config::resolve_database_path(&state.database_dir, &entry.database)
                        .map(|path| path.exists())
                        .unwrap_or(false)
                })
                .map(|entry| WorkspaceChoiceView {
                    id: entry.database.clone(),
                    name: entry.name.clone(),
                    role: None,
                    active: entry.database == active,
                    kind: "local".to_string(),
                    open: open.contains(&entry.database),
                })
                .collect())
        }
    }
}

#[derive(Debug, Serialize)]
pub struct WorkspaceChoiceView {
    /// The local database name, or the server workspace id.
    pub id: String,
    pub name: String,
    /// The caller's role, on a server workspace only.
    pub role: Option<Role>,
    pub active: bool,
    /// `local` or `server`, so the picker calls the matching switch command.
    pub kind: String,
    /// Whether a window on this device already has this local profile open
    /// (ADR-0089). Never set for a server workspace.
    pub open: bool,
}

/// Change the account's own name, email, and avatar.
///
/// `avatar` is omitted to keep the current picture; an empty string removes it.
#[tauri::command]
pub async fn update_user_profile(
    state: Session,
    name: String,
    email: String,
    avatar: Option<String>,
) -> Result<cowbot_client::ClientSession, String> {
    state
        .client
        .update_user_profile(&name, &email, avatar.as_deref())
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn list_channels(state: Session) -> Result<Vec<Channel>, String> {
    state
        .client
        .list_channels()
        .await
        .map_err(|error| error.to_string())
}

/// Register an account on a server that allows it, save the connection, and
/// restart into it.
///
/// The hosted profile's open door (ADR-0077): the account comes with its own
/// workspace, so the app lands somewhere after signing up instead of asking the
/// user to create one. A self-hosted server refuses with "registration is
/// closed", which the form shows.
#[tauri::command]
pub async fn register_server(
    app: AppHandle,
    state: Session,
    base_url: String,
    name: String,
    email: String,
    password: String,
) -> Result<(), String> {
    ensure_no_running_tasks(&state)?;
    let base_url = config::normalize_base_url(&base_url)?;
    if name.trim().is_empty() || email.trim().is_empty() || password.is_empty() {
        return Err("Enter your name, email, and a password.".to_string());
    }
    let client =
        cowbot_client::RemoteClient::register(&base_url, name.trim(), email.trim(), &password)
            .await
            .map_err(|error| error.to_string())?;
    let session = client.session().await.map_err(|error| error.to_string())?;

    let mut config = load_config(&state)?;
    config.backend = config::BackendMode::Server;
    config.server = Some(config::ServerConnection {
        base_url,
        email: session.user.email.clone(),
        workspace_id: session.workspace.id.0.clone(),
        workspace_name: session.workspace.name.clone(),
        token: client.token().to_string(),
    });
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))?;
    app.restart();
}

/// The signed-in account's wallet and newest ledger rows.
///
/// Local mode answers a free wallet, which the credits screen hides.
#[tauri::command]
pub async fn get_credit(
    state: Session,
    limit: Option<u32>,
    offset: Option<u32>,
) -> Result<cowbot_client::CreditStatement, String> {
    state
        .client
        .credit(limit.unwrap_or(50), offset.unwrap_or(0))
        .await
        .map_err(|error| error.to_string())
}

/// Apply a prepaid code to the signed-in account's wallet.
#[tauri::command]
pub async fn redeem_credit(
    state: Session,
    code: String,
) -> Result<cowbot_client::CreditView, String> {
    state
        .client
        .redeem_code(&code)
        .await
        .map_err(|error| error.to_string())
}

/// Return every channel, provisioning a direct conversation for each agent
/// that does not have one yet.///
/// Provisioning is a local-runtime write; a server workspace already has its
/// conversations, so it simply lists what exists.
#[tauri::command]
pub async fn ensure_agent_channels(state: Session) -> Result<Vec<Channel>, String> {
    match state.local_client.as_deref() {
        Some(client) => client
            .ensure_agent_channels()
            .await
            .map_err(|error| error.to_string()),
        None => state
            .client
            .list_channels()
            .await
            .map_err(|error| error.to_string()),
    }
}

#[tauri::command]
pub async fn create_channel(
    state: Session,
    name: String,
    topic: String,
) -> Result<Channel, String> {
    state
        .client
        .create_channel(&name, &topic)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn rename_channel(
    state: Session,
    channel_id: String,
    name: String,
    topic: String,
) -> Result<Channel, String> {
    state
        .client
        .rename_channel(&ChannelId::new(channel_id), &name, &topic)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn delete_channel(state: Session, channel_id: String) -> Result<Channel, String> {
    state
        .client
        .delete_channel(&ChannelId::new(channel_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn set_channel_pinned(
    state: Session,
    channel_id: String,
    pinned: bool,
) -> Result<Channel, String> {
    state
        .client
        .set_channel_pinned(&ChannelId::new(channel_id), pinned)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn clear_channel_messages(state: Session, channel_id: String) -> Result<u64, String> {
    state
        .client
        .clear_channel_messages(&ChannelId::new(channel_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn list_messages(
    state: Session,
    channel_id: String,
    limit: u32,
) -> Result<Vec<ChannelMessage>, String> {
    state
        .client
        .list_messages(&ChannelId::new(channel_id), limit)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn post_message(
    state: Session,
    channel_id: String,
    content: String,
    approval_level: Option<ApprovalLevel>,
) -> Result<ChannelMessage, String> {
    let channel_id = ChannelId::new(channel_id);
    let channel = state
        .client
        .get_channel(&channel_id)
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("channel '{}' was not found", channel_id.0))?;
    let approval_level = approval_level.unwrap_or(ApprovalLevel::Ask);

    // The capacity rule lives in the service (`ChannelAgentService::reply`), so
    // every transport applies it the same way. The desktop keeps one cheap
    // pre-send refusal on top of it: a conversation that is already full cannot
    // get an answer, and saying so before the message is stored beats storing
    // it and posting a notice. Auto-compaction moved into the service for the
    // same reason — it needs the provider, and only the service has it on every
    // transport (ADR-0055).
    let mut participant_capacity = Vec::new();
    let (llm, model) = if channel.is_conversation() {
        let settings = state
            .client
            .conversation_settings(&channel_id)
            .await
            .map_err(|error| error.to_string())?;
        let runtime = conversation_runtime(&state, &settings);
        let counter = token_counter_for_model(&settings.model);
        let view = conversation_context_view(&state, &channel_id).await?;

        if view.participants.len() <= 1 {
            let pending = counter.count_message(content.trim());
            if let Some(usable) = view.usable_tokens {
                if view.total_tokens.saturating_add(pending) >= usable {
                    return Err(
                        "This conversation's context is full. Compact the context, clear it, or \
                         start a new conversation before sending."
                            .to_string(),
                    );
                }
            }
        }

        if let Some(usable) = view.usable_tokens {
            participant_capacity = view
                .participants
                .iter()
                .map(|participant| ParticipantCapacity {
                    agent_id: AgentId::new(participant.agent_id.clone()),
                    usable_window: usable,
                    tool_tokens: participant.tool_tokens,
                })
                .collect();
        }
        runtime
    } else {
        state.runtime_model()
    };

    let message = state
        .client
        .post_message(&channel_id, &content)
        .await
        .map_err(|error| error.to_string())?;

    // Agents answer in the background so the composer stays responsive; the
    // timeline refreshes from MessagePosted events and the turn-finished event.
    // The reply runs in-process, so server mode posts without a local turn.
    let Some(client) = state.local_client.clone() else {
        return Ok(message);
    };
    let tools = state.tools.clone();
    let channel = channel_id.clone();
    let posted = message.clone();
    let reply_id = message.id.clone();
    let running = state.replies.clone();
    let window = state.window().clone();
    let use_model_permissions = state.uses_remote_model();
    let platform_context = project_platform_context(&state);
    if !running.lock().insert(reply_id.clone()) {
        return Ok(message);
    }

    tauri::async_runtime::spawn(async move {
        let outcome = client
            .reply_to_mentions(
                &channel,
                &posted,
                llm,
                tools,
                &model,
                ChannelTurnOptions {
                    approval_level,
                    max_concurrency: 4,
                    use_model_permissions,
                    // The desktop draws the approval card on screen, so the
                    // service's five-minute default is right for it (ADR-0060).
                    approval_timeout: None,
                    platform_context,
                    where_from: cowbot_service::WhereFrom::Desktop,
                    participant_capacity,
                },
            )
            .await;
        running.lock().remove(&reply_id);

        let payload = match outcome {
            Ok(report) if report.is_empty() && report.route.is_none() => None,
            Ok(report) => Some(ChannelReplyFinished {
                message_id: reply_id,
                reply_count: report.agents.len(),
                error: None,
                replied: report.replied.iter().map(|agent| agent.0.clone()).collect(),
                failed: report.failed.iter().map(|agent| agent.0.clone()).collect(),
                skipped: report.skipped.iter().map(|agent| agent.0.clone()).collect(),
                selected: report.agents.iter().map(|agent| agent.0.clone()).collect(),
                route: report.route.map(|source| source.as_str().to_string()),
                turn_id: report.turn_id.map(|turn| turn.0),
            }),
            Err(error) => Some(ChannelReplyFinished {
                message_id: reply_id,
                reply_count: 0,
                error: Some(error.to_string()),
                replied: Vec::new(),
                failed: Vec::new(),
                skipped: Vec::new(),
                selected: Vec::new(),
                route: None,
                turn_id: None,
            }),
        };
        if let Some(payload) = payload {
            // Only the window that posted hears about the answer it started; a
            // reply in one profile must not refresh another profile's timeline
            // (ADR-0089).
            let _ = window.emit("cowbot-channel-reply", payload);
        }
    });

    Ok(message)
}

#[tauri::command]
pub async fn list_integrations(state: Session) -> Result<Vec<IntegrationView>, String> {
    state
        .client
        .list_integrations()
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn create_integration(
    state: Session,
    kind: String,
    label: String,
    config: serde_json::Value,
) -> Result<IntegrationView, String> {
    let kind = kind
        .parse::<IntegrationKind>()
        .map_err(|_| format!("'{kind}' is not a known integration kind"))?;
    state
        .client
        .create_integration(&NewIntegrationRequest {
            kind,
            label,
            config,
        })
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn revoke_integration(state: Session, integration_id: String) -> Result<(), String> {
    state
        .client
        .revoke_integration(&IntegrationId::new(integration_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn list_integration_bindings(
    state: Session,
    integration_id: String,
) -> Result<Vec<BindingView>, String> {
    state
        .client
        .list_integration_bindings(&IntegrationId::new(integration_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn bind_integration_channel(
    state: Session,
    integration_id: String,
    external_id: String,
    channel_id: String,
    agent_id: Option<String>,
) -> Result<BindingView, String> {
    state
        .client
        .bind_integration_channel(
            &IntegrationId::new(integration_id),
            &NewBinding {
                external_id,
                channel_id: ChannelId::new(channel_id),
                agent_id: agent_id.map(AgentId::new),
            },
        )
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn unbind_integration_channel(
    state: Session,
    integration_id: String,
    external_id: String,
) -> Result<(), String> {
    state
        .client
        .unbind_integration_channel(&IntegrationId::new(integration_id), &external_id)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn list_integration_askers(
    state: Session,
    integration_id: String,
    external_id: String,
) -> Result<Vec<AskerView>, String> {
    state
        .client
        .list_integration_askers(&IntegrationId::new(integration_id), &external_id)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn add_integration_asker(
    state: Session,
    integration_id: String,
    external_id: String,
    user_id: String,
) -> Result<Vec<AskerView>, String> {
    state
        .client
        .add_integration_asker(
            &IntegrationId::new(integration_id),
            &external_id,
            &UserId::new(user_id),
        )
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn remove_integration_asker(
    state: Session,
    integration_id: String,
    external_id: String,
    user_id: String,
) -> Result<Vec<AskerView>, String> {
    state
        .client
        .remove_integration_asker(
            &IntegrationId::new(integration_id),
            &external_id,
            &UserId::new(user_id),
        )
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn list_agents(state: Session) -> Result<Vec<AgentProfile>, String> {
    state
        .client
        .list_agents()
        .await
        .map_err(|error| error.to_string())
}

/// Everyone in the current workspace, with their role.
#[tauri::command]
pub async fn get_members(state: Session) -> Result<Vec<MemberView>, String> {
    state
        .client
        .list_members()
        .await
        .map_err(|error| error.to_string())
}

/// Change a member's role. The server decides whether this caller may.
#[tauri::command]
pub async fn set_member_role(
    state: Session,
    user_id: String,
    role: Role,
) -> Result<MemberView, String> {
    state
        .client
        .set_member_role(&UserId::new(user_id), role)
        .await
        .map_err(|error| error.to_string())
}

/// Remove a member from the workspace. Their account and history stay.
#[tauri::command]
pub async fn remove_member(state: Session, user_id: String) -> Result<(), String> {
    state
        .client
        .remove_member(&UserId::new(user_id))
        .await
        .map_err(|error| error.to_string())
}

/// Invitations that are still redeemable, without their tokens.
#[tauri::command]
pub async fn list_invites(state: Session) -> Result<Vec<InviteView>, String> {
    state
        .client
        .list_invites()
        .await
        .map_err(|error| error.to_string())
}

/// Mint an invitation and return its token. This is the only copy of it.
#[tauri::command]
pub async fn create_invite(state: Session, role: Role) -> Result<InviteGrant, String> {
    state
        .client
        .create_invite(role)
        .await
        .map_err(|error| error.to_string())
}

/// Cancel an invitation nobody has redeemed yet.
#[tauri::command]
pub async fn revoke_invite(state: Session, invite_id: String) -> Result<(), String> {
    state
        .client
        .revoke_invite(&invite_id)
        .await
        .map_err(|error| error.to_string())
}

/// Join a workspace this account was invited to, without leaving the current
/// one. The screen offers the new workspace in its picker afterwards; switching
/// to it is the existing restart-into-it path.
#[tauri::command]
pub async fn accept_invite(state: Session, token: String) -> Result<ServerWorkspaceView, String> {
    let joined = state
        .client
        .accept_invite(&token)
        .await
        .map_err(|error| error.to_string())?;
    Ok(ServerWorkspaceView {
        id: joined.id,
        name: joined.name,
        role: joined.role,
    })
}

#[tauri::command]
pub async fn update_agent(
    state: Session,
    agent_id: String,
    name: String,
    role: String,
    tools: Vec<String>,
    // Omitted keeps the agent's current picture; an empty string removes it.
    avatar: Option<String>,
) -> Result<AgentProfile, String> {
    state
        .client
        .update_agent(&AgentUpdate {
            id: AgentId::new(agent_id),
            name,
            role,
            tools,
            avatar,
        })
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn list_available_tools(state: Session) -> Vec<ToolDefinition> {
    state.tools.definitions()
}

#[tauri::command]
pub async fn list_templates(state: Session) -> Result<Vec<TemplateDocument>, String> {
    state
        .client
        .list_templates()
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn instantiate_agents(
    state: Session,
    template_id: String,
) -> Result<Vec<AgentProfile>, String> {
    state
        .client
        .instantiate_agents(&template_id)
        .await
        .map_err(|error| error.to_string())
}

/// Project and base branch chosen for a worktree task.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeSelection {
    pub project_id: String,
    pub base_branch: String,
}

#[tauri::command]
pub async fn create_task(
    state: Session,
    description: String,
    expected_output: String,
    assignee: String,
    channel_id: Option<String>,
    approval_level: ApprovalLevel,
    worktree: Option<WorktreeSelection>,
) -> Result<Task, String> {
    // Resolve the project and branch before creating anything, so a bad
    // selection leaves no orphaned task behind.
    let requested_worktree = match &worktree {
        Some(selection) => {
            let config = load_config(&state)?;
            let project = config
                .project(&selection.project_id)
                .cloned()
                .ok_or_else(|| format!("project '{}' is not registered", selection.project_id))?;
            let branches = config::project_branches(&project.path)
                .map_err(|error| format!("project '{}' is not available: {error}", project.name))?;
            if selection.base_branch.trim().is_empty() {
                return Err("Choose a base branch for the worktree.".to_string());
            }
            if !branches
                .branches
                .iter()
                .any(|branch| branch == &selection.base_branch)
            {
                return Err(format!(
                    "base branch '{}' does not exist in '{}'. Available branches: {}",
                    selection.base_branch,
                    project.name,
                    branches.branches.join(", ")
                ));
            }
            Some((project, selection.base_branch.clone()))
        }
        None => None,
    };

    let mut task = NewTask::new(description, expected_output, AgentId::new(assignee));
    if let Some(channel_id) = channel_id {
        task = task.in_channel(ChannelId::new(channel_id));
    }
    task = task.with_approval_level(approval_level);

    let created = state
        .client
        .create_task(&task)
        .await
        .map_err(|error| error.to_string())?;

    if let Some((project, base_branch)) = requested_worktree {
        local(&state)?
            .request_worktree(&created.id, &project.id, &project.path, &base_branch)
            .await
            .map_err(|error| error.to_string())?;
    }

    Ok(created)
}

#[tauri::command]
pub async fn run_task(
    state: Session,
    task_id: String,
    approval_level: ApprovalLevel,
) -> Result<(), String> {
    let task = state
        .client
        .get_task(&TaskId::new(task_id.clone()))
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("task '{task_id}' was not found"))?;

    // Running a task needs this machine; check before preparing anything so a
    // server-mode call leaves no worktree behind.
    let Some(client) = state.local_client.clone() else {
        return Err(
            "running a task needs the local runtime and is not available in server mode"
                .to_string(),
        );
    };

    // A worktree task is prepared before spawning so a git failure rejects
    // the run and the task stays pending.
    let worktree = match local(&state)?
        .task_worktree(&task.id)
        .await
        .map_err(|error| error.to_string())?
    {
        Some(record) => match record.status {
            WorktreeStatus::Requested | WorktreeStatus::Ready => Some(
                local(&state)?
                    .prepare_worktree(&task.id)
                    .await
                    .map_err(|error| format!("The worktree could not be prepared: {error}"))?,
            ),
            WorktreeStatus::Removed => {
                return Err(
                    "This task's worktree was discarded. Create a new task to run in a worktree."
                        .to_string(),
                )
            }
            WorktreeStatus::Missing => {
                return Err(
                    "This task's worktree folder is missing. Discard the worktree and create a new task."
                        .to_string(),
                )
            }
        },
        None => None,
    };

    let running = state.running.clone();
    if !running.lock().insert(task_id.clone()) {
        return Err(format!("task '{task_id}' is already running"));
    }

    let (llm, model) = state.runtime_model();
    let tools = match &worktree {
        Some(record) => rooted_tools(
            Path::new(&record.worktree_path),
            state.config_path.clone(),
            state.client.clone(),
        ),
        None => state.tools.clone(),
    };
    let run_id = task_id.clone();
    let window = state.window().clone();
    let use_model_permissions = state.uses_remote_model();

    tauri::async_runtime::spawn(async move {
        let outcome: Result<(), String> = async {
            let mut options = cowbot_service::CrewRunOptions {
                approval_level,
                use_model_permissions,
                ..cowbot_service::CrewRunOptions::default()
            };
            // Plan runs and approved plans belong to the stored task: run it
            // with its own assignee so its plan, status, and history stay
            // attached to it. Other runs keep the standard crew pipeline.
            if approval_level == ApprovalLevel::PlanOnly || task.plan_approved {
                let agents = client
                    .list_agents()
                    .await
                    .map_err(|error| error.to_string())?;
                let assignee = task.assigned_agent.clone();
                let profile = agents
                    .into_iter()
                    .find(|agent| Some(&agent.id) == assignee.as_ref())
                    .ok_or_else(|| format!("task '{}' has no assignable agent", task.id))?;
                let agent = AgentInstance::new(profile, llm.clone(), tools.clone(), &model);
                if approval_level == ApprovalLevel::PlanOnly {
                    options.capture_plan_task = Some(task.id.clone());
                }
                client
                    .run_existing_task(&task, agent, options)
                    .await
                    .map_err(|error| error.to_string())?;
            } else {
                let mut crew = build_standard_crew(&task, worktree.as_ref(), &llm, &tools, &model);
                client
                    .run_crew_with_options(&mut crew, options)
                    .await
                    .map_err(|error| error.to_string())?;
            }
            Ok(())
        }
        .await;

        running.lock().remove(&run_id);

        let payload = match outcome {
            Ok(()) => RunFinished {
                task_id: run_id,
                ok: true,
                error: None,
            },
            Err(error) => RunFinished {
                task_id: run_id,
                ok: false,
                error: Some(error),
            },
        };
        // The run settled in this window's profile, so only this window's
        // background cards change (ADR-0089).
        let _ = window.emit("cowbot-run-finished", payload);
    });

    Ok(())
}

/// Build the Planner/Coder/Reviewer pipeline used by the CLI, with the
/// submitted task's description as the objective.
///
/// Every crew task carries the submitted task's id as its run group, so the
/// run has one owning task for background cards and worktrees.
fn build_standard_crew(
    submitted: &Task,
    worktree: Option<&TaskWorktree>,
    llm: &std::sync::Arc<dyn cowbot_llm::LlmProvider>,
    tools: &cowbot_tools::ToolRegistry,
    model: &str,
) -> Crew {
    let objective = submitted.description.as_str();
    let run_group = submitted.id.clone();
    let checkout_note = worktree
        .map(|worktree| {
            format!(
                "\n\nRun in the git worktree at {} on branch {} (base branch {}). \
                 File and command tools are rooted there; do not modify the main checkout.",
                worktree.worktree_path, worktree.branch, worktree.base_branch
            )
        })
        .unwrap_or_default();
    let planner_profile = StandardRoles::planner();
    let planner_id = planner_profile.id.clone();
    let planner = AgentInstance::new(planner_profile, llm.clone(), tools.clone(), model);

    let coder_profile = StandardRoles::coder();
    let coder_id = coder_profile.id.clone();
    let coder = AgentInstance::new(coder_profile, llm.clone(), tools.clone(), model);

    let reviewer_profile = StandardRoles::reviewer();
    let reviewer_id = reviewer_profile.id.clone();
    let reviewer = AgentInstance::new(reviewer_profile, llm.clone(), tools.clone(), model);

    let mut crew = Crew::new();
    crew.add_agent(planner);
    crew.add_agent(coder);
    crew.add_agent(reviewer);

    let plan_task = Task::new(
        format!("Analyze objective and formulate architecture plan: {objective}{checkout_note}"),
        "A clear, step-by-step implementation and verification plan.",
    )
    .assign_to(planner_id)
    .in_run_group(run_group.clone());
    let plan_id = plan_task.id.clone();

    let code_task = Task::new(
        format!(
            "Execute code implementation and verify functionality in the sandbox.{checkout_note}"
        ),
        "Working source code and sandbox execution results.",
    )
    .assign_to(coder_id)
    .with_context_task(plan_id)
    .in_run_group(run_group.clone());

    let review_task = Task::new(
        format!(
            "Review implementation, tests, and diffs for correctness and edge cases.{checkout_note}"
        ),
        "Comprehensive review findings and final approval status.",
    )
    .assign_to(reviewer_id)
    .with_context_task(code_task.id.clone())
    .in_run_group(run_group);

    crew.add_task(plan_task);
    crew.add_task(code_task);
    crew.add_task(review_task);
    crew
}

#[tauri::command]
pub async fn list_tasks(state: Session) -> Result<Vec<Task>, String> {
    state
        .client
        .list_tasks()
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn list_run_tasks(state: Session, task_id: String) -> Result<Vec<Task>, String> {
    state
        .client
        .list_run_tasks(&TaskId::new(task_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn get_task_worktree(
    state: Session,
    task_id: String,
) -> Result<Option<TaskWorktree>, String> {
    // A server workspace has no worktree on this machine. Reading one is a
    // detail refresh the task view always performs, so it answers "none"
    // rather than failing the whole panel.
    let Some(client) = state.local_client.as_deref() else {
        return Ok(None);
    };
    client
        .task_worktree(&TaskId::new(task_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn task_worktree_diff(
    state: Session,
    task_id: String,
) -> Result<TaskWorktreeDiff, String> {
    local(&state)?
        .worktree_diff(&TaskId::new(task_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn discard_task_worktree(
    state: Session,
    task_id: String,
) -> Result<TaskWorktree, String> {
    local(&state)?
        .discard_worktree(&TaskId::new(task_id))
        .await
        .map_err(|error| error.to_string())
}

/// Store a free-text checkpoint on a worktree record (ADR-0092).
#[tauri::command]
pub async fn set_task_worktree_status_comment(
    state: Session,
    task_id: String,
    comment: String,
) -> Result<TaskWorktree, String> {
    state
        .client
        .set_worktree_status_comment(&TaskId::new(task_id), &comment)
        .await
        .map_err(|error| error.to_string())
}

/// One run in the background overview.
#[derive(Debug, Clone, Serialize)]
pub struct TaskOverviewEntry {
    pub run_id: String,
    pub title: String,
    pub channel_id: Option<String>,
    pub status: String,
    pub progress: TaskOverviewProgress,
    pub assignments: Vec<TaskOverviewAssignment>,
    pub worktree: Option<TaskWorktree>,
    pub latest_tool_call: Option<ToolCallRecord>,
    pub started_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskOverviewProgress {
    pub completed: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskOverviewAssignment {
    pub id: String,
    pub assignee: String,
    pub status: AssignmentStatus,
    pub detail: Option<String>,
    /// The question a `needs_input` assignment is parked on (ADR-0086).
    ///
    /// Read from the last `needs_input` event, which is where the tool writes
    /// it, so the card can show what is being asked rather than only that
    /// something is.
    pub question: Option<String>,
}

/// One sidebar session's derived status plus its unread and mute state
/// (ADR-0093).
///
/// The status comes from the rows the desktop already has — pending approvals,
/// assignment states, and the newest message or settle — and the unread and
/// mute flags come from the device-local session state below.
#[derive(Debug, Clone, Serialize)]
pub struct SessionStatusView {
    pub channel_id: String,
    pub status: SessionStatus,
    pub unread: bool,
    pub muted: bool,
    /// The newest activity in the session, so the client can show "done" until
    /// the grace period ends and then fall back to "idle".
    pub updated_at: String,
}

/// The inputs for one channel's derived status.
#[derive(Debug, Clone, Default)]
struct ChannelStatusInput {
    pending_approvals: u32,
    parked_assignments: u32,
    running_assignments: u32,
    queued_assignments: u32,
    failed_assignments: u32,
    completed_assignments: u32,
    last_activity: Option<DateTime<Utc>>,
    last_failed: bool,
}

impl ChannelStatusInput {
    fn status(&self, now: DateTime<Utc>) -> SessionStatus {
        derive_session_status(
            &SessionStatusInput {
                streaming: false,
                pending_approvals: self.pending_approvals,
                parked_assignments: self.parked_assignments,
                running_assignments: self.running_assignments,
                queued_assignments: self.queued_assignments,
                failed_assignments: self.failed_assignments,
                completed_assignments: self.completed_assignments,
                last_activity: self.last_activity,
                last_failed: self.last_failed,
            },
            now,
        )
    }
}

/// Fold a channel's tasks, assignments, approvals, and newest message into
/// the status input.
///
/// A task belongs to a session through `Task.channel_id`; a hidden worktree
/// owner is not a turn and carries no chat traffic, so it is left out. The
/// newest activity is the max of the message, assignment, and task times.
fn session_status_input(
    channel_id: &ChannelId,
    tasks: &[Task],
    assignments: &[Assignment],
    pending_approvals: &[Approval],
    newest_message: Option<&ChannelMessage>,
) -> ChannelStatusInput {
    let task_ids: std::collections::HashSet<&TaskId> = tasks
        .iter()
        .filter(|task| task.channel_id.as_ref() == Some(channel_id) && !task.source.is_turn())
        .map(|task| &task.id)
        .collect();
    let mut input = ChannelStatusInput::default();
    for task in tasks
        .iter()
        .filter(|task| task.channel_id.as_ref() == Some(channel_id) && !task.source.is_turn())
    {
        let mut task_activity: Option<DateTime<Utc>> = None;
        let mut task_failed = false;
        for assignment in assignments
            .iter()
            .filter(|assignment| assignment.task_id == task.id)
        {
            match assignment.status {
                AssignmentStatus::Queued => input.queued_assignments += 1,
                AssignmentStatus::Running | AssignmentStatus::Resume => {
                    input.running_assignments += 1
                }
                AssignmentStatus::Waiting | AssignmentStatus::NeedsInput => {
                    input.parked_assignments += 1
                }
                AssignmentStatus::Completed => input.completed_assignments += 1,
                AssignmentStatus::Failed | AssignmentStatus::Cancelled => {
                    input.failed_assignments += 1;
                    task_failed = true;
                }
            }
            if task_activity.is_none_or(|at| assignment.updated_at > at) {
                task_activity = Some(assignment.updated_at);
            }
        }
        if pending_approvals
            .iter()
            .any(|approval| task_ids.contains(&approval.task_id) && approval.task_id == task.id)
        {
            input.pending_approvals += 1;
        }
        if task_activity.is_some_and(|at| input.last_activity.is_none_or(|current| at > current)) {
            input.last_activity = task_activity;
            input.last_failed = task_failed;
        }
    }
    if let Some(message) = newest_message {
        if input.last_activity.is_none_or(|at| message.created_at > at) {
            input.last_activity = Some(message.created_at);
            input.last_failed = false;
        }
    }
    input
}

/// Where the device keeps per-session read markers and mutes (ADR-0093).
///
/// A JSON file beside `config.json`, keyed by workspace database, so the state
/// is local to this device and survives a restart without a migration. A
/// server workspace keys by its workspace id, so two servers do not share a
/// read marker.
fn session_state_path_from(config_path: &Path) -> PathBuf {
    config_path.with_file_name("session-state.json")
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SessionStateFile {
    /// `"<scope>/<channel_id>"` -> flags.
    #[serde(default)]
    sessions: HashMap<String, SessionFlags>,
}

fn session_scope(state: &WindowSession) -> String {
    format!("{}/{}", state.backend_scope(), state.active_database)
}

fn load_session_state(config_path: &Path) -> SessionStateFile {
    std::fs::read_to_string(session_state_path_from(config_path))
        .ok()
        .and_then(|contents| serde_json::from_str(&contents).ok())
        .unwrap_or_default()
}

fn save_session_state(config_path: &Path, file: &SessionStateFile) -> Result<(), String> {
    let path = session_state_path_from(config_path);
    let contents = serde_json::to_string_pretty(file)
        .map_err(|error| format!("failed to encode session state: {error}"))?;
    std::fs::write(&path, contents)
        .map_err(|error| format!("failed to write {}: {error}", path.display()))
}

fn session_flags(config_path: &Path, scope: &str, channel_id: &ChannelId) -> SessionFlags {
    let key = format!("{scope}/{}", channel_id.0);
    load_session_state(config_path)
        .sessions
        .get(&key)
        .cloned()
        .unwrap_or_default()
}

fn update_session_flags(
    config_path: &Path,
    scope: &str,
    channel_id: &ChannelId,
    update: impl FnOnce(&mut SessionFlags),
) -> Result<SessionFlags, String> {
    let key = format!("{scope}/{}", channel_id.0);
    let mut file = load_session_state(config_path);
    let entry = file.sessions.entry(key).or_default();
    entry.channel_id = channel_id.0.clone();
    update(entry);
    let saved = entry.clone();
    save_session_state(config_path, &file)?;
    Ok(saved)
}

/// The derived status, unread state, and mute of one sidebar session.
#[tauri::command]
pub async fn get_session_status(
    state: Session,
    channel_id: String,
) -> Result<SessionStatusView, String> {
    let channel_id = ChannelId::new(channel_id);
    let snapshot = status_snapshot(&state, std::slice::from_ref(&channel_id)).await?;
    snapshot
        .into_iter()
        .next()
        .ok_or_else(|| format!("session '{}' was not found", channel_id.0))
}

/// Derived status for every sidebar session at once, so a reload or a board
/// view has the whole picture in one read.
#[tauri::command]
pub async fn list_session_statuses(state: Session) -> Result<Vec<SessionStatusView>, String> {
    let channels = state
        .client
        .list_channels()
        .await
        .map_err(|error| error.to_string())?;
    let ids: Vec<ChannelId> = channels.into_iter().map(|channel| channel.id).collect();
    status_snapshot(&state, &ids).await
}

async fn status_snapshot(
    state: &WindowSession,
    channel_ids: &[ChannelId],
) -> Result<Vec<SessionStatusView>, String> {
    let tasks = state
        .client
        .list_tasks()
        .await
        .map_err(|error| error.to_string())?;
    let approvals = state
        .client
        .pending_approvals()
        .await
        .map_err(|error| error.to_string())?;
    let mut assignments = Vec::new();
    for task in &tasks {
        if task.channel_id.is_some() && !task.source.is_turn() {
            assignments.extend(
                state
                    .client
                    .list_assignments(&task.id)
                    .await
                    .map_err(|error| error.to_string())?,
            );
        }
    }
    let now = Utc::now();
    let scope = session_scope(state);
    let whole_workspace_muted = workspace_muted(&state.config_path, &scope);
    let mut views = Vec::with_capacity(channel_ids.len());
    for channel_id in channel_ids {
        let newest = state
            .client
            .list_messages(channel_id, 1)
            .await
            .ok()
            .and_then(|messages| messages.into_iter().last());
        let input = session_status_input(
            channel_id,
            &tasks,
            &assignments,
            &approvals,
            newest.as_ref(),
        );
        let flags = session_flags(&state.config_path, &scope, channel_id);
        let muted = whole_workspace_muted || flags.muted;
        let status = input.status(now);
        let unread = !muted
            && newest.as_ref().is_some_and(|message| {
                message_marks_unread(message) && flags.is_unread_at(message.created_at)
            });
        views.push(SessionStatusView {
            channel_id: channel_id.0.clone(),
            status,
            unread,
            muted,
            updated_at: input.last_activity.unwrap_or(now).to_rfc3339(),
        });
    }
    Ok(views)
}

/// Mark a session read now (when the user opens it).
#[tauri::command]
pub fn mark_session_read(state: Session, channel_id: String) -> Result<SessionFlags, String> {
    let channel_id = ChannelId::new(channel_id);
    let flags = update_session_flags(
        &state.config_path,
        &session_scope(&state),
        &channel_id,
        |flags| {
            flags.last_read_at = Some(Utc::now());
        },
    )?;
    let _ = state.window().emit(
        "cowbot-session-status",
        serde_json::json!({ "channel_id": channel_id.0, "unread": false }),
    );
    Ok(flags)
}

/// Mark a session unread again, so the bell shows it without a new reply.
#[tauri::command]
pub fn mark_session_unread(state: Session, channel_id: String) -> Result<SessionFlags, String> {
    let channel_id = ChannelId::new(channel_id);
    let scope = session_scope(&state);
    let flags = update_session_flags(&state.config_path, &scope, &channel_id, |flags| {
        flags.last_read_at = None;
    })?;
    let muted = channel_is_muted(&state.config_path, &scope, &channel_id);
    let _ = state.window().emit(
        "cowbot-session-status",
        serde_json::json!({ "channel_id": channel_id.0, "unread": !muted }),
    );
    Ok(flags)
}

/// Mute or unmute one session's unread bell and notifications (ADR-0093).
#[tauri::command]
pub fn set_session_muted(
    state: Session,
    channel_id: String,
    muted: bool,
) -> Result<SessionFlags, String> {
    let channel_id = ChannelId::new(channel_id);
    let flags = update_session_flags(
        &state.config_path,
        &session_scope(&state),
        &channel_id,
        |flags| {
            flags.muted = muted;
        },
    )?;
    let _ = state.window().emit(
        "cowbot-session-status",
        serde_json::json!({
            "channel_id": channel_id.0,
            "muted": muted,
            "unread": if muted { false } else { flags.last_read_at.is_none() },
        }),
    );
    Ok(flags)
}

/// Whether an entire workspace is muted for this device (ADR-0093).
///
/// A workspace mute is stored under a wildcard channel key in the same file,
/// so turning it on silences every session without changing their own flags.
fn workspace_muted(config_path: &Path, scope: &str) -> bool {
    session_flags(config_path, scope, &ChannelId::new("*")).muted
}

/// Whether a channel is muted for this device (ADR-0093), so the notifier can
/// skip it. The notifier knows the config path rather than a `WindowSession`,
/// so it reads the same file by path and scope.
pub fn channel_is_muted(config_path: &Path, scope: &str, channel_id: &ChannelId) -> bool {
    workspace_muted(config_path, scope) || session_flags(config_path, scope, channel_id).muted
}

/// Whether this device currently mutes the whole workspace (ADR-0093).
#[tauri::command]
pub fn get_workspace_muted(state: Session) -> Result<bool, String> {
    Ok(workspace_muted(&state.config_path, &session_scope(&state)))
}

/// Mute or unmute every session in this workspace (ADR-0093).
#[tauri::command]
pub fn set_workspace_muted(state: Session, muted: bool) -> Result<bool, String> {
    update_session_flags(
        &state.config_path,
        &session_scope(&state),
        &ChannelId::new("*"),
        |flags| {
            flags.muted = muted;
        },
    )?;
    let _ = state.window().emit(
        "cowbot-session-status",
        serde_json::json!({ "channel_id": "*", "muted": muted }),
    );
    Ok(muted)
}

/// Display status for a run, derived from its assignments.
fn overview_status(assignments: &[Assignment]) -> &'static str {
    use AssignmentStatus::*;
    if assignments.is_empty() {
        return "queued";
    }
    if assignments
        .iter()
        .any(|assignment| assignment.status == Running)
    {
        return "running";
    }
    if assignments
        .iter()
        .any(|assignment| assignment.status == NeedsInput)
    {
        return "needs_input";
    }
    if assignments
        .iter()
        .any(|assignment| assignment.status == Waiting)
    {
        return "waiting";
    }
    if assignments
        .iter()
        .any(|assignment| assignment.status == Resume)
    {
        return "resume";
    }
    if assignments
        .iter()
        .any(|assignment| assignment.status == Queued)
    {
        return "queued";
    }
    if assignments
        .iter()
        .any(|assignment| assignment.status == Failed)
    {
        return "failed";
    }
    if assignments
        .iter()
        .all(|assignment| assignment.status == Cancelled)
    {
        return "cancelled";
    }
    "completed"
}

fn overview_detail(assignment: &Assignment) -> Option<String> {
    if let Some(error) = &assignment.last_error {
        return Some(error.clone());
    }
    match &assignment.outcome {
        Some(AssignmentOutcome::Completed { output }) => Some(output.clone()),
        Some(AssignmentOutcome::Failed { error }) => Some(error.clone()),
        Some(AssignmentOutcome::Cancelled { reason }) => Some(reason.clone()),
        None => None,
    }
}

/// Assignments of a run, including its crew tasks.
///
/// The local runtime answers from one query that follows `run_group`; a server
/// workspace combines its assignments route with the tasks it lists, so the
/// background panel shows the same groups in both modes.
async fn run_assignments(
    state: &WindowSession,
    run_id: &TaskId,
) -> Result<Vec<Assignment>, String> {
    if let Some(client) = state.local_client.as_deref() {
        return client
            .list_run_assignments(run_id)
            .await
            .map_err(|error| error.to_string());
    }
    let mut assignments = state
        .client
        .list_assignments(run_id)
        .await
        .map_err(|error| error.to_string())?;
    let tasks = state
        .client
        .list_tasks()
        .await
        .map_err(|error| error.to_string())?;
    for task in tasks
        .iter()
        .filter(|task| task.run_group.as_ref() == Some(run_id))
    {
        assignments.extend(
            state
                .client
                .list_assignments(&task.id)
                .await
                .map_err(|error| error.to_string())?,
        );
    }
    Ok(assignments)
}

/// The newest tool call in a run, from any task in its group.
async fn latest_run_tool_call(
    state: &WindowSession,
    run_id: &TaskId,
) -> Result<Option<ToolCallRecord>, String> {
    if let Some(client) = state.local_client.as_deref() {
        return client
            .latest_tool_call_for_task(run_id)
            .await
            .map_err(|error| error.to_string());
    }
    // A server route exists per run, so walk the group's runs and keep the
    // newest call.
    let mut members = vec![run_id.clone()];
    if let Ok(tasks) = state.client.list_tasks().await {
        members.extend(
            tasks
                .into_iter()
                .filter(|task| task.run_group.as_ref() == Some(run_id))
                .map(|task| task.id),
        );
    }
    let mut latest: Option<ToolCallRecord> = None;
    for member in members {
        for run in state
            .client
            .list_runs(&member)
            .await
            .map_err(|error| error.to_string())?
        {
            for call in state
                .client
                .list_tool_calls(&run.id)
                .await
                .map_err(|error| error.to_string())?
            {
                if latest
                    .as_ref()
                    .map(|current| call.created_at > current.created_at)
                    .unwrap_or(true)
                {
                    latest = Some(call);
                }
            }
        }
    }
    Ok(latest)
}

/// One summary entry per run group for sidebar cards and the background panel.
///
/// A server workspace has no worktrees on this machine, so the cards it shows
/// carry assignments only. The rest is computed the same way in both modes.
#[tauri::command]
pub async fn list_task_overview(state: Session) -> Result<Vec<TaskOverviewEntry>, String> {
    let tasks = state
        .client
        .list_tasks()
        .await
        .map_err(|error| error.to_string())?;
    let worktree_by_task: HashMap<String, TaskWorktree> = match state.local_client.as_deref() {
        Some(client) => client
            .list_worktrees()
            .await
            .map_err(|error| error.to_string())?
            .into_iter()
            .map(|worktree| (worktree.task_id.0.clone(), worktree))
            .collect(),
        None => HashMap::new(),
    };

    // A conversation's worktree is owned by a hidden task that never appears in
    // the task list; it still needs a sidebar card and its status comment.
    let mut conversation_worktrees: HashMap<String, (TaskWorktree, String)> = HashMap::new();
    if !worktree_by_task.is_empty() {
        if let Ok(summaries) = state.client.list_conversation_summaries().await {
            for summary in summaries {
                let Some(owner) = summary.settings.worktree_task_id.as_ref() else {
                    continue;
                };
                if let Some(worktree) = worktree_by_task.get(&owner.0) {
                    if worktree.status != WorktreeStatus::Removed {
                        conversation_worktrees.insert(
                            summary.channel.id.0.clone(),
                            (worktree.clone(), summary.channel.name.clone()),
                        );
                    }
                }
            }
        }
    }

    let mut groups: HashMap<String, Vec<Task>> = HashMap::new();
    for task in tasks {
        let run_id = task
            .run_group
            .as_ref()
            .map(|id| id.0.clone())
            .unwrap_or_else(|| task.id.0.clone());
        groups.entry(run_id).or_default().push(task);
    }

    let mut entries = Vec::new();
    for (run_id, group_tasks) in groups {
        let worktree = worktree_by_task.get(&run_id).cloned();
        let assignments = run_assignments(&state, &TaskId::new(run_id.clone())).await?;
        if assignments.is_empty() && worktree.is_none() {
            continue;
        }
        let Some(owner) = group_tasks.iter().find(|task| task.id.0 == run_id) else {
            continue;
        };
        if owner.archived || owner.source.is_turn() {
            continue;
        }

        let started_at = assignments
            .iter()
            .map(|assignment| assignment.created_at.to_rfc3339())
            .chain(
                worktree
                    .iter()
                    .map(|worktree| worktree.created_at.to_rfc3339()),
            )
            .min();
        let updated_at = assignments
            .iter()
            .map(|assignment| assignment.updated_at.to_rfc3339())
            .chain(
                worktree
                    .iter()
                    .map(|worktree| worktree.updated_at.to_rfc3339()),
            )
            .max();
        let (Some(started_at), Some(updated_at)) = (started_at, updated_at) else {
            continue;
        };

        let completed = assignments
            .iter()
            .filter(|assignment| assignment.status.is_terminal())
            .count() as u32;
        let total = assignments.len() as u32;
        let latest_tool_call = latest_run_tool_call(&state, &TaskId::new(run_id.clone())).await?;
        let title = if owner.title.trim().is_empty() {
            owner.description.clone()
        } else {
            owner.title.clone()
        };
        let channel_id = owner
            .channel_id
            .as_ref()
            .map(|channel| channel.0.clone())
            .or_else(|| {
                group_tasks
                    .iter()
                    .find_map(|task| task.channel_id.as_ref().map(|channel| channel.0.clone()))
            });

        let mut overview_assignments = Vec::with_capacity(assignments.len());
        for assignment in &assignments {
            let question = if assignment.status == AssignmentStatus::NeedsInput {
                state
                    .client
                    .list_assignment_events(&assignment.id)
                    .await
                    .map_err(|error| error.to_string())?
                    .into_iter()
                    .rev()
                    .find(|event| event.kind == AssignmentEventKind::NeedsInput)
                    .and_then(|event| event.detail)
            } else {
                None
            };
            overview_assignments.push(TaskOverviewAssignment {
                id: assignment.id.0.clone(),
                assignee: assignment.assignee.0.clone(),
                status: assignment.status,
                detail: overview_detail(assignment),
                question,
            });
        }

        entries.push(TaskOverviewEntry {
            run_id,
            title,
            channel_id,
            status: overview_status(&assignments).to_string(),
            progress: TaskOverviewProgress { completed, total },
            assignments: overview_assignments,
            worktree,
            latest_tool_call,
            started_at,
            updated_at,
        });
    }

    for (channel_id, (worktree, name)) in conversation_worktrees {
        let run_id = worktree.task_id.0.clone();
        let assignments = run_assignments(&state, &TaskId::new(run_id.clone())).await?;
        let completed = assignments
            .iter()
            .filter(|assignment| assignment.status.is_terminal())
            .count() as u32;
        let total = assignments.len() as u32;
        let started_at = worktree.created_at.to_rfc3339();
        let updated_at = worktree.updated_at.to_rfc3339();
        let mut overview_assignments = Vec::with_capacity(assignments.len());
        for assignment in &assignments {
            overview_assignments.push(TaskOverviewAssignment {
                id: assignment.id.0.clone(),
                assignee: assignment.assignee.0.clone(),
                status: assignment.status,
                detail: overview_detail(assignment),
                question: None,
            });
        }
        entries.push(TaskOverviewEntry {
            run_id,
            title: format!("Worktree · {name}"),
            channel_id: Some(channel_id.clone()),
            status: overview_status(&assignments).to_string(),
            progress: TaskOverviewProgress { completed, total },
            assignments: overview_assignments,
            worktree: Some(worktree),
            latest_tool_call: None,
            started_at,
            updated_at,
        });
    }

    entries.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
    Ok(entries)
}

#[tauri::command]
pub async fn cancel_task(state: Session, task_id: String, reason: String) -> Result<(), String> {
    state
        .client
        .cancel_task(&TaskId::new(task_id), &reason)
        .await
        .map_err(|error| error.to_string())
}

/// Stop a running conversation, group, or task turn (ADR-0041).
///
/// Returns whether a live turn was stopped. The turn keeps the text it
/// produced, stored with a stopped marker, and reloads show that state.
#[tauri::command]
pub async fn cancel_turn(state: Session, turn_id: String) -> Result<bool, String> {
    state
        .client
        .cancel_turn(&TurnId::new(turn_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn archive_task(state: Session, task_id: String) -> Result<Task, String> {
    state
        .client
        .archive_task(&TaskId::new(task_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn unarchive_task(state: Session, task_id: String) -> Result<Task, String> {
    state
        .client
        .unarchive_task(&TaskId::new(task_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn approve_task_plan(state: Session, task_id: String) -> Result<Task, String> {
    state
        .client
        .approve_task_plan(&TaskId::new(task_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn answer_question(
    state: Session,
    assignment_id: String,
    answer: String,
) -> Result<Assignment, String> {
    state
        .client
        .answer_question(&AssignmentId::new(assignment_id), &answer)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn list_assignments(state: Session, task_id: String) -> Result<Vec<Assignment>, String> {
    state
        .client
        .list_assignments(&TaskId::new(task_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn list_assignment_events(
    state: Session,
    assignment_id: String,
) -> Result<Vec<AssignmentEvent>, String> {
    state
        .client
        .list_assignment_events(&AssignmentId::new(assignment_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn list_runs(state: Session, task_id: String) -> Result<Vec<Run>, String> {
    state
        .client
        .list_runs(&TaskId::new(task_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn list_tool_calls(
    state: Session,
    run_id: String,
) -> Result<Vec<ToolCallRecord>, String> {
    state
        .client
        .list_tool_calls(&RunId::new(run_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn pending_approvals(state: Session) -> Result<Vec<Approval>, String> {
    state
        .client
        .pending_approvals()
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn decide_approval(
    state: Session,
    approval_id: String,
    approved: bool,
    for_session: Option<bool>,
) -> Result<Approval, String> {
    let approval_id = ApprovalId::new(approval_id);
    let result = if for_session.unwrap_or(false) {
        state
            .client
            .decide_approval_for_session(&approval_id, approved)
            .await
    } else {
        state.client.decide_approval(&approval_id, approved).await
    };
    result.map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn session_decisions(
    state: Session,
) -> Result<Vec<cowbot_client::SessionDecisionView>, String> {
    state
        .client
        .session_decisions()
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn clear_session_decisions(state: Session) -> Result<(), String> {
    state
        .client
        .clear_session_decisions()
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn list_permission_rules(state: Session) -> Result<Vec<PermissionRule>, String> {
    state
        .client
        .list_permission_rules()
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn create_permission_rule(
    state: Session,
    tool: String,
    command: Option<String>,
    decision: RuleDecision,
) -> Result<PermissionRule, String> {
    state
        .client
        .create_permission_rule(&tool, command.as_deref(), decision)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn set_permission_rule_enabled(
    state: Session,
    rule_id: String,
    enabled: bool,
) -> Result<PermissionRule, String> {
    state
        .client
        .set_permission_rule_enabled(&rule_id, enabled)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn delete_permission_rule(state: Session, rule_id: String) -> Result<(), String> {
    state
        .client
        .delete_permission_rule(&rule_id)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn get_workspace_policy(state: Session) -> Result<WorkspacePolicy, String> {
    state
        .client
        .workspace_policy()
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn set_bypass_critical(
    state: Session,
    bypass_critical: BypassCritical,
) -> Result<WorkspacePolicy, String> {
    state
        .client
        .set_bypass_critical(bypass_critical)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn list_audit_events(
    state: Session,
    limit: Option<u32>,
    source: Option<String>,
) -> Result<Vec<AuditEvent>, String> {
    state
        .client
        .list_audit_events(limit.unwrap_or(200).min(1_000), source.as_deref())
        .await
        .map_err(|error| error.to_string())
}

/// Token totals for one window, plus a cost where the user priced the model.
#[derive(Debug, Clone, Serialize)]
pub struct UsageView {
    pub report: UsageReport,
    pub costs: pricing::UsageCosts,
}

/// A usage report for the active workspace.
///
/// The tokens come from the client, which reads `llm_calls`; the cost is layered
/// on here because a price is device configuration and must not travel to a
/// server or into a workspace package (ADR-0076). The wallet a hosted server
/// charges lives on the connection, above, and not in this report (ADR-0077).
#[tauri::command]
pub async fn get_usage_report(
    state: Session,
    range: UsageRange,
    group_by: UsageGroupBy,
) -> Result<UsageView, String> {
    let report = state
        .client
        .usage_report(range, group_by)
        .await
        .map_err(|error| error.to_string())?;
    let config = load_config(&state)?;
    let costs = pricing::price_report(&report, &price_metadata(&config));
    Ok(UsageView { report, costs })
}

/// Every configured model's metadata, across providers.
///
/// A run records its model but not the provider that served it, so pricing
/// consults all of them; the first entry for a model wins, which for one model
/// on two providers is the one the workspace's active provider lists first.
fn price_metadata(
    config: &config::AppConfig,
) -> std::collections::BTreeMap<String, config::ModelMetadata> {
    let mut merged = std::collections::BTreeMap::new();
    let mut providers: Vec<&config::ProviderConfig> = Vec::new();
    if let Some(active) = config.active_provider() {
        providers.push(active);
    }
    providers.extend(
        config
            .providers
            .iter()
            .filter(|provider| Some(&provider.id) != config.active_provider_id.as_ref()),
    );
    for provider in providers {
        for (model, metadata) in &provider.model_metadata {
            merged
                .entry(model.clone())
                .or_insert_with(|| metadata.clone());
        }
    }
    merged
}

/// One provider as exposed to the frontend, without its API key.
#[derive(Debug, Clone, Serialize)]
pub struct ProviderView {
    pub id: String,
    pub name: String,
    pub protocol: config::ProviderProtocol,
    pub base_url: String,
    pub models: Vec<String>,
    pub model: String,
    pub model_metadata: BTreeMap<String, config::ModelMetadata>,
    pub has_api_key: bool,
    pub active: bool,
    /// Whether CowBot owns this provider. The settings view shows an official
    /// one as a signed-in account rather than an editable connection
    /// (ADR-0079).
    pub official: bool,
}

/// Model provider state rendered by the settings view.
#[derive(Debug, Clone, Serialize)]
pub struct ModelSettings {
    pub providers: Vec<ProviderView>,
    pub active_provider_id: Option<String>,
    pub active_label: String,
    pub config_path: String,
}

fn load_config(state: &WindowSession) -> Result<config::AppConfig, String> {
    config::load(&state.config_path)
        .map_err(|error| format!("failed to read {}: {error}", state.config_path.display()))
}

/// Registered projects and their current branches for the assistant context.
fn project_platform_context(state: &WindowSession) -> Option<String> {
    let config = load_config(state).ok()?;
    if config.projects.is_empty() {
        return None;
    }
    let mut lines = vec![
        "Registered git projects (create_task with project and base_branch runs the task in a worktree; enable_worktree with project turns on a worktree for this conversation):"
            .to_string(),
    ];
    for project in &config.projects {
        let branch = config::project_current_branch(&project.path)
            .unwrap_or_else(|| "unavailable".to_string());
        lines.push(format!(
            "- {} — current branch {} — {}",
            project.name, branch, project.path
        ));
    }
    Some(lines.join("\n"))
}

/// Write a changed configuration and hand it to every open window.
///
/// The file is device-wide, but each window holds its own provider handle, so a
/// provider saved in one window would otherwise leave the others calling the
/// one the user just replaced (ADR-0089).
fn persist_config(state: &Session, config: config::AppConfig) -> Result<config::AppConfig, String> {
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))?;
    state.sessions().apply_config(&config);
    Ok(config)
}

fn model_settings(state: &WindowSession, config: &config::AppConfig) -> ModelSettings {
    let active_id = config.active_provider().map(|provider| provider.id.clone());
    let providers = config
        .providers
        .iter()
        .map(|provider| ProviderView {
            id: provider.id.clone(),
            name: provider.name.clone(),
            protocol: provider.protocol,
            base_url: provider.base_url.clone(),
            models: provider.models.clone(),
            model: provider.model.clone(),
            model_metadata: provider.model_metadata.clone(),
            has_api_key: provider.api_key.is_some(),
            active: active_id.as_deref() == Some(provider.id.as_str()),
            official: provider.source.is_official(),
        })
        .collect();
    let active_label = config
        .active_provider()
        .map(|provider| provider.name.clone())
        .unwrap_or_else(|| "Offline mock model".to_string());
    ModelSettings {
        providers,
        active_provider_id: active_id,
        active_label,
        config_path: state.config_path.display().to_string(),
    }
}

#[tauri::command]
pub fn get_model_settings(state: Session) -> Result<ModelSettings, String> {
    let config = load_config(&state)?;
    Ok(model_settings(&state, &config))
}

/// Context meter values for one participant of a conversation.
#[derive(Debug, Clone, Serialize)]
pub struct ConversationParticipantView {
    pub agent_id: String,
    pub agent_name: String,
    pub system_tokens: u32,
    pub tool_tokens: u32,
    pub history_tokens: u32,
    pub latest_tokens: u32,
    pub total_tokens: u32,
    /// Estimated tokens the next turn's memory block would add.
    pub memory_tokens: u32,
    pub active_entries: u32,
    pub excluded_entries: u32,
    pub percent_used: Option<f32>,
    pub state: ContextUsageState,
    pub cache_last_run: CacheUsageSummary,
    pub cache_conversation: CacheUsageSummary,
}

/// Context meter values for one conversation.
#[derive(Debug, Clone, Serialize)]
pub struct ConversationContextView {
    pub channel_id: String,
    pub agent_id: String,
    pub model: String,
    pub provider_id: Option<String>,
    /// Provider display name, when one supplies the model.
    pub provider_name: Option<String>,
    /// Whether the conversation follows the desktop's default model.
    pub model_follows_default: bool,
    pub system_tokens: u32,
    pub tool_tokens: u32,
    pub history_tokens: u32,
    pub latest_tokens: u32,
    pub total_tokens: u32,
    pub active_entries: u32,
    pub excluded_entries: u32,
    /// Where the token counts came from: an exact model tokenizer or the
    /// character estimator.
    pub token_source: TokenSource,
    /// Label of the counter, for example `o200k_base`.
    pub token_counter: Option<String>,
    /// Estimated tokens the next turn's memory block would add.
    pub memory_tokens: u32,
    pub context_window: Option<u32>,
    pub max_output_tokens: Option<u32>,
    pub usable_tokens: Option<u32>,
    pub percent_used: Option<f32>,
    pub state: ContextUsageState,
    pub auto_compact: bool,
    pub compact_threshold: u32,
    pub router_enabled: bool,
    /// How an unmentioned group message picks its responder (ADR-0042).
    pub routing_mode: String,
    /// Participants kept in the roster but never selected.
    pub muted_participants: Vec<String>,
    /// Whether group replies are stripped of speaker labels and cross-talk.
    pub reply_cleanup: bool,
    pub default_responder: Option<String>,
    /// Whether this conversation's turns run in its project worktree (ADR-0092).
    pub worktree_enabled: bool,
    pub worktree_project_id: Option<String>,
    pub worktree_task_id: Option<String>,
    /// Current worktree record, when a checkout was requested or prepared.
    pub worktree: Option<TaskWorktree>,
    pub cache_last_turn: CacheUsageSummary,
    pub cache_conversation: CacheUsageSummary,
    /// One entry per participant; the top-level fields mirror the first.
    pub participants: Vec<ConversationParticipantView>,
}

/// Provider and model a conversation's next turn will use.
///
/// A conversation that follows the default resolves through the active
/// provider, so it picks up a changed default. A pinned conversation keeps the
/// pair recorded at creation while that provider still exists; once the
/// provider is gone it falls back to the active default instead of sending a
/// model name the new endpoint may not serve (ADR-0049).
fn effective_conversation_model(
    state: &WindowSession,
    settings: &cowbot_core::conversation::ConversationSettings,
) -> (Option<String>, String) {
    if !settings.model_follows_default {
        if let Some(provider_id) = settings.provider_id.as_deref() {
            let provider_exists = load_config(state)
                .ok()
                .and_then(|config| config.provider(provider_id).map(|_| ()))
                .is_some();
            if provider_exists {
                return (Some(provider_id.to_string()), settings.model.clone());
            }
        }
    }
    let (_, model) = state.runtime_model();
    let provider_id = load_config(state)
        .ok()
        .and_then(|config| config.active_provider().map(|provider| provider.id.clone()));
    (provider_id, model)
}

/// Provider/model of a conversation, falling back to the active runtime when
/// the conversation follows the default or its provider was removed.
fn conversation_runtime(
    state: &WindowSession,
    settings: &cowbot_core::conversation::ConversationSettings,
) -> (Arc<dyn LlmProvider>, String) {
    let (provider_id, model) = effective_conversation_model(state, settings);
    if let Some(provider_id) = provider_id.as_deref() {
        if let Ok(config) = load_config(state) {
            if let Some(provider) = config.provider(provider_id) {
                return (
                    config::build_remote_provider(
                        provider.protocol,
                        &provider.base_url,
                        provider.api_key.clone(),
                    ),
                    model,
                );
            }
        }
    }
    let (llm, _) = state.runtime_model();
    (llm, model)
}

/// Context window and output limit metadata recorded for the conversation model.
fn conversation_window(
    state: &WindowSession,
    settings: &cowbot_core::conversation::ConversationSettings,
) -> (Option<u32>, Option<u32>) {
    let Ok(config) = load_config(state) else {
        return (None, None);
    };
    let (provider_id, model) = effective_conversation_model(state, settings);
    let provider = provider_id
        .as_deref()
        .and_then(|id| config.provider(id))
        .or_else(|| config.active_provider());
    provider
        .and_then(|provider| provider.model_metadata.get(&model))
        .map(|metadata| (metadata.context_window, metadata.max_output_tokens))
        .unwrap_or((None, None))
}

/// Window metadata for a model the run recorded, from any configured provider.
///
/// A task run records its model with its LLM calls but not the provider that
/// served it, so the active provider is preferred and the rest are searched.
fn model_window(state: &WindowSession, model: &str) -> (Option<u32>, Option<u32>) {
    let Ok(config) = load_config(state) else {
        return (None, None);
    };
    config
        .active_provider()
        .and_then(|provider| provider.model_metadata.get(model))
        .or_else(|| {
            config
                .providers
                .iter()
                .find_map(|provider| provider.model_metadata.get(model))
        })
        .map(|metadata| (metadata.context_window, metadata.max_output_tokens))
        .unwrap_or((None, None))
}

async fn conversation_context_view(
    state: &WindowSession,
    channel_id: &ChannelId,
) -> Result<ConversationContextView, String> {
    let context: ConversationContext = state
        .client
        .conversation_context(channel_id)
        .await
        .map_err(|error| error.to_string())?;
    let settings = state
        .client
        .conversation_settings(channel_id)
        .await
        .map_err(|error| error.to_string())?;
    let agents = state
        .client
        .list_agents()
        .await
        .map_err(|error| error.to_string())?;
    let tool_tokens = participant_tool_tokens(state, &context, &agents);
    let (context_window, max_output_tokens) = conversation_window(state, &settings);
    let mut view = context_view_from_parts(
        context,
        &settings,
        &tool_tokens,
        context_window,
        max_output_tokens,
    );
    // Report the pair the next turn will actually use, not a stale snapshot.
    let (provider_id, model) = effective_conversation_model(state, &settings);
    view.model = model;
    view.provider_id = provider_id.clone();
    if let (Some(client), Some(task_id)) = (state.local_client.as_deref(), &view.worktree_task_id) {
        view.worktree = client
            .task_worktree(&TaskId::new(task_id.clone()))
            .await
            .map_err(|error| error.to_string())?;
    }
    view.provider_name = provider_id.and_then(|id| {
        load_config(state)
            .ok()
            .and_then(|config| config.provider(&id).map(|provider| provider.name.clone()))
    });
    Ok(view)
}

/// Tool-schema tokens each conversation participant pays in every request.
///
/// Counted with the conversation model's tokenizer, so the meter's tool
/// segment matches the history and system counts beside it (ADR-0035).
fn participant_tool_tokens(
    state: &WindowSession,
    context: &ConversationContext,
    agents: &[AgentProfile],
) -> HashMap<AgentId, u32> {
    let counter = token_counter_for_model(&context.model);
    let participant_ids: Vec<AgentId> = if context.participants.is_empty() {
        vec![context.agent_id.clone()]
    } else {
        context
            .participants
            .iter()
            .map(|participant| participant.agent_id.clone())
            .collect()
    };
    let mut tool_tokens = HashMap::new();
    for agent_id in participant_ids {
        if let Some(agent) = agents.iter().find(|agent| agent.id == agent_id) {
            let tokens = serde_json::to_string(&state.tools.definitions_for(&agent.tools))
                .map(|serialized| counter.count(&serialized))
                .unwrap_or(0);
            tool_tokens.insert(agent_id, tokens);
        }
    }
    tool_tokens
}

fn context_view_from_parts(
    context: ConversationContext,
    settings: &cowbot_core::conversation::ConversationSettings,
    tool_tokens: &HashMap<AgentId, u32>,
    context_window: Option<u32>,
    max_output_tokens: Option<u32>,
) -> ConversationContextView {
    let usable_tokens = usable_window(context_window, max_output_tokens);
    let mut participants = Vec::new();
    if context.participants.is_empty() {
        participants.push(participant_view(
            context.agent_id.0.clone(),
            String::new(),
            &context.projection,
            0,
            tool_tokens.get(&context.agent_id).copied().unwrap_or(0),
            context.cache_last_turn.clone(),
            context.cache_conversation.clone(),
            usable_tokens,
        ));
    } else {
        for participant in &context.participants {
            participants.push(participant_view(
                participant.agent_id.0.clone(),
                participant.agent_name.clone(),
                &participant.projection,
                participant.memory_tokens,
                tool_tokens.get(&participant.agent_id).copied().unwrap_or(0),
                participant.cache_last_run.clone(),
                participant.cache_conversation.clone(),
                usable_tokens,
            ));
        }
    }

    // The top-level fields mirror the first participant for older callers.
    let first = participants
        .first()
        .cloned()
        .expect("one participant view is always built");
    ConversationContextView {
        channel_id: context.channel_id.0,
        agent_id: context.agent_id.0,
        model: context.model,
        provider_id: context.provider_id,
        provider_name: None,
        model_follows_default: settings.model_follows_default,
        system_tokens: first.system_tokens,
        tool_tokens: first.tool_tokens,
        history_tokens: first.history_tokens,
        latest_tokens: first.latest_tokens,
        total_tokens: first.total_tokens,
        active_entries: first.active_entries,
        excluded_entries: first.excluded_entries,
        token_source: context.projection.token_source,
        token_counter: context.projection.token_counter.clone(),
        memory_tokens: first.memory_tokens,
        context_window,
        max_output_tokens,
        usable_tokens,
        percent_used: first.percent_used,
        state: first.state,
        auto_compact: settings.auto_compact,
        compact_threshold: settings.compact_threshold,
        router_enabled: settings.router_enabled,
        routing_mode: settings.routing_mode.as_str().to_string(),
        muted_participants: settings
            .muted_participants
            .iter()
            .map(|agent| agent.0.clone())
            .collect(),
        reply_cleanup: settings.reply_cleanup,
        default_responder: settings
            .default_responder
            .as_ref()
            .map(|agent| agent.0.clone()),
        worktree_enabled: settings.worktree_enabled,
        worktree_project_id: settings.worktree_project_id.clone(),
        worktree_task_id: settings.worktree_task_id.as_ref().map(|id| id.0.clone()),
        worktree: None,
        cache_last_turn: first.cache_last_run,
        cache_conversation: first.cache_conversation,
        participants,
    }
}

#[allow(clippy::too_many_arguments)]
fn participant_view(
    agent_id: String,
    agent_name: String,
    projection: &ContextProjection,
    memory_tokens: u32,
    tool_tokens: u32,
    cache_last_run: CacheUsageSummary,
    cache_conversation: CacheUsageSummary,
    usable_tokens: Option<u32>,
) -> ConversationParticipantView {
    let total_tokens = projection
        .total_tokens()
        .saturating_add(tool_tokens)
        .saturating_add(memory_tokens);
    let (percent_used, state) = context_usage_state(total_tokens, usable_tokens);
    ConversationParticipantView {
        agent_id,
        agent_name,
        system_tokens: projection.system_tokens,
        tool_tokens,
        history_tokens: projection.history_tokens,
        latest_tokens: projection.latest_tokens,
        total_tokens,
        memory_tokens,
        active_entries: projection.active_entries,
        excluded_entries: projection.excluded_entries,
        percent_used,
        state,
        cache_last_run,
        cache_conversation,
    }
}

/// A read-only preview of the request one turn or task run would send.
#[derive(Debug, Clone, Serialize)]
pub struct ContextPreviewView {
    /// `conversation`, `group`, or `task_run`.
    pub kind: PromptKind,
    pub channel_id: Option<String>,
    pub run_id: Option<String>,
    pub task_id: Option<String>,
    pub agent_id: String,
    pub agent_name: String,
    /// Conversation name or task title.
    pub title: String,
    pub plan: PromptPlan,
    /// Total the request would send, including the memory message.
    pub request_tokens: u32,
    pub context_window: Option<u32>,
    pub max_output_tokens: Option<u32>,
    pub usable_tokens: Option<u32>,
    pub percent_used: Option<f32>,
    pub state: ContextUsageState,
    /// True when the request would not fit the usable window.
    pub over_budget: bool,
}

impl ContextPreviewView {
    /// Attach window metadata and the over-budget state to a plan.
    #[allow(clippy::too_many_arguments)]
    fn from_plan(
        kind: PromptKind,
        channel_id: Option<String>,
        run_id: Option<String>,
        task_id: Option<String>,
        agent_id: String,
        agent_name: String,
        title: String,
        plan: PromptPlan,
        context_window: Option<u32>,
        max_output_tokens: Option<u32>,
    ) -> Self {
        let request_tokens = plan.request_tokens();
        let usable_tokens = usable_window(context_window, max_output_tokens);
        let (percent_used, state) = context_usage_state(request_tokens, usable_tokens);
        Self {
            kind,
            channel_id,
            run_id,
            task_id,
            agent_id,
            agent_name,
            title,
            plan,
            request_tokens,
            context_window,
            max_output_tokens,
            usable_tokens,
            percent_used,
            state,
            over_budget: usable_tokens.is_some_and(|usable| request_tokens >= usable),
        }
    }
}

/// Rebuild one conversation participant's next request without writing.
#[tauri::command]
pub async fn get_conversation_context_preview(
    state: Session,
    channel_id: String,
    agent_id: String,
    draft: Option<String>,
    plan_mode: Option<bool>,
) -> Result<ContextPreviewView, String> {
    let channel_id = ChannelId::new(channel_id);
    let agent_id = AgentId::new(agent_id);
    let settings = state
        .client
        .conversation_settings(&channel_id)
        .await
        .map_err(|error| error.to_string())?;
    let agents = state
        .client
        .list_agents()
        .await
        .map_err(|error| error.to_string())?;
    let agent = agents
        .iter()
        .find(|agent| agent.id == agent_id)
        .ok_or_else(|| format!("agent '{}' was not found", agent_id.0))?;
    let tools = state.tools.definitions_for(&agent.tools);
    let platform_context = project_platform_context(&state);
    let preview = state
        .client
        .conversation_context_preview(
            &channel_id,
            &agent_id,
            draft.as_deref(),
            platform_context.as_deref(),
            plan_mode.unwrap_or(false),
            &tools,
        )
        .await
        .map_err(|error| error.to_string())?;
    let title = state
        .client
        .get_channel(&channel_id)
        .await
        .map_err(|error| error.to_string())?
        .map(|channel| channel.name)
        .unwrap_or_default();
    let (context_window, max_output_tokens) = conversation_window(&state, &settings);
    Ok(ContextPreviewView::from_plan(
        preview.plan.kind,
        Some(preview.channel_id.0),
        None,
        None,
        preview.agent_id.0,
        preview.agent_name,
        title,
        preview.plan,
        context_window,
        max_output_tokens,
    ))
}

/// Rebuild the first request one task run sent without writing.
#[tauri::command]
pub async fn get_task_run_context_preview(
    state: Session,
    run_id: String,
) -> Result<ContextPreviewView, String> {
    let run_id = RunId::new(run_id);
    let (_, fallback_model) = state.runtime_model();
    let run = state
        .client
        .get_run(&run_id)
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("run '{}' was not found", run_id.0))?;
    let agents = state
        .client
        .list_agents()
        .await
        .map_err(|error| error.to_string())?;
    // Standard crew roles are transient; the run's snapshot is the profile
    // that actually executed it.
    let profile = run
        .agent_profile
        .clone()
        .or_else(|| {
            agents
                .iter()
                .find(|agent| agent.id == run.agent_id)
                .cloned()
        })
        .ok_or_else(|| format!("agent '{}' was not found", run.agent_id.0))?;
    let tools = state.tools.definitions_for(&profile.tools);
    let preview = state
        .client
        .task_run_context_preview(&run_id, &fallback_model, &tools)
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("run '{}' was not found", run_id.0))?;
    let (context_window, max_output_tokens) = model_window(&state, &preview.plan.model);
    Ok(ContextPreviewView::from_plan(
        preview.plan.kind,
        None,
        Some(preview.run_id.0),
        Some(preview.task_id.0),
        preview.agent_id.0,
        preview.agent_name,
        preview.task_title,
        preview.plan,
        context_window,
        max_output_tokens,
    ))
}

/// The redacted prompt snapshots recorded for a run, oldest first.
#[tauri::command]
pub async fn list_run_prompt_snapshots(
    state: Session,
    run_id: String,
) -> Result<Vec<PromptSnapshotSummary>, String> {
    state
        .client
        .list_run_prompt_snapshots(&RunId::new(run_id))
        .await
        .map_err(|error| error.to_string())
}

/// The newest prompt snapshots in the workspace, for the audit view.
#[tauri::command]
pub async fn list_recent_prompt_snapshots(
    state: Session,
    limit: Option<u32>,
) -> Result<Vec<PromptSnapshotSummary>, String> {
    state
        .client
        .list_recent_prompt_snapshots(limit.unwrap_or(100))
        .await
        .map_err(|error| error.to_string())
}

/// One recorded prompt snapshot, with the call links it belongs to.
#[tauri::command]
pub async fn get_llm_prompt_snapshot(
    state: Session,
    call_id: String,
) -> Result<Option<PromptSnapshotDetail>, String> {
    state
        .client
        .prompt_snapshot(&call_id)
        .await
        .map_err(|error| error.to_string())
}

/// The workspace prompt-snapshot settings.
#[tauri::command]
pub async fn get_prompt_snapshot_settings(
    state: Session,
) -> Result<PromptSnapshotSettings, String> {
    state
        .client
        .prompt_snapshot_settings()
        .await
        .map_err(|error| error.to_string())
}

/// Change whether snapshots are stored and how long they are kept.
#[tauri::command]
pub async fn update_prompt_snapshot_settings(
    state: Session,
    enabled: Option<bool>,
    retention_days: Option<u32>,
) -> Result<PromptSnapshotSettings, String> {
    state
        .client
        .update_prompt_snapshot_settings(enabled, retention_days)
        .await
        .map_err(|error| error.to_string())
}

/// Delete expired snapshots now and report how many went.
#[tauri::command]
pub async fn purge_prompt_snapshots(state: Session) -> Result<u64, String> {
    state
        .client
        .purge_prompt_snapshots()
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn create_conversation(
    state: Session,
    title: Option<String>,
    agent_id: Option<String>,
    agent_ids: Option<Vec<String>>,
    router_enabled: Option<bool>,
    default_responder: Option<String>,
    worktree_project_id: Option<String>,
) -> Result<Channel, String> {
    let config = load_config(&state)?;
    let (_, model) = state.runtime_model();
    let provider_id = config.active_provider().map(|provider| provider.id.clone());
    let mut participants = agent_ids
        .unwrap_or_default()
        .into_iter()
        .map(AgentId::new)
        .collect::<Vec<_>>();
    if participants.is_empty() {
        if let Some(agent_id) = agent_id {
            participants.push(AgentId::new(agent_id));
        }
    }
    state
        .client
        .create_conversation(&NewConversation {
            title,
            agent_ids: participants,
            provider_id,
            model,
            router_enabled: router_enabled.unwrap_or(false),
            default_responder: default_responder.map(AgentId::new),
            worktree_project_id,
        })
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn list_conversation_summaries(
    state: Session,
) -> Result<Vec<ConversationSummary>, String> {
    state
        .client
        .list_conversation_summaries()
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn list_conversation_participants(
    state: Session,
    channel_id: String,
) -> Result<Vec<ChannelParticipant>, String> {
    state
        .client
        .list_conversation_participants(&ChannelId::new(channel_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn list_conversation_turns(
    state: Session,
    channel_id: String,
    limit: Option<u32>,
) -> Result<Vec<ConversationTurn>, String> {
    state
        .client
        .list_conversation_turns(&ChannelId::new(channel_id), limit.unwrap_or(50))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn get_conversation_context(
    state: Session,
    channel_id: String,
) -> Result<ConversationContextView, String> {
    conversation_context_view(&state, &ChannelId::new(channel_id)).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn update_conversation_settings(
    state: Session,
    channel_id: String,
    auto_compact: Option<bool>,
    compact_threshold: Option<u32>,
    router_enabled: Option<bool>,
    default_responder: Option<String>,
    routing_mode: Option<String>,
    muted_participants: Option<Vec<String>>,
    reply_cleanup: Option<bool>,
    provider_id: Option<String>,
    model: Option<String>,
    model_follows_default: Option<bool>,
    worktree_enabled: Option<bool>,
    worktree_project_id: Option<String>,
) -> Result<ConversationContextView, String> {
    let channel_id = ChannelId::new(channel_id);
    let (mut provider_id, mut model) = (provider_id, model);
    if model_follows_default == Some(true) {
        // Following always carries the default's pair, so no reader sees the
        // flag without the snapshot it refers to (ADR-0049).
        if model.as_deref().map(str::trim).unwrap_or("").is_empty() {
            model = Some(state.runtime_model().1);
        }
        if provider_id.is_none() {
            provider_id = load_config(&state)
                .ok()
                .and_then(|config| config.active_provider().map(|provider| provider.id.clone()));
        }
    }
    state
        .client
        .update_conversation_settings(
            &channel_id,
            &ConversationSettingsUpdate {
                auto_compact,
                compact_threshold,
                router_enabled,
                default_responder: default_responder.map(AgentId::new),
                routing_mode: routing_mode
                    .as_deref()
                    .map(str::parse::<RoutingMode>)
                    .transpose()
                    .map_err(|_| format!("unknown routing mode '{:?}'", routing_mode))?,
                muted_participants: muted_participants
                    .map(|ids| ids.into_iter().map(AgentId::new).collect()),
                reply_cleanup,
                provider_id,
                model,
                model_follows_default,
                worktree_enabled,
                worktree_project_id,
            },
        )
        .await
        .map_err(|error| error.to_string())?;
    conversation_context_view(&state, &channel_id).await
}

#[tauri::command]
pub async fn compact_conversation(
    state: Session,
    channel_id: String,
    agent_id: Option<String>,
) -> Result<CompactionOutcome, String> {
    let channel_id = ChannelId::new(channel_id);
    let settings = state
        .client
        .conversation_settings(&channel_id)
        .await
        .map_err(|error| error.to_string())?;
    let (llm, model) = conversation_runtime(&state, &settings);
    match agent_id {
        Some(agent_id) => local(&state)?
            .compact_conversation_agent(&channel_id, &AgentId::new(agent_id), llm, &model)
            .await
            .map_err(|error| error.to_string()),
        None => local(&state)?
            .compact_conversation(&channel_id, llm, &model)
            .await
            .map_err(|error| error.to_string()),
    }
}

#[tauri::command]
pub async fn clear_conversation_context(
    state: Session,
    channel_id: String,
    agent_id: Option<String>,
) -> Result<u64, String> {
    let channel_id = ChannelId::new(channel_id);
    match agent_id {
        Some(agent_id) => state
            .client
            .clear_conversation_participant_context(&channel_id, &AgentId::new(agent_id))
            .await
            .map_err(|error| error.to_string()),
        None => state
            .client
            .clear_conversation_context(&channel_id)
            .await
            .map_err(|error| error.to_string()),
    }
}

#[tauri::command]
pub async fn get_memory_notes(
    state: Session,
    channel_id: Option<String>,
) -> Result<MemoryNotes, String> {
    let channel = channel_id.map(ChannelId::new);
    state
        .client
        .memory_notes(channel.as_ref())
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn save_memory_note(
    state: Session,
    channel_id: Option<String>,
    content: String,
) -> Result<NoteSave, String> {
    let saved = match channel_id {
        Some(channel_id) => {
            state
                .client
                .save_conversation_note(&ChannelId::new(channel_id), &content)
                .await
        }
        None => state.client.save_workspace_note(&content).await,
    };
    saved.map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn delete_memory_note(state: Session, channel_id: String) -> Result<u64, String> {
    state
        .client
        .delete_conversation_note(&ChannelId::new(channel_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn get_memory_settings(state: Session) -> Result<MemorySettings, String> {
    state
        .client
        .memory_settings()
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn update_memory_settings(
    state: Session,
    extraction_enabled: Option<bool>,
    recall_enabled: Option<bool>,
    notes_budget_tokens: Option<u32>,
    recall_budget_tokens: Option<u32>,
) -> Result<MemorySettings, String> {
    state
        .client
        .update_memory_settings(&MemorySettingsUpdate {
            extraction_enabled,
            recall_enabled,
            notes_budget_tokens,
            recall_budget_tokens,
        })
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn list_memory_entries(
    state: Session,
    status: Option<MemoryStatus>,
    agent_id: Option<String>,
    channel_id: Option<String>,
) -> Result<Vec<MemoryEntry>, String> {
    state
        .client
        .list_memory_entries(&MemoryFilter {
            status,
            agent_id: agent_id.map(AgentId::new),
            channel_id: channel_id.map(ChannelId::new),
        })
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn add_memory_entry(
    state: Session,
    content: String,
    kind: MemoryKind,
    agent_id: Option<String>,
    channel_id: Option<String>,
    pinned: Option<bool>,
) -> Result<MemorySave, String> {
    let new = NewMemory::user(content)
        .with_kind(kind)
        .with_scope(agent_id.map(AgentId::new), channel_id.map(ChannelId::new))
        .with_pinned(pinned.unwrap_or(false));
    state
        .client
        .add_memory_entry(new)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn update_memory_entry(
    state: Session,
    entry_id: String,
    content: Option<String>,
    kind: Option<MemoryKind>,
    pinned: Option<bool>,
) -> Result<MemorySave, String> {
    state
        .client
        .update_memory_entry(
            &entry_id,
            &MemoryUpdate {
                content,
                kind,
                pinned,
            },
        )
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn approve_memory_entry(state: Session, entry_id: String) -> Result<MemoryEntry, String> {
    state
        .client
        .approve_memory_entry(&entry_id)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn dismiss_memory_entry(state: Session, entry_id: String) -> Result<MemoryEntry, String> {
    state
        .client
        .dismiss_memory_entry(&entry_id)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn archive_memory_entry(state: Session, entry_id: String) -> Result<MemoryEntry, String> {
    state
        .client
        .archive_memory_entry(&entry_id)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn delete_memory_entry(state: Session, entry_id: String) -> Result<u64, String> {
    state
        .client
        .delete_memory_entry(&entry_id)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn preview_memory_recall(
    state: Session,
    channel_id: Option<String>,
    agent_id: String,
    query: String,
) -> Result<Option<RecalledMemory>, String> {
    let channel = channel_id.map(ChannelId::new);
    state
        .client
        .preview_memory_recall(channel.as_ref(), &AgentId::new(agent_id), &query)
        .await
        .map_err(|error| error.to_string())
}

/// Values submitted by the provider editor.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderDraft {
    #[serde(default)]
    pub provider_id: Option<String>,
    pub protocol: config::ProviderProtocol,
    pub name: String,
    pub base_url: String,
    #[serde(default)]
    pub models: Vec<String>,
    pub model: String,
    #[serde(default)]
    pub model_metadata: BTreeMap<String, config::ModelMetadata>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub clear_api_key: bool,
}

/// Mirror a new default provider/model into every conversation that follows it.
///
/// The stored snapshot is what meters, compaction, and previews count with, so
/// a following conversation is rewritten in the same command that changes the
/// default (ADR-0049).
async fn sync_following_conversations(
    state: &WindowSession,
    provider_id: Option<String>,
    model: &str,
) -> Result<(), String> {
    let summaries = state
        .client
        .list_conversation_summaries()
        .await
        .map_err(|error| error.to_string())?;
    let provider_id = provider_id.unwrap_or_default();
    for summary in summaries {
        if !summary.settings.model_follows_default {
            continue;
        }
        let update = ConversationSettingsUpdate {
            provider_id: Some(provider_id.clone()),
            model: Some(model.to_string()),
            ..Default::default()
        };
        state
            .client
            .update_conversation_settings(&summary.channel.id, &update)
            .await
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Apply a create or update to an in-memory configuration.
///
/// A blank API key keeps the stored one; `clear_api_key` removes it. The first
/// provider added to an empty configuration becomes active. Returns the id of
/// the provider that was written.
fn upsert_provider(
    config: &mut config::AppConfig,
    draft: &ProviderDraft,
) -> Result<String, String> {
    let typed_key = config::normalize_api_key(draft.api_key.as_deref());

    match draft.provider_id.as_deref() {
        Some(id) => {
            let index = config
                .providers
                .iter()
                .position(|provider| provider.id == id)
                .ok_or_else(|| format!("provider '{id}' was not found"))?;
            // Saving here would rewrite the provider as a manual one and take
            // it out of CowBot's hands while the account or the key still backs
            // it (ADR-0079).
            if config.providers[index].source.is_official() {
                return Err(
                    "This provider is managed by CowBot and cannot be edited here.".to_string(),
                );
            }
            let key = if draft.clear_api_key {
                None
            } else {
                typed_key.or_else(|| config.providers[index].api_key.clone())
            };
            config.providers[index] = config::make_provider(
                id.to_string(),
                &draft.name,
                draft.protocol,
                &draft.base_url,
                &draft.models,
                &draft.model,
                key.as_deref(),
                draft.model_metadata.clone(),
            )?;
            Ok(id.to_string())
        }
        None => {
            let id = config::new_provider_id(&config.providers);
            config.providers.push(config::make_provider(
                id.clone(),
                &draft.name,
                draft.protocol,
                &draft.base_url,
                &draft.models,
                &draft.model,
                typed_key.as_deref(),
                draft.model_metadata.clone(),
            )?);
            if config.active_provider().is_none() {
                config.active_provider_id = Some(id.clone());
            }
            Ok(id)
        }
    }
}

/// Create a provider when `provider_id` is absent, otherwise update it.
#[tauri::command]
pub async fn save_model_provider(
    state: Session,
    draft: ProviderDraft,
) -> Result<ModelSettings, String> {
    let mut config = load_config(&state)?;
    let provider_id = upsert_provider(&mut config, &draft)?;

    let config = persist_config(&state, config)?;

    // Saving the active provider can change the model runs use; keep the
    // snapshot of conversations that follow the default on that model.
    if config.active_provider_id.as_deref() == Some(provider_id.as_str()) {
        if let Some(provider) = config.provider(&provider_id) {
            let model = provider.model.clone();
            sync_following_conversations(&state, Some(provider_id), &model).await?;
        }
    }
    Ok(model_settings(&state, &config))
}

/// Select one of a provider's known models without resaving the provider.
///
/// Selecting a model also makes its provider the active one, so one action
/// answers "which model do my agents run" (ADR-0048).
#[tauri::command]
pub async fn set_active_model(
    state: Session,
    provider_id: String,
    model: String,
) -> Result<ModelSettings, String> {
    let mut config = load_config(&state)?;
    let index = config
        .providers
        .iter()
        .position(|provider| provider.id == provider_id)
        .ok_or_else(|| format!("provider '{provider_id}' was not found"))?;
    let provider = &config.providers[index];
    if !provider.models.iter().any(|known| known == &model) {
        return Err(format!(
            "model '{model}' is not known for provider '{}'",
            provider.name
        ));
    }
    config.providers[index].model = model.clone();
    config.active_provider_id = Some(provider_id.clone());

    let config = persist_config(&state, config)?;
    sync_following_conversations(&state, Some(provider_id), &model).await?;
    Ok(model_settings(&state, &config))
}

#[tauri::command]
pub async fn delete_model_provider(
    state: Session,
    provider_id: String,
) -> Result<ModelSettings, String> {
    let config = load_config(&state)?;
    if let Some(provider) = config.provider(&provider_id) {
        // CowBot owns this one: deleting it here would leave the account signed
        // in with no provider, which is a state only sign-out may create.
        if provider.source.is_official() {
            return Err(
                "CowBot manages this provider. Sign out instead of deleting it.".to_string(),
            );
        }
    }
    detach_provider(&state, &provider_id).await
}

/// Remove a provider and move every conversation that pointed at it.
///
/// Shared by the manual delete and the official sign-out so the two cannot
/// drift: a conversation pinned to a removed provider would otherwise keep a
/// stale model name, and one that follows the default must take the new
/// snapshot too (ADR-0049).
async fn detach_provider(state: &Session, provider_id: &str) -> Result<ModelSettings, String> {
    let mut config = load_config(state)?;
    let before = config.providers.len();
    config
        .providers
        .retain(|provider| provider.id != provider_id);
    if config.providers.len() == before {
        return Err(format!("provider '{provider_id}' was not found"));
    }
    if config.active_provider_id.as_deref() == Some(provider_id) {
        config.active_provider_id = None;
    }

    let config = persist_config(state, config)?;

    // A conversation pinned to the removed provider would otherwise keep a
    // stale model name; move it onto the new default. Conversations that
    // follow the default take the new snapshot too (ADR-0049).
    let (_, model) = state.runtime_model();
    let active_id = config
        .active_provider()
        .map(|provider| provider.id.clone())
        .unwrap_or_default();
    let summaries = state
        .client
        .list_conversation_summaries()
        .await
        .map_err(|error| error.to_string())?;
    for summary in summaries {
        let pinned_here = summary.settings.provider_id.as_deref() == Some(provider_id);
        if !summary.settings.model_follows_default && !pinned_here {
            continue;
        }
        let update = ConversationSettingsUpdate {
            provider_id: Some(active_id.clone()),
            model: Some(model.clone()),
            model_follows_default: pinned_here.then_some(true),
            ..Default::default()
        };
        state
            .client
            .update_conversation_settings(&summary.channel.id, &update)
            .await
            .map_err(|error| error.to_string())?;
    }
    Ok(model_settings(state, &config))
}

/// Whether this device is signed in to the official CowBot API (ADR-0079).
///
/// Never returns the session or the key: the frontend decides what to draw from
/// `signed_in` and `username`, and the plaintext has no reason to be there.
#[derive(Debug, Clone, Serialize)]
pub struct OfficialStatus {
    pub signed_in: bool,
    pub username: Option<String>,
    /// The provider this account created, when one still exists.
    pub provider_id: Option<String>,
    /// Where the account lives, for a "manage" link.
    pub account_url: String,
}

#[tauri::command]
pub fn official_status(state: Session) -> Result<OfficialStatus, String> {
    let config = load_config(&state)?;
    Ok(official_status_of(&config))
}

fn official_status_of(config: &config::AppConfig) -> OfficialStatus {
    OfficialStatus {
        signed_in: config.official.is_some(),
        username: config
            .official
            .as_ref()
            .map(|account| account.username.clone()),
        provider_id: official_slot(config),
        account_url: official::account_url(),
    }
}

/// The official API's prepaid wallet (ADR-0079).
///
/// This is not the customer-deployed server's credits (ADR-0077) — a device can
/// hold both at once — so the panel labels the two apart by name.
#[derive(Debug, Clone, Serialize)]
pub struct OfficialCredit {
    /// Prepaid money on the account.
    pub balance_usd: f64,
    /// Held against requests still in flight.
    pub reserved_usd: f64,
    /// What the relay will actually spend against: balance minus holds.
    pub available_usd: f64,
    /// The gateway's own verdict, which also folds in any quota ceiling.
    pub can_call: bool,
    /// Whether this deployment accepts redeem codes at all.
    pub redeem_enabled: bool,
    /// Newest movements first.
    pub entries: Vec<OfficialLedgerEntry>,
}

/// One movement of the official wallet.
#[derive(Debug, Clone, Serialize)]
pub struct OfficialLedgerEntry {
    pub amount_usd: f64,
    /// `manual`, `redeem`, `adjust`, or `crypto`.
    pub kind: String,
    pub note: Option<String>,
    /// RFC 3339, so the interface formats it in the device's locale.
    pub created_at: String,
}

/// Read the official account's balance and recent movements.
///
/// Needs a signed-in account: a key the user made on `cowbot.top` carries no
/// session, so the panel is not offered in that state.
#[tauri::command]
pub async fn official_credit(state: Session) -> Result<OfficialCredit, String> {
    let config = load_config(&state)?;
    let account = config
        .official
        .as_ref()
        .ok_or_else(|| "This device is not signed in to a CowBot account.".to_string())?;
    let client = official::OfficialClient::with_base(&account.base_url);
    let billing = client
        .billing(&account.session)
        .await
        .map_err(official_error)?;
    Ok(official_credit_of(billing))
}

/// Credit a redeem code to the official account and report the new balance.
///
/// The code is the credential here, so nothing else is asked for; the gateway's
/// refusal of unknown, used, and expired codes arrives as distinct errors the
/// panel words for itself.
#[tauri::command]
pub async fn official_redeem(state: Session, code: String) -> Result<OfficialCredit, String> {
    let code = code.trim().to_string();
    if code.is_empty() {
        return Err("Enter the redeem code.".to_string());
    }
    let config = load_config(&state)?;
    let account = config
        .official
        .as_ref()
        .ok_or_else(|| "This device is not signed in to a CowBot account.".to_string())?;
    let client = official::OfficialClient::with_base(&account.base_url);
    client
        .redeem(&account.session, &code)
        .await
        .map_err(official_error)?;
    // Re-read rather than trusting the redeem answer's single figure: the panel
    // shows holds, the ledger, and `can_call` too, and they change together.
    let billing = client
        .billing(&account.session)
        .await
        .map_err(official_error)?;
    Ok(official_credit_of(billing))
}

fn official_credit_of(billing: official::Billing) -> OfficialCredit {
    OfficialCredit {
        balance_usd: billing.balance_usd,
        reserved_usd: billing.reserved_usd,
        available_usd: billing.available_usd,
        can_call: billing.can_call,
        redeem_enabled: billing.redeem_enabled,
        entries: billing
            .ledger
            .data
            .into_iter()
            .map(|entry| OfficialLedgerEntry {
                amount_usd: entry.amount_usd,
                kind: entry.kind,
                note: entry.note,
                created_at: chrono::DateTime::from_timestamp_millis(entry.created_at)
                    .map(|at| at.to_rfc3339())
                    .unwrap_or_default(),
            })
            .collect(),
    }
}

/// Sign in with the account shared by `cowbot.top`, and set CowBot up with it.
///
/// The password is used here and dropped. What is written is the session, and
/// the provider this command creates — the key that provider holds is minted
/// once per device and never shown (ADR-0079).
#[tauri::command]
pub async fn official_sign_in(
    state: Session,
    username: String,
    password: String,
) -> Result<ModelSettings, String> {
    ensure_no_running_tasks(&state)?;
    let username = username.trim().to_string();
    if username.is_empty() {
        return Err("Enter your CowBot username.".to_string());
    }

    let client = official::OfficialClient::new();
    let signed_in = client
        .sign_in(&username, &password)
        .await
        .map_err(official_error)?;

    let mut config = load_config(&state)?;
    // A key is reused when this device still holds one the account lists as
    // active, so signing in again on the same computer does not litter the
    // account's key list with duplicates.
    let (key, key_id) = match reusable_official_key(&client, &config).await {
        Some((key, key_id)) => (key.clone(), key_id),
        None => {
            let created = client
                .create_key(&signed_in.session, &official::key_name())
                .await
                .map_err(official_error)?;
            (created.key.clone(), created.key_id())
        }
    };

    let models = client.models().await.map_err(official_error)?;
    let provider = official_provider(&signed_in, &models, &key, &config)?;
    let provider_id = provider.id.clone();
    upsert_official_provider(&mut config, provider);

    config.official = Some(config::OfficialAccount {
        session: signed_in.session.clone(),
        expires_at: signed_in.expires_at(),
        username: signed_in.user.username.clone(),
        user_id: signed_in.user.id,
        key_id,
        base_url: client.base_url().to_string(),
    });
    config.active_provider_id = Some(provider_id.clone());
    let config = persist_config(&state, config)?;

    let model = config
        .provider(&provider_id)
        .map(|provider| provider.model.clone())
        .unwrap_or_default();
    sync_following_conversations(&state, Some(provider_id), &model).await?;
    Ok(model_settings(&state, &config))
}

/// Sign out of the official account without touching the key.
///
/// The key stays on the account so signing back in on this device is instant and
/// its history stays continuous; removing it is [`official_remove_key`].
#[tauri::command]
pub async fn official_sign_out(state: Session) -> Result<ModelSettings, String> {
    ensure_no_running_tasks(&state)?;
    let config = load_config(&state)?;
    let provider_id = official_slot(&config);
    if provider_id.is_none() && config.official.is_none() {
        return Err("This device is not signed in to the CowBot API.".to_string());
    }
    // The provider holds the key and the model list; taking it out also moves
    // every conversation that was pinned to it, which is the half a sign-out
    // must not skip.
    if let Some(provider_id) = provider_id {
        detach_provider(&state, &provider_id).await?;
    }
    let mut config = load_config(&state)?;
    config.official = None;
    let config = persist_config(&state, config)?;
    Ok(model_settings(&state, &config))
}

/// Delete this device's key on the account and sign out.
///
/// Separate from sign-out because it is the only irreversible half: the account
/// loses a credential, and every other use of that key stops working.
#[tauri::command]
pub async fn official_remove_key(state: Session) -> Result<ModelSettings, String> {
    ensure_no_running_tasks(&state)?;
    let config = load_config(&state)?;
    let Some(account) = config.official.clone() else {
        return Err("This device is not signed in to the CowBot API.".to_string());
    };
    if let Some(key_id) = account.key_id {
        let client = official::OfficialClient::with_base(&account.base_url);
        // A key the account has already forgotten is the outcome this asks for,
        // so a missing one is not a failure.
        match client.delete_key(&account.session, key_id).await {
            Ok(()) | Err(official::OfficialError::Gone(_)) => {}
            Err(error) => return Err(official_error(error)),
        }
    }
    official_sign_out(state).await
}

fn official_error(error: official::OfficialError) -> String {
    // The card localizes the failure, and it needs to know which kind it was.
    // The message travels too, because the gateway knows things this build does
    // not; the code is the part the interface switches on.
    format!("official:{}:{error}", error.code())
}

/// Where the official provider lives in the configuration.
///
/// One slot serves both the account and a key the user made on the site, so a
/// switch between them keeps its id: conversations pinned to it survive.
fn official_slot(config: &config::AppConfig) -> Option<String> {
    config
        .providers
        .iter()
        .find(|provider| provider.source.is_official())
        .map(|provider| provider.id.clone())
}

/// Sign in to CowBot's relay with a key made on `cowbot.top`.
///
/// The account path needs a password and mints a key; this one asks for nothing
/// but the key, and arranges the provider around it the same way. The address,
/// protocol, and model list stay CowBot's, so nothing here is editable.
#[tauri::command]
pub async fn official_use_key(state: Session, api_key: String) -> Result<ModelSettings, String> {
    ensure_no_running_tasks(&state)?;
    let api_key = config::normalize_api_key(Some(&api_key))
        .ok_or_else(|| "Enter the API key you created on cowbot.top.".to_string())?;

    let mut config = load_config(&state)?;
    if config.official.is_some() {
        return Err(
            "This device is signed in to a CowBot account. Sign out before using a key."
                .to_string(),
        );
    }

    let client = official::OfficialClient::with_base(official::BASE_URL);
    client.verify_key(&api_key).await.map_err(official_error)?;
    let models = client.models().await.map_err(official_error)?;
    let provider_id = official_slot(&config).unwrap_or_else(|| "official-key".to_string());
    let provider = official_key_provider(&models, &api_key, &config, provider_id)?;
    let provider_id = provider.id.clone();
    upsert_official_provider(&mut config, provider);

    config.active_provider_id = Some(provider_id.clone());
    let config = persist_config(&state, config)?;

    let model = config
        .provider(&provider_id)
        .map(|provider| provider.model.clone())
        .unwrap_or_default();
    sync_following_conversations(&state, Some(provider_id), &model).await?;
    Ok(model_settings(&state, &config))
}

/// The stored key when the account still lists it as active.
async fn reusable_official_key(
    client: &official::OfficialClient,
    config: &config::AppConfig,
) -> Option<(String, Option<i64>)> {
    let account = config.official.as_ref()?;
    let provider = config
        .providers
        .iter()
        .find(|provider| provider.source.is_account())?;
    let key = provider.api_key.clone()?;
    let keys = client.keys(&account.session).await.ok()?;
    let listed = keys
        .iter()
        .find(|listed| listed.id.is_some() && listed.id == account.key_id)?;
    listed.is_active().then_some((key, account.key_id))
}

/// The metadata every model of CowBot's relay carries.
fn official_metadata(
    models: &[official::OfficialModel],
) -> BTreeMap<String, config::ModelMetadata> {
    models
        .iter()
        .map(|model| (model.id.clone(), model.metadata()))
        .collect()
}

fn official_model_ids(models: &[official::OfficialModel]) -> Vec<String> {
    models.iter().map(|model| model.id.clone()).collect()
}

/// A provider that points at the official relay for this account.
///
/// The id is the slot's existing one when there is one, so signing in after a
/// key-only session replaces the provider in place and every conversation
/// pinned to it keeps working (ADR-0079).
fn official_provider(
    signed_in: &official::SignIn,
    models: &[official::OfficialModel],
    key: &str,
    config: &config::AppConfig,
) -> Result<config::ProviderConfig, String> {
    let id = official_slot(config)
        .unwrap_or_else(|| config::AppConfig::official_provider_id(signed_in.user.id));
    let model_ids = official_model_ids(models);
    let model = config
        .provider(&id)
        .map(|provider| provider.model.clone())
        .or_else(|| model_ids.first().cloned())
        .ok_or_else(|| "The CowBot API reported no models.".to_string())?;

    config::make_official_provider(
        id,
        "CowBot",
        config::ProviderProtocol::OpenAi,
        &official::relay_url(),
        &model_ids,
        &model,
        Some(key),
        official_metadata(models),
    )
}

/// A provider for CowBot's relay that holds a key the user made on the site.
fn official_key_provider(
    models: &[official::OfficialModel],
    key: &str,
    config: &config::AppConfig,
    id: String,
) -> Result<config::ProviderConfig, String> {
    let model_ids = official_model_ids(models);
    let model = config
        .provider(&id)
        .map(|provider| provider.model.clone())
        .or_else(|| model_ids.first().cloned())
        .ok_or_else(|| "The CowBot API reported no models.".to_string())?;

    config::make_official_key_provider(
        id,
        "CowBot",
        config::ProviderProtocol::OpenAi,
        &official::relay_url(),
        &model_ids,
        &model,
        Some(key),
        official_metadata(models),
    )
}

/// Insert or replace the official provider, keeping the account's single entry.
fn upsert_official_provider(config: &mut config::AppConfig, provider: config::ProviderConfig) {
    config
        .providers
        .retain(|existing| !existing.source.is_official());
    config.providers.push(provider);
}

/// Select the provider used for crew runs; `None` selects the offline mock.
#[tauri::command]
pub async fn activate_model_provider(
    state: Session,
    provider_id: Option<String>,
) -> Result<ModelSettings, String> {
    let mut config = load_config(&state)?;
    match provider_id.as_deref() {
        Some(id) => {
            if config.providers.iter().all(|provider| provider.id != id) {
                return Err(format!("provider '{id}' was not found"));
            }
            // A provider list is one device file, so a choice made in one window
            // is the device's choice and `persist_config` hands the rebuilt
            // provider to every open window (ADR-0089).
            config.active_provider_id = Some(id.to_string());
        }
        None => config.active_provider_id = None,
    }

    let config = persist_config(&state, config)?;
    let snapshot = config
        .active_provider()
        .map(|provider| (provider.id.clone(), provider.model.clone()));
    let (provider_id, model) = match snapshot {
        Some((provider_id, model)) => (Some(provider_id), model),
        None => (None, state.runtime_model().1),
    };
    sync_following_conversations(&state, provider_id, &model).await?;
    Ok(model_settings(&state, &config))
}

/// First-run onboarding state for the desktop.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnboardingState {
    pub completed: bool,
    /// Absolute path of the workspace database the app opened.
    pub database: String,
    /// Folder that holds workspace databases.
    pub database_dir: String,
}

fn onboarding_state(config: &config::AppConfig, state: &WindowSession) -> OnboardingState {
    OnboardingState {
        completed: config.onboarding_completed,
        database: state.database_path.display().to_string(),
        database_dir: state.database_dir.display().to_string(),
    }
}

/// What the frontend needs to decide before the workspace opens.
#[tauri::command]
pub fn get_startup_status(state: State<'_, startup::StartupState>) -> startup::StartupStatus {
    state.status()
}

/// The user's answer to a startup question.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum StartupAction {
    /// Copy the database, then apply the pending migrations.
    UpgradeWithBackup,
    /// Replace the database with one of the reported backups.
    Restore { backup: String },
    /// Move the database aside and open an empty workspace.
    Fresh,
    /// Try the saved server again after a connection failure.
    Retry,
    /// Switch this device back to its local workspace.
    GoLocal,
}

/// Apply a startup decision and open the workspace when it becomes possible.
#[tauri::command]
pub async fn resolve_startup(
    app: AppHandle,
    state: State<'_, startup::StartupState>,
    action: StartupAction,
) -> Result<startup::StartupStatus, String> {
    if app
        .try_state::<sessions::Sessions>()
        .map(|sessions| sessions.get(sessions::MAIN_LABEL).is_some())
        .unwrap_or(false)
    {
        return Ok(startup::StartupStatus::Ready);
    }

    match action {
        StartupAction::UpgradeWithBackup => {
            let startup::StartupStatus::Upgrade { backup, .. } = state.status() else {
                return Err("This workspace does not need an upgrade.".to_string());
            };
            startup::backup_database(&state.db_path, Path::new(&backup))
                .map_err(|error| format!("failed to back up the database: {error}"))?;

            // Opening the database applies the migrations; inspecting first
            // would still report the old schema version.
            return open_workspace(&app, &state).await;
        }
        StartupAction::Restore { backup } => {
            startup::restore_from(Path::new(&backup), &state.db_path, &state.database_dir).await?;
        }
        StartupAction::Fresh => {
            startup::start_fresh(&state.db_path)?;
        }
        // A server that could not be opened is retried as it stands, or the
        // device is pointed back at its local workspace; there is no local
        // database to upgrade or replace in that state.
        StartupAction::Retry => {
            return open_workspace(&app, &state).await;
        }
        StartupAction::GoLocal => {
            let mut config = config::load(&state.config_path)
                .map_err(|error| format!("failed to read the configuration: {error}"))?;
            config.backend = config::BackendMode::Local;
            config::save(&state.config_path, &config)
                .map_err(|error| format!("failed to write the configuration: {error}"))?;
            // `finish` reads the configuration again, so opening now lands in
            // the local workspace instead of the unreachable server.
            return open_workspace(&app, &state).await;
        }
    }

    let next = startup::inspect(&state.db_path, &state.database_dir).await;
    state.set_status(next.clone());
    if next.is_ready() {
        return open_workspace(&app, &state).await;
    }
    Ok(next)
}

/// Finish startup and report what the window should show next.
async fn open_workspace(
    app: &AppHandle,
    state: &startup::StartupState,
) -> Result<startup::StartupStatus, String> {
    match crate::finish(app).await {
        Ok(()) => {
            state.set_status(startup::StartupStatus::Ready);
            Ok(startup::StartupStatus::Ready)
        }
        Err(error) => {
            crate::mark_failed(app, &error);
            Ok(state.status())
        }
    }
}

/// Close the app from the startup screen.
#[tauri::command]
pub fn quit_app(app: AppHandle) {
    app.exit(0);
}

/// Set the tray menu's labels to the interface language.
///
/// The shell cannot read the interface locale, so the window reports it. Only
/// the text changes: a tray menu cannot be replaced on Linux once it is set.
#[tauri::command]
pub fn set_tray_labels(app: AppHandle, open: String, quit: String) -> Result<(), String> {
    let Some(handles) = app.try_state::<crate::shell::TrayHandles>() else {
        // A tray that failed to build is not an error the window can act on.
        return Ok(());
    };
    handles
        .open
        .set_text(open)
        .and_then(|()| handles.quit.set_text(quit))
        .map_err(|error| error.to_string())
}

/// Whether closing the window hides CowBot instead of quitting.
#[tauri::command]
pub fn get_close_to_tray(state: Session) -> Result<bool, String> {
    Ok(load_config(&state)?.close_to_tray)
}

/// Persist whether closing the window hides CowBot instead of quitting.
#[tauri::command]
pub fn set_close_to_tray(state: Session, enabled: bool) -> Result<(), String> {
    crate::shell::set_close_to_tray(&state.config_path, enabled)
}

/// Whether a settled run or a waiting approval raises a system notification.
#[tauri::command]
pub fn get_notifications_enabled(state: Session) -> Result<bool, String> {
    Ok(load_config(&state)?.notifications_enabled)
}

/// Persist whether CowBot raises system notifications while it is hidden.
#[tauri::command]
pub fn set_notifications_enabled(state: Session, enabled: bool) -> Result<(), String> {
    let mut config = load_config(&state)?;
    config.notifications_enabled = enabled;
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))
}

/// The device-local notification sound (ADR-0093): `default`, `silent`,
/// `ping`, `pop`, or `chime`.
#[tauri::command]
pub fn get_notifications_sound(state: Session) -> Result<String, String> {
    Ok(load_config(&state)?.notifications_sound)
}

/// Persist the notification sound choice.
#[tauri::command]
pub fn set_notifications_sound(state: Session, sound: String) -> Result<(), String> {
    let trimmed = sound.trim().to_ascii_lowercase();
    if !matches!(
        trimmed.as_str(),
        "default" | "silent" | "ping" | "pop" | "chime"
    ) {
        return Err(format!("unknown notification sound '{sound}'"));
    }
    let mut config = load_config(&state)?;
    config.notifications_sound = trimmed;
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))
}

/// Point the app at another folder for workspace databases and restart.
#[tauri::command]
pub fn set_database_directory(
    app: AppHandle,
    state: State<'_, startup::StartupState>,
    path: String,
) -> Result<(), String> {
    let folder = PathBuf::from(path.trim());
    if !folder.is_absolute() {
        return Err("Choose an absolute folder.".to_string());
    }
    std::fs::create_dir_all(&folder)
        .map_err(|error| format!("failed to create {}: {error}", folder.display()))?;
    if !folder.is_dir() {
        return Err(format!("{} is not a folder.", folder.display()));
    }

    // Fail here rather than at the next launch when the folder is read-only.
    let probe = folder.join(".cowbot-write-test");
    std::fs::write(&probe, b"")
        .map_err(|error| format!("{} is not writable: {error}", folder.display()))?;
    let _ = std::fs::remove_file(&probe);

    let mut config = config::load(&state.config_path).unwrap_or_default();
    config.database_dir = Some(folder.to_string_lossy().into_owned());
    config.active_workspace_database = None;
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))?;
    app.restart();
}

#[tauri::command]
pub fn get_onboarding_state(state: Session) -> Result<OnboardingState, String> {
    let config = load_config(&state)?;
    Ok(onboarding_state(&config, &state))
}

/// Mark the guided first-run setup as completed or skipped.
#[tauri::command]
pub fn complete_onboarding(state: Session) -> Result<OnboardingState, String> {
    let mut config = load_config(&state)?;
    config.onboarding_completed = true;
    let config = persist_config(&state, config)?;
    Ok(onboarding_state(&config, &state))
}

/// Build version, update-check preference, and backend shown in Settings.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub version: String,
    pub auto_check_updates: bool,
    /// Schema version of the workspace database this build provides.
    pub database_schema: i64,
    /// `local` or `server`: which backend this device opened. Operations that
    /// need this machine hide themselves when it is `server` (ADR-0053).
    pub backend: String,
}

#[tauri::command]
pub fn get_app_info(app: AppHandle, state: Session) -> Result<AppInfo, String> {
    let auto_check_updates = load_config(&state)?.auto_check_updates;
    Ok(AppInfo {
        version: app.package_info().version.to_string(),
        auto_check_updates,
        database_schema: cowbot_client::latest_database_schema_version(),
        backend: backend_name(state.backend).to_string(),
    })
}

/// Persist whether CowBot checks for updates when it starts.
#[tauri::command]
pub fn set_auto_check_updates(state: Session, enabled: bool) -> Result<(), String> {
    let mut config = load_config(&state)?;
    config.auto_check_updates = enabled;
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))
}

/// The stored interface locale preference, or `None` to follow the system.
#[tauri::command]
pub fn get_ui_locale(state: Session) -> Result<Option<String>, String> {
    Ok(load_config(&state)?.ui_locale)
}

/// Persist the interface locale preference.
///
/// The backend stores the value without interpreting it; the frontend owns the
/// locale registry and falls back to the system language for unknown values.
#[tauri::command]
pub fn set_ui_locale(state: Session, locale: String) -> Result<(), String> {
    let locale = locale.trim();
    if locale.is_empty() || locale.len() > 35 {
        return Err("Unsupported interface locale.".to_string());
    }
    let mut config = load_config(&state)?;
    config.ui_locale = Some(locale.to_string());
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))
}

/// Whether agent names show a `bot` tag in the interface.
#[tauri::command]
pub fn get_show_agent_bot_tags(state: Session) -> Result<bool, String> {
    Ok(load_config(&state)?.show_agent_bot_tags)
}

/// Persist whether agent names show a `bot` tag in the interface.
#[tauri::command]
pub fn set_show_agent_bot_tags(state: Session, enabled: bool) -> Result<(), String> {
    let mut config = load_config(&state)?;
    config.show_agent_bot_tags = enabled;
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))
}

/// The saved skin and mode, plus every custom skin this device holds.
///
/// The backend only stores the values; the frontend owns the skin catalogue and
/// falls back to the CowBot skin for an id this build does not ship, so an older
/// configuration or a skin from a newer build never leaves the window unskinned.
#[derive(Debug, Clone, Serialize)]
pub struct AppearanceView {
    pub mode: String,
    pub active_skin: String,
    pub custom_skins: Vec<skins::CustomSkin>,
}

#[tauri::command]
pub fn get_appearance(state: Session) -> Result<AppearanceView, String> {
    let config = load_config(&state)?;
    let mode = config
        .appearance_mode
        .unwrap_or_else(|| "system".to_string());
    let custom_skins = skins::load(&state.skins_path);
    let active_skin = config
        .active_skin
        .filter(|id| {
            skins::BUILTIN_SKINS.contains(&id.as_str())
                || custom_skins.iter().any(|skin| &skin.id == id)
        })
        .unwrap_or_else(|| "cowbot".to_string());
    Ok(AppearanceView {
        mode,
        active_skin,
        custom_skins,
    })
}

/// Persist the light / dark / system mode.
#[tauri::command]
pub fn set_appearance_mode(state: Session, mode: String) -> Result<(), String> {
    let mode = mode.trim();
    if !matches!(mode, "light" | "dark" | "system") {
        return Err("Unsupported appearance mode.".to_string());
    }
    let mut config = load_config(&state)?;
    config.appearance_mode = Some(mode.to_string());
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))
}

/// Persist the active skin id.
#[tauri::command]
pub fn set_active_skin(state: Session, id: String) -> Result<(), String> {
    let id = id.trim();
    if !skins::exists(&state.skins_path, id) {
        return Err("Unsupported skin.".to_string());
    }
    let mut config = load_config(&state)?;
    config.active_skin = Some(id.to_string());
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))
}

/// Add or replace a custom skin.
#[tauri::command]
pub fn upsert_custom_skin(state: Session, skin: skins::CustomSkin) -> Result<(), String> {
    skins::upsert(&state.skins_path, skin)
}

/// Remove a custom skin.
///
/// If it was the active skin the selection moves back to CowBot, so the window
/// never points at a skin that is no longer there.
#[tauri::command]
pub fn delete_custom_skin(state: Session, id: String) -> Result<(), String> {
    skins::remove(&state.skins_path, &id)?;
    let mut config = load_config(&state)?;
    if config.active_skin.as_deref() == Some(id.as_str()) {
        config.active_skin = Some("cowbot".to_string());
        config::save(&state.config_path, &config)
            .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))?;
    }
    Ok(())
}

/// Parse and validate a `.cowskin` document without storing it.
///
/// Dragged files arrive as text and go through this same check, so a file from
/// another user crosses exactly one trust boundary whichever way it was opened.
#[tauri::command]
pub fn parse_skin_text(text: String) -> Result<skins::CustomSkin, String> {
    skins::parse_document(&text)
}

/// Read a `.cowskin` file and store the skin in it.
#[tauri::command]
pub fn import_skin_file(state: Session, path: String) -> Result<skins::CustomSkin, String> {
    let skin = skins::read_file(Path::new(&path))?;
    skins::upsert(&state.skins_path, skin.clone())?;
    Ok(skin)
}

/// Write a stored skin to `path` as a `.cowskin` document.
#[tauri::command]
pub fn export_skin_file(state: Session, id: String, path: String) -> Result<(), String> {
    let skin = skins::load(&state.skins_path)
        .into_iter()
        .find(|skin| skin.id == id)
        .ok_or_else(|| "Unknown skin.".to_string())?;
    skins::write_file(Path::new(&path), &skin)
}

/// Restart the app so an installed update takes effect.
#[tauri::command]
pub fn restart_app(app: AppHandle) {
    app.restart();
}

/// One workspace database offered by the desktop switcher.
#[derive(Debug, Clone, Serialize)]
pub struct WorkspaceView {
    pub database: String,
    pub name: String,
    pub active: bool,
    pub available: bool,
}

fn ensure_no_running_tasks(state: &WindowSession) -> Result<(), String> {
    let running = state.running.lock();
    if !running.is_empty() {
        return Err("Wait for running tasks to finish before changing workspaces.".to_string());
    }
    drop(running);

    let replies = state.replies.lock();
    if replies.is_empty() {
        Ok(())
    } else {
        Err(
            "Wait for agents to finish answering in channels before changing workspaces."
                .to_string(),
        )
    }
}

/// A server connection as the settings view sees it.
///
/// The token never crosses this boundary; the view only learns which account
/// and workspace are connected, so a screenshot or a log of the settings page
/// cannot leak a session.
#[derive(Debug, Clone, Serialize)]
pub struct ServerView {
    /// `local` or `server`: which backend this device opens.
    pub mode: String,
    /// Absolute origin of the saved connection, when one exists.
    pub base_url: Option<String>,
    /// Account that signed in, when one did.
    pub email: Option<String>,
    /// Workspace this device is bound to on that server.
    pub workspace_id: Option<String>,
    pub workspace_name: Option<String>,
    /// The account's wallet on the connected server, so Settings → Server can
    /// show it without a second call (ADR-0077).
    pub credit: Option<cowbot_client::CreditView>,
}

fn server_view(config: &config::AppConfig) -> ServerView {
    ServerView {
        mode: backend_name(config.backend).to_string(),
        base_url: config.server.as_ref().map(|saved| saved.base_url.clone()),
        email: config.server.as_ref().map(|saved| saved.email.clone()),
        workspace_id: config
            .server
            .as_ref()
            .map(|saved| saved.workspace_id.clone()),
        workspace_name: config
            .server
            .as_ref()
            .map(|saved| saved.workspace_name.clone()),
        // Filled by `get_server_settings` from the live client; the saved
        // configuration holds no money figure that could go stale.
        credit: None,
    }
}

/// The stored name of a backend mode, as the frontend sees it.
fn backend_name(backend: config::BackendMode) -> &'static str {
    match backend {
        config::BackendMode::Local => "local",
        config::BackendMode::Server => "server",
    }
}

#[tauri::command]
pub async fn get_server_settings(state: Session) -> Result<ServerView, String> {
    let mut view = server_view(&load_config(&state)?);
    // A wallet belongs to the live connection, not to the saved file: a
    // deployment that charges nothing reports `can_call: true` and the screen
    // hides the credits panel. A failed read leaves it `None` rather than
    // failing the whole settings page.
    if let Some(client) = state.server_client.as_deref() {
        view.credit = client.credit(1, 0).await.ok().map(|page| page.credit);
    }
    Ok(view)
}

/// One workspace the signed-in account can enter, for the sign-in picker.
#[derive(Debug, Clone, Serialize)]
pub struct ServerWorkspaceView {
    pub id: String,
    pub name: String,
    /// What this account may do in it, so the picker can say so and the member
    /// panel knows what the newly opened workspace will allow.
    pub role: Role,
}

/// The account and workspaces a sign-in would open, before anything is saved.
#[derive(Debug, Clone, Serialize)]
pub struct ServerProbe {
    pub workspaces: Vec<ServerWorkspaceView>,
}

/// Reach a server and sign in without changing where this device points.
///
/// Used by the settings form to list the account's workspaces before the user
/// chooses one, and by "Test connection" when a session is already saved. It
/// never writes the configuration, so a failed attempt leaves the open
/// workspace exactly as it was.
#[tauri::command]
pub async fn probe_server(
    base_url: String,
    email: String,
    password: String,
) -> Result<ServerProbe, String> {
    let base_url = config::normalize_base_url(&base_url)?;
    if email.trim().is_empty() || password.is_empty() {
        return Err("Enter the email and password for the server account.".to_string());
    }
    let client = cowbot_client::RemoteClient::sign_in(&base_url, email.trim(), &password, None)
        .await
        .map_err(|error| error.to_string())?;
    let workspaces = client
        .account_workspaces()
        .await
        .map_err(|error| error.to_string())?;
    Ok(ServerProbe {
        workspaces: workspaces
            .into_iter()
            .map(|workspace| ServerWorkspaceView {
                id: workspace.id,
                name: workspace.name,
                role: workspace.role,
            })
            .collect(),
    })
}

/// Sign in to a server, save the connection, and restart into it.
#[tauri::command]
pub async fn connect_server(
    app: AppHandle,
    state: Session,
    base_url: String,
    email: String,
    password: String,
    workspace_id: String,
) -> Result<(), String> {
    ensure_no_running_tasks(&state)?;
    let base_url = config::normalize_base_url(&base_url)?;
    if email.trim().is_empty() || password.is_empty() {
        return Err("Enter the email and password for the server account.".to_string());
    }
    if workspace_id.trim().is_empty() {
        return Err("Choose a workspace to open.".to_string());
    }

    // Sign in first: a server that refuses the account must not leave the
    // device pointed at a workspace it cannot open.
    let client = cowbot_client::RemoteClient::sign_in(
        &base_url,
        email.trim(),
        &password,
        Some(workspace_id.trim()),
    )
    .await
    .map_err(|error| error.to_string())?;
    let session = client.session().await.map_err(|error| error.to_string())?;

    let mut config = load_config(&state)?;
    config.backend = config::BackendMode::Server;
    config.server = Some(config::ServerConnection {
        base_url,
        email: session.user.email.clone(),
        workspace_id: session.workspace.id.0.clone(),
        workspace_name: session.workspace.name.clone(),
        token: client.token().to_string(),
    });
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))?;
    app.restart();
}

/// Join a server by redeeming an invitation, creating the account if needed.
///
/// The counterpart of `connect_server` for someone who has never signed in: the
/// invitation is the credential, so there is no password to sign in with first
/// (ADR-0066). On success the connection is saved and the app restarts into it,
/// exactly as signing in does — the session the server issued is the same kind.
#[tauri::command]
pub async fn redeem_invite(
    app: AppHandle,
    state: Session,
    base_url: String,
    invite_token: String,
    name: String,
    email: String,
    password: String,
) -> Result<(), String> {
    ensure_no_running_tasks(&state)?;
    let base_url = config::normalize_base_url(&base_url)?;
    if invite_token.trim().is_empty() {
        return Err("Enter the invitation code you were given.".to_string());
    }
    if name.trim().is_empty() || email.trim().is_empty() || password.is_empty() {
        return Err("Enter your name, email, and a password.".to_string());
    }

    // Nothing is written until the server has accepted the code, so a wrong or
    // expired one leaves this device pointed where it was.
    let client = cowbot_client::RemoteClient::redeem(
        &base_url,
        invite_token.trim(),
        name.trim(),
        email.trim(),
        &password,
    )
    .await
    .map_err(|error| error.to_string())?;
    let session = client.session().await.map_err(|error| error.to_string())?;

    let mut config = load_config(&state)?;
    config.backend = config::BackendMode::Server;
    config.server = Some(config::ServerConnection {
        base_url,
        email: session.user.email.clone(),
        workspace_id: session.workspace.id.0.clone(),
        workspace_name: session.workspace.name.clone(),
        token: client.token().to_string(),
    });
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))?;
    app.restart();
}

/// One of the account's server workspaces, for switching without signing in
/// again.
#[tauri::command]
pub async fn list_server_workspaces(state: Session) -> Result<Vec<ServerWorkspaceView>, String> {
    let Some(client) = state.server_client.clone() else {
        return Err("This device is not connected to a server.".to_string());
    };
    let workspaces = client
        .account_workspaces()
        .await
        .map_err(|error| error.to_string())?;
    Ok(workspaces
        .into_iter()
        .map(|workspace| ServerWorkspaceView {
            id: workspace.id,
            name: workspace.name,
            role: workspace.role,
        })
        .collect())
}

/// Open a different workspace on the saved server account.
#[tauri::command]
pub async fn switch_server_workspace(
    app: AppHandle,
    state: Session,
    workspace_id: String,
) -> Result<(), String> {
    ensure_no_running_tasks(&state)?;
    let mut config = load_config(&state)?;
    let Some(saved) = config.server.as_mut() else {
        return Err("This device is not connected to a server.".to_string());
    };
    if saved.workspace_id == workspace_id {
        return Err("That workspace is already open.".to_string());
    }
    // Confirm the account may still enter it, and learn its current name.
    let client =
        cowbot_client::RemoteClient::resume(&saved.base_url, &saved.token, Some(&workspace_id))
            .await
            .map_err(|error| error.to_string())?;
    let session = client.session().await.map_err(|error| error.to_string())?;
    saved.workspace_id = session.workspace.id.0.clone();
    saved.workspace_name = session.workspace.name.clone();
    config::save(&state.config_path, &config).map_err(|error| error.to_string())?;
    app.restart();
}

/// Stop using a server and restart into the local workspace.
///
/// The saved connection is kept, so switching back does not ask for the
/// password again; only `disconnect_server` forgets it.
#[tauri::command]
pub fn use_local_backend(app: AppHandle, state: Session) -> Result<(), String> {
    ensure_no_running_tasks(&state)?;
    let mut config = load_config(&state)?;
    config.backend = config::BackendMode::Local;
    config::save(&state.config_path, &config).map_err(|error| error.to_string())?;
    app.restart();
}

/// Forget the saved session and restart into the local workspace.
#[tauri::command]
pub fn disconnect_server(app: AppHandle, state: Session) -> Result<(), String> {
    ensure_no_running_tasks(&state)?;
    let mut config = load_config(&state)?;
    config.backend = config::BackendMode::Local;
    config.server = None;
    config::save(&state.config_path, &config).map_err(|error| error.to_string())?;
    app.restart();
}

#[tauri::command]
pub fn list_workspaces(state: Session) -> Result<Vec<WorkspaceView>, String> {
    let config = load_config(&state)?;
    // "Active" is this window's profile, not the one the next launch opens: with
    // several windows open the stored choice belongs to the main window, and a
    // profile is current for the window that shows it (ADR-0089).
    let active = if config.open_profiles_in_windows {
        state.active_database.clone()
    } else {
        config
            .active_workspace_database
            .clone()
            .unwrap_or_else(|| config::DEFAULT_DATABASE.to_string())
    };

    Ok(config
        .workspaces
        .iter()
        .map(|entry| WorkspaceView {
            database: entry.database.clone(),
            name: entry.name.clone(),
            active: entry.database == active,
            available: config::resolve_database_path(&state.database_dir, &entry.database)
                .map(|path| path.exists())
                .unwrap_or(false),
        })
        .collect())
}

/// Switch to another local workspace database and restart the app.
#[tauri::command]
pub async fn switch_workspace(
    state: Session,
    app: AppHandle,
    database: String,
) -> Result<(), String> {
    let path = config::resolve_database_path(&state.database_dir, &database)?;
    if !path.exists() {
        return Err("Workspace database was not found.".to_string());
    }

    // With profile windows on, a switch is another window and only this
    // window's own runs matter for it — which they do not, because nothing here
    // restarts. Restarting would end the work this device is showing in the
    // profile it is in, which is the one thing the switch exists to avoid
    // (ADR-0089).
    if load_config(&state)?.open_profiles_in_windows {
        open_profile_window(state, database).await?;
        return Ok(());
    }

    ensure_no_running_tasks(&state)?;
    let mut config = load_config(&state)?;
    config.active_workspace_database = Some(database);
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))?;

    app.restart();
}

/// Whether opening another local profile opens it in its own window.
///
/// Device-wide and off by default (ADR-0089): with it off, choosing a profile
/// restarts CowBot into it, which is the behaviour every existing installation
/// has. Read by the profile picker, which picks between the two switch commands.
#[tauri::command]
pub fn get_open_profiles_in_windows(state: Session) -> Result<bool, String> {
    Ok(load_config(&state)?.open_profiles_in_windows)
}

/// Persist whether profiles open in their own windows.
#[tauri::command]
pub fn set_open_profiles_in_windows(state: Session, enabled: bool) -> Result<(), String> {
    let mut config = load_config(&state)?;
    config.open_profiles_in_windows = enabled;
    if !enabled {
        // Turning the switch off is a promise that the next profile switch keeps
        // one window, so the profile windows still open are closed with it. The
        // stored entries go in the same write, or the next launch would restore
        // the windows this setting just ruled out.
        config.secondary_windows.clear();
    }
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))?;
    if !enabled {
        close_profile_windows(&state.app());
    }
    Ok(())
}

/// Every profile database a window has open.
#[tauri::command]
pub fn list_open_profile_windows(state: Session) -> Result<Vec<String>, String> {
    Ok(state.sessions().open_databases())
}

/// Open a local profile in its own window, or focus the window already showing
/// it.
///
/// Returns `true` when a window was created and `false` when an existing one
/// was focused, which is the answer the picker needs to say what happened. The
/// profile is opened before its window exists, so a window never appears only
/// to show a failure.
#[tauri::command]
pub async fn open_profile_window(state: Session, database: String) -> Result<bool, String> {
    let sessions = state.sessions();
    let paths = DevicePaths {
        data_dir: sessions.paths().data_dir.clone(),
        database_dir: sessions.paths().database_dir.clone(),
        config_path: sessions.paths().config_path.clone(),
        skins_path: sessions.paths().skins_path.clone(),
    };
    let path = config::resolve_database_path(&paths.database_dir, &database)?;
    if !path.exists() {
        return Err("Workspace database was not found.".to_string());
    }

    // A profile that is already open stays a single window: a second window over
    // one SQLite file would show one conversation list twice and make each
    // window's background work write over the other's idea of it.
    if let Some(label) = sessions.window_for_database(&database) {
        crate::shell::reveal_window(&state.app(), &label);
        return Ok(false);
    }

    // The runtime is installed before the window exists. A webview that loads
    // and asks for its session in the few milliseconds a window takes to appear
    // must find one; otherwise its first command is a refusal it would show on
    // screen.
    let label = sessions.next_profile_label();
    let session = sessions::build_local_session(&paths, &database).await?;
    let title = session_title(&session, &database).await;
    let session = sessions.install(&label, session);
    sessions::install_window_tasks(&state.app(), &label, session);

    let window = match build_profile_window(&state.app(), &label, None) {
        Ok(window) => window,
        Err(error) => {
            // A label no window ever used must not stay in the registry, or a
            // later window could inherit a client with no window behind it.
            sessions.close(&label);
            return Err(error);
        }
    };
    let _ = window.set_title(&title);
    sessions::remember_secondary_window(
        &paths,
        &label,
        &database,
        sessions::WindowBounds::of(&window),
    );
    sessions::remember_workspace(&paths, &database, &title);
    if let Err(error) = window.show() {
        sessions.close(&label);
        let _ = window.close();
        return Err(error.to_string());
    }
    let _ = window.set_focus();
    Ok(true)
}

/// The name a profile window's title bar shows: the profile's own name.
///
/// A window is told apart from the others by the profile it shows, which is the
/// name the user gave it when creating or importing it (ADR-0084).
pub(crate) async fn session_title(session: &WindowSession, database: &str) -> String {
    match session.client.session().await {
        Ok(current) => current.workspace.name,
        Err(_) => database.to_string(),
    }
}

/// Create one profile window, hidden until its runtime is installed.
///
/// It shares the main window's chrome so it looks like the same application, and
/// it is named `profile-<n>`, the pattern the capability lists.
fn build_profile_window(
    app: &AppHandle,
    label: &str,
    remembered: Option<&config::SecondaryWindow>,
) -> Result<tauri::WebviewWindow, String> {
    let mut config = app
        .config()
        .app
        .windows
        .first()
        .cloned()
        .ok_or_else(|| "the application has no window configuration to copy".to_string())?;
    config.label = label.to_string();
    config.title = "CowBot".to_string();
    config.visible = false;
    config.center = true;
    config.x = None;
    config.y = None;
    if let Some(entry) = remembered {
        if let (Some(width), Some(height)) = (entry.width, entry.height) {
            config.width = width;
            config.height = height;
        }
        config.x = entry.x;
        config.y = entry.y;
    }

    tauri::WebviewWindowBuilder::from_config(app, &config)
        .map_err(|error| error.to_string())?
        .build()
        .map_err(|error| error.to_string())
}

/// The device-wide paths, copied out of the registry for one operation.
pub(crate) fn device_paths(sessions: &sessions::Sessions) -> DevicePaths {
    DevicePaths {
        data_dir: sessions.paths().data_dir.clone(),
        database_dir: sessions.paths().database_dir.clone(),
        config_path: sessions.paths().config_path.clone(),
        skins_path: sessions.paths().skins_path.clone(),
    }
}

/// Create a remembered profile window and show it.
///
/// Called from a background task, so the window itself is built on the main
/// thread; this function only queues it and logs a window that cannot be shown.
pub(crate) fn show_profile_window(app: &AppHandle, entry: &config::SecondaryWindow, title: &str) {
    let handle = app.clone();
    let entry = entry.clone();
    let title = title.to_string();
    let queued = app.run_on_main_thread(move || {
        let handle = handle.clone();
        let entry = entry.clone();
        let title = title.clone();
        match build_profile_window(&handle, &entry.label, Some(&entry)) {
            Ok(window) => {
                let _ = window.set_title(&title);
                if let Err(error) = window.show() {
                    eprintln!("warning: a profile window could not be shown: {error}");
                }
            }
            Err(error) => {
                eprintln!(
                    "warning: profile window '{}' could not be created: {error}",
                    entry.label
                );
                let sessions = handle.state::<sessions::Sessions>();
                sessions::forget_secondary_window(sessions.paths(), &entry.label);
            }
        }
    });
    if let Err(error) = queued {
        eprintln!("warning: a profile window could not be queued: {error}");
    }
}

/// Close a profile window.
///
/// Refused while that window is executing a task or answering a message: the
/// work runs in this process and would be lost with the window. The main window
/// and a window that is not a profile are refused too.
#[tauri::command]
pub fn close_profile_window(state: Session, label: String) -> Result<(), String> {
    if label == sessions::MAIN_LABEL {
        return Err("The main window cannot be closed from here.".to_string());
    }
    let sessions = state.sessions();
    let Some(session) = sessions.get(&label) else {
        return Err("This window has no profile open.".to_string());
    };
    if session.work_in_flight() {
        return Err(
            "This profile is still running a task or answering a message. Stop it before closing \
             the window."
                .to_string(),
        );
    }
    if let Some(window) = state.app().get_webview_window(&label) {
        window.close().map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Close every profile window, for switching the feature off.
fn close_profile_windows(app: &AppHandle) {
    let Some(sessions) = app.try_state::<sessions::Sessions>() else {
        return;
    };
    let labels: Vec<String> = sessions
        .open_windows()
        .into_iter()
        .map(|(label, _)| label)
        .filter(|label| label != sessions::MAIN_LABEL)
        .collect();
    for label in labels {
        if let Some(window) = app.get_webview_window(&label) {
            let _ = window.close();
        }
    }
}

/// Append the package extension when the save dialog returns a bare name.
fn package_output_path(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Choose where to save the package.".to_string());
    }

    let mut path = PathBuf::from(trimmed);
    let has_extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.eq_ignore_ascii_case("cowpkg"))
        .unwrap_or(false);
    if !has_extension {
        path.set_extension("cowpkg");
    }
    Ok(path)
}

fn remove_database_files(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
}

/// Read another bot application's folder and return its grouped review plan
/// without writing anything (ADR-0094).
///
/// Local-only: the folder lives on this machine, so a server workspace
/// answers with the local-runtime error instead of pretending to scan.
#[tauri::command]
pub async fn preview_external_bot(
    state: Session,
    folder: String,
) -> Result<cowbot_core::external_bot::ExternalBotPlan, String> {
    let folder = folder.trim();
    if folder.is_empty() {
        return Err("Choose a folder to import from.".to_string());
    }
    local(&state)?
        .preview_external_bot(folder)
        .await
        .map_err(|error| error.to_string())
}

/// Apply a reviewed external bot import after the user confirmed the plan
/// (ADR-0094).
///
/// The backend resolves the plan again from the same folder right before it
/// writes, so the import follows exactly the rules the preview showed.
#[tauri::command]
pub async fn apply_external_bot(
    state: Session,
    folder: String,
) -> Result<cowbot_core::external_bot::ExternalBotImportResult, String> {
    let folder = folder.trim();
    if folder.is_empty() {
        return Err("Choose a folder to import from.".to_string());
    }
    local(&state)?
        .apply_external_bot(folder)
        .await
        .map_err(|error| error.to_string())
}

/// Export the current workspace as a `.cowpkg` package.
#[tauri::command]
pub async fn export_workspace(state: Session, path: String) -> Result<String, String> {
    let path = package_output_path(&path)?;
    let bytes = local(&state)?
        .export_workspace()
        .await
        .map_err(|error| error.to_string())?;

    let temporary = path.with_extension("cowpkg.tmp");
    std::fs::write(&temporary, &bytes)
        .map_err(|error| format!("failed to write {}: {error}", temporary.display()))?;
    if path.exists() {
        std::fs::remove_file(&path)
            .map_err(|error| format!("failed to replace {}: {error}", path.display()))?;
    }
    if let Err(error) = std::fs::rename(&temporary, &path) {
        let _ = std::fs::remove_file(&temporary);
        return Err(format!("failed to write {}: {error}", path.display()));
    }

    Ok(path.display().to_string())
}

/// Import a `.cowpkg` package as a new workspace database and restart.
#[tauri::command]
pub async fn import_workspace(state: Session, app: AppHandle, path: String) -> Result<(), String> {
    ensure_no_running_tasks(&state)?;

    let source = PathBuf::from(path.trim());
    if source.as_os_str().is_empty() {
        return Err("Choose a package to import.".to_string());
    }
    let metadata = std::fs::metadata(&source)
        .map_err(|error| format!("failed to read {}: {error}", source.display()))?;
    if metadata.len() > cowbot_client::MAX_PACKAGE_BYTES {
        return Err(format!(
            "The package is larger than {} MB.",
            cowbot_client::MAX_PACKAGE_BYTES / (1024 * 1024)
        ));
    }
    let bytes = std::fs::read(&source)
        .map_err(|error| format!("failed to read {}: {error}", source.display()))?;

    let database = format!("{}/{}.db", config::WORKSPACES_DIR, WorkspaceId::random().0);
    let database_path = config::resolve_database_path(&state.database_dir, &database)?;
    if let Some(parent) = database_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("failed to create {}: {error}", parent.display()))?;
    }

    let (client, summary) =
        match cowbot_client::LocalClient::create_from_package(&database_path, &bytes).await {
            Ok(result) => result,
            Err(error) => {
                remove_database_files(&database_path);
                return Err(error.to_string());
            }
        };
    drop(client);

    let mut config = load_config(&state)?;
    config.workspaces.push(config::WorkspaceEntry {
        database: database.clone(),
        name: summary.workspace_name,
    });
    let in_windows = config.open_profiles_in_windows;
    if !in_windows {
        config.active_workspace_database = Some(database.clone());
    }
    if let Err(error) = config::save(&state.config_path, &config) {
        remove_database_files(&database_path);
        return Err(format!(
            "failed to write {}: {error}",
            state.config_path.display()
        ));
    }

    if in_windows {
        // The imported profile gets a window of its own and this one stays as
        // it is, which is what creating a profile means with the switch on.
        open_profile_window(state, database).await?;
        return Ok(());
    }

    app.restart();
}

/// Create a new empty workspace database and restart into it.
#[tauri::command]
pub async fn create_workspace(state: Session, app: AppHandle, name: String) -> Result<(), String> {
    ensure_no_running_tasks(&state)?;

    let name = name.trim();
    let database = format!("{}/{}.db", config::WORKSPACES_DIR, WorkspaceId::random().0);
    let database_path = config::resolve_database_path(&state.database_dir, &database)?;
    if let Some(parent) = database_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("failed to create {}: {error}", parent.display()))?;
    }

    let client =
        match cowbot_client::LocalClient::create_workspace_database(&database_path, name).await {
            Ok(client) => client,
            Err(error) => {
                remove_database_files(&database_path);
                return Err(error.to_string());
            }
        };
    drop(client);

    let mut config = load_config(&state)?;
    config.workspaces.push(config::WorkspaceEntry {
        database: database.clone(),
        name: name.to_string(),
    });
    let in_windows = config.open_profiles_in_windows;
    if !in_windows {
        config.active_workspace_database = Some(database.clone());
    }
    if let Err(error) = config::save(&state.config_path, &config) {
        remove_database_files(&database_path);
        return Err(format!(
            "failed to write {}: {error}",
            state.config_path.display()
        ));
    }

    if in_windows {
        // The new profile opens in its own window, leaving the profile this
        // window shows untouched (ADR-0089).
        open_profile_window(state, database).await?;
        return Ok(());
    }

    app.restart();
}

/// Registered local git repositories available to worktree tasks.
#[tauri::command]
pub fn list_projects(state: Session) -> Result<Vec<config::ProjectView>, String> {
    let config = load_config(&state)?;
    Ok(config.projects.iter().map(config::project_view).collect())
}

/// Register a local git repository after resolving its work-tree root.
#[tauri::command]
pub fn add_project(state: Session, path: String) -> Result<Vec<config::ProjectView>, String> {
    let mut config = load_config(&state)?;
    let project = config::add_project(&mut config, &path)?;
    config::prune_project_worktrees(&project);
    let config = persist_config(&state, config)?;
    Ok(config.projects.iter().map(config::project_view).collect())
}

/// Remove a project from the registry without touching its files.
#[tauri::command]
pub fn remove_project(
    state: Session,
    project_id: String,
) -> Result<Vec<config::ProjectView>, String> {
    let mut config = load_config(&state)?;
    config::remove_project(&mut config, &project_id)?;
    let config = persist_config(&state, config)?;
    Ok(config.projects.iter().map(config::project_view).collect())
}

/// Save a project's worktree shared directories and setup/archive scripts.
#[tauri::command]
pub fn update_project_worktree_config(
    state: Session,
    project_id: String,
    config: config::ProjectWorktreeConfig,
) -> Result<Vec<config::ProjectView>, String> {
    let mut saved = load_config(&state)?;
    config::set_project_worktree_config(&mut saved, &project_id, config)?;
    let saved = persist_config(&state, saved)?;
    Ok(saved.projects.iter().map(config::project_view).collect())
}

/// Local branches of a registered project and its current branch.
#[tauri::command]
pub fn list_project_branches(
    state: Session,
    project_id: String,
) -> Result<config::ProjectBranches, String> {
    let config = load_config(&state)?;
    let project = config
        .project(&project_id)
        .ok_or_else(|| format!("project '{project_id}' was not found"))?;
    config::project_branches(&project.path)
}
/// Send a minimal completion with the drafted provider settings.
///
/// A blank API key falls back to the key stored for `provider_id`, so a saved
/// provider can be tested without retyping its secret.
#[tauri::command]
pub async fn test_model_provider(
    state: Session,
    provider_id: Option<String>,
    protocol: config::ProviderProtocol,
    base_url: String,
    model: String,
    api_key: Option<String>,
) -> Result<String, String> {
    let config = load_config(&state)?;
    let stored_key = provider_id
        .as_deref()
        .and_then(|id| config.provider(id))
        .and_then(|provider| provider.api_key.clone());
    let api_key = config::normalize_api_key(api_key.as_deref()).or(stored_key);
    let (base_url, model) = config::validate_endpoint(&base_url, &model)?;
    let resolved = config::ResolvedModel {
        kind: config::ProviderKind::Remote(protocol),
        model,
        base_url: Some(base_url),
        api_key,
    };
    let provider = config::build_provider(&resolved);
    let request = ChatCompletionRequest {
        model: resolved.model.clone(),
        messages: vec![ChatMessage::user("Reply with the single word OK.")],
        tools: Vec::new(),
        temperature: Some(0.0),
    };

    let response = tokio::time::timeout(Duration::from_secs(30), provider.chat_complete(&request))
        .await
        .map_err(|_| "The provider did not respond within 30 seconds.".to_string())?
        .map_err(|error| error.to_string())?;

    let reply = response.content.unwrap_or_default();
    let reply = reply.trim();
    if reply.is_empty() {
        Ok(format!(
            "Connected to '{}'. The provider returned an empty reply.",
            resolved.model
        ))
    } else {
        Ok(format!(
            "Connected to '{}': {}",
            resolved.model,
            summarize_reply(reply)
        ))
    }
}

/// List the model ids an endpoint reports, using its saved key when none is
/// typed.
///
/// The listing shape differs between protocols, so the request goes through
/// the protocol client rather than a shared HTTP helper.
/// One model the endpoint reported, with the window it advertises.
#[derive(Debug, Clone, Serialize)]
pub struct FetchedModel {
    pub id: String,
    /// Absent when the endpoint does not report one.
    pub context_window: Option<u32>,
    pub max_output_tokens: Option<u32>,
}

#[tauri::command]
pub async fn fetch_provider_models(
    state: Session,
    provider_id: Option<String>,
    protocol: config::ProviderProtocol,
    base_url: String,
    api_key: Option<String>,
) -> Result<Vec<FetchedModel>, String> {
    let config_value = load_config(&state)?;
    let stored_key = provider_id
        .as_deref()
        .and_then(|id| config_value.provider(id))
        .and_then(|provider| provider.api_key.clone());
    let api_key = config::normalize_api_key(api_key.as_deref()).or(stored_key);
    let base_url = config::normalize_base_url(&base_url)?;
    let provider = config::build_remote_provider(protocol, &base_url, api_key);

    let discovered = tokio::time::timeout(Duration::from_secs(30), provider.list_models())
        .await
        .map_err(|_| "The provider did not respond within 30 seconds.".to_string())?
        .map_err(|error| error.to_string())?;

    if discovered.is_empty() {
        return Err("The endpoint returned no models.".to_string());
    }

    // Only a saved provider has somewhere to keep the metadata, and a value
    // the user typed always wins over what the endpoint claims.
    if let Some(id) = provider_id.as_deref() {
        if let Some(provider) = config_value.provider(id) {
            let merged = merge_discovered_metadata(&provider.model_metadata, &discovered);
            if merged != provider.model_metadata {
                let mut updated = config_value.clone();
                if let Some(target) = updated.providers.iter_mut().find(|entry| entry.id == id) {
                    target.model_metadata = merged;
                }
                config::save(&state.config_path, &updated).map_err(|error| {
                    format!("failed to write {}: {error}", state.config_path.display())
                })?;
            }
        }
    }

    Ok(discovered
        .into_iter()
        .map(|model| FetchedModel {
            id: model.id,
            context_window: model.context_window,
            max_output_tokens: model.max_output_tokens,
        })
        .collect())
}

/// Fill window metadata the provider does not already carry.
///
/// A model the user gave a window keeps it; only a missing entry, or one with
/// no window at all, takes the endpoint's figure. The same rule applies per
/// field, so a hand-typed output limit survives a fetch that reports none.
fn merge_discovered_metadata(
    existing: &BTreeMap<String, config::ModelMetadata>,
    discovered: &[cowbot_llm::DiscoveredModel],
) -> BTreeMap<String, config::ModelMetadata> {
    let mut merged = existing.clone();
    for model in discovered {
        if model.context_window.is_none() && model.max_output_tokens.is_none() {
            continue;
        }
        let entry = merged.entry(model.id.clone()).or_default();
        if entry.context_window.is_none() {
            entry.context_window = model.context_window;
        }
        if entry.max_output_tokens.is_none() {
            entry.max_output_tokens = model.max_output_tokens;
        }
    }
    merged
}

fn summarize_reply(reply: &str) -> String {
    const LIMIT: usize = 120;
    let mut summary: String = reply.chars().take(LIMIT).collect();
    if reply.chars().count() > LIMIT {
        summary.push('…');
    }
    summary
}

/// One argument of a composer command, flattened for the frontend.
#[derive(Debug, Clone, Serialize)]
pub struct CommandArgInfo {
    pub placeholder: String,
    pub required: bool,
    pub kind: String,
    pub choices: Vec<String>,
}

/// A composer command, flattened for the frontend.
#[derive(Debug, Clone, Serialize)]
pub struct CommandInfo {
    pub name: String,
    pub aliases: Vec<String>,
    pub usage: String,
    pub summary: String,
    pub target: String,
    pub args: Vec<CommandArgInfo>,
}

fn command_info(spec: &CommandSpec) -> CommandInfo {
    CommandInfo {
        name: spec.name.to_string(),
        aliases: spec.aliases.iter().map(|alias| alias.to_string()).collect(),
        usage: spec.usage.to_string(),
        summary: spec.summary.to_string(),
        target: spec.target.as_str().to_string(),
        args: spec
            .args
            .iter()
            .map(|arg| CommandArgInfo {
                placeholder: arg.placeholder.to_string(),
                required: arg.required,
                kind: arg.kind.as_str().to_string(),
                choices: arg.kind.choices().iter().map(|c| c.to_string()).collect(),
            })
            .collect(),
    }
}

/// One answer to a `/btw` side question.
#[derive(Debug, Clone, Serialize)]
pub struct SideAnswerView {
    pub agent_id: String,
    pub agent_name: String,
    pub content: String,
    pub model: String,
    pub call_id: String,
}

/// Answer a `/btw` side question without changing the conversation.
///
/// Nothing is posted, no context entry is appended, and no routing turn is
/// recorded; the view returns the answer for an ephemeral panel. `agent_id`
/// picks the responder and defaults to the chat's own agent or its default
/// responder. The model comes from the conversation's settings, or from
/// `model` for an agent chat and a group channel (ADR-0041).
#[tauri::command]
pub async fn ask_side_question(
    state: Session,
    channel_id: String,
    agent_id: Option<String>,
    question: String,
    model: Option<String>,
    approval_level: Option<ApprovalLevel>,
) -> Result<SideAnswerView, String> {
    let channel_id = ChannelId::new(channel_id);
    let channel = state
        .client
        .get_channel(&channel_id)
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("channel '{}' was not found", channel_id.0))?;

    let (llm, default_model) = if channel.is_conversation() {
        let settings = state
            .client
            .conversation_settings(&channel_id)
            .await
            .map_err(|error| error.to_string())?;
        conversation_runtime(&state, &settings)
    } else {
        state.runtime_model()
    };
    let model = model
        .filter(|model| !model.trim().is_empty())
        .unwrap_or(default_model);

    // No gate here: the service anchors the side question to a real task and
    // assignment before the loop runs, so a tool call reaches an approval
    // instead of failing on an assignment that was never created (ADR-0070).
    let responder = agent_id.as_deref().map(AgentId::new);
    let answer = local(&state)?
        .ask_side_question(
            &channel_id,
            responder.as_ref(),
            &question,
            &model,
            llm,
            state.tools.clone(),
            None,
            ChannelTurnOptions {
                approval_level: approval_level.unwrap_or(ApprovalLevel::Ask),
                max_concurrency: 4,
                use_model_permissions: state.uses_remote_model(),
                approval_timeout: None,
                platform_context: project_platform_context(&state),
                where_from: cowbot_service::WhereFrom::Desktop,
                participant_capacity: Vec::new(),
            },
        )
        .await
        .map_err(|error| error.to_string())?;

    Ok(SideAnswerView {
        agent_id: answer.agent_id.0,
        agent_name: answer.agent_name,
        content: answer.content,
        model: answer.model,
        call_id: answer.call_id,
    })
}

/// The composer's slash command catalogue, fetched once per frontend session.
#[tauri::command]
pub fn list_commands() -> Vec<CommandInfo> {
    command_catalogue().iter().map(command_info).collect()
}

/// One composer command with its arguments filled in.
#[derive(Debug, Clone, Serialize)]
pub struct CommandInvocationView {
    pub name: String,
    pub args: Vec<String>,
    pub raw_args: String,
}

/// The outcome of reading composer input as a slash command.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CommandParseView {
    NotACommand,
    Invocation(CommandInvocationView),
    Unknown { name: String },
    MissingArgument { name: String, usage: String },
}

/// Read composer input as a slash command.
///
/// Called once per Enter press while the draft starts with `/`, so typing
/// never costs an IPC round trip.
#[tauri::command]
pub fn parse_command(input: String) -> CommandParseView {
    match command_parse(&input) {
        CommandParse::NotACommand => CommandParseView::NotACommand,
        CommandParse::Invocation(invocation) => {
            CommandParseView::Invocation(CommandInvocationView {
                name: invocation.name,
                args: invocation.args,
                raw_args: invocation.raw_args,
            })
        }
        CommandParse::Unknown { name } => CommandParseView::Unknown { name },
        CommandParse::MissingArgument { name, usage } => {
            CommandParseView::MissingArgument { name, usage }
        }
    }
}

/// Sync a local client's automation runtime with this window's active model
/// provider and tools, so a local automation run answers the way an
/// interactive task does (ADR-0090).
pub(crate) fn sync_automation_runtime(state: &WindowSession) {
    let Some(client) = state.local_client.as_ref() else {
        return;
    };
    let (llm, model) = state.runtime_model();
    // A precheck runs in the profile's folder: the same root the device's
    // file tools use.
    let precheck_dir = state
        .database_path
        .parent()
        .map(Path::to_path_buf)
        .or_else(|| Some(state.database_dir.clone()));
    client.set_automation_runtime(cowbot_client::LocalAutomationRuntime {
        llm,
        tools: state.tools.clone(),
        model,
        use_model_permissions: state.uses_remote_model(),
        precheck_dir,
    });
}

/// The preset fields behind a schedule expression, when it is one of the four
/// preset shapes; the edit form shows those fields instead of the raw string.
#[tauri::command]
pub fn automation_preset_fields(
    expression: String,
) -> Option<cowbot_core::automation::PresetFields> {
    cowbot_core::automation::preset_fields(&expression)
}

/// List the workspace's automations (ADR-0090).
#[tauri::command]
pub async fn list_automations(state: Session) -> Result<Vec<Automation>, String> {
    state
        .client
        .list_automations()
        .await
        .map_err(|error| error.to_string())
}

/// One automation by id.
#[tauri::command]
pub async fn get_automation(
    state: Session,
    automation_id: String,
) -> Result<Option<Automation>, String> {
    state
        .client
        .get_automation(&AutomationId::new(automation_id))
        .await
        .map_err(|error| error.to_string())
}

/// Create an automation.
#[tauri::command]
pub async fn create_automation(
    state: Session,
    automation: NewAutomation,
) -> Result<Automation, String> {
    state
        .client
        .create_automation(&automation)
        .await
        .map_err(|error| error.to_string())
}

/// Apply a partial update.
#[tauri::command]
pub async fn update_automation(
    state: Session,
    automation_id: String,
    update: AutomationUpdate,
) -> Result<Automation, String> {
    state
        .client
        .update_automation(&AutomationId::new(automation_id), &update)
        .await
        .map_err(|error| error.to_string())
}

/// Delete an automation and its run history.
#[tauri::command]
pub async fn delete_automation(state: Session, automation_id: String) -> Result<(), String> {
    state
        .client
        .delete_automation(&AutomationId::new(automation_id))
        .await
        .map_err(|error| error.to_string())
}

/// Newest runs of one automation.
#[tauri::command]
pub async fn list_automation_runs(
    state: Session,
    automation_id: String,
    limit: Option<u32>,
) -> Result<Vec<AutomationRun>, String> {
    state
        .client
        .list_automation_runs(&AutomationId::new(automation_id), limit.unwrap_or(50))
        .await
        .map_err(|error| error.to_string())
}

/// Run an automation now, bypassing its precheck.
///
/// Local mode spawns the run in the background and returns at once with the
/// run row it started; the client updates from the task and run events.
#[tauri::command]
pub async fn run_automation_now(
    state: Session,
    automation_id: String,
) -> Result<AutomationRun, String> {
    let id = AutomationId::new(automation_id);
    match state.local_client.clone() {
        Some(client) => client
            .automation_engine()
            .run_now_detached(&id)
            .await
            .map_err(|error| error.to_string()),
        None => state
            .client
            .run_automation_now(&id)
            .await
            .map_err(|error| error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cowbot_core::assignment::{
        AssignmentMode, AssignmentOrigin, AssignmentRequester, ReplyMode,
    };
    use cowbot_core::conversation::{ContextProjection, ConversationParticipantContext};
    use cowbot_core::memory::RecallPreview;

    fn draft(name: &str, base_url: &str, model: &str, api_key: Option<&str>) -> ProviderDraft {
        ProviderDraft {
            provider_id: None,
            protocol: config::ProviderProtocol::OpenAi,
            name: name.to_string(),
            base_url: base_url.to_string(),
            models: vec![model.to_string()],
            model: model.to_string(),
            model_metadata: BTreeMap::new(),
            api_key: api_key.map(str::to_string),
            clear_api_key: false,
        }
    }

    #[test]
    fn provider_draft_accepts_camel_case_fields() {
        let draft: ProviderDraft = serde_json::from_value(serde_json::json!({
            "providerId": "p1",
            "protocol": "anthropic",
            "name": "Claude",
            "baseUrl": "https://api.anthropic.com",
            "models": ["claude-sonnet-5-5", "claude-opus-5-5"],
            "model": "claude-sonnet-5-5",
            "modelMetadata": {
                "claude-sonnet-5-5": {
                    "context_window": 200000,
                    "max_output_tokens": 8192
                }
            },
            "apiKey": "secret",
            "clearApiKey": false
        }))
        .unwrap();

        assert_eq!(draft.provider_id.as_deref(), Some("p1"));
        assert_eq!(draft.protocol, config::ProviderProtocol::Anthropic);
        assert_eq!(draft.base_url, "https://api.anthropic.com");
        assert_eq!(
            draft.models,
            vec![
                "claude-sonnet-5-5".to_string(),
                "claude-opus-5-5".to_string()
            ]
        );
        assert_eq!(
            draft.model_metadata["claude-sonnet-5-5"].context_window,
            Some(200_000)
        );
        assert_eq!(
            draft.model_metadata["claude-sonnet-5-5"].max_output_tokens,
            Some(8_192)
        );
        assert_eq!(draft.api_key.as_deref(), Some("secret"));
        assert!(!draft.clear_api_key);
    }

    #[test]
    fn first_provider_becomes_active() {
        let mut settings = config::AppConfig::default();

        upsert_provider(
            &mut settings,
            &draft(
                "OpenAI",
                "https://api.openai.com/v1",
                "gpt-4o",
                Some("secret"),
            ),
        )
        .unwrap();

        assert_eq!(settings.providers.len(), 1);
        assert_eq!(
            settings.active_provider_id.as_deref(),
            Some(settings.providers[0].id.as_str())
        );
        assert_eq!(settings.providers[0].api_key.as_deref(), Some("secret"));
    }

    /// The provider form must not be able to take an official provider out of
    /// CowBot's hands: a save here would rewrite its source as a manual one.
    #[test]
    fn editing_an_official_provider_is_refused() {
        let mut settings = config::AppConfig::default();
        settings.providers.push(
            config::make_official_provider(
                "official-2".to_string(),
                "CowBot",
                config::ProviderProtocol::OpenAi,
                "https://api.cowbot.top/v1",
                &["m".to_string()],
                "m",
                Some("sk-1"),
                BTreeMap::new(),
            )
            .unwrap(),
        );
        let mut attempt = draft("Renamed", "https://elsewhere.example/v1", "m", None);
        attempt.provider_id = Some("official-2".to_string());

        let error = upsert_provider(&mut settings, &attempt).unwrap_err();

        assert!(error.contains("managed by CowBot"));
        assert_eq!(settings.providers[0].name, "CowBot");
        assert!(settings.providers[0].source.is_official());
    }

    /// A key-only session and an account session share one slot. Signing in
    /// after a key replaces the provider in place, so conversations pinned to
    /// the slot are not stranded on a provider that no longer exists.
    #[test]
    fn the_official_slot_keeps_its_id_across_a_sign_in() {
        let mut settings = config::AppConfig::default();
        settings.providers.push(
            config::make_official_key_provider(
                "official-key".to_string(),
                "CowBot",
                config::ProviderProtocol::OpenAi,
                "https://api.cowbot.top/v1",
                &["m".to_string()],
                "m",
                Some("sk-1"),
                BTreeMap::new(),
            )
            .unwrap(),
        );
        let signed_in = official::SignIn {
            session: "usc_abc".to_string(),
            expires_in_ms: None,
            user: official::SignedInUser {
                id: 2,
                username: "alice".to_string(),
            },
        };

        assert_eq!(official_slot(&settings).as_deref(), Some("official-key"));

        let provider = official_provider(&signed_in, &models(), "sk-2", &settings).unwrap();

        assert_eq!(provider.id, "official-key");
        assert!(provider.source.is_account());
    }

    fn models() -> Vec<official::OfficialModel> {
        vec![official::OfficialModel {
            id: "m".to_string(),
            ..official::OfficialModel::default()
        }]
    }

    /// With no official provider yet, each path names its own slot: the account
    /// one by user id, the key one by a constant.
    #[test]
    fn the_first_official_provider_gets_the_paths_own_id() {
        let settings = config::AppConfig::default();
        let signed_in = official::SignIn {
            session: "usc_abc".to_string(),
            expires_in_ms: None,
            user: official::SignedInUser {
                id: 2,
                username: "alice".to_string(),
            },
        };

        assert_eq!(official_slot(&settings), None);
        assert_eq!(
            official_provider(&signed_in, &models(), "sk-1", &settings)
                .unwrap()
                .id,
            "official-2"
        );
        assert_eq!(
            official_key_provider(&models(), "sk-1", &settings, "official-key".to_string())
                .unwrap()
                .id,
            "official-key"
        );
    }

    /// A key made on the site carries the gateway's prices, so Settings → Usage
    /// can price official turns without the user typing anything.
    #[test]
    fn a_key_only_provider_carries_the_gateways_prices() {
        let settings = config::AppConfig::default();
        let priced = vec![official::OfficialModel {
            id: "m".to_string(),
            input_price_usd_per_mtok: Some(0.27),
            output_price_usd_per_mtok: Some(1.1),
            ..official::OfficialModel::default()
        }];

        let provider =
            official_key_provider(&priced, "sk-1", &settings, "official-key".to_string()).unwrap();

        let metadata = &provider.model_metadata["m"];
        assert_eq!(metadata.input_per_million.as_deref(), Some("0.27"));
        assert_eq!(metadata.pricing_currency.as_deref(), Some("USD"));
    }

    /// The card answers a failure in its own language, so the kind has to reach
    /// the frontend; the gateway's message rides along after it.
    #[test]
    fn an_official_failure_names_its_kind() {
        let refused = official_error(official::OfficialError::Unauthorized(
            "Invalid username or password".to_string(),
        ));

        assert_eq!(
            refused,
            "official:unauthorized:Invalid username or password"
        );
        let mut parts = refused.splitn(3, ':');
        assert_eq!(parts.next(), Some("official"));
        assert_eq!(parts.next(), Some("unauthorized"));
        assert_eq!(parts.next(), Some("Invalid username or password"));
    }

    #[test]
    fn saving_a_provider_keeps_its_protocol() {
        let mut settings = config::AppConfig::default();
        let mut claude = draft(
            "Claude",
            "https://api.anthropic.com",
            "claude-sonnet-5-5",
            None,
        );
        claude.protocol = config::ProviderProtocol::Anthropic;

        upsert_provider(&mut settings, &claude).unwrap();

        assert_eq!(
            settings.providers[0].protocol,
            config::ProviderProtocol::Anthropic
        );
    }

    #[test]
    fn updating_with_a_blank_key_keeps_the_stored_key() {
        let mut settings = config::AppConfig::default();
        upsert_provider(
            &mut settings,
            &draft(
                "OpenAI",
                "https://api.openai.com/v1",
                "gpt-4o",
                Some("secret"),
            ),
        )
        .unwrap();
        let id = settings.providers[0].id.clone();

        let mut update = draft(
            "Renamed",
            "https://api.example.com/v1",
            "example-model",
            None,
        );
        update.provider_id = Some(id);
        upsert_provider(&mut settings, &update).unwrap();

        assert_eq!(settings.providers[0].name, "Renamed");
        assert_eq!(settings.providers[0].base_url, "https://api.example.com/v1");
        assert_eq!(settings.providers[0].api_key.as_deref(), Some("secret"));
    }

    #[test]
    fn saving_a_provider_keeps_every_model() {
        let mut settings = config::AppConfig::default();
        let mut openai = draft(
            "OpenAI",
            "https://api.openai.com/v1",
            "gpt-4o",
            Some("secret"),
        );
        openai.models = vec![
            "gpt-4o".to_string(),
            "gpt-4o-mini".to_string(),
            "gpt-4o".to_string(),
        ];

        upsert_provider(&mut settings, &openai).unwrap();

        assert_eq!(
            settings.providers[0].models,
            vec!["gpt-4o".to_string(), "gpt-4o-mini".to_string()]
        );
    }

    #[test]
    fn switching_the_active_model_keeps_the_stored_key() {
        let mut settings = config::AppConfig::default();
        upsert_provider(
            &mut settings,
            &draft(
                "OpenAI",
                "https://api.openai.com/v1",
                "gpt-4o",
                Some("secret"),
            ),
        )
        .unwrap();
        let id = settings.providers[0].id.clone();

        let mut update = draft("OpenAI", "https://api.openai.com/v1", "gpt-4o-mini", None);
        update.provider_id = Some(id);
        update.models = vec!["gpt-4o".to_string(), "gpt-4o-mini".to_string()];
        upsert_provider(&mut settings, &update).unwrap();

        assert_eq!(settings.providers[0].model, "gpt-4o-mini");
        assert_eq!(
            settings.providers[0].models,
            vec!["gpt-4o".to_string(), "gpt-4o-mini".to_string()]
        );
        assert_eq!(settings.providers[0].api_key.as_deref(), Some("secret"));
    }

    #[test]
    fn clearing_the_key_removes_it() {
        let mut settings = config::AppConfig::default();
        upsert_provider(
            &mut settings,
            &draft(
                "OpenAI",
                "https://api.openai.com/v1",
                "gpt-4o",
                Some("secret"),
            ),
        )
        .unwrap();
        let id = settings.providers[0].id.clone();

        let mut update = draft("OpenAI", "https://api.openai.com/v1", "gpt-4o", None);
        update.provider_id = Some(id);
        update.clear_api_key = true;
        upsert_provider(&mut settings, &update).unwrap();

        assert!(settings.providers[0].api_key.is_none());
    }

    #[test]
    fn adding_a_second_provider_keeps_the_active_one() {
        let mut settings = config::AppConfig::default();
        upsert_provider(
            &mut settings,
            &draft("First", "https://api.openai.com/v1", "gpt-4o", None),
        )
        .unwrap();
        let first_id = settings.providers[0].id.clone();

        upsert_provider(
            &mut settings,
            &draft("Second", "https://api.example.org/v1", "other-model", None),
        )
        .unwrap();

        assert_eq!(settings.providers.len(), 2);
        assert_eq!(
            settings.active_provider_id.as_deref(),
            Some(first_id.as_str())
        );
    }

    #[test]
    fn updating_an_unknown_provider_fails() {
        let mut settings = config::AppConfig::default();

        let mut update = draft("Name", "https://api.example.com/v1", "model", None);
        update.provider_id = Some("missing".to_string());

        assert!(upsert_provider(&mut settings, &update).is_err());
        assert!(settings.providers.is_empty());
    }

    #[test]
    fn exported_packages_get_the_cowpkg_extension() {
        assert_eq!(
            package_output_path("backup").unwrap(),
            PathBuf::from("backup.cowpkg")
        );
        assert_eq!(
            package_output_path("backup.COWPKG").unwrap(),
            PathBuf::from("backup.COWPKG")
        );
        assert_eq!(
            package_output_path("backup.zip").unwrap(),
            PathBuf::from("backup.cowpkg")
        );
        assert!(package_output_path("   ").is_err());
    }

    fn context_with_tokens(total: u32) -> ConversationContext {
        ConversationContext {
            channel_id: ChannelId::new("channel-1"),
            agent_id: AgentId::new("agent-1"),
            model: "test-model".to_string(),
            provider_id: Some("provider-1".to_string()),
            projection: ContextProjection {
                system_tokens: total,
                ..ContextProjection::default()
            },
            cache_last_turn: CacheUsageSummary::default(),
            cache_conversation: CacheUsageSummary::default(),
            participants: Vec::new(),
        }
    }

    #[test]
    fn context_view_maps_usage_states_and_unknown_windows() {
        let settings = cowbot_core::conversation::ConversationSettings::new(
            ChannelId::new("channel-1"),
            Some("provider-1".to_string()),
            "test-model",
        );

        let neutral = context_view_from_parts(
            context_with_tokens(5_000),
            &settings,
            &HashMap::new(),
            Some(10_000),
            Some(1_000),
        );
        assert_eq!(neutral.usable_tokens, Some(7_976));
        assert_eq!(neutral.total_tokens, 5_000);
        assert!(neutral.percent_used.unwrap() > 62.0);
        assert!(neutral.percent_used.unwrap() < 63.0);
        assert_eq!(neutral.state, ContextUsageState::Neutral);
        assert_eq!(neutral.compact_threshold, 80);
        assert!(!neutral.auto_compact);
        assert_eq!(neutral.participants.len(), 1);
        assert_eq!(neutral.participants[0].agent_id, "agent-1");
        assert!(!neutral.router_enabled);
        assert_eq!(neutral.default_responder, None);

        let warning = context_view_from_parts(
            context_with_tokens(6_000),
            &settings,
            &HashMap::new(),
            Some(10_000),
            Some(1_000),
        );
        assert_eq!(warning.state, ContextUsageState::Warning);

        let danger = context_view_from_parts(
            context_with_tokens(7_500),
            &settings,
            &HashMap::new(),
            Some(10_000),
            Some(1_000),
        );
        assert_eq!(danger.state, ContextUsageState::Danger);

        let full = context_view_from_parts(
            context_with_tokens(8_000),
            &settings,
            &HashMap::new(),
            Some(10_000),
            Some(1_000),
        );
        assert_eq!(full.state, ContextUsageState::Full);

        let unknown = context_view_from_parts(
            context_with_tokens(5_000),
            &settings,
            &HashMap::new(),
            None,
            None,
        );
        assert_eq!(unknown.state, ContextUsageState::Unknown);
        assert_eq!(unknown.percent_used, None);
        assert_eq!(unknown.usable_tokens, None);
        assert_eq!(unknown.total_tokens, 5_000);
    }

    #[test]
    fn context_view_adds_tool_schema_tokens_to_the_total() {
        let settings = cowbot_core::conversation::ConversationSettings::new(
            ChannelId::new("channel-1"),
            None,
            "test-model",
        );
        let mut tool_tokens = HashMap::new();
        tool_tokens.insert(AgentId::new("agent-1"), 250);
        let view = context_view_from_parts(
            context_with_tokens(1_000),
            &settings,
            &tool_tokens,
            Some(10_000),
            None,
        );
        assert_eq!(view.tool_tokens, 250);
        assert_eq!(view.total_tokens, 1_250);
    }

    #[test]
    fn context_view_reports_the_token_counter_source() {
        let settings = cowbot_core::conversation::ConversationSettings::new(
            ChannelId::new("channel-1"),
            None,
            "gpt-4o",
        );
        let mut context = context_with_tokens(1_000);
        context.projection.token_source = TokenSource::Tiktoken;
        context.projection.token_counter = Some("o200k_base".to_string());

        let view = context_view_from_parts(context, &settings, &HashMap::new(), Some(10_000), None);
        assert_eq!(view.token_source, TokenSource::Tiktoken);
        assert_eq!(view.token_counter.as_deref(), Some("o200k_base"));

        // An old payload without a source field defaults to an estimate.
        let estimated = context_view_from_parts(
            context_with_tokens(1_000),
            &settings,
            &HashMap::new(),
            None,
            None,
        );
        assert_eq!(estimated.token_source, TokenSource::Estimate);
        assert!(estimated.token_counter.is_none());
    }

    #[test]
    fn context_view_builds_one_entry_per_participant() {
        let settings = cowbot_core::conversation::ConversationSettings::group(
            ChannelId::new("channel-1"),
            None,
            "test-model",
            Some(AgentId::new("agent-2")),
        );
        let mut context = context_with_tokens(1_000);
        context.participants = vec![
            ConversationParticipantContext {
                agent_id: AgentId::new("agent-1"),
                agent_name: "Planner".to_string(),
                projection: ContextProjection {
                    system_tokens: 1_000,
                    ..ContextProjection::default()
                },
                memory_tokens: 50,
                cache_last_run: CacheUsageSummary::default(),
                cache_conversation: CacheUsageSummary::default(),
            },
            ConversationParticipantContext {
                agent_id: AgentId::new("agent-2"),
                agent_name: "Coder".to_string(),
                projection: ContextProjection {
                    system_tokens: 2_000,
                    ..ContextProjection::default()
                },
                memory_tokens: 0,
                cache_last_run: CacheUsageSummary::default(),
                cache_conversation: CacheUsageSummary::default(),
            },
        ];
        let mut tool_tokens = HashMap::new();
        tool_tokens.insert(AgentId::new("agent-1"), 100);
        tool_tokens.insert(AgentId::new("agent-2"), 300);

        let view =
            context_view_from_parts(context, &settings, &tool_tokens, Some(10_000), Some(1_000));

        assert_eq!(view.participants.len(), 2);
        assert_eq!(view.participants[0].agent_name, "Planner");
        assert_eq!(view.participants[0].total_tokens, 1_150);
        assert_eq!(view.participants[0].memory_tokens, 50);
        assert_eq!(view.memory_tokens, 50);
        assert_eq!(view.participants[1].agent_name, "Coder");
        assert_eq!(view.participants[1].total_tokens, 2_300);
        assert!(!view.router_enabled);
        assert_eq!(view.default_responder.as_deref(), Some("agent-2"));
        // The top-level fields mirror the first participant.
        assert_eq!(view.agent_id, "agent-1");
        assert_eq!(view.total_tokens, 1_150);
    }

    fn assignment_with(status: AssignmentStatus) -> Assignment {
        let mut assignment = Assignment::new_root(
            TaskId::new("task-1"),
            AssignmentOrigin::User,
            AssignmentRequester::System,
            AgentId::new("agent-1"),
            AssignmentMode::Work,
            ReplyMode::Resume,
            ApprovalLevel::Ask,
        );
        assignment.status = status;
        assignment
    }

    #[test]
    fn overview_status_prioritizes_active_work() {
        use AssignmentStatus::*;

        assert_eq!(overview_status(&[]), "queued");
        assert_eq!(
            overview_status(&[
                assignment_with(Queued),
                assignment_with(NeedsInput),
                assignment_with(Waiting),
            ]),
            "needs_input"
        );
        assert_eq!(
            overview_status(&[assignment_with(Queued), assignment_with(Waiting)]),
            "waiting"
        );
        assert_eq!(
            overview_status(&[assignment_with(Queued), assignment_with(Resume)]),
            "resume"
        );
        assert_eq!(
            overview_status(&[assignment_with(Queued), assignment_with(Running)]),
            "running"
        );
        assert_eq!(
            overview_status(&[assignment_with(Completed), assignment_with(Failed)]),
            "failed"
        );
        assert_eq!(
            overview_status(&[assignment_with(Cancelled), assignment_with(Cancelled)]),
            "cancelled"
        );
        assert_eq!(
            overview_status(&[assignment_with(Completed), assignment_with(Completed)]),
            "completed"
        );
    }

    #[test]
    fn overview_details_prefer_the_last_error() {
        let mut assignment = assignment_with(AssignmentStatus::Failed);
        assert_eq!(overview_detail(&assignment), None);
        assignment.outcome = Some(AssignmentOutcome::Failed {
            error: "boom".to_string(),
        });
        assert_eq!(overview_detail(&assignment), Some("boom".to_string()));
        assignment.last_error = Some("stalled".to_string());
        assert_eq!(overview_detail(&assignment), Some("stalled".to_string()));
    }

    fn preview_plan(tokens: u32) -> PromptPlan {
        PromptPlan {
            kind: PromptKind::Conversation,
            model: "gpt-4o".to_string(),
            provider_id: Some("provider-1".to_string()),
            slots: Vec::new(),
            messages: Vec::new(),
            memory: None,
            recall: RecallPreview {
                enabled: true,
                query: String::new(),
                block: None,
                estimated_tokens: 0,
                budget_tokens: 100,
                notes_budget_tokens: 100,
                notes_tokens: 0,
                candidates: Vec::new(),
            },
            tools: Vec::new(),
            projection: ContextProjection {
                system_tokens: tokens,
                ..ContextProjection::default()
            },
            auto_compact: true,
            compact_threshold: 80,
        }
    }

    fn preview_view(tokens: u32, window: Option<u32>, output: Option<u32>) -> ContextPreviewView {
        ContextPreviewView::from_plan(
            PromptKind::Conversation,
            Some("channel-1".to_string()),
            None,
            None,
            "agent-1".to_string(),
            "Planner".to_string(),
            "Design review".to_string(),
            preview_plan(tokens),
            window,
            output,
        )
    }

    #[test]
    fn context_preview_view_reports_the_over_budget_state() {
        let over = preview_view(8_000, Some(10_000), Some(1_000));
        assert_eq!(over.usable_tokens, Some(7_976));
        assert_eq!(over.request_tokens, 8_000);
        assert!(over.over_budget);
        assert_eq!(over.state, ContextUsageState::Full);
        assert_eq!(over.title, "Design review");

        let inside = preview_view(1_000, Some(10_000), Some(1_000));
        assert!(!inside.over_budget);
        assert_eq!(inside.state, ContextUsageState::Neutral);

        let unknown = preview_view(8_000, None, None);
        assert_eq!(unknown.percent_used, None);
        assert_eq!(unknown.state, ContextUsageState::Unknown);
        assert!(!unknown.over_budget);
    }

    fn test_task(channel_id: &ChannelId) -> Task {
        Task::new("Do the work", "A result")
            .with_channel(channel_id.clone())
            .assign_to(cowbot_core::agent::AgentId::new("agent-1"))
    }

    fn test_assignment(task: &Task, status: AssignmentStatus) -> Assignment {
        let mut assignment = Assignment::new_root(
            task.id.clone(),
            AssignmentOrigin::User,
            AssignmentRequester::User("user-1".to_string()),
            cowbot_core::agent::AgentId::new("agent-1"),
            AssignmentMode::Work,
            ReplyMode::None,
            ApprovalLevel::Ask,
        );
        assignment.status = status;
        assignment
    }

    #[test]
    fn session_status_folds_channel_tasks_and_newest_message() {
        let channel_id = ChannelId::new("channel-1");
        let task = test_task(&channel_id);
        let other_channel = ChannelId::new("channel-2");
        let other_task = test_task(&other_channel);
        let turn_task = {
            let mut task = test_task(&channel_id);
            task.source = cowbot_core::task::TaskSource::ChannelTurn;
            task
        };
        let assignments = vec![
            test_assignment(&task, AssignmentStatus::Running),
            test_assignment(&other_task, AssignmentStatus::Failed),
        ];
        let input = session_status_input(
            &channel_id,
            &[task.clone(), other_task, turn_task],
            &assignments,
            &[],
            None,
        );
        assert_eq!(input.running_assignments, 1);
        assert_eq!(input.failed_assignments, 0);
        assert_eq!(input.status(Utc::now()), SessionStatus::Working);

        let parked = vec![test_assignment(&task, AssignmentStatus::NeedsInput)];
        let input =
            session_status_input(&channel_id, std::slice::from_ref(&task), &parked, &[], None);
        assert_eq!(input.status(Utc::now()), SessionStatus::NeedsYou);

        let completed = vec![test_assignment(&task, AssignmentStatus::Completed)];
        let reply = ChannelMessage::new(
            channel_id.clone(),
            cowbot_core::channel::Sender::Agent(cowbot_core::agent::AgentId::new("agent-1")),
            "all done",
        );
        let input = session_status_input(&channel_id, &[task], &completed, &[], Some(&reply));
        assert!(message_marks_unread(&reply));
        assert_eq!(input.status(Utc::now()), SessionStatus::Done);
        assert_eq!(input.last_activity, Some(reply.created_at));
    }

    #[test]
    fn session_state_file_round_trips_read_and_mute_flags() {
        let root = tempfile::tempdir().unwrap();
        let config_path = root.path().join("config.json");
        let channel_id = ChannelId::new("channel-1");
        let scope = "local/cowbot.db";

        assert!(!channel_is_muted(&config_path, scope, &channel_id));
        let flags = update_session_flags(&config_path, scope, &channel_id, |flags| {
            flags.muted = true;
            flags.last_read_at = Some(Utc::now());
        })
        .unwrap();
        assert!(flags.muted);
        assert!(channel_is_muted(&config_path, scope, &channel_id));
        // The scope is part of the key: another workspace does not see the mute.
        assert!(!channel_is_muted(&config_path, "server/ws-2", &channel_id));
        assert_eq!(
            session_state_path_from(&config_path),
            root.path().join("session-state.json")
        );

        let read_at = Utc::now();
        update_session_flags(&config_path, scope, &channel_id, |flags| {
            flags.muted = false;
            flags.last_read_at = Some(read_at);
        })
        .unwrap();
        let flags = session_flags(&config_path, scope, &channel_id);
        assert_eq!(flags.last_read_at, Some(read_at));
        assert!(!flags.is_unread_at(read_at));
        assert!(flags.is_unread_at(read_at + chrono::Duration::seconds(1)));
    }

    #[test]
    fn notification_sound_accepts_only_known_choices() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.json");
        let config = config::AppConfig {
            notifications_sound: "chime".to_string(),
            ..Default::default()
        };
        config::save(&path, &config).unwrap();
        assert_eq!(config::load(&path).unwrap().notifications_sound, "chime");
        assert_eq!(
            crate::notify::sound_for(&config::load(&path).unwrap().notifications_sound),
            crate::notify::NotificationSound::Named("Chime")
        );
    }

    #[test]
    fn list_commands_serializes_every_catalogue_entry() {
        let commands = list_commands();
        assert_eq!(commands.len(), command_catalogue().len());

        let json = serde_json::to_value(&commands).expect("command catalogue serializes");
        let approval = json
            .as_array()
            .expect("catalogue is a list")
            .iter()
            .find(|command| command["name"] == "approval")
            .expect("approval is catalogued");
        assert_eq!(approval["target"], "chat");
        assert_eq!(approval["args"][0]["kind"], "choice");
        assert_eq!(
            approval["args"][0]["choices"],
            serde_json::json!(cowbot_core::command::APPROVAL_CHOICES)
        );

        let compact = json
            .as_array()
            .expect("catalogue is a list")
            .iter()
            .find(|command| command["name"] == "compact")
            .expect("compact is catalogued");
        assert_eq!(compact["target"], "conversation");
        assert_eq!(compact["args"][0]["kind"], "participant");
        assert_eq!(compact["args"][0]["choices"], serde_json::json!([]));
    }

    #[test]
    fn parse_command_crosses_ipc_in_a_flat_shape() {
        assert_eq!(
            serde_json::to_value(parse_command("hello".to_string())).expect("serializes"),
            serde_json::json!({ "kind": "not_a_command" })
        );
        assert_eq!(
            serde_json::to_value(parse_command("/pin".to_string())).expect("serializes"),
            serde_json::json!({
                "kind": "invocation",
                "name": "pin",
                "args": [],
                "raw_args": "",
            })
        );
        assert_eq!(
            serde_json::to_value(parse_command("/task write it".to_string())).expect("serializes"),
            serde_json::json!({
                "kind": "invocation",
                "name": "task",
                "args": ["write", "it"],
                "raw_args": "write it",
            })
        );
        assert_eq!(
            serde_json::to_value(parse_command("/nope".to_string())).expect("serializes"),
            serde_json::json!({ "kind": "unknown", "name": "nope" })
        );
        assert_eq!(
            serde_json::to_value(parse_command("/rename".to_string())).expect("serializes"),
            serde_json::json!({
                "kind": "missing_argument",
                "name": "rename",
                "usage": "/rename <name>",
            })
        );
    }
}
