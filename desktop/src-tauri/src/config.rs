//! Local model provider configuration for the desktop app.
//!
//! The desktop reads and writes a single `config.json` in its app data
//! directory. The file holds an ordered list of OpenAI-compatible providers and
//! the id of the active one. API keys never cross the Tauri command boundary
//! back to the frontend; the UI only learns whether a provider has a stored key.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use cowbot_llm::{
    AnthropicProvider, LlmProvider, MockLlmProvider, OpenAiCompatibleProvider, ResponsesProvider,
};
use serde::{Deserialize, Serialize};

/// File name of the desktop configuration inside the app data directory.
pub const CONFIG_FILE: &str = "config.json";

/// Default model shown when no provider is active.
pub const DEFAULT_MODEL: &str = "gpt-4o";

/// Default workspace database, relative to the app data directory.
pub const DEFAULT_DATABASE: &str = "cowbot.db";

/// Directory holding imported workspace databases under the app data directory.
pub const WORKSPACES_DIR: &str = "workspaces";

/// Environment variable that moves the desktop data directory.
pub const DATA_DIR_ENV: &str = "COWBOT_DATA_DIR";

/// Directory a debug build uses inside the app data directory.
pub const DEV_DATA_DIR: &str = "dev";

/// One workspace database registered in the desktop switcher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceEntry {
    /// Path relative to the app data directory, for example `cowbot.db`.
    pub database: String,
    pub name: String,
}

/// A profile window left open at the previous launch (ADR-0089).
///
/// The label is stable across launches so a restored window keeps its identity;
/// the database is what the window opens, and the position and size are where
/// the user left it. Only local profiles get one: a server workspace is not a
/// profile and the device is in exactly one mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecondaryWindow {
    pub label: String,
    pub database: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
}

/// One local git repository that worktree tasks can target.
///
/// Projects are device-local: the path is never exported in a `.cowpkg`
/// package and never leaves this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectEntry {
    pub id: String,
    pub name: String,
    /// Canonical repository root.
    pub path: String,
    /// Shared directories cloned or linked into new worktrees (ADR-0092).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub worktree_shared_dirs: Vec<String>,
    /// Command run inside a new worktree during preparation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_setup: Option<String>,
    /// Command run inside a worktree before it is discarded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_archive: Option<String>,
}

/// A project as reported to the settings view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectView {
    pub id: String,
    pub name: String,
    pub path: String,
    pub current_branch: Option<String>,
    pub available: bool,
    pub worktree_shared_dirs: Vec<String>,
    pub worktree_setup: Option<String>,
    pub worktree_archive: Option<String>,
}

/// Per-project worktree environment configuration (ADR-0092).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct ProjectWorktreeConfig {
    pub worktree_shared_dirs: Vec<String>,
    pub worktree_setup: Option<String>,
    pub worktree_archive: Option<String>,
}

/// Branch listing for the worktree selector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectBranches {
    pub current: Option<String>,
    pub branches: Vec<String>,
}

/// Where the desktop keeps its data: this machine, or a CowBot server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackendMode {
    /// A SQLite workspace on this machine. The default and the offline mode.
    #[default]
    Local,
    /// A workspace served by `cowbot-server` (ADR-0053).
    Server,
}

/// A saved connection to a CowBot server.
///
/// The token is a session bearer the server issued at sign-in. It lives in the
/// same owner-only `config.json` as model API keys and never crosses the Tauri
/// command boundary back to the frontend; the UI only learns whether one is
/// stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerConnection {
    /// Absolute HTTP(S) origin, for example `https://team.example.com`.
    pub base_url: String,
    /// The account that signed in, for display.
    pub email: String,
    /// The workspace this device is bound to on that server.
    pub workspace_id: String,
    /// Display name of that workspace, for the settings view.
    pub workspace_name: String,
    /// Bearer token from sign-in.
    pub token: String,
}

/// Wire protocol a saved provider speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ProviderProtocol {
    /// OpenAI Chat Completions (`/v1/chat/completions`).
    #[default]
    #[serde(rename = "openai")]
    OpenAi,
    /// Anthropic Messages (`/v1/messages`).
    #[serde(rename = "anthropic")]
    Anthropic,
    /// OpenAI Responses (`/v1/responses`).
    #[serde(rename = "openai-responses")]
    OpenAiResponses,
}

