//! The official CowBot API's account surface (ADR-0079).
//!
//! `https://api.cowbot.top` is CowBot's own service: one account shared with
//! the website, keys `sk-…`, a prepaid balance and an OpenAI-compatible `/v1`
//! relay. This module speaks only the account half — sign in, mint a key, list
//! and delete keys, read the model list — because the model half is the
//! provider stack the desktop already has.
//!
//! Every URL is built from [`BASE_URL`]. The certificate is a public CA's and
//! is renewed on its own schedule, so this uses the system trust store and
//! never pins a leaf: a pin breaks the app at the first renewal (the gateway's
//! own integration guide says the same).
//!
//! Field names follow `D:\dev\api-cowbot\docs\API.md`. Every response field the
//! gateway may add later is optional here, so an older server still parses.

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// The official CowBot API. One constant, every URL built from it.
pub const BASE_URL: &str = "https://api.cowbot.top";

/// Where the website's account pages live, for links the UI offers.
pub const ACCOUNT_URL: &str = "https://cowbot.top";

/// The OpenAI-compatible endpoint a provider must point at.
pub fn relay_url() -> String {
    format!("{BASE_URL}/v1")
}

/// Where a user manages the account, its balance, and its keys.
pub fn account_url() -> String {
    ACCOUNT_URL.to_string()
}

/// The name CowBot gives the key it mints on this device.
///
/// The account's key list shows this, so it says which app asked for the key and
/// on which machine — two computers need to be told apart to revoke the right
/// one. It is not user-editable: a key CowBot manages should read as CowBot's.
pub fn key_name() -> String {
    let who = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .ok()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "this device".to_string());
    format!("CowBot · {who}")
}

/// How long one account request may take before it is reported as unreachable.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// What went wrong talking to the official API.
///
/// The variants exist because the UI answers them differently: a wrong password
/// keeps the form, a disabled account tells the user to contact support, a
/// throttle asks them to wait, and a missing key sends them back to sign-in.
/// The gateway's own message is carried so the cause is never lost, but the
/// copy a user reads is written at the command layer, not here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OfficialError {
    /// The credentials were refused, or the session has expired.
    Unauthorized(String),
    /// The account is disabled.
    Disabled(String),
    /// Too many attempts from this source.
    Throttled(String),
    /// A unique field is taken (a key name, a username).
    Conflict(String),
    /// The resource is gone — an expired or disabled redeem code, a deleted key.
    Gone(String),
    /// The request never reached the gateway, or timed out.
    Unavailable(String),
    /// The gateway answered something this build does not understand.
    Malformed(String),
}

impl std::fmt::Display for OfficialError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unauthorized(message)
            | Self::Disabled(message)
            | Self::Throttled(message)
            | Self::Conflict(message)
            | Self::Gone(message)
            | Self::Unavailable(message)
            | Self::Malformed(message) => formatter.write_str(message),
        }
    }
}

impl OfficialError {
    /// A stable word for the variant, so the interface can answer in its own
    /// language.
    ///
    /// The gateway's message is English and stays attached to it; this code is
    /// what the frontend switches on when it has localized copy for the case
    /// ("wrong password", "account disabled", "too many attempts").
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unauthorized(_) => "unauthorized",
            Self::Disabled(_) => "disabled",
            Self::Throttled(_) => "throttled",
            Self::Conflict(_) => "conflict",
            Self::Gone(_) => "gone",
            Self::Unavailable(_) => "unavailable",
            Self::Malformed(_) => "malformed",
        }
    }
}

impl std::error::Error for OfficialError {}

/// One model the official API offers.
///
/// `context_window` is optional because the gateway does not send it yet; the
/// desktop asks the backend for it, and until it arrives the provider loads
/// with an unknown window and CowBot estimates rather than guessing (ADR-0035).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OfficialModel {
    pub id: String,
    #[serde(default)]
    pub input_price_usd_per_mtok: Option<f64>,
    #[serde(default)]
    pub output_price_usd_per_mtok: Option<f64>,
    #[serde(default)]
    pub cached_price_usd_per_mtok: Option<f64>,
    #[serde(default)]
    pub context_window: Option<u32>,
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
}

