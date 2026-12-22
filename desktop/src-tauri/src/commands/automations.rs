//! Automation Tauri commands, split from `commands/comms.rs` for the source
//! ratchet (ADR-0095).

use super::*;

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
        Some(client) => {
            let _dispatch = state
                .sessions()
                .begin_dispatch(state.window().label(), &client)
                .ok_or_else(|| "This profile has closed.".to_string())?;
            client
                .automation_engine()
                .run_now_detached(&id)
                .await
                .map_err(|error| error.to_string())
        }
        None => state
            .client
            .run_automation_now(&id)
            .await
            .map_err(|error| error.to_string()),
    }
}

/// Retry posting a run's stored output after a failed channel delivery
/// (issue #375). The agent is not run again.
#[tauri::command]
pub async fn retry_automation_delivery(
    state: Session,
    automation_id: String,
    run_id: String,
) -> Result<AutomationRun, String> {
    state
        .client
        .retry_automation_delivery(
            &AutomationId::new(automation_id),
            &cowbot_core::automation::AutomationRunId::new(run_id),
        )
        .await
        .map_err(|error| error.to_string())
}

/// Run one precheck command now without scheduling a run (issue #367).
#[tauri::command]
pub async fn test_automation_precheck(
    state: Session,
    precheck: cowbot_core::automation::AutomationPrecheck,
) -> Result<cowbot_client::PrecheckOutcome, String> {
    state
        .client
        .test_automation_precheck(&precheck)
        .await
        .map_err(|error| error.to_string())
}
