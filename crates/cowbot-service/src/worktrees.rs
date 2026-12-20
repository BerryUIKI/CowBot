use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use chrono::Utc;
use cowbot_bus::EventBus;
use cowbot_core::channel::ChannelId;
use cowbot_core::conversation::ConversationSettings;
use cowbot_core::error::{CowError, CowResult};
use cowbot_core::event::{Event, EventPayload};
use cowbot_core::task::{Task, TaskId};
use cowbot_core::tool::{Tool, ToolCall, ToolResult};
use cowbot_core::worktree::{
    load_worktree_include, load_worktree_repo_config, normalize_worktree_relative_path,
    TaskWorktree, TaskWorktreeDiff, WorktreeRepoConfig, WorktreeScriptRun, WorktreeStatus,
    DEFAULT_WORKTREE_SCRIPT_TIMEOUT_SECONDS, WORKTREE_PATCH_LIMIT, WORKTREE_SCRIPT_OUTPUT_LIMIT,
    WORKTREE_STATUS_COMMENT_LIMIT,
};
use cowbot_store::Store;

/// A registered local git project a conversation or task worktree targets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeProjectRef {
    pub project_id: String,
    pub path: String,
    pub base_branch: String,
}

/// Optional per-repository shared directory list resolved from device config.
///
/// Repository `cowbot.yaml` and a user's per-project list are merged before a
/// new worktree is prepared (ADR-0092). The path stays on this machine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeRepoOptions {
    pub shared_dirs: Vec<String>,
    pub setup: Option<String>,
    pub archive: Option<String>,
    pub setup_timeout_seconds: Option<u64>,
    pub archive_timeout_seconds: Option<u64>,
}

impl WorktreeRepoOptions {
    fn merge(&self, config: WorktreeRepoConfig) -> WorktreeRepoConfig {
        let mut merged = config;
        for path in &self.shared_dirs {
            if let Some(path) = normalize_worktree_relative_path(path) {
                if !merged.shared_dirs.contains(&path) {
                    merged.shared_dirs.push(path);
                }
            }
        }
        if self.setup.is_some() {
            merged.setup = self.setup.clone();
        }
        if self.archive.is_some() {
            merged.archive = self.archive.clone();
        }
        if self.setup_timeout_seconds.is_some() {
            merged.setup_timeout_seconds = self.setup_timeout_seconds;
        }
        if self.archive_timeout_seconds.is_some() {
            merged.archive_timeout_seconds = self.archive_timeout_seconds;
        }
        merged
    }
}

type RepoOptionsResolver = Arc<dyn Fn(&str, &str) -> WorktreeRepoOptions + Send + Sync>;
type ProjectResolver = Arc<dyn Fn(&str) -> Option<WorktreeProjectRef> + Send + Sync>;

/// Create, inspect, and discard per-task git worktrees (ADR-0031, ADR-0092).
#[derive(Clone)]
pub struct WorktreeService {
    store: Store,
    bus: EventBus,
    repo_options: Arc<RwLock<Option<RepoOptionsResolver>>>,
    project_resolver: Arc<RwLock<Option<ProjectResolver>>>,
}

impl WorktreeService {
    pub fn new(store: Store, bus: EventBus) -> Self {
        Self {
            store,
            bus,
            repo_options: Arc::new(RwLock::new(None)),
            project_resolver: Arc::new(RwLock::new(None)),
        }
    }

    /// Resolve registered projects by id or name for conversation worktrees.
    pub fn with_project_resolver(self, resolver: ProjectResolver) -> Self {
        self.set_project_resolver(Some(resolver));
        self
    }

    /// Replace the device-local project resolver; safe on a shared service.
    pub fn set_project_resolver(&self, resolver: Option<ProjectResolver>) {
        if let Ok(mut current) = self.project_resolver.write() {
            *current = resolver;
        }
    }

    /// Resolve one registered project by id or name.
    pub fn resolve_project(&self, id_or_name: &str) -> Option<WorktreeProjectRef> {
        self.project_resolver
            .read()
            .ok()
            .and_then(|resolver| resolver.clone())
            .and_then(|resolver| resolver(id_or_name))
    }

