# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Repository Overview

CowBot is an open-source, local-first multi-agent collaboration platform in Rust: role-based agent crews, channel/conversation collaboration, user-chosen permission modes governing an approval-gated tool sandbox, an event-driven bus, a `cowbot` CLI, a Tauri v2 desktop app, and a self-hosted team server. One codebase runs in two forms — **local** (one person, SQLite in the app-data folder) and **self-hosted server** (a small team sharing a workspace over HTTPS).

Permission modes (Auto / Manual / Accept edits / Plan / Bypass permissions) are access control and the question of when confirmation is asked; the user chooses the mode per conversation or task. Worktrees are a protection and parallel-multitasking mechanism — an isolated checkout and branch — and are orthogonal to permission modes: a worktree never presets a mode, and a mode never forbids a worktree.

## Git Workflow (Trunk-Based Development)

- **NEVER push directly to `main`.** It is branch-protected: PR required, the `Workspace (fmt, clippy, test)` and `Desktop (frontend and Tauri backend)` checks required (branches up to date), force-push/deletion blocked.
- `main` — the trunk and the only long-lived branch; always releasable. A release is a `v<version>` tag cut from a reviewed commit.
- `feature/<name>` — short-lived, cut from `main`, merged back via `gh pr create --base main`, deleted after merge.
- **No `dev`, `release/*`, or `hotfix/*` branches** — `dev` was retired at 0.1.17 (ADR-0063).
- One coherent change per PR, small atomic commits, rebase/merge `main` in daily, fix a red trunk before starting anything new.
- **All repository artifacts — code, comments, docs, commit messages, branch names — must be English.** Conversation with the user may be Chinese.

## Development Commands

CI (`.github/workflows/ci.yml`) runs every command below with `--locked`; match it locally. The workspace job also runs `node desktop/scripts/check-ratchets.mjs` (source line caps and suppression pins, ADR-0095; also `pnpm run check:ratchets` from `desktop/`): CI fails when a tracked source file exceeds its cap in `ratchets.json` (1,000 lines by default), a TypeScript suppression or explicit `any` appears, or the Rust `#[allow(...)]` count changes.

### Workspace (Rust)

```bash
cargo build --workspace --locked
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo doc --workspace --no-deps --locked
```

Focused iterations:

```bash
cargo test -p cowbot-service
cargo test -p cowbot-store --test migrations
cargo test -p cowbot-bus -- test_bus_publish_and_receive --exact
```

Desktop gates are **not** covered by the workspace commands — `desktop/src-tauri` is a standalone Cargo project outside the root workspace:

```bash
cd desktop
pnpm install --frozen-lockfile
pnpm run build                                                    # tsc + vite
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --locked
```

### Generated desktop types (ADR-0040)

Tauri payload types are generated from `cowbot-core`, never hand-written. After changing a core type the desktop renders:

```bash
cd desktop
pnpm run generate:types      # cargo test -p cowbot-core --features bindings --lib + index generation
pnpm run check:types         # fails if desktop/src/generated is stale
```

Commit the regenerated `desktop/src/generated`. Opting a type in is one attribute: `#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]`. `TS_RS_EXPORT_DIR` and `TS_RS_LARGE_INT = "number"` are pinned in `.cargo/config.toml`.

### Running things

```bash
cargo run -p cowbot-cli -- --help
cargo run -p cowbot-cli -- init --db cowbot.db
cargo run -p cowbot-cli -- tools
cargo run -p cowbot-cli -- run --task "Plan a calculator" --dry-run --db cowbot.db
cargo run -p cowbot-cli -- channel create --name general --topic "General"
cargo run -p cowbot-cli -- message post --channel <id> --content "Starting the run" --wait
cargo run -p cowbot-cli -- export --output my-workspace.cowpkg --db cowbot.db

cargo build --release -p cowbot-server && ./target/release/cowbot-server

cd desktop && pnpm run tauri dev                                  # native window + Vite
cd desktop && pnpm run tauri build -- --no-sign                   # local bundles, no updater signature
```

The mock provider needs no credentials, so `--dry-run` works offline but still writes run history to SQLite. Desktop prerequisites are in `desktop/README.md`; a browser-only Vite preview has no native backend.

## Configuration & Runtime State

