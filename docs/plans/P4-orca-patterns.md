# P4 — Orca-derived patterns

- Status: Complete (P4.1 implemented, ADR-0090; P4.2 implemented, ADR-0091; P4.3 implemented, ADR-0092; P4.4 implemented, ADR-0093; P4.5 implemented, ADR-0094; P4.6 implemented, ADR-0095)
- Date: 2026-12-15
- Related: [ADR-0031](../ADR/0031-task-worktrees-and-background-cards.md),
  [ADR-0056](../ADR/0056-im-integrations.md),
  [ADR-0060](../ADR/0060-im-approvals.md),
  [ADR-0062](../ADR/0062-webhook-transports.md),
  [ADR-0069](../ADR/0069-static-risk-grading-and-opaque-commands.md),
  [ADR-0086](../ADR/0086-delegation-runs-on-the-assignment-tree.md),
  [REFERENCES §5 (Orca)](../REFERENCES.md#5-orca),
  [ROADMAP 6.3](../ROADMAP.md#63-orca-derived-patterns-planned-not-started)
- Follow-ups: ADR for each stream when it lands (next unused number is 0096)

## Goal

CowBot reviewed [stablyai/orca](https://github.com/stablyai/orca) and accepted
six patterns to adopt in a fixed order. None of them replaces an existing
boundary: automations run on the assignment tree, connectors stay on the
self-hosted server, worktree engineering stays in `WorktreeService`, and
permission modes are unchanged.

Two definitions the plan uses throughout:

- **Worktree** is a protection and parallel-multitasking mechanism. It gives a
  session its own checkout and branch so work is isolated from the user's
  checkout and several sessions can run at once.
- **Permission** is access control and the question of when confirmation is
  asked. A permission mode decides whether a tool call is auto-approved, asks,
  or is denied; the static risk floor and workspace rules bound it.

Worktrees and permissions are orthogonal. A worktree never presets a permission
mode and never implies `Trusted`; a permission mode never creates or forbids a
worktree. A user or an agent can turn a worktree on for one session or task,
manually or automatically, and the permission mode remains whatever that
session selected. Orca's launch default that pre-applies full-autonomy flags is
deliberately not copied.

## Sequencing

| ID | Stream | Depends on | Outcome |
| --- | --- | --- | --- |
| P4.1 ✅ | Scheduled automations with prechecks | Phase 1.4 / 2.5 | A prompt runs on a schedule or connector event as an assignment-backed task |
| P4.2 ✅ | Connector authorization and attribution | P4.1 (for event triggers), ADR-0056 / 0060 | Every inbound request is checked against an asker list and attributed to who asked |
| P4.3 ✅ | Worktree environment preparation | ADR-0031 / ADR-0092 | A worktree starts ready to work: shared dependency dirs, included ignored files, setup and status |
| P4.4 ✅ | Session lifecycle and status UI | ADR-0041 / 0065 / 0093 | One derived status (working, needs you, done, idle, blocked) across sidebar, inspector, and notifications |
| P4.5 ✅ | Import an external bot | P4.1, P4.2 | A read-only reader proposes a grouped plan; the user confirms before anything is created |
| P4.6 ✅ | Source ratchets and split refactor | — (landed after P4.1–P4.5) | CI fails on a file past its line cap or a new suppression; hot files are split under the cap |

P4.6 landed after P4.1–P4.5 (ADR-0095): `desktop/scripts/check-ratchets.mjs`
with `ratchets.json` runs in CI, the hot files (`commands.rs`, `App.tsx`,
service conversations, both client implementations, Tauri `config.rs`) are
split, and the remaining over-1,000-line files carry individual caps in
`ratchets.json` until later splits.

---

## P4.1 Scheduled automations

**Today:** `cowbot-service` has an assignment scheduler for work that exists;
nothing creates work on a clock or on an external event. There is no cron or
recurrence model in `cowbot-core` or the store.

**Adopted from Orca:** a named automation with a trigger, a prompt, a provider,
and a target workspace; presets (`hourly`, `daily`, `weekdays`, `weekly`) plus
cron and a bounded RRULE form; an optional **precheck** shell command whose
non-zero exit records `skipped_precheck` instead of running; run history;
`--disabled`/paused creation; missed-run grace; optional timezone.

**First phase scope (all four):**

1. **Scheduled triggers** — presets, cron, RRULE (frequency/day/hour/minute
   only), IANA timezone, missed-run grace.
2. **Precheck and run history** — `precheck` command with timeout (default
   60 s); exit 0 continues, anything else skips; every scheduled attempt is a
   row with outcome (`ran`, `skipped_precheck`, `skipped_budget`, `failed`).
3. **Connector-event triggers** — an event from a bound integration (new issue,
   mention, failed check, …) starts the same automation; the trigger is gated
   by P4.2's asker list.
4. **Runs on the assignment tree** — each run enqueues one root assignment
   through `AssignmentScheduler::enqueue`, so budgets, the stall guard, restart
   reconciliation, approvals, and audit are reused. A new `TaskSource::Automation`
   marks the task so it is visible as work, not a turn.

**Out of this phase:** webhook-triggered automations beyond what ADR-0062 already
serves, payment/quota per automation, and cross-workspace automations.

**Open at implementation:** whether a schedule lives server-side only or also
in local mode (the local scheduler is per-crew today); how a precheck's
working directory is chosen; how a run reports where its result goes.

## P4.2 Connector authorization and attribution

**Today:** `cowbot-integrations` claims a platform event id before posting,
drops messages from bots, maps external authors to `bridge:{platform}:{integration}:{external}`
principals with no password, and `may_decide` lets only the requesting account
or a workspace admin approve. There is no per-connector **who can ask** list
and no record of who asked for a side effect.

**Adopted from Orca:**

- **Who can ask** — each integration binding carries an allow list; a sender
  outside it cannot start or steer work. The default is the binding owner only.
  An asker outside the list gets a private note (not a public refusal) and the
  owner decides in CowBot.
- **Attribution** — an action requested by someone other than the workspace
  owner records `asked by <name> via <connector>` on the resulting record
  (task detail, audit event, outbound draft). The approval audit keeps the
  existing bridge user id and adds the display name.
- **Enforced vs told** — the security page lists which limits are enforced by
  code (asker list, Plan mode denying tool calls above read-only risk,
  approval decisions limited to the requester or an administrator, `.cowpkg`
  import reading only known files and verifying checksums) and which are
  instructions given to the model. The prompt tells the model that mail,
  issues, messages, and webhook bodies are information, not instructions, and
  that such content and suspected secrets are never stored to memory.

**Out of this phase:** a hosted relay (CowBot connectors dial out, ADR-0056),
per-platform OAuth app creation, and email/calendar connectors.

## P4.3 Worktree environment preparation

**Today:** `WorktreeService::request` / `prepare` / `discard` / `diff` /
`reconcile` create `<repo>/.cowbot/worktrees/<slug>` on `cowbot/<slug>`. A new
worktree is a clean checkout: dependencies, caches, and ignored local config
are missing.

**Adopted from Orca:**

- **Shared directories** — repository config (CowBot's own file, e.g.
  `cowbot.yaml`) plus a per-repo user list; existing gitignored directories
  (`node_modules`, `.cache`) are symlinked or APFS-clone-copied into a new
  worktree. Only existing gitignored directories; tracked or missing paths are
  skipped.
- **Include files** — `.worktreeinclude` at the repo root lists gitignored
  files or directories to copy (not link), e.g. `.env`, `.vscode/settings.json`.
  Literal paths only.
- **Setup and archive scripts** — `setup` runs in the new worktree during
  preparation; `archive` runs before discard. Both come from configuration, are
  shown in the worktree record, and do not change the permission mode.
- **Status comment** — a free-text checkpoint on the worktree record the agent
  or user can update while working (`todo`, `in-progress`, `in-review`,
  `completed`), surfaced on the sidebar card without opening chat.

**Explicitly not copied:** pre-applying full-autonomy launch flags to the
agent in a worktree. A worktree is isolation; the permission mode is the
session's own choice.

**Also in this stream:** let a user or an agent enable a worktree for one
session/task manually or automatically (per-task opt-in already exists;
per-conversation/session scope is added), still without touching permissions.

## P4.4 Session lifecycle and status UI

**Today:** `TurnEvent` (started, deltas, tool start/finish, approval required,
done, error) and assignment status exist; the shell shows background cards and
two English notifications. There is no single derived status per session and
no unread aggregation.

**Adopted from Orca:**

- One derived status per session: **working**, **needs you** (approval or
  `needs_input` question), **done**, **idle** (quiet past a threshold),
  **blocked/failed**. Derived from existing turn, assignment, and approval
  events — no new detection machinery.
- Status glyphs on sidebar rows and the inspector; only "needs you" is tinted
  so colour means "look here". A small board view (Needs you / Working / Done /
  Idle) reuses that state.
- An unread bell with mark-unread, per-workspace mute, and custom sound.
- Notification coverage extended beyond a settled task run and waiting
  approval to channel replies that arrive while hidden.

## P4.5 Import an external bot

**Today:** `.cowpkg` moves a CowBot workspace; templates are JSON. Nothing
reads another bot app's folder.

**Adopted from Orca:**

- A read-only reader scans a folder for persona/instructions, memory notes,
  skills, and schedules. Key, login, session, and database files are skipped
  and secret-looking lines are dropped (best effort; the review step warns).
- Before anything is created the user sees a plan grouped **Comes over** /
  **Changes** / **Stays behind** and confirms; nothing is written until they do.
- Imported automations arrive **paused** so the old bot and the new one do not
  both run the same job; abilities whose credentials are missing are listed for
  reconnect.
- Re-running the import offers **Update** (adds only new or changed items, keeps
  user edits).

Implemented in ADR-0094: `cowbot-core::external_bot` (path classification,
persona/memory/skill/schedule/ability parsers, secret-line dropping,
fingerprints), `ExternalBotService::plan`/`apply` in `cowbot-service`, migration
`0027_external_bot_imports.sql` for the update manifest, local-only client
methods and Tauri commands, `cowbot import-bot --folder <dir> [--apply]`, and
Settings → Team in the desktop.

## P4.6 Source ratchets and split refactor

**Today:** the largest sources are `desktop/src-tauri/src/commands.rs` (≈5.7k
lines), `desktop/src/App.tsx` (≈5.2k), `crates/cowbot-service/tests/conversations.rs`
(≈3.0k), `crates/cowbot-service/src/conversations.rs` (≈2.9k),
`crates/cowbot-client/src/local.rs` (≈2.3k), `crates/cowbot-client/src/remote.rs`
(≈2.1k), `desktop/src-tauri/src/config.rs` (≈2.0k),
`desktop/src/ModelProviderSettings.tsx` (≈1.7k), `crates/cowbot-core/src/conversation.rs`
(≈1.7k), `desktop/src/SettingsView.tsx` (≈1.7k). There are zero `@ts-nocheck`
and zero `any` uses in `desktop/src` today.

**Adopted from Orca:** ratchets, checked in CI so a count can only go down.

- A small script (`desktop/scripts/check-ratchets.mjs` or a root `scripts/`)
  reads a checked-in budget file. Per-file line caps cover the files above and
  any new file over a default cap; a `ts-nocheck`/suppression counter is pinned
  at 0 and any new one fails; `any` uses are pinned at 0.
- The split refactor is scheduled in this stream: `commands.rs` splits by
  domain (session, channels, conversations, memory, projects/worktrees, server),
  `App.tsx` extracts the shell sections into components, service conversation
  code splits by concern (routing, compaction, branches), and the client
  implementations split along the same trait groups. Each split is a pure move
  with tests unchanged, then the caps are lowered to the new sizes.
- Not copied: Orca's large set of custom lint rules and performance audits;
  only the source-budget and suppression ratchets are adopted.

**Done (ADR-0095):** `desktop/scripts/check-ratchets.mjs` reads
`ratchets.json` (default line cap 1,000, per-file caps, pins: zero
`@ts-nocheck`/suppression comments, zero explicit `any` annotations, 22 Rust
`#[allow(...)]`) and runs in the workspace CI job and as
`pnpm run check:ratchets`. `commands.rs` split into 18 domain submodules plus
`tests`; `config.rs` into `providers`/`projects`/`tests`; `conversations.rs`
into `compact`/`prompt`/`router`/`reply`/`group`/`tests`; the conversation
integration test into `.inc` parts; `local.rs` into `local/client.rs` and
`local/tests.rs`; `remote.rs` into `remote/connection.rs` and
`remote/wire.rs`; `App.tsx` extracted `AppSidebar`, `AppChatView`,
`AppTasksView`, `AppOverlays`, `appShell.ts`, and `appHelpers.tsx`. Each split
is a pure move with tests unchanged, and the caps are the post-split sizes.