    /// Turn on a worktree for a conversation session and validate the project.
    ///
    /// The checkout itself is prepared on the next turn. The permission mode
    /// of the conversation is untouched (ADR-0092).
    pub async fn enable_for_conversation(
        &self,
        channel_id: &ChannelId,
        project: &str,
    ) -> CowResult<(ConversationSettings, WorktreeProjectRef)> {
        let Some(channel) = self.store.get_channel(channel_id).await? else {
            return Err(CowError::Task(format!(
                "conversation '{}' was not found",
                channel_id.0
            )));
        };
        if !channel.is_conversation() {
            return Err(CowError::Task(
                "a worktree can be enabled only for a user-created conversation session"
                    .to_string(),
            ));
        }
        let reference = self.resolve_project(project).ok_or_else(|| {
            CowError::Config(format!(
                "project '{project}' is not registered on this machine"
            ))
        })?;
        let mut settings = self
            .store
            .get_conversation_settings(channel_id)
            .await?
            .ok_or_else(|| {
                CowError::Config(format!("conversation '{}' has no settings", channel_id.0))
            })?;
        if let Some(existing) = &settings.worktree_task_id {
            if let Some(record) = self.store.get_worktree(existing).await? {
                if record.status != WorktreeStatus::Removed
                    && record.project_id != reference.project_id
                {
                    return Err(CowError::Task(format!(
                        "this conversation already has a worktree for project '{}'; discard it before switching projects",
                        record.project_id
                    )));
                }
            }
        }
        settings.worktree_enabled = true;
        settings.worktree_project_id = Some(reference.project_id.clone());
        settings.updated_at = Utc::now();
        self.store.update_conversation_settings(&settings).await?;
        Ok((settings, reference))
    }

    /// Resolve device-local options (user shared directories and scripts)
    /// for a project when a worktree is prepared or discarded.
    pub fn with_repo_options(self, resolver: RepoOptionsResolver) -> Self {
        self.set_repo_options(Some(resolver));
        self
    }

    /// Replace the device-local option resolver; safe on a shared service.
    pub fn set_repo_options(&self, resolver: Option<RepoOptionsResolver>) {
        if let Ok(mut options) = self.repo_options.write() {
            *options = resolver;
        }
    }

    fn options_for(&self, project_id: &str, project_path: &str) -> WorktreeRepoOptions {
        self.repo_options
            .read()
            .ok()
            .and_then(|options| options.clone())
            .map(|resolver| resolver(project_id, project_path))
            .unwrap_or_default()
    }

    /// Record that a task wants a worktree. Nothing is created yet.
    ///
    /// Idempotent: an existing record is returned unchanged.
    pub async fn request(
        &self,
        task_id: &TaskId,
        project_id: &str,
        project_path: &str,
        base_branch: &str,
    ) -> CowResult<TaskWorktree> {
        if let Some(existing) = self.store.get_worktree(task_id).await? {
            return Ok(existing);
        }
        if self.store.get_task(task_id).await?.is_none() {
            return Err(CowError::Task(format!("task '{task_id}' was not found")));
        }

        let now = Utc::now();
        let record = TaskWorktree {
            task_id: task_id.clone(),
            project_id: project_id.to_string(),
            project_path: project_path.to_string(),
            base_branch: base_branch.to_string(),
            branch: String::new(),
            worktree_path: String::new(),
            status: WorktreeStatus::Requested,
            status_comment: None,
            setup: None,
            archive: None,
            created_at: now,
            updated_at: now,
        };
        self.store.save_worktree(&record).await?;
        self.publish(&record);
        Ok(record)
    }

    /// Create the branch and checkout for a requested worktree.
    ///
    /// Idempotent while the record is ready; a discarded or missing worktree
    /// needs a new task.
    pub async fn prepare(&self, task_id: &TaskId) -> CowResult<TaskWorktree> {
        self.prepare_inner(task_id, true).await
    }

    /// Prepare a worktree owned by a conversation turn, reusing the checkout
    /// for later turns of the same conversation (ADR-0092).
    pub async fn prepare_conversation(
        &self,
        task_id: &TaskId,
        project_id: &str,
        project_path: &str,
        base_branch: &str,
    ) -> CowResult<TaskWorktree> {
        if self.store.get_worktree(task_id).await?.is_none() {
            self.request(task_id, project_id, project_path, base_branch)
                .await?;
        }
        self.prepare_inner(task_id, false).await
    }

