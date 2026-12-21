//! Command group extracted from `commands.rs` (ADR-0095).

use super::*;

#[tauri::command]
pub async fn get_server_settings(state: Session) -> Result<ServerView, String> {
    let mut view = server_view(&load_config(&state)?);
    // A wallet belongs to the live connection, not to the saved file: a
    // deployment that charges nothing reports `can_call: true` and the screen
    // hides the credits panel. A failed read leaves it `None` rather than
    // failing the whole settings page.
    if let Some(client) = state.server_client.as_deref() {
        view.credit = client.credit(1, 0).await.ok().map(|page| page.credit);
    }
    Ok(view)
}

/// One workspace the signed-in account can enter, for the sign-in picker.
#[derive(Debug, Clone, Serialize)]
pub struct ServerWorkspaceView {
    pub id: String,
    pub name: String,
    /// What this account may do in it, so the picker can say so and the member
    /// panel knows what the newly opened workspace will allow.
    pub role: Role,
}

/// The account and workspaces a sign-in would open, before anything is saved.
#[derive(Debug, Clone, Serialize)]
pub struct ServerProbe {
    pub workspaces: Vec<ServerWorkspaceView>,
}

/// Reach a server and sign in without changing where this device points.
///
/// Used by the settings form to list the account's workspaces before the user
/// chooses one, and by "Test connection" when a session is already saved. It
/// never writes the configuration, so a failed attempt leaves the open
/// workspace exactly as it was.
#[tauri::command]
pub async fn probe_server(
    base_url: String,
    email: String,
    password: String,
) -> Result<ServerProbe, String> {
    let base_url = config::normalize_base_url(&base_url)?;
    if email.trim().is_empty() || password.is_empty() {
        return Err("Enter the email and password for the server account.".to_string());
    }
    let client = cowbot_client::RemoteClient::sign_in(&base_url, email.trim(), &password, None)
        .await
        .map_err(|error| error.to_string())?;
    let workspaces = client
        .account_workspaces()
        .await
        .map_err(|error| error.to_string())?;
    Ok(ServerProbe {
        workspaces: workspaces
            .into_iter()
            .map(|workspace| ServerWorkspaceView {
                id: workspace.id,
                name: workspace.name,
                role: workspace.role,
            })
            .collect(),
    })
}

/// Sign in to a server, save the connection, and restart into it.
#[tauri::command]
pub async fn connect_server(
    app: AppHandle,
    state: Session,
    base_url: String,
    email: String,
    password: String,
    workspace_id: String,
) -> Result<(), String> {
    ensure_no_running_tasks(&state)?;
    let base_url = config::normalize_base_url(&base_url)?;
    if email.trim().is_empty() || password.is_empty() {
        return Err("Enter the email and password for the server account.".to_string());
    }
    if workspace_id.trim().is_empty() {
        return Err("Choose a workspace to open.".to_string());
    }

    // Sign in first: a server that refuses the account must not leave the
    // device pointed at a workspace it cannot open.
    let client = cowbot_client::RemoteClient::sign_in(
        &base_url,
        email.trim(),
        &password,
        Some(workspace_id.trim()),
    )
    .await
    .map_err(|error| error.to_string())?;
    let session = client.session().await.map_err(|error| error.to_string())?;

    let mut config = load_config(&state)?;
    config.backend = config::BackendMode::Server;
    config.server = Some(config::ServerConnection {
        base_url,
        email: session.user.email.clone(),
        workspace_id: session.workspace.id.0.clone(),
        workspace_name: session.workspace.name.clone(),
        token: client.token().to_string(),
    });
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))?;
    app.restart();
}

/// Join a server by redeeming an invitation, creating the account if needed.
///
/// The counterpart of `connect_server` for someone who has never signed in: the
/// invitation is the credential, so there is no password to sign in with first
/// (ADR-0066). On success the connection is saved and the app restarts into it,
/// exactly as signing in does — the session the server issued is the same kind.
#[tauri::command]
pub async fn redeem_invite(
    app: AppHandle,
    state: Session,
    base_url: String,
    invite_token: String,
    name: String,
    email: String,
    password: String,
) -> Result<(), String> {
    ensure_no_running_tasks(&state)?;
    let base_url = config::normalize_base_url(&base_url)?;
    if invite_token.trim().is_empty() {
        return Err("Enter the invitation code you were given.".to_string());
    }
    if name.trim().is_empty() || email.trim().is_empty() || password.is_empty() {
        return Err("Enter your name, email, and a password.".to_string());
    }

    // Nothing is written until the server has accepted the code, so a wrong or
    // expired one leaves this device pointed where it was.
    let client = cowbot_client::RemoteClient::redeem(
        &base_url,
        invite_token.trim(),
        name.trim(),
        email.trim(),
        &password,
    )
    .await
    .map_err(|error| error.to_string())?;
    let session = client.session().await.map_err(|error| error.to_string())?;

    let mut config = load_config(&state)?;
    config.backend = config::BackendMode::Server;
    config.server = Some(config::ServerConnection {
        base_url,
        email: session.user.email.clone(),
        workspace_id: session.workspace.id.0.clone(),
        workspace_name: session.workspace.name.clone(),
        token: client.token().to_string(),
    });
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))?;
    app.restart();
}

