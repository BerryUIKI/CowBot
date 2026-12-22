//! Command group extracted from `commands.rs` (ADR-0095).

use super::*;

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