    async fn prepare_inner(&self, task_id: &TaskId, retry_setup: bool) -> CowResult<TaskWorktree> {
        let mut record = self.required(task_id).await?;
        match record.status {
            WorktreeStatus::Ready => {
                if let Some(setup) = record.setup.as_ref() {
                    if !setup.success && retry_setup {
                        let root = self.resolve_root(&record.project_path).await?;
                        let repo_config = load_worktree_repo_config(&root).unwrap_or_default();
                        let config = self
                            .options_for(&record.project_id, &record.project_path)
                            .merge(repo_config);
                        if let Some(command) = config
                            .setup
                            .clone()
                            .filter(|command| !command.trim().is_empty())
                        {
                            let timeout = config
                                .setup_timeout_seconds
                                .unwrap_or(DEFAULT_WORKTREE_SCRIPT_TIMEOUT_SECONDS);
                            let run = run_worktree_script(
                                command,
                                Path::new(&record.worktree_path),
                                timeout,
                            )
                            .await;
                            record.setup = Some(run.clone());
                            record.updated_at = Utc::now();
                            self.store.save_worktree(&record).await?;
                            self.publish(&record);
                            if !run.success {
                                let detail = if run.output.trim().is_empty() {
                                    format!("setup script failed ({})", run.command)
                                } else {
                                    format!("setup script failed: {}", run.output.trim())
                                };
                                return Err(CowError::Task(detail));
                            }
                            return Ok(record);
                        }
                    }
                }
                return Ok(record);
            }
            WorktreeStatus::Requested => {}
            WorktreeStatus::Removed => {
                return Err(CowError::Task(
                    "this task's worktree was discarded; create a new task to run in a worktree"
                        .to_string(),
                ))
            }
            WorktreeStatus::Missing => {
                return Err(CowError::Task(
                    "the worktree folder is missing. Discard this worktree and create a new task"
                        .to_string(),
                ))
            }
        }

        let Some(task) = self.store.get_task(task_id).await? else {
            return Err(CowError::Task(format!("task '{task_id}' was not found")));
        };
        let root = self.resolve_root(&record.project_path).await?;
        record.project_path = root.display().to_string();
        self.validate_base(&root, &record.base_branch).await?;

        let slug = slug_for(&task);
        let branch = format!("cowbot/{slug}");
        let worktree_path = root.join(".cowbot").join("worktrees").join(&slug);
        if worktree_path.exists() {
            return Err(CowError::Task(format!(
                "the worktree path {} already exists. Remove it or create a new task",
                worktree_path.display()
            )));
        }
        if self
            .ref_exists(&root, &format!("refs/heads/{branch}"))
            .await?
        {
            return Err(CowError::Task(format!(
                "branch '{branch}' already exists in {}. Delete it or create a new task",
                root.display()
            )));
        }

        self.ensure_excluded(&root).await?;
        if let Some(parent) = worktree_path.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                CowError::Task(format!("failed to create {}: {error}", parent.display()))
            })?;
        }

        let worktree_text = worktree_path
            .canonicalize()
            .unwrap_or_else(|_| worktree_path.to_path_buf())
            .display()
            .to_string();
        if let Err(error) = self
            .git_output(
                &root,
                &[
                    "worktree",
                    "add",
                    "-b",
                    &branch,
                    &worktree_text,
                    &record.base_branch,
                ],
            )
            .await
        {
            return Err(CowError::Task(format!(
                "git could not create the worktree at {worktree_text}: {error}"
            )));
        }

        record.branch = branch;
        record.worktree_path = worktree_path
            .canonicalize()
            .unwrap_or_else(|_| worktree_path.to_path_buf())
            .display()
            .to_string();
        let repo_config = match load_worktree_repo_config(&root) {
            Ok(config) => config,
            Err(error) => {
                let _ = self
                    .discard_created_checkout(&root, &record.branch, &worktree_path)
                    .await;
                return Err(error);
            }
        };
        let options = self.options_for(&record.project_id, &record.project_path);
        let config = options.merge(repo_config);
        if let Err(error) = self
            .prepare_environment(&root, &worktree_path, &config, &mut record)
            .await
        {
            let _ = self
                .discard_created_checkout(&root, &record.branch, &worktree_path)
                .await;
            // Keep the setup outcome on the record so task detail shows why
            // preparation failed; the checkout itself is removed and the
            // record stays requested for another run.
            if record.setup.is_some() {
                record.status = WorktreeStatus::Requested;
                record.branch.clear();
                record.worktree_path.clear();
                record.updated_at = Utc::now();
                self.store.save_worktree(&record).await?;
                self.publish(&record);
            }
            return Err(error);
        }
        record.status = WorktreeStatus::Ready;
        record.updated_at = Utc::now();
        self.store.save_worktree(&record).await?;
        self.publish(&record);
        Ok(record)
    }

    /// Remove the checkout and branch, keeping the record for history.
    pub async fn discard(&self, task_id: &TaskId) -> CowResult<TaskWorktree> {
        let mut record = self.required(task_id).await?;
        if record.status == WorktreeStatus::Removed {
            return Ok(record);
        }

        let project_available = Path::new(&record.project_path).is_dir();
        let worktree_exists =
            !record.worktree_path.is_empty() && Path::new(&record.worktree_path).exists();
        if worktree_exists {
            let repo_config =
                load_worktree_repo_config(Path::new(&record.project_path)).unwrap_or_default();
            let config = self
                .options_for(&record.project_id, &record.project_path)
                .merge(repo_config);
            if let Some(command) = config.archive.filter(|command| !command.trim().is_empty()) {
                let timeout = config
                    .archive_timeout_seconds
                    .unwrap_or(DEFAULT_WORKTREE_SCRIPT_TIMEOUT_SECONDS);
                let run =
                    run_worktree_script(command, Path::new(&record.worktree_path), timeout).await;
                record.archive = Some(run);
            }
        }
        if project_available && worktree_exists {
            self.git_output(
                Path::new(&record.project_path),
                &["worktree", "remove", "--force", &record.worktree_path],
            )
            .await?;
        } else if project_available {
            // The folder is gone but git may still think the branch is in use;
            // prune its stale administrative entry before deleting the branch.
            let _ = self
                .git_output(Path::new(&record.project_path), &["worktree", "prune"])
                .await;
        }
        if project_available && !record.branch.is_empty() {
            let reference = format!("refs/heads/{}", record.branch);
            if self
                .ref_exists(Path::new(&record.project_path), &reference)
                .await?
            {
                self.git_output(
                    Path::new(&record.project_path),
                    &["branch", "-D", &record.branch],
                )
                .await?;
            }
        }

        record.status = WorktreeStatus::Removed;
        record.updated_at = Utc::now();
        self.store.save_worktree(&record).await?;
        self.publish(&record);
        Ok(record)
    }

    /// Store a free-text checkpoint on a worktree record without opening chat.
    ///
    /// An empty string clears the comment. The latest state is published on
    /// `WorktreeUpdated` so sidebar cards refresh.
    pub async fn set_status_comment(
        &self,
        task_id: &TaskId,
        comment: &str,
    ) -> CowResult<TaskWorktree> {
        let mut record = self.required(task_id).await?;
        let trimmed = comment.trim();
        if trimmed.chars().count() > WORKTREE_STATUS_COMMENT_LIMIT {
            return Err(CowError::Task(format!(
                "the worktree status comment is longer than {WORKTREE_STATUS_COMMENT_LIMIT} characters"
            )));
        }
        record.status_comment = (!trimmed.is_empty()).then(|| trimmed.to_string());
        record.updated_at = Utc::now();
        self.store.save_worktree(&record).await?;
        self.publish(&record);
        Ok(record)
    }

    /// Status, diffstat, and patch of a ready worktree.
    pub async fn diff(&self, task_id: &TaskId) -> CowResult<TaskWorktreeDiff> {
        let record = self.required(task_id).await?;
        if record.status != WorktreeStatus::Ready {
            return Err(CowError::Task(format!(
                "worktree '{}' is {:?}; there is no diff to show",
                record.task_id, record.status
            )));
        }
        let path = Path::new(&record.worktree_path);
        if !path.is_dir() {
            return Err(CowError::Task(format!(
                "worktree folder {} is missing",
                record.worktree_path
            )));
        }

        let status = self.git_output(path, &["status", "--porcelain"]).await?;
        let stat = self
            .git_output(path, &["diff", &record.base_branch, "--stat"])
            .await?;
        let patch = self
            .git_output(path, &["diff", &record.base_branch])
            .await?;
        let (patch, truncated) = cap_patch(patch);
        Ok(TaskWorktreeDiff {
            status,
            stat,
            patch,
            truncated,
        })
    }

    pub async fn get(&self, task_id: &TaskId) -> CowResult<Option<TaskWorktree>> {
        self.store.get_worktree(task_id).await
    }

    pub async fn list(&self) -> CowResult<Vec<TaskWorktree>> {
        self.store.list_worktrees().await
    }

    /// Mark ready records whose folder disappeared as missing.
    pub async fn reconcile(&self) -> CowResult<Vec<TaskWorktree>> {
        let mut changed = Vec::new();
        for mut record in self.store.list_worktrees().await? {
            if record.status == WorktreeStatus::Ready && !Path::new(&record.worktree_path).exists()
            {
                record.status = WorktreeStatus::Missing;
                record.updated_at = Utc::now();
                self.store.save_worktree(&record).await?;
                self.publish(&record);
                changed.push(record);
            }
        }
        Ok(changed)
    }

    async fn prepare_environment(
        &self,
        root: &Path,
        worktree: &Path,
        config: &WorktreeRepoConfig,
        record: &mut TaskWorktree,
    ) -> CowResult<()> {
        let mut shared = Vec::new();
        for raw in &config.shared_dirs {
            let Some(relative) = normalize_worktree_relative_path(raw) else {
                continue;
            };
            if shared.contains(&relative) {
                continue;
            }
            shared.push(relative);
        }
        let include_paths = load_worktree_include(root);
        let ignored = ignored_paths(root, &shared, &include_paths).await?;
        let mut selected_shared = Vec::new();
        for path in shared {
            let source = root.join(&path);
            let target = worktree.join(&path);
            if source.is_dir()
                && !target.exists()
                && ignored.contains(&path)
                && !is_tracked(root, &path).await?
            {
                selected_shared.push(path);
            }
        }
        let mut selected_include = Vec::new();
        for path in include_paths {
            let source = root.join(&path);
            let target = worktree.join(&path);
            if source.exists()
                && !target.exists()
                && ignored.contains(&path)
                && !is_tracked(root, &path).await?
            {
                selected_include.push(path);
            }
        }
        let shared_for_task = selected_shared.clone();
        let include_for_task = selected_include.clone();
        let root_for_io = root.to_path_buf();
        let worktree_for_io = worktree.to_path_buf();
        tokio::task::spawn_blocking(move || {
            let root = &root_for_io;
            let worktree = &worktree_for_io;
            for relative in &shared_for_task {
                let source = root.join(relative);
                let target = worktree.join(relative);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent).map_err(|error| {
                        CowError::Task(format!("failed to create {}: {error}", parent.display()))
                    })?;
                }
                if let Err(error) = clone_dir(&source, &target) {
                    if target.exists() {
                        let _ = fs::remove_dir_all(&target);
                    }
                    if let Err(link_error) = symlink_dir(&source, &target) {
                        if let Err(copy_error) = copy_include(&source, &target) {
                            return Err(CowError::Task(format!(
                                "could not share '{}' in the worktree: clone failed ({error}); symlink failed ({link_error}); copy failed ({copy_error})",
                                relative
                            )));
                        }
                    }
                }
            }
            for relative in &include_for_task {
                let source = root.join(relative);
                let target = worktree.join(relative);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent).map_err(|error| {
                        CowError::Task(format!("failed to create {}: {error}", parent.display()))
                    })?;
                }
                copy_include(&source, &target).map_err(|error| {
                    CowError::Task(format!(
                        "could not copy included path '{}' into the worktree: {error}",
                        relative
                    ))
                })?;
            }
            Ok::<(), CowError>(())
        })
        .await
        .map_err(|error| CowError::Task(format!("worktree environment task failed: {error}")))??;

        let mut excludes = selected_shared;
        excludes.extend(selected_include);
        if !excludes.is_empty() {
            let mut expanded = Vec::new();
            for path in &excludes {
                let mut current = path.as_str();
                loop {
                    if !expanded.contains(&current.to_string()) {
                        expanded.push(current.to_string());
                    }
                    match current.rsplit_once('/') {
                        Some((parent, _)) if !parent.is_empty() => current = parent,
                        _ => break,
                    }
                }
            }
            append_exclude_many(root, &expanded).await?;
        }
        if let Some(command) = config
            .setup
            .clone()
            .filter(|command| !command.trim().is_empty())
        {
            let timeout = config
                .setup_timeout_seconds
                .unwrap_or(DEFAULT_WORKTREE_SCRIPT_TIMEOUT_SECONDS);
            let run = run_worktree_script(command, worktree, timeout).await;
            record.setup = Some(run.clone());
            if !run.success {
                let detail = if run.output.trim().is_empty() {
                    format!("setup script failed ({})", run.command)
                } else {
                    format!("setup script failed: {}", run.output.trim())
                };
                return Err(CowError::Task(detail));
            }
        }
        Ok(())
    }

    async fn discard_created_checkout(
        &self,
        root: &Path,
        branch: &str,
        worktree_path: &Path,
    ) -> CowResult<()> {
        let worktree_text = worktree_path
            .canonicalize()
            .unwrap_or_else(|_| worktree_path.to_path_buf())
            .display()
            .to_string();
        let _ = self
            .git_output(root, &["worktree", "remove", "--force", &worktree_text])
            .await;
        if !branch.is_empty() {
            let reference = format!("refs/heads/{branch}");
            if self.ref_exists(root, &reference).await.unwrap_or(false) {
                let _ = self.git_output(root, &["branch", "-D", branch]).await;
            }
        }
        Ok(())
    }

    async fn required(&self, task_id: &TaskId) -> CowResult<TaskWorktree> {
        self.store
            .get_worktree(task_id)
            .await?
            .ok_or_else(|| CowError::Task(format!("task '{task_id}' has no worktree")))
    }

    async fn resolve_root(&self, project_path: &str) -> CowResult<PathBuf> {
        let root = PathBuf::from(project_path);
        if !root.is_dir() {
            return Err(CowError::Task(format!(
                "project folder {} is not available on this machine",
                root.display()
            )));
        }
        let toplevel = self
            .git_output(&root, &["rev-parse", "--show-toplevel"])
            .await
            .map_err(|error| {
                CowError::Task(format!(
                    "{} is not a git repository: {error}",
                    root.display()
                ))
            })?;
        Ok(PathBuf::from(toplevel))
    }

    async fn validate_base(&self, root: &Path, base_branch: &str) -> CowResult<()> {
        if self
            .ref_exists(root, &format!("refs/heads/{base_branch}"))
            .await?
        {
            return Ok(());
        }
        let branches = self
            .git_output(
                root,
                &["for-each-ref", "refs/heads", "--format=%(refname:short)"],
            )
            .await
            .unwrap_or_default();
        let branches = branches.replace('\n', ", ");
        Err(CowError::Task(format!(
            "base branch '{base_branch}' does not exist in {}. Available branches: {branches}",
            root.display()
        )))
    }

    async fn ref_exists(&self, directory: &Path, reference: &str) -> CowResult<bool> {
        let output = self
            .git_raw(directory, &["show-ref", "--verify", "--quiet", reference])
            .await?;
        Ok(output.status.success())
    }

    /// Append `.cowbot/` to the repository's local exclude file.
    async fn ensure_excluded(&self, root: &Path) -> CowResult<()> {
        let git_path = self
            .git_output(root, &["rev-parse", "--git-path", "info/exclude"])
            .await?;
        let exclude = PathBuf::from(git_path);
        let exclude = if exclude.is_absolute() {
            exclude
        } else {
            root.join(exclude)
        };
        tokio::task::spawn_blocking(move || append_exclude(&exclude))
            .await
            .map_err(|error| {
                CowError::Task(format!("failed to update .git/info/exclude: {error}"))
            })??;
        Ok(())
    }

    async fn git_output(&self, directory: &Path, args: &[&str]) -> CowResult<String> {
        let output = self.git_raw(directory, args).await?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(CowError::Task(if stderr.is_empty() {
                format!("git {} failed", args.join(" "))
            } else {
                stderr
            }));
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    async fn git_raw(&self, directory: &Path, args: &[&str]) -> CowResult<Output> {
        let directory = directory.to_path_buf();
        let args = args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        tokio::task::spawn_blocking(move || {
            Command::new("git")
                .arg("-C")
                .arg(&directory)
                .args(&args)
                .output()
        })
        .await
        .map_err(|error| CowError::Task(format!("git task failed: {error}")))?
        .map_err(|error| {
            CowError::Task(format!(
                "could not run git: {error}. Install git and make sure it is on PATH."
            ))
        })
    }

    fn publish(&self, record: &TaskWorktree) {
        self.bus.publish(Event::new(EventPayload::WorktreeUpdated {
            task_id: record.task_id.clone(),
            status: record.status,
            status_comment: record.status_comment.clone(),
        }));
    }
}

