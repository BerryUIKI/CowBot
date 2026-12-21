//! Connection, resume, and request plumbing for `RemoteClient` (ADR-0045,
//! ADR-0053).

use super::*;

impl RemoteClient {
    /// Rebuild a client from a token a previous run received.
    ///
    /// The token is not verified here; the first request is, and a token the
    /// server has forgotten fails with [`CowError::Config`] naming the expired
    /// session. `/api/v1/me` supplies the user and workspace list, so a saved
    /// session survives a desktop restart without asking for the password
    /// again (ADR-0053).
    ///
    /// The server's API version is checked first, so an upgraded server and an
    /// older desktop report that mismatch instead of failing later on a shape
    /// neither side expected.
    pub async fn resume(
        base_url: &str,
        token: &str,
        workspace_id: Option<&str>,
    ) -> CowResult<Self> {
        let base = base_url.trim_end_matches('/').to_string();
        let http = HttpClient::builder().build().map_err(|error| {
            CowError::Config(format!("the HTTP client could not start: {error}"))
        })?;
        check_api_version(&http, &base).await?;
        let response = http
            .get(format!("{base}/api/v1/me"))
            .bearer_auth(token)
            .send()
            .await
            .map_err(transport)?;
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(map_error(status, &body));
        }
        let me: MeResponse = serde_json::from_value(body)
            .map_err(|error| CowError::Config(format!("unexpected session response: {error}")))?;
        let chosen = match workspace_id {
            Some(id) => me
                .workspaces
                .into_iter()
                .find(|workspace| workspace.id == id)
                .ok_or_else(|| {
                    CowError::Config("that workspace is not available to this account".into())
                })?,
            None => me.workspaces.into_iter().next().ok_or_else(|| {
                CowError::Config("this account does not belong to a workspace".into())
            })?,
        };
        let (workspace, role, grantable_roles) = chosen.into_workspace();
        Ok(Self {
            http,
            base,
            token: token.to_string(),
            workspace,
            role,
            grantable_roles,
            user: ClientUser {
                id: cowbot_core::identity::UserId(me.user.id),
                name: me.user.name,
                email: me.user.email,
                avatar: me.user.avatar,
            },
        })
    }

    /// The server address this client speaks to.
    pub fn base_url(&self) -> &str {
        &self.base
    }

    /// The bearer token this client authenticated with.
    ///
    /// The desktop stores it so a restart can resume the session, so it must
    /// never cross a boundary that is not already trusted with credentials.
    pub fn token(&self) -> &str {
        &self.token
    }

    /// The workspace this client is bound to.
    pub fn workspace_id(&self) -> &str {
        &self.workspace.id.0
    }

    /// The workspaces this account can enter, for a server-mode picker.
    ///
    /// Unlike [`RemoteClient::workspaces`], this uses the session the client
    /// already holds instead of signing in again.
    pub async fn account_workspaces(&self) -> CowResult<Vec<RemoteWorkspace>> {
        let response = self
            .http
            .get(self.url("/api/v1/me"))
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(transport)?;
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(map_error(status, &body));
        }
        let me: MeResponse = serde_json::from_value(body)
            .map_err(|error| CowError::Config(format!("unexpected session response: {error}")))?;
        Ok(me
            .workspaces
            .into_iter()
            .map(ServerWorkspace::into_remote)
            .collect())
    }

    /// Sign in and bind to a workspace.
    ///
    /// When `workspace_id` is `None` the first workspace the user belongs to is
    /// chosen, which is what a single-team deployment wants.
    pub async fn sign_in(
        base_url: &str,
        email: &str,
        password: &str,
        workspace_id: Option<&str>,
    ) -> CowResult<Self> {
        let base = base_url.trim_end_matches('/').to_string();
        let http = HttpClient::builder().build().map_err(|error| {
            CowError::Config(format!("the HTTP client could not start: {error}"))
        })?;
        check_api_version(&http, &base).await?;
        let response = http
            .post(format!("{base}/api/v1/auth/sign-in"))
            .json(&json!({ "email": email, "password": password }))
            .send()
            .await
            .map_err(transport)?;
        Self::from_sign_in_body(http, base, response, workspace_id).await
    }

    /// Create an account on a server that allows it, and sign in.
    ///
    /// This is the hosted deployment's open door (ADR-0077): the account comes
    /// with its own workspace, so the caller has somewhere to land. A
    /// self-hosted server answers `403`, which [`map_error`] reports as a plain
    /// message.
    pub async fn register(
        base_url: &str,
        name: &str,
        email: &str,
        password: &str,
    ) -> CowResult<Self> {
        let base = base_url.trim_end_matches('/').to_string();
        let http = HttpClient::builder().build().map_err(|error| {
            CowError::Config(format!("the HTTP client could not start: {error}"))
        })?;
        check_api_version(&http, &base).await?;
        let response = http
            .post(format!("{base}/api/v1/auth/register"))
            .json(&json!({
                "name": name,
                "email": email,
                "password": password,
            }))
            .send()
            .await
            .map_err(transport)?;
        Self::from_sign_in_body(http, base, response, None).await
    }

    /// Join a workspace by redeeming an invitation, creating the account if the
    /// caller has none.    ///
    /// The server answers with the same body as sign-in, because redeeming it
    /// both creates the account and issues the session; this binds to the
    /// workspace the invitation named, which is the only one the new account
    /// belongs to. See ADR-0066 for why an invitation is enough to create an
    /// account.
    pub async fn redeem(
        base_url: &str,
        token: &str,
        name: &str,
        email: &str,
        password: &str,
    ) -> CowResult<Self> {
        let base = base_url.trim_end_matches('/').to_string();
        let http = HttpClient::builder().build().map_err(|error| {
            CowError::Config(format!("the HTTP client could not start: {error}"))
        })?;
        check_api_version(&http, &base).await?;
        let response = http
            .post(format!("{base}/api/v1/invites/redeem"))
            .json(&json!({
                "token": token,
                "name": name,
                "email": email,
                "password": password,
            }))
            .send()
            .await
            .map_err(transport)?;
        Self::from_sign_in_body(http, base, response, None).await
    }

    /// Read a sign-in shaped answer into a bound client.
    ///
    /// Sign-in and invitation redemption answer with the same document, so the
    /// part that turns it into a client lives once.
    pub(super) async fn from_sign_in_body(
        http: HttpClient,
        base: String,
        response: reqwest::Response,
        workspace_id: Option<&str>,
    ) -> CowResult<Self> {
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(map_error(status, &body));
        }
        let sign_in: SignInResponse = serde_json::from_value(body)
            .map_err(|error| CowError::Config(format!("unexpected sign-in response: {error}")))?;
        let chosen = match workspace_id {
            Some(id) => sign_in
                .workspaces
                .iter()
                .find(|workspace| workspace.id == id)
                .ok_or_else(|| {
                    CowError::Config("that workspace is not available to this account".into())
                })?,
            None => sign_in.workspaces.first().ok_or_else(|| {
                CowError::Config("this account does not belong to a workspace".into())
            })?,
        };
        Ok(Self {
            http,
            base,
            token: sign_in.token,
            workspace: Workspace {
                id: WorkspaceId(chosen.id.clone()),
                name: chosen.name.clone(),
                created_at: chosen.created_at,
            },
            role: chosen.role,
            grantable_roles: chosen.grantable_roles.clone(),
            user: ClientUser {
                id: cowbot_core::identity::UserId(sign_in.user.id),
                name: sign_in.user.name,
                email: sign_in.user.email,
                avatar: sign_in.user.avatar,
            },
        })
    }

    /// The workspaces this account belongs to, for a picker.
    pub async fn workspaces(
        &self,
        base_url: &str,
        email: &str,
        password: &str,
    ) -> CowResult<Vec<(String, String)>> {
        let base = base_url.trim_end_matches('/');
        let http = HttpClient::new();
        let response = http
            .post(format!("{base}/api/v1/auth/sign-in"))
            .json(&json!({ "email": email, "password": password }))
            .send()
            .await
            .map_err(transport)?;
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(map_error(status, &body));
        }
        let sign_in: SignInResponse = serde_json::from_value(body)
            .map_err(|error| CowError::Config(format!("unexpected sign-in response: {error}")))?;
        Ok(sign_in
            .workspaces
            .into_iter()
            .map(|workspace| (workspace.id, workspace.name))
            .collect())
    }

    pub(super) fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }

    pub(super) fn workspace_path(&self, suffix: &str) -> String {
        format!("/api/v1/workspaces/{}{suffix}", self.workspace.id.0)
    }

    /// One request against the API.
    pub(super) async fn request<T: DeserializeOwned>(
        &self,
        method: Method,
        path: String,
        body: Option<Value>,
    ) -> CowResult<T> {
        let response = self.dispatch(&method, &path, body.as_ref()).await?;
        let status = response.status();
        let value: Value = response.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(map_error(status, &value));
        }
        serde_json::from_value(value)
            .map_err(|error| CowError::Storage(format!("unexpected response shape: {error}")))
    }

    /// Send one request, retrying a read that failed for a transient reason.
    ///
    /// Writes are sent once, because a write the server applied before the
    /// connection broke would be applied twice.
    pub(super) async fn dispatch(
        &self,
        method: &Method,
        path: &str,
        body: Option<&Value>,
    ) -> CowResult<reqwest::Response> {
        send_with_retry(method == Method::GET, || {
            let mut request = self
                .http
                .request(method.clone(), self.url(path))
                .bearer_auth(&self.token);
            if let Some(body) = body {
                request = request.json(body);
            }
            request
        })
        .await
    }

    pub(super) async fn send_empty(&self, method: Method, path: String) -> CowResult<()> {
        self.send_empty_with(method, path, None).await
    }

    /// Send a body and discard the response, for writes the caller does not
    /// need the server's echo of.
    pub(super) async fn send_empty_with(
        &self,
        method: Method,
        path: String,
        body: Option<Value>,
    ) -> CowResult<()> {
        let response = self.dispatch(&method, &path, body.as_ref()).await?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        let value: Value = response.json().await.unwrap_or(Value::Null);
        Err(map_error(status, &value))
    }
}

