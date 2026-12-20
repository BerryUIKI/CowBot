# ADR-0094: Import an external bot

- **Status**: Accepted
- **Date**: 2026-12-21
- **Discussion**: P4.5 of [P4 — Orca-derived patterns](../plans/P4-orca-patterns.md)
- **Supersedes**: None
- **Related**: [ADR-0020](0020-config-and-secrets.md), [ADR-0056](0056-im-integrations.md), [ADR-0060](0060-im-approvals.md)

## Context

`.cowpkg` moves a CowBot workspace to another CowBot workspace, and agent
templates are JSON. Nothing reads the folder of another bot application to
bring its persona, memory notes, skills, and schedules into CowBot. People
migrating from a self-hosted bot app therefore copy files by hand, and risk
copying API keys, platform tokens, session state, or databases along with
them.

The P4.5 stream adopts Orca's "Import an external bot" pattern: a read-only
reader scans a folder, proposes a grouped plan, and writes nothing until the
user confirms. Imported automations must arrive paused so the old bot and
CowBot do not both run the same job, and abilities whose credentials are
missing are listed for reconnect. Re-running the import offers an update that
brings over only new or changed items and keeps user edits.

The reader cannot know every external format. It recognises common folder
conventions and common schedule and ability shapes, skips sensitive file types
by name without opening them, and drops secret-looking lines as a best effort
that the review step reports.

## Decision

### 1. Pure reader and value types in `cowbot-core::external_bot`

The core crate holds the value types the plan and result cross the client
boundary with — `ExternalBotPlan`, `ExternalBotPlanItem`, `ExternalBotItemKind`,
`ExternalBotReason`, `ExternalBotReconnectItem`, `ExternalBotImportResult`, and
the bookkeeping record `ExternalBotImportRecord` / `ExternalBotTargetKind` —
and the pure parsing rules, all ts-rs exported where the desktop renders them:

- **Path classification.** File names are classified before their contents are
  considered. Key, login, session, database, configuration, and history files
  (`*.key`, `*.pem`, `.env*`, `auth*.json`, `*session*`, `*.sqlite`, `*.db`,
  `config.*`, `*history*`, …) are never opened; the plan lists them under
  **Stays behind** with their reason. Unsupported extensions and files over
  512 KiB are skipped too.
- **Persona.** A persona or instructions file (`AGENTS.md`, `SOUL.md`,
  `persona.md`, `system*.md`, `instructions*.md`, …) may start with a
  frontmatter block (`name`, `role`, `goal`) and labelled sections
  (`Name:`, `Role:`, `Goal:`, `# Role`, `## Goal`, …). The remainder is the
  backstory, truncated to a bound.
- **Memory notes.** Markdown notes (`MEMORY.md`, `memory/**`, `notes/**`) are
  split into entries by blank lines, bullets, and headings, each bounded to
  `MEMORY_ENTRY_MAX_CHARS`.
- **Skills.** A `SKILL.md` or a file under `skills/**` becomes one pinned note
  whose content is headed `Skill: <name>` (or `Skill: <name> (part i/n)` when
  split across entries).
- **Schedules.** JSON or YAML lists (`schedules*`, `routines*`,
  `automations*`, `cron*`, `jobs*`) are parsed by
  `parse_schedule_file` into a prompt, a cron or RRULE expression (or the
  `hourly` / `daily` / `weekdays` / `weekly` presets), an optional event
  trigger, precheck, timezone, assignee, and missed-run grace. Every entry is
  validated with the same `NewAutomation::validate()` the automation service
  uses; an invalid entry stays behind as `InvalidEntry` with a message.
- **Abilities.** JSON or YAML lists (`abilities*`, `connections*`,
  `integrations*`, `connectors*`, `slots*`) are parsed for their **names,
  platforms, and credential names only** — a credential value is never read
  into the plan. Missing credentials become reconnect items.
- **Secret-looking lines.** Every text the reader would import passes
  through `drop_secret_lines`, which reuses the core credential redaction
  rules; dropped lines are counted and reported per file
  (`SecretLinesDropped`).
- **Fingerprints.** Stable SHA-256 fingerprints of the normalised source text
  for each item kind (agent, automation, memory) let the update pass detect
  source changes and local edits without trusting timestamps.

### 2. Read-only scan, bounds, and the grouped plan in `ExternalBotService`

`ExternalBotService::plan(folder)` in `cowbot-service` walks the folder in
sorted order (so plans are deterministic), follows no symlinks, and skips
vendor directories (`.git`, `node_modules`, `target`, `dist`, `build`,
`__pycache__`, `.venv`, `venv`). Bounds keep a scan cheap: at most 2,000 files
scanned, depth 6, and 512 KiB per file; hitting a bound adds a warning to the
plan rather than failing. The scan never writes to the folder.

`resolve` turns the scan into a plan grouped for review:

- **Comes over** — items that would be created: the persona agent, memory
  notes, skills, and ready schedules.
- **Changes** — items an earlier import created whose source changed and
  whose local copy was not edited.
- **Stays behind** — skipped sensitive or unsupported files, secret-looking
  line counts, invalid entries, schedules with no agent to assign them to
  (`NoAssignee`), unchanged items, and items the user edited (`UserEdited`).
  Abilities are always listed here: credentials are never imported. An
  ability whose platform is already connected reads `PlatformConnected`;
  the others read `NeedsReconnect`.
- **Reconnect** — abilities and connector platforms that need the user to
  connect them after import; the credential names are listed, never values.

`plan` reads only. `preview_external_bot` in the desktop app, `cowbot import-bot`
without `--apply` in the CLI, and the review modal all stop at this point.

### 3. Apply, paused automations, and the update manifest

