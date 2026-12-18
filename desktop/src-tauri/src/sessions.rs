//! One runtime per window (ADR-0089, issue #327).
//!
//! Tauri resolves `State<T>` through the app manager, so a managed type is
//! global: two windows cannot each manage their own `AppState`. This module
//! keeps the map instead. A command takes [`Session`] as an argument; the
//! extractor resolves the calling window's label and hands back that window's
//! runtime — its client, its tools, its model, and its own running work — or a
//! typed refusal when the window has not opened a profile yet.
//!
//! Two things stay device-wide because they describe the machine rather than a
//! profile: `config.json` (model providers, the skin, the window switches) and
//! the tray. Everything a turn touches belongs to one window. A provider change
//! is therefore applied to every open window, while a conversation, agent,
//! memory entry, task, or approval lives in exactly one.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use cowbot_client::{Client, EventStream, LocalClient, RemoteClient};
use cowbot_llm::LlmProvider;
use cowbot_tools::ToolRegistry;
use parking_lot::{Mutex, RwLock};
use tauri::ipc::{CommandArg, CommandItem, InvokeError};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

use crate::{config, notify, rooted_tools, ModelRuntime};

/// The label of the window the application starts with.
pub const MAIN_LABEL: &str = "main";

/// Prefix of the labels profile windows are given.
///
/// `capabilities/default.json` lists the same pattern; a window Tauri cannot
/// find a capability for is refused every command, so the two live together.
pub const PROFILE_WINDOW_PREFIX: &str = "profile-";

/// A window's runtime, as the commands see it.
pub struct WindowSession {
    /// The active transport: local SQLite or a remote server.
    pub client: Arc<dyn Client>,
    /// The same client when it is local, for file, worktree, and crew
    /// operations that only the in-process runtime can do.
    pub local_client: Option<Arc<LocalClient>>,
    /// The server client when this window opened a server workspace, so the
    /// settings view can read the account's workspaces and report what changed.
    pub server_client: Option<Arc<RemoteClient>>,
    /// Where this window's data comes from.
    pub backend: config::BackendMode,
    pub tools: ToolRegistry,
    /// Active model provider; replaced when the user switches providers.
    pub model: RwLock<ModelRuntime>,
    /// Path of the device's `config.json`, shared by every window.
    pub config_path: PathBuf,
    /// Path of the custom skin store beside `config.json`.
    pub skins_path: PathBuf,
    /// Folder chosen for workspace databases.
    pub database_dir: PathBuf,
    /// Absolute path of the open workspace database.
    pub database_path: PathBuf,
    /// Workspace database name, or the server workspace id in server mode.
    pub active_database: String,
    /// Task ids with a crew currently executing in this window.
    pub running: Arc<Mutex<HashSet<String>>>,
    /// Message ids with a channel turn currently executing in this window.
    pub replies: Arc<Mutex<HashSet<String>>>,
}

impl WindowSession {
    /// Snapshot the provider handle and model name for one crew run.
    pub fn runtime_model(&self) -> (Arc<dyn LlmProvider>, String) {
        let runtime = self.model.read();
        (runtime.llm.clone(), runtime.model.clone())
    }

    /// Whether the active model is a real remote provider.
    pub fn uses_remote_model(&self) -> bool {
        self.model.read().remote
    }

    /// Adopt a provider configuration that changed on this device.
    pub fn apply_config(&self, config: &config::AppConfig) {
        let resolved = config::resolve_active(config);
        let llm = config::build_provider(&resolved);
        let remote = matches!(resolved.kind, config::ProviderKind::Remote(_));
        let mut runtime = self.model.write();
        runtime.model = resolved.model;
        runtime.llm = llm;
        runtime.remote = remote;
    }

    /// Whether a crew run or channel turn is still executing in this window.
    pub fn work_in_flight(&self) -> bool {
        !self.running.lock().is_empty()
            || !self.replies.lock().is_empty()
            || self
                .local_client
                .as_ref()
                .is_some_and(|client| client.automation_work_in_flight())
    }
}

/// Device-wide paths every window resolves against.
#[derive(Clone)]
pub struct DevicePaths {
    pub data_dir: PathBuf,
    pub database_dir: PathBuf,
    pub config_path: PathBuf,
    pub skins_path: PathBuf,
}