/// Optional context-window metadata for one model.
///
/// The desktop never guesses these values: a model without metadata is treated
/// as having an unknown window, and later context UI falls back to absolute
/// token counts.
///
/// The same map carries optional prices, used only to derive a cost for a
/// usage report. A price is a statement about the user's contract with their
/// provider, not a model property CowBot can know: prices change, an endpoint
/// can alias a name, and a wrong price is worse than none. Every field is
/// optional and a model without a price simply shows no cost (ADR-0076).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    /// Cost in `pricing_currency` per one million uncached input tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_per_million: Option<String>,
    /// Cost per one million output tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_per_million: Option<String>,
    /// Cost per one million input tokens served from a prompt cache. A model
    /// with a cache price but no write price still reports a cost for cached
    /// reads; cache writes are priced only when they are given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_per_million: Option<String>,
    /// Cost per one million input tokens written to a prompt cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_per_million: Option<String>,
    /// ISO 4217 code or a short symbol the user chose. Defaults to USD when a
    /// price exists without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pricing_currency: Option<String>,
}

/// One model provider saved by the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub id: String,
    pub name: String,
    /// Missing in files written before protocol selection existed; those
    /// providers are OpenAI-compatible.
    #[serde(default)]
    pub protocol: ProviderProtocol,
    pub base_url: String,
    /// Where this provider came from.
    ///
    /// An `Official` provider is created and owned by CowBot from the signed-in
    /// official account (ADR-0079): its address, key, and model list are not the
    /// user's to edit, and the UI offers sign-out instead of delete.
    #[serde(default)]
    pub source: ProviderSource,
    /// Models known for this provider, fetched or added by hand.
    ///
    /// Missing in files written before model discovery existed; those
    /// providers load with their active model as the only entry.
    #[serde(default)]
    pub models: Vec<String>,
    /// The active model used for runs.
    pub model: String,
    /// Optional per-model context-window metadata.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub model_metadata: BTreeMap<String, ModelMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
}

/// Where a provider came from.
///
/// **Why a marker rather than a naming convention:** the official provider must
/// be recognisable from the config file alone — on the next launch, with no
/// network and nobody signed in — so the app can refuse to treat it as a manual
/// one. A marker is one field that survives every reload.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderSource {
    /// Added by the user, with their own address and key.
    #[default]
    Manual,
    /// Created by CowBot from the signed-in official account (ADR-0079).
    Official,
    /// CowBot's relay, with a key the user made on `cowbot.top`.
    ///
    /// The address, protocol, and model list are CowBot's, but no account is
    /// signed in: the key is the user's own. Keeping this apart from `Official`
    /// is what stops the settings view from reporting a sign-in that never
    /// happened, and apart from `Manual` from handing out an endpoint form for
    /// an address the user must not change.
    OfficialKey,
}

impl ProviderSource {
    /// CowBot owns this provider: the settings view offers sign-out, not edit.
    pub fn is_official(&self) -> bool {
        matches!(self, Self::Official | Self::OfficialKey)
    }

    /// A signed-in account sits behind this provider.
    pub fn is_account(&self) -> bool {
        matches!(self, Self::Official)
    }
}

/// The signed-in official CowBot account (ADR-0079).
///
/// The password is never stored: what remains is the gateway's session, which
/// the account routes accept until it expires, and the username, so the UI can
/// say who is signed in. The model key lives in the provider this account
/// created, not here, because that is where the provider stack reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficialAccount {
    /// `usc_…`; sent as `Authorization: Bearer` on account requests.
    pub session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<chrono::DateTime<chrono::Utc>>,
    pub username: String,
    pub user_id: i64,
    /// The gateway key this device holds, so a later removal can name it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_id: Option<i64>,
    /// The gateway this account belongs to. Today always the official one; kept
    /// per account so a test or a staging gateway is not special-cased later.
    pub base_url: String,
}

