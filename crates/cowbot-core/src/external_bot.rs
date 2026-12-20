//! Read-only import of another bot application's folder (ADR-0094).
//!
//! This module owns the value types and the pure parsers. Folder walking,
//! plan resolution against workspace rows, and the confirmed write live in
//! `cowbot-service::ExternalBotService`; nothing here touches storage.
//!
//! An external bot folder is read best-effort. Key, login, session, database,
//! config, and conversation-history files are never opened, and any line that
//! looks like a credential is dropped before text is parsed. The parsers turn
//! what remains into one persona agent, memory notes, skills (pinned notes),
//! schedules (paused automations), and abilities that stay behind for
//! reconnect.

use std::str::FromStr;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::agent::AgentId;
use crate::automation::{
    preset_rrule, validate_schedule, AutomationEventKind, AutomationEventTrigger,
    AutomationPrecheck, AutomationSchedule, AutomationSchedulePreset, NewAutomation,
};
use crate::error::CowResult;
use crate::identity::WorkspaceId;
use crate::integration::IntegrationKind;
use crate::memory::{redact_secrets, MEMORY_ENTRY_MAX_CHARS};

/// Most files the folder scan examines before it stops with a warning.
pub const EXTERNAL_BOT_MAX_FILES: usize = 2_000;
/// Deepest folder nesting the scan follows.
pub const EXTERNAL_BOT_MAX_DEPTH: usize = 6;
/// Largest single source file read, in bytes.
pub const EXTERNAL_BOT_MAX_FILE_BYTES: u64 = 512 * 1024;
/// Largest merged persona text kept, in characters.
pub const EXTERNAL_BOT_MAX_PERSONA_CHARS: usize = 20_000;
/// Longest imported agent name, in characters.
pub const EXTERNAL_BOT_MAX_NAME_CHARS: usize = 80;
/// Longest imported agent role, in characters.
pub const EXTERNAL_BOT_MAX_ROLE_CHARS: usize = 120;
/// Longest imported agent goal, in characters.
pub const EXTERNAL_BOT_MAX_GOAL_CHARS: usize = 500;
/// Longest error or detail text carried by a plan item.
pub const EXTERNAL_BOT_MAX_DETAIL_CHARS: usize = 240;

/// What one plan item would become in CowBot.
#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalBotItemKind {
    /// An agent profile built from the bot's persona or instructions.
    Agent,
    /// A memory entry built from a memory note.
    Memory,
    /// A pinned memory entry built from a skill file.
    Skill,
    /// An automation built from a schedule entry; it arrives paused.
    Automation,
    /// An ability or connection record that stays behind for reconnect.
    Ability,
    /// A file that is skipped, unsupported, or had secret-looking lines
    /// dropped.
    File,
}

impl ExternalBotItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Memory => "memory",
            Self::Skill => "skill",
            Self::Automation => "automation",
            Self::Ability => "ability",
            Self::File => "file",
        }
    }
}

/// Why an item is in the plan's stays-behind group, or how it is grouped.
#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalBotReason {
    /// A key, credential, or secret-bearing file; never opened.
    KeyFile,
    /// A login or cookie store; never opened.
    LoginFile,
    /// A session or browser-profile file; never opened.
    SessionFile,
    /// A database file; never opened.
    DatabaseFile,
    /// An application configuration file; never opened.
    ConfigFile,
    /// A conversation history or transcript file; never imported.
    HistoryFile,
    /// An unrecognized or binary file; left where it is.
    UnsupportedFile,
    /// A file larger than the reader's bound.
    TooLarge,
    /// Secret-looking lines were dropped from a read file.
    SecretLinesDropped,
    /// An entry that could not be parsed or validated.
    InvalidEntry,
    /// A schedule named an assignee that does not exist here, or with no
    /// assignee available.
    NoAssignee,
    /// The source and the workspace already match.
    Unchanged,
    /// The workspace copy was edited or deleted by the user; it stays as the
    /// user made it.
    UserEdited,
    /// An ability or connector event whose platform has no connection here.
    NeedsReconnect,
    /// An ability whose platform is already connected in this workspace.
    PlatformConnected,
}

impl ExternalBotReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::KeyFile => "key_file",
            Self::LoginFile => "login_file",
            Self::SessionFile => "session_file",
            Self::DatabaseFile => "database_file",
            Self::ConfigFile => "config_file",
            Self::HistoryFile => "history_file",
            Self::UnsupportedFile => "unsupported_file",
            Self::TooLarge => "too_large",
            Self::SecretLinesDropped => "secret_lines_dropped",
            Self::InvalidEntry => "invalid_entry",
            Self::NoAssignee => "no_assignee",
            Self::Unchanged => "unchanged",
            Self::UserEdited => "user_edited",
            Self::NeedsReconnect => "needs_reconnect",
            Self::PlatformConnected => "platform_connected",
        }
    }
}

/// One item in one of the plan's groups.
#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalBotPlanItem {
    /// Stable within a source folder.
    pub key: String,
    pub kind: ExternalBotItemKind,
    /// Display name of the item (file name, agent name, schedule name).
    pub name: String,
    /// Folder-relative source path or a short description of where it came
    /// from.
    pub source: String,
    /// Neutral detail: a schedule expression, an error, or a description.
    pub summary: String,
    /// A number the interface labels for the item's kind, such as memory
    /// entries in a file or dropped secret-looking lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<ExternalBotReason>,
}

/// An ability or connector platform the user needs to reconnect.
#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalBotReconnectItem {
    pub name: String,
    /// Folder-relative source path.
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<IntegrationKind>,
    /// Credential or connection slot names the source mentions. Values are
    /// never read.
    #[serde(default)]
    pub requires: Vec<String>,
    pub detail: String,
}

/// What a confirmed import would do, grouped for review (ADR-0094).
#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalBotPlan {
    /// Absolute path of the scanned folder.
    pub folder: String,
    /// The bot name derived from the persona or the folder name.
    pub bot_name: String,
    /// Whether this folder was imported into the workspace before, which turns
    /// the confirm action into an update.
    pub existing_import: bool,
    pub files_scanned: u32,
    pub secret_lines_dropped: u32,
    /// Items that would be created.
    pub comes_over: Vec<ExternalBotPlanItem>,
    /// Items that would change an earlier import.
    pub changes: Vec<ExternalBotPlanItem>,
    /// Items that stay where they are: skipped files, secret-looking lines,
    /// invalid entries, unchanged items, and user-edited copies.
    pub stays_behind: Vec<ExternalBotPlanItem>,
    /// Abilities and connector platforms that need a reconnect after import.
    pub reconnect: Vec<ExternalBotReconnectItem>,
    /// Reader warnings, for example that the scan hit a file bound.
    pub warnings: Vec<String>,
}