/// Read `/health` and refuse a server that speaks another API version.
///
/// The answer is the version the server reported, so a caller can log or show
/// it. An unreachable server is the caller's problem to phrase; a reachable
/// server that speaks the wrong protocol is reported here with both numbers,
/// because that is the one failure a user cannot diagnose on their own.
pub(super) async fn check_api_version(http: &HttpClient, base: &str) -> CowResult<u32> {
    let response = send_with_retry(true, || http.get(format!("{base}/health"))).await?;
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(map_error(status, &body));
    }
    let version = body
        .get("api_version")
        .and_then(Value::as_u64)
        .ok_or_else(|| {
            CowError::Config(
                "the server did not report an API version; check that this address runs CowBot \
                 Server"
                    .into(),
            )
        })? as u32;
    if version != API_VERSION {
        return Err(CowError::Config(format!(
            "this CowBot speaks server API version {API_VERSION}, but {base} speaks version \
             {version}. Update the older of the two."
        )));
    }
    Ok(version)
}

/// Send a request, retrying a read that failed for a transient reason.
///
/// A connection that never opened, a timeout, a `5xx`, and an explicit `429`
/// are worth another attempt; a `4xx` that names a problem with the request is
/// not. A write is sent once: the API has no idempotency key, so replaying one
/// the server already applied would apply it twice.
pub(super) async fn send_with_retry<F>(retryable: bool, build: F) -> CowResult<reqwest::Response>
where
    F: Fn() -> reqwest::RequestBuilder,
{
    let mut delay = RETRY_INITIAL;
    let mut attempt = 1;
    loop {
        match build().send().await {
            Ok(response) => {
                let status = response.status();
                let transient = status.is_server_error()
                    || status == StatusCode::TOO_MANY_REQUESTS
                    || status == StatusCode::REQUEST_TIMEOUT;
                if !retryable || !transient || attempt >= RETRY_ATTEMPTS {
                    return Ok(response);
                }
                tracing::debug!(
                    %status,
                    attempt,
                    "retrying a server read after a transient failure"
                );
            }
            Err(error) => {
                let transient = error.is_timeout() || error.is_connect();
                if !retryable || !transient || attempt >= RETRY_ATTEMPTS {
                    return Err(transport(error));
                }
                tracing::debug!(attempt, "retrying a server read after a transport failure");
            }
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(RETRY_MAX);
        attempt += 1;
    }
}

/// Map a transport failure into the client error type.
pub(super) fn transport(error: reqwest::Error) -> CowError {
    if error.is_connect() {
        CowError::Config(format!("the server could not be reached: {error}"))
    } else {
        CowError::Storage(format!("the request failed: {error}"))
    }
}

/// Map an API error body back into a client error.
///
/// The `code` decides the variant, so a caller handling `CowError` sees the
/// same shape it would in local mode.
pub(super) fn map_error(status: StatusCode, body: &Value) -> CowError {
    let code = body
        .get("code")
        .and_then(|code| code.as_str())
        .unwrap_or("");
    let message = body
        .get("message")
        .and_then(|message| message.as_str())
        .unwrap_or("the server returned an error")
        .to_string();
    match status {
        StatusCode::UNAUTHORIZED if code == "invalid_credentials" => CowError::Config(message),
        StatusCode::UNAUTHORIZED => {
            CowError::Config("the session is no longer valid; sign in again".into())
        }
        StatusCode::TOO_MANY_REQUESTS => CowError::RateLimited(message),
        StatusCode::NOT_FOUND => CowError::NotFound(message),
        // A redeem code that expired or was disabled: it existed and is gone,
        // so the message is the whole answer a screen can show.
        StatusCode::GONE => CowError::Config(message),
        StatusCode::FORBIDDEN | StatusCode::CONFLICT | StatusCode::BAD_REQUEST => {
            CowError::Config(message)
        }
        _ => CowError::Storage(message),
    }
}

/// A method that exists only in local mode.
pub(super) fn local_only(what: &str) -> CowError {
    CowError::Config(format!(
        "{what} is not available in server mode; it needs the local runtime"
    ))
}

/// Turn an HTTP base URL into the WebSocket origin the stream lives on.
pub(super) fn socket_base(base: &str) -> String {
    if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = base.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        base.to_string()
    }
}