/// Whole desktop configuration file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub active_provider_id: Option<String>,
    #[serde(default)]
    pub providers: Vec<ProviderConfig>,
    /// Whether the guided first-run setup has been completed or skipped.
    ///
    /// Legacy files written before onboarding existed are treated as completed
    /// so an upgrade does not show the guide to an existing user.
    #[serde(default = "onboarding_default_for_legacy")]
    pub onboarding_completed: bool,
    /// Whether the desktop checks GitHub Releases for a newer version at startup.
    #[serde(default = "auto_check_default")]
    pub auto_check_updates: bool,
    /// Interface locale preference: `system`, or a supported locale tag.
    ///
    /// Missing in files written before interface language support existed;
    /// those files follow the operating system language.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_locale: Option<String>,
    /// Interface skin: `cowbot`, `mono`, `terminal`, `meadow`, `ocean`, or
    /// `sepia`.
    ///
    /// A skin is a visual style, not a brightness: each one ships a light and a
    /// dark palette, and `appearance_mode` picks which. Missing means the CowBot
    /// skin, so an existing configuration keeps its current look (ADR-0085).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_skin: Option<String>,
    /// Light, dark, or `system` (follow the operating system).
    ///
    /// Missing means `system`, the choice a new installation starts with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance_mode: Option<String>,
    /// Whether agent names show a `bot` tag in the interface.
    ///
    /// Device-local presentation only: agent names are workspace data, while
    /// this switch changes how they are labelled on this machine.
    #[serde(default)]
    pub show_agent_bot_tags: bool,
    /// Whether closing the main window hides CowBot to the system tray instead
    /// of quitting (ADR-0064).
    ///
    /// On by default, including for configuration files written before the tray
    /// existed: agent turns and crew runs execute in this process, so closing
    /// the window used to end them silently. A user who wants the old
    /// "close means quit" behaviour turns it off in Settings → General.
    #[serde(default = "close_to_tray_default")]
    pub close_to_tray: bool,
    /// Whether opening another local profile opens it in its own window
    /// instead of restarting this one (ADR-0089).
    ///
    /// Off by default, which is the one-window behaviour every existing
    /// installation already has. On, the profile picker and the workspace list
    /// open the chosen profile in a new window, or focus the window that
    /// already has it open. Device-wide rather than per-profile: it describes
    /// how this machine shows profiles, not what a profile contains.
    #[serde(default)]
    pub open_profiles_in_windows: bool,
    /// The profile windows this device had open when it last ran (ADR-0089).
    ///
    /// Only meaningful with `open_profiles_in_windows`: the device restores the
    /// windows on the next launch, and the main window is left out because it
    /// opens the stored active profile by itself. A window that opened a
    /// profile and then closed is forgotten here, so a stale entry never
    /// becomes a window the user did not leave open.
    #[serde(default)]
    pub secondary_windows: Vec<SecondaryWindow>,
    /// Whether a run that settles, or an approval that starts waiting, raises a
    /// system notification while the window is hidden (ADR-0065).
    ///
    /// On by default: with the shell resident, nothing else tells a user who
    /// closed the window that work is blocked or finished.
    #[serde(default = "notifications_default")]
    pub notifications_enabled: bool,
    /// The device-local sound a system notification plays (ADR-0093).
    ///
    /// `default` uses the platform sound, `silent` sends none, and `ping`,
    /// `pop`, or `chime` pick a system sound name. Unknown values fall back to
    /// `default`, so an old or hand-edited file never silences notifications.
    #[serde(default = "notifications_sound_default")]
    pub notifications_sound: String,
    /// Absolute folder that holds the workspace databases.
    ///
    /// Missing means the app data directory. The first-run guide offers a
    /// picker so a workspace can live on another drive; only absolute paths are
    /// accepted, and a value that is not absolute is ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database_dir: Option<String>,
    /// Database file (relative to the app data directory) the desktop opens.
    #[serde(default)]
    pub active_workspace_database: Option<String>,
    /// Workspaces offered by the desktop switcher.
    #[serde(default)]
    pub workspaces: Vec<WorkspaceEntry>,
    /// Local git repositories available to worktree tasks.
    #[serde(default)]
    pub projects: Vec<ProjectEntry>,
    /// Which backend the desktop opens. Missing means local, so an existing
    /// configuration keeps its offline behaviour (ADR-0053).
    #[serde(default)]
    pub backend: BackendMode,
    /// The saved server connection, present once a sign-in succeeded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<ServerConnection>,
    /// The signed-in official CowBot account, once the user has signed in
    /// (ADR-0079). Missing means this device uses no official provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub official: Option<OfficialAccount>,
}

fn onboarding_default_for_legacy() -> bool {
    true
}

fn auto_check_default() -> bool {
    true
}

fn close_to_tray_default() -> bool {
    true
}

fn notifications_default() -> bool {
    true
}

fn notifications_sound_default() -> String {
    "default".to_string()
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            active_provider_id: None,
            providers: Vec::new(),
            onboarding_completed: false,
            auto_check_updates: true,
            ui_locale: None,
            active_skin: None,
            appearance_mode: None,
            show_agent_bot_tags: false,
            close_to_tray: true,
            open_profiles_in_windows: false,
            secondary_windows: Vec::new(),
            notifications_enabled: true,
            notifications_sound: "default".to_string(),
            database_dir: None,
            active_workspace_database: None,
            workspaces: Vec::new(),
            projects: Vec::new(),
            backend: BackendMode::Local,
            server: None,
            official: None,
        }
    }
}

