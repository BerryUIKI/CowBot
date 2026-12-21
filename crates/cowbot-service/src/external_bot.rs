//! Import from another bot application's folder (ADR-0094).
//!
//! [`ExternalBotService::plan`] is a read-only pass: it scans the folder,
//! compares what it found with the matching workspace rows, and returns a
//! grouped review plan (comes over / changes / stays behind). Nothing is
//! written until [`ExternalBotService::apply`] runs with the same rules.
//!
//! The folder is read best-effort. Key, login, session, database, config, and
//! history files are never opened, secret-looking lines are dropped, and the
//! scan stops at explicit bounds. Persona files become one agent, memory notes
//! become memory entries, skills become pinned notes, schedules become
//! automations that arrive paused, and abilities stay behind in a reconnect
//! list. A bookkeeping row per imported item (migration `0027`) lets a second
//! run add only new or changed source items while keeping the user's edits.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::Utc;
use cowbot_bus::EventBus;
use cowbot_core::agent::{AgentId, AgentProfile};
use cowbot_core::approval::ApprovalLevel;
use cowbot_core::audit::{AuditEvent, AuditSource};
use cowbot_core::automation::{
    Automation, AutomationEventTrigger, AutomationId, AutomationSchedule, AutomationUpdate,
    NewAutomation,
};
use cowbot_core::error::{CowError, CowResult};
use cowbot_core::external_bot::{
    agent_fingerprint, automation_fingerprint, classify_external_path, drop_secret_lines,
    fingerprint, memory_fingerprint, parse_abilities_file, parse_persona, parse_schedule_file,
    skill_name, split_memory_entries, split_skill_entries, structured_format, truncate_chars,
    ExternalBotImportRecord, ExternalBotImportResult, ExternalBotItemKind, ExternalBotPathClass,
    ExternalBotPlan, ExternalBotPlanItem, ExternalBotReason, ExternalBotReconnectItem,
    ExternalBotTargetKind, ParsedAbility, ParsedAbilityEntry, ParsedSchedule, ParsedScheduleEntry,
    PersonaPiece, EXTERNAL_BOT_MAX_DEPTH, EXTERNAL_BOT_MAX_DETAIL_CHARS, EXTERNAL_BOT_MAX_FILES,
    EXTERNAL_BOT_MAX_FILE_BYTES, EXTERNAL_BOT_MAX_GOAL_CHARS, EXTERNAL_BOT_MAX_NAME_CHARS,
    EXTERNAL_BOT_MAX_PERSONA_CHARS, EXTERNAL_BOT_MAX_ROLE_CHARS,
};
use cowbot_core::identity::WorkspaceId;
use cowbot_core::integration::IntegrationKind;
use cowbot_core::memory::{MemoryEntry, MemoryKind, MemorySource};
use cowbot_store::Store;

use crate::automations::AutomationService;
use crate::channels::ChannelService;
use crate::memory::{MemoryService, MemoryUpdate, NewMemory};

/// Folders the reader never enters. Everything else, including hidden folders
/// with recognized content or sensitive names, is classified entry by entry.
const SKIPPED_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    "__pycache__",
    ".venv",
    "venv",
];

/// Read-only preview and confirmed import of an external bot folder (ADR-0094).
#[derive(Clone)]
pub struct ExternalBotService {
    store: Store,
    bus: EventBus,
    workspace_id: WorkspaceId,
}

impl ExternalBotService {
    pub fn new(store: Store, bus: EventBus, workspace_id: WorkspaceId) -> Self {
        Self {
            store,
            bus,
            workspace_id,
        }
    }

    /// Read the folder and return what an import would do. Writes nothing.
    pub async fn plan(&self, folder: &Path) -> CowResult<ExternalBotPlan> {
        Ok(self.resolve(folder).await?.plan)
    }

