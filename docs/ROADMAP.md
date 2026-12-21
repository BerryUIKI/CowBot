# CowBot Roadmap

> **Status**: Draft v0.1
> **Date**: 2026-11-03
> **Related**: `docs/PRD.md`, `docs/ARCHITECTURE.md`, `docs/ADR/`

This roadmap sequences the work from the current foundation to a self-hosted, channel-native multi-agent platform. It follows the agreed order: **local/offline first, self-hosted team mode second, ecosystem extensions third.**

---

## 1. Principles

1. **Local/offline first**: the desktop app must be fully usable without a server before multi-user server work begins.
2. **Multi-user-ready from day one**: the data model and APIs include users, workspaces, memberships, and roles even in local mode.
3. **Small, shippable increments**: each milestone produces a testable, demonstrable outcome.
4. **Documentation travels with code**: every milestone updates the relevant docs and records decisions as ADRs.
5. **Quality gates are non-negotiable**: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and workspace tests must pass.
6. **English-only artifacts**: code, comments, docs, commit messages, and branch names are English; conversation may be Chinese.

---

## 2. Phase Overview

| Phase | Theme | Primary Outcome |
| --- | --- | --- |
| **Phase 0** | Foundation | Workspace, core crates, product/architecture docs, initial ADRs |
| **Phase 1** | Local/Offline MVP | Installable desktop app with channels, agents, tasks, approvals, sandbox, and SQLite |
| **Phase 2** | Self-Hosted Team Mode | Multi-user server, shared workspaces, remote desktop client, Docker deployment |
| **Phase 3** | Extensibility and Ecosystem | Docker sandbox, knowledge bases, integrations, plugins/MCP, marketplace, enterprise features |
| **Phase 4** | Orca-derived Patterns | Scheduled automations, connector authorization, worktree environment preparation, session status UI, external bot import, source ratchets |

No calendar dates are committed; a phase ships when its exit criteria are met. Phase 0 and Phase 1 are complete. Phase 2 is in progress: milestones 2.1–2.5 are implemented, and the open items are tracked in the section below. Phase 4 (section 6.3) is in progress: milestones 4.1–4.5 are implemented; 4.6 is planned.

---

## 3. Phase 0 — Foundation (Completed)

**Goal**: establish the repository, crate boundaries, and shared product/architecture understanding.

Delivered:

- Cargo workspace with `cowbot-core`, `cowbot-bus`, `cowbot-tools`, `cowbot-llm`, `cowbot-agent`, and `cowbot-cli`.
- Sequential agent crew with a tool-calling loop and a working subprocess code sandbox.
- OpenAI-compatible and mock LLM providers.
- `cowbot` CLI with `run` and `tools` commands.
- PRD, functional/system architecture, and ADRs 0001–0005.
- Passing tests, clippy, and formatting checks.

---

## 4. Phase 1 — Local/Offline MVP (Desktop)

**Goal**: a single user can install CowBot Desktop, create a workspace, assemble an agent team from templates, run a sequential task in a channel, approve risky tool calls, inspect deliverables, and export/import the workspace — all without a server.

### 4.1 Milestones

| ID | Milestone | Key Deliverables | Depends On |
| --- | --- | --- | --- |
| 1.1 | Persistence foundation (`cowbot-store`) | SQLite schema and migrations; repositories for users, workspaces, channels, messages, agents, templates, tasks, runs, tool calls, approvals, audit; WAL and transactional writes; store tests | Phase 0 |
| 1.2 | Local identity and workspace | Local owner bootstrap; default workspace; channel/thread/message persistence; event bus wired to storage | 1.1 |
| 1.3 | Agent templates and configuration | Template JSON schema; built-in templates compiled in; template CRUD and validation; `.cowtemplate` import/export | 1.1 |
| 1.4 | Task orchestration | Assignment runtime (root/parent/depth tree, lifecycle, event log, budgets, stall guard, restart reconciliation); sequential crew on assignments; context chaining; cancellation and failure handling | 1.2, 1.3 |
| 1.5 | Tools, sandbox, and approvals | Static risk classifier; Ask/SafeAuto/PlanOnly/Trusted modes; approval cards and audit records; code/file tools with limits | 1.2, 1.4 |
| 1.6 | Desktop shell and UI | Tauri shell; React + TypeScript UI for channels, tasks, agents, approvals, templates, and settings; local `cowbot-client` | 1.2–1.5 |
| 1.7 | Packaging and data exchange | Windows/macOS/Linux builds; `.cowpkg` workspace export/import; first-run onboarding; user documentation | 1.6 |