/// Slug and four id characters used for the branch and folder name.
pub fn slug_for(task: &Task) -> String {
    let source = if task.title.trim().is_empty() {
        task.description.as_str()
    } else {
        task.title.as_str()
    };
    let mut slug = String::new();
    let mut pending_dash = false;
    for character in source.chars().flat_map(char::to_lowercase) {
        if character.is_ascii_alphanumeric() {
            if pending_dash && !slug.is_empty() {
                slug.push('-');
            }
            pending_dash = false;
            slug.push(character);
            if slug.len() >= 32 {
                break;
            }
        } else if !slug.is_empty() {
            pending_dash = true;
        }
    }
    let slug = slug.trim_end_matches('-');
    let slug = if slug.is_empty() { "task" } else { slug };
    let suffix = task
        .id
        .0
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .take(4)
        .collect::<String>();
    format!("{slug}-{suffix}")
}

fn cap_patch(patch: String) -> (String, bool) {
    if patch.len() <= WORKTREE_PATCH_LIMIT {
        return (patch, false);
    }
    let mut end = WORKTREE_PATCH_LIMIT;
    while !patch.is_char_boundary(end) {
        end -= 1;
    }
    (patch[..end].to_string(), true)
}

fn append_exclude(path: &Path) -> CowResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            CowError::Task(format!("failed to create {}: {error}", parent.display()))
        })?;
    }
    let contents = fs::read_to_string(path).unwrap_or_default();
    if contents
        .lines()
        .any(|line| matches!(line.trim(), ".cowbot" | ".cowbot/"))
    {
        return Ok(());
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|error| CowError::Task(format!("failed to open {}: {error}", path.display())))?;
    if !contents.is_empty() && !contents.ends_with('\n') {
        writeln!(file).map_err(|error| CowError::Task(error.to_string()))?;
    }
    writeln!(file, ".cowbot/").map_err(|error| CowError::Task(error.to_string()))?;
    Ok(())
}