/// Every window's runtime, plus the paths that are the same for all of them.
pub struct Sessions {
    paths: DevicePaths,
    // Serialize profile selection through window creation, including restoration.
    // Ordinary commands still use the short-lived synchronous registry lock.
    pub opening: Arc<tokio::sync::Mutex<()>>,
    open: Mutex<HashMap<String, Arc<WindowSession>>>,
}

impl Sessions {
    pub fn new(paths: DevicePaths) -> Self {
        Self {
            paths,
            opening: Arc::default(),
            open: Mutex::new(HashMap::new()),
        }
    }

    pub fn paths(&self) -> &DevicePaths {
        &self.paths
    }

    /// The runtime a window has open, if it has one.
    pub fn get(&self, label: &str) -> Option<Arc<WindowSession>> {
        self.open.lock().get(label).cloned()
    }

    /// Labels are reused. Background tasks must also match the original session.
    fn current(
        &self,
        label: &str,
        owner: &std::sync::Weak<WindowSession>,
    ) -> Option<Arc<WindowSession>> {
        self.get(label)
            .filter(|current| owner.ptr_eq(&Arc::downgrade(current)))
    }

    /// Check ownership and mark the dispatch busy under the same lock used by
    /// close_if_idle. A close can never slip between lookup and the first await.
    pub fn begin_dispatch(&self, label: &str, client: &Arc<LocalClient>) -> Option<impl Drop> {
        let open = self.open.lock();
        let current = open.get(label)?.local_client.as_ref()?;
        Arc::ptr_eq(current, client).then(|| client.begin_automation_dispatch())
    }

    pub fn close_if_idle(&self, label: &str) -> bool {
        let mut open = self.open.lock();
        if open
            .get(label)
            .is_some_and(|session| session.work_in_flight())
        {
            return false;
        }
        open.remove(label);
        true
    }

    /// Install a window's runtime.
    ///
    /// Idempotent: a second install for the same label keeps the runtime
    /// already there, so a reloaded frontend cannot replace a live client.
    pub fn install(&self, label: &str, session: Arc<WindowSession>) -> Arc<WindowSession> {
        self.open
            .lock()
            .entry(label.to_string())
            .or_insert(session)
            .clone()
    }

    /// Forget a window's runtime when its window goes away.
    pub fn close(&self, label: &str) -> Option<Arc<WindowSession>> {
        self.open.lock().remove(label)
    }

    /// The label of the window that already has `database` open.
    ///
    /// A profile is one database, so this is what makes opening an open profile
    /// focus its window instead of opening a second copy over the same file.
    pub fn window_for_database(&self, database: &str) -> Option<String> {
        self.open
            .lock()
            .iter()
            .find(|(_, session)| session.active_database == database)
            .map(|(label, _)| label.clone())
    }

    /// A label no window is using yet.
    pub fn next_profile_label(&self) -> String {
        let open = self.open.lock();
        (1..)
            .map(|index| format!("{PROFILE_WINDOW_PREFIX}{index}"))
            .find(|label| !open.contains_key(label))
            .expect("an unused label always exists")
    }

    /// Tell every open window about a provider change made on this device.
    pub fn apply_config(&self, config: &config::AppConfig) {
        for session in self.open.lock().values() {
            session.apply_config(config);
            crate::commands::sync_automation_runtime(session);
        }
    }

    /// Whether any window still has a task or channel turn executing.
    pub fn work_in_flight(&self) -> bool {
        self.open
            .lock()
            .values()
            .any(|session| session.work_in_flight())
    }

    /// Every open profile database.
    pub fn open_databases(&self) -> Vec<String> {
        self.open
            .lock()
            .values()
            .map(|session| session.active_database.clone())
            .collect()
    }

    /// Open windows with their labels, sorted.
    pub fn open_windows(&self) -> Vec<(String, String)> {
        let mut windows = self
            .open
            .lock()
            .iter()
            .map(|(label, session)| (label.clone(), session.active_database.clone()))
            .collect::<Vec<_>>();
        windows.sort();
        windows
    }
}

/// A command's window runtime.
///
/// The extractor resolves the calling window and looks its runtime up. A command
/// that runs before the window opened a profile — the startup screen — gets a
/// typed refusal, so a label never leaks into a user-facing message.
pub struct Session {
    window: WebviewWindow<tauri::Wry>,
    session: Arc<WindowSession>,
}