`ExternalBotService::apply(folder, actor)` resolves the plan again and writes
only the plan's creates and updates through existing services —
`AutomationService`, `MemoryService`, `Store::upsert_agent`, and
`ChannelService::ensure_agent_channel` for the agent's direct conversation:

- **Agent.** One agent is created or updated from the persona; a name that
  collides with an existing agent becomes `Name (imported)`, `Name (imported 2)`,
  ….
- **Memory and skills.** Each note entry becomes a `MemoryEntry` with
  `MemorySource::Imported`, scoped to the persona agent when one exists (or
  the workspace), `source_ref` `external-bot:{source_key}:{item_key}`, and
  skills pinned with kind `Note`.
- **Automations.** Schedules are created as `Automation`s with `enabled: false`
  and `approval_level: Ask`, no channel, and the assignee resolved from the
  schedule, the persona agent, or an existing agent of that name. The result
  counts how many automations were paused.
- **Audit.** When anything was created or updated, an `external_bot.imported`
  audit event is appended with the source as `System`.

The update manifest is migration `0027_external_bot_imports.sql`, table
`external_bot_imports(workspace_id, source_key, item_key, target_kind,
target_id, source_fingerprint, imported_fingerprint, imported_at)` keyed by
`(workspace_id, source_key, item_key)`. `source_key` is the first 16 hex
characters of the SHA-256 of the canonical folder path; `item_key` is stable
within a folder (`persona`, `memory:{rel}:{ordinal}`, `skill:{rel}:{ordinal}`,
`automation:{rel}:{ordinal}`). On a re-run each source item is classified as:

1. **New** when no record exists.
2. **UserEdited** (kept) when the target row is gone or its current
   fingerprint differs from the record's `imported_fingerprint` — the user
   changed the local copy, so the import leaves it alone and says so.
3. **Unchanged** when the source fingerprint equals the record's
   `source_fingerprint` — nothing is listed as changing and nothing is written.
4. **Changed** otherwise: the plan offers it under **Changes** and apply
   updates the target and refreshes the record.

A second apply over an unchanged folder writes nothing and records nothing.
The result reports `created`, `updated`, `kept`, `automations_paused`,
`secret_lines_dropped`, and `reconnect`.

### 4. Local-only surfaces

Import reads a folder on the device and creates a profile's worth of data, so
it is a local-runtime operation like worktrees: inherent methods on
`LocalClient` (`preview_external_bot`, `apply_external_bot`,
`import_external_bot`), Tauri commands `preview_external_bot` and
`apply_external_bot` in `desktop/src-tauri/src/commands.rs`, and the
`cowbot import-bot --folder <dir> [--apply]` CLI subcommand. In server mode the
desktop shows the local-only note from the Team section rather than offering
the button, and the server learns nothing about an import. The frontend never
touches SQLite: it calls the two Tauri commands through `api.ts`, and the
generated types came from `cowbot-core::external_bot`.

**Settings → Team** gains an **Import from another bot app** section
(`ExternalBotImport.tsx`): **Choose folder…** opens a directory picker, the
plan appears in a modal grouped **Comes over** / **Changes** / **Stays behind**
with the scan counts, warnings, and the reconnect list, and only the confirm
button (**Import**, or **Update** when the folder was imported before) writes.
Afterwards the shell reloads agents, channels, and tasks.

### 5. Limits and safety posture

The reader is best effort: it recognises the conventions documented here and
names anything it skips. A secret that does not look like a secret line and
lives in a file type classified as benign is not caught, so the review step
shows the scanned count and dropped-line count and the plan is confirmed
before anything is written. Credentials are never imported, so abilities and
connector connectors are listed for the user to reconnect by hand. Imports
are per workspace and source folder; the manifest is not exported in
`.cowpkg`, and a fresh workspace treats the same folder as a new import.

## Alternatives considered

- **Automatic import on first open of a workspace.** Rejected: it writes
  before the user sees what comes over, and it would surprise a user who
  only wants to point CowBot at a folder.
- **Import credentials along with abilities.** Rejected: secrets in another
  app's file formats would cross into CowBot's config without the user
  explicitly connecting the platform, and the plan would have to display
  them or hide them. Abilities are listed for reconnect instead.
- **Enable imported automations immediately.** Rejected: the old bot is
  usually still running, and two bots running the same schedule would
  duplicate work. Paused-by-default makes enabling an explicit action.
- **Recreate or overwrite on every re-run.** Rejected: it would discard
  local edits and re-pause automations the user already enabled. The manifest
  and fingerprints distinguish changed source from user-edited copies.
- **Read arbitrary files and guess formats.** Rejected: reading key, login,
  session, database, and config files is the main risk of importing an
  unknown folder. Classification by name keeps those files unopened and
  visible in **Stays behind**.

## Consequences

- A user can bring persona, memory, skills, and schedules from a common
  external bot folder into CowBot with a review step; nothing is written
  until they confirm, and imported automations start paused.
- Migration `0027_external_bot_imports.sql` adds one table; the next migration
  number is `0028`. The `MemorySource::Imported` value and
  `NewMemory.source_ref` extend memory entries without touching existing rows.
- `cowbot-core` gains the `external_bot` module and value types (generated
  desktop types regenerated with `pnpm run generate:types`); `cowbot-store`
  gains the manifest repository; `cowbot-service` gains
  `ExternalBotService`; `cowbot-client`, the CLI, the Tauri commands, and the
  desktop Settings → Team section expose it locally.
- The import cannot infer every format; unrecognised files stay behind as
  `UnsupportedFile`, and the next reader extension is a new convention in
  `cowbot-core::external_bot` with its own test.
- The next ADR number is `0095`.
