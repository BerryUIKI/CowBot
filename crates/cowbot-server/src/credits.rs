//! Credits over HTTP: a wallet, its ledger, redemption, and the registration
//! that opens one (ADR-0077).
//!
//! A hosted deployment charges an account for the turns it starts. The routes
//! here let a person read what is left, redeem a prepaid code, and — on the
//! hosted profile — create the account in the first place. Only the operator
//! routes mint codes, and only an Owner of the deployment's own workspace may
//! mint them.
//!
//! The roles are deliberately narrow: a member spends their own wallet and
//! nobody sees anyone else's balance.

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::{DateTime, Utc};
use cowbot_core::credit::{micro_to_usd, CreditAccount, CreditLedgerEntry, RedeemCode};
use cowbot_core::error::CowError;
use cowbot_core::identity::{Membership, Role, User, Workspace};
use serde::{Deserialize, Serialize};

use crate::api::{request_source, sign_in_body, workspaces_for, SignInBody};
use crate::auth::{hash_password, AuthenticatedUser};
use crate::error::ApiError;
use crate::router::AppState;

/// Whether the deployment charges turns at all.
///
/// A self-hosted server bills nobody, and its user payloads carry the free-mode
/// wallet rather than a zero balance a screen would render as "top up".
fn wallet_is_enforced(state: &AppState) -> bool {
    state.credits.policy().is_enforced()
}

/// A wallet as the API renders it.
#[derive(Debug, Serialize)]
pub struct CreditBody {
    pub balance_usd: f64,
    pub reserved_usd: f64,
    pub available_usd: f64,
    pub can_call: bool,
}

impl From<&CreditAccount> for CreditBody {
    fn from(account: &CreditAccount) -> Self {
        Self {
            balance_usd: micro_to_usd(account.balance_uc),
            reserved_usd: micro_to_usd(account.reserved_uc),
            available_usd: micro_to_usd(account.available_uc()),
            can_call: account.can_call(),
        }
    }
}

impl CreditBody {
    /// What a deployment that charges nothing reports.
    ///
    /// `can_call` is true and the figures are zero rather than infinite: a
    /// self-hosted workspace has no wallet to render, and a screen that shows
    /// "unlimited" would be inventing a number the server never gave it.
    pub fn free() -> Self {
        Self {
            balance_usd: 0.0,
            reserved_usd: 0.0,
            available_usd: 0.0,
            can_call: true,
        }
    }
}

/// One ledger row as the API renders it.
#[derive(Debug, Serialize)]
pub struct LedgerEntryBody {
    pub id: String,
    pub amount_usd: f64,
    /// `signup`, `redeem`, `manual`, `usage`, or `adjust`.
    pub kind: String,
    pub reference: Option<String>,
    pub note: Option<String>,
    pub created_at: DateTime<Utc>,
}

