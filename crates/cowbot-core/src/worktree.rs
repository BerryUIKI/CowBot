use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::task::TaskId;

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// Lifecycle of a task's git worktree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeStatus {
    /// The task asked for a worktree; nothing has been created yet.
    Requested,
    /// The worktree exists at `worktree_path` on `branch`.
    Ready,
    /// The user discarded the worktree; the record is kept for history.
    Removed,
    /// The recorded worktree folder no longer exists on disk.
    Missing,
}

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// Outcome of one worktree setup or archive script (ADR-0092).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeScriptRun {
    /// The configured command line that ran.
    pub command: String,
    /// Whether the command exited successfully.
    pub success: bool,
    /// Exit code when the command exited normally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// Whether the command was stopped at its timeout.
    #[serde(default)]
    pub timed_out: bool,
    /// Combined stdout and stderr, capped for display.
    #[serde(default)]
    pub output: String,
}

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// One task's git worktree.
///
/// Records are keyed by the owning task (the run group task for a crew run)
/// and are local to this machine: they are never exported in a `.cowpkg`
/// package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskWorktree {
    pub task_id: TaskId,
    pub project_id: String,
    /// Canonical repository root the worktree belongs to.
    pub project_path: String,
    pub base_branch: String,
    /// Branch created for the worktree, for example `cowbot/fix-login-a1b2`.
    pub branch: String,
    /// Folder of the checkout, for example `<repo>/.cowbot/worktrees/fix-login-a1b2`.
    pub worktree_path: String,
    pub status: WorktreeStatus,
    /// Free-text checkpoint shown on the sidebar background card (ADR-0092).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_comment: Option<String>,
    /// Setup script that ran while preparing the worktree (ADR-0092).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<WorktreeScriptRun>,
    /// Archive script that ran before the worktree was discarded (ADR-0092).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive: Option<WorktreeScriptRun>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// A worktree's uncommitted state relative to its base branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskWorktreeDiff {
    /// `git status --porcelain` output.
    pub status: String,
    /// `git diff <base> --stat` output.
    pub stat: String,
    /// Full patch, capped at 256 KiB.
    pub patch: String,
    /// Whether `patch` was cut at the cap.
    pub truncated: bool,
}

/// Maximum number of bytes returned in [`TaskWorktreeDiff::patch`].
pub const WORKTREE_PATCH_LIMIT: usize = 256 * 1024;

/// Maximum characters kept in a worktree status comment.
pub const WORKTREE_STATUS_COMMENT_LIMIT: usize = 280;

/// Maximum characters of setup or archive script output kept on the record.
pub const WORKTREE_SCRIPT_OUTPUT_LIMIT: usize = 4_000;

/// Repository worktree configuration file read from the repository root.
pub const WORKTREE_CONFIG_FILE: &str = "cowbot.yaml";

/// File listing ignored paths copied into a new worktree.
pub const WORKTREE_INCLUDE_FILE: &str = ".worktreeinclude";

/// Default timeout for a setup or archive script.
pub const DEFAULT_WORKTREE_SCRIPT_TIMEOUT_SECONDS: u64 = 300;