async fn ignored_paths(
    root: &Path,
    shared: &[String],
    include: &[String],
) -> CowResult<std::collections::HashSet<String>> {
    let mut ignored = std::collections::HashSet::new();
    for path in shared.iter().chain(include.iter()) {
        let output = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["check-ignore", "-q", "--", path])
            .output()
            .map_err(|error| CowError::Task(format!("could not run git: {error}")))?;
        if output.status.success() {
            ignored.insert(path.clone());
        }
    }
    Ok(ignored)
}

async fn is_tracked(root: &Path, path: &str) -> CowResult<bool> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "--error-unmatch", "--", path])
        .output()
        .map_err(|error| CowError::Task(format!("could not run git: {error}")))?;
    Ok(output.status.success())
}

fn clone_dir(source: &Path, target: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        let status = Command::new("cp")
            .arg("-cR")
            .arg(source)
            .arg(target)
            .status()?;
        if status.success() {
            return Ok(());
        }
    }
    let status = Command::new("cp")
        .arg("-R")
        .arg(source)
        .arg(target)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other("cp failed"))
    }
}

fn symlink_dir(source: &Path, target: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(source, target)
    }
    #[cfg(windows)]
    {
        cmd_symlink_dir(source, target)
    }
}

#[cfg(windows)]
fn cmd_symlink_dir(source: &Path, target: &Path) -> std::io::Result<()> {
    let status = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(target)
        .arg(source)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            "mklink /J failed",
        ))
    }
}

