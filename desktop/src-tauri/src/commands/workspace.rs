//! Command group extracted from `commands.rs` (ADR-0095).

use super::*;

/// Read another bot application's folder and return its grouped review plan
/// without writing anything (ADR-0094).
///
/// Local-only: the folder lives on this machine, so a server workspace
/// answers with the local-runtime error instead of pretending to scan.
#[tauri::command]
pub async fn preview_external_bot(
    state: Session,
    folder: String,
) -> Result<cowbot_core::external_bot::ExternalBotPlan, String> {
    let folder = folder.trim();
    if folder.is_empty() {
        return Err("Choose a folder to import from.".to_string());
    }
    local(&state)?
        .preview_external_bot(folder)
        .await
        .map_err(|error| error.to_string())
}

/// Apply a reviewed external bot import after the user confirmed the plan
/// (ADR-0094).
///
/// The backend resolves the plan again from the same folder right before it
/// writes, so the import follows exactly the rules the preview showed.
#[tauri::command]
pub async fn apply_external_bot(
    state: Session,
    folder: String,
) -> Result<cowbot_core::external_bot::ExternalBotImportResult, String> {
    let folder = folder.trim();
    if folder.is_empty() {
        return Err("Choose a folder to import from.".to_string());
    }
    local(&state)?
        .apply_external_bot(folder)
        .await
        .map_err(|error| error.to_string())
}

/// Export the current workspace as a `.cowpkg` package.
#[tauri::command]
pub async fn export_workspace(state: Session, path: String) -> Result<String, String> {
    let path = package_output_path(&path)?;
    let bytes = local(&state)?
        .export_workspace()
        .await
        .map_err(|error| error.to_string())?;

    let temporary = path.with_extension("cowpkg.tmp");
    std::fs::write(&temporary, &bytes)
        .map_err(|error| format!("failed to write {}: {error}", temporary.display()))?;
    if path.exists() {
        std::fs::remove_file(&path)
            .map_err(|error| format!("failed to replace {}: {error}", path.display()))?;
    }
    if let Err(error) = std::fs::rename(&temporary, &path) {
        let _ = std::fs::remove_file(&temporary);
        return Err(format!("failed to write {}: {error}", path.display()));
    }

    Ok(path.display().to_string())
}

/// Import a `.cowpkg` package as a new workspace database and restart.
#[tauri::command]
pub async fn import_workspace(state: Session, app: AppHandle, path: String) -> Result<(), String> {
    ensure_no_running_tasks(&state)?;

    let source = PathBuf::from(path.trim());
    if source.as_os_str().is_empty() {
        return Err("Choose a package to import.".to_string());
    }
    let metadata = std::fs::metadata(&source)
        .map_err(|error| format!("failed to read {}: {error}", source.display()))?;
    if metadata.len() > cowbot_client::MAX_PACKAGE_BYTES {
        return Err(format!(
            "The package is larger than {} MB.",
            cowbot_client::MAX_PACKAGE_BYTES / (1024 * 1024)
        ));
    }
    let bytes = std::fs::read(&source)
        .map_err(|error| format!("failed to read {}: {error}", source.display()))?;

    let database = format!("{}/{}.db", config::WORKSPACES_DIR, WorkspaceId::random().0);
    let database_path = config::resolve_database_path(&state.database_dir, &database)?;
    if let Some(parent) = database_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("failed to create {}: {error}", parent.display()))?;
    }

    let (client, summary) =
        match cowbot_client::LocalClient::create_from_package(&database_path, &bytes).await {
            Ok(result) => result,
            Err(error) => {
                remove_database_files(&database_path);
                return Err(error.to_string());
            }
        };
    drop(client);

    let mut config = load_config(&state)?;
    config.workspaces.push(config::WorkspaceEntry {
        database: database.clone(),
        name: summary.workspace_name,
    });
    let in_windows = config.open_profiles_in_windows;
    if !in_windows {
        config.active_workspace_database = Some(database.clone());
    }
    if let Err(error) = config::save(&state.config_path, &config) {
        remove_database_files(&database_path);
        return Err(format!(
            "failed to write {}: {error}",
            state.config_path.display()
        ));
    }

    if in_windows {
        // The imported profile gets a window of its own and this one stays as
        // it is, which is what creating a profile means with the switch on.
        open_profile_window(state, database).await?;
        return Ok(());
    }

    app.restart();
}

/// Create a new empty workspace database and restart into it.
#[tauri::command]
pub async fn create_workspace(state: Session, app: AppHandle, name: String) -> Result<(), String> {
    ensure_no_running_tasks(&state)?;

    let name = name.trim();
    let database = format!("{}/{}.db", config::WORKSPACES_DIR, WorkspaceId::random().0);
    let database_path = config::resolve_database_path(&state.database_dir, &database)?;
    if let Some(parent) = database_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("failed to create {}: {error}", parent.display()))?;
    }

    let client =
        match cowbot_client::LocalClient::create_workspace_database(&database_path, name).await {
            Ok(client) => client,
            Err(error) => {
                remove_database_files(&database_path);
                return Err(error.to_string());
            }
        };
    drop(client);

    let mut config = load_config(&state)?;
    config.workspaces.push(config::WorkspaceEntry {
        database: database.clone(),
        name: name.to_string(),
    });
    let in_windows = config.open_profiles_in_windows;
    if !in_windows {
        config.active_workspace_database = Some(database.clone());
    }
    if let Err(error) = config::save(&state.config_path, &config) {
        remove_database_files(&database_path);
        return Err(format!(
            "failed to write {}: {error}",
            state.config_path.display()
        ));
    }

    if in_windows {
        // The new profile opens in its own window, leaving the profile this
        // window shows untouched (ADR-0089).
        open_profile_window(state, database).await?;
        return Ok(());
    }

    app.restart();
}