/// What a confirmed import created or changed.
#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalBotImportResult {
    /// New agents, memory entries, and automations written.
    pub created: u32,
    /// Existing imported items updated from changed source.
    pub updated: u32,
    /// Source items left alone because the workspace copy was edited or
    /// deleted by the user.
    pub kept: u32,
    /// Automations created paused by this import.
    pub automations_paused: u32,
    pub secret_lines_dropped: u32,
    pub reconnect: Vec<ExternalBotReconnectItem>,
}

/// What kind of workspace row an imported item maps to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalBotTargetKind {
    Agent,
    Memory,
    Automation,
}

impl ExternalBotTargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Memory => "memory",
            Self::Automation => "automation",
        }
    }
}

impl FromStr for ExternalBotTargetKind {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "agent" => Ok(Self::Agent),
            "memory" => Ok(Self::Memory),
            "automation" => Ok(Self::Automation),
            _ => Err(()),
        }
    }
}

/// One row of `external_bot_imports` (ADR-0094).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalBotImportRecord {
    pub workspace_id: WorkspaceId,
    /// Hash of the canonical source folder path.
    pub source_key: String,
    /// Stable item identity within that source.
    pub item_key: String,
    pub target_kind: ExternalBotTargetKind,
    /// Id of the agent, memory entry, or automation the item wrote.
    pub target_id: String,
    /// Fingerprint of the source item at the last import.
    pub source_fingerprint: String,
    /// Fingerprint of the workspace target right after the last import.
    pub imported_fingerprint: String,
    pub imported_at: DateTime<Utc>,
}

/// How the reader classifies one folder-relative path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExternalBotPathClass {
    Persona,
    Memory,
    Skill,
    Schedules,
    Abilities,
    Skip(ExternalBotReason),
    Unsupported,
}

/// Structured file format by extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StructuredFormat {
    Json,
    Yaml,
}

/// The structured format of `relative` when its extension is `.json`,
/// `.yaml`, or `.yml`.
pub fn structured_format(relative: &str) -> Option<StructuredFormat> {
    let extension = relative
        .rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, extension)| extension.to_ascii_lowercase())?;
    match extension.as_str() {
        "json" => Some(StructuredFormat::Json),
        "yaml" | "yml" => Some(StructuredFormat::Yaml),
        _ => None,
    }
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

/// Classify one folder-relative path without opening the file (ADR-0094).
///
/// Sensitive names win over recognized content names, so a file called
/// `memory-session.json` is still a session file and is never read.
pub fn classify_external_path(relative: &str) -> ExternalBotPathClass {
    let normalized = relative.replace('\\', "/");
    let lower = normalized.to_ascii_lowercase();
    let segments: Vec<&str> = lower.split('/').filter(|part| !part.is_empty()).collect();
    let Some(file_name) = segments.last().copied() else {
        return ExternalBotPathClass::Unsupported;
    };
    let dirs = &segments[..segments.len() - 1];

    if dirs.iter().any(|dir| {
        matches!(
            *dir,
            "secrets" | "credentials" | ".ssh" | ".gnupg" | ".aws" | "keychains"
        )
    }) {
        return ExternalBotPathClass::Skip(ExternalBotReason::KeyFile);
    }
    if dirs
        .iter()
        .any(|dir| matches!(*dir, "sessions" | "cookies" | "login data" | "user-data"))
    {
        return ExternalBotPathClass::Skip(ExternalBotReason::SessionFile);
    }

    let extension = file_name
        .rsplit_once('.')
        .map(|(_, extension)| extension)
        .unwrap_or("");
    let stem = file_name
        .rsplit_once('.')
        .map(|(stem, _)| stem)
        .unwrap_or(file_name);

    if matches!(
        extension,
        "db" | "sqlite"
            | "sqlite3"
            | "db-wal"
            | "db-shm"
            | "db-journal"
            | "sqlite-wal"
            | "sqlite-shm"
            | "sqlite-journal"
    ) {
        return ExternalBotPathClass::Skip(ExternalBotReason::DatabaseFile);
    }
    if file_name == ".env"
        || file_name.starts_with(".env.")
        || matches!(
            extension,
            "pem" | "key" | "p12" | "pfx" | "keystore" | "jks" | "ppk" | "kdbx" | "cert"
        )
        || matches!(
            file_name,
            ".netrc" | "id_rsa" | "id_ed25519" | "id_ecdsa" | ".pypirc" | "keychain"
        )
        || contains_any(
            file_name,
            &[
                "secret",
                "credential",
                "api_key",
                "api-key",
                "apikey",
                "private_key",
                "private-key",
                "access_key",
                "token",
                "keychain",
            ],
        )
    {
        return ExternalBotPathClass::Skip(ExternalBotReason::KeyFile);
    }
    if file_name == "auth"
        || file_name.starts_with("auth.")
        || file_name.starts_with("auth_")
        || file_name.starts_with("auth-")
        || file_name == "login"
        || file_name.starts_with("login.")
        || file_name.starts_with("login_")
        || file_name.starts_with("login-")
        || contains_any(file_name, &["oauth", "cookie", "login", "sso"])
    {
        return ExternalBotPathClass::Skip(ExternalBotReason::LoginFile);
    }
    if contains_any(file_name, &["session", "storage_state"]) || file_name == "local state" {
        return ExternalBotPathClass::Skip(ExternalBotReason::SessionFile);
    }
    if matches!(
        stem,
        "config" | "settings" | "preferences" | "appsettings" | "options"
    ) && !extension.is_empty()
    {
        return ExternalBotPathClass::Skip(ExternalBotReason::ConfigFile);
    }
    if contains_any(
        file_name,
        &[
            "history",
            "chatlog",
            "transcript",
            "messages",
            "conversations",
            "chats",
        ],
    ) || stem == "chat"
    {
        return ExternalBotPathClass::Skip(ExternalBotReason::HistoryFile);
    }

    let text = matches!(extension, "md" | "markdown" | "txt");
    let structured = matches!(extension, "json" | "yaml" | "yml");
    match dirs.first().copied() {
        Some("skills") if text => return ExternalBotPathClass::Skill,
        Some("skills") => return ExternalBotPathClass::Unsupported,
        Some("memory" | "memories" | "notes") if text => return ExternalBotPathClass::Memory,
        Some("memory" | "memories" | "notes") => return ExternalBotPathClass::Unsupported,
        Some("schedules" | "routines") if structured => return ExternalBotPathClass::Schedules,
        Some("schedules" | "routines") => return ExternalBotPathClass::Unsupported,
        Some("abilities" | "connections" | "integrations" | "connectors") if structured => {
            return ExternalBotPathClass::Abilities
        }
        Some("abilities" | "connections" | "integrations" | "connectors") => {
            return ExternalBotPathClass::Unsupported
        }
        _ => {}
    }

    if text
        && matches!(
            stem,
            "persona"
                | "soul"
                | "identity"
                | "instructions"
                | "system-prompt"
                | "system_prompt"
                | "prompt"
                | "character"
                | "personality"
                | "agent"
        )
    {
        return ExternalBotPathClass::Persona;
    }
    if text && matches!(stem, "memory" | "memories" | "notes") {
        return ExternalBotPathClass::Memory;
    }
    if structured && matches!(stem, "schedules" | "schedule" | "routines" | "routine") {
        return ExternalBotPathClass::Schedules;
    }
    if structured
        && matches!(
            stem,
            "abilities" | "connections" | "integrations" | "connectors"
        )
    {
        return ExternalBotPathClass::Abilities;
    }
    ExternalBotPathClass::Unsupported
}