/// One of the account's server workspaces, for switching without signing in
/// again.
#[tauri::command]
pub async fn list_server_workspaces(state: Session) -> Result<Vec<ServerWorkspaceView>, String> {
    let Some(client) = state.server_client.clone() else {
        return Err("This device is not connected to a server.".to_string());
    };
    let workspaces = client
        .account_workspaces()
        .await
        .map_err(|error| error.to_string())?;
    Ok(workspaces
        .into_iter()
        .map(|workspace| ServerWorkspaceView {
            id: workspace.id,
            name: workspace.name,
            role: workspace.role,
        })
        .collect())
}

/// Open a different workspace on the saved server account.
#[tauri::command]
pub async fn switch_server_workspace(
    app: AppHandle,
    state: Session,
    workspace_id: String,
) -> Result<(), String> {
    ensure_no_running_tasks(&state)?;
    let mut config = load_config(&state)?;
    let Some(saved) = config.server.as_mut() else {
        return Err("This device is not connected to a server.".to_string());
    };
    if saved.workspace_id == workspace_id {
        return Err("That workspace is already open.".to_string());
    }
    // Confirm the account may still enter it, and learn its current name.
    let client =
        cowbot_client::RemoteClient::resume(&saved.base_url, &saved.token, Some(&workspace_id))
            .await
            .map_err(|error| error.to_string())?;
    let session = client.session().await.map_err(|error| error.to_string())?;
    saved.workspace_id = session.workspace.id.0.clone();
    saved.workspace_name = session.workspace.name.clone();
    config::save(&state.config_path, &config).map_err(|error| error.to_string())?;
    app.restart();
}

/// Stop using a server and restart into the local workspace.
///
/// The saved connection is kept, so switching back does not ask for the
/// password again; only `disconnect_server` forgets it.
#[tauri::command]
pub fn use_local_backend(app: AppHandle, state: Session) -> Result<(), String> {
    ensure_no_running_tasks(&state)?;
    let mut config = load_config(&state)?;
    config.backend = config::BackendMode::Local;
    config::save(&state.config_path, &config).map_err(|error| error.to_string())?;
    app.restart();
}

/// Forget the saved session and restart into the local workspace.
#[tauri::command]
pub fn disconnect_server(app: AppHandle, state: Session) -> Result<(), String> {
    ensure_no_running_tasks(&state)?;
    let mut config = load_config(&state)?;
    config.backend = config::BackendMode::Local;
    config.server = None;
    config::save(&state.config_path, &config).map_err(|error| error.to_string())?;
    app.restart();
}

#[tauri::command]
pub fn list_workspaces(state: Session) -> Result<Vec<WorkspaceView>, String> {
    let config = load_config(&state)?;
    // "Active" is this window's profile, not the one the next launch opens: with
    // several windows open the stored choice belongs to the main window, and a
    // profile is current for the window that shows it (ADR-0089).
    let active = if config.open_profiles_in_windows {
        state.active_database.clone()
    } else {
        config
            .active_workspace_database
            .clone()
            .unwrap_or_else(|| config::DEFAULT_DATABASE.to_string())
    };

    Ok(config
        .workspaces
        .iter()
        .map(|entry| WorkspaceView {
            database: entry.database.clone(),
            name: entry.name.clone(),
            active: entry.database == active,
            available: config::resolve_database_path(&state.database_dir, &entry.database)
                .map(|path| path.exists())
                .unwrap_or(false),
        })
        .collect())
}

