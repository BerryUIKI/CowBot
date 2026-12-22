//! Command group extracted from `commands.rs` (ADR-0095).

use super::*;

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