fn copy_include(source: &Path, target: &Path) -> std::io::Result<()> {
    if source.is_dir() {
        fs::create_dir_all(target)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_include(&entry.path(), &target.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(source, target).map(|_| ())
    }
}

async fn append_exclude_many(root: &Path, paths: &[String]) -> CowResult<()> {
    let git_path = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--git-path", "info/exclude"])
        .output()
        .map_err(|error| CowError::Task(format!("could not run git: {error}")))?;
    if !git_path.status.success() {
        return Ok(());
    }
    let raw = String::from_utf8_lossy(&git_path.stdout).trim().to_string();
    let exclude = PathBuf::from(raw);
    let exclude = if exclude.is_absolute() {
        exclude
    } else {
        root.join(exclude)
    };
    let paths = paths.to_vec();
    tokio::task::spawn_blocking(move || {
        if let Some(parent) = exclude.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                CowError::Task(format!("failed to create {}: {error}", parent.display()))
            })?;
        }
        let existing = fs::read_to_string(&exclude).unwrap_or_default();
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&exclude)
            .map_err(|error| {
                CowError::Task(format!("failed to open {}: {error}", exclude.display()))
            })?;
        if !existing.is_empty() && !existing.ends_with('\n') {
            writeln!(file).map_err(|error| CowError::Task(error.to_string()))?;
        }
        for path in paths {
            if existing.lines().any(|line| line.trim() == path) {
                continue;
            }
            writeln!(file, "{path}").map_err(|error| CowError::Task(error.to_string()))?;
        }
        Ok::<(), CowError>(())
    })
    .await
    .map_err(|error| CowError::Task(format!("failed to update .git/info/exclude: {error}")))??;
    Ok(())
}

