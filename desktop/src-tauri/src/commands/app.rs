//! Command group extracted from `commands.rs` (ADR-0095).

use super::*;

/// What the frontend needs to decide before the workspace opens.
#[tauri::command]
pub fn get_startup_status(state: State<'_, startup::StartupState>) -> startup::StartupStatus {
    state.status()
}

/// The user's answer to a startup question.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum StartupAction {
    /// Copy the database, then apply the pending migrations.
    UpgradeWithBackup,
    /// Replace the database with one of the reported backups.
    Restore { backup: String },
    /// Move the database aside and open an empty workspace.
    Fresh,
    /// Try the saved server again after a connection failure.
    Retry,
    /// Switch this device back to its local workspace.
    GoLocal,
}

/// Apply a startup decision and open the workspace when it becomes possible.
#[tauri::command]
pub async fn resolve_startup(
    app: AppHandle,
    state: State<'_, startup::StartupState>,
    action: StartupAction,
) -> Result<startup::StartupStatus, String> {
    if app
        .try_state::<sessions::Sessions>()
        .map(|sessions| sessions.get(sessions::MAIN_LABEL).is_some())
        .unwrap_or(false)
    {
        return Ok(startup::StartupStatus::Ready);
    }

    match action {
        StartupAction::UpgradeWithBackup => {
            let startup::StartupStatus::Upgrade { backup, .. } = state.status() else {
                return Err("This workspace does not need an upgrade.".to_string());
            };
            startup::backup_database(&state.db_path, Path::new(&backup))
                .map_err(|error| format!("failed to back up the database: {error}"))?;

            // Opening the database applies the migrations; inspecting first
            // would still report the old schema version.
            return open_workspace(&app, &state).await;
        }
        StartupAction::Restore { backup } => {
            startup::restore_from(Path::new(&backup), &state.db_path, &state.database_dir).await?;
        }
        StartupAction::Fresh => {
            startup::start_fresh(&state.db_path)?;
        }
        // A server that could not be opened is retried as it stands, or the
        // device is pointed back at its local workspace; there is no local
        // database to upgrade or replace in that state.
        StartupAction::Retry => {
            return open_workspace(&app, &state).await;
        }
        StartupAction::GoLocal => {
            let mut config = config::load(&state.config_path)
                .map_err(|error| format!("failed to read the configuration: {error}"))?;
            config.backend = config::BackendMode::Local;
            config::save(&state.config_path, &config)
                .map_err(|error| format!("failed to write the configuration: {error}"))?;
            // `finish` reads the configuration again, so opening now lands in
            // the local workspace instead of the unreachable server.
            return open_workspace(&app, &state).await;
        }
    }

    let next = startup::inspect(&state.db_path, &state.database_dir).await;
    state.set_status(next.clone());
    if next.is_ready() {
        return open_workspace(&app, &state).await;
    }
    Ok(next)
}

/// Finish startup and report what the window should show next.
pub(crate) async fn open_workspace(
    app: &AppHandle,
    state: &startup::StartupState,
) -> Result<startup::StartupStatus, String> {
    match crate::finish(app).await {
        Ok(()) => {
            state.set_status(startup::StartupStatus::Ready);
            Ok(startup::StartupStatus::Ready)
        }
        Err(error) => {
            crate::mark_failed(app, &error);
            Ok(state.status())
        }
    }
}

/// Close the app from the startup screen.
#[tauri::command]
pub fn quit_app(app: AppHandle) {
    app.exit(0);
}

/// Set the tray menu's labels to the interface language.
///
/// The shell cannot read the interface locale, so the window reports it. Only
/// the text changes: a tray menu cannot be replaced on Linux once it is set.
#[tauri::command]
pub fn set_tray_labels(app: AppHandle, open: String, quit: String) -> Result<(), String> {
    let Some(handles) = app.try_state::<crate::shell::TrayHandles>() else {
        // A tray that failed to build is not an error the window can act on.
        return Ok(());
    };
    handles
        .open
        .set_text(open)
        .and_then(|()| handles.quit.set_text(quit))
        .map_err(|error| error.to_string())
}

/// Whether closing the window hides CowBot instead of quitting.
#[tauri::command]
pub fn get_close_to_tray(state: Session) -> Result<bool, String> {
    Ok(load_config(&state)?.close_to_tray)
}

/// Persist whether closing the window hides CowBot instead of quitting.
#[tauri::command]
pub fn set_close_to_tray(state: Session, enabled: bool) -> Result<(), String> {
    crate::shell::set_close_to_tray(&state.config_path, enabled)
}

/// Whether a settled run or a waiting approval raises a system notification.
#[tauri::command]
pub fn get_notifications_enabled(state: Session) -> Result<bool, String> {
    Ok(load_config(&state)?.notifications_enabled)
}