    /// Write the plan's creates and updates, keeping user edits and every
    /// skipped file untouched.
    pub async fn apply(&self, folder: &Path, actor: &str) -> CowResult<ExternalBotImportResult> {
        let resolved = self.resolve(folder).await?;
        let memory = MemoryService::new(self.store.clone(), self.workspace_id.clone());
        let channels = ChannelService::new(self.store.clone(), self.bus.clone());
        let automations = AutomationService::new(self.store.clone(), self.bus.clone());
        let now = Utc::now();
        let mut created = 0_u32;
        let mut updated = 0_u32;
        let mut automations_paused = 0_u32;

        for action in resolved.actions {
            match action {
                BotAction::CreateAgent {
                    item_key,
                    profile,
                    source_fingerprint,
                    imported_fingerprint,
                } => {
                    if !self
                        .store
                        .upsert_agent(&self.workspace_id, &profile)
                        .await?
                    {
                        return Err(CowError::Config(format!(
                            "agent '{}' could not be written",
                            profile.name
                        )));
                    }
                    channels
                        .ensure_agent_channel(&self.workspace_id, &profile)
                        .await?;
                    self.record(
                        &resolved.source_key,
                        &item_key,
                        ExternalBotTargetKind::Agent,
                        &profile.id.0,
                        &source_fingerprint,
                        &imported_fingerprint,
                        now,
                    )
                    .await?;
                    created += 1;
                }
                BotAction::UpdateAgent {
                    item_key,
                    target_id,
                    profile,
                    source_fingerprint,
                    imported_fingerprint,
                } => {
                    let mut profile = profile;
                    profile.id = AgentId::new(target_id.clone());
                    if !self
                        .store
                        .upsert_agent(&self.workspace_id, &profile)
                        .await?
                    {
                        return Err(CowError::Config(format!(
                            "agent '{}' could not be updated",
                            profile.name
                        )));
                    }
                    channels
                        .ensure_agent_channel(&self.workspace_id, &profile)
                        .await?;
                    self.record(
                        &resolved.source_key,
                        &item_key,
                        ExternalBotTargetKind::Agent,
                        &target_id,
                        &source_fingerprint,
                        &imported_fingerprint,
                        now,
                    )
                    .await?;
                    updated += 1;
                }
                BotAction::CreateMemory {
                    item_key,
                    content,
                    agent_id,
                    kind,
                    pinned,
                    source_fingerprint,
                    imported_fingerprint,
                } => {
                    let new = NewMemory::user(content)
                        .with_kind(kind)
                        .with_scope(agent_id, None)
                        .with_pinned(pinned)
                        .with_source(MemorySource::Imported)
                        .with_source_ref(format!(
                            "external-bot:{}:{item_key}",
                            resolved.source_key
                        ));
                    let saved = memory.add_entry(new).await?;
                    self.record(
                        &resolved.source_key,
                        &item_key,
                        ExternalBotTargetKind::Memory,
                        &saved.entry.id,
                        &source_fingerprint,
                        &imported_fingerprint,
                        now,
                    )
                    .await?;
                    created += 1;
                }
                BotAction::UpdateMemory {
                    item_key,
                    target_id,
                    content,
                    source_fingerprint,
                    imported_fingerprint,
                } => {
                    memory
                        .update_entry(
                            &target_id,
                            &MemoryUpdate {
                                content: Some(content),
                                kind: None,
                                pinned: None,
                            },
                        )
                        .await?;
                    self.record(
                        &resolved.source_key,
                        &item_key,
                        ExternalBotTargetKind::Memory,
                        &target_id,
                        &source_fingerprint,
                        &imported_fingerprint,
                        now,
                    )
                    .await?;
                    updated += 1;
                }
                BotAction::CreateAutomation {
                    item_key,
                    new,
                    source_fingerprint,
                    imported_fingerprint,
                } => {
                    let automation = automations
                        .create(&self.workspace_id, new, actor.to_string())
                        .await?;
                    self.record(
                        &resolved.source_key,
                        &item_key,
                        ExternalBotTargetKind::Automation,
                        &automation.id.0,
                        &source_fingerprint,
                        &imported_fingerprint,
                        now,
                    )
                    .await?;
                    created += 1;
                    automations_paused += 1;
                }
                BotAction::UpdateAutomation {
                    item_key,
                    target_id,
                    update,
                    source_fingerprint,
                    imported_fingerprint,
                } => {
                    automations
                        .update(&AutomationId::new(target_id.clone()), &update)
                        .await?;
                    self.record(
                        &resolved.source_key,
                        &item_key,
                        ExternalBotTargetKind::Automation,
                        &target_id,
                        &source_fingerprint,
                        &imported_fingerprint,
                        now,
                    )
                    .await?;
                    updated += 1;
                }
            }
        }

        if created > 0 || updated > 0 {
            let audit = AuditEvent::new(
                self.workspace_id.clone(),
                actor,
                "external_bot.imported",
                format!("{} ({})", resolved.plan.bot_name, resolved.plan.folder),
            )
            .with_source(AuditSource::System);
            self.store.append_audit_event(&audit).await?;
        }

        Ok(ExternalBotImportResult {
            created,
            updated,
            kept: resolved.kept,
            automations_paused,
            secret_lines_dropped: resolved.plan.secret_lines_dropped,
            reconnect: resolved.plan.reconnect.clone(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn record(
        &self,
        source_key: &str,
        item_key: &str,
        target_kind: ExternalBotTargetKind,
        target_id: &str,
        source_fingerprint: &str,
        imported_fingerprint: &str,
        imported_at: chrono::DateTime<Utc>,
    ) -> CowResult<()> {
        self.store
            .upsert_external_bot_import(&ExternalBotImportRecord {
                workspace_id: self.workspace_id.clone(),
                source_key: source_key.to_string(),
                item_key: item_key.to_string(),
                target_kind,
                target_id: target_id.to_string(),
                source_fingerprint: source_fingerprint.to_string(),
                imported_fingerprint: imported_fingerprint.to_string(),
                imported_at,
            })
            .await
    }

    async fn resolve(&self, folder: &Path) -> CowResult<ResolvedPlan> {
        let scanned = scan_folder(folder)?;
        let imports = self
            .store
            .list_external_bot_imports(&self.workspace_id, &scanned.source_key)
            .await?;
        let imports_by_key: HashMap<&str, &ExternalBotImportRecord> = imports
            .iter()
            .map(|record| (record.item_key.as_str(), record))
            .collect();
        let existing_import = !imports.is_empty();

        let agents = self.store.list_agents(&self.workspace_id).await?;
        let agents_by_id: HashMap<&str, &AgentProfile> = agents
            .iter()
            .map(|agent| (agent.id.0.as_str(), agent))
            .collect();
        let memories = self
            .store
            .list_all_memory_entries(&self.workspace_id)
            .await?;
        let memories_by_id: HashMap<&str, &MemoryEntry> = memories
            .iter()
            .map(|entry| (entry.id.as_str(), entry))
            .collect();
        let automations = self.store.list_automations(&self.workspace_id).await?;
        let automations_by_id: HashMap<&str, &Automation> = automations
            .iter()
            .map(|automation| (automation.id.0.as_str(), automation))
            .collect();
        let active_kinds: HashSet<IntegrationKind> = self
            .store
            .list_active_integrations(&self.workspace_id)
            .await?
            .into_iter()
            .map(|integration| integration.kind)
            .collect();

        let mut builder = PlanBuilder::new(
            &scanned,
            existing_import,
            &imports_by_key,
            &agents,
            &agents_by_id,
            &memories_by_id,
            &automations_by_id,
            &active_kinds,
        );
        builder.build();

        Ok(ResolvedPlan {
            plan: builder.plan,
            actions: builder.actions,
            kept: builder.kept,
            source_key: scanned.source_key,
        })
    }
}

struct ResolvedPlan {
    plan: ExternalBotPlan,
    actions: Vec<BotAction>,
    kept: u32,
    source_key: String,
}

enum BotAction {
    CreateAgent {
        item_key: String,
        profile: AgentProfile,
        source_fingerprint: String,
        imported_fingerprint: String,
    },
    UpdateAgent {
        item_key: String,
        target_id: String,
        profile: AgentProfile,
        source_fingerprint: String,
        imported_fingerprint: String,
    },
    CreateMemory {
        item_key: String,
        content: String,
        agent_id: Option<AgentId>,
        kind: MemoryKind,
        pinned: bool,
        source_fingerprint: String,
        imported_fingerprint: String,
    },
    UpdateMemory {
        item_key: String,
        target_id: String,
        content: String,
        source_fingerprint: String,
        imported_fingerprint: String,
    },
    CreateAutomation {
        item_key: String,
        new: NewAutomation,
        source_fingerprint: String,
        imported_fingerprint: String,
    },
    UpdateAutomation {
        item_key: String,
        target_id: String,
        update: AutomationUpdate,
        source_fingerprint: String,
        imported_fingerprint: String,
    },
}

/// One text note file read from the folder (memory note or skill).
struct NoteFile {
    relative: String,
    name: String,
    entries: Vec<String>,
    pinned: bool,
    kind: MemoryKind,
    manifest_prefix: String,
    plan_kind: ExternalBotItemKind,
}

/// One schedule entry found during the scan.
struct ScheduleCandidate {
    relative: String,
    ordinal: usize,
    entry: Result<ParsedSchedule, (String, String)>,
}

/// One ability entry found during the scan.
struct AbilityCandidate {
    relative: String,
    ordinal: usize,
    entry: Result<ParsedAbility, (String, String)>,
}

struct ScannedFolder {
    folder: String,
    source_key: String,
    bot_name: String,
    files_scanned: u32,
    secret_lines_dropped: u32,
    warnings: Vec<String>,
    persona_sources: Vec<String>,
    persona_pieces: Vec<PersonaPiece>,
    notes: Vec<NoteFile>,
    schedules: Vec<ScheduleCandidate>,
    abilities: Vec<AbilityCandidate>,
    stays_behind: Vec<ExternalBotPlanItem>,
}

struct ScanState {
    files_scanned: u32,
    stopped: bool,
    stopped_warned: bool,
    depth_warned: bool,
}

fn file_display_name(relative: &str) -> String {
    relative.rsplit('/').next().unwrap_or(relative).to_string()
}

fn clean_inline(value: &str, max: usize) -> String {
    let collapsed = value.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_chars(collapsed.trim(), max)
}

fn scan_folder(folder: &Path) -> CowResult<ScannedFolder> {
    let trimmed = folder.as_os_str().to_string_lossy().trim().to_string();
    if trimmed.is_empty() {
        return Err(CowError::Config("choose a folder to import from".into()));
    }
    let canonical = PathBuf::from(&trimmed)
        .canonicalize()
        .map_err(|error| CowError::Config(format!("cannot read folder '{}': {error}", trimmed)))?;
    if !canonical.is_dir() {
        return Err(CowError::Config(format!(
            "'{}' is not a folder",
            canonical.display()
        )));
    }
    let folder_text = canonical.display().to_string();
    let source_key = fingerprint(&[&folder_text])[..16].to_string();
    let fallback_name = canonical
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "Imported bot".to_string());

    let mut scanned = ScannedFolder {
        folder: folder_text,
        source_key,
        bot_name: fallback_name,
        files_scanned: 0,
        secret_lines_dropped: 0,
        warnings: Vec::new(),
        persona_sources: Vec::new(),
        persona_pieces: Vec::new(),
        notes: Vec::new(),
        schedules: Vec::new(),
        abilities: Vec::new(),
        stays_behind: Vec::new(),
    };
    let mut state = ScanState {
        files_scanned: 0,
        stopped: false,
        stopped_warned: false,
        depth_warned: false,
    };
    visit(&canonical, "", 0, &mut scanned, &mut state);
    scanned.files_scanned = state.files_scanned;
    Ok(scanned)
}

fn visit(
    directory: &Path,
    prefix: &str,
    depth: usize,
    scanned: &mut ScannedFolder,
    state: &mut ScanState,
) {
    if state.stopped {
        return;
    }
    let Ok(read_dir) = std::fs::read_dir(directory) else {
        scanned.warnings.push(format!(
            "Could not read folder '{}'.",
            if prefix.is_empty() { "." } else { prefix }
        ));
        return;
    };
    let mut entries: Vec<_> = read_dir.filter_map(Result::ok).collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        if state.stopped {
            break;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let relative = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            if SKIPPED_DIRS.iter().any(|skipped| *skipped == name) {
                continue;
            }
            if depth + 1 > EXTERNAL_BOT_MAX_DEPTH {
                if !state.depth_warned {
                    state.depth_warned = true;
                    scanned.warnings.push(format!(
                        "Stopped descending deeper than {EXTERNAL_BOT_MAX_DEPTH} folders."
                    ));
                }
                continue;
            }
            visit(&entry.path(), &relative, depth + 1, scanned, state);
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        if state.files_scanned as usize >= EXTERNAL_BOT_MAX_FILES {
            state.stopped = true;
            if !state.stopped_warned {
                state.stopped_warned = true;
                scanned.warnings.push(format!(
                    "Stopped after {EXTERNAL_BOT_MAX_FILES} files; the rest of the folder was not read."
                ));
            }
            break;
        }
        state.files_scanned += 1;
        scan_file(&entry.path(), &relative, scanned);
    }
}

fn skipped_file(
    relative: &str,
    kind: ExternalBotItemKind,
    reason: ExternalBotReason,
    summary: String,
    count: Option<u32>,
) -> ExternalBotPlanItem {
    ExternalBotPlanItem {
        key: format!("file:{relative}"),
        kind,
        name: file_display_name(relative),
        source: relative.to_string(),
        summary,
        count,
        reason: Some(reason),
    }
}

fn scan_file(path: &Path, relative: &str, scanned: &mut ScannedFolder) {
    let class = classify_external_path(relative);
    match class {
        ExternalBotPathClass::Skip(reason) => {
            scanned.stays_behind.push(skipped_file(
                relative,
                ExternalBotItemKind::File,
                reason,
                String::new(),
                None,
            ));
            return;
        }
        ExternalBotPathClass::Unsupported => {
            scanned.stays_behind.push(skipped_file(
                relative,
                ExternalBotItemKind::File,
                ExternalBotReason::UnsupportedFile,
                String::new(),
                None,
            ));
            return;
        }
        _ => {}
    }

    let Ok(metadata) = std::fs::metadata(path) else {
        scanned.stays_behind.push(skipped_file(
            relative,
            ExternalBotItemKind::File,
            ExternalBotReason::UnsupportedFile,
            "unreadable".to_string(),
            None,
        ));
        return;
    };
    if metadata.len() > EXTERNAL_BOT_MAX_FILE_BYTES {
        scanned.stays_behind.push(skipped_file(
            relative,
            ExternalBotItemKind::File,
            ExternalBotReason::TooLarge,
            String::new(),
            None,
        ));
        return;
    }
    let Ok(bytes) = std::fs::read(path) else {
        scanned.stays_behind.push(skipped_file(
            relative,
            ExternalBotItemKind::File,
            ExternalBotReason::UnsupportedFile,
            "unreadable".to_string(),
            None,
        ));
        return;
    };
    let Ok(text) = String::from_utf8(bytes) else {
        scanned.stays_behind.push(skipped_file(
            relative,
            ExternalBotItemKind::File,
            ExternalBotReason::UnsupportedFile,
            "not UTF-8 text".to_string(),
            None,
        ));
        return;
    };

    match class {
        ExternalBotPathClass::Persona
        | ExternalBotPathClass::Memory
        | ExternalBotPathClass::Skill => {
            let cleaned = drop_secret_lines(&text);
            scanned.secret_lines_dropped += cleaned.dropped as u32;
            if cleaned.dropped > 0 {
                scanned.stays_behind.push(skipped_file(
                    relative,
                    ExternalBotItemKind::File,
                    ExternalBotReason::SecretLinesDropped,
                    String::new(),
                    Some(cleaned.dropped as u32),
                ));
            }
            match class {
                ExternalBotPathClass::Persona => {
                    let piece = parse_persona(&cleaned.content);
                    if piece.name.is_some()
                        || piece.role.is_some()
                        || piece.goal.is_some()
                        || !piece.body.trim().is_empty()
                    {
                        scanned.persona_sources.push(relative.to_string());
                        scanned.persona_pieces.push(piece);
                    }
                }
                ExternalBotPathClass::Memory => {
                    let entries = split_memory_entries(&cleaned.content);
                    if entries.is_empty() {
                        scanned.stays_behind.push(skipped_file(
                            relative,
                            ExternalBotItemKind::File,
                            ExternalBotReason::InvalidEntry,
                            "the file has no memory notes".to_string(),
                            None,
                        ));
                    } else {
                        scanned.notes.push(NoteFile {
                            relative: relative.to_string(),
                            name: file_display_name(relative),
                            entries,
                            pinned: false,
                            kind: MemoryKind::Note,
                            manifest_prefix: format!("memory:{relative}"),
                            plan_kind: ExternalBotItemKind::Memory,
                        });
                    }
                }
                ExternalBotPathClass::Skill => {
                    let name = clean_inline(&skill_name(relative), EXTERNAL_BOT_MAX_NAME_CHARS);
                    let entries = split_skill_entries(&name, &cleaned.content);
                    if entries.is_empty() {
                        scanned.stays_behind.push(skipped_file(
                            relative,
                            ExternalBotItemKind::File,
                            ExternalBotReason::InvalidEntry,
                            "the skill file is empty".to_string(),
                            None,
                        ));
                    } else {
                        scanned.notes.push(NoteFile {
                            relative: relative.to_string(),
                            name,
                            entries,
                            pinned: true,
                            kind: MemoryKind::Note,
                            manifest_prefix: format!("skill:{relative}"),
                            plan_kind: ExternalBotItemKind::Skill,
                        });
                    }
                }
                _ => {}
            }
        }
        ExternalBotPathClass::Schedules => {
            let Some(format) = structured_format(relative) else {
                scanned.stays_behind.push(skipped_file(
                    relative,
                    ExternalBotItemKind::File,
                    ExternalBotReason::UnsupportedFile,
                    String::new(),
                    None,
                ));
                return;
            };
            match parse_schedule_file(relative, &text, format) {
                Err(message) => {
                    scanned.stays_behind.push(skipped_file(
                        relative,
                        ExternalBotItemKind::File,
                        ExternalBotReason::InvalidEntry,
                        truncate_chars(&message, EXTERNAL_BOT_MAX_DETAIL_CHARS),
                        None,
                    ));
                }
                Ok(entries) => {
                    for (ordinal, entry) in entries.into_iter().enumerate() {
                        let entry = sanitize_schedule(entry, relative, ordinal, scanned);
                        scanned.schedules.push(ScheduleCandidate {
                            relative: relative.to_string(),
                            ordinal,
                            entry,
                        });
                    }
                }
            }
        }
        ExternalBotPathClass::Abilities => {
            let Some(format) = structured_format(relative) else {
                scanned.stays_behind.push(skipped_file(
                    relative,
                    ExternalBotItemKind::File,
                    ExternalBotReason::UnsupportedFile,
                    String::new(),
                    None,
                ));
                return;
            };
            match parse_abilities_file(&text, format) {
                Err(message) => {
                    scanned.stays_behind.push(skipped_file(
                        relative,
                        ExternalBotItemKind::File,
                        ExternalBotReason::InvalidEntry,
                        truncate_chars(&message, EXTERNAL_BOT_MAX_DETAIL_CHARS),
                        None,
                    ));
                }
                Ok(entries) => {
                    for (ordinal, entry) in entries.into_iter().enumerate() {
                        let entry = sanitize_ability(entry, relative, ordinal, scanned);
                        scanned.abilities.push(AbilityCandidate {
                            relative: relative.to_string(),
                            ordinal,
                            entry,
                        });
                    }
                }
            }
        }
        ExternalBotPathClass::Skip(_) | ExternalBotPathClass::Unsupported => {}
    }
}

fn sanitize_schedule(
    entry: ParsedScheduleEntry,
    relative: &str,
    ordinal: usize,
    scanned: &mut ScannedFolder,
) -> Result<ParsedSchedule, (String, String)> {
    match entry {
        ParsedScheduleEntry::Invalid { name, message } => Err((
            clean_inline(
                &if name.trim().is_empty() {
                    format!("{} {}", file_display_name(relative), ordinal + 1)
                } else {
                    name
                },
                EXTERNAL_BOT_MAX_NAME_CHARS,
            ),
            message,
        )),
        ParsedScheduleEntry::Ready(mut ready) => {
            let dropped_name = drop_secret_lines(&ready.name);
            let dropped_prompt = drop_secret_lines(&ready.prompt);
            scanned.secret_lines_dropped += (dropped_name.dropped + dropped_prompt.dropped) as u32;
            let mut dropped_any = dropped_name.dropped + dropped_prompt.dropped;
            ready.name = clean_inline(&dropped_name.content, EXTERNAL_BOT_MAX_NAME_CHARS);
            ready.prompt = dropped_prompt.content.trim().to_string();
            if let Some(precheck) = &ready.precheck {
                let dropped_command = drop_secret_lines(&precheck.command);
                if dropped_command.dropped > 0 {
                    dropped_any += dropped_command.dropped;
                    scanned.secret_lines_dropped += dropped_command.dropped as u32;
                    let command = dropped_command.content.trim().to_string();
                    if command.is_empty() {
                        ready.precheck = None;
                    } else {
                        ready.precheck = Some(
                            cowbot_core::automation::AutomationPrecheck::new(command)
                                .with_timeout(precheck.timeout_seconds),
                        );
                    }
                }
            }
            if dropped_any > 0 {
                traced_warning_dropped(scanned, relative, dropped_any as u32);
            }
            if ready.name.is_empty() || ready.prompt.is_empty() {
                return Err((
                    if ready.name.is_empty() {
                        format!("{} {}", file_display_name(relative), ordinal + 1)
                    } else {
                        ready.name.clone()
                    },
                    "an imported schedule needs a non-empty name and prompt".to_string(),
                ));
            }
            Ok(ready)
        }
    }
}

fn sanitize_ability(
    entry: ParsedAbilityEntry,
    relative: &str,
    ordinal: usize,
    scanned: &mut ScannedFolder,
) -> Result<ParsedAbility, (String, String)> {
    match entry {
        ParsedAbilityEntry::Invalid { name, message } => Err((
            clean_inline(
                &if name.trim().is_empty() {
                    format!("{} {}", file_display_name(relative), ordinal + 1)
                } else {
                    name
                },
                EXTERNAL_BOT_MAX_NAME_CHARS,
            ),
            message,
        )),
        ParsedAbilityEntry::Ready(mut ability) => {
            let dropped_name = drop_secret_lines(&ability.name);
            let dropped_detail = drop_secret_lines(&ability.detail);
            let dropped = dropped_name.dropped + dropped_detail.dropped;
            if dropped > 0 {
                scanned.secret_lines_dropped += dropped as u32;
                traced_warning_dropped(scanned, relative, dropped as u32);
            }
            ability.name = clean_inline(&dropped_name.content, EXTERNAL_BOT_MAX_NAME_CHARS);
            ability.detail =
                truncate_chars(dropped_detail.content.trim(), EXTERNAL_BOT_MAX_DETAIL_CHARS);
            if ability.name.is_empty() {
                Err((
                    format!("{} {}", file_display_name(relative), ordinal + 1),
                    "the ability needs a name".to_string(),
                ))
            } else {
                Ok(ability)
            }
        }
    }
}

fn traced_warning_dropped(scanned: &mut ScannedFolder, relative: &str, dropped: u32) {
    if let Some(existing) = scanned.stays_behind.iter_mut().find(|item| {
        item.source == relative && item.reason == Some(ExternalBotReason::SecretLinesDropped)
    }) {
        let total = existing.count.unwrap_or(0) + dropped;
        existing.count = Some(total);
        return;
    }
    scanned.stays_behind.push(skipped_file(
        relative,
        ExternalBotItemKind::File,
        ExternalBotReason::SecretLinesDropped,
        String::new(),
        Some(dropped),
    ));
}

enum Classification {
    New,
    Changed,
    Unchanged,
    UserEdited,
}

fn classify_existing(
    record: Option<&&ExternalBotImportRecord>,
    target_present: bool,
    current_fingerprint: Option<&str>,
    source_fingerprint: &str,
) -> Classification {
    let Some(record) = record else {
        return Classification::New;
    };
    if !target_present {
        return Classification::UserEdited;
    }
    if current_fingerprint != Some(record.imported_fingerprint.as_str()) {
        return Classification::UserEdited;
    }
    if source_fingerprint == record.source_fingerprint {
        return Classification::Unchanged;
    }
    Classification::Changed
}

type ScheduleCandidateRef<'a> = (&'a str, usize, &'a Result<ParsedSchedule, (String, String)>);
type AbilityCandidateRef<'a> = (&'a str, usize, &'a Result<ParsedAbility, (String, String)>);

struct PlanBuilder<'a> {
    scanned: &'a ScannedFolder,
    imports: &'a HashMap<&'a str, &'a ExternalBotImportRecord>,
    agents: &'a [AgentProfile],
    agents_by_id: &'a HashMap<&'a str, &'a AgentProfile>,
    memories_by_id: &'a HashMap<&'a str, &'a MemoryEntry>,
    automations_by_id: &'a HashMap<&'a str, &'a Automation>,
    active_kinds: &'a HashSet<IntegrationKind>,
    plan: ExternalBotPlan,
    actions: Vec<BotAction>,
    kept: u32,
}

impl<'a> PlanBuilder<'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        scanned: &'a ScannedFolder,
        existing_import: bool,
        imports: &'a HashMap<&'a str, &'a ExternalBotImportRecord>,
        agents: &'a [AgentProfile],
        agents_by_id: &'a HashMap<&'a str, &'a AgentProfile>,
        memories_by_id: &'a HashMap<&'a str, &'a MemoryEntry>,
        automations_by_id: &'a HashMap<&'a str, &'a Automation>,
        active_kinds: &'a HashSet<IntegrationKind>,
    ) -> Self {
        Self {
            scanned,
            imports,
            agents,
            agents_by_id,
            memories_by_id,
            automations_by_id,
            active_kinds,
            plan: ExternalBotPlan {
                folder: scanned.folder.clone(),
                bot_name: scanned.bot_name.clone(),
                existing_import,
                files_scanned: scanned.files_scanned,
                secret_lines_dropped: scanned.secret_lines_dropped,
                comes_over: Vec::new(),
                changes: Vec::new(),
                stays_behind: scanned.stays_behind.clone(),
                reconnect: Vec::new(),
                warnings: scanned.warnings.clone(),
            },
            actions: Vec::new(),
            kept: 0,
        }
    }

