//! Stopping a live turn (ADR-0067).
//!
//! A turn id reaches a client the same way it reaches the desktop: on
//! `TurnStarted` over the workspace stream. That socket belongs to one
//! workspace, so a turn id offered here is always the caller's own — the
//! workspace is in the path and checked against their membership.
//!
//! Stopping is idempotent in the same sense the local runner is: an unknown or
//! already finished turn reports `false`, which is not an error. Two people
//! watching the same channel, or one person double-clicking, must not turn a
//! stop into a failure.

use axum::extract::{Path, State};
use axum::Json;
use cowbot_core::conversation::TurnId;
use cowbot_core::identity::WorkspaceId;
use serde::Serialize;

use crate::error::ApiError;
use crate::router::AppState;
use crate::workspaces::require_member;
use crate::AuthenticatedUser;

#[derive(Debug, Serialize)]
pub struct CancelTurnBody {
    /// Whether a live turn was stopped. `false` means there was nothing to
    /// stop, which a client shows as "already finished" rather than an error.
    pub stopped: bool,
}

pub async fn cancel_turn(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path((workspace_id, turn_id)): Path<(String, String)>,
) -> Result<Json<CancelTurnBody>, ApiError> {
    let workspace_id = WorkspaceId::new(workspace_id);
    let role = require_member(&state, &user, &workspace_id).await?;
    // Every role may write, so every role may stop its own turn — but stopping
    // is a write, and a read-only role should not be able to end somebody
    // else's answer in a shared channel.
    if !role.can_write() {
        return Err(ApiError::forbidden(
            "your role does not allow stopping a turn",
        ));
    }
    // A deployment with no model provider runs no turns, so there is nothing to
    // stop. Saying so is better than a bare `false` that reads as "it already
    // finished".
    let Some(turns) = &state.turns else {
        return Err(ApiError::bad_request(
            "this deployment does not run turns on the server",
        ));
    };
    Ok(Json(CancelTurnBody {
        stopped: turns.cancel_turn(&workspace_id, &TurnId::new(turn_id)),
    }))
}