impl AppConfig {
    /// Look up a provider by id.
    pub fn provider(&self, id: &str) -> Option<&ProviderConfig> {
        self.providers.iter().find(|provider| provider.id == id)
    }

    /// The provider id the official account at `user_id` owns.
    ///
    /// Stable per account, so signing in again replaces the provider instead of
    /// adding a second one that serves the same account (ADR-0079).
    pub fn official_provider_id(user_id: i64) -> String {
        format!("official-{user_id}")
    }

    /// Look up a registered project by id or name.
    pub fn project(&self, id_or_name: &str) -> Option<&ProjectEntry> {
        self.projects.iter().find(|project| {
            project.id.eq_ignore_ascii_case(id_or_name)
                || project.name.eq_ignore_ascii_case(id_or_name)
        })
    }

    /// The active provider, if one is configured and still present.
    pub fn active_provider(&self) -> Option<&ProviderConfig> {
        let id = self.active_provider_id.as_deref()?;
        self.provider(id)
    }

    /// Whether this device opens a server workspace.
    pub fn uses_server(&self) -> bool {
        self.backend == BackendMode::Server
    }

    /// A server connection the desktop can actually open.
    ///
    /// A saved mode without coordinates is treated as local: a configuration
    /// file that lost its connection must still start the app rather than
    /// leaving it with no workspace at all.
    pub fn active_server(&self) -> Option<&ServerConnection> {
        self.server.as_ref().filter(|connection| {
            self.uses_server()
                && !connection.base_url.trim().is_empty()
                && !connection.token.trim().is_empty()
                && !connection.workspace_id.trim().is_empty()
        })
    }
}

/// Which backend an effective model configuration uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    Mock,
    Remote(ProviderProtocol),
}

/// The model configuration currently in effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedModel {
    pub kind: ProviderKind,
    pub model: String,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
}

/// Path of the configuration file inside the app data directory.
pub fn config_path(data_dir: &Path) -> PathBuf {
    data_dir.join(CONFIG_FILE)
}

/// Resolve a workspace database path relative to the app data directory.
///
/// Only plain relative paths are accepted; absolute paths, drive prefixes, and
/// parent components are rejected so a configuration file cannot point outside
/// the app data directory.
pub fn resolve_database_path(data_dir: &Path, database: &str) -> Result<PathBuf, String> {
    let relative = Path::new(database);
    if database.trim().is_empty() || relative.is_absolute() {
        return Err(
            "workspace database path must be relative to the app data directory".to_string(),
        );
    }
    if relative
        .components()
        .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return Err(
            "workspace database path must not contain root or parent components".to_string(),
        );
    }
    Ok(data_dir.join(relative))
}

/// Folder that holds the workspace databases.
///
/// A configured folder must be absolute; any other value falls back to the app
/// data directory, so a hand-edited configuration cannot move databases to a
/// relative path.
pub fn resolve_database_dir(data_dir: &Path, config: &AppConfig) -> PathBuf {
    config
        .database_dir
        .as_deref()
        .map(Path::new)
        .filter(|path| path.is_absolute())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| data_dir.to_path_buf())
}

/// Resolve the directory that holds `config.json` and the workspace databases.
///
/// `COWBOT_DATA_DIR` wins when it holds a non-empty value; a relative value is
/// resolved under the app data directory. A debug build, which is what
/// `tauri dev` and `cargo run` produce, uses a `dev` subdirectory, so an
/// unreleased build never shares a database with an installed release.
pub fn resolve_data_dir(app_data: &Path) -> PathBuf {
    resolve_data_dir_with(
        app_data,
        cfg!(debug_assertions),
        std::env::var_os(DATA_DIR_ENV),
    )
}

fn resolve_data_dir_with(
    app_data: &Path,
    debug_build: bool,
    override_value: Option<OsString>,
) -> PathBuf {
    if let Some(value) = override_value.filter(|value| !value.is_empty()) {
        let path = PathBuf::from(value);
        return if path.is_absolute() {
            path
        } else {
            app_data.join(path)
        };
    }
    if debug_build {
        app_data.join(DEV_DATA_DIR)
    } else {
        app_data.to_path_buf()
    }
}