impl From<CreditLedgerEntry> for LedgerEntryBody {
    fn from(entry: CreditLedgerEntry) -> Self {
        Self {
            id: entry.id,
            amount_usd: micro_to_usd(entry.amount_uc),
            kind: entry.kind.as_str().to_string(),
            reference: entry.reference,
            note: entry.note,
            created_at: entry.created_at,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct PageQuery {
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub offset: Option<u32>,
}

impl PageQuery {
    fn bounds(&self) -> (u32, u32) {
        let limit = self.limit.unwrap_or(50).clamp(1, 200);
        let offset = self.offset.unwrap_or(0);
        (limit, offset)
    }
}

#[derive(Debug, Serialize)]
pub struct CreditPage {
    pub credit: CreditBody,
    pub ledger: LedgerPage,
}

#[derive(Debug, Serialize)]
pub struct LedgerPage {
    pub total: u64,
    pub data: Vec<LedgerEntryBody>,
}

/// The caller's own wallet and the first page of its ledger.
pub async fn get_credit(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Query(query): Query<PageQuery>,
) -> Result<Json<CreditPage>, ApiError> {
    let (limit, offset) = query.bounds();
    let account = state.credits.account(&user.user.id).await?;
    let (total, entries) = state.credits.ledger(&user.user.id, limit, offset).await?;
    Ok(Json(CreditPage {
        credit: if wallet_is_enforced(&state) {
            CreditBody::from(&account)
        } else {
            CreditBody::free()
        },
        ledger: LedgerPage {
            total,
            data: entries.into_iter().map(LedgerEntryBody::from).collect(),
        },
    }))
}

#[derive(Debug, Deserialize)]
pub struct RedeemRequest {
    pub code: String,
}

#[derive(Debug, Serialize)]
pub struct RedeemBody {
    pub ok: bool,
    pub amount_usd: f64,
    pub balance_usd: f64,
}

/// Apply a prepaid code to the caller's wallet.
///
/// A code that is unknown, spent, expired, or disabled answers `404`/`409`/`410`
/// with a message a person can act on; guessing a code counts against the same
/// per-source bucket as sign-in, because it is the same work an attacker would
/// otherwise do cheaply.
pub async fn redeem(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    headers: HeaderMap,
    Json(body): Json<RedeemRequest>,
) -> Result<Json<RedeemBody>, ApiError> {
    let source = request_source(&headers);
    if state.auth.rate_limited(&source) {
        return Err(ApiError::too_many_requests(
            "too many redeem attempts; wait a moment and try again",
        ));
    }
    match state.credits.redeem(&user.user.id, &body.code).await {
        Ok(redeemed) => Ok(Json(RedeemBody {
            ok: true,
            amount_usd: micro_to_usd(redeemed.amount_uc),
            balance_usd: micro_to_usd(redeemed.account.balance_uc),
        })),
        Err(CowError::NotFound(message)) => {
            state.auth.record_failure(&source);
            Err(ApiError::not_found(message))
        }
        Err(CowError::Config(message)) => {
            state.auth.record_failure(&source);
            // "already used" is a conflict, "expired"/"disabled" a gone class;
            // the message says which, and the status is the coarse class.
            if message.contains("already been used") {
                Err(ApiError::conflict(message))
            } else {
                Err(ApiError::gone(message))
            }
        }
        Err(error) => Err(error.into()),
    }
}

// ---- operator: redeem codes ---------------------------------------------

/// A code as the operator sees it, without the secret.
#[derive(Debug, Serialize)]
pub struct RedeemCodeBody {
    pub id: String,
    pub code_prefix: String,
    pub amount_usd: f64,
    pub batch: Option<String>,
    pub status: String,
    pub redeemed_by: Option<String>,
    pub redeemed_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl From<RedeemCode> for RedeemCodeBody {
    fn from(code: RedeemCode) -> Self {
        Self {
            id: code.id,
            code_prefix: code.code_prefix,
            amount_usd: micro_to_usd(code.amount_uc),
            batch: code.batch,
            status: code.status,
            redeemed_by: code.redeemed_by.map(|user| user.0),
            redeemed_at: code.redeemed_at,
            expires_at: code.expires_at,
            created_at: code.created_at,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct MintCodesRequest {
    pub count: u32,
    pub amount_usd: f64,
    #[serde(default)]
    pub batch: Option<String>,
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize)]
pub struct MintedCodesBody {
    pub batch: Option<String>,
    pub count: u32,
    pub amount_usd: f64,
    /// The plaintext codes. This is the only time they exist outside the
    /// database hash, exactly as the gateway documents.
    pub codes: Vec<String>,
}

/// Whether the caller may mint and revoke codes.
///
/// The deployment's owner account is the operator: the one created at bootstrap
/// with `COWBOT_SERVER_OWNER_EMAIL`. Being an Owner of one's own workspace is
/// deliberately not enough on a hosted server, where open registration gives
/// every account a workspace it owns — that would let anyone mint money.
async fn require_operator(state: &AppState, user: &AuthenticatedUser) -> Result<(), ApiError> {
    let owner = state.config.owner_email.trim().to_ascii_lowercase();
    if user.user.email.trim().to_ascii_lowercase() == owner {
        return Ok(());
    }
    Err(ApiError::forbidden(
        "only the deployment owner may manage redeem codes",
    ))
}

/// Mint a batch of prepaid codes. Plaintext is returned once.
pub async fn mint_codes(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(body): Json<MintCodesRequest>,
) -> Result<(StatusCode, Json<MintedCodesBody>), ApiError> {
    require_operator(&state, &user).await?;
    let amount_uc = cowbot_core::credit::usd_to_micro(body.amount_usd.max(0.0));
    let minted = state
        .credits
        .mint_codes(body.count, amount_uc, body.batch.clone(), body.expires_at)
        .await?;
    let batch = minted.first().and_then(|(code, _)| code.batch.clone());
    Ok((
        StatusCode::CREATED,
        Json(MintedCodesBody {
            batch,
            count: minted.len() as u32,
            amount_usd: body.amount_usd,
            codes: minted.into_iter().map(|(_, plaintext)| plaintext).collect(),
        }),
    ))
}

#[derive(Debug, Deserialize)]
pub struct ListCodesQuery {
    #[serde(default)]
    pub batch: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub offset: Option<u32>,
}

#[derive(Debug, Serialize)]
pub struct CodesPage {
    pub total: u64,
    pub data: Vec<RedeemCodeBody>,
}

pub async fn list_codes(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Query(query): Query<ListCodesQuery>,
) -> Result<Json<CodesPage>, ApiError> {
    require_operator(&state, &user).await?;
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let offset = query.offset.unwrap_or(0);
    let (total, codes) = state
        .credits
        .list_codes(
            query.batch.as_deref(),
            query.status.as_deref(),
            limit,
            offset,
        )
        .await?;
    Ok(Json(CodesPage {
        total,
        data: codes.into_iter().map(RedeemCodeBody::from).collect(),
    }))
}

#[derive(Debug, Deserialize)]
pub struct UpdateCodeRequest {
    pub status: String,
}

/// Disable or re-enable an unredeemed code. A redeemed code cannot be reused.
pub async fn update_code(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(code_id): Path<String>,
    Json(body): Json<UpdateCodeRequest>,
) -> Result<StatusCode, ApiError> {
    require_operator(&state, &user).await?;
    match body.status.as_str() {
        "disabled" => state.credits.disable_code(&code_id).await?,
        "active" => {
            state
                .store
                .set_redeem_code_status(&code_id, "active")
                .await?
        }
        other => {
            return Err(ApiError::bad_request(format!(
                "a code may only be set to 'active' or 'disabled', not '{other}'"
            )))
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---- registration --------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct RegisterRequest {
    pub name: String,
    pub email: String,
    pub password: String,
}

/// Create an account on the hosted profile and sign it in.
///
/// This is the open door the hosted deployment adds to the self-hosted server,
/// which otherwise creates accounts only through an invitation (ADR-0066). It is
/// off unless the deployment turned registration on, and it spends the same
/// per-source rate-limit bucket as sign-in because it hashes a password on an
/// unauthenticated request.
///
/// The new account gets its own workspace, so the app has somewhere to land
/// after sign-in without asking the user to create one.
pub async fn register(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<RegisterRequest>,
) -> Result<(StatusCode, Json<SignInBody>), ApiError> {
    if !state.config.registration_enabled {
        return Err(ApiError::forbidden("registration is closed on this server"));
    }
    let source = request_source(&headers);
    if state.auth.rate_limited(&source) {
        return Err(ApiError::too_many_requests(
            "too many attempts; wait a moment and try again",
        ));
    }

    let name = body.name.trim();
    if name.is_empty() || name.chars().count() > 80 {
        return Err(ApiError::bad_request("a name must be 1 to 80 characters"));
    }
    let email = body.email.trim().to_lowercase();
    if !looks_like_email(&email) {
        return Err(ApiError::bad_request("enter a valid email address"));
    }
    // Checked before hashing so a taken address costs no work.
    if state.store.get_user_by_email(&email).await?.is_some() {
        state.auth.record_failure(&source);
        return Err(ApiError::conflict("that email already has an account"));
    }

    let password_hash = hash_password(&body.password)?;
    let user = User {
        password_hash,
        ..User::new(name, &email, "")
    };
    state.store.create_user(&user).await?;

    // A personal workspace, owned by the new account. A hosted user needs a
    // place to open before anything else can be done.
    let workspace = Workspace::new(format!("{name}'s workspace"));
    state.store.create_workspace(&workspace).await?;
    state
        .store
        .add_member(&Membership::new(
            user.id.clone(),
            workspace.id.clone(),
            Role::Owner,
        ))
        .await?;

    // A trial grant only when the deployment configured one; zero means an
    // account with no money, which the UI renders as "top up".
    if state.config.signup_bonus_uc > 0 {
        state
            .credits
            .grant_signup(&user.id, state.config.signup_bonus_uc)
            .await?;
    }

    let issued = state.auth.issue(&user.id).await?;
    let workspaces = workspaces_for(&state, &user).await?;
    Ok((
        StatusCode::CREATED,
        Json(sign_in_body(
            issued,
            crate::api::user_body(&state, &user).await?,
            workspaces,
        )),
    ))
}

/// A shape check, not a deliverability check. Copied from the invitation route,
/// which keeps this rule private to its module.
fn looks_like_email(email: &str) -> bool {
    email
        .split_once('@')
        .map(|(local, domain)| !local.is_empty() && !domain.is_empty() && !domain.contains('@'))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wallet_renders_availability_rather_than_the_balance() {
        let account = CreditAccount {
            user_id: cowbot_core::identity::UserId::random(),
            balance_uc: 1_000_000,
            reserved_uc: 250_000,
            updated_at: Utc::now(),
        };
        let body = CreditBody::from(&account);
        assert_eq!(body.balance_usd, 1.0);
        assert_eq!(body.reserved_usd, 0.25);
        assert_eq!(body.available_usd, 0.75);
        assert!(body.can_call);
    }
}
