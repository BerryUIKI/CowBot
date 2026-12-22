//! Command group extracted from `commands.rs` (ADR-0095).

use super::*;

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
pub(crate) fn merge_discovered_metadata(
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

pub(crate) fn summarize_reply(reply: &str) -> String {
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

pub(crate) fn command_info(spec: &CommandSpec) -> CommandInfo {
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