/// Persist whether CowBot raises system notifications while it is hidden.
#[tauri::command]
pub fn set_notifications_enabled(state: Session, enabled: bool) -> Result<(), String> {
    let mut config = load_config(&state)?;
    config.notifications_enabled = enabled;
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))
}

/// The device-local notification sound (ADR-0093): `default`, `silent`,
/// `ping`, `pop`, or `chime`.
#[tauri::command]
pub fn get_notifications_sound(state: Session) -> Result<String, String> {
    Ok(load_config(&state)?.notifications_sound)
}

/// Persist the notification sound choice.
#[tauri::command]
pub fn set_notifications_sound(state: Session, sound: String) -> Result<(), String> {
    let trimmed = sound.trim().to_ascii_lowercase();
    if !matches!(
        trimmed.as_str(),
        "default" | "silent" | "ping" | "pop" | "chime"
    ) {
        return Err(format!("unknown notification sound '{sound}'"));
    }
    let mut config = load_config(&state)?;
    config.notifications_sound = trimmed;
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))
}

/// Point the app at another folder for workspace databases and restart.
#[tauri::command]
pub fn set_database_directory(
    app: AppHandle,
    state: State<'_, startup::StartupState>,
    path: String,
) -> Result<(), String> {
    let folder = PathBuf::from(path.trim());
    if !folder.is_absolute() {
        return Err("Choose an absolute folder.".to_string());
    }
    std::fs::create_dir_all(&folder)
        .map_err(|error| format!("failed to create {}: {error}", folder.display()))?;
    if !folder.is_dir() {
        return Err(format!("{} is not a folder.", folder.display()));
    }

    // Fail here rather than at the next launch when the folder is read-only.
    let probe = folder.join(".cowbot-write-test");
    std::fs::write(&probe, b"")
        .map_err(|error| format!("{} is not writable: {error}", folder.display()))?;
    let _ = std::fs::remove_file(&probe);

    let mut config = config::load(&state.config_path).unwrap_or_default();
    config.database_dir = Some(folder.to_string_lossy().into_owned());
    config.active_workspace_database = None;
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))?;
    app.restart();
}

#[tauri::command]
pub fn get_onboarding_state(state: Session) -> Result<OnboardingState, String> {
    let config = load_config(&state)?;
    Ok(onboarding_state(&config, &state))
}

/// Mark the guided first-run setup as completed or skipped.
#[tauri::command]
pub fn complete_onboarding(state: Session) -> Result<OnboardingState, String> {
    let mut config = load_config(&state)?;
    config.onboarding_completed = true;
    let config = persist_config(&state, config)?;
    Ok(onboarding_state(&config, &state))
}

/// Build version, update-check preference, and backend shown in Settings.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub version: String,
    pub auto_check_updates: bool,
    /// Schema version of the workspace database this build provides.
    pub database_schema: i64,
    /// `local` or `server`: which backend this device opened. Operations that
    /// need this machine hide themselves when it is `server` (ADR-0053).
    pub backend: String,
}

#[tauri::command]
pub fn get_app_info(app: AppHandle, state: Session) -> Result<AppInfo, String> {
    let auto_check_updates = load_config(&state)?.auto_check_updates;
    Ok(AppInfo {
        version: app.package_info().version.to_string(),
        auto_check_updates,
        database_schema: cowbot_client::latest_database_schema_version(),
        backend: backend_name(state.backend).to_string(),
    })
}

/// Persist whether CowBot checks for updates when it starts.
#[tauri::command]
pub fn set_auto_check_updates(state: Session, enabled: bool) -> Result<(), String> {
    let mut config = load_config(&state)?;
    config.auto_check_updates = enabled;
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))
}

/// The stored interface locale preference, or `None` to follow the system.
#[tauri::command]
pub fn get_ui_locale(state: Session) -> Result<Option<String>, String> {
    Ok(load_config(&state)?.ui_locale)
}

/// Persist the interface locale preference.
///
/// The backend stores the value without interpreting it; the frontend owns the
/// locale registry and falls back to the system language for unknown values.
#[tauri::command]
pub fn set_ui_locale(state: Session, locale: String) -> Result<(), String> {
    let locale = locale.trim();
    if locale.is_empty() || locale.len() > 35 {
        return Err("Unsupported interface locale.".to_string());
    }
    let mut config = load_config(&state)?;
    config.ui_locale = Some(locale.to_string());
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))
}

/// Whether agent names show a `bot` tag in the interface.
#[tauri::command]
pub fn get_show_agent_bot_tags(state: Session) -> Result<bool, String> {
    Ok(load_config(&state)?.show_agent_bot_tags)
}

/// Persist whether agent names show a `bot` tag in the interface.
#[tauri::command]
pub fn set_show_agent_bot_tags(state: Session, enabled: bool) -> Result<(), String> {
    let mut config = load_config(&state)?;
    config.show_agent_bot_tags = enabled;
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))
}

