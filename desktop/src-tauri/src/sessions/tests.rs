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
    let capability = include_str!("../../capabilities/default.json");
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