    fn build(&mut self) {
        let persona = self.resolve_persona();
        if let Some(persona) = &persona {
            self.plan.bot_name = persona.name.clone();
        }
        let persona_agent_id = persona.as_ref().map(|persona| persona.agent_id.clone());
        let persona_agent_name = persona.as_ref().map(|persona| persona.name.clone());
        self.resolve_notes(persona_agent_id.clone());
        self.resolve_schedules(persona_agent_id, persona_agent_name.as_deref());
        self.resolve_abilities();
    }

    fn resolve_persona(&mut self) -> Option<PersonaRef> {
        if self.scanned.persona_pieces.is_empty() {
            return None;
        }
        let name = self
            .scanned
            .persona_pieces
            .iter()
            .find_map(|piece| piece.name.clone())
            .unwrap_or_else(|| self.scanned.bot_name.clone());
        let name = clean_inline(&name, EXTERNAL_BOT_MAX_NAME_CHARS);
        let name = if name.is_empty() {
            "Imported bot".to_string()
        } else {
            name
        };
        let role = self
            .scanned
            .persona_pieces
            .iter()
            .find_map(|piece| piece.role.clone())
            .unwrap_or_else(|| "Imported bot".to_string());
        let role = clean_inline(&role, EXTERNAL_BOT_MAX_ROLE_CHARS);
        let role = if role.is_empty() {
            "Imported bot".to_string()
        } else {
            role
        };
        let goal = self
            .scanned
            .persona_pieces
            .iter()
            .find_map(|piece| piece.goal.clone())
            .unwrap_or_else(|| "Help with the work described in the imported persona.".to_string());
        let goal = clean_inline(&goal, EXTERNAL_BOT_MAX_GOAL_CHARS);
        let goal = if goal.is_empty() {
            "Help with the work described in the imported persona.".to_string()
        } else {
            goal
        };
        let mut backstory_parts: Vec<String> = self
            .scanned
            .persona_pieces
            .iter()
            .map(|piece| piece.body.trim().to_string())
            .filter(|body| !body.is_empty())
            .collect();
        if backstory_parts.is_empty() {
            backstory_parts.push(format!("Imported from {}.", self.scanned.bot_name));
        }
        let backstory = truncate_chars(
            &backstory_parts.join("\n\n"),
            EXTERNAL_BOT_MAX_PERSONA_CHARS,
        );
        let source = self.scanned.persona_sources.join(", ");
        let source_fingerprint = agent_fingerprint(&role, &goal, &backstory);
        let record = self.imports.get("persona").copied();
        let target_id = record.map(|record| record.target_id.as_str());
        let target = target_id.and_then(|id| self.agents_by_id.get(id).copied());
        let current_fingerprint =
            target.map(|agent| agent_fingerprint(&agent.role, &agent.goal, &agent.backstory));
        let classification = classify_existing(
            record.as_ref(),
            target.is_some(),
            current_fingerprint.as_deref(),
            &source_fingerprint,
        );

        match classification {
            Classification::New => {
                let final_name = unique_agent_name(&name, self.agents);
                let mut profile =
                    AgentProfile::new(final_name.clone(), role.clone(), goal, backstory);
                // A fresh id keeps a re-import after lost bookkeeping from
                // touching an unrelated agent.
                profile.id = AgentId::random();
                profile.verbose = false;
                self.actions.push(BotAction::CreateAgent {
                    item_key: "persona".to_string(),
                    profile: profile.clone(),
                    source_fingerprint: source_fingerprint.clone(),
                    imported_fingerprint: source_fingerprint,
                });
                self.plan.comes_over.push(ExternalBotPlanItem {
                    key: "persona".to_string(),
                    kind: ExternalBotItemKind::Agent,
                    name: final_name.clone(),
                    source,
                    summary: role,
                    count: None,
                    reason: None,
                });
                Some(PersonaRef {
                    agent_id: profile.id,
                    name: final_name,
                })
            }
            Classification::Changed => {
                let target = target?;
                let mut profile = target.clone();
                profile.role = role.clone();
                profile.goal = goal;
                profile.backstory = backstory;
                self.actions.push(BotAction::UpdateAgent {
                    item_key: "persona".to_string(),
                    target_id: target.id.0.clone(),
                    profile: profile.clone(),
                    source_fingerprint: source_fingerprint.clone(),
                    imported_fingerprint: source_fingerprint,
                });
                self.plan.changes.push(ExternalBotPlanItem {
                    key: "persona".to_string(),
                    kind: ExternalBotItemKind::Agent,
                    name: target.name.clone(),
                    source,
                    summary: role,
                    count: None,
                    reason: None,
                });
                Some(PersonaRef {
                    agent_id: profile.id,
                    name: profile.name,
                })
            }
            Classification::Unchanged => {
                let target = target?;
                self.plan.stays_behind.push(ExternalBotPlanItem {
                    key: "persona".to_string(),
                    kind: ExternalBotItemKind::Agent,
                    name: target.name.clone(),
                    source,
                    summary: target.role.clone(),
                    count: None,
                    reason: Some(ExternalBotReason::Unchanged),
                });
                Some(PersonaRef {
                    agent_id: target.id.clone(),
                    name: target.name.clone(),
                })
            }
            Classification::UserEdited => {
                let item_name = target.map(|agent| agent.name.clone()).unwrap_or(name);
                self.plan.stays_behind.push(ExternalBotPlanItem {
                    key: "persona".to_string(),
                    kind: ExternalBotItemKind::Agent,
                    name: item_name.clone(),
                    source,
                    summary: role,
                    count: None,
                    reason: Some(ExternalBotReason::UserEdited),
                });
                self.kept += 1;
                target.map(|agent| PersonaRef {
                    agent_id: agent.id.clone(),
                    name: agent.name.clone(),
                })
            }
        }
    }

