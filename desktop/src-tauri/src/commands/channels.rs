//! Command group extracted from `commands.rs` (ADR-0095).

use super::*;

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
    restart_if_idle(&app)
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