/// Display name of a skill file: `skills/<name>/SKILL.md` is `<name>`, and
/// any other file is its stem.
pub fn skill_name(relative: &str) -> String {
    let segments: Vec<&str> = relative
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    if segments.len() >= 3 {
        let file_name = segments[segments.len() - 1].to_ascii_lowercase();
        let stem = file_name
            .rsplit_once('.')
            .map(|(stem, _)| stem)
            .unwrap_or(&file_name);
        if stem == "skill" {
            return segments[segments.len() - 2].to_string();
        }
    }
    let file_name = segments.last().copied().unwrap_or(relative);
    file_name
        .rsplit_once('.')
        .map(|(stem, _)| stem)
        .unwrap_or(file_name)
        .to_string()
}

/// Truncate `value` to at most `max` characters without splitting a
/// character.
pub fn truncate_chars(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        return value.to_string();
    }
    value.chars().take(max).collect()
}

/// Lowercase a display value into a compact slug-like prefix for names.
pub fn short_token(value: &str, max: usize) -> String {
    value
        .chars()
        .filter(|character| character.is_alphanumeric())
        .take(max)
        .collect::<String>()
        .to_ascii_lowercase()
}

/// SHA-256 fingerprint of a list of parts, separated by NUL so two different
/// splits cannot collide.
pub fn fingerprint(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.as_bytes());
        hasher.update([0_u8]);
    }
    let digest = hasher.finalize();
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Result of dropping credential-shaped lines from read text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DroppedSecrets {
    pub content: String,
    /// Number of lines removed.
    pub dropped: usize,
}

/// Remove every line that contains a credential-shaped span.
///
/// The check reuses [`redact_secrets`], so the reader and the memory path
/// agree on what a secret looks like (ADR-0033, ADR-0094). Line endings of the
/// kept lines are preserved.
pub fn drop_secret_lines(text: &str) -> DroppedSecrets {
    let mut content = String::with_capacity(text.len());
    let mut dropped = 0_usize;
    for piece in text.split_inclusive('\n') {
        let body = piece
            .strip_suffix("\r\n")
            .or_else(|| piece.strip_suffix('\n'))
            .unwrap_or(piece);
        if redact_secrets(body).redacted {
            dropped += 1;
        } else {
            content.push_str(piece);
        }
    }
    DroppedSecrets { content, dropped }
}

/// Persona fields recovered from one persona or instruction file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PersonaPiece {
    pub name: Option<String>,
    pub role: Option<String>,
    pub goal: Option<String>,
    pub body: String,
}

#[derive(Debug, Deserialize)]
struct PersonaMeta {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    goal: Option<String>,
    #[serde(default)]
    backstory: Option<String>,
    #[serde(default)]
    instructions: Option<String>,
}

fn clean_meta(value: Option<String>, max: usize) -> Option<String> {
    let value = value?.trim().to_string();
    if value.is_empty() {
        None
    } else {
        Some(truncate_chars(&value, max))
    }
}

fn split_frontmatter(text: &str) -> Option<(&str, &str)> {
    let mut lines = text.split_inclusive('\n');
    let first = lines.next()?;
    if first.trim() != "---" {
        return None;
    }
    let mut offset = first.len();
    for line in lines {
        if line.trim() == "---" {
            let yaml = &text[first.len()..offset];
            let body = &text[offset + line.len()..];
            return Some((yaml, body));
        }
        offset += line.len();
    }
    None
}

/// Parse one persona or instruction file.
///
/// YAML frontmatter may set `name`, `role`, `goal`, `backstory`, or
/// `instructions`. Without frontmatter, `Name:`, `Role:`, and `Goal:` lines
/// (optionally after Markdown markers) are read and removed from the body, and
/// the first Markdown heading supplies the name.
pub fn parse_persona(text: &str) -> PersonaPiece {
    let mut piece = PersonaPiece::default();
    let body = text;
    let mut consumed_lines: Vec<(usize, usize)> = Vec::new();

    if let Some((yaml, rest)) = split_frontmatter(text) {
        if let Ok(meta) = serde_yaml::from_str::<PersonaMeta>(yaml) {
            piece.name = clean_meta(meta.name, EXTERNAL_BOT_MAX_NAME_CHARS);
            piece.role = clean_meta(meta.role, EXTERNAL_BOT_MAX_ROLE_CHARS);
            piece.goal = clean_meta(meta.goal, EXTERNAL_BOT_MAX_GOAL_CHARS);
            let mut sections: Vec<String> = Vec::new();
            if let Some(backstory) = meta.backstory.filter(|value| !value.trim().is_empty()) {
                sections.push(backstory.trim().to_string());
            }
            if let Some(instructions) = meta.instructions.filter(|value| !value.trim().is_empty()) {
                sections.push(instructions.trim().to_string());
            }
            if !rest.trim().is_empty() {
                sections.push(rest.trim().to_string());
            }
            piece.body = sections.join("\n\n");
            return piece;
        }
    }

    let mut offset = 0_usize;
    let mut first_heading = true;
    for line in body.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let raw = line.trim_end_matches(['\r', '\n']);
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let stripped = trimmed.trim_start_matches(['#', '>', '-', '*', ' ']).trim();
        let lowered = stripped.to_ascii_lowercase();
        let mut matched = false;
        for (prefix, slot) in [("name", 0_u8), ("role", 1), ("goal", 2)] {
            if let Some(rest) = lowered
                .strip_prefix(prefix)
                .and_then(|rest| rest.strip_prefix(':').or_else(|| rest.strip_prefix('：')))
            {
                let value_start = stripped.len() - rest.len();
                let value = stripped[value_start..].trim();
                if !value.is_empty() {
                    match slot {
                        0 if piece.name.is_none() => {
                            piece.name = Some(truncate_chars(value, EXTERNAL_BOT_MAX_NAME_CHARS));
                        }
                        1 if piece.role.is_none() => {
                            piece.role = Some(truncate_chars(value, EXTERNAL_BOT_MAX_ROLE_CHARS));
                        }
                        2 if piece.goal.is_none() => {
                            piece.goal = Some(truncate_chars(value, EXTERNAL_BOT_MAX_GOAL_CHARS));
                        }
                        _ => {}
                    }
                    consumed_lines.push((start, start + line.len()));
                    matched = true;
                }
                break;
            }
        }
        if matched {
            continue;
        }
        if first_heading && trimmed.starts_with("# ") {
            let heading = trimmed.trim_start_matches('#').trim();
            if piece.name.is_none() && !heading.is_empty() {
                piece.name = Some(truncate_chars(heading, EXTERNAL_BOT_MAX_NAME_CHARS));
            }
            first_heading = false;
        }
    }

    let mut rebuilt = String::with_capacity(body.len());
    let mut cursor = 0_usize;
    for (start, end) in consumed_lines {
        rebuilt.push_str(&body[cursor..start]);
        cursor = end;
    }
    rebuilt.push_str(&body[cursor..]);
    piece.body = rebuilt.trim().to_string();
    piece
}