/// Forward one connected socket into `sender`.
///
/// Returns `false` when the receiver is gone (the UI stopped listening) and
/// `true` when the socket dropped and the caller should reconnect.
pub(super) async fn pump_socket(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    sender: &mpsc::Sender<Event>,
) -> bool {
    use futures::StreamExt;
    while let Some(Ok(message)) = socket.next().await {
        let Ok(text) = message.into_text() else {
            continue;
        };
        let event = match serde_json::from_str::<Event>(&text) {
            Ok(event) => event,
            Err(_) => {
                // A `Resync` notice says the subscriber fell behind. Surface it
                // as a system notice so a screen reloads instead of going
                // quietly stale.
                if let Ok(notice) = serde_json::from_str::<Value>(&text) {
                    if notice.get("type").and_then(|t| t.as_str()) == Some("Resync") {
                        let skipped = notice.get("skipped").and_then(|s| s.as_u64()).unwrap_or(0);
                        tracing::warn!(skipped, "the live stream fell behind");
                        let event = Event::new(EventPayload::SystemNotice {
                            message: format!(
                                "The live stream fell behind and skipped {skipped} events; reload to catch up."
                            ),
                        });
                        if sender.send(event).await.is_err() {
                            return false;
                        }
                    }
                }
                continue;
            }
        };
        if sender.send(event).await.is_err() {
            return false;
        }
    }
    true
}

/// Whether the session behind `token` was rejected rather than the server
/// merely being unreachable.
///
/// A reconnect loop that keeps retrying a revoked token looks like a broken
/// server, so the first failure the server answers for itself is classified
/// here. Only `401` counts: a `5xx` or a timeout is worth retrying.
pub(super) async fn session_rejected(http: &HttpClient, base: &str, token: &str) -> bool {
    let Ok(response) = http
        .get(format!("{base}/api/v1/me"))
        .bearer_auth(token)
        .timeout(Duration::from_secs(10))
        .send()
        .await
    else {
        return false;
    };
    response.status() == StatusCode::UNAUTHORIZED
}
