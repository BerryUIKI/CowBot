//! Command group extracted from `commands.rs` (ADR-0095).

use super::*;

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
pub(crate) fn price_metadata(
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

pub(crate) fn load_config(state: &WindowSession) -> Result<config::AppConfig, String> {
    config::load(&state.config_path)
        .map_err(|error| format!("failed to read {}: {error}", state.config_path.display()))
}

/// Registered projects and their current branches for the assistant context.
pub(crate) fn project_platform_context(state: &WindowSession) -> Option<String> {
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
pub(crate) fn persist_config(
    state: &Session,
    config: config::AppConfig,
) -> Result<config::AppConfig, String> {
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))?;
    state.sessions().apply_config(&config);
    Ok(config)
}

pub(crate) fn model_settings(state: &WindowSession, config: &config::AppConfig) -> ModelSettings {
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