/// The account behind a successful sign-in.
#[derive(Debug, Clone, Deserialize)]
pub struct SignedInUser {
    pub id: i64,
    pub username: String,
}

/// What `POST /api/user/login` returns.
#[derive(Debug, Clone, Deserialize)]
pub struct SignIn {
    /// `usc_…`; sent as `Authorization: Bearer` on every account request.
    pub session: String,
    #[serde(default)]
    pub expires_in_ms: Option<i64>,
    pub user: SignedInUser,
}

impl SignIn {
    /// When the session stops being valid, if the gateway said.
    pub fn expires_at(&self) -> Option<DateTime<Utc>> {
        self.expires_in_ms
            .map(|millis| Utc::now() + chrono::Duration::milliseconds(millis))
    }
}

/// A key as the account's list shows it — never the plaintext.
#[derive(Debug, Clone, Deserialize)]
pub struct KeySummary {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub status: Option<String>,
}

impl KeySummary {
    /// Whether this key can still be used to call the model API.
    pub fn is_active(&self) -> bool {
        self.status
            .as_deref()
            .is_none_or(|status| status.eq_ignore_ascii_case("active"))
    }
}

/// A freshly minted key. The plaintext is returned exactly once.
#[derive(Debug, Clone, Deserialize)]
pub struct CreatedKey {
    pub key: String,
    #[serde(default)]
    pub token: Option<KeySummary>,
}

impl CreatedKey {
    /// The id of the key just created, for a later "remove this key" action.
    pub fn key_id(&self) -> Option<i64> {
        self.token.as_ref().and_then(|token| token.id)
    }
}

/// The account's prepaid balance, as `GET /api/user/billing` reports it.
///
/// `can_call` is the gateway's own verdict, not a derivation here: it already
/// folds in the quota ceiling as well as the balance, and a second opinion that
/// disagreed with the relay would be worse than none.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Billing {
    #[serde(default)]
    pub balance_usd: f64,
    /// Held against requests still in flight.
    #[serde(default)]
    pub reserved_usd: f64,
    #[serde(default)]
    pub available_usd: f64,
    // `quota_usd` and `used_usd` are in the documented answer and deliberately
    // not here: `can_call` already folds the quota ceiling in, so parsing them
    // would add fields nothing reads.
    #[serde(default)]
    pub can_call: bool,
    /// Whether the deployment accepts redeem codes at all.
    #[serde(default)]
    pub redeem_enabled: bool,
    /// The most recent movements, newest first.
    #[serde(default)]
    pub ledger: DataList<LedgerEntry>,
}

/// One movement of the balance.
#[derive(Debug, Clone, Deserialize)]
pub struct LedgerEntry {
    #[serde(default)]
    pub amount_usd: f64,
    /// `manual`, `redeem`, `adjust`, or `crypto`.
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub note: Option<String>,
    /// Epoch milliseconds; the desktop renders it in the device's locale.
    #[serde(default)]
    pub created_at: i64,
}

/// What a successful `POST /api/user/redeem` returns.
///
/// Only its success matters: the panel re-reads `billing` afterwards, because
/// the holds and `can_call` move with the balance and one figure cannot stand
/// for the panel. Parsed rather than ignored so an unusable answer is reported
/// before the second request is made.
#[derive(Debug, Clone, Deserialize)]
pub struct Redeemed {
    #[serde(default, rename = "ok")]
    _ok: bool,
}

/// Map a gateway model into the metadata a provider stores.
///
/// A field the gateway did not send stays unknown rather than becoming zero: an
/// unknown window means "estimate", while a zero window would silently disable
/// the capacity check (ADR-0035).
impl OfficialModel {
    pub fn metadata(&self) -> crate::config::ModelMetadata {
        crate::config::ModelMetadata {
            context_window: self.context_window,
            max_output_tokens: self.max_output_tokens,
            input_per_million: self.input_price_usd_per_mtok.map(price_string),
            output_per_million: self.output_price_usd_per_mtok.map(price_string),
            cache_read_per_million: self.cached_price_usd_per_mtok.map(price_string),
            cache_write_per_million: None,
            pricing_currency: Some("USD".to_string()),
        }
    }
}