/// Split text into self-contained note blocks of at most `max_chars`.
///
/// Blank lines end a paragraph, and each list item is its own block. A block
/// longer than the limit is split on line boundaries first, then on character
/// boundaries.
fn split_blocks(text: &str, max_chars: usize) -> Vec<String> {
    let max_chars = max_chars.max(1);
    let mut blocks: Vec<String> = Vec::new();
    let mut paragraph: Vec<&str> = Vec::new();

    fn flush(paragraph: &mut Vec<&str>, blocks: &mut Vec<String>, max_chars: usize) {
        if paragraph.is_empty() {
            return;
        }
        let joined = paragraph.join("\n");
        paragraph.clear();
        push_chunked(joined.trim(), blocks, max_chars);
    }

    fn push_chunked(block: &str, blocks: &mut Vec<String>, max_chars: usize) {
        if block.is_empty() {
            return;
        }
        if block.chars().count() <= max_chars {
            blocks.push(block.to_string());
            return;
        }
        let mut current = String::new();
        let existed = block.contains('\n');
        if existed {
            for line in block.split('\n') {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                if line.chars().count() > max_chars {
                    if !current.is_empty() {
                        blocks.push(std::mem::take(&mut current));
                    }
                    push_character_chunks(line, blocks, max_chars);
                    continue;
                }
                let projected = if current.is_empty() {
                    line.chars().count()
                } else {
                    current.chars().count() + 1 + line.chars().count()
                };
                if projected > max_chars {
                    blocks.push(std::mem::take(&mut current));
                }
                if !current.is_empty() {
                    current.push('\n');
                }
                current.push_str(line);
            }
            if !current.is_empty() {
                blocks.push(current);
            }
        } else {
            push_character_chunks(block, blocks, max_chars);
        }
    }

    fn push_character_chunks(line: &str, blocks: &mut Vec<String>, max_chars: usize) {
        let mut chunk = String::new();
        for character in line.chars() {
            if chunk.chars().count() >= max_chars {
                blocks.push(std::mem::take(&mut chunk));
            }
            chunk.push(character);
        }
        if !chunk.is_empty() {
            blocks.push(chunk);
        }
    }

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush(&mut paragraph, &mut blocks, max_chars);
            continue;
        }
        let bullet = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
            .map(str::trim)
            .filter(|value| !value.is_empty());
        if let Some(bullet) = bullet {
            flush(&mut paragraph, &mut blocks, max_chars);
            push_chunked(bullet, &mut blocks, max_chars);
            continue;
        }
        paragraph.push(trimmed);
    }
    flush(&mut paragraph, &mut blocks, max_chars);
    blocks
}

/// Split a memory note into entries that each fit one memory entry.
pub fn split_memory_entries(text: &str) -> Vec<String> {
    split_blocks(text, MEMORY_ENTRY_MAX_CHARS)
}

/// Split a skill file into pinned note entries, each headed with the skill
/// name and bounded to one memory entry.
pub fn split_skill_entries(name: &str, text: &str) -> Vec<String> {
    let name = truncate_chars(name.trim(), 60);
    let name = if name.is_empty() {
        "Skill".to_string()
    } else {
        name
    };
    let prefix = format!("Skill: {name}\n\n");
    let reserved = prefix.chars().count() + 28;
    let budget = MEMORY_ENTRY_MAX_CHARS.saturating_sub(reserved).max(64);
    let blocks = split_blocks(text, budget);
    if blocks.is_empty() {
        return Vec::new();
    }
    let total = blocks.len();
    blocks
        .into_iter()
        .enumerate()
        .map(|(index, block)| {
            if total == 1 {
                format!("{prefix}{block}")
            } else {
                format!("Skill: {name} (part {}/{total})\n\n{block}", index + 1)
            }
        })
        .collect()
}

fn value_as_string(value: &serde_json::Value) -> Option<String> {
    value
        .as_str()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn value_as_prompt(value: &serde_json::Value) -> Option<String> {
    if let Some(text) = value_as_string(value) {
        return Some(text);
    }
    let parts: Vec<String> = value
        .as_array()?
        .iter()
        .filter_map(value_as_string)
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n"))
    }
}

fn field_string(map: &serde_json::Map<String, serde_json::Value>, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| map.get(*key).and_then(value_as_string))
}

fn field_u32(
    map: &serde_json::Map<String, serde_json::Value>,
    keys: &[&str],
) -> Result<Option<u32>, String> {
    for key in keys {
        if let Some(value) = map.get(*key) {
            if value.is_null() {
                continue;
            }
            let Some(number) = value.as_u64() else {
                return Err(format!("'{key}' must be a non-negative integer"));
            };
            let Ok(number) = u32::try_from(number) else {
                return Err(format!("'{key}' is too large"));
            };
            return Ok(Some(number));
        }
    }
    Ok(None)
}

/// One validated schedule candidate parsed from a schedules file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSchedule {
    pub name: String,
    pub prompt: String,
    pub schedule: Option<AutomationSchedule>,
    pub event: Option<AutomationEventTrigger>,
    pub precheck: Option<AutomationPrecheck>,
    pub assignee: Option<String>,
    pub missed_run_grace_minutes: u32,
}

/// One entry read from a schedules file, valid or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedScheduleEntry {
    Ready(ParsedSchedule),
    Invalid { name: String, message: String },
}

