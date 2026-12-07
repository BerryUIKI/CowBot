//! HTTP handlers.
//!
//! This milestone exposes the account surface only: health, sign-in, sign-out,
//! the current identity, the workspaces it belongs to, and a password change.
//! Channel, task, and approval routes follow in 2.2 alongside membership
//! enforcement, so nothing here can act on a workspace it does not prove access
//! to.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::{DateTime, Utc};
use cowbot_core::identity::{Role, User, UserId};
use serde::{Deserialize, Serialize};

use crate::auth::{AuthenticatedUser, IssuedSession};
use crate::error::ApiError;
use crate::router::AppState;

/// Whether the server is up, and the API version a client should speak.
#[derive(Debug, Serialize)]
pub struct HealthBody {
    pub status: &'static str,
    pub api_version: u32,
}

pub async fn health() -> Json<HealthBody> {
    Json(HealthBody {
        status: "ok",
        api_version: API_VERSION,
    })
}

/// The API version this server implements.
///
/// A client checks it before speaking; the desktop's remote mode will pin a
/// compatible range rather than assume the newest.
pub const API_VERSION: u32 = 1;

#[derive(Debug, Deserialize)]
pub struct SignInRequest {
    pub email: String,
    pub password: String,
}

#[derive(Debug, Serialize)]
pub struct SignInBody {
    pub token: String,
    pub expires_at: DateTime<Utc>,
    pub user: UserBody,
    pub workspaces: Vec<WorkspaceBody>,
}

/// A user as the API returns it. The password hash never crosses the wire.
#[derive(Debug, Serialize)]
pub struct UserBody {
    pub id: String,
    pub name: String,
    pub email: String,
    /// A `data:` URL, or empty. Travels with every user the API returns, so a
    /// member list carries the pictures without a second request.
    pub avatar: String,
    pub created_at: DateTime<Utc>,
    /// The account's own wallet, on a deployment that charges turns.
    ///
    /// Sent with the account so the app can say "top up" before a send is
    /// attempted, and refresh it after a turn without a second request.
    pub credit: crate::credits::CreditBody,
}

impl From<&cowbot_core::identity::User> for UserBody {
    fn from(user: &cowbot_core::identity::User) -> Self {
        Self {
            id: user.id.0.clone(),
            name: user.name.clone(),
            email: user.email.clone(),
            avatar: user.avatar.clone(),
            created_at: user.created_at,
            // Overwritten by `user_body` when a wallet has been read; a caller
            // that has not read one gets the free-mode answer, which is what a
            // self-hosted deployment wants and a hosted route never uses.
            credit: crate::credits::CreditBody::free(),
        }
    }
}

/// A user body with the account's real wallet.
pub(crate) async fn user_body(
    state: &AppState,
    user: &cowbot_core::identity::User,
) -> Result<UserBody, ApiError> {
    // A deployment that charges nothing has no wallet to report, and its users
    // can call whatever the model provider allows.
    if !state.credits.policy().is_enforced() {
        return Ok(UserBody::from(user));
    }
    let account = state.credits.account(&user.id).await?;
    Ok(UserBody {
        credit: crate::credits::CreditBody::from(&account),
        ..UserBody::from(user)
    })
}

#[derive(Debug, Serialize)]
pub struct WorkspaceBody {
    pub id: String,
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub role: Role,
    /// The roles `role` may hand out, strongest first.
    ///
    /// Sent rather than derived so the desktop's role picker offers exactly what
    /// the routes would accept: one policy, on the side that enforces it.
    pub grantable_roles: Vec<Role>,
}

/// Sign in and receive a bearer token.
pub async fn sign_in(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<SignInRequest>,
) -> Result<Json<SignInBody>, ApiError> {
    if body.email.trim().is_empty() || body.password.is_empty() {
        return Err(ApiError::bad_request("email and password are required"));
    }
    let source = request_source(&headers);
    let (issued, user) = match state
        .auth
        .sign_in(body.email.trim(), &body.password, &source)
        .await
    {
        Ok(signed_in) => signed_in,
        Err(cowbot_core::error::CowError::RateLimited(message)) => {
            return Err(ApiError::too_many_requests(message))
        }
        Err(_) => {
            return Err(ApiError::invalid_credentials(
                "the email or password is not correct",
            ))
        }
    };
    let workspaces = workspaces_for(&state, &user).await?;
    Ok(Json(sign_in_body(
        issued,
        user_body(&state, &user).await?,
        workspaces,
    )))
}