> **Progress**: milestones 1.1–1.5 are implemented — `cowbot-store` provides embedded SQLite migrations and repositories, `cowbot-service` provides idempotent local bootstrap, channel/message persistence wired to the event bus, the assignment runtime with event-sourced lifecycle/restart reconciliation, the assignment scheduler with wake/re-entry and cross-root concurrency (ADR-0019), the static risk classifier with approval gates and audit records, and validated built-in templates with `.cowtemplate` import/export.
>
> **Profiles in windows (0.1.25, [ADR-0089](ADR/0089-one-runtime-per-window.md))**: issue #327. **Open profiles in windows** (Settings → Workspace, off by default) makes choosing another local profile — from the profile picker's own **Open in a window** or from the profile list — open it in its own window instead of restarting, and a profile with a window already open is focused. Each window runs its own client, tools, model, running sets, and event subscription through the `Sessions` registry in `desktop/src-tauri/src/sessions.rs`; `config.json` and the tray stay device-wide, a provider change reaches every window, and notifications name the window they belong to. A profile window closes for real once its own work is done, refuses while its own run is in flight, and a launch restores the profile windows that were open. Off, every switch restarts exactly as before.
>
> **Delegation (0.1.25)**: ADR-0086's decision is built. An agent whose profile allows delegation gets a `delegate` tool bound to its own assignment; the child inherits the channel, run group, and approval level, the parent parks on `waiting`, and `wake_parent` re-enters it with the children's outputs. An `ask_requester` tool parks on `needs_input` with its question in the event detail, and the desktop's task detail answers it through `Client::answer_question`, which resumes the assignment with the answer in its prompt. Completion receipts are bound to one attempt. Delegated work is `TaskSource::Delegated` and stays visible with the user's own tasks. The depth limit, per-root budgets, and the ancestor rail are the bounds; there is still no mailbox, no decision gate, and no DAG process type — ADR-0086 records why those stay deferred. The remaining ADR-0006 items are `consult`/`notify` edge cases, outward-action reconciliation, and the provider capability matrix.
>
> **1.6 progress**: the Tauri v2 shell and React frontend live in `desktop/`. The desktop now covers local session bootstrap, channel and message operations, live events, task creation/list/detail with assignment and run history, pending approval decisions, desktop-initiated crew execution of a submitted task, and a sectioned settings page in the sidebar footer for agents, templates, and model providers. Providers record their protocol — OpenAI Chat Completions, Anthropic Messages, or OpenAI Responses — in a local `config.json`; they are configured through a vendor-first catalogue, the protocol is a dropdown in the form, the app can fetch the endpoint's model list, and one provider can hold several models (ADR-0012, ADR-0016, ADR-0021). Providers can be added, edited, tested, and switched without restarting. The shell is conversation-first: the sidebar lists agent conversations with last-message previews, group channels sit below them, and each agent has a direct conversation that needs no mention (ADR-0024). Channels and conversations can be pinned, and group channels renamed or deleted, from a right-click menu; names are unique per workspace (ADR-0026). Messages and task deliverables render Markdown and sanitized inline HTML, and fenced `html` blocks open as sandboxed HTML artifacts (ADR-0027). The built-in Main Assistant (`main`) ships with desktop workspace tools for creating channels, instantiating teams, and queuing tasks, and agents can be edited (name, role, tools) from Settings or a conversation (ADR-0028).
>
> **1.7 progress**: `cowbot-package` implements the `.cowpkg` format from ADR-0004 — a verified ZIP container with a manifest, per-file SHA-256 checksums, and import that always creates a fresh workspace. `cowbot export` and `cowbot import` expose it from the CLI. The desktop now has first-run onboarding: a three-step guide covers the local workspace, model providers, and starter agents, can be skipped, and completes offline (ADR-0013). A release workflow builds unsigned Windows (NSIS/MSI), macOS (universal DMG), and Linux (deb/AppImage) installers on `v*` tags and manual runs, and creates draft GitHub Releases for review (ADR-0014). Tag builds sign updater artifacts and publish a `latest.json` manifest; the desktop checks it at launch and installs updates from Settings → About (ADR-0018). The desktop can create a new workspace, export the active workspace as a `.cowpkg` package, import a package into a new workspace database, and switch between local workspaces (ADR-0017). The [user guide](USER_GUIDE.md) covers installation, model setup, workspaces, tasks, approvals, updates, and troubleshooting.
>
> **Channel mentions (0.1.4)**: a channel message that mentions an agent by name (or `@team`) becomes a task in that channel, runs through the assignment scheduler with the channel's approval policy, and posts the answer back as a message from that agent; unknown mentions and failures produce a system notice. A scoped scheduler keeps background turns from claiming each other's assignments (ADR-0022, ADR-0023). `cowbot message post --wait` drives the same path from the CLI.
>
> **Usage accounting and conversations (M1–M2)**: every completion records normalized token usage per call, including DeepSeek cache hit/miss fields, and the desktop stores optional per-model context-window metadata (ADR-0029). User-created single-agent conversations sit above agent contacts in the sidebar and keep an independent append-only context branch per participant; the model request is a real system/user/assistant/tool message list rather than a rendered transcript. A header context ring and popover report percent used/left against the usable window, per-category tokens, last-turn and conversation cache hit rate, and offer manual compaction plus optional automatic compaction (off by default at 80%). At 100% sending is blocked with compact, clear-context, and new-conversation actions. Display history is never deleted by context operations, and workspace packages round-trip conversation data (ADR-0030).
>
> **Group conversations and routing (M3)**: user-created conversations hold two to eight ordered participants and route explicit mentions against that roster. Unaddressed messages go to an opt-in model router or a persisted default responder. Each participant keeps an independent context branch with its own meter tab, peers' replies appear as authored history, and replies post as independent tasks settle. Turn rows persist the routing audit, workspace packages round-trip the new fields, and group channels keep their mention-only behavior (ADR-0032).
>
> **Agent memory and shared notes (M4)**: a workspace system prompt, a system prompt per conversation, and memory entries scoped to the workspace, an agent, a conversation, or one agent in one conversation. Recall is deterministic and budgeted over an FTS5 trigram index with a LIKE fallback for short queries; pinned entries come first, the memory block is labeled reference data, and recall failures never block a turn. Capture is explicit through Settings → Memory, a per-conversation system prompt editor, a "Remember this message" action, and an approval-gated `remember` tool; opt-in extraction stores at most three reviewed `pending` candidates per settled conversation turn and records one `memory_extract` call. Task executions recall for their assignee and task channel. Packages round-trip notes, entries, and settings with redaction on write and export. The context popover now shows a colored stacked bar with a labeled legend, the remaining tokens until auto-compaction, and the memory estimate (ADR-0033).
>
> **Worktrees and background cards (0.1.7)**: Settings → Projects registers local git repositories on this machine. A new task can opt into a per-task worktree on `cowbot/<slug>` under `<repo>/.cowbot/worktrees`; the run's file, code, and command tools are rooted at the checkout, and task detail shows the branch, diff, and discard actions. Crew tasks share the submitted task through `Task.run_group`, and assignment/worktree events feed compact sidebar cards plus a Background panel with live status, progress, and finished runs. Worktree records and project paths stay local and are excluded from `.cowpkg`; merging a branch back or opening a pull request remains out of scope (ADR-0031).
>
> **Composer slash commands (0.1.9)**: typing `/` in the composer opens a command menu driven by a catalogue and parser in `cowbot-core`, so the CLI and future remote clients share the same names, aliases, quoting, and arity rules. Fifteen commands cover help, chat management, context compaction and clearing, notes and memory, task creation, model and approval switching, cancellation, and Settings navigation. Commands are desktop actions and never become messages or context entries; context commands require a user-created conversation, destructive commands keep their confirmations, and an unknown first token shows a hint that Escape overrides so path-like input still sends (ADR-0038). `/btw <question>` asks an agent something without adding it to the conversation: the turn runs with the same tools and approval gate, but posts no message, appends no context entry, and records no routing turn, and its answer appears in a dismissible panel above the composer (ADR-0039).
>
> **Turn streaming and cancellation (0.1.9)**: `chat_stream` delivers normalized text, reasoning, tool-call, and usage chunks from all three protocols over a shared SSE decoder, and every agent loop reports its progress through a `TurnObserver`. One shared `TurnRunner` opens each turn, publishes the `turn_started` / delta / tool / `turn_done` / `turn_error` lifecycle on the event bus, stores the reply before the terminal event, and keeps a stopped turn's partial text with a stopped marker; `cancel_turn(turn_id)` is idempotent and covers conversation, group, channel, and task turns. The desktop renders the live bubble — reasoning, tool chips, incremental text — with a Stop button beside the composer, and a reload shows the persisted state (ADR-0041).
>
> **Phase 1 status**: complete. The exit criteria below are met. Reproducible path: install a release → complete onboarding → add agents from a template → create a channel and a task in it → run the crew and decide an approval → inspect run and tool-call history → export the workspace, import it as a new local workspace, and switch between them. The CLI reads `cowbot.toml`, lists and creates channels and messages, and can attach a crew's tasks to a channel (ADR-0020). 0.1.x remains the current release line until Phase 2 work starts.