    fn resolve_notes(&mut self, persona_agent_id: Option<AgentId>) {
        for note in &self.scanned.notes {
            let mut new_count = 0_u32;
            let mut update_count = 0_u32;
            let mut kept_count = 0_u32;
            let mut unchanged_count = 0_u32;
            let mut had_manifest = false;
            for (index, content) in note.entries.iter().enumerate() {
                let manifest_key = format!("{}:{index}", note.manifest_prefix);
                let source_fingerprint = memory_fingerprint(content);
                let record = self.imports.get(manifest_key.as_str()).copied();
                if record.is_some() {
                    had_manifest = true;
                }
                let target_id = record.map(|record| record.target_id.as_str());
                let target = target_id.and_then(|id| self.memories_by_id.get(id).copied());
                let current_fingerprint = target.map(|entry| memory_fingerprint(&entry.content));
                match classify_existing(
                    record.as_ref(),
                    target.is_some(),
                    current_fingerprint.as_deref(),
                    &source_fingerprint,
                ) {
                    Classification::New => {
                        self.actions.push(BotAction::CreateMemory {
                            item_key: manifest_key,
                            content: content.clone(),
                            agent_id: persona_agent_id.clone(),
                            kind: note.kind,
                            pinned: note.pinned,
                            source_fingerprint: source_fingerprint.clone(),
                            imported_fingerprint: source_fingerprint,
                        });
                        new_count += 1;
                    }
                    Classification::Changed => {
                        if let Some(target) = target {
                            self.actions.push(BotAction::UpdateMemory {
                                item_key: manifest_key,
                                target_id: target.id.clone(),
                                content: content.clone(),
                                source_fingerprint: source_fingerprint.clone(),
                                imported_fingerprint: source_fingerprint,
                            });
                            update_count += 1;
                        }
                    }
                    Classification::Unchanged => unchanged_count += 1,
                    Classification::UserEdited => kept_count += 1,
                }
            }
            let plan_key = format!("note:{}", note.relative);
            let source_item =
                |count: Option<u32>, reason: Option<ExternalBotReason>| ExternalBotPlanItem {
                    key: plan_key.clone(),
                    kind: note.plan_kind,
                    name: note.name.clone(),
                    source: note.relative.clone(),
                    summary: String::new(),
                    count,
                    reason,
                };
            if new_count > 0 || update_count > 0 {
                let item = source_item(Some(new_count + update_count), None);
                if had_manifest {
                    self.plan.changes.push(item);
                } else {
                    self.plan.comes_over.push(item);
                }
            }
            if kept_count > 0 {
                self.plan.stays_behind.push(source_item(
                    Some(kept_count),
                    Some(ExternalBotReason::UserEdited),
                ));
                self.kept += kept_count;
            } else if new_count == 0 && update_count == 0 {
                self.plan.stays_behind.push(source_item(
                    Some(unchanged_count),
                    Some(ExternalBotReason::Unchanged),
                ));
            }
        }
    }