/// The source a rate limiter counts against.
///
/// The reverse proxy in front of a deployment is expected to set
/// `X-Forwarded-For`; without one the whole server shares a single bucket, which
/// is the safe direction: a missing header must not make the limit disappear.
///
/// Only the first hop is read. A caller can set this header itself, so it is a
/// bucketing key, not a claim of identity — the limits it feeds are about
/// bounding repeated work, not about trusting who is asking.
pub(crate) fn request_source(headers: &HeaderMap) -> String {
    headers
        .get("x-forwarded-for")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("unknown")
        .to_string()
}

pub(crate) fn sign_in_body(
    issued: IssuedSession,
    user: UserBody,
    workspaces: Vec<WorkspaceBody>,
) -> SignInBody {
    SignInBody {
        token: issued.token,
        expires_at: issued.expires_at,
        user,
        workspaces,
    }
}

pub(crate) async fn workspaces_for(
    state: &AppState,
    user: &User,
) -> Result<Vec<WorkspaceBody>, ApiError> {
    let mut result = Vec::new();
    for membership in state.auth.memberships(&user.id).await? {
        let Some(workspace) = state.store.get_workspace(&membership.workspace_id).await? else {
            continue;
        };
        result.push(WorkspaceBody {
            id: workspace.id.0.clone(),
            name: workspace.name,
            created_at: workspace.created_at,
            role: membership.role,
            grantable_roles: membership.role.grantable(),
        });
    }
    Ok(result)
}

/// The signed-in user, refreshed from the store.
#[derive(Debug, Serialize)]
pub struct MeBody {
    /// When the session expires. An API token has no expiry — it lives until it
    /// is revoked — so this is `None` for one.
    pub session_expires_at: Option<DateTime<Utc>>,
    pub user: UserBody,
    pub workspaces: Vec<WorkspaceBody>,
}

pub async fn me(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Result<Json<MeBody>, ApiError> {
    let workspaces = workspaces_for(&state, &user.user).await?;
    Ok(Json(MeBody {
        session_expires_at: user.expires_at,
        user: user_body(&state, &user.user).await?,
        workspaces,
    }))
}

/// End the current session.
///
/// An API token is not a session, so there is nothing here for it to end; it is
/// revoked through the token route instead.
pub async fn sign_out(
    State(state): State<AppState>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let Some(session_id) = user.credential.session_id() else {
        return Err(ApiError::bad_request(
            "this request used an API token; revoke the token instead of signing out",
        ));
    };
    state.auth.sign_out(session_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateProfileRequest {
    pub name: String,
    pub email: String,
    /// `None` keeps the picture the account has; `Some("")` removes it.
    ///
    /// The same rule the agent route applies to every omitted field: a caller
    /// that only renamed somebody must not clear their picture by accident.
    #[serde(default)]
    pub avatar: Option<String>,
}

/// Change the account's own name, email, and avatar.
///
/// The answer is the same shape `/api/v1/me` returns, because the name and
/// picture are what every screen renders and the caller swaps them in without a
/// second read. The session is not reissued: unlike a password change, nothing
/// about the credential moved.
pub async fn update_profile(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(body): Json<UpdateProfileRequest>,
) -> Result<Json<MeBody>, ApiError> {
    let name = cowbot_core::avatar::normalize_display_name(&body.name)?;
    let email = cowbot_core::avatar::normalize_email(&body.email)?;
    let avatar = match &body.avatar {
        Some(value) => cowbot_core::avatar::normalize_avatar(value)?,
        None => user.user.avatar.clone(),
    };
    // An email another account already holds is the caller's to fix, and the
    // invitation route reports the same case the same way.
    if let Some(existing) = state.store.get_user_by_email(&email).await? {
        if existing.id != user.user.id {
            return Err(ApiError::conflict("that email already has an account"));
        }
    }
    state
        .store
        .update_user(&user.user.id, &name, &email, &avatar)
        .await?;
    let updated = state
        .store
        .get_user(&user.user.id)
        .await?
        .ok_or_else(|| ApiError::not_found("the account was not found"))?;
    let workspaces = workspaces_for(&state, &updated).await?;
    Ok(Json(MeBody {
        session_expires_at: user.expires_at,
        user: user_body(&state, &updated).await?,
        workspaces,
    }))
}

/// Change the password and re-issue this session.
///
/// Every other session for the user is dropped, so a token obtained before the
/// change stops working.
pub async fn change_password(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(body): Json<ChangePasswordRequest>,
) -> Result<Json<SignInBody>, ApiError> {
    state
        .auth
        .change_password(&user.user, &body.current_password, &body.new_password)
        .await?;
    let issued = state.auth.issue(&UserId(user.user.id.0.clone())).await?;
    let workspaces = workspaces_for(&state, &user.user).await?;
    Ok(Json(sign_in_body(
        issued,
        user_body(&state, &user.user).await?,
        workspaces,
    )))
}

/// Extract a bearer token from the request headers.
pub(crate) fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|token| !token.is_empty())
}