### 4.2 Phase 1 Exit Criteria

- A new user can install the app and complete first-run onboarding offline.
- The user can create a workspace and channel, and add agents from built-in templates.
- A task can be submitted in a channel and executed by a sequential crew with visible progress.
- Risky operations trigger approvals according to the selected mode, and decisions appear in the audit log.
- Code execution and file operations respect sandbox limits (timeout, output truncation, working directory).
- Task deliverables and run history persist across restarts.
- Assignments expose an append-only event log, enforce per-root budgets, and reconcile interrupted runs on startup.
- A workspace can be exported to `.cowpkg` and re-imported into a fresh install.
- All quality gates pass and the main flow is covered by integration tests.

### 4.3 Explicitly Out of Scope for Phase 1

- Multi-user server, invitations, and remote sessions.
- OIDC/SSO, PostgreSQL, Docker sandbox, IM/Webhook integrations.
- Project-scoped long-term knowledge bases, a remote streaming transport, and a
  usage-retention policy (usage totals and a cost derived from device-local
  prices ship in Settings → Usage, ADR-0076).
- Template marketplace and plugin/MCP ecosystem.

---

## 5. Phase 2 — Self-Hosted Team Mode

**Goal**: a small team can deploy CowBot Server, invite members, share workspaces and channels, and collaborate with agents under role-based permissions and audit.