async fn run_worktree_script(
    command: String,
    worktree: &Path,
    timeout_seconds: u64,
) -> WorktreeScriptRun {
    let mut process = if cfg!(windows) {
        let mut cmd = tokio::process::Command::new("cmd");
        cmd.arg("/C").arg(&command);
        cmd
    } else {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c").arg(&command);
        cmd
    };
    process.current_dir(worktree);
    process.kill_on_drop(true);
    process.stdin(std::process::Stdio::null());
    let timeout = std::time::Duration::from_secs(timeout_seconds.max(1));
    match tokio::time::timeout(timeout, process.output()).await {
        Err(_) => WorktreeScriptRun {
            command,
            success: false,
            exit_code: None,
            timed_out: true,
            output: format!("script timed out after {timeout_seconds} s"),
        },
        Ok(Err(error)) => WorktreeScriptRun {
            command,
            success: false,
            exit_code: None,
            timed_out: false,
            output: format!("script could not start: {error}"),
        },
        Ok(Ok(output)) => {
            let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
            let stderr = String::from_utf8_lossy(&output.stderr);
            if !stderr.trim().is_empty() {
                if !combined.is_empty() && !combined.ends_with('\n') {
                    combined.push('\n');
                }
                combined.push_str(&stderr);
            }
            let success = output.status.success();
            let exit_code = output.status.code();
            WorktreeScriptRun {
                command,
                success,
                exit_code,
                timed_out: false,
                output: cap_script_output(combined.trim_end()),
            }
        }
    }
}

fn cap_script_output(text: &str) -> String {
    let count = text.chars().count();
    if count <= WORKTREE_SCRIPT_OUTPUT_LIMIT {
        return text.to_string();
    }
    let truncated: String = text
        .chars()
        .skip(count - WORKTREE_SCRIPT_OUTPUT_LIMIT)
        .collect();
    format!("…{truncated}")
}

/// Name of the per-assignment tool that records a worktree status comment.
pub const WORKTREE_STATUS_TOOL_NAME: &str = "worktree_status";

/// A `worktree_status` call bound to the task or conversation that owns a
/// worktree (ADR-0092).
///
/// The scheduler offers it to an assignment running in a worktree, so a task
/// run or a conversation turn can post a short checkpoint for the sidebar card
/// without changing the repository or the permission mode. A conversation's
/// owner task is looked up per call, so enabling a worktree later in the same
/// session still resolves its checkout.
pub struct WorktreeStatusTool {
    store: Store,
    bus: EventBus,
    owner: TaskId,
    conversation: Option<ChannelId>,
}

impl WorktreeStatusTool {
    pub fn new(store: Store, bus: EventBus, owner: TaskId) -> Self {
        Self {
            store,
            bus,
            owner,
            conversation: None,
        }
    }

    pub fn for_conversation(
        store: Store,
        bus: EventBus,
        channel_id: ChannelId,
        owner: TaskId,
    ) -> Self {
        Self {
            store,
            bus,
            owner,
            conversation: Some(channel_id),
        }
    }

    async fn record_id(&self) -> CowResult<TaskId> {
        if let Some(channel_id) = &self.conversation {
            if let Some(settings) = self.store.get_conversation_settings(channel_id).await? {
                if settings.worktree_enabled {
                    if let Some(owner) = settings.worktree_task_id {
                        return Ok(owner);
                    }
                }
            }
        }
        Ok(self.owner.clone())
    }
}