impl Session {
    /// The app handle behind the window.
    /// The window this command was invoked from, for events only it should see.
    pub fn window(&self) -> &WebviewWindow<tauri::Wry> {
        &self.window
    }

    pub fn app(&self) -> AppHandle {
        self.window.app_handle().clone()
    }

    /// The device-wide registry, for the few operations that are not per window.
    pub fn sessions(&self) -> tauri::State<'_, Sessions> {
        self.window.app_handle().state::<Sessions>()
    }
}

impl std::ops::Deref for Session {
    type Target = WindowSession;

    fn deref(&self) -> &Self::Target {
        &self.session
    }
}

impl<'de> CommandArg<'de, tauri::Wry> for Session {
    fn from_command(command: CommandItem<'de, tauri::Wry>) -> Result<Self, InvokeError> {
        let window = WebviewWindow::from_command(command)?;
        let label = window.label().to_string();
        let sessions = window.app_handle().state::<Sessions>();
        let session = sessions.get(&label).ok_or_else(|| {
            InvokeError::from("this window has not opened a profile yet".to_string())
        })?;
        Ok(Self { window, session })
    }
}

/// Build the runtime for a local profile database.
///
/// The database is opened here, before the window that will show it exists, so a
/// profile window always has a working runtime behind it and never shows a
/// startup question of its own. The default agent and the worktree reconcile are
/// startup's job and have run in this process already; a profile opened later
/// only needs its stale worktree entries cleared.
pub async fn build_local_session(
    paths: &DevicePaths,
    database: &str,
) -> Result<Arc<WindowSession>, String> {
    let db_path = config::resolve_database_path(&paths.database_dir, database)?;
    let client = Arc::new(
        LocalClient::open(&db_path)
            .await
            .map_err(|error| error.to_string())?,
    );
    client
        .reconcile_automation_runs()
        .await
        .map_err(|error| error.to_string())?;
    if let Err(error) = client.reconcile_worktrees().await {
        eprintln!("warning: failed to reconcile worktrees: {error}");
    }

    let config = config::load(&paths.config_path).unwrap_or_default();
    let resolved = config::resolve_active(&config);
    let tools = rooted_tools(&paths.data_dir, paths.config_path.clone(), client.clone());
    Ok(Arc::new(WindowSession {
        client: client.clone(),
        local_client: Some(client),
        server_client: None,
        backend: config::BackendMode::Local,
        tools,
        model: RwLock::new(ModelRuntime {
            llm: config::build_provider(&resolved),
            model: resolved.model,
            remote: matches!(resolved.kind, config::ProviderKind::Remote(_)),
        }),
        config_path: paths.config_path.clone(),
        skins_path: paths.skins_path.clone(),
        database_dir: paths.database_dir.clone(),
        database_path: db_path,
        active_database: database.to_string(),
        running: Arc::new(Mutex::new(HashSet::new())),
        replies: Arc::new(Mutex::new(HashSet::new())),
    }))
}

/// Subscribe a window's client to its live events and notifications.
///
/// Events are emitted to the window, not to the app, so a message in one profile
/// never redraws another profile's timeline.
pub fn install_window_tasks(app: &AppHandle, label: &str, session: Arc<WindowSession>) {
    forward_events(app, label, &session);
    notify::install_for_window(app, label, session.client.clone());
    crate::commands::sync_automation_runtime(&session);
    start_automation_ticker(app, label, session);
}

/// Tick this window's local automations while its window exists.
///
/// Each local window ticker runs against that window's own database and model
/// provider (ADR-0090); a server window does nothing here because the server
/// owns its ticker. The loop stops once the window is gone.
fn start_automation_ticker(app: &AppHandle, label: &str, session: Arc<WindowSession>) {
    let Some(client) = &session.local_client else {
        return;
    };
    let owner = Arc::downgrade(client);
    let handle = app.clone();
    let window_label = label.to_string();
    tauri::async_runtime::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(30));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            let Some(client) = owner.upgrade() else { break };
            let Some(_dispatch) = handle
                .state::<Sessions>()
                .begin_dispatch(&window_label, &client)
            else {
                break;
            };
            if let Err(error) = client.tick_automations_detached(chrono::Utc::now()).await {
                eprintln!("warning: local automation tick failed: {error}");
            }
        }
    });
}