    fn resolve_schedules(&mut self, persona_agent_id: Option<AgentId>, persona_name: Option<&str>) {
        let active_kinds: HashSet<IntegrationKind> = self.active_kinds.clone();
        let schedules: Vec<ScheduleCandidateRef<'_>> = self
            .scanned
            .schedules
            .iter()
            .map(|candidate| {
                (
                    candidate.relative.as_str(),
                    candidate.ordinal,
                    &candidate.entry,
                )
            })
            .collect();
        let mut schedule_reconnect: HashSet<IntegrationKind> = HashSet::new();
        for (relative, ordinal, entry) in schedules {
            let key = format!("automation:{relative}:{ordinal}");
            let (name, ready) = match entry {
                Ok(ready) => (ready.name.clone(), Some(ready)),
                Err((name, message)) => {
                    self.plan.stays_behind.push(ExternalBotPlanItem {
                        key,
                        kind: ExternalBotItemKind::Automation,
                        name: name.clone(),
                        source: relative.to_string(),
                        summary: truncate_chars(message, EXTERNAL_BOT_MAX_DETAIL_CHARS),
                        count: None,
                        reason: Some(ExternalBotReason::InvalidEntry),
                    });
                    continue;
                }
            };
            let ready = ready.expect("checked above");
            let assignee = match self.resolve_assignee(
                ready.assignee.as_deref(),
                persona_agent_id.as_ref(),
                persona_name,
            ) {
                Some(assignee) => assignee,
                None => {
                    let detail = ready
                        .assignee
                        .as_deref()
                        .map(|raw| format!("assignee '{raw}' was not found"))
                        .unwrap_or_else(|| "no agent to assign this automation to".to_string());
                    self.plan.stays_behind.push(ExternalBotPlanItem {
                        key,
                        kind: ExternalBotItemKind::Automation,
                        name,
                        source: relative.to_string(),
                        summary: truncate_chars(&detail, EXTERNAL_BOT_MAX_DETAIL_CHARS),
                        count: None,
                        reason: Some(ExternalBotReason::NoAssignee),
                    });
                    continue;
                }
            };
            let source_fingerprint = automation_fingerprint(
                &ready.name,
                &ready.prompt,
                ready.schedule.as_ref(),
                ready.event.as_ref(),
                ready.precheck.as_ref(),
                ready.missed_run_grace_minutes,
                &assignee,
            );
            let record = self.imports.get(key.as_str()).copied();
            let target_id = record.map(|record| record.target_id.as_str());
            let target = target_id.and_then(|id| self.automations_by_id.get(id).copied());
            let current_fingerprint = target.map(|automation| {
                automation_fingerprint(
                    &automation.name,
                    &automation.prompt,
                    automation.schedule.as_ref(),
                    automation.event.as_ref(),
                    automation.precheck.as_ref(),
                    automation.missed_run_grace_minutes,
                    &automation.assignee,
                )
            });
            let classification = classify_existing(
                record.as_ref(),
                target.is_some(),
                current_fingerprint.as_deref(),
                &source_fingerprint,
            );
            let summary = schedule_summary(ready.schedule.as_ref(), ready.event.as_ref());
            match classification {
                Classification::New => {
                    let mut new = NewAutomation::new(
                        ready.name.clone(),
                        ready.prompt.clone(),
                        assignee.clone(),
                    );
                    new.approval_level = ApprovalLevel::Ask;
                    new.schedule = ready.schedule.clone();
                    new.event = ready.event.clone();
                    new.precheck = ready.precheck.clone();
                    new.enabled = false;
                    new.missed_run_grace_minutes = ready.missed_run_grace_minutes;
                    if let Some(event) = &ready.event {
                        if let Some(platform) = event.platform {
                            if !active_kinds.contains(&platform)
                                && schedule_reconnect.insert(platform)
                            {
                                self.plan.reconnect.push(ExternalBotReconnectItem {
                                    name: platform.display_name().to_string(),
                                    source: relative.to_string(),
                                    platform: Some(platform),
                                    requires: Vec::new(),
                                    detail: String::new(),
                                });
                            }
                        }
                    }
                    self.actions.push(BotAction::CreateAutomation {
                        item_key: key.clone(),
                        new,
                        source_fingerprint: source_fingerprint.clone(),
                        imported_fingerprint: source_fingerprint,
                    });
                    self.plan.comes_over.push(ExternalBotPlanItem {
                        key,
                        kind: ExternalBotItemKind::Automation,
                        name,
                        source: relative.to_string(),
                        summary,
                        count: None,
                        reason: None,
                    });
                }
                Classification::Changed => {
                    let Some(target) = target else {
                        continue;
                    };
                    let update = AutomationUpdate {
                        name: Some(ready.name.clone()),
                        prompt: Some(ready.prompt.clone()),
                        assignee: Some(assignee),
                        approval_level: None,
                        enabled: None,
                        missed_run_grace_minutes: Some(ready.missed_run_grace_minutes),
                        channel_id: None,
                        schedule: Some(ready.schedule.clone()),
                        event: Some(ready.event.clone()),
                        precheck: Some(ready.precheck.clone()),
                    };
                    self.actions.push(BotAction::UpdateAutomation {
                        item_key: key.clone(),
                        target_id: target.id.0.clone(),
                        update,
                        source_fingerprint: source_fingerprint.clone(),
                        imported_fingerprint: source_fingerprint,
                    });
                    self.plan.changes.push(ExternalBotPlanItem {
                        key,
                        kind: ExternalBotItemKind::Automation,
                        name: ready.name.clone(),
                        source: relative.to_string(),
                        summary,
                        count: None,
                        reason: None,
                    });
                }
                Classification::Unchanged => {
                    if let Some(target) = target {
                        self.plan.stays_behind.push(ExternalBotPlanItem {
                            key,
                            kind: ExternalBotItemKind::Automation,
                            name: target.name.clone(),
                            source: relative.to_string(),
                            summary,
                            count: None,
                            reason: Some(ExternalBotReason::Unchanged),
                        });
                    }
                }
                Classification::UserEdited => {
                    self.plan.stays_behind.push(ExternalBotPlanItem {
                        key,
                        kind: ExternalBotItemKind::Automation,
                        name: target.map(|a| a.name.clone()).unwrap_or(name),
                        source: relative.to_string(),
                        summary,
                        count: None,
                        reason: Some(ExternalBotReason::UserEdited),
                    });
                    self.kept += 1;
                }
            }
        }
    }

