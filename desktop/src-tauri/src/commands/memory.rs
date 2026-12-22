//! Command group extracted from `commands.rs` (ADR-0095).

use super::*;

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
pub(crate) async fn sync_following_conversations(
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
pub(crate) fn upsert_provider(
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
pub(crate) async fn detach_provider(
    state: &Session,
    provider_id: &str,
) -> Result<ModelSettings, String> {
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