/// Forward a client's live events to one window.
fn forward_events(app: &AppHandle, label: &str, session: &Arc<WindowSession>) {
    let owner = Arc::downgrade(session);
    let mut events: EventStream = session.client.subscribe();
    let handle = app.clone();
    let window_label = label.to_string();
    tauri::async_runtime::spawn(async move {
        while let Some(event) = events.recv().await {
            if handle
                .state::<Sessions>()
                .current(&window_label, &owner)
                .is_none()
            {
                break;
            }
            let Some(window) = handle.get_webview_window(&window_label) else {
                break;
            };
            let _ = window.emit("cowbot-event", &event);
        }
    });
}

/// Register a profile another window opened in the device's workspace list.
///
/// The name is refreshed and a missing entry is added, but nothing else changes:
/// which profile the next launch starts with stays the main window's decision.
pub fn remember_workspace(paths: &DevicePaths, database: &str, name: &str) {
    let Ok(mut config) = config::load(&paths.config_path) else {
        return;
    };
    match config
        .workspaces
        .iter_mut()
        .find(|entry| entry.database == database)
    {
        Some(entry) => entry.name = name.to_string(),
        None => config.workspaces.push(config::WorkspaceEntry {
            database: database.to_string(),
            name: name.to_string(),
        }),
    }
    if let Err(error) = config::save(&paths.config_path, &config) {
        eprintln!("warning: failed to record the workspace in the configuration: {error}");
    }
}

/// Where a profile window sits on screen, in logical pixels.
///
/// Half of the remembered entry that is not the profile: it is what makes a
/// restored window appear where the user left it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct WindowBounds {
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub x: Option<f64>,
    pub y: Option<f64>,
}

impl WindowBounds {
    /// Read a window's current size and position.
    ///
    /// The physical values are divided by the window's scale factor so the
    /// entry means the same thing on a display with a different scaling.
    pub fn of(window: &WebviewWindow) -> Self {
        let scale = window.scale_factor().unwrap_or(1.0);
        let (width, height) = match window.inner_size() {
            Ok(size) => (
                Some(f64::from(size.width) / scale),
                Some(f64::from(size.height) / scale),
            ),
            Err(_) => (None, None),
        };
        let (x, y) = match window.outer_position() {
            Ok(position) => (
                Some(f64::from(position.x) / scale),
                Some(f64::from(position.y) / scale),
            ),
            Err(_) => (None, None),
        };
        Self {
            width,
            height,
            x,
            y,
        }
    }
}

/// Remember that a profile window is now open, so the next launch reopens it.
///
/// Idempotent by label: a window that is already remembered keeps the entry it
/// has, so opening a profile and then moving its window never lists it twice.
pub fn remember_secondary_window(
    paths: &DevicePaths,
    label: &str,
    database: &str,
    bounds: WindowBounds,
) {
    let Ok(mut config) = config::load(&paths.config_path) else {
        return;
    };
    if config
        .secondary_windows
        .iter()
        .any(|entry| entry.label == label)
    {
        return;
    }
    config.secondary_windows.push(config::SecondaryWindow {
        label: label.to_string(),
        database: database.to_string(),
        width: bounds.width,
        height: bounds.height,
        x: bounds.x,
        y: bounds.y,
    });
    if let Err(error) = config::save(&paths.config_path, &config) {
        eprintln!("warning: failed to record the open profile window: {error}");
    }
}

/// Forget a profile window that just closed.
///
/// The main window stays out of this list: it opens the stored active profile by
/// itself, so remembering it would open the same database twice on the next
/// launch.
pub fn forget_secondary_window(paths: &DevicePaths, label: &str) {
    if label == MAIN_LABEL {
        return;
    }
    let Ok(mut config) = config::load(&paths.config_path) else {
        return;
    };
    let before = config.secondary_windows.len();
    config
        .secondary_windows
        .retain(|entry| entry.label != label);
    if config.secondary_windows.len() == before {
        return;
    }
    if let Err(error) = config::save(&paths.config_path, &config) {
        eprintln!("warning: failed to forget the closed profile window: {error}");
    }
}