    fn resolve_assignee(
        &self,
        requested: Option<&str>,
        persona_agent_id: Option<&AgentId>,
        persona_name: Option<&str>,
    ) -> Option<AgentId> {
        if let Some(raw) = requested.map(str::trim).filter(|raw| !raw.is_empty()) {
            if let Some(agent) = self
                .agents
                .iter()
                .find(|agent| agent.name.eq_ignore_ascii_case(raw))
            {
                return Some(agent.id.clone());
            }
            if persona_name.is_some_and(|name| name.eq_ignore_ascii_case(raw)) {
                return persona_agent_id.cloned();
            }
            return None;
        }
        if let Some(id) = persona_agent_id {
            return Some(id.clone());
        }
        if self.agents.len() == 1 {
            return Some(self.agents[0].id.clone());
        }
        None
    }

    fn resolve_abilities(&mut self) {
        let active_kinds = self.active_kinds.clone();
        let abilities: Vec<AbilityCandidateRef<'_>> = self
            .scanned
            .abilities
            .iter()
            .map(|candidate| {
                (
                    candidate.relative.as_str(),
                    candidate.ordinal,
                    &candidate.entry,
                )
            })
            .collect();
        for (relative, ordinal, entry) in abilities {
            let key = format!("ability:{relative}:{ordinal}");
            let ability = match entry {
                Ok(ability) => ability,
                Err((name, message)) => {
                    self.plan.stays_behind.push(ExternalBotPlanItem {
                        key,
                        kind: ExternalBotItemKind::Ability,
                        name: name.clone(),
                        source: relative.to_string(),
                        summary: truncate_chars(message, EXTERNAL_BOT_MAX_DETAIL_CHARS),
                        count: None,
                        reason: Some(ExternalBotReason::InvalidEntry),
                    });
                    continue;
                }
            };
            let connected = ability
                .platform
                .is_some_and(|platform| active_kinds.contains(&platform));
            let reason = if connected {
                ExternalBotReason::PlatformConnected
            } else {
                ExternalBotReason::NeedsReconnect
            };
            self.plan.stays_behind.push(ExternalBotPlanItem {
                key,
                kind: ExternalBotItemKind::Ability,
                name: ability.name.clone(),
                source: relative.to_string(),
                summary: ability.detail.clone(),
                count: None,
                reason: Some(reason),
            });
            if !connected {
                self.plan.reconnect.push(ExternalBotReconnectItem {
                    name: ability.name.clone(),
                    source: relative.to_string(),
                    platform: ability.platform,
                    requires: ability.requires.clone(),
                    detail: ability.detail.clone(),
                });
            }
        }
    }
}