/// Switch to another local workspace database and restart the app.
#[tauri::command]
pub async fn switch_workspace(
    state: Session,
    app: AppHandle,
    database: String,
) -> Result<(), String> {
    let path = config::resolve_database_path(&state.database_dir, &database)?;
    if !path.exists() {
        return Err("Workspace database was not found.".to_string());
    }

    // With profile windows on, a switch is another window and only this
    // window's own runs matter for it — which they do not, because nothing here
    // restarts. Restarting would end the work this device is showing in the
    // profile it is in, which is the one thing the switch exists to avoid
    // (ADR-0089).
    if load_config(&state)?.open_profiles_in_windows {
        open_profile_window(state, database).await?;
        return Ok(());
    }

    ensure_no_running_tasks(&state)?;
    let mut config = load_config(&state)?;
    config.active_workspace_database = Some(database);
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))?;

    app.restart();
}

/// Whether opening another local profile opens it in its own window.
///
/// Device-wide and off by default (ADR-0089): with it off, choosing a profile
/// restarts CowBot into it, which is the behaviour every existing installation
/// has. Read by the profile picker, which picks between the two switch commands.
#[tauri::command]
pub fn get_open_profiles_in_windows(state: Session) -> Result<bool, String> {
    Ok(load_config(&state)?.open_profiles_in_windows)
}

/// Persist whether profiles open in their own windows.
#[tauri::command]
pub fn set_open_profiles_in_windows(state: Session, enabled: bool) -> Result<(), String> {
    let mut config = load_config(&state)?;
    config.open_profiles_in_windows = enabled;
    if !enabled {
        // Turning the switch off is a promise that the next profile switch keeps
        // one window, so the profile windows still open are closed with it. The
        // stored entries go in the same write, or the next launch would restore
        // the windows this setting just ruled out.
        config.secondary_windows.clear();
    }
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))?;
    if !enabled {
        close_profile_windows(&state.app());
    }
    Ok(())
}

/// Every profile database a window has open.
#[tauri::command]
pub fn list_open_profile_windows(state: Session) -> Result<Vec<String>, String> {
    Ok(state.sessions().open_databases())
}

/// Open a local profile in its own window, or focus the window already showing
/// it.
///
/// Returns `true` when a window was created and `false` when an existing one
/// was focused, which is the answer the picker needs to say what happened. The
/// profile is opened before its window exists, so a window never appears only
/// to show a failure.
#[tauri::command]
pub async fn open_profile_window(state: Session, database: String) -> Result<bool, String> {
    let sessions = state.sessions();
    let paths = DevicePaths {
        data_dir: sessions.paths().data_dir.clone(),
        database_dir: sessions.paths().database_dir.clone(),
        config_path: sessions.paths().config_path.clone(),
        skins_path: sessions.paths().skins_path.clone(),
    };
    let path = config::resolve_database_path(&paths.database_dir, &database)?;
    if !path.exists() {
        return Err("Workspace database was not found.".to_string());
    }

    // A profile that is already open stays a single window: a second window over
    // one SQLite file would show one conversation list twice and make each
    // window's background work write over the other's idea of it.
    if let Some(label) = sessions.window_for_database(&database) {
        crate::shell::reveal_window(&state.app(), &label);
        return Ok(false);
    }

    // The runtime is installed before the window exists. A webview that loads
    // and asks for its session in the few milliseconds a window takes to appear
    // must find one; otherwise its first command is a refusal it would show on
    // screen.
    let label = sessions.next_profile_label();
    let session = sessions::build_local_session(&paths, &database).await?;
    let title = session_title(&session, &database).await;
    let session = sessions.install(&label, session);
    sessions::install_window_tasks(&state.app(), &label, session);

    let window = match build_profile_window(&state.app(), &label, None) {
        Ok(window) => window,
        Err(error) => {
            // A label no window ever used must not stay in the registry, or a
            // later window could inherit a client with no window behind it.
            sessions.close(&label);
            return Err(error);
        }
    };
    let _ = window.set_title(&title);
    sessions::remember_secondary_window(
        &paths,
        &label,
        &database,
        sessions::WindowBounds::of(&window),
    );
    sessions::remember_workspace(&paths, &database, &title);
    if let Err(error) = window.show() {
        sessions.close(&label);
        let _ = window.close();
        return Err(error.to_string());
    }
    let _ = window.set_focus();
    Ok(true)
}

/// The name a profile window's title bar shows: the profile's own name.
///
/// A window is told apart from the others by the profile it shows, which is the
/// name the user gave it when creating or importing it (ADR-0084).
pub(crate) async fn session_title(session: &WindowSession, database: &str) -> String {
    match session.client.session().await {
        Ok(current) => current.workspace.name,
        Err(_) => database.to_string(),
    }
}