### 5.1 Milestones

| ID | Milestone | Key Deliverables | Depends On |
| --- | --- | --- | --- |
| 2.1 | Server and API foundation (`cowbot-server`) | HTTP + WebSocket API; Argon2id accounts; opaque sessions; API tokens; error model; login rate limiting | Phase 1 |

> **2.1 progress**: `cowbot-server` exists with the HTTP surface and the account
> model — `GET /health`, `POST /api/v1/auth/sign-in`, `POST /api/v1/auth/sign-out`,
> `POST /api/v1/auth/password`, and `GET /api/v1/me` — over the same
> `cowbot-store` database local mode uses. Passwords are Argon2id, sessions are
> 256-bit opaque tokens stored only as a SHA-256 hash, sign-ins are rate limited
> per source, and the error model is one JSON body with a stable code (ADR-0043).
> The WebSocket surface and API tokens arrive with the workspace routes in 2.2.
| 2.2 | Multi-user workspaces | Workspace creation; invitations; Owner/Admin/Member roles; membership enforcement; audit integration | 2.1 |

> **2.3 progress**: the collaboration surface is served — channels and messages,
> tasks, assignments, runs, tool calls, approvals, permission rules, the
> workspace policy, agents, audit, and API tokens — and `RemoteClient` implements
> the `Client` trait over HTTP with a WebSocket event stream, so the desktop can
> run against a server. Operations that need the local machine (worktrees,
> in-process crew execution, local compaction) report server mode plainly, and
> memory, prompt snapshots, context previews, and templates stay local until the
> next milestone (ADR-0045).
>
> **2.2 progress**: workspaces, membership, roles, and invitations are in place
> in `cowbot-server` — list and create workspaces, list/update/remove members,
> create/list/revoke/accept single-use invitations, and rename a workspace. The
> role policy lives on `Role` in `cowbot-core` and is deliberately stricter than
> rank ordering (an Admin cannot promote a peer or grant Owner), a non-member
> gets `404` rather than `403` so workspace existence cannot be probed, and the
> last Owner cannot be demoted or removed. Membership changes append audit
> events with the acting user (ADR-0044). Channel, task, and approval routes
> reuse `require_member` and land with 2.3.
>
> The flow now runs end to end. An invitation can create the account it was sent
> to (`POST /api/v1/invites/redeem`, ADR-0066), which it could not before: the
> accept route needed a session and nothing in the server created accounts, so a
> second person had no way in at all. The desktop manages the roster and the
> codes from Settings → Server, and a workspace states `grantable_roles` so the
> role pickers offer exactly what the routes accept.
| 2.3 | Remote client mode | `cowbot-client` remote implementation; desktop sign-in and server connection; reconnection; local/team mode switch | 2.1, 2.2 |