/// Load the configuration, treating a missing file as the default.
pub fn load(path: &Path) -> io::Result<AppConfig> {
    match fs::read_to_string(path) {
        Ok(contents) => {
            let mut config: AppConfig = serde_json::from_str(&contents).map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid configuration: {error}"),
                )
            })?;
            for provider in &mut config.providers {
                provider.models = normalized_models(&provider.models, &provider.model);
            }
            Ok(config)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(AppConfig::default()),
        Err(error) => Err(error),
    }
}

/// Write the configuration atomically with owner-only permissions where the
/// platform supports it.
pub fn save(path: &Path, config: &AppConfig) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let contents = serde_json::to_string_pretty(config)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let temporary = path.with_extension("json.tmp");
    write_private(&temporary, &contents)?;
    restrict_permissions(&temporary)?;
    fs::rename(&temporary, path)?;
    Ok(())
}

fn write_private(path: &Path, contents: &str) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(contents.as_bytes())?;
    file.sync_all()
}

#[cfg(unix)]
fn restrict_permissions(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
fn restrict_permissions(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// Normalize a provider's model list: trim entries, drop blanks and
/// duplicates, and make sure the active model is present.
fn normalized_models(models: &[String], active_model: &str) -> Vec<String> {
    let mut normalized: Vec<String> = Vec::new();
    for model in models {
        let model = model.trim();
        if !model.is_empty() && !normalized.iter().any(|known| known == model) {
            normalized.push(model.to_string());
        }
    }
    if !normalized.iter().any(|model| model == active_model) {
        normalized.push(active_model.to_string());
    }
    normalized
}

/// Validated provider fields, trimmed and normalized.
pub fn validate_endpoint(base_url: &str, model: &str) -> Result<(String, String), String> {
    let base_url = normalize_base_url(base_url)?;
    let model = model.trim();
    if model.is_empty() {
        return Err("Model is required.".to_string());
    }
    Ok((base_url, model.to_string()))
}

/// Normalize a base URL, rejecting anything that is not an absolute HTTP(S) URL.
pub fn normalize_base_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let host = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"));
    match host {
        Some(rest) if !rest.is_empty() => Ok(trimmed.to_string()),
        _ => Err("Base URL must start with http:// or https:// and include a host.".to_string()),
    }
}

/// Trim a typed API key, treating a blank value as absent.
pub fn normalize_api_key(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
}

/// Build a validated provider.
///
/// The explicit parameters mirror the persisted provider fields; grouping them
/// into a temporary struct would not add validation value.
#[allow(clippy::too_many_arguments)]
pub fn make_provider(
    id: String,
    name: &str,
    protocol: ProviderProtocol,
    base_url: &str,
    models: &[String],
    model: &str,
    api_key: Option<&str>,
    model_metadata: BTreeMap<String, ModelMetadata>,
) -> Result<ProviderConfig, String> {
    assemble_provider(
        id,
        name,
        protocol,
        base_url,
        models,
        model,
        api_key,
        model_metadata,
        ProviderSource::Manual,
    )
}

/// Build a provider that CowBot created from the official account (ADR-0079).
///
/// One constructor keeps the "only CowBot writes `Official`" rule visible: no
/// command takes a source from the frontend.
#[allow(clippy::too_many_arguments)]
pub fn make_official_provider(
    id: String,
    name: &str,
    protocol: ProviderProtocol,
    base_url: &str,
    models: &[String],
    model: &str,
    api_key: Option<&str>,
    model_metadata: BTreeMap<String, ModelMetadata>,
) -> Result<ProviderConfig, String> {
    assemble_provider(
        id,
        name,
        protocol,
        base_url,
        models,
        model,
        api_key,
        model_metadata,
        ProviderSource::Official,
    )
}

/// Build a provider for CowBot's relay using a key the user made on the site.
///
/// Same ownership as [`make_official_provider`] — the address, protocol, and
/// model list are CowBot's — without an account behind it.
#[allow(clippy::too_many_arguments)]
pub fn make_official_key_provider(
    id: String,
    name: &str,
    protocol: ProviderProtocol,
    base_url: &str,
    models: &[String],
    model: &str,
    api_key: Option<&str>,
    model_metadata: BTreeMap<String, ModelMetadata>,
) -> Result<ProviderConfig, String> {
    assemble_provider(
        id,
        name,
        protocol,
        base_url,
        models,
        model,
        api_key,
        model_metadata,
        ProviderSource::OfficialKey,
    )
}

mod projects;
mod providers;

pub use projects::*;
pub use providers::*;

#[cfg(test)]
mod tests;
