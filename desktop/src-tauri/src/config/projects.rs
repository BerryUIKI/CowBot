//! Project registry and provider resolution helpers for the desktop
//! configuration (ADR-0012, ADR-0031, ADR-0092).

use super::*;

/// Generate an id for a new provider that does not collide with existing ones.
pub fn new_provider_id(existing: &[ProviderConfig]) -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    provider_id_for(millis, existing)
}

pub fn provider_id_for(millis: u128, existing: &[ProviderConfig]) -> String {
    let mut candidate = format!("provider-{millis}");
    let mut suffix = 1;
    while existing.iter().any(|provider| provider.id == candidate) {
        candidate = format!("provider-{millis}-{suffix}");
        suffix += 1;
    }
    candidate
}

/// Generate an id for a new project that does not collide with existing ones.
pub fn new_project_id(existing: &[ProjectEntry]) -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    project_id_for(millis, existing)
}

pub fn project_id_for(millis: u128, existing: &[ProjectEntry]) -> String {
    let mut candidate = format!("project-{millis}");
    let mut suffix = 1;
    while existing.iter().any(|project| project.id == candidate) {
        candidate = format!("project-{millis}-{suffix}");
        suffix += 1;
    }
    candidate
}

/// Run a git command in `directory`, returning trimmed stdout.
pub fn git_output(directory: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(args)
        .output()
        .map_err(|error| {
            format!("CowBot could not run git: {error}. Install git and make sure it is on PATH.")
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("git {} failed", args.join(" "))
        } else {
            stderr
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Resolve a folder to the root of the git work tree that contains it.
pub fn resolve_project_root(path: &str) -> Result<PathBuf, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("Choose a folder to register.".to_string());
    }
    let folder = Path::new(trimmed);
    if !folder.is_dir() {
        return Err(format!(
            "`{trimmed}` is not a folder. Choose an existing repository folder."
        ));
    }
    let root = git_output(folder, &["rev-parse", "--show-toplevel"]).map_err(|error| {
        format!("`{trimmed}` is not inside a git work tree. Choose a repository folder. ({error})")
    })?;
    let root = PathBuf::from(root);
    if root.as_os_str().is_empty() {
        return Err(format!(
            "`{trimmed}` is not inside a git work tree. Choose a repository folder."
        ));
    }
    fs::canonicalize(&root).map_err(|error| {
        format!(
            "failed to resolve the repository root {}: {error}",
            root.display()
        )
    })
}

pub fn project_name(root: &Path) -> String {
    root.file_name()
        .and_then(|name| name.to_str())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("Project")
        .to_string()
}

pub fn same_path(left: &str, right: &str) -> bool {
    #[cfg(windows)]
    {
        left.eq_ignore_ascii_case(right)
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

/// Register a git repository. The returned entry is added to `config`.
pub fn add_project(config: &mut AppConfig, path: &str) -> Result<ProjectEntry, String> {
    let root = resolve_project_root(path)?;
    let canonical = root.display().to_string();
    if let Some(existing) = config
        .projects
        .iter()
        .find(|project| same_path(&project.path, &canonical))
    {
        return Err(format!(
            "`{canonical}` is already registered as '{}'.",
            existing.name
        ));
    }

    let entry = ProjectEntry {
        id: new_project_id(&config.projects),
        name: project_name(&root),
        path: canonical,
        worktree_shared_dirs: Vec::new(),
        worktree_setup: None,
        worktree_archive: None,
    };
    config.projects.push(entry.clone());
    Ok(entry)
}

/// Remove a project from the registry. Files are never touched.
pub fn remove_project(config: &mut AppConfig, id_or_name: &str) -> Result<ProjectEntry, String> {
    let index = config
        .projects
        .iter()
        .position(|project| {
            project.id.eq_ignore_ascii_case(id_or_name)
                || project.name.eq_ignore_ascii_case(id_or_name)
        })
        .ok_or_else(|| format!("project '{id_or_name}' was not found"))?;
    Ok(config.projects.remove(index))
}

/// The branch a project currently has checked out, when it can be read.
pub fn project_current_branch(path: &str) -> Option<String> {
    let directory = Path::new(path);
    if !directory.is_dir() {
        return None;
    }
    git_output(directory, &["symbolic-ref", "--short", "HEAD"])
        .or_else(|_| git_output(directory, &["rev-parse", "--abbrev-ref", "HEAD"]))
        .ok()
        .filter(|branch| !branch.is_empty() && branch != "HEAD")
}

/// Local branches of a project plus the current one.
pub fn project_branches(path: &str) -> Result<ProjectBranches, String> {
    let directory = Path::new(path);
    if !directory.is_dir() {
        return Err(format!("`{path}` is not available on this machine."));
    }
    let current = project_current_branch(path);
    let listing = git_output(
        directory,
        &["for-each-ref", "refs/heads", "--format=%(refname:short)"],
    )?;
    let mut branches = listing
        .lines()
        .map(str::trim)
        .filter(|branch| !branch.is_empty())
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    if let Some(current) = &current {
        if !branches.iter().any(|branch| branch == current) {
            branches.push(current.clone());
        }
    }
    Ok(ProjectBranches { current, branches })
}

/// Report a project's availability and current branch for the settings view.
pub fn project_view(project: &ProjectEntry) -> ProjectView {
    let available = resolve_project_root(&project.path).is_ok();
    ProjectView {
        id: project.id.clone(),
        name: project.name.clone(),
        path: project.path.clone(),
        current_branch: available
            .then(|| project_current_branch(&project.path))
            .flatten(),
        available,
        worktree_shared_dirs: project.worktree_shared_dirs.clone(),
        worktree_setup: project.worktree_setup.clone(),
        worktree_archive: project.worktree_archive.clone(),
    }
}

/// Store a project's worktree environment configuration.
///
/// Shared directory paths are normalized with the same rules the service uses
/// (relative, literal, no escaping); a blank script means none.
pub fn set_project_worktree_config(
    config: &mut AppConfig,
    id_or_name: &str,
    update: ProjectWorktreeConfig,
) -> Result<ProjectEntry, String> {
    let index = config
        .projects
        .iter()
        .position(|project| {
            project.id.eq_ignore_ascii_case(id_or_name)
                || project.name.eq_ignore_ascii_case(id_or_name)
        })
        .ok_or_else(|| format!("project '{id_or_name}' was not found"))?;
    let mut shared_dirs = Vec::new();
    for path in &update.worktree_shared_dirs {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(normalized) = cowbot_core::worktree::normalize_worktree_relative_path(trimmed) {
            if !shared_dirs.contains(&normalized) {
                shared_dirs.push(normalized);
            }
        }
    }
    let script = |value: Option<String>| {
        value
            .map(|script| script.trim().to_string())
            .filter(|script| !script.is_empty())
    };
    let project = &mut config.projects[index];
    project.worktree_shared_dirs = shared_dirs;
    project.worktree_setup = script(update.worktree_setup);
    project.worktree_archive = script(update.worktree_archive);
    Ok(project.clone())
}

/// Drop stale worktree administrative entries for a project.
///
/// Missing folders are already reconciled in the database; this only clears
/// git's own bookkeeping so a new `worktree add` is not blocked by a stale
/// entry.
pub fn prune_project_worktrees(project: &ProjectEntry) {
    let directory = Path::new(&project.path);
    if directory.is_dir() {
        let _ = Command::new("git")
            .arg("-C")
            .arg(directory)
            .args(["worktree", "prune"])
            .output();
    }
}

/// Resolve the active provider, falling back to the offline mock model.
pub fn resolve_active(config: &AppConfig) -> ResolvedModel {
    match config.active_provider() {
        Some(provider) => ResolvedModel {
            kind: ProviderKind::Remote(provider.protocol),
            model: provider.model.clone(),
            base_url: Some(provider.base_url.clone()),
            api_key: provider.api_key.clone(),
        },
        None => ResolvedModel {
            kind: ProviderKind::Mock,
            model: DEFAULT_MODEL.to_string(),
            base_url: None,
            api_key: None,
        },
    }
}

/// Build the LLM client for an effective model configuration.
pub fn build_provider(resolved: &ResolvedModel) -> Arc<dyn LlmProvider> {
    match resolved.kind {
        ProviderKind::Mock => Arc::new(MockLlmProvider::echo()),
        ProviderKind::Remote(protocol) => build_remote_provider(
            protocol,
            resolved.base_url.as_deref().unwrap_or_default(),
            resolved.api_key.clone(),
        ),
    }
}

/// Build a remote LLM client for a protocol and endpoint.
pub fn build_remote_provider(
    protocol: ProviderProtocol,
    base_url: &str,
    api_key: Option<String>,
) -> Arc<dyn LlmProvider> {
    match protocol {
        ProviderProtocol::OpenAi => Arc::new(OpenAiCompatibleProvider::new(base_url, api_key)),
        ProviderProtocol::Anthropic => Arc::new(AnthropicProvider::new(base_url, api_key)),
        ProviderProtocol::OpenAiResponses => Arc::new(ResponsesProvider::new(base_url, api_key)),
    }
}