> **2.3 progress**: complete. `RemoteClient` implements the `Client` trait over
> HTTP with a WebSocket event stream, and the desktop now opens it: Settings →
> Server signs in, lists the account's workspaces, saves the connection, and
> restarts into it, and the device can switch back to its local workspace or
> forget the session. `config.json` records which backend this device opens, a
> restart resumes the saved token through `/api/v1/me`, and the event stream
> reconnects with backoff, publishing `StreamResumed` so a window that missed
> events reloads. Operations that need this machine (worktrees, in-process crew
> execution, local compaction, package export, profile editing) hide themselves
> in server mode. Agent turns still execute on the member's machine, which is
> the milestone's remaining limit ([ADR-0053](ADR/0053-desktop-server-mode.md)).
| 2.4 | Deployment and operations | Single binary and Docker image; Compose example; TLS via reverse proxy; health checks; backup/restore; configuration reference | 2.1 |

> **2.4 progress**: `cowbot-server` reads its configuration from the environment
> and stops on a value that does not parse; `deploy/` holds a multi-stage
> Dockerfile (unprivileged user, health check, one data volume) and a Compose
> file with Caddy terminating TLS in front of a loopback-bound server;
> `docs/SERVER.md` is the configuration, backup, restore, upgrade, and token
> reference (ADR-0046). PostgreSQL and horizontal scaling remain out of scope.
| 2.5 | Migration and compatibility | `.cowpkg` import into the server; server-side schema migrations; version compatibility policy | 2.2, 2.4 |

> **2.5 progress**: the workspace data surfaces are served: memory notes, entries,
> settings and recall; conversation creation, settings, context meters, turns,
> and clearing; the two read-only context previews; prompt snapshots with their
> settings and purge; templates, now workspace-scoped by migration `0019`; and
> `.cowpkg` import and export. `RemoteClient` serves every `Client` method except
> the four that need the machine it runs on. Schema migrations run on open and a
> backup is one file ([ADR-0047](ADR/0047-hosting-the-workspace-data-surfaces.md)).

> **Server-side turns** (the prerequisite for IM integrations, workstream 3.3):
> a deployment that sets the four `COWBOT_SERVER_LLM_*` variables answers
> channel turns in the server process, with no desktop running. One provider per
> deployment, a narrow tool set rooted at `COWBOT_SERVER_WORKSPACE_DIR`, and the
> reply delivered as an ordinary `MessagePosted` event
> ([ADR-0055](ADR/0055-server-side-turn-execution.md)). The socket streams such a
> turn as it is written and closes the client's bubble when it ends: a turn is
> placed by the id the socket admitted at `TurnStarted`, so its deltas and its
> terminal event both reach the client. A live turn can also be stopped through
> the API — the id the socket admitted is all a client needs
> ([ADR-0067](ADR/0067-stopping-a-live-turn.md)). A per-workspace provider table
> remains open.

> **The hosted profile and credits** (the official server): a deployment with
> `COWBOT_SERVER_PROFILE=hosted` opens registration and charges account credits
> for the turns it runs. Money is stored per account in micro-USD, a turn reserves
> its worst case before the provider is called and settles to the actual usage
> afterwards, and an empty balance answers with a top-up notice instead of a
> model reply. Redeem codes are the only top-up: the deployment owner mints
> batches and only their hashes are stored. The desktop signs in, registers,
> reads its wallet, and redeems a code from Settings → Server; no provider key
> ever reaches the device
> ([ADR-0077](ADR/0077-credits-and-hosted-profile.md)). Online payment, external
> identity (GitHub/Google), and per-workspace providers and budgets remain open.
> Hosted turns do not register host tools ([ADR-0078](ADR/0078-hosted-turns-without-host-tools.md)).