struct PersonaRef {
    agent_id: AgentId,
    name: String,
}

fn schedule_summary(
    schedule: Option<&AutomationSchedule>,
    event: Option<&AutomationEventTrigger>,
) -> String {
    if let Some(schedule) = schedule {
        return format!("{} ({})", schedule.expression, schedule.timezone);
    }
    if let Some(event) = event {
        return match event.platform {
            Some(platform) => format!("event: {} ({})", event.kind.as_str(), platform.as_str()),
            None => format!("event: {}", event.kind.as_str()),
        };
    }
    String::new()
}

/// Return `name` when free in the workspace, otherwise `name (imported)`,
/// `name (imported 2)`, and so on.
fn unique_agent_name(name: &str, agents: &[AgentProfile]) -> String {
    let taken = |candidate: &str| {
        agents
            .iter()
            .any(|agent| agent.name.eq_ignore_ascii_case(candidate))
    };
    if !taken(name) {
        return name.to_string();
    }
    let base = format!(
        "{} (imported)",
        truncate_chars(name, EXTERNAL_BOT_MAX_NAME_CHARS - 12)
    );
    if !taken(&base) {
        return base;
    }
    let mut index = 2_u32;
    loop {
        let candidate = format!(
            "{} (imported {})",
            truncate_chars(name, EXTERNAL_BOT_MAX_NAME_CHARS - 16),
            index
        );
        if !taken(&candidate) {
            return candidate;
        }
        index += 1;
    }
}