fn parse_schedule_object(
    value: &serde_json::Value,
    fallback_timezone: &str,
) -> Result<AutomationSchedule, String> {
    if let Some(expression) = value_as_string(value) {
        let lowered = expression.to_ascii_lowercase();
        if let Ok(preset) = AutomationSchedulePreset::from_str(&lowered) {
            let expression = match preset {
                AutomationSchedulePreset::Hourly => preset_rrule(preset, 0, 0, 0),
                AutomationSchedulePreset::Daily => preset_rrule(preset, 9, 0, 0),
                AutomationSchedulePreset::Weekdays => preset_rrule(preset, 9, 0, 0),
                AutomationSchedulePreset::Weekly => preset_rrule(preset, 9, 0, 1),
            };
            return validate_schedule(&expression, fallback_timezone)
                .map_err(|error| error.to_string());
        }
        return validate_schedule(&expression, fallback_timezone)
            .map_err(|error| error.to_string());
    }
    let Some(map) = value.as_object() else {
        return Err("'schedule' must be a string or an object".to_string());
    };
    let timezone =
        field_string(map, &["timezone", "tz"]).unwrap_or_else(|| fallback_timezone.to_string());
    if let Some(expression) = field_string(map, &["expression", "cron", "rrule"]) {
        let lowered = expression.to_ascii_lowercase();
        if let Ok(preset) = AutomationSchedulePreset::from_str(&lowered) {
            let hour = field_u32(map, &["hour"])?.unwrap_or(9);
            let minute = field_u32(map, &["minute"])?.unwrap_or(0);
            let day = field_u32(map, &["day_of_week", "weekday"])?.unwrap_or(1);
            let expression = preset_rrule(preset, hour, minute, day);
            return validate_schedule(&expression, &timezone).map_err(|error| error.to_string());
        }
        return validate_schedule(&expression, &timezone).map_err(|error| error.to_string());
    }
    let Some(preset_raw) = field_string(map, &["preset", "frequency", "freq"]) else {
        return Err("'schedule' needs an expression or a preset".to_string());
    };
    let preset =
        AutomationSchedulePreset::from_str(&preset_raw).map_err(|error| error.to_string())?;
    let hour = field_u32(map, &["hour"])?.unwrap_or(9);
    let minute = field_u32(map, &["minute"])?.unwrap_or(0);
    let day = field_u32(map, &["day_of_week", "weekday"])?.unwrap_or(1);
    let expression = preset_rrule(preset, hour, minute, day);
    validate_schedule(&expression, &timezone).map_err(|error| error.to_string())
}

fn parse_event_trigger(value: &serde_json::Value) -> Result<AutomationEventTrigger, String> {
    if let Some(kind) = value_as_string(value) {
        let kind = parse_event_kind(&kind)?;
        return Ok(AutomationEventTrigger::new(kind));
    }
    let Some(map) = value.as_object() else {
        return Err("'event' must be a string or an object".to_string());
    };
    let kind = match field_string(map, &["kind", "type"]) {
        Some(raw) => parse_event_kind(&raw)?,
        None => AutomationEventKind::Mention,
    };
    let mut trigger = AutomationEventTrigger::new(kind);
    if let Some(platform) = field_string(map, &["platform", "integration"]) {
        let parsed: IntegrationKind = platform
            .trim()
            .to_ascii_lowercase()
            .parse()
            .map_err(|_| format!("unknown platform '{platform}'"))?;
        trigger.platform = Some(parsed);
    }
    Ok(trigger)
}

fn parse_event_kind(raw: &str) -> Result<AutomationEventKind, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "message" | "any" => Ok(AutomationEventKind::Message),
        "mention" => Ok(AutomationEventKind::Mention),
        other => Err(format!(
            "unknown event kind '{other}' (expected mention or message)"
        )),
    }
}

fn parse_precheck(value: &serde_json::Value) -> Result<AutomationPrecheck, String> {
    if let Some(command) = value_as_string(value) {
        return Ok(AutomationPrecheck::new(command));
    }
    let Some(map) = value.as_object() else {
        return Err("'precheck' must be a command string or an object".to_string());
    };
    let Some(command) = field_string(map, &["command", "run"]) else {
        return Err("'precheck' needs a command".to_string());
    };
    let timeout = field_u32(map, &["timeout_seconds", "timeout"])?;
    let precheck = match timeout {
        Some(seconds) => AutomationPrecheck::new(command).with_timeout(seconds),
        None => AutomationPrecheck::new(command),
    };
    Ok(precheck)
}

fn parse_schedule_entry(
    value: &serde_json::Value,
    fallback_name: &str,
    ordinal: usize,
) -> ParsedScheduleEntry {
    let fallback = format!("{fallback_name} {}", ordinal + 1);
    let Some(map) = value.as_object() else {
        return ParsedScheduleEntry::Invalid {
            name: fallback,
            message: "a schedule entry must be an object".to_string(),
        };
    };
    let name = field_string(map, &["name", "title"]).unwrap_or(fallback);
    let Some(prompt) = map
        .get("prompt")
        .or_else(|| map.get("task"))
        .or_else(|| map.get("instructions"))
        .and_then(value_as_prompt)
    else {
        return ParsedScheduleEntry::Invalid {
            name,
            message: "the schedule needs a prompt".to_string(),
        };
    };
    let fallback_timezone =
        field_string(map, &["timezone", "tz"]).unwrap_or_else(|| "UTC".to_string());
    let schedule = match map
        .get("schedule")
        .or_else(|| map.get("cron"))
        .or_else(|| map.get("rrule"))
    {
        Some(value) if !value.is_null() => match parse_schedule_object(value, &fallback_timezone) {
            Ok(schedule) => Some(schedule),
            Err(message) => return ParsedScheduleEntry::Invalid { name, message },
        },
        _ => None,
    };
    let event = match map.get("event") {
        Some(value) if !value.is_null() => match parse_event_trigger(value) {
            Ok(event) => Some(event),
            Err(message) => return ParsedScheduleEntry::Invalid { name, message },
        },
        _ => None,
    };
    let precheck = match map.get("precheck") {
        Some(value) if !value.is_null() => match parse_precheck(value) {
            Ok(precheck) => Some(precheck),
            Err(message) => return ParsedScheduleEntry::Invalid { name, message },
        },
        _ => None,
    };
    let grace = match field_u32(map, &["missed_run_grace_minutes", "grace_minutes"]) {
        Ok(value) => value,
        Err(message) => return ParsedScheduleEntry::Invalid { name, message },
    };
    let mut candidate = NewAutomation::new(name.clone(), prompt, AgentId::new("pending"));
    candidate.schedule = schedule;
    candidate.event = event;
    candidate.precheck = precheck;
    candidate.enabled = false;
    if let Some(grace) = grace {
        candidate.missed_run_grace_minutes = grace;
    }
    match candidate.validate() {
        Ok(validated) => ParsedScheduleEntry::Ready(ParsedSchedule {
            name: validated.name,
            prompt: validated.prompt,
            schedule: validated.schedule,
            event: validated.event,
            precheck: validated.precheck,
            assignee: field_string(map, &["assignee", "agent"]),
            missed_run_grace_minutes: validated.missed_run_grace_minutes,
        }),
        Err(error) => ParsedScheduleEntry::Invalid {
            name,
            message: error.to_string(),
        },
    }
}

