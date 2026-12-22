//! Automation routes (ADR-0090).
//!
//! Every route resolves membership in the workspace first; writes require
//! `Role::can_write`, reads only membership. The automation's run outcome is
//! recorded by the service's engine, so the handler never runs work inline
//! except "Run now".

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use cowbot_core::automation::{
    Automation, AutomationId, AutomationPrecheck, AutomationRun, AutomationRunId, AutomationUpdate,
    NewAutomation, PrecheckOutcome,
};
use cowbot_core::identity::WorkspaceId;
use cowbot_service::AutomationService;
use serde::Deserialize;

use crate::auth::AuthenticatedUser;
use crate::error::ApiError;
use crate::router::AppState;
use crate::workspaces::{audit, require_member};

fn service(state: &AppState) -> AutomationService {
    AutomationService::new(state.store.clone(), state.bus.clone())
}

async fn in_workspace(
    state: &AppState,
    user: &AuthenticatedUser,
    workspace_id: &WorkspaceId,
    id: &AutomationId,
) -> Result<Automation, ApiError> {
    let Some(automation) = state.store.get_automation(id).await? else {
        return Err(ApiError::not_found("the automation was not found"));
    };
    if &automation.workspace_id != workspace_id {
        // Another workspace's automation reads as missing, not forbidden.
        return Err(ApiError::not_found("the automation was not found"));
    }
    require_member(state, user, workspace_id).await?;
    Ok(automation)
}

pub async fn list_automations(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(workspace_id): Path<String>,
) -> Result<Json<Vec<Automation>>, ApiError> {
    let workspace_id = WorkspaceId::new(workspace_id);
    require_member(&state, &user, &workspace_id).await?;
    Ok(Json(service(&state).list(&workspace_id).await?))
}

pub async fn get_automation(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path((workspace_id, automation_id)): Path<(String, String)>,
) -> Result<Json<Automation>, ApiError> {
    let workspace_id = WorkspaceId::new(workspace_id);
    let automation = in_workspace(
        &state,
        &user,
        &workspace_id,
        &AutomationId::new(automation_id),
    )
    .await?;
    Ok(Json(automation))
}

pub async fn create_automation(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(workspace_id): Path<String>,
    Json(body): Json<NewAutomation>,
) -> Result<(StatusCode, Json<Automation>), ApiError> {
    let workspace_id = WorkspaceId::new(workspace_id);
    let role = require_member(&state, &user, &workspace_id).await?;
    if !role.can_write() {
        return Err(ApiError::forbidden(
            "your role does not allow creating an automation",
        ));
    }
    let created = service(&state)
        .create(&workspace_id, body, user.user.id.0.clone())
        .await?;
    audit(
        &state,
        &workspace_id,
        &user.user.id.0,
        "automation.created",
        created.id.0.clone(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(created)))
}

pub async fn update_automation(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path((workspace_id, automation_id)): Path<(String, String)>,
    Json(update): Json<AutomationUpdate>,
) -> Result<Json<Automation>, ApiError> {
    let workspace_id = WorkspaceId::new(workspace_id);
    let role = require_member(&state, &user, &workspace_id).await?;
    if !role.can_write() {
        return Err(ApiError::forbidden(
            "your role does not allow changing an automation",
        ));
    }
    let id = AutomationId::new(automation_id);
    in_workspace(&state, &user, &workspace_id, &id).await?;
    let updated = service(&state).update(&id, &update).await?;
    audit(
        &state,
        &workspace_id,
        &user.user.id.0,
        "automation.updated",
        id.0.clone(),
    )
    .await?;
    Ok(Json(updated))
}

pub async fn delete_automation(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path((workspace_id, automation_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let workspace_id = WorkspaceId::new(workspace_id);
    let role = require_member(&state, &user, &workspace_id).await?;
    if !role.can_write() {
        return Err(ApiError::forbidden(
            "your role does not allow deleting an automation",
        ));
    }
    let id = AutomationId::new(automation_id);
    in_workspace(&state, &user, &workspace_id, &id).await?;
    service(&state).delete(&id).await?;
    audit(
        &state,
        &workspace_id,
        &user.user.id.0,
        "automation.deleted",
        id.0.clone(),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
pub struct RunsQuery {
    #[serde(default = "default_limit")]
    pub limit: u32,
}

fn default_limit() -> u32 {
    50
}

pub async fn list_runs(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path((workspace_id, automation_id)): Path<(String, String)>,
    Query(query): Query<RunsQuery>,
) -> Result<Json<Vec<AutomationRun>>, ApiError> {
    let workspace_id = WorkspaceId::new(workspace_id);
    let id = AutomationId::new(automation_id);
    in_workspace(&state, &user, &workspace_id, &id).await?;
    Ok(Json(
        service(&state).runs(&id, query.limit.clamp(1, 200)).await?,
    ))
}

/// Run an automation once now, bypassing its precheck.
///
/// A deployment without a configured model provider refuses the run rather than
/// writing a row that claims something started.
pub async fn run_now(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path((workspace_id, automation_id)): Path<(String, String)>,
) -> Result<Json<AutomationRun>, ApiError> {
    let workspace_id = WorkspaceId::new(workspace_id);
    let role = require_member(&state, &user, &workspace_id).await?;
    if !role.can_write() {
        return Err(ApiError::forbidden(
            "your role does not allow running an automation",
        ));
    }
    let id = AutomationId::new(automation_id);
    in_workspace(&state, &user, &workspace_id, &id).await?;
    let Some(executor) = state.turns.clone() else {
        return Err(ApiError::bad_request(
            "this deployment does not run automations on the server",
        ));
    };
    let engine = crate::automations::engine(state.store.clone(), state.bus.clone(), executor);
    let run = engine.run_now(&id).await?;
    Ok(Json(run))
}

/// Retry posting a run's stored output after a failed channel delivery
/// (issue #375). The agent is not run again.
pub async fn retry_delivery(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path((workspace_id, automation_id, run_id)): Path<(String, String, String)>,
) -> Result<Json<AutomationRun>, ApiError> {
    let workspace_id = WorkspaceId::new(workspace_id);
    let role = require_member(&state, &user, &workspace_id).await?;
    if !role.can_write() {
        return Err(ApiError::forbidden(
            "your role does not allow retrying automation delivery",
        ));
    }
    let id = AutomationId::new(automation_id);
    in_workspace(&state, &user, &workspace_id, &id).await?;
    let run = service(&state)
        .retry_delivery(&id, &AutomationRunId::new(run_id))
        .await?;
    Ok(Json(run))
}

/// Run one precheck command now without scheduling a run (issue #367).
pub async fn test_precheck(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(workspace_id): Path<String>,
    Json(precheck): Json<AutomationPrecheck>,
) -> Result<Json<PrecheckOutcome>, ApiError> {
    let workspace_id = WorkspaceId::new(workspace_id);
    let role = require_member(&state, &user, &workspace_id).await?;
    if !role.can_write() {
        return Err(ApiError::forbidden(
            "your role does not allow testing a precheck",
        ));
    }
    let dir = state
        .turns
        .as_ref()
        .map(|executor| executor.workspace_root().to_path_buf());
    let result = cowbot_service::run_precheck(&precheck, dir.as_deref()).await;
    Ok(Json(PrecheckOutcome {
        success: result.success,
        exit_code: result.exit_code,
        timed_out: result.timed_out,
        output: result.output,
        detail: result.detail,
        shell: result.shell.to_string(),
    }))
}
