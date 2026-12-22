//! Process-wide quit/restart guards and shared app views, split from
//! `commands/app.rs` for the source ratchet (ADR-0095).

use super::*;

/// One workspace database offered by the desktop switcher.
#[derive(Debug, Clone, Serialize)]
pub struct WorkspaceView {
    pub database: String,
    pub name: String,
    pub active: bool,
    pub available: bool,
}

/// Refuse a process-wide restart while any window in this process is busy.
///
/// A window only sees its own runs; a restart ends the whole process, so the
/// check spans every profile, including detached automation work.
pub(crate) fn ensure_idle(app: &AppHandle) -> Result<(), String> {
    if crate::shell::work_in_flight(app) {
        return Err(
            "Wait for tasks, replies and automations in all open profiles to finish.".into(),
        );
    }
    Ok(())
}

pub(crate) fn restart_if_idle(app: &AppHandle) -> Result<(), String> {
    ensure_idle(app)?;
    app.restart()
}

pub(crate) fn ensure_no_running_tasks(state: &Session) -> Result<(), String> {
    if state.work_in_flight() {
        return Err(
            "Wait for running tasks and replies to finish before changing workspaces.".to_string(),
        );
    }
    ensure_idle(&state.app())
}

/// A server connection as the settings view sees it.
///
/// The token never crosses this boundary; the view only learns which account
/// and workspace are connected, so a screenshot or a log of the settings page
/// cannot leak a session.
#[derive(Debug, Clone, Serialize)]
pub struct ServerView {
    /// `local` or `server`: which backend this device opens.
    pub mode: String,
    /// Absolute origin of the saved connection, when one exists.
    pub base_url: Option<String>,
    /// Account that signed in, when one did.
    pub email: Option<String>,
    /// Workspace this device is bound to on that server.
    pub workspace_id: Option<String>,
    pub workspace_name: Option<String>,
    /// The account's wallet on the connected server, so Settings → Server can
    /// show it without a second call (ADR-0077).
    pub credit: Option<cowbot_client::CreditView>,
}

pub(crate) fn server_view(config: &config::AppConfig) -> ServerView {
    ServerView {
        mode: backend_name(config.backend).to_string(),
        base_url: config.server.as_ref().map(|saved| saved.base_url.clone()),
        email: config.server.as_ref().map(|saved| saved.email.clone()),
        workspace_id: config
            .server
            .as_ref()
            .map(|saved| saved.workspace_id.clone()),
        workspace_name: config
            .server
            .as_ref()
            .map(|saved| saved.workspace_name.clone()),
        // Filled by `get_server_settings` from the live client; the saved
        // configuration holds no money figure that could go stale.
        credit: None,
    }
}

/// The stored name of a backend mode, as the frontend sees it.
pub(crate) fn backend_name(backend: config::BackendMode) -> &'static str {
    match backend {
        config::BackendMode::Local => "local",
        config::BackendMode::Server => "server",
    }
}