fn structured_value(text: &str, format: StructuredFormat) -> Result<serde_json::Value, String> {
    match format {
        StructuredFormat::Json => {
            serde_json::from_str(text).map_err(|error| format!("invalid JSON: {error}"))
        }
        StructuredFormat::Yaml => {
            serde_yaml::from_str(text).map_err(|error| format!("invalid YAML: {error}"))
        }
    }
}

fn list_from_root(
    value: serde_json::Value,
    list_keys: &[&str],
    single_keys: &[&str],
) -> Result<Vec<serde_json::Value>, String> {
    match value {
        serde_json::Value::Array(items) => Ok(items),
        serde_json::Value::Object(map) => {
            for key in list_keys {
                if let Some(items) = map.get(*key) {
                    if let Some(array) = items.as_array() {
                        return Ok(array.clone());
                    }
                    return Err(format!("'{key}' must be a list"));
                }
            }
            if single_keys.iter().any(|key| map.contains_key(*key)) {
                return Ok(vec![serde_json::Value::Object(map)]);
            }
            Err(format!(
                "expected a list or an object with {}",
                list_keys.join(" / ")
            ))
        }
        _ => Err("expected a list or an object".to_string()),
    }
}

/// Parse a schedules file into its entries (ADR-0094).
///
/// An outer error means the file itself is not readable as the declared
/// format; entry errors are reported per entry so one bad schedule does not
/// hide the rest.
pub fn parse_schedule_file(
    relative: &str,
    text: &str,
    format: StructuredFormat,
) -> Result<Vec<ParsedScheduleEntry>, String> {
    let value = structured_value(text, format)?;
    let items = list_from_root(
        value,
        &["schedules", "routines", "automations"],
        &["prompt", "task", "schedule", "cron", "rrule", "event"],
    )?;
    let stem = relative
        .rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.').map(|(stem, _)| stem).or(Some(name)))
        .unwrap_or("schedule");
    Ok(items
        .iter()
        .enumerate()
        .map(|(ordinal, item)| parse_schedule_entry(item, stem, ordinal))
        .collect())
}

/// One ability or connection slot that stays behind for reconnect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAbility {
    pub name: String,
    pub platform: Option<IntegrationKind>,
    /// Credential or slot names only; values are never stored.
    pub requires: Vec<String>,
    pub detail: String,
}

/// One entry read from an abilities file, valid or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedAbilityEntry {
    Ready(ParsedAbility),
    Invalid { name: String, message: String },
}