- **CLI database** resolution order: `--db`, then `COWBOT_DB`, then `db` in `cowbot.toml`, then `cowbot.db` in the working directory. `--config`/`COWBOT_CONFIG` point at another `cowbot.toml`; flags and env override the file. **API keys are never read from `cowbot.toml`** — they stay in environment variables (ADR-0020).
- **Desktop** keeps its state in `app_data_dir()/config.json` (model providers with plain-text API keys, onboarding flag, locale, database folder, workspace registry, device-local project registry) and databases at `app_data_dir()/cowbot.db` plus `app_data_dir()/workspaces/<uuid>.db`. A debug build uses `app_data_dir()/dev` and `COWBOT_DATA_DIR` overrides the directory, so `tauri dev` never migrates a release workspace. Environment variables do not configure the desktop.
- **Server** reads deployment env vars (see `docs/SERVER.md`): `COWBOT_SERVER_DATABASE`, `_ADDRESS`, `_OWNER_*`, `_WORKSPACE`, `_WORKSPACE_DIR`, session/login limits, and the all-or-nothing `COWBOT_SERVER_LLM_*` group. A value that does not parse exits rather than falling back. On an empty database it creates the owner and prints the generated password once.

### Migrations

`cowbot-store` embeds `crates/cowbot-store/migrations/*.sql` at compile time with `sqlx::migrate!`; sqlx records each file's SHA-384 and refuses to run when an applied file changed. Therefore:

- **Never edit an applied migration** — add the next numbered file (currently `0028`; next is `0029`).
- Migrations are forward-only; `.gitattributes` pins them to `text eol=lf` because CRLF checkouts produce different checksums (ADR-0025). Generated TypeScript is pinned the same way.
- `Store::migrate` runs a narrow compatibility check that repairs the LF/CRLF checksum variant only after verifying the live schema matches, and refuses a database from a newer build while naming both schema versions (ADR-0025, ADR-0051).

## Architecture

### Layering

Strictly layered — a crate may depend only on the layers below it:

```
cowbot-core        domain types, events, turn contract, token counters   (depends on nothing internal)
  ├─ cowbot-bus    broadcast EventBus + bounded history
  ├─ cowbot-tools  ToolRegistry, sandbox backend, static risk classifier
  ├─ cowbot-llm    provider protocols, streaming, tokenizers, model discovery
  ├─ cowbot-store  SQLite + sqlx migrations and repositories
  └─ cowbot-agent  runtime loop, TurnObserver, Crew
       └─ cowbot-service   application services (turns, routing, memory, approvals, scheduler, preview, snapshots)
            └─ cowbot-client  Client trait; LocalClient + RemoteClient (local depends on server only as a dev-dependency)
                 ├─ cowbot-cli     the `cowbot` binary
                 └─ cowbot-server  axum HTTP + WebSocket API, auth, workspace roles, integrations
cowbot-integrations  shared IM adapter layer (inbound ingest, outbound mirror, approvals, attachments)
  └─ cowbot-mattermost / cowbot-telegram / cowbot-slack / cowbot-feishu   platform adapters
desktop/src-tauri    standalone Cargo project; speaks only to cowbot-client
```

Changing a boundary means changing an ADR first — read `docs/ARCHITECTURE.md` and the relevant `docs/ADR/` record before restructuring.

### Crate responsibilities

