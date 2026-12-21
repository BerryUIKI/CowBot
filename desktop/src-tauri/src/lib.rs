mod commands;
mod config;
mod migration;
mod notify;
mod official;
mod pricing;
mod sessions;
mod shell;
mod skins;
mod startup;
mod workspace_tools;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use cowbot_client::{Client, LocalClient, RemoteClient};
use cowbot_llm::LlmProvider;
use cowbot_tools::{
    CodeExecutionTool, ReadFileTool, SubprocessSandbox, ToolRegistry, WriteFileTool,
};
use parking_lot::{Mutex, RwLock};
use tauri::Manager;

/// Model configuration currently in effect.
pub struct ModelRuntime {
    pub llm: Arc<dyn LlmProvider>,
    pub model: String,
    pub remote: bool,
}

/// A registry whose file, code, and working directory tools are rooted at
/// `root`, plus the client-backed workspace tools.
///
/// Worktree runs use this so agents edit the checkout instead of the app-data
/// workspace; channel turns and non-worktree runs keep the shared registry.
pub fn rooted_tools(
    root: &std::path::Path,
    config_path: PathBuf,
    client: Arc<dyn Client>,
) -> ToolRegistry {
    let sandbox = Arc::new(SubprocessSandbox::new(Some(root.to_path_buf())));
    let mut tools = workspace_tools(config_path, client);
    tools.register(Arc::new(CodeExecutionTool::new(sandbox)));
    tools.register(Arc::new(ReadFileTool::new(Some(root.to_path_buf()))));
    tools.register(Arc::new(WriteFileTool::new(Some(root.to_path_buf()))));
    tools
}