fn credential_names(value: &serde_json::Value) -> Vec<String> {
    match value {
        serde_json::Value::String(text) => text
            .split([',', '\n'])
            .map(|part| part.split('=').next().unwrap_or(part).trim())
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect(),
        serde_json::Value::Array(items) => items
            .iter()
            .filter_map(|item| match item {
                serde_json::Value::String(text) => Some(text.trim().to_string()),
                _ => None,
            })
            .filter(|name| !name.is_empty())
            .collect(),
        serde_json::Value::Object(map) => map.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

fn parse_ability_entry(value: &serde_json::Value, ordinal: usize) -> ParsedAbilityEntry {
    let fallback = format!("Ability {}", ordinal + 1);
    let Some(map) = value.as_object() else {
        return ParsedAbilityEntry::Invalid {
            name: fallback,
            message: "an ability entry must be an object".to_string(),
        };
    };
    let Some(name) = field_string(map, &["name", "id", "label"]) else {
        return ParsedAbilityEntry::Invalid {
            name: fallback,
            message: "the ability needs a name".to_string(),
        };
    };
    let mut requires: Vec<String> = Vec::new();
    for key in [
        "requires",
        "credentials",
        "env",
        "secrets",
        "connection_slots",
    ] {
        if let Some(value) = map.get(key) {
            for item in credential_names(value) {
                if !requires.iter().any(|existing| existing == &item) {
                    requires.push(item);
                }
            }
        }
    }
    let mut notes: Vec<String> = Vec::new();
    let platform = match field_string(map, &["platform", "integration", "kind", "service"]) {
        Some(raw) => match raw.trim().to_ascii_lowercase().parse::<IntegrationKind>() {
            Ok(platform) => Some(platform),
            Err(_) => {
                notes.push(format!("platform {raw}"));
                None
            }
        },
        None => None,
    };
    let description = field_string(map, &["description", "detail", "summary"]).unwrap_or_default();
    let requires_text = if requires.is_empty() {
        String::new()
    } else {
        format!("needs {}", requires.join(", "))
    };
    let detail = if !description.is_empty() {
        description
    } else if !requires_text.is_empty() {
        requires_text
    } else if !notes.is_empty() {
        notes.join("; ")
    } else {
        "Needs a connection".to_string()
    };
    ParsedAbilityEntry::Ready(ParsedAbility {
        name: truncate_chars(&name, EXTERNAL_BOT_MAX_NAME_CHARS),
        platform,
        requires,
        detail: truncate_chars(&detail, EXTERNAL_BOT_MAX_DETAIL_CHARS),
    })
}

/// Parse an abilities or connections file (ADR-0094).
pub fn parse_abilities_file(
    text: &str,
    format: StructuredFormat,
) -> Result<Vec<ParsedAbilityEntry>, String> {
    let value = structured_value(text, format)?;
    let items = list_from_root(
        value,
        &[
            "abilities",
            "connections",
            "integrations",
            "connectors",
            "slots",
        ],
        &["name", "id", "platform", "kind", "requires"],
    )?;
    Ok(items
        .iter()
        .enumerate()
        .map(|(ordinal, item)| parse_ability_entry(item, ordinal))
        .collect())
}

/// Fingerprint the fields of an agent that an import owns.
///
/// Name, tools, model, and avatar are not included: the user may change them
/// without an import treating the agent as edited.
pub fn agent_fingerprint(role: &str, goal: &str, backstory: &str) -> String {
    fingerprint(&["agent", role, goal, backstory])
}

/// Fingerprint the fields of an automation that an import owns.
///
/// The permission mode, channel, and enabled state are excluded: an imported
/// automation arrives paused and the user may resume it without making the
/// source look edited.
pub fn automation_fingerprint(
    name: &str,
    prompt: &str,
    schedule: Option<&AutomationSchedule>,
    event: Option<&AutomationEventTrigger>,
    precheck: Option<&AutomationPrecheck>,
    missed_run_grace_minutes: u32,
    assignee: &AgentId,
) -> String {
    let expression = schedule
        .map(|schedule| schedule.expression.as_str())
        .unwrap_or("");
    let timezone = schedule
        .map(|schedule| schedule.timezone.as_str())
        .unwrap_or("");
    let event_kind = event.map(|event| event.kind.as_str()).unwrap_or("");
    let event_platform = event
        .and_then(|event| event.platform.map(IntegrationKind::as_str))
        .unwrap_or("");
    let precheck_command = precheck
        .map(|precheck| precheck.command.as_str())
        .unwrap_or("");
    let precheck_timeout = precheck
        .map(|precheck| precheck.timeout_seconds.to_string())
        .unwrap_or_default();
    let grace = missed_run_grace_minutes.to_string();
    fingerprint(&[
        "automation",
        name,
        prompt,
        expression,
        timezone,
        event_kind,
        event_platform,
        precheck_command,
        &precheck_timeout,
        &grace,
        &assignee.0,
    ])
}

/// Fingerprint the content of a memory entry.
pub fn memory_fingerprint(content: &str) -> String {
    fingerprint(&["memory", content])
}

/// Validate a schedule a caller assembled directly, for callers that already
/// hold a [`NewAutomation`]-shaped value.
pub fn validate_imported_schedule(
    name: &str,
    prompt: &str,
    schedule: Option<AutomationSchedule>,
    event: Option<AutomationEventTrigger>,
) -> CowResult<NewAutomation> {
    let mut candidate = NewAutomation::new(name, prompt, AgentId::new("pending"));
    candidate.schedule = schedule;
    candidate.event = event;
    candidate.validate()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensitive_files_win_over_recognized_names() {
        assert_eq!(
            classify_external_path(".env"),
            ExternalBotPathClass::Skip(ExternalBotReason::KeyFile)
        );
        assert_eq!(
            classify_external_path("secrets/soul.md"),
            ExternalBotPathClass::Skip(ExternalBotReason::KeyFile)
        );
        assert_eq!(
            classify_external_path("chat-session.json"),
            ExternalBotPathClass::Skip(ExternalBotReason::SessionFile)
        );
        assert_eq!(
            classify_external_path("auth.json"),
            ExternalBotPathClass::Skip(ExternalBotReason::LoginFile)
        );
        assert_eq!(
            classify_external_path("sessions/state.md"),
            ExternalBotPathClass::Skip(ExternalBotReason::SessionFile)
        );
        assert_eq!(
            classify_external_path("bot.db"),
            ExternalBotPathClass::Skip(ExternalBotReason::DatabaseFile)
        );
        assert_eq!(
            classify_external_path("memory.sqlite3"),
            ExternalBotPathClass::Skip(ExternalBotReason::DatabaseFile)
        );
        assert_eq!(
            classify_external_path("config.yaml"),
            ExternalBotPathClass::Skip(ExternalBotReason::ConfigFile)
        );
        assert_eq!(
            classify_external_path("history.jsonl"),
            ExternalBotPathClass::Skip(ExternalBotReason::HistoryFile)
        );
        assert_eq!(
            classify_external_path("notes/messages.md"),
            ExternalBotPathClass::Skip(ExternalBotReason::HistoryFile)
        );
    }

    #[test]
    fn recognized_paths_classify_by_folder_and_name() {
        assert_eq!(
            classify_external_path("SOUL.md"),
            ExternalBotPathClass::Persona
        );
        assert_eq!(
            classify_external_path("prompts/instructions.txt"),
            ExternalBotPathClass::Persona
        );
        assert_eq!(
            classify_external_path("MEMORY.md"),
            ExternalBotPathClass::Memory
        );
        assert_eq!(
            classify_external_path("memory/topics/deploy.md"),
            ExternalBotPathClass::Memory
        );
        assert_eq!(
            classify_external_path("skills/release-notes/SKILL.md"),
            ExternalBotPathClass::Skill
        );
        assert_eq!(
            classify_external_path("schedules.json"),
            ExternalBotPathClass::Schedules
        );
        assert_eq!(
            classify_external_path("routines/nightly.yaml"),
            ExternalBotPathClass::Schedules
        );
        assert_eq!(
            classify_external_path("abilities.yaml"),
            ExternalBotPathClass::Abilities
        );
        assert_eq!(
            classify_external_path("connections/slack.json"),
            ExternalBotPathClass::Abilities
        );
        assert_eq!(
            classify_external_path("skills/logo.png"),
            ExternalBotPathClass::Unsupported
        );
        assert_eq!(
            classify_external_path("readme.md"),
            ExternalBotPathClass::Unsupported
        );
    }

    #[test]
    fn skill_names_come_from_the_folder_for_skill_md() {
        assert_eq!(skill_name("skills/release-notes/SKILL.md"), "release-notes");
        assert_eq!(skill_name("skills/triage.md"), "triage");
    }

    #[test]
    fn secret_lines_are_dropped_and_ordinary_prose_stays() {
        let text = "The user prefers Rust.\napi_key = sk-live-123456\n- deploy on Fridays\nAuthorization: Bearer abcdef123456\n";
        let outcome = drop_secret_lines(text);
        assert_eq!(outcome.dropped, 2);
        assert_eq!(
            outcome.content,
            "The user prefers Rust.\n- deploy on Fridays\n"
        );
        assert!(!outcome.content.contains("sk-live"));
    }

    #[test]
    fn persona_frontmatter_supplies_fields_and_body() {
        let text = "---\nname: Atlas\nrole: Release manager\ngoal: Ship safely\n---\nAtlas keeps releases calm.\nPrefer small batches.\n";
        let piece = parse_persona(text);
        assert_eq!(piece.name.as_deref(), Some("Atlas"));
        assert_eq!(piece.role.as_deref(), Some("Release manager"));
        assert_eq!(piece.goal.as_deref(), Some("Ship safely"));
        assert_eq!(
            piece.body,
            "Atlas keeps releases calm.\nPrefer small batches."
        );
    }

    #[test]
    fn persona_without_frontmatter_reads_labels_and_heading() {
        let text =
            "# Navigator\nRole: Planner\nGoal: Keep work focused\n\nYou plan the week carefully.\n";
        let piece = parse_persona(text);
        assert_eq!(piece.name.as_deref(), Some("Navigator"));
        assert_eq!(piece.role.as_deref(), Some("Planner"));
        assert_eq!(piece.goal.as_deref(), Some("Keep work focused"));
        assert_eq!(piece.body, "# Navigator\n\nYou plan the week carefully.");
    }

    #[test]
    fn memory_entries_split_paragraphs_and_bullets_bounded() {
        let text = "First paragraph line one\nand line two.\n\n- bullet one\n- bullet two\n\n";
        let entries = split_memory_entries(text);
        assert_eq!(
            entries,
            vec![
                "First paragraph line one\nand line two.".to_string(),
                "bullet one".to_string(),
                "bullet two".to_string(),
            ]
        );

        let long = "x".repeat(MEMORY_ENTRY_MAX_CHARS + 50);
        let entries = split_memory_entries(&long);
        assert_eq!(entries.len(), 2);
        assert!(entries
            .iter()
            .all(|entry| entry.chars().count() <= MEMORY_ENTRY_MAX_CHARS));
    }

    #[test]
    fn skill_entries_are_headed_and_bounded() {
        let body = "Use the checklist before tagging.\n\nVerify the changelog.\n";
        let entries = split_skill_entries("release-notes", body);
        assert_eq!(entries.len(), 2);
        assert!(entries[0].starts_with("Skill: release-notes (part 1/2)\n\n"));
        assert!(entries[1].starts_with("Skill: release-notes (part 2/2)\n\n"));
        assert!(entries
            .iter()
            .all(|entry| entry.chars().count() <= MEMORY_ENTRY_MAX_CHARS));
    }

    #[test]
    fn parse_schedule_file_reads_presets_cron_and_events() {
        let text = r#"[
          {"name": "Nightly triage", "prompt": "Triage the inbox", "schedule": "FREQ=DAILY;BYHOUR=9;BYMINUTE=0", "timezone": "Europe/Stockholm"},
          {"name": "Hourly check", "prompt": "Check alerts", "schedule": {"preset": "hourly", "minute": 15}, "precheck": {"command": "test -f ready", "timeout_seconds": 10}, "missed_run_grace_minutes": 45},
          {"name": "Event bot", "prompt": "Answer", "event": {"kind": "mention", "platform": "slack"}, "assignee": "Atlas"},
          {"name": "Bad", "prompt": "No trigger here"}
        ]"#;
        let entries = parse_schedule_file("schedules.json", text, StructuredFormat::Json).unwrap();
        assert_eq!(entries.len(), 4);
        match &entries[0] {
            ParsedScheduleEntry::Ready(ready) => {
                assert_eq!(ready.name, "Nightly triage");
                let schedule = ready.schedule.as_ref().unwrap();
                assert_eq!(schedule.expression, "FREQ=DAILY;BYHOUR=9;BYMINUTE=0");
                assert_eq!(schedule.timezone, "Europe/Stockholm");
            }
            other => panic!("expected ready entry, got {other:?}"),
        }
        match &entries[1] {
            ParsedScheduleEntry::Ready(ready) => {
                let schedule = ready.schedule.as_ref().unwrap();
                assert_eq!(schedule.expression, "FREQ=HOURLY;BYMINUTE=15");
                assert_eq!(
                    ready.precheck.as_ref().map(|p| p.command.as_str()),
                    Some("test -f ready")
                );
                assert_eq!(ready.precheck.as_ref().map(|p| p.timeout_seconds), Some(10));
                assert_eq!(ready.missed_run_grace_minutes, 45);
            }
            other => panic!("expected ready entry, got {other:?}"),
        }
        match &entries[2] {
            ParsedScheduleEntry::Ready(ready) => {
                assert_eq!(ready.assignee.as_deref(), Some("Atlas"));
                let event = ready.event.as_ref().unwrap();
                assert_eq!(event.platform, Some(IntegrationKind::Slack));
            }
            other => panic!("expected ready entry, got {other:?}"),
        }
        assert!(matches!(
            &entries[3],
            ParsedScheduleEntry::Invalid { name, .. } if name == "Bad"
        ));
    }

    #[test]
    fn schedule_timezone_in_object_is_used() {
        let text = r#"{"schedules": [{"name": "Daily", "prompt": "Do it", "schedule": {"expression": "0 9 * * *", "timezone": "Europe/Stockholm"}}]}"#;
        let entries = parse_schedule_file("routines.yaml", text, StructuredFormat::Json).unwrap();
        match &entries[0] {
            ParsedScheduleEntry::Ready(ready) => {
                let schedule = ready.schedule.as_ref().unwrap();
                assert_eq!(schedule.timezone, "Europe/Stockholm");
                assert_eq!(schedule.expression, "0 9 * * *");
            }
            other => panic!("expected ready entry, got {other:?}"),
        }
    }

    #[test]
    fn ability_files_keep_slot_names_and_never_values() {
        let text = r#"{"abilities": [
          {"name": "Slack replies", "platform": "slack", "requires": {"SLACK_BOT_TOKEN": "xoxb-should-not-appear"}, "description": "Mirror answers to Slack"},
          {"name": "Inbox", "platform": "email", "env": ["IMAP_PASSWORD"], "api_key": "sk-hidden-value"}
        ]}"#;
        let entries = parse_abilities_file(text, StructuredFormat::Json).unwrap();
        assert_eq!(entries.len(), 2);
        match &entries[0] {
            ParsedAbilityEntry::Ready(ability) => {
                assert_eq!(ability.platform, Some(IntegrationKind::Slack));
                assert_eq!(ability.requires, vec!["SLACK_BOT_TOKEN".to_string()]);
                assert_eq!(ability.detail, "Mirror answers to Slack");
            }
            other => panic!("expected ready ability, got {other:?}"),
        }
        match &entries[1] {
            ParsedAbilityEntry::Ready(ability) => {
                assert_eq!(ability.platform, None);
                assert_eq!(ability.requires, vec!["IMAP_PASSWORD".to_string()]);
                assert!(ability.detail.contains("IMAP_PASSWORD"));
                assert!(!ability.detail.contains("sk-hidden"));
            }
            other => panic!("expected ready ability, got {other:?}"),
        }
    }

    #[test]
    fn fingerprints_do_not_split_collide() {
        assert_ne!(fingerprint(&["ab", "c"]), fingerprint(&["a", "bc"]));
        assert_eq!(
            agent_fingerprint("r", "g", "b"),
            agent_fingerprint("r", "g", "b")
        );
    }

    #[test]
    fn plan_types_round_trip_json() {
        let item = ExternalBotPlanItem {
            key: "memory:MEMORY.md".to_string(),
            kind: ExternalBotItemKind::Memory,
            name: "MEMORY.md".to_string(),
            source: "MEMORY.md".to_string(),
            summary: String::new(),
            count: Some(2),
            reason: None,
        };
        let json = serde_json::to_value(&item).unwrap();
        assert_eq!(json["kind"], "memory");
        assert_eq!(json["count"], 2);
        assert!(json.get("reason").is_none());
        let parsed: ExternalBotPlanItem = serde_json::from_value(json).unwrap();
        assert_eq!(parsed, item);
    }
}