/// Note where a profile window is, so the next launch puts it back there.
///
/// The main window is not in the remembered list and this is a no-op for it: the
/// window manager already restores it.
pub fn remember_window_bounds(paths: &DevicePaths, window: &tauri::Window, label: &str) {
    let Ok(mut config) = config::load(&paths.config_path) else {
        return;
    };
    let Some(entry) = config
        .secondary_windows
        .iter_mut()
        .find(|entry| entry.label == label)
    else {
        return;
    };
    let scale = window.scale_factor().unwrap_or(1.0);
    if let Ok(size) = window.inner_size() {
        entry.width = Some(f64::from(size.width) / scale);
        entry.height = Some(f64::from(size.height) / scale);
    }
    if let Ok(position) = window.outer_position() {
        entry.x = Some(f64::from(position.x) / scale);
        entry.y = Some(f64::from(position.y) / scale);
    }
    let _ = config::save(&paths.config_path, &config);
}

/// The remembered profile windows this launch can actually open.
///
/// A profile window restores only when its database still exists: one whose
/// file was deleted or moved would otherwise fail at launch and turn a normal
/// start into an error dialog per missing profile.
pub fn restorable_secondaries(
    config: &config::AppConfig,
    paths: &DevicePaths,
) -> Vec<config::SecondaryWindow> {
    config
        .secondary_windows
        .iter()
        .filter(|entry| {
            config::resolve_database_path(&paths.database_dir, &entry.database)
                .map(|path| path.exists())
                .unwrap_or(false)
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WorkspaceEntry;
    use std::path::Path;

    fn paths(root: &Path) -> DevicePaths {
        DevicePaths {
            data_dir: root.to_path_buf(),
            database_dir: root.to_path_buf(),
            config_path: root.join("config.json"),
            skins_path: root.join("skins.json"),
        }
    }

    fn store_window(device: &DevicePaths, label: &str, database: &str) {
        remember_secondary_window(device, label, database, WindowBounds::default());
    }

    async fn session(database: &str, busy: bool) -> Arc<WindowSession> {
        let client = Arc::new(LocalClient::open_in_memory().await.unwrap());
        let running = Arc::new(Mutex::new(HashSet::new()));
        if busy {
            running.lock().insert("task".to_string());
        }
        let resolved = config::resolve_active(&config::AppConfig::default());
        Arc::new(WindowSession {
            client: client.clone(),
            local_client: Some(client),
            server_client: None,
            backend: config::BackendMode::Local,
            tools: ToolRegistry::new(),
            model: RwLock::new(ModelRuntime {
                llm: config::build_provider(&resolved),
                model: resolved.model,
                remote: false,
            }),
            config_path: PathBuf::from("/data/config.json"),
            skins_path: PathBuf::from("/data/skins.json"),
            database_dir: PathBuf::from("/data"),
            database_path: PathBuf::from(format!("/data/{database}")),
            active_database: database.to_string(),
            running,
            replies: Arc::new(Mutex::new(HashSet::new())),
        })
    }

    #[tokio::test]
    async fn closing_cannot_race_dispatch_or_restart_a_closed_profile() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = Sessions::new(paths(dir.path()));
        let owner = sessions.install("profile-1", session("one.db", false).await);
        let client = owner.local_client.as_ref().unwrap();
        let dispatch = sessions.begin_dispatch("profile-1", client).unwrap();
        assert!(sessions.work_in_flight());
        assert!(!sessions.close_if_idle("profile-1"));
        drop(dispatch);
        assert!(sessions.close_if_idle("profile-1"));
        sessions.install("profile-1", session("two.db", false).await);
        assert!(sessions.begin_dispatch("profile-1", client).is_none());
        assert!(!sessions.work_in_flight());
    }

    #[tokio::test]
    async fn label_reuse_never_revives_old_background_tasks() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = Sessions::new(paths(dir.path()));
        let first = sessions.install("profile-1", session("first.db", false).await);
        let owner = Arc::downgrade(&first);
        assert!(sessions.current("profile-1", &owner).is_some());
        sessions.close("profile-1");
        sessions.install("profile-1", session("second.db", false).await);
        assert!(sessions.current("profile-1", &owner).is_none());
    }

    #[tokio::test]
    async fn concurrent_profile_opens_recheck_database_before_allocating() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = Arc::new(Sessions::new(paths(dir.path())));
        let mut jobs = Vec::new();
        for db in ["first.db", "second.db", "first.db"] {
            let registry = sessions.clone();
            jobs.push(tokio::spawn(async move {
                let _guard = registry.opening.lock().await;
                if registry.window_for_database(db).is_none() {
                    let label = registry.next_profile_label();
                    registry.install(&label, session(db, false).await);
                }
            }));
        }
        for job in jobs {
            job.await.unwrap();
        }
        assert_eq!(sessions.open_windows().len(), 2);
        assert_ne!(
            sessions.window_for_database("first.db"),
            sessions.window_for_database("second.db")
        );
    }

    #[tokio::test]
    async fn each_window_keeps_its_own_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = Sessions::new(paths(dir.path()));
        sessions.install(MAIN_LABEL, session("cowbot.db", false).await);
        sessions.install("profile-1", session("workspaces/two.db", false).await);

        assert_eq!(
            sessions.get(MAIN_LABEL).unwrap().active_database,
            "cowbot.db"
        );
        assert_eq!(
            sessions.get("profile-1").unwrap().active_database,
            "workspaces/two.db"
        );
        assert!(sessions.get("profile-2").is_none());
    }

    #[tokio::test]
    async fn an_open_profile_is_found_by_its_database() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = Sessions::new(paths(dir.path()));
        sessions.install(MAIN_LABEL, session("cowbot.db", false).await);
        sessions.install("profile-1", session("workspaces/two.db", false).await);

        assert_eq!(
            sessions.window_for_database("workspaces/two.db").as_deref(),
            Some("profile-1")
        );
        assert!(sessions
            .window_for_database("workspaces/three.db")
            .is_none());
        let mut open = sessions.open_databases();
        open.sort();
        assert_eq!(open, vec!["cowbot.db", "workspaces/two.db"]);
    }

    #[tokio::test]
    async fn work_in_one_window_does_not_block_or_join_another() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = Sessions::new(paths(dir.path()));
        let busy = session("cowbot.db", true).await;
        let idle = session("workspaces/two.db", false).await;
        sessions.install(MAIN_LABEL, busy.clone());
        sessions.install("profile-1", idle.clone());

        assert!(busy.work_in_flight());
        assert!(!idle.work_in_flight());
        assert!(sessions.work_in_flight());
    }

    #[tokio::test]
    async fn a_closed_window_forgets_its_profile() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = Sessions::new(paths(dir.path()));
        sessions.install(MAIN_LABEL, session("cowbot.db", false).await);
        assert!(sessions.close(MAIN_LABEL).is_some());
        assert!(sessions.get(MAIN_LABEL).is_none());
        assert!(sessions.window_for_database("cowbot.db").is_none());
    }

    #[tokio::test]
    async fn installing_twice_keeps_the_first_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = Sessions::new(paths(dir.path()));
        let first = sessions.install(MAIN_LABEL, session("cowbot.db", false).await);
        let second = sessions.install(MAIN_LABEL, session("workspaces/two.db", false).await);

        assert_eq!(first.active_database, "cowbot.db");
        assert_eq!(second.active_database, "cowbot.db");
    }

    #[tokio::test]
    async fn a_new_window_label_never_repeats_a_live_one() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = Sessions::new(paths(dir.path()));
        assert_eq!(sessions.next_profile_label(), "profile-1");
        sessions.install("profile-1", session("workspaces/two.db", false).await);
        assert_eq!(sessions.next_profile_label(), "profile-2");
        sessions.close("profile-1");
        assert_eq!(sessions.next_profile_label(), "profile-1");
    }

    /// The list is the windows that are open, and only those: the main window
    /// opens the stored active profile by itself.
    #[test]
    fn a_profile_window_is_remembered_until_it_closes() {
        let dir = tempfile::tempdir().unwrap();
        let device = paths(dir.path());
        let config = config::AppConfig::default();
        config::save(&device.config_path, &config).unwrap();

        store_window(&device, "profile-1", "workspaces/two.db");
        store_window(&device, "profile-2", "workspaces/three.db");
        forget_secondary_window(&device, "profile-1");

        let config = config::load(&device.config_path).unwrap();
        assert_eq!(config.secondary_windows.len(), 1);
        assert_eq!(config.secondary_windows[0].label, "profile-2");
        assert_eq!(config.secondary_windows[0].database, "workspaces/three.db");
    }

    #[test]
    fn the_main_window_is_never_remembered_as_a_secondary() {
        let dir = tempfile::tempdir().unwrap();
        let device = paths(dir.path());
        let config = config::AppConfig::default();
        config::save(&device.config_path, &config).unwrap();

        forget_secondary_window(&device, MAIN_LABEL);
        let config = config::load(&device.config_path).unwrap();
        assert!(config.secondary_windows.is_empty());
    }

    /// Remembering the same label twice must not list the window twice.
    #[test]
    fn a_window_is_remembered_once() {
        let dir = tempfile::tempdir().unwrap();
        let device = paths(dir.path());
        let config = config::AppConfig::default();
        config::save(&device.config_path, &config).unwrap();

        store_window(&device, "profile-1", "workspaces/two.db");
        store_window(&device, "profile-1", "workspaces/two.db");

        assert_eq!(
            config::load(&device.config_path)
                .unwrap()
                .secondary_windows
                .len(),
            1
        );
    }

    #[test]
    fn the_capability_lists_the_profile_window_pattern() {
        let capability = include_str!("../capabilities/default.json");
        assert!(
            capability.contains(&format!("\"{PROFILE_WINDOW_PREFIX}*\"")),
            "profile windows need a capability entry or their commands are refused"
        );
    }

    /// An entry whose database file is gone must not be restored as a window:
    /// `build_local_session` would fail and the launch would show one error
    /// dialog per missing profile.
    #[test]
    fn a_remembered_profile_whose_database_disappeared_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let device = paths(dir.path());
        let mut config = config::AppConfig::default();
        config.secondary_windows = vec![
            config::SecondaryWindow {
                label: "profile-1".to_string(),
                database: "cowbot.db".to_string(),
                width: None,
                height: None,
                x: None,
                y: None,
            },
            config::SecondaryWindow {
                label: "profile-2".to_string(),
                database: "workspaces/missing.db".to_string(),
                width: None,
                height: None,
                x: None,
                y: None,
            },
        ];
        std::fs::write(dir.path().join("cowbot.db"), b"").unwrap();
        config::save(&device.config_path, &config).unwrap();

        let restorable = restorable_secondaries(&config, &device);
        assert_eq!(restorable.len(), 1);
        assert_eq!(restorable[0].database, "cowbot.db");
    }

    #[test]
    fn a_remembered_window_keeps_its_bounds() {
        let dir = tempfile::tempdir().unwrap();
        let device = paths(dir.path());
        std::fs::write(dir.path().join("cowbot.db"), b"").unwrap();
        let config = config::AppConfig::default();
        config::save(&device.config_path, &config).unwrap();
        remember_secondary_window(
            &device,
            "profile-1",
            "cowbot.db",
            WindowBounds {
                width: Some(900.0),
                height: Some(700.0),
                x: Some(40.0),
                y: Some(60.0),
            },
        );

        let restored = restorable_secondaries(&config::load(&device.config_path).unwrap(), &device);
        assert_eq!(restored[0].width, Some(900.0));
        assert_eq!(restored[0].x, Some(40.0));
    }

    #[test]
    fn a_workspace_entry_registers_and_renames_without_choosing_it() {
        let dir = tempfile::tempdir().unwrap();
        let device = paths(dir.path());
        let config = config::AppConfig {
            active_workspace_database: Some("cowbot.db".to_string()),
            workspaces: vec![WorkspaceEntry {
                database: "workspaces/two.db".to_string(),
                name: "Old".to_string(),
            }],
            ..config::AppConfig::default()
        };
        config::save(&device.config_path, &config).unwrap();

        remember_workspace(&device, "workspaces/two.db", "Two");
        remember_workspace(&device, "workspaces/three.db", "Three");

        let config = config::load(&device.config_path).unwrap();
        assert_eq!(config.workspaces[0].name, "Two");
        assert_eq!(config.workspaces[1].database, "workspaces/three.db");
        assert_eq!(
            config.active_workspace_database.as_deref(),
            Some("cowbot.db"),
            "a second window must not change which profile starts next"
        );
    }
}