/// A price as the metadata stores it.
///
/// The metadata keeps prices as text because they are user-editable in the
/// provider form (ADR-0076); a gateway price is the same kind of fact.
fn price_string(price: f64) -> String {
    let mut text = format!("{price}");
    if text.contains('e') {
        text = format!("{price:.6}");
    }
    text
}

/// The error envelope every account and relay route uses.
#[derive(Debug, Deserialize)]
struct ErrorBody {
    error: ErrorDetail,
}

#[derive(Debug, Deserialize)]
struct ErrorDetail {
    #[serde(default)]
    message: String,
}

/// The listings are wrapped in `{ data: [...] }` on every list route.
///
/// `Default` because the ledger is optional in a billing answer: a deployment
/// that reports no movements still reports a balance. Written by hand rather
/// than derived, because a derive would also demand `T: Default` from every
/// element type.
#[derive(Debug, Clone, Deserialize)]
pub struct DataList<T> {
    /// Public because a billing answer's ledger is read outside this module.
    pub data: Vec<T>,
}

impl<T> Default for DataList<T> {
    fn default() -> Self {
        Self { data: Vec::new() }
    }
}

/// A typed client for the official API's account routes.
///
/// Constructed once per command rather than kept in state: a sign-in happens a
/// handful of times in a device's life, and holding a `reqwest::Client` beside
/// the model runtime would put two HTTP stacks in one process for no gain.
pub struct OfficialClient {
    http: reqwest::Client,
    base: String,
}

impl Default for OfficialClient {
    fn default() -> Self {
        Self::new()
    }
}

impl OfficialClient {
    /// A client for the production gateway.
    pub fn new() -> Self {
        Self::with_base(BASE_URL)
    }

    /// A client for any base URL, which is what a test needs.
    pub fn with_base(base: impl Into<String>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .unwrap_or_default();
        Self {
            http,
            base: base.into().trim_end_matches('/').to_string(),
        }
    }

    /// The gateway this client speaks to.
    pub fn base_url(&self) -> &str {
        &self.base
    }

    /// Every model the gateway serves, with prices and (when reported) windows.
    pub async fn models(&self) -> Result<Vec<OfficialModel>, OfficialError> {
        let list: DataList<OfficialModel> = self.get_json("/api/public/models", None).await?;
        Ok(list.data)
    }

    /// Verify a password against the website's account.
    ///
    /// This is the whole credential exchange: the gateway and the website share
    /// a user table, so a successful answer here is the account being valid.
    pub async fn sign_in(&self, username: &str, password: &str) -> Result<SignIn, OfficialError> {
        let body = serde_json::json!({ "username": username, "password": password });
        self.post_json("/api/user/login", None, &body).await
    }

    /// Mint a key. The plaintext is in the answer and nowhere else.
    pub async fn create_key(&self, session: &str, name: &str) -> Result<CreatedKey, OfficialError> {
        let body = serde_json::json!({ "name": name, "models": "" });
        self.post_json("/api/user/keys", Some(session), &body).await
    }

    /// The account's keys, without plaintext.
    pub async fn keys(&self, session: &str) -> Result<Vec<KeySummary>, OfficialError> {
        let list: DataList<KeySummary> = self.get_json("/api/user/keys", Some(session)).await?;
        Ok(list.data)
    }

    /// Delete a key. Used only when a user asks for it explicitly.
    pub async fn delete_key(&self, session: &str, id: i64) -> Result<(), OfficialError> {
        let response = self
            .http
            .delete(format!("{}/api/user/keys/{id}", self.base))
            .bearer_auth(session)
            .send()
            .await
            .map_err(unavailable)?;
        self.expect_success(response).await.map(|_| ())
    }

    /// The account's prepaid balance and the newest movements in it.
    ///
    /// This is the *official API's* wallet, which is a different account from a
    /// customer-deployed CowBot server's credits (ADR-0077): a device can have
    /// both at once, and the two are labelled apart wherever they are shown.
    pub async fn billing(&self, session: &str) -> Result<Billing, OfficialError> {
        self.get_json("/api/user/billing", Some(session)).await
    }