/// Create one profile window, hidden until its runtime is installed.
///
/// It shares the main window's chrome so it looks like the same application, and
/// it is named `profile-<n>`, the pattern the capability lists.
pub(crate) fn build_profile_window(
    app: &AppHandle,
    label: &str,
    remembered: Option<&config::SecondaryWindow>,
) -> Result<tauri::WebviewWindow, String> {
    let mut config = app
        .config()
        .app
        .windows
        .first()
        .cloned()
        .ok_or_else(|| "the application has no window configuration to copy".to_string())?;
    config.label = label.to_string();
    config.title = "CowBot".to_string();
    config.visible = false;
    config.center = true;
    config.x = None;
    config.y = None;
    if let Some(entry) = remembered {
        if let (Some(width), Some(height)) = (entry.width, entry.height) {
            config.width = width;
            config.height = height;
        }
        config.x = entry.x;
        config.y = entry.y;
    }

    tauri::WebviewWindowBuilder::from_config(app, &config)
        .map_err(|error| error.to_string())?
        .build()
        .map_err(|error| error.to_string())
}

/// The device-wide paths, copied out of the registry for one operation.
pub(crate) fn device_paths(sessions: &sessions::Sessions) -> DevicePaths {
    DevicePaths {
        data_dir: sessions.paths().data_dir.clone(),
        database_dir: sessions.paths().database_dir.clone(),
        config_path: sessions.paths().config_path.clone(),
        skins_path: sessions.paths().skins_path.clone(),
    }
}

/// Create a remembered profile window and show it.
///
/// Called from a background task, so the window itself is built on the main
/// thread; this function only queues it and logs a window that cannot be shown.
pub(crate) fn show_profile_window(app: &AppHandle, entry: &config::SecondaryWindow, title: &str) {
    let handle = app.clone();
    let entry = entry.clone();
    let title = title.to_string();
    let queued = app.run_on_main_thread(move || {
        let handle = handle.clone();
        let entry = entry.clone();
        let title = title.clone();
        match build_profile_window(&handle, &entry.label, Some(&entry)) {
            Ok(window) => {
                let _ = window.set_title(&title);
                if let Err(error) = window.show() {
                    eprintln!("warning: a profile window could not be shown: {error}");
                }
            }
            Err(error) => {
                eprintln!(
                    "warning: profile window '{}' could not be created: {error}",
                    entry.label
                );
                let sessions = handle.state::<sessions::Sessions>();
                sessions::forget_secondary_window(sessions.paths(), &entry.label);
            }
        }
    });
    if let Err(error) = queued {
        eprintln!("warning: a profile window could not be queued: {error}");
    }
}

/// Close a profile window.
///
/// Refused while that window is executing a task or answering a message: the
/// work runs in this process and would be lost with the window. The main window
/// and a window that is not a profile are refused too.
#[tauri::command]
pub fn close_profile_window(state: Session, label: String) -> Result<(), String> {
    if label == sessions::MAIN_LABEL {
        return Err("The main window cannot be closed from here.".to_string());
    }
    let sessions = state.sessions();
    let Some(session) = sessions.get(&label) else {
        return Err("This window has no profile open.".to_string());
    };
    if session.work_in_flight() {
        return Err(
            "This profile is still running a task or answering a message. Stop it before closing \
             the window."
                .to_string(),
        );
    }
    if let Some(window) = state.app().get_webview_window(&label) {
        window.close().map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Close every profile window, for switching the feature off.
pub(crate) fn close_profile_windows(app: &AppHandle) {
    let Some(sessions) = app.try_state::<sessions::Sessions>() else {
        return;
    };
    let labels: Vec<String> = sessions
        .open_windows()
        .into_iter()
        .map(|(label, _)| label)
        .filter(|label| label != sessions::MAIN_LABEL)
        .collect();
    for label in labels {
        if let Some(window) = app.get_webview_window(&label) {
            let _ = window.close();
        }
    }
}

/// Append the package extension when the save dialog returns a bare name.
pub(crate) fn package_output_path(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Choose where to save the package.".to_string());
    }

    let mut path = PathBuf::from(trimmed);
    let has_extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.eq_ignore_ascii_case("cowpkg"))
        .unwrap_or(false);
    if !has_extension {
        path.set_extension("cowpkg");
    }
    Ok(path)
}

pub(crate) fn remove_database_files(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
}