> **The official API as a model provider** (the product we sell): Settings →
> Models leads with a card that signs in with the same account as `cowbot.top`.
> CowBot then creates one key for the device, stores it in a provider marked
> `official`, and selects it, so the user never pastes a key; signing out keeps
> the key. Two smaller links below the card offer a key the user made on the site
> (a provider marked `official-key` with CowBot's address and model list) and the
> vendor catalogue, so the official API leads without being the only way in. An
> official provider is not editable or deletable as an ordinary connection.
> While an account is signed in, the card is followed by that account's own
> wallet — balance, the amount held against in-flight replies, and the recent
> ledger — with a redeem-code form; it is absent for a key-only provider, which
> has no session to read a balance with, and an empty balance is named in the
> panel and in place of the relay's `402` on a failed reply. It is labelled as
> the CowBot API's wallet so it is never confused with a connected server's
> credits ([ADR-0079](ADR-0079-official-api-as-a-model-provider.md)). Context
> windows on the gateway's model list remain open, as does buying credit in the
> app — money is still added on `cowbot.top`.

> **IM integrations** (workstream 3.3): the `cowbot-integrations` crate defines
> the adapter contract, the inbound pipeline (dedupe, echo suppression, mention
> translation), the outbound mirror with platform-sized chunking, and per-account
> CowBot users, over four additive tables; a deployment configures one through
> four routes and the desktop's Settings → Integrations panel
> ([ADR-0056](ADR-0056-im-integrations.md)). Mattermost is the first platform
> adapter: a WebSocket bot that dials out, so a deployment needs no inbound
> surface, started at boot when a model provider is configured
> ([ADR-0057](ADR-0057-mattermost-adapter.md)). Telegram follows as the first SaaS
> adapter, long-polling `getUpdates` with no inbound surface either, and adding
> UTF-16 entity and length handling the shared layer now provides to every later
> adapter ([ADR-0058](ADR-0058-telegram-adapter.md)). Slack and Feishu are the
> stages that follow, and until each lands its rows report unsupported.

> **Profiles in the account menu** (a desktop shell capability): the local
> environment a device opens is a **profile** — its own name, picture,
> conversations, agents, tasks, and memory, one local database each — and a
> server workspace keeps that word instead. The sidebar footer carries one
> control rather than two: the account row names the current profile and the
> account menu pairs **Switch profile** with it, opening a picker of every
> profile this device can open with **Manage profiles** beside it, and
> **Edit personal details** is named apart from switching. A switch restarts
> CowBot and is refused while a task is running; concurrent profile windows
> remain open ([ADR-0084](ADR/0084-profiles-in-the-account-menu.md), #327).
>
> **Background residency** (a desktop shell capability, not a milestone): agent
> turns and crew runs execute in the desktop process, so the shell now stays
> resident. Closing the main window hides it to a system tray icon rather than
> ending those runs; the tray reveals the window and offers Quit, and Quit is
> refused while a run or a reply is in flight. `close_to_tray` defaults to on and
> Settings → General restores close-means-quit
> ([ADR-0064](ADR-0064-desktop-background-residency.md)). A settled task run and
> a waiting approval now raise a system notification while the window is hidden
> or minimised, with a device-local switch and English copy
> ([ADR-0065](ADR-0065-desktop-notifications.md)). A launch-at-login switch, a
> tray status badge, and action buttons on the approval toast remain open.

### 5.2 Phase 2 Exit Criteria

- A team can deploy the server with Docker or a single binary and connect desktop clients over HTTPS.
- Multiple users can sign in, join a workspace, and collaborate in shared channels.
- Role checks prevent unauthorized workspace, agent, and policy changes.
- Approvals and tool executions record the acting user and appear in the audit log.
- Server restart preserves workspaces, messages, tasks, and approvals.
- Backup and restore procedures are documented and tested.
- Workspace export from local mode imports cleanly into the server.

### 5.3 Explicitly Out of Scope for Phase 2

- PostgreSQL, OIDC/SSO, browser access, horizontal scaling.
- Docker sandbox, long-term memory, marketplace, and plugin ecosystem.

---

## 6. Phase 3 — Extensibility and Ecosystem

**Goal**: make CowBot adaptable to more environments and workflows without compromising the secure, local-first core.

### 6.1 Workstreams

| ID | Workstream | Key Deliverables |
| --- | --- | --- |
| 3.1 | Sandbox and execution | Docker sandbox backend; resource quotas; network policy; additional built-in tools |
| 3.2 | Knowledge and retention | Project-scoped knowledge bases; retrieval-augmented context; memory retention and privacy controls; embeddings and hybrid retrieval |
| 3.3 | Integrations | Webhooks; Mattermost, Telegram, Slack, and Feishu adapters; optional browser access. Research and a staged plan: [P3 IM integrations](plans/P3-im-integrations.md). The shared layer (adapter contract, bindings, inbound pipeline, outbound mirror) and its API and Settings surface are built ([ADR-0056](ADR/0056-im-integrations.md)); Mattermost ([ADR-0057](ADR/0057-mattermost-adapter.md)) and Telegram ([ADR-0058](ADR-0058-telegram-adapter.md)), Slack ([ADR-0059](ADR-0059-slack-adapter.md)), and Feishu ([ADR-0061](ADR-0061-feishu-adapter.md)) adapters — plus approvals and inbound attachments over IM ([ADR-0060](ADR-0060-im-approvals.md)); no platform needs an inbound surface |
| 3.4 | Ecosystem | Plugin mechanism; MCP compatibility; template marketplace with signing; SDK for custom tools |
| 3.5 | Enterprise readiness | OIDC/SSO; PostgreSQL backend; data-at-rest encryption; audit export; multi-workspace/organization management |
| 3.6 | Scale and polish | Streaming responses; retries/backoff; rate limiting; usage retention and rollups; performance and UX improvements |

Each workstream can ship independently; prioritization will be decided with users after Phase 2.

### 6.2 Deferred Product Directions (Not Started)

**Product structure and vertical kits (planned, not started).** Work and Code are project profiles rather than global modes; domain presets use starter kits, capability packs, and security policies. Finance is the first vertical, targeting small private funds and independent analysts; medical research is a later candidate. See the [M6 plan](plans/M6-projects-and-product-structure.md) for the decision record and scope.

**Project model (planned for internal M6; not started).** Projects become the unit of work inside a workspace, with channels and tasks optionally scoped to one; Home is the unscoped view. The model is settled at the decision level; implementation is not scheduled. See the [M6 plan](plans/M6-projects-and-product-structure.md) for the locked decisions and work breakdown.

Locked decisions:

- A workspace remains the data, tenant, and scheduling boundary; projects are context boundaries, not permission boundaries.
- Home is `project_id = NULL` for channels and tasks. No implicit "General" project is created, and existing rows are not backfilled.
- Agents stay workspace-wide with one direct conversation each; `project_agents` records which agents a project uses, and projects own group channels only.
- Channel names are unique per project; Home is a separate namespace.
- Archiving makes a project read-only without cancelling running work; hard deletion is limited to projects with no tasks or messages.
- Mentions and task assignment reject agents outside the project team; removing a member keeps history and blocks new assignments.
- Code projects bind one repository from the device-local registry, which is excluded from `.cowpkg` export.
- The existing device-local git registry keeps its behavior but is renamed **Repositories**; **Project** means the work unit in this plan.
- Workspace policy sets the enforced security floor; project settings may only tighten it.

**Branded editions (deferred, not started).** Future distribution may build separate installers from the same codebase — for example CowBot Finance or CowBot Medical — each with its own application identity, data directory, update channel, compliance defaults, and support terms. This is deferred until a paying vertical customer requires a distinct procurement identity, update channel, or compliance package. Switching editions inside one installation is not planned; domain adaptation stays at runtime through project-level presets, capability packs, and security policies.

### 6.3 Orca-derived Patterns (In Progress)

The patterns accepted from reviewing [stablyai/orca](https://github.com/stablyai/orca) are sequenced in the [P4 plan](plans/P4-orca-patterns.md). They land on existing boundaries.

| ID | Workstream | Key Deliverables | Depends On |
| --- | --- | --- | --- |
| 4.1 ✅ | Scheduled automations | A named automation with scheduled presets / cron / RRULE and timezone, precheck command with `skipped_precheck`, run history, connector-event triggers, missed-run grace; every run enqueues one root assignment so budgets, approvals, and audit are reused | 1.4, 2.5 |
| 4.2 ✅ | Connector authorization and attribution | Per-binding **who can ask** list with a private refusal note; `asked by <name> via <connector>` attribution on tasks, approval prompts, and audit; Settings → Security enforced-vs-told notes and prompt-injection rules | 4.1, ADR-0056, ADR-0060, ADR-0091 |
| 4.3 ✅ | Worktree environment preparation | Shared dependency directories, `.worktreeinclude` copies, setup/archive scripts from repo config, worktree status comment; user or agent enables a worktree for one session manually or automatically | ADR-0031, ADR-0092 |
| 4.4 ✅ | Session lifecycle and status UI | Derived session status (working, needs you, done, idle, blocked), status glyphs on sidebar and inspector, small board, unread bell and per-workspace mute, notifications beyond two events | ADR-0041, ADR-0065, ADR-0093 |
| 4.5 ✅ | External bot import | Read-only reader for another bot's folder, grouped review plan (Comes over / Changes / Stays behind), imported automations paused, update mode, key and session files skipped | 4.1, 4.2, ADR-0094 |
| 4.6 | Source ratchets and split refactor | CI check for per-file line caps and a pinned count of type suppressions; split `commands.rs`, `App.tsx`, and the largest service and client files under the cap | Rides with the first 4.1 PR |

Order: 4.1 first; then 4.2 → 4.3 → 4.4 → 4.5 (all landed). 4.6 is small, lands with the first 4.1 change, and its split refactor runs in this stream before later streams enlarge those files.

Two definitions the plan fixes:

- **Worktree** is a protection and parallel-multitasking mechanism: it gives a session its own checkout and branch.
- **Permission** is access control and the question of when confirmation is asked; the user chooses a permission mode per session, bounded by the static risk floor.

They are orthogonal. A worktree never presets a permission mode, a permission mode never forbids a worktree, and a user or agent may enable a worktree for one session manually or automatically while the session's permission choice stays unchanged. Orca's habit of pre-applying full-autonomy launch flags is not copied.

---

## 7. Cross-Cutting Workstreams

- **Quality**: unit and integration tests per milestone; `fmt`, `clippy -D warnings`, and workspace tests in CI.
- **Security**: threat modeling for tool execution and authentication; dependency auditing; sandbox escape review.
- **Documentation**: PRD, architecture, ADRs, and roadmap updated with every milestone; docs remain English-only.
- **Observability**: structured logging and task/run tracing from Phase 1; token usage and a device-derived cost report ship with Settings → Usage (ADR-0076); metrics later.
- **Internationalization**: UI strings externalized for at least English and Chinese; repository artifacts remain English.
- **Git workflow**: trunk-based development with `main` as the only long-lived branch.

---

## 8. Trunk-Based Workflow

- `main`: the trunk and the only long-lived branch; always releasable, and a release is a `v<version>` tag cut from it.
- `feature/<name>`: short-lived branch created from `main` and landed through a pull request against `main`.
- No `dev`, `release/*`, or `hotfix/*` branches; integration happens on `main` through small pull requests.
- Commits are small, atomic, and English-written; pull requests target `main`.

---

## 9. Dependencies and Sequencing

```
Phase 0 (done)
   |
   v
1.1 Store --> 1.2 Identity/Workspace --> 1.4 Orchestration --> 1.5 Tools/Approvals --> 1.6 Desktop UI --> 1.7 Packaging
                     |                        ^
                     +--> 1.3 Templates ------+
   |
   v
Phase 2: 2.1 Server/API --> 2.2 Multi-user --> 2.3 Remote client
                 |                |
                 +--> 2.4 Deployment
                 +--> 2.5 Migration
   |
   v
Phase 3 workstreams (parallel, prioritized with users)

Phase 4 (Orca-derived patterns, [P4 plan](plans/P4-orca-patterns.md)):
4.1 Automations (first) --> 4.2 Connector authorization --> 4.3 Worktree prep --> 4.4 Session status --> 4.5 External bot import
4.6 Source ratchets + split refactor (with the first 4.1 PR)
```

Critical path: `cowbot-store` → identity/workspace → orchestration → approvals → desktop UI → packaging. Delaying persistence or approvals blocks most later work.

---

## 10. Risks and Mitigations

| Risk | Impact | Mitigation |
| --- | --- | --- |
| Scope creep in Phase 1 | Delays offline MVP | Strict exit criteria; explicitly deferred list; small atomic PRs |
| Sandbox escape or destructive commands | Security incident | Static risk rules first; approval gates; limited working directory; container backend in Phase 3 |
| Model/provider API changes | Broken agent runs | Provider abstraction; OpenAI-compatible baseline; mock provider for tests |
| Tauri or React ecosystem churn | Packaging and UI delays | Pin versions; isolate the UI behind `cowbot-client`; keep the core independent |
| Cross-platform packaging issues | Poor first-run experience | Early CI builds for Windows/macOS/Linux; smoke tests per release |
| Multi-user auth complexity | Phase 2 delays | Opaque sessions and simple RBAC first; OIDC deferred |
| Local/team data divergence | User confusion | Explicit import/export; no bidirectional sync in v1; documented migration path |
| Template supply-chain risk | Malicious templates | No embedded code; tool-reference validation; signing deferred but planned |

---

## 11. Definition of Done (Per Milestone)

A milestone is done when:

1. Acceptance criteria are written and met.
2. Unit and integration tests cover the new behavior.
3. `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` pass.
4. Relevant docs and ADRs are updated in English.
5. A demo or reproducible verification path is documented.
6. Changes are landed on `main` through small, atomic pull requests and reviewed.

---

## 12. Success Metrics by Phase

### Phase 1

- Install-to-first-task completion under 30 minutes.
- Task completion rate and approval response time.
- Crash-free desktop sessions.
- Successful `.cowpkg` export/import round trips.

### Phase 2

- Self-hosted deployment success rate.
- Number of active workspaces and members per deployment.
- Authentication and authorization failures.
- Audit completeness for approvals and tool calls.

### Phase 3

- Adoption of Docker sandbox and integrations.
- Knowledge retrieval usefulness and memory privacy incidents (target: zero).
- Plugin/MCP ecosystem growth.
- Cost and latency efficiency per task.