fn workspace_tools(config_path: PathBuf, client: Arc<dyn Client>) -> ToolRegistry {
    let mut tools = ToolRegistry::new();
    tools.register(Arc::new(workspace_tools::ListAgentsTool::new(
        client.clone(),
    )));
    tools.register(Arc::new(workspace_tools::ListChannelsTool::new(
        client.clone(),
    )));
    tools.register(Arc::new(workspace_tools::ListTemplatesTool::new(
        client.clone(),
    )));
    tools.register(Arc::new(workspace_tools::CreateChannelTool::new(
        client.clone(),
    )));
    tools.register(Arc::new(workspace_tools::CreateTaskTool::new(
        client.clone(),
        config_path.clone(),
    )));
    tools.register(Arc::new(workspace_tools::DeleteChannelTool::new(
        client.clone(),
    )));
    let enable_worktree =
        workspace_tools::EnableWorktreeTool::new(client.clone(), config_path, None);
    tools.register(Arc::new(workspace_tools::InstantiateTeamTool::new(client)));
    tools.register(Arc::new(enable_worktree));
    tools
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();

    // Keep one CowBot per machine: a second launch focuses the open window
    // instead of opening a copy over the same workspace database.
    //
    // Only a release build claims that lock. The plugin derives its lock name
    // from the bundle identifier alone, and a development build keeps its
    // workspace under `app_data_dir()/dev` instead of the installed app's data
    // directory. Sharing the lock would make the installed app exit and focus
    // the development window whenever `tauri dev` is running, which looks like
    // the app opening with an empty workspace.
    #[cfg(not(debug_assertions))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
        // A second launch may be the only way back to a window that is hidden
        // to the tray, so it reveals rather than only raising (ADR-0064).
        shell::reveal(app);
    }));

    let app = builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        // The tray exists before the window is shown, so a user who closes the
        // window immediately still has a way back (ADR-0064).
        .setup(|app| {
            if let Err(error) = shell::install(app.handle()) {
                eprintln!("warning: the tray icon could not be created: {error}");
            }
            Ok(())
        })
        // Closing the main window hides CowBot instead of ending the process
        // that agent turns and crew runs execute in. A profile window closes for
        // real, because it is one profile among the ones the device can show
        // (ADR-0089) — and it refuses to close while its own work is running.
        .on_window_event(|window, event| {
            let label = window.label().to_string();
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if label != sessions::MAIN_LABEL {
                    let busy = window
                        .app_handle()
                        .try_state::<sessions::Sessions>()
                        .and_then(|sessions| sessions.get(&label))
                        .map(|session| session.work_in_flight())
                        .unwrap_or(false);
                    if busy {
                        api.prevent_close();
                        return;
                    }
                    if let Some(sessions) = window.app_handle().try_state::<sessions::Sessions>() {
                        sessions.close(&label);
                        sessions::forget_secondary_window(sessions.paths(), &label);
                    }
                    return;
                }
                api.prevent_close();
                if let Some(sessions) = window.app_handle().try_state::<sessions::Sessions>() {
                    sessions::remember_window_bounds(sessions.paths(), window, &label);
                }
                match shell::close_action_for(window.app_handle()) {
                    shell::CloseAction::Hide => {
                        let _ = window.hide();
                    }
                    shell::CloseAction::Exit => window.app_handle().exit(0),
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_startup_status,
            commands::resolve_startup,
            commands::quit_app,
            commands::set_tray_labels,
            commands::get_close_to_tray,
            commands::set_close_to_tray,
            commands::get_notifications_enabled,
            commands::set_notifications_enabled,
            commands::get_notifications_sound,
            commands::set_notifications_sound,
            commands::get_session_status,
            commands::list_session_statuses,
            commands::mark_session_read,
            commands::mark_session_unread,
            commands::set_session_muted,
            commands::get_workspace_muted,
            commands::set_workspace_muted,
            commands::set_database_directory,
            commands::get_session,
            commands::update_user_profile,
            commands::list_workspace_choices,
            commands::list_channels,
            commands::ensure_agent_channels,
            commands::create_channel,
            commands::rename_channel,
            commands::delete_channel,
            commands::set_channel_pinned,
            commands::clear_channel_messages,
            commands::list_messages,
            commands::post_message,
            commands::create_conversation,
            commands::list_conversation_summaries,
            commands::list_conversation_participants,
            commands::list_conversation_turns,
            commands::get_conversation_context,
            commands::get_conversation_context_preview,
            commands::get_task_run_context_preview,
            commands::list_run_prompt_snapshots,
            commands::list_recent_prompt_snapshots,
            commands::get_llm_prompt_snapshot,
            commands::get_prompt_snapshot_settings,
            commands::update_prompt_snapshot_settings,
            commands::purge_prompt_snapshots,
            commands::update_conversation_settings,
            commands::compact_conversation,
            commands::clear_conversation_context,
            commands::get_memory_notes,
            commands::save_memory_note,
            commands::delete_memory_note,
            commands::get_memory_settings,
            commands::update_memory_settings,
            commands::list_memory_entries,
            commands::add_memory_entry,
            commands::update_memory_entry,
            commands::approve_memory_entry,
            commands::dismiss_memory_entry,
            commands::archive_memory_entry,
            commands::delete_memory_entry,
            commands::preview_memory_recall,
            commands::list_agents,
            commands::update_agent,
            commands::get_members,
            commands::set_member_role,
            commands::remove_member,
            commands::list_invites,
            commands::create_invite,
            commands::revoke_invite,
            commands::accept_invite,
            commands::automation_preset_fields,
            commands::list_automations,
            commands::get_automation,
            commands::create_automation,
            commands::update_automation,
            commands::delete_automation,
            commands::list_automation_runs,
            commands::run_automation_now,
            commands::list_integrations,
            commands::create_integration,
            commands::revoke_integration,
            commands::list_integration_bindings,
            commands::bind_integration_channel,
            commands::unbind_integration_channel,
            commands::list_integration_askers,
            commands::add_integration_asker,
            commands::remove_integration_asker,
            commands::list_available_tools,
            commands::list_templates,
            commands::instantiate_agents,
            commands::create_task,
            commands::run_task,
            commands::list_tasks,
            commands::list_run_tasks,
            commands::get_task_worktree,
            commands::task_worktree_diff,
            commands::discard_task_worktree,
            commands::set_task_worktree_status_comment,
            commands::list_task_overview,
            commands::cancel_task,
            commands::cancel_turn,
            commands::archive_task,
            commands::unarchive_task,
            commands::approve_task_plan,
            commands::answer_question,
            commands::list_assignments,
            commands::list_assignment_events,
            commands::list_runs,
            commands::list_tool_calls,
            commands::pending_approvals,
            commands::decide_approval,
            commands::session_decisions,
            commands::clear_session_decisions,
            commands::list_permission_rules,
            commands::create_permission_rule,
            commands::set_permission_rule_enabled,
            commands::delete_permission_rule,
            commands::get_workspace_policy,
            commands::set_bypass_critical,
            commands::list_audit_events,
            commands::get_usage_report,
            commands::get_model_settings,
            commands::save_model_provider,
            commands::delete_model_provider,
            commands::official_status,
            commands::official_sign_in,
            commands::official_use_key,
            commands::official_sign_out,
            commands::official_remove_key,
            commands::official_credit,
            commands::official_redeem,
            commands::activate_model_provider,
            commands::set_active_model,
            commands::test_model_provider,
            commands::fetch_provider_models,
            commands::get_onboarding_state,
            commands::complete_onboarding,
            commands::get_app_info,
            commands::set_auto_check_updates,
            commands::get_ui_locale,
            commands::set_ui_locale,
            commands::get_show_agent_bot_tags,
            commands::set_show_agent_bot_tags,
            commands::get_appearance,
            commands::set_appearance_mode,
            commands::set_active_skin,
            commands::upsert_custom_skin,
            commands::delete_custom_skin,
            commands::parse_skin_text,
            commands::import_skin_file,
            commands::export_skin_file,
            commands::restart_app,
            commands::list_workspaces,
            commands::switch_workspace,
            commands::get_open_profiles_in_windows,
            commands::set_open_profiles_in_windows,
            commands::list_open_profile_windows,
            commands::open_profile_window,
            commands::close_profile_window,
            commands::create_workspace,
            commands::get_server_settings,
            commands::probe_server,
            commands::connect_server,
            commands::redeem_invite,
            commands::register_server,
            commands::get_credit,
            commands::redeem_credit,
            commands::list_server_workspaces,
            commands::switch_server_workspace,
            commands::use_local_backend,
            commands::disconnect_server,
            commands::list_projects,
            commands::add_project,
            commands::remove_project,
            commands::update_project_worktree_config,
            commands::list_project_branches,
            commands::export_workspace,
            commands::import_workspace,
            commands::preview_external_bot,
            commands::apply_external_bot,
            commands::list_commands,
            commands::parse_command,
            commands::ask_side_question,
        ])
        .build(tauri::generate_context!())
        .expect("error while building CowBot");

    // Resolve paths and inspect the database before the event loop starts. The
    // window then shows a startup screen that asks before a one-way upgrade;
    // `resolve_startup` finishes initialization once the user decides.
    initialize(&app);

    app.run(|app, event| {
        // A mac user reaches for the Dock icon when the window is hidden; the
        // run loop has to hand that back to the window (ADR-0064).
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Reopen { .. } = event {
            shell::reveal(app);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (app, event);
    });
}

/// Resolve the paths startup needs and decide whether the database can open.
///
/// A database that is older than this build is upgraded here, behind a backup,
/// rather than on a confirmation screen (ADR-0082): the only answers that screen
/// offered were "upgrade" and "back up and upgrade", so it was a click that
/// every user had to make and none could decide differently. A backup that could
/// not be written is the one case worth asking about, and it lands on the same
/// screen with the error.
///
/// The other states keep their screens because they are real decisions: a
/// database from a newer build must be restored or replaced by the user, a
/// database that cannot be read needs a choice, and an unreachable server offers
/// retry, local, or quit.
fn initialize(app: &tauri::App) {
    match prepare(app) {
        Ok(state) => {
            // An upgrade needs a backup first, and a backup that fails turns
            // the pending upgrade into a question after all.
            let upgrading = match state.back_up_pending_upgrade() {
                Ok(upgrading) => upgrading,
                Err(error) => {
                    mark_upgrade_blocked(&state, &error);
                    false
                }
            };
            let open = upgrading || state.status().is_ready();
            app.manage(sessions::Sessions::new(sessions::DevicePaths {
                skins_path: skins::skins_path(&state.data_dir),
                data_dir: state.data_dir.clone(),
                database_dir: state.database_dir.clone(),
                config_path: state.config_path.clone(),
            }));
            // The startup commands keep one managed state, because they run
            // before any window has a runtime and answer for the main window.
            // A profile window never shows them: its runtime exists before the
            // window does, so it opens straight into the workspace.
            app.manage(state);
            if open {
                if let Err(error) = tauri::async_runtime::block_on(finish(app.handle())) {
                    mark_failed(app.handle(), &error);
                }
            }
        }
        Err(error) => {
            app.manage(startup::StartupState::failed(error));
        }
    }
}

/// Resolve the data directory, configuration, and workspace database path.
fn prepare(app: &tauri::App) -> Result<startup::StartupState, String> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?;
    let data_dir = config::resolve_data_dir(&app_data_dir);
    std::fs::create_dir_all(&data_dir)
        .map_err(|error| format!("failed to create {}: {error}", data_dir.display()))?;
    if data_dir == app_data_dir {
        migration::migrate_legacy_database(&data_dir);
    }

    let config_path = config::config_path(&data_dir);
    let config = match config::load(&config_path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!(
                "warning: failed to read {}: {error}; using built-in defaults",
                config_path.display()
            );
            config::AppConfig::default()
        }
    };

    let database_dir = config::resolve_database_dir(&data_dir, &config);
    std::fs::create_dir_all(&database_dir)
        .map_err(|error| format!("failed to create {}: {error}", database_dir.display()))?;

    let requested_database = config
        .active_workspace_database
        .clone()
        .unwrap_or_else(|| config::DEFAULT_DATABASE.to_string());
    let (database, db_path) =
        match config::resolve_database_path(&database_dir, &requested_database) {
            Ok(path) if path.exists() || requested_database == config::DEFAULT_DATABASE => {
                (requested_database, path)
            }
            _ => (
                config::DEFAULT_DATABASE.to_string(),
                database_dir.join(config::DEFAULT_DATABASE),
            ),
        };

    // A server workspace never opens this machine's database, so inspecting it
    // would ask about an upgrade that is not going to happen. Startup is ready
    // as soon as the paths are resolved; whether the server answers is a
    // question `finish` asks and reports.
    let server = config
        .active_server()
        .map(|connection| connection.base_url.clone());
    if server.is_some() {
        return Ok(startup::StartupState::new(
            data_dir,
            database_dir,
            database,
            db_path,
            config_path,
            startup::StartupStatus::Ready,
        )
        .with_server(server));
    }

    let status = tauri::async_runtime::block_on(startup::inspect(&db_path, &database_dir));
    Ok(startup::StartupState::new(
        data_dir,
        database_dir,
        database,
        db_path,
        config_path,
        status,
    ))
}

