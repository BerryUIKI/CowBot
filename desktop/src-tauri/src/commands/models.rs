//! Command group extracted from `commands.rs` (ADR-0095).

use super::*;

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
pub(crate) fn effective_conversation_model(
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
pub(crate) fn conversation_runtime(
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
pub(crate) fn conversation_window(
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
pub(crate) fn model_window(state: &WindowSession, model: &str) -> (Option<u32>, Option<u32>) {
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

pub(crate) async fn conversation_context_view(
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
pub(crate) fn participant_tool_tokens(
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

pub(crate) fn context_view_from_parts(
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
pub(crate) fn participant_view(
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
    pub(crate) fn from_plan(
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