/// Repository-owned worktree preparation supplied by `cowbot.yaml`.
///
/// Example:
/// ```yaml
/// worktree:
///   shared_dirs:
///     - node_modules
///   setup: npm ci
///   archive: echo archiving
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeRepoConfig {
    /// Existing ignored directories the new checkout shares.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared_dirs: Vec<String>,
    /// Shell command that runs in a new worktree during preparation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<String>,
    /// Shell command that runs in a worktree before it is discarded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive: Option<String>,
    /// Setup timeout in seconds; the service default is used when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_timeout_seconds: Option<u64>,
    /// Archive timeout in seconds; the service default is used when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_timeout_seconds: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
struct RepoConfigFile {
    #[serde(default)]
    worktree: WorktreeRepoConfig,
}

/// Parse the `worktree` section of a repository's `cowbot.yaml`.
pub fn parse_worktree_repo_config(contents: &str) -> crate::error::CowResult<WorktreeRepoConfig> {
    use crate::error::CowError;
    let trimmed = contents.trim();
    if trimmed.is_empty() {
        return Ok(WorktreeRepoConfig::default());
    }
    let file: RepoConfigFile = serde_yaml::from_str(trimmed)
        .map_err(|error| CowError::Config(format!("{WORKTREE_CONFIG_FILE}: {error}")))?;
    Ok(file.worktree)
}

/// Read the repository's worktree configuration, or defaults when absent.
pub fn load_worktree_repo_config(
    root: &std::path::Path,
) -> crate::error::CowResult<WorktreeRepoConfig> {
    use crate::error::CowError;
    let path = root.join(WORKTREE_CONFIG_FILE);
    if !path.is_file() {
        return Ok(WorktreeRepoConfig::default());
    }
    let contents = std::fs::read_to_string(&path)
        .map_err(|error| CowError::Config(format!("could not read {}: {error}", path.display())))?;
    parse_worktree_repo_config(&contents)
}

/// Parse `.worktreeinclude` into literal relative paths.
///
/// Blank lines, `#` comments, glob patterns, absolute paths, and paths that
/// escape the repository are ignored: the file names exact files or folders.
pub fn parse_worktree_include(contents: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(path) = normalize_worktree_relative_path(trimmed) {
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
    }
    paths
}

/// Read `.worktreeinclude`, returning no paths when the file is absent.
pub fn load_worktree_include(root: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(root.join(WORKTREE_INCLUDE_FILE))
        .map(|contents| parse_worktree_include(&contents))
        .unwrap_or_default()
}

/// Validate a literal repository-relative path for worktree preparation.
///
/// The path must be relative, must not contain `..`, and must not use a glob
/// or brace pattern. It is returned with `/` separators and without leading
/// `./`.
pub fn normalize_worktree_relative_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim().replace('\\', "/");
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.starts_with('~')
        || trimmed.starts_with('!')
        || trimmed.contains('*')
        || trimmed.contains('?')
        || trimmed.contains('[')
        || trimmed.contains(']')
        || trimmed.contains('{')
        || trimmed.contains('}')
    {
        return None;
    }
    let mut parts = Vec::new();
    for part in trimmed.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return None;
        }
        parts.push(part);
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_config_parses_shared_dirs_and_scripts() {
        let config = parse_worktree_repo_config(
            "worktree:\n  shared_dirs:\n    - node_modules\n    - .cache\n  setup: npm ci\n  archive: echo bye\n  setup_timeout_seconds: 45\n  archive_timeout_seconds: 15\n",
        )
        .unwrap();
        assert_eq!(config.shared_dirs, vec!["node_modules", ".cache"]);
        assert_eq!(config.setup.as_deref(), Some("npm ci"));
        assert_eq!(config.archive.as_deref(), Some("echo bye"));
        assert_eq!(config.setup_timeout_seconds, Some(45));
        assert_eq!(config.archive_timeout_seconds, Some(15));
    }

    #[test]
    fn repo_config_defaults_when_absent_or_blank() {
        assert_eq!(
            parse_worktree_repo_config("").unwrap(),
            WorktreeRepoConfig::default()
        );
        assert_eq!(
            parse_worktree_repo_config("  \n").unwrap(),
            WorktreeRepoConfig::default()
        );
        // Other top-level sections are ignored.
        let config =
            parse_worktree_repo_config("name: demo\nworktree:\n  shared_dirs:\n    - dist\n")
                .unwrap();
        assert_eq!(config.shared_dirs, vec!["dist"]);
    }

    #[test]
    fn repo_config_reports_invalid_yaml() {
        let error = parse_worktree_repo_config("worktree: [unterminated").unwrap_err();
        assert!(error.to_string().contains("cowbot.yaml"), "{error}");
    }

    #[test]
    fn include_file_keeps_only_literal_relative_paths() {
        let paths = parse_worktree_include(
            "# ignore me\n\n.env\n.vscode/settings.json\r\n  ./dist/  \nnode_modules\n\
             *.log\nsrc/**\n/abs/path\n../outside\n~/.config\n!negated\n.env\n",
        );
        assert_eq!(
            paths,
            vec![".env", ".vscode/settings.json", "dist", "node_modules"]
        );
    }

    #[test]
    fn relative_path_normalization() {
        assert_eq!(
            normalize_worktree_relative_path("./a//b\\c"),
            Some("a/b/c".to_string())
        );
        assert_eq!(normalize_worktree_relative_path("."), None);
        assert_eq!(normalize_worktree_relative_path(""), None);
        assert_eq!(normalize_worktree_relative_path(".."), None);
        assert_eq!(normalize_worktree_relative_path("a/../b"), None);
        assert_eq!(normalize_worktree_relative_path("/etc/passwd"), None);
        assert_eq!(normalize_worktree_relative_path("a/*.rs"), None);
        assert_eq!(normalize_worktree_relative_path("a/{b,c}"), None);
    }

    #[test]
    fn script_run_and_worktree_record_serde_round_trip() {
        let run = WorktreeScriptRun {
            command: "npm ci".to_string(),
            success: false,
            exit_code: None,
            timed_out: true,
            output: "timed out".to_string(),
        };
        let json = serde_json::to_string(&run).unwrap();
        let back: WorktreeScriptRun = serde_json::from_str(&json).unwrap();
        assert_eq!(back, run);

        let now = Utc::now();
        let record = TaskWorktree {
            task_id: TaskId::new("task-1"),
            project_id: "project-1".to_string(),
            project_path: "/repo".to_string(),
            base_branch: "main".to_string(),
            branch: "cowbot/x".to_string(),
            worktree_path: "/repo/.cowbot/worktrees/x".to_string(),
            status: WorktreeStatus::Ready,
            status_comment: Some("in-progress".to_string()),
            setup: Some(run),
            archive: None,
            created_at: now,
            updated_at: now,
        };
        let back: TaskWorktree =
            serde_json::from_str(&serde_json::to_string(&record).unwrap()).unwrap();
        assert_eq!(back, record);

        // Older records without the new fields deserialize with defaults.
        let legacy = serde_json::json!({
            "task_id": record.task_id,
            "project_id": "project-1",
            "project_path": "/repo",
            "base_branch": "main",
            "branch": "cowbot/x",
            "worktree_path": "/repo/.cowbot/worktrees/x",
            "status": "ready",
            "created_at": now,
            "updated_at": now,
        });
        let parsed: TaskWorktree = serde_json::from_value(legacy).unwrap();
        assert_eq!(parsed.status_comment, None);
        assert_eq!(parsed.setup, None);
        assert_eq!(parsed.archive, None);
    }
}