/// Open the client for this device's backend and install the application
/// state.
///
/// Idempotent: a second call after the state is installed does nothing.
/// A local workspace opens its database here; a server workspace resumes its
/// saved session. The startup screen inspects a database before this runs, and
/// in server mode there is no local database to inspect, so a failure to reach
/// the server is reported on the startup screen rather than guessed at.
pub(crate) async fn finish(app: &tauri::AppHandle) -> Result<(), String> {
    let sessions = app.state::<sessions::Sessions>();
    if sessions.get(sessions::MAIN_LABEL).is_some() {
        return Ok(());
    }
    let skins_path = sessions.paths().skins_path.clone();

    let (data_dir, database_dir, database, db_path, config_path) = {
        let state = app.state::<startup::StartupState>();
        (
            state.data_dir.clone(),
            state.database_dir.clone(),
            state.database.clone(),
            state.db_path.clone(),
            state.config_path.clone(),
        )
    };

    let loaded = config::load(&config_path);
    let config_writable = loaded.is_ok();
    let mut config = match loaded {
        Ok(config) => config,
        Err(error) => {
            eprintln!(
                "warning: failed to read {}: {error}; using built-in defaults",
                config_path.display()
            );
            config::AppConfig::default()
        }
    };
    let resolved = config::resolve_active(&config);

    // Worktrees belong to the local runtime, so they are reconciled before the
    // backend is chosen; a server workspace leaves this machine's checkouts
    // exactly as they are.
    for project in &config.projects {
        config::prune_project_worktrees(project);
    }

    if let Some(connection) = config.active_server().cloned() {
        let resume = RemoteClient::resume(
            &connection.base_url,
            &connection.token,
            Some(&connection.workspace_id),
        )
        .await
        .map_err(|error| format!("the server workspace could not be opened: {error}"))?;
        let client = Arc::new(resume);
        let session = client.session().await.map_err(|error| error.to_string())?;
        // The saved session may have been renamed on the server.
        if let Some(saved) = config.server.as_mut() {
            saved.workspace_name = session.workspace.name.clone();
            saved.email = session.user.email.clone();
        }
        if config_writable {
            config::save(&config_path, &config).map_err(|error| error.to_string())?;
        }

        let tools = rooted_tools(
            &data_dir,
            config_path.clone(),
            client.clone() as Arc<dyn Client>,
        );
        let session = Arc::new(sessions::WindowSession {
            client: client.clone() as Arc<dyn Client>,
            local_client: None,
            server_client: Some(client),
            backend: config::BackendMode::Server,
            tools,
            model: RwLock::new(ModelRuntime {
                llm: config::build_provider(&resolved),
                model: resolved.model,
                remote: matches!(resolved.kind, config::ProviderKind::Remote(_)),
            }),
            config_path,
            skins_path,
            database_dir,
            database_path: db_path,
            active_database: database,
            running: Arc::new(Mutex::new(HashSet::new())),
            replies: Arc::new(Mutex::new(HashSet::new())),
        });
        let session = sessions.install(sessions::MAIN_LABEL, session);
        sessions::install_window_tasks(app, sessions::MAIN_LABEL, session);
        return Ok(());
    }

    let client = LocalClient::open(&db_path)
        .await
        .map_err(|error| error.to_string())?;
    client.set_worktree_config_path(config_path.clone());
    let client = Arc::new(client);
    let session = client.session().await.map_err(|error| error.to_string())?;

    // A fresh workspace starts with the built-in primary assistant so the user
    // can talk to it without visiting Settings → Team first. A workspace that
    // already has agents is left exactly as it is.
    if let Err(error) = client.ensure_main_agent().await {
        eprintln!("warning: failed to create the default main agent: {error}");
    }

    // Worktrees whose folders disappeared are reported as missing, and each
    // registered project drops stale git worktree entries.
    if let Err(error) = client.reconcile_worktrees().await {
        eprintln!("warning: failed to reconcile worktrees: {error}");
    }

    // Keep the switcher registry in sync with the database in use and drop
    // entries whose files no longer exist.
    config.workspaces.retain(|entry| {
        entry.database == database
            || config::resolve_database_path(&database_dir, &entry.database)
                .map(|path| path.exists())
                .unwrap_or(false)
    });
    match config
        .workspaces
        .iter_mut()
        .find(|entry| entry.database == database)
    {
        Some(entry) => entry.name = session.workspace.name.clone(),
        None => config.workspaces.push(config::WorkspaceEntry {
            database: database.clone(),
            name: session.workspace.name.clone(),
        }),
    }
    config.active_workspace_database = Some(database.clone());
    if config_writable {
        config::save(&config_path, &config).map_err(|error| error.to_string())?;
    }

    let tools = rooted_tools(&data_dir, config_path.clone(), client.clone());

    let session = Arc::new(sessions::WindowSession {
        client: client.clone() as Arc<dyn Client>,
        local_client: Some(client.clone()),
        server_client: None,
        backend: config::BackendMode::Local,
        tools,
        model: RwLock::new(ModelRuntime {
            llm: config::build_provider(&resolved),
            model: resolved.model,
            remote: matches!(resolved.kind, config::ProviderKind::Remote(_)),
        }),
        config_path,
        skins_path,
        database_dir,
        database_path: db_path,
        active_database: database,
        running: Arc::new(Mutex::new(HashSet::new())),
        replies: Arc::new(Mutex::new(HashSet::new())),
    });
    let session = sessions.install(sessions::MAIN_LABEL, session);
    sessions::install_window_tasks(app, sessions::MAIN_LABEL, session);

    // The profile windows the user left open come back with the main one, so
    // the device looks the way it did when it last ran (ADR-0089). A failure to
    // open one is logged rather than shown as a startup question: the main
    // workspace is open, and this launch is usable without that window.
    if config.open_profiles_in_windows {
        open_known_profile_windows(app, &config);
    }
    Ok(())
}

