//! Command group extracted from `commands.rs` (ADR-0095).

use super::*;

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
