//! Command group extracted from `commands.rs` (ADR-0095).

use super::*;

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