    /// Credit a redeem code against the account.
    ///
    /// The gateway refuses an unknown code with `404`, a used one with `409`,
    /// and an expired or disabled one with `410`; every one of those arrives as
    /// a distinct [`OfficialError`] so the panel can say which happened.
    pub async fn redeem(&self, session: &str, code: &str) -> Result<Redeemed, OfficialError> {
        let body = serde_json::json!({ "code": code });
        self.post_json("/api/user/redeem", Some(session), &body)
            .await
    }

    /// Check that a key is one the relay accepts.
    ///
    /// `402 Insufficient balance` counts as a pass: the gateway blocks `/v1/*`
    /// until an account is topped up and every account starts at $0.00, so a
    /// real key on a new account answers exactly this. Only `401` says the key
    /// itself is wrong — which is the mistake this check exists to catch before
    /// the first chat fails.
    pub async fn verify_key(&self, key: &str) -> Result<(), OfficialError> {
        let response = self
            .http
            .get(format!("{}/v1/models", self.base))
            .bearer_auth(key)
            .send()
            .await
            .map_err(unavailable)?;
        if response.status().is_success() || response.status().as_u16() == 402 {
            return Ok(());
        }
        self.expect_success(response).await.map(|_| ())
    }

    async fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        session: Option<&str>,
    ) -> Result<T, OfficialError> {
        let mut request = self.http.get(format!("{}{path}", self.base));
        if let Some(session) = session {
            request = request.bearer_auth(session);
        }
        let response = request.send().await.map_err(unavailable)?;
        self.decode(response).await
    }

    async fn post_json<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        session: Option<&str>,
        body: &serde_json::Value,
    ) -> Result<T, OfficialError> {
        let mut request = self.http.post(format!("{}{path}", self.base)).json(body);
        if let Some(session) = session {
            request = request.bearer_auth(session);
        }
        let response = request.send().await.map_err(unavailable)?;
        self.decode(response).await
    }

    async fn decode<T: serde::de::DeserializeOwned>(
        &self,
        response: reqwest::Response,
    ) -> Result<T, OfficialError> {
        let response = self.expect_success(response).await?;
        response
            .json::<T>()
            .await
            .map_err(|error| OfficialError::Malformed(format!("unexpected answer: {error}")))
    }

    /// Turn a non-success status into the variant the UI answers.
    async fn expect_success(
        &self,
        response: reqwest::Response,
    ) -> Result<reqwest::Response, OfficialError> {
        if response.status().is_success() {
            return Ok(response);
        }
        let status = response.status();
        let body: Option<ErrorBody> = response.json().await.ok();
        let message = body
            .map(|body| body.error.message)
            .filter(|message| !message.trim().is_empty())
            .unwrap_or_else(|| format!("HTTP {status}"));
        Err(match status.as_u16() {
            401 => OfficialError::Unauthorized(message),
            403 => OfficialError::Disabled(message),
            404 | 410 => OfficialError::Gone(message),
            409 => OfficialError::Conflict(message),
            429 => OfficialError::Throttled(message),
            _ => OfficialError::Malformed(message),
        })
    }
}