#[async_trait]
impl Tool for WorktreeStatusTool {
    fn name(&self) -> &str {
        WORKTREE_STATUS_TOOL_NAME
    }

    fn description(&self) -> &str {
        "Record a short free-text checkpoint on the git worktree card of this turn or task, for example 'todo', 'in-progress', 'in-review', or 'completed'. Pass an empty comment to clear it. This only updates the local worktree record; it does not commit, change files, or change the permission mode."
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "comment": {
                    "type": "string",
                    "description": "Checkpoint text, at most 280 characters. An empty string clears it."
                }
            },
            "required": ["comment"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, call: &ToolCall) -> Result<ToolResult, CowError> {
        let Some(comment) = call
            .arguments
            .get("comment")
            .and_then(|value| value.as_str())
        else {
            return Ok(ToolResult::failure(
                &call.id,
                "comment is required and must be a string",
            ));
        };
        let owner = match self.record_id().await {
            Ok(owner) => owner,
            Err(error) => return Ok(ToolResult::failure(&call.id, error.to_string())),
        };
        let service = WorktreeService::new(self.store.clone(), self.bus.clone());
        match service.set_status_comment(&owner, comment).await {
            Ok(record) => Ok(ToolResult::success(
                &call.id,
                serde_json::json!({
                    "branch": record.branch,
                    "status_comment": record.status_comment,
                })
                .to_string(),
            )),
            Err(error) => Ok(ToolResult::failure(&call.id, error.to_string())),
        }
    }
}

/// The checkout note added to the platform prompt of a worktree turn.
pub fn worktree_checkout_note(record: &TaskWorktree) -> String {
    format!(
        "Git worktree: this conversation runs in an isolated checkout at {} on branch {}          (base branch {}). read_file, write_file, and execute_code are rooted there; do not          modify the main checkout. Record a short checkpoint with worktree_status when useful.",
        record.worktree_path, record.branch, record.base_branch
    )
}

/// Clone a tool registry with its host file and command tools rooted at a
/// worktree checkout (ADR-0092).
///
/// Client-backed workspace tools stay as they are; only the tools that touch
/// this machine's filesystem or shell are replaced, matching the desktop's
/// `rooted_tools`.
pub fn rooted_worktree_tools(
    tools: &cowbot_tools::ToolRegistry,
    root: &Path,
) -> cowbot_tools::ToolRegistry {
    let mut rooted = tools.clone();
    rooted.register(Arc::new(cowbot_tools::CodeExecutionTool::new(Arc::new(
        cowbot_tools::SubprocessSandbox::new(Some(root.to_path_buf())),
    ))));
    rooted.register(Arc::new(cowbot_tools::ReadFileTool::new(Some(
        root.to_path_buf(),
    ))));
    rooted.register(Arc::new(cowbot_tools::WriteFileTool::new(Some(
        root.to_path_buf(),
    ))));
    rooted
}

/// Name of the profile-granted tool that enables a conversation worktree.
pub const ENABLE_WORKTREE_TOOL_NAME: &str = "enable_worktree";

/// A profile-granted `enable_worktree` call bound to the current conversation
/// (ADR-0092).
///
/// The tool changes only the conversation's worktree settings; the next turn
/// prepares the checkout. It never changes the permission mode.
pub struct EnableWorktreeTool {
    worktrees: WorktreeService,
    channel_id: Option<ChannelId>,
}

impl EnableWorktreeTool {
    pub fn new(worktrees: WorktreeService, channel_id: Option<ChannelId>) -> Self {
        Self {
            worktrees,
            channel_id,
        }
    }
}

#[async_trait]
impl Tool for EnableWorktreeTool {
    fn name(&self) -> &str {
        ENABLE_WORKTREE_TOOL_NAME
    }

    fn description(&self) -> &str {
        "Turn on an isolated git worktree for this conversation session. Choose a registered project; the next turn prepares a checkout and branch, and file and command tools run there. The conversation's permission mode does not change."
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "project": {
                    "type": "string",
                    "description": "Registered project name or id."
                }
            },
            "required": ["project"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, call: &ToolCall) -> Result<ToolResult, CowError> {
        let Some(channel_id) = &self.channel_id else {
            return Ok(ToolResult::failure(
                &call.id,
                "enable_worktree works only inside a conversation session",
            ));
        };
        let Some(project) = call
            .arguments
            .get("project")
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return Ok(ToolResult::failure(
                &call.id,
                "project is required and must be a non-empty string",
            ));
        };
        match self
            .worktrees
            .enable_for_conversation(channel_id, project)
            .await
        {
            Ok((_settings, reference)) => Ok(ToolResult::success(
                &call.id,
                serde_json::json!({
                    "project": reference.project_id,
                    "project_path": reference.path,
                    "base_branch": reference.base_branch,
                    "enabled": true,
                    "note": "The next turn of this conversation will run in a new worktree checkout. The permission mode is unchanged.",
                })
                .to_string(),
            )),
            Err(error) => Ok(ToolResult::failure(&call.id, error.to_string())),
        }
    }
}