- **`cowbot-core`** — `AgentProfile`, `Task`, `Channel`/`ChannelMessage` (a channel with `agent_id` is that agent's direct conversation; `kind` separates group channels, direct conversations, and user-created conversations), conversation sessions/settings/participants, append-only `ContextEntry` branches with peer authorship, compaction helpers, routing sources and modes, notes and memory entries with four scopes plus deterministic ranking/selection and credential redaction, task run groups and sources, worktree lifecycle types, `@mention` parsing, the `Tool` trait, the `Event`/`EventPayload` bus model, token-usage types with `TokenCounter` and a character-estimate fallback, read-only `PromptPlan` values, sealed `LlmPromptSnapshot` documents, the avatar and profile-field policy (`normalize_avatar`, `normalize_display_name`, `normalize_email` — the one place a `data:` URL is bounded, ADR-0068), the `/btw` `LlmCallKind::SideQuestion` (ADR-0039), the static slash-command catalogue (ADR-0038), and the turn contract — `TurnId`, `TurnEvent` (started, text/reasoning deltas, tool start/finish, approval required, done, error), `TurnControl`, `CancelSignal` — shared by chat, group, channel, and task turns (ADR-0041).
- **`cowbot-bus`** — Tokio-broadcast `EventBus` with subscriber handles and bounded in-memory history.
- **`cowbot-tools`** — `ToolRegistry`, `CodeExecutionTool`/`ReadFileTool`/`WriteFileTool`, the pluggable `SandboxBackend` implemented by `SubprocessSandbox`, and `StaticRiskClassifier`.
- **`cowbot-llm`** — `LlmProvider` with OpenAI Chat Completions, Anthropic Messages, OpenAI Responses, and `MockLlmProvider`. `chat_stream` emits normalized text/reasoning/tool-call/usage chunks with cooperative cancellation over a shared SSE decoder; a default adapter keeps non-streaming providers working. Model-to-tokenizer map counts `o200k_base`/`cl100k_base` exactly and falls back to the character estimator elsewhere. `list_models` returns `DiscoveredModel` (id plus any advertised context window / output limit, `None` when the endpoint is silent).
- **`cowbot-store`** — SQLite repositories for identity, collaboration, agents/templates, tasks/assignments/runs/tool calls/LLM calls/approvals, worktrees, conversation settings and context, notes and memory (FTS5 trigram index maintained by triggers, LIKE fallback, recall stats), and prompt snapshots. Notable invariants: each run persists the executing agent profile snapshot; `upsert_agent` never reassigns `workspace_id` (a mismatched agent id writes nothing and returns `false`); snapshot rows cascade with their LLM call and are hash-verified on read; the last workspace Owner is protected by a store-level owner count (ADR-0044).
- **`cowbot-agent`** — the loop (LLM call → tool calls → observations) with optional `ToolGate`, `LlmUsageRecorder`, and `ConversationRecorder`, `execute_messages` for caller-assembled requests, streaming via `TurnObserver`, a partial draft that survives stops and failures, sequential `Crew`, and `StandardRoles` (Planner, Coder, Reviewer).
- **`cowbot-service`** — the application layer: bootstrap, channel/message operations (persist first, then publish), channel and conversation management, channel mention turns, conversation sessions with independent branches, group routing (mention/router/rotation/default) with peer mirroring and post-routing capacity skips, memory recall and injection incl. the scoped `remember` tool, the assignment runtime and scheduler (wake/re-entry, cross-root concurrency, budgets, stall guard, restart reconciliation), the worktree service, the approval service (risk policy, allow/ask/deny rules, session decisions, Bypass Critical tri-state), the crew runner, and the shared `TurnRunner` every turn goes through (opens the turn, publishes lifecycle events, stores the reply **before** the terminal event, keeps a stopped turn's partial text; `cancel_turn` is idempotent). `PreviewService` builds read-only `PromptPlan`s and never writes; `PromptSnapshotService` seals/verifies/sweeps snapshots.
- **`cowbot-client`** — the transport-neutral `Client` trait plus `LocalClient` (opens SQLite, bootstraps the workspace, reconciles startup state) and `RemoteClient` (HTTP + WebSocket, same trait, ADR-0045/0053). Members that need the local machine — worktrees, in-process crew execution, process-local session decisions — report server mode plainly; stopping a turn does not, because a server-run turn is stopped through the API (ADR-0067). The membership surface is on the trait: list members, change a role, remove someone, list/mint/revoke an invitation, and accept one. A local workspace answers `list_members` with its one real member and refuses the rest, because it has no server to invite into. `RemoteClient::redeem` is the pair's other door: it takes an invitation and creates the account behind it (ADR-0066), and it and `sign_in` read the same response into a client. `ClientSession` carries `role` and `grantable_roles`. Both constructors read `/health` and refuse a mismatched API version by naming both numbers; plain reads retry connection failures, timeouts, `5xx`, and `429` up to three times, writes are sent once (ADR-0054). Never let store or service types leak across this boundary.
- **`cowbot-package`** — `.cowpkg` ZIP with a manifest and per-file SHA-256; export redacts credentials, import always creates a new workspace and re-keys. Integrations are deliberately excluded — a bot token and dedupe history are deployment state (ADR-0056).
- **`cowbot-integrations`** — the shared adapter layer (ADR-0056). `Integration` carries only `run` + `deliver`; a `Registry` holds one factory per kind. The money-losing rules live here and are tested against a fake adapter: claim the platform event id before posting (retries are no-ops, failed posts release the claim), drop any message from a bot (two bots mentioning each other loop forever), resolve authors to `bridge:{platform}:{integration}:{external}` principals that have no password hash, and rewrite a mention of the bound bot as `@AgentName`. `outbound` mirrors only `Sender::Agent` and chunks on paragraph/line/sentence boundaries, by characters or (through `ChunkLimit::Units`) by UTF-16 units. `supervisor` runs inbound and outbound on separate tasks. `approvals` posts a card and calls `ApprovalService::decide`, gated by `may_decide` — only the requesting account or a workspace admin, because every role can write and the card sits in a shared room (ADR-0060). `attachments` stores a file below the tool root (20 MB cap, named from the platform id, fetched only after the dedupe claim); models cannot be sent images in this build. Four additive tables (`0021`); configuration is reachable only through `Store::integration_config` and never returned by the API.
- **Platform adapters** — each one exists to absorb a platform's specific traps; keep those properties intact when editing:
  - **`cowbot-mattermost`** (WebSocket, ADR-0057): token is sent in-band as the first frame and readiness is a `status` event, not the handshake; `wss://` is refused because the socket URL is derived from `base_url`; only a mention of the bot starts a turn; post size and identity are discovered at startup.
  - **`cowbot-telegram`** (Bot API, ADR-0058): entity `offset`/`length` are **UTF-16 code units** — `slice_utf16` returns `None` inside a surrogate pair rather than panicking. `409`/`401` are terminal and name the fix; `429` waits exactly `retry_after`. Markdown → HTML escapes first, falls back to plain text. Reports `ChunkLimit::Units(4_096)`.
  - **`cowbot-slack`** (Socket Mode, ADR-0059): `apps.connections.open` once **per dial** (single-use, 30 s); acknowledge every envelope by `envelope_id` **before** handling (3 s window). A message with a `subtype` is not a message — otherwise every edit stores a second turn. Dedupe key is `channel:ts`, since `ts` is unique only within a channel. `api.rs` refuses `url_private` hosts that are not `slack.com` before attaching the token.
  - **`cowbot-feishu`** (long connection, ADR-0061): hand-written protobuf codec in `frame.rs`; answer every data frame with `200` even on handler failure (a redelivery is worse). Dedupe on the **message id**, not `header.event_id`; `content` is JSON inside JSON; `@_user_N` names live only in `mentions[]`, with `@_all` handled first. Every business failure is HTTP 200 with a non-zero `code`.
  - Every adapter dials out by default, so deployments need no public URL; `accepts_webhook`/`webhook` add the other transport via `crates/cowbot-server/src/webhooks.rs` (`POST /api/v1/integrations/{id}/webhook`, raw body verified before parsing, ADR-0062). To add a platform: implement `Integration` in a new crate, register it in `crate::adapters::registry()` in `cowbot-server`, and cover the dedupe/addressing rules in `cowbot-integrations/tests/pipeline.rs` style tests.
- **`cowbot-cli`** — the `cowbot` binary (`init`, `run`, `tools`, `export`, `import`, `channel`, `message` incl. `--wait`, `memory`); `run` supports `--db`, `--dry-run`, `--channel`, `--concurrency`, `--approval`. Settings resolution and key handling follow ADR-0020.
- **`cowbot-server`** — axum HTTP + WebSocket (ADR-0043). Auth: Argon2id, ≥10-char passwords, sign-in spends equal work on unknown emails and returns the same error, 256-bit bearer tokens stored as SHA-256 with two-week expiry, password change drops every session, failed sign-ins limited per `X-Forwarded-For` (10 per 15 min). `POST /api/v1/invites/redeem` is the one other public write route: the invitation is the credential, so it creates the account and issues the session, and it counts failures against the same per-source bucket as sign-in because it hashes a password too (ADR-0066). `AuthenticatedUser` is a `FromRequestParts` extractor. Every error is one `{code, message}` JSON body; storage errors are logged in detail and reported generically. Workspace routes resolve the caller's role first (`require_member` returns `404` rather than `403` for non-members, so existence cannot be probed) and `Role` in `cowbot-core` carries the policy (`can_manage`, `can_grant`, `can_invite`, `can_administer`, `can_write`), with `grantable` sent to clients as `grantable_roles`. `GET /api/v1/workspaces/{id}/stream` filters the process-wide bus to the workspace and sends `{"type":"Resync"}` on lag. A turn is placed by the id the socket admitted at `TurnStarted` and forgotten on its terminal event, so a turn's deltas and the event that closes its bubble both reach the client — a turn event carries the turn id and nothing else, so without that memory a server-run turn leaves a spinner on screen forever. When `COWBOT_SERVER_LLM_*` is set, `TurnExecutor` answers channel turns itself, holding one `ChannelAgentService` per workspace (it owns the open-turn registry and compaction branch locks); its host tools (`execute_code`, `read_file`, `write_file`) are registered only in the self-hosted profile (ADR-0078) — and it derives context windows from `COWBOT_SERVER_LLM_CONTEXT_WINDOW`/`_MAX_OUTPUT_TOKENS` (ADR-0055). `POST /api/v1/workspaces/{id}/turns/{turn_id}/cancel` stops one: the id from the stream is the whole address, the answer is `{stopped}`, and `false` means there was nothing to stop rather than an error (ADR-0067). Operations guide: `docs/SERVER.md`; deployment: `deploy/` (multi-stage Dockerfile, Compose with Caddy terminating TLS).

### Cross-cutting rules

- **The frontend never touches SQLite or `cowbot-service`.** All desktop access goes through Tauri commands wrapping `Client`; API keys never cross back to the frontend.
- **The server never learns adapters by name** — it asks the registry.
- **Tests must be deterministic**: no live APIs, no secrets. Fakes live beside the shared layer (e.g. the fake adapter in `cowbot-integrations`).
- **A new capability lands with an ADR** (`docs/ADR/0097-...` is next, 0001–0096 exist) and updates `docs/ARCHITECTURE.md`, `docs/ROADMAP.md`, and `docs/LIMITATIONS.md` where affected.

## Desktop App

`desktop/` is React 19 + TypeScript + Vite on pnpm; `desktop/src-tauri/` is the standalone Tauri v2 backend. Both hooks live in the shell: it chooses the backend at startup — `LocalClient` on the active SQLite database, or `RemoteClient` resumed from a saved server session when the device is in server mode (`BackendMode::Server`, configured from **Settings → Server**: `connect_server`, `switch_server_workspace`, `disconnect_server`) — and gates startup on a schema-version comparison: an older database is backed up and upgraded at launch without asking, and the in-app screen is kept for the states that are real decisions — a newer database, an unreadable one, an unreachable server (ADR-0051, ADR-0053, ADR-0082). Worktrees are reconciled locally before the backend is chosen.

The UI is conversation-first: a searchable sidebar merging agent direct chats and group channels with pinned-first ordering and live background task cards; a bubble timeline with streaming, reasoning, tool chips, a stop button, and a floating composer; a right-side inspector (Task, Context, Approvals, Background) that keeps detail beside the chat; context meters with a colored stacked bar and a compaction popover; group routing controls and per-participant context tabs; slash commands and `/btw` side questions; Markdown plus sandboxed HTML artifacts; Settings for model providers (vendor-first catalogue, three protocols, model discovery, multiple models per provider), team/templates, memory, approvals and permission rules, audit and recorded prompts, usage totals with a device-derived cost, projects, workspace transfer, server, and About/updates. The interface ships 13 locales (en, zh-CN, zh-TW, fr, de, hi, id, it, ja, ko, pt-BR, es-ES, es-419) through typed catalogues; `ui_locale` is device-local. The shell is resident by default — the window's × hides to a tray icon, and `close_to_tray` in `config.json` (Settings → General) restores close-means-quit.

`desktop/src-tauri` keeps providers, onboarding, update, locale, database folder, workspace registry, project registry, and the open-profile windows in `config.json`; exposes Tauri commands for the whole `Client` surface (session, channels, conversations, context previews, prompt snapshots, memory, projects, worktrees, models, onboarding, app, workspace, profile windows, server, members and invitations); forwards client events on `cowbot-event` and group replies on `cowbot-channel-reply`, both to the window they belong to. Tauri state is app-global, so `src/sessions.rs` holds a `Sessions` registry mapping a window label to that window's runtime: commands take a `Session` `CommandArg` that resolves the invoking window's client, tools, model, and running sets, or refuses a window that has not opened a profile. A device switch, `open_profiles_in_windows`, opens another local profile in its own window — a copy of the main window's `WindowConfig`, labelled `profile-*` (also the capability's window pattern), with its runtime installed before the window exists — and focuses the window that already has that database instead of opening it twice; off, every switch still restarts, and opening or closing one window never interrupts another's runs (ADR-0089). `src/shell.rs` keeps it resident: the main window's close is intercepted and hides it to a tray icon, a profile window closes for real once its own work is done, and the tray's Quit refuses while any window has a run or reply in flight (ADR-0064). `src/notify.rs` subscribes each window's client and shows a system notification for a settled task run or a waiting approval, but only while that window is hidden or minimised and the device switch is on, and a click reveals the window it came from; its copy is English because the shell has no locale (ADR-0065). Settings → Server holds membership twice over, because the two audiences are different: a disconnected device offers **Join with an invitation**, which calls `redeem_invite` and creates the account, while a connected one offers **Join another workspace** and the member and invitation panels (`ServerMembers.tsx`, driven by `ClientSession.grantable_roles`). The sidebar footer is the identity control, and it carries one control rather than two: the account row shows the user's name with the current profile under it, and the account menu pairs **Switch profile** with that name and opens `ProfileSwitcher.tsx`, a modal listing every profile this device can open — local databases in local mode, the account's workspaces in server mode, never both — that restarts into the chosen one — or opens it in its own window when the device allows several profiles at once, focusing the window that already has it (ADR-0089) — and keeps **Manage profiles** reachable with a single profile (ADR-0084). A profile is the independently switchable local environment (its own name, picture, conversations, agents, tasks, and memory, one database each); a server workspace keeps that word and is never called a profile. The same menu opens a profile dialog for name, email, and a picture. `AvatarPicker.tsx` reads a chosen file, centre-crops it to 128×128 on a canvas, and encodes JPEG, so the shell and the server never decode an image; `Avatar.tsx` renders that `data:` URL wherever a name renders, falling back to the name-derived colour and initials (ADR-0068). Release builds come from `.github/workflows/release.yml` on `v*` tags (unsigned NSIS/MSI, universal DMG, deb/AppImage) with `TAURI_SIGNING_PRIVATE_KEY`-signed updater artifacts and a `latest.json` manifest (ADR-0018); tags must match `desktop/src-tauri/tauri.conf.json`.

## Website

The landing page, pricing and legal pages, and the web consoles live in the private
`BerryUIKI/cowbot-web` repository and are served from our own edge at `https://cowbot.top/`. This
repository publishes no site and does not use GitHub Pages; `docs/assets/` still holds the diagrams
the site copies into its build.

## Current Status

Phase 1 (local MVP) is complete and Phase 2 milestones 2.1–2.5 are implemented. Version 0.1.24 is the current release. The server now hosts the collaboration API plus conversation, memory, prompt-snapshot, template, and package surfaces, and the desktop can connect to a server from Settings → Server, where it also manages members and invitations and can join through an invitation with no account yet. The **hosted deployment profile** adds open registration, per-account credits, and redeem codes, and the desktop shows the wallet and redeems codes there (ADR-0077). The **official API** is a separate product from that server: Settings → Models leads with a card that signs in with a `cowbot.top` account, after which the desktop creates and keeps a key for that device; below it the account's own wallet shows balance, holds, and ledger and redeems codes, and two smaller links offer a key the user made on the site or another vendor's API (ADR-0079). Keep the docs in sync as each milestone lands.

Scheduled automations (P4.1, ADR-0090) are implemented: `cowbot-core::automation` (schedule grammar, records), migration `0024_automations.sql`, `AutomationService`/`AutomationEngine` in `cowbot-service`, server routes in `cowbot-server/src/automations_api.rs`, the `cowbot automation` CLI group, and Settings → Automations in the desktop. Automations run on the assignment tree (`TaskSource::Automation`, `AssignmentOrigin::Routine`); a precheck shell command gates scheduled attempts; run history records `ran`/`failed`/`skipped_precheck`/`skipped_budget`/`skipped_missed`. A server ticks when `COWBOT_SERVER_LLM_*` is set; a desktop local window ticks while open. Automations are not yet in `.cowpkg`.

Worktree environment preparation (P4.3, ADR-0092) is implemented: migration `0026_worktree_environment_preparation.sql` adds `status_comment`, `setup_script`, and `archive_script` to `task_worktrees` and `worktree_enabled`, `worktree_project_id`, and `worktree_task_id` to `conversation_settings`; `cowbot-core::worktree` parses `cowbot.yaml` (`worktree.shared_dirs`, `setup`, `archive`, timeouts) and `.worktreeinclude`; `WorktreeService::prepare` clones/copies/symlinks shared dirs, copies included ignored files, appends nested paths to the checkout's `.git/info/exclude`, and runs setup (a failure removes the fresh checkout and leaves the record `Requested` with the failed run recorded); `discard` runs the archive script first; `set_status_comment` publishes `WorktreeUpdated`. Conversations can enable a worktree (`create_group_in_worktree`, `NewConversation.worktree_project_id`, `update_conversation_settings`, `enable_for_conversation`, or the profile-granted `enable_worktree` tool), the first turn prepares a shared checkout owned by a hidden `TaskSource::ConversationWorktree` task, roots the host tools there, and adds a checkout note to the platform context; `worktree_status` (ReadOnly) is offered while a record exists. The desktop exposes per-project worktree settings in Settings → Projects, worktree selection on new conversations and in the Context panel, the status comment editor on Task detail and background cards, and `set_task_worktree_status_comment` / `update_project_worktree_config`; the server forwards the conversation fields and keeps worktree operations local-only. Worktree setup and enabling never change permission modes.

Session lifecycle and status UI (P4.4, ADR-0093) is implemented: `cowbot-core::session_status` derives one status per session (`working`, `needs_you`, `done`, `blocked`, `idle`) from existing turn, assignment, approval, and message rows with shared event helpers; device-local read markers and per-session/per-workspace mutes live in `session-state.json` beside `config.json` (no migration; next remains `0027`) through Tauri commands (`get_session_status`, `list_session_statuses`, `mark_session_read`, `mark_session_unread`, `set_session_muted`, `get_workspace_muted`, `set_workspace_muted`). The notifier forwards partial `cowbot-session-status` events, skips muted sessions/tasks, adds agent channel replies, and honors `notifications_sound` (`default`/`silent`/`ping`/`pop`/`chime`); the desktop adds sidebar/header/inspector status glyphs (only `needs_you` tinted), an unread bell with mark-unread, mute actions, a Session board view, and Settings → General sound and workspace-mute controls across all 13 locales.
External bot import (P4.5, ADR-0094) is implemented: `cowbot-core::external_bot` classifies paths (key, login, session, database, config, and history files are never opened), parses persona, memory notes, skills, schedules, and abilities (credential names only, never values), drops secret-looking lines from imported text, and computes source and imported fingerprints; `ExternalBotService` in `cowbot-service` scans a folder read-only (bounded, sorted, no symlink or vendor dirs), builds a plan grouped **Comes over** / **Changes** / **Stays behind** with a reconnect list, and on confirm writes the agent, memory entries (`MemorySource::Imported`), and paused automations (`enabled: false`, `Ask` approval) and records the manifest in migration `0027_external_bot_imports.sql` so a re-run offers Update that adds only new or changed items and keeps user edits. It is local-only: `LocalClient::preview_external_bot`/`apply_external_bot`, Tauri commands of the same names, `cowbot import-bot --folder <dir> [--apply]`, and Settings → Team (`ExternalBotImport.tsx`) in all 13 locales.

Source ratchets and the split refactor (P4.6, ADR-0095) are implemented: `ratchets.json` pins per-file line caps (1,000 default) and counts (zero TypeScript suppressions and explicit `any` annotations, 22 Rust `#[allow(...)]`), checked by `desktop/scripts/check-ratchets.mjs` in the workspace CI job and `pnpm run check:ratchets`. The hot files were split as pure moves: Tauri `commands.rs` into 18 domain submodules plus `tests`; Tauri `config.rs` into `providers`/`projects`/`tests`; `conversations.rs` into `compact`/`prompt`/`router`/`reply`/`group`/`tests`; `tests/conversations.rs` into `.inc` parts; `cowbot-client` `local.rs` into `local/client.rs`/`local/tests.rs` and `remote.rs` into `remote/connection.rs`/`remote/wire.rs`; `App.tsx` into `AppSidebar`, `AppChatView`, `AppTasksView`, `AppOverlays`, `appShell.ts`, and `appHelpers.tsx`. The next migration is `0028`.

Bug fixes #367–#378 (ADR-0096) are implemented: automation claims are conditional and isolated per row, `MIN_MISSED_RUN_GRACE_MINUTES` is 1, interrupted runs are reconciled at desktop and server startup, profile opens share an async mutex and the local ticker checks its window label, and quit/restart guards span every window and detached automation work. Migration `0028_automation_delivery.sql` adds `automation_runs.delivery_error`; a failed post-run channel delivery keeps `outcome = ran`, shows a warning with a retry button, and `retry_automation_delivery` re-posts the stored task output without re-running the agent (`POST .../automations/{id}/runs/{run_id}/retry` on the server, Tauri command of the same name). `test_automation_precheck` (`POST .../automations/precheck`) runs one precheck command in the profile folder and reports the shell (`cmd /C` on Windows, `sh -c` elsewhere), exit code, and output; `PrecheckOutcome` is a generated desktop type. Settings → Automations polls an expanded running history every 1.5 s, links rows to their task, distinguishes assignee loading / empty / failed states (`automationForm.ts`, `AutomationRunHistory.tsx`), and `Modal` traps/restores focus and marks the background inert while `SelectMenu` scrolls and announces the active option (`aria-activedescendant`). `replace_package_file` (`commands/package_file.rs`) keeps a recoverable backup when an export replacement rename fails. The next migration is `0029`.

Connector authorization and attribution (P4.2, ADR-0091) are implemented: migration `0025_connector_authorization_attribution.sql` adds per-binding `integration_askers` and `tasks.asked_by`; `inbound::ingest` checks the binding's asker list (the workspace owner plus listed members) before provisioning, downloading attachments, or posting, and an outside sender releases the claim, writes an `integration.ask_refused` audit row, and receives the shared private refusal note (`Integration::deliver_private`, with a conversation fallback on every adapter). Non-owner bridge senders record `asked by <name> via <Connector>` on channel/conversation tasks, connector-event automation tasks, approval audit targets, and IM approval cards; IM approval cards and decisions require the requester to be on the binding's asker list. `ConnectorEvent` and the platform prompt carry the bridge external-content rules (also in `remember` and memory extraction). Server routes `GET/PUT .../bindings/{external}/askers` and `POST/DELETE .../askers/{member_id}` are mirrored through `cowbot-client`, Tauri commands, `IntegrationSettings.tsx`, and the new read-only Settings → Security page.

**Known gaps** (do not assume these exist):

- Multi-user concurrency defence when two people edit the same agent or rule; server-side rate limiting for shared deployments; a per-workspace token budget and a per-workspace model provider table (the server reads one provider from the environment).
- The hosted profile's credits have no payment provider (redeem codes only), no external identity (GitHub/Google), and no per-workspace wallet; settlement uses usage reported for each reply invocation (ADR-0077).
- The official API's card signs in, adopts a key the user made on `cowbot.top`, and signs out; a signed-in device also shows the account's balance, holds, ledger, and redeem codes in Settings → Models, and an empty balance is named there and on a failed turn. The official model list does not carry context windows until the gateway adds them, so those models are counted with the estimator, and no top-up happens in the app — money is added on `cowbot.top` (ADR-0079).
- Streaming or stopping a turn that runs in another device's desktop process (a server-run turn does both).
- Membership has no live event: the member list is a snapshot on open plus a Refresh button. Nothing sends invitation mail, so a code travels however the inviter chose to send it. The app manages the roster of the workspace it has open but cannot create a workspace (ADR-0066).
- Automations are excluded from `.cowpkg` export/import and have no per-automation quota.
- Hierarchical orchestration beyond ADR-0086's delegation: no DAG process types, no decision gates, no agent-to-agent mailbox. Delegation itself is implemented (a `delegate` tool parks its parent, `ask_requester` parks on `needs_input`); the remaining ADR-0006 items are `consult`/`notify` edge cases, outward-action reconciliation, and the full OpenMausBot rule set.
- Project-scoped knowledge bases and embeddings; isolated sandbox backends (Docker/WASM); memory-aware routing; expiry/retention automation; per-agent group extraction.
- Consolidated group-plan approval and turn grouping in the background panel; merging a task worktree branch back or opening a PR from the app.
- Prompt-cache optimisation for Anthropic and Responses (M5); linking audit events and tool calls to the LLM call and snapshot that produced them.
- Desktop notifications are English-only and cover a settled task run, a waiting approval, and an agent channel reply (with a device-local sound choice and per-session/workspace mute, ADR-0093); a launch-at-login switch and a tray status badge do not exist, because a hidden webview's timers are throttled (ADR-0064, ADR-0065). Session read markers and mutes are device-local (`session-state.json`) and there is no cross-device unread count.
- Profiles in windows cover local profiles only: the device still has one backend mode and one saved server session, so no second server window, and the window switch is a device preference rather than a per-profile one. One window per profile, one process for all of them (ADR-0089).

## Documentation Map

- `docs/PRD.md`, `docs/ARCHITECTURE.md`, `docs/ROADMAP.md`, `docs/USER_GUIDE.md`, `docs/DEVELOPMENT.md`, `docs/LIMITATIONS.md`, `docs/PROVIDER_CAPABILITIES.md`, `docs/SERVER.md`, `docs/COLLABORATION.md`, `SECURITY.md`
- `docs/ADR/` — 0001–0095, indexed in `docs/ADR/README.md`; `TEMPLATE.md` for new records. **Read the relevant ADR before changing an established boundary.**
- `docs/plans/` — M1 usage accounting, M2 conversations and context, M3 group conversations and routing, M4 agent memory and shared notes, M6 projects and product structure, plus the IM integration and server-turn plans
- `docs/TEMPLATE_FORMAT.md`, `docs/PACKAGE_FORMAT.md`, `docs/REFERENCES.md`, `docs/releases/`