/// A transport failure is not the gateway's fault, and the copy differs: the
/// user is asked to check the connection rather than their password.
fn unavailable(error: reqwest::Error) -> OfficialError {
    OfficialError::Unavailable(format!("the CowBot API is unreachable: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// One canned HTTP answer, served once on a loopback port.
    struct Stub {
        base: String,
        handle: tokio::task::JoinHandle<(String, Option<String>)>,
    }

    impl Stub {
        /// Serve `status` with `body`, and hand back the request it received.
        async fn serve(status: u16, body: &'static str) -> Self {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let handle = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                // A request can arrive in more than one segment, so read
                // until the headers and their declared body are complete;
                // a single read may capture only the headers.
                let mut request_bytes = Vec::new();
                let mut buffer = [0_u8; 4096];
                loop {
                    let read = stream.read(&mut buffer).await.unwrap();
                    if read == 0 {
                        break;
                    }
                    request_bytes.extend_from_slice(&buffer[..read]);
                    let text = String::from_utf8_lossy(&request_bytes);
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let length = head
                            .lines()
                            .find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().ok())
                                    .flatten()
                            })
                            .unwrap_or(0);
                        if body.len() >= length {
                            break;
                        }
                    }
                }
                let request = String::from_utf8_lossy(&request_bytes).to_string();
                let response = format!(
                    "HTTP/1.1 {status} OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).await.unwrap();
                stream.flush().await.unwrap();
                (request, None)
            });
            Self { base, handle }
        }

        async fn received(self) -> String {
            self.handle.await.unwrap().0
        }
    }

    #[tokio::test]
    async fn sign_in_reads_the_session_and_the_account() {
        let stub = Stub::serve(
            200,
            r#"{"session":"usc_abc","expires_in_ms":2592000000,"user":{"id":2,"username":"alice","email":"a@example.com","status":"active"}}"#,
        )
        .await;
        let client = OfficialClient::with_base(&stub.base);

        let signed_in = client.sign_in("alice", "a-long-password").await.unwrap();

        assert_eq!(signed_in.session, "usc_abc");
        assert_eq!(signed_in.user.username, "alice");
        assert!(signed_in.expires_at().is_some());
        let request = stub.received().await;
        assert!(request.starts_with("POST /api/user/login"));
        assert!(request.contains(r#""username":"alice""#));
    }

    #[tokio::test]
    async fn a_refused_password_keeps_the_gateways_message() {
        let stub = Stub::serve(
            401,
            r#"{"error":{"message":"Invalid username or password","type":"auth_error"}}"#,
        )
        .await;
        let client = OfficialClient::with_base(&stub.base);

        let error = client.sign_in("alice", "wrong").await.unwrap_err();

        assert_eq!(
            error,
            OfficialError::Unauthorized("Invalid username or password".into())
        );
    }

    #[tokio::test]
    async fn a_model_list_without_a_window_still_parses() {
        // The compatibility promise: this ships before the gateway reports
        // windows, so an old payload must load and leave the window unknown.
        let stub = Stub::serve(
            200,
            r#"{"data":[{"id":"deepseek-v4.1-flash-1017","input_price_usd_per_mtok":0.27,"output_price_usd_per_mtok":1.1,"cached_price_usd_per_mtok":0.07}]}"#,
        )
        .await;
        let client = OfficialClient::with_base(&stub.base);

        let models = client.models().await.unwrap();

        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "deepseek-v4.1-flash-1017");
        assert_eq!(models[0].input_price_usd_per_mtok, Some(0.27));
        assert_eq!(models[0].context_window, None);
    }

    #[tokio::test]
    async fn a_reported_window_is_carried_through() {
        let stub = Stub::serve(
            200,
            r#"{"data":[{"id":"m","context_window":131072,"max_output_tokens":8192}]}"#,
        )
        .await;
        let client = OfficialClient::with_base(&stub.base);

        let models = client.models().await.unwrap();

        assert_eq!(models[0].context_window, Some(131_072));
        assert_eq!(models[0].max_output_tokens, Some(8_192));
    }

    #[tokio::test]
    async fn creating_a_key_sends_the_session_and_the_name() {
        let stub = Stub::serve(
            200,
            r#"{"key":"sk-9062","token":{"id":3,"name":"CowBot","key_prefix":"sk-9062","status":"active"}}"#,
        )
        .await;
        let client = OfficialClient::with_base(&stub.base);

        let created = client.create_key("usc_abc", "CowBot").await.unwrap();

        assert_eq!(created.key, "sk-9062");
        assert_eq!(created.key_id(), Some(3));
        let request = stub.received().await;
        assert!(request.starts_with("POST /api/user/keys"));
        assert!(request
            .to_ascii_lowercase()
            .contains("authorization: bearer usc_abc"));
        assert!(request.contains(r#""name":"CowBot""#));
    }

    #[test]
    fn a_key_without_a_status_reads_as_active() {
        let key: KeySummary = serde_json::from_str(r#"{"id":1,"key_prefix":"sk-1"}"#).unwrap();
        assert!(key.is_active());
        let disabled: KeySummary = serde_json::from_str(r#"{"id":1,"status":"disabled"}"#).unwrap();
        assert!(!disabled.is_active());
    }

    /// Every account starts at $0.00 and the gateway answers `402` on `/v1/*`
    /// until it is topped up, so a key on a brand-new account must pass.
    #[tokio::test]
    async fn a_key_on_an_empty_balance_is_accepted() {
        let stub = Stub::serve(
            402,
            r#"{"error":{"message":"Insufficient balance","type":"insufficient_quota"}}"#,
        )
        .await;
        let client = OfficialClient::with_base(&stub.base);

        assert!(client.verify_key("sk-live").await.is_ok());
        let request = stub.received().await;
        assert!(request.starts_with("GET /v1/models"));
        assert!(request
            .to_ascii_lowercase()
            .contains("authorization: bearer sk-live"));
    }

    #[tokio::test]
    async fn a_wrong_key_is_refused_before_the_first_chat() {
        let stub = Stub::serve(
            401,
            r#"{"error":{"message":"Invalid token","type":"auth_error"}}"#,
        )
        .await;
        let client = OfficialClient::with_base(&stub.base);

        let error = client.verify_key("sk-wrong").await.unwrap_err();

        assert_eq!(error, OfficialError::Unauthorized("Invalid token".into()));
        assert_eq!(error.code(), "unauthorized");
    }

    /// The panel's whole state comes from this one answer, so a field the
    /// gateway omits must read as "nothing" rather than fail the parse: a
    /// deployment that never enables redeem codes still has to render a balance.
    #[tokio::test]
    async fn billing_reads_the_balance_and_survives_a_missing_field() {
        let stub = Stub::serve(
            200,
            r#"{"balance_usd":12.999961,"reserved_usd":0.012,"available_usd":12.987961,
                "used_usd":0.03,"can_call":true,"ledger":{"total":1,"data":[
                {"id":1,"amount_usd":3.5,"kind":"redeem","redeem_code_id":1,
                 "note":"Redeemed CB-PYXN (t1)","created_by":"redeem",
                 "created_at":1796586923419}]}}"#,
        )
        .await;
        let client = OfficialClient::with_base(&stub.base);

        let billing = client.billing("usc_abc").await.unwrap();

        assert_eq!(billing.balance_usd, 12.999961);
        assert_eq!(billing.reserved_usd, 0.012);
        assert!(billing.can_call);
        // Absent from the answer, and absent is a valid state.
        assert!(!billing.redeem_enabled);
        assert_eq!(billing.ledger.data.len(), 1);
        assert_eq!(billing.ledger.data[0].kind, "redeem");
        assert_eq!(billing.ledger.data[0].amount_usd, 3.5);
        let request = stub.received().await;
        assert!(request.starts_with("GET /api/user/billing"));
        assert!(request
            .to_ascii_lowercase()
            .contains("authorization: bearer usc_abc"));
    }

    /// A used code is `409`, which the gateway describes as a conflict. The
    /// panel says "already used" rather than showing a status number, so the
    /// variant has to be the conflict one and not the generic malformed one.
    #[tokio::test]
    async fn a_used_redeem_code_is_a_conflict() {
        let stub = Stub::serve(
            409,
            r#"{"error":{"message":"This code has already been used","type":"redeem_error"}}"#,
        )
        .await;
        let client = OfficialClient::with_base(&stub.base);

        let error = client.redeem("usc_abc", "CB-USED").await.unwrap_err();

        assert_eq!(error.code(), "conflict");
        assert_eq!(error.to_string(), "This code has already been used");
        let request = stub.received().await;
        assert!(request.starts_with("POST /api/user/redeem"));
        assert!(request.contains(r#""code":"CB-USED""#));
    }

    /// The redeem answer's own figures are not what the panel shows — it
    /// re-reads billing — so this only has to parse.
    #[tokio::test]
    async fn an_accepted_code_parses() {
        let stub = Stub::serve(
            200,
            r#"{"ok":true,"amount_usd":3.5,"balance_usd":16.499961}"#,
        )
        .await;
        let client = OfficialClient::with_base(&stub.base);

        assert!(client.redeem("usc_abc", "CB-XXXX").await.is_ok());
    }
}