/// The saved skin and mode, plus every custom skin this device holds.
///
/// The backend only stores the values; the frontend owns the skin catalogue and
/// falls back to the CowBot skin for an id this build does not ship, so an older
/// configuration or a skin from a newer build never leaves the window unskinned.
#[derive(Debug, Clone, Serialize)]
pub struct AppearanceView {
    pub mode: String,
    pub active_skin: String,
    pub custom_skins: Vec<skins::CustomSkin>,
}

#[tauri::command]
pub fn get_appearance(state: Session) -> Result<AppearanceView, String> {
    let config = load_config(&state)?;
    let mode = config
        .appearance_mode
        .unwrap_or_else(|| "system".to_string());
    let custom_skins = skins::load(&state.skins_path);
    let active_skin = config
        .active_skin
        .filter(|id| {
            skins::BUILTIN_SKINS.contains(&id.as_str())
                || custom_skins.iter().any(|skin| &skin.id == id)
        })
        .unwrap_or_else(|| "cowbot".to_string());
    Ok(AppearanceView {
        mode,
        active_skin,
        custom_skins,
    })
}

/// Persist the light / dark / system mode.
#[tauri::command]
pub fn set_appearance_mode(state: Session, mode: String) -> Result<(), String> {
    let mode = mode.trim();
    if !matches!(mode, "light" | "dark" | "system") {
        return Err("Unsupported appearance mode.".to_string());
    }
    let mut config = load_config(&state)?;
    config.appearance_mode = Some(mode.to_string());
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))
}

/// Persist the active skin id.
#[tauri::command]
pub fn set_active_skin(state: Session, id: String) -> Result<(), String> {
    let id = id.trim();
    if !skins::exists(&state.skins_path, id) {
        return Err("Unsupported skin.".to_string());
    }
    let mut config = load_config(&state)?;
    config.active_skin = Some(id.to_string());
    config::save(&state.config_path, &config)
        .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))
}

/// Add or replace a custom skin.
#[tauri::command]
pub fn upsert_custom_skin(state: Session, skin: skins::CustomSkin) -> Result<(), String> {
    skins::upsert(&state.skins_path, skin)
}

/// Remove a custom skin.
///
/// If it was the active skin the selection moves back to CowBot, so the window
/// never points at a skin that is no longer there.
#[tauri::command]
pub fn delete_custom_skin(state: Session, id: String) -> Result<(), String> {
    skins::remove(&state.skins_path, &id)?;
    let mut config = load_config(&state)?;
    if config.active_skin.as_deref() == Some(id.as_str()) {
        config.active_skin = Some("cowbot".to_string());
        config::save(&state.config_path, &config)
            .map_err(|error| format!("failed to write {}: {error}", state.config_path.display()))?;
    }
    Ok(())
}

/// Parse and validate a `.cowskin` document without storing it.
///
/// Dragged files arrive as text and go through this same check, so a file from
/// another user crosses exactly one trust boundary whichever way it was opened.
#[tauri::command]
pub fn parse_skin_text(text: String) -> Result<skins::CustomSkin, String> {
    skins::parse_document(&text)
}

/// Read a `.cowskin` file and store the skin in it.
#[tauri::command]
pub fn import_skin_file(state: Session, path: String) -> Result<skins::CustomSkin, String> {
    let skin = skins::read_file(Path::new(&path))?;
    skins::upsert(&state.skins_path, skin.clone())?;
    Ok(skin)
}

/// Write a stored skin to `path` as a `.cowskin` document.
#[tauri::command]
pub fn export_skin_file(state: Session, id: String, path: String) -> Result<(), String> {
    let skin = skins::load(&state.skins_path)
        .into_iter()
        .find(|skin| skin.id == id)
        .ok_or_else(|| "Unknown skin.".to_string())?;
    skins::write_file(Path::new(&path), &skin)
}

/// Restart the app so an installed update takes effect.
#[tauri::command]
pub fn restart_app(app: AppHandle) {
    app.restart();
}

/// One workspace database offered by the desktop switcher.
#[derive(Debug, Clone, Serialize)]
pub struct WorkspaceView {
    pub database: String,
    pub name: String,
    pub active: bool,
    pub available: bool,
}

pub(crate) fn ensure_no_running_tasks(state: &WindowSession) -> Result<(), String> {
    let running = state.running.lock();
    if !running.is_empty() {
        return Err("Wait for running tasks to finish before changing workspaces.".to_string());
    }
    drop(running);

    let replies = state.replies.lock();
    if replies.is_empty() {
        Ok(())
    } else {
        Err(
            "Wait for agents to finish answering in channels before changing workspaces."
                .to_string(),
        )
    }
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