/// Reopen the profile windows the previous launch recorded.
///
/// Each profile is opened on a background task and its window is then created on
/// the main thread, so a slow database never stalls the main window's first
/// paint. `finish` runs before the event loop, and a queued main-thread call is
/// picked up as soon as the loop starts, which is also the earliest a window can
/// safely be created.
///
/// A profile that cannot be opened is dropped from the remembered list: keeping
/// it would fail the same way on every launch.
fn open_known_profile_windows(app: &tauri::AppHandle, config: &config::AppConfig) {
    let sessions = app.state::<sessions::Sessions>();
    let remembered = sessions::restorable_secondaries(config, sessions.paths());
    if remembered.is_empty() {
        return;
    }
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        for entry in remembered {
            let paths = {
                let sessions = handle.state::<sessions::Sessions>();
                commands::device_paths(&sessions)
            };
            match sessions::build_local_session(&paths, &entry.database).await {
                Ok(session) => {
                    let title = commands::session_title(&session, &entry.database).await;
                    let session = handle
                        .state::<sessions::Sessions>()
                        .install(&entry.label, session);
                    sessions::install_window_tasks(&handle, &entry.label, session);
                    commands::show_profile_window(&handle, &entry, &title);
                }
                Err(error) => {
                    eprintln!(
                        "warning: profile window '{}' was not reopened: {error}",
                        entry.label
                    );
                    let sessions = handle.state::<sessions::Sessions>();
                    sessions::forget_secondary_window(sessions.paths(), &entry.label);
                }
            }
        }
    });
}

/// Record a startup failure so the window can report it.
pub(crate) fn mark_failed(app: &tauri::AppHandle, error: &str) {
    let state = app.state::<startup::StartupState>();
    let status = state.failure(error.to_string());
    state.set_status(status);
}

/// Keep the upgrade question on screen because its backup could not be written.
///
/// The status stays `Upgrade` — the database is still older than this build and
/// still needs a decision — and the error is recorded as the pending startup
/// failure so the window shows why the automatic path stopped.
fn mark_upgrade_blocked(state: &startup::StartupState, error: &str) {
    state.record_upgrade_error(error.to_string());
}
