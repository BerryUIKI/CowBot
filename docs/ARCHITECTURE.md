# CowBot Functional and System Architecture (Draft)

> **Status**: Draft v0.1 (to be confirmed section by section)
> **Date**: 2026-11-03
> **Related**: `docs/PRD.md`, `docs/ADR/0001-runtime-and-deployment.md`

---

## 1. Architecture Principles

1. **One core, multiple runtime forms**: desktop and server share the same Rust domain model and business logic.
2. **Local-first, multi-user-ready**: the platform works without a server by default, yet accounts, workspaces, and permissions exist from v1.
3. **API-first**: the desktop app, CLI, and future integrations all access capabilities through `cowbot-client` or HTTP + WebSocket.
4. **Event-driven**: messages, task state, tool calls, and approvals are broadcast over the event bus for real-time UI and auditing.
5. **Configuration over hard-coding**: roles, tools, templates, and approval policies are configurable; software engineering is not baked in.
6. **Permission choice**: the user selects a permission mode per conversation or task; the mode decides when a call asks for confirmation. The static risk floor, workspace rules, and the sandbox restrict working directories, timeouts, and output size. A permission mode and a worktree are orthogonal — see §4.2.
7. **Incremental delivery**: every phase can be released, tested, and rolled back independently.

---

## 2. Runtime and Deployment

```
+---------------------------- Desktop (Tauri) -----------------------------+
|  Web frontend (channels / tasks / agents / approvals / settings)        |
|        | Tauri IPC / HTTP                                               |
|  cowbot-client --+-- Local mode: in-process cowbot-* core + SQLite      |
|               +-- Team mode: HTTP/WebSocket -> cowbot-server            |
+-------------------------------------------------------------------------+

+---------------------------- Self-hosted server --------------------------+
|  cowbot-server (HTTP + WebSocket API, auth, workspaces, permissions)    |
|        |                                                                |
|  cowbot-agent / cowbot-tools / cowbot-llm / cowbot-bus / cowbot-store   |
|        |                                                                |
|  SQLite (default) or PostgreSQL (P1)                                    |
+-------------------------------------------------------------------------+

CLI (cowbot) -- cowbot-client -- local mode or remote server
```

- The desktop app runs in local mode by default and needs no server; server mode is provided by `RemoteClient` and chosen in Settings → Server, which saves the connection and restarts into it (ADR-0053).
- The server supports multiple users from v1; local mode auto-creates a single-user workspace, but the data model matches the server.

### 2.1 Implementation Order

1. **Local/offline first**: desktop app + core + SQLite + templates + approvals + tool sandbox.
2. **Self-hosted team mode**: `cowbot-server`, multi-user accounts, invitations, API tokens, remote client.
3. **Extensions**: Docker sandbox, IM/Webhooks, project knowledge bases, PostgreSQL, template marketplace.

---

## 3. Functional Domains

### 3.1 Identity and Workspace

- Entities: `User`, `Workspace`, `Membership`, `Role` (Owner / Admin / Member).
- Local mode: first launch auto-creates a local Owner and a default workspace. That membership is real, so the member surface answers in both modes.
- Team mode: sign-in, workspace invitations, member role management, API tokens. A deployment provisions exactly one account (the owner) on an empty database; everyone else joins by redeeming an invitation, which creates the account it was addressed to (ADR-0066). An invitation is 256 random bits, single use, and expires in seven days; the server stores only its hash, so a listed invitation cannot be re-shared from the app. `Role::grantable` names what each role may hand out, and every workspace the API returns states it as `grantable_roles`, so a client's role picker offers exactly what the routes accept instead of re-deriving the policy.
- v1 authentication: local accounts (Argon2id), opaque server session tokens, API tokens; OIDC/SSO is P1.

### 3.2 Collaboration

- Entities: `Channel` and `Message` (threads via `ChannelMessage::thread_id`). `Channel::kind` distinguishes a group channel, an agent's direct conversation (`direct`, with `agent_id`), and a user-created conversation session (`conversation`, ADR-0024, ADR-0030). `Mention` is parsed from message text rather than stored (ADR-0022); `TaskCard` and `ApprovalCard` remain unmodelled.
- Humans and agents are both channel members; messages are persisted and shown on a timeline.
- A message that mentions an agent (`@Name`, or `@team`/`@all`/`@everyone`/`@here`) becomes one task per mentioned agent, run through the assignment scheduler with the channel's approval policy; the answer is written back to the channel as a message from that agent. Unknown mentions, failures, and empty answers produce a system notice (ADR-0022).
- An agent's direct conversation is created on demand and reconciled at desktop startup: every message there is addressed to that agent, so mentions are not required and never fan out. Group channels keep the mention rules above (ADR-0024).
- A user-created conversation session has one or more participants, a fixed provider and model, and an independent append-only context branch per `(conversation, agent)`. Display messages remain in `messages`; `context_entries` holds the model context, and `conversation_settings` holds mode, model, routing, default responder, and compaction policy. A turn assembles a real system/user/assistant/tool message list, never one rendered transcript (ADR-0030).
- A group conversation is a conversation session with two to eight ordered participants and a fixed roster (ADR-0032). Explicit mentions resolve only against that roster and broadcast names expand to all participants; an unaddressed message goes to the stored default responder, or to a model router when routing is enabled. Responders run as independent scoped tasks, and each settled reply is posted immediately and mirrored into every other branch as an authored `[Name]` user entry, so peers appear as history rather than as the user. A `conversation_turns` row records the source, selected agents, unknown mentions, router reason and call id, and created tasks.
- A header context ring and popover show system, tool, history, and latest-message tokens against the usable model window (window minus maximum output minus a buffer), with percent used/left and warning/danger states at 70/90. Counts use the conversation model's tokenizer when a licensed implementation covers it and the character estimator otherwise, and the popover labels the source; entries pay a per-message framing allowance, while memory's next-turn block stays an explicit estimate (ADR-0035). Group conversations show one tab per participant, each with its own breakdown, latest-run and conversation cache figures, and per-branch compact/clear actions; the ring uses the fullest branch. Cache hit rate comes from `llm_calls` per turn and per conversation; the conversation total includes router and compaction calls, while a participant's latest run excludes router calls. Manual compaction is always available; automatic compaction is per conversation, off by default, and defaults to 80% of the usable window. Single conversations refuse to send at 100% and offer compact, clear context, or a new conversation; a group is not pre-blocked, and the service compacts or skips a selected branch after routing using caller-supplied windows. Compaction claims the branch, inserts the summary at the cutoff, and recomputes token totals at write time; a concurrent request returns an in-progress outcome instead of starting a second summary (ADR-0030, ADR-0032, ADR-0034). Display history is never deleted by it.
- Channel names are unique per workspace, case-insensitively, and are validated in the service so existing duplicates remain editable. Channels and conversations carry a `pinned` flag; group channels and user-created conversations can be renamed or deleted, while direct conversations can only have their history cleared (ADR-0026, ADR-0030). `ChannelUpdated` and `ChannelDeleted` events keep clients in sync.
- Channels are the primary collaboration surface but do not restrict usage: users can create channels and threads freely.
- `cowbot-service` provides the local bootstrap (idempotent owner and default workspace), channel/message services that persist writes before publishing `ChannelCreated`, `ChannelUpdated`, `ChannelDeleted`, and `MessagePosted` events, channel name validation and management (rename, pin, delete, clear history), idempotent provisioning of agent direct conversations, conversation sessions with projection, compaction, and context clearing, group routing (participant-scoped mentions, default responder, and an opt-in model router), per-participant branches with peer mirroring, an observed scheduler drain that posts replies as tasks settle, and the channel agent service that turns mentions, direct messages, or conversation turns into assignment-backed turns. `PreviewService` rebuilds a conversation participant's next request and a task run's first request as a read-only `PromptPlan` with named prompt slots, messages, tool schemas, and the memory recall trace; nothing it does writes (ADR-0036).

### 3.3 Agents and Templates

- `AgentProfile`: name, role, goal, backstory, model, tool set, iteration limit, delegation flag.
- Built-in template library: role templates and team templates (e.g., development, research, writing teams) selectable at creation time.
- Templates can be customized, imported, and exported; they are a starting point, not a fixed scenario.
- Template format is JSON (`schema_version` / `kind` / `agents` / `tasks`); built-in templates are compiled into the binary, user templates are stored in SQLite, and exports use `.cowtemplate`.
- Templates only reference tool names and model configuration; they never embed executable code. v1 has no online template marketplace.
- `cowbot-service::TemplateService` loads the compiled-in templates, validates documents (schema version, references, cycles), persists user templates, and imports/exports `.cowtemplate` files. Template format details live in `docs/TEMPLATE_FORMAT.md`.

### 3.4 Tasks and Orchestration

- Phase 1.4 introduces an assignment runtime (ADR-0006): each unit of agent work is an assignment record with `root_id` / `parent_id` / `depth`, origin, requester, assignee, mode, reply, status, execution/restart counters, and approval level.
- Assignment lifecycle: `queued -> running -> waiting -> resume -> needs_input -> completed / failed / cancelled`. Every transition writes an append-only event in the same transaction.
- Task status is a projection of the root assignment lifecycle: `pending -> in_progress -> completed / failed / cancelled`. It is updated in the same service calls as the assignment transition.
- v1 scope (confirmed): single-agent tasks plus a sequential crew on top of assignments; a scheduler that serializes each root and runs independent roots concurrently; per-root request/execution/wake budgets; stall guard; restart reconciliation.
- Implementation status (Phase 1.4): the lifecycle, event log, stall guard, restart reconciliation, and budget checks are wired into `cowbot-service`. `AssignmentService` enforces the request budget in `enqueue_child`, the execution budget in `start`, and the wake budget in `wake_parent`. `cowbot-service::AssignmentScheduler` (ADR-0019) is the single dispatch path: it consumes `queued` roots and `resume` parents, runs independent roots concurrently up to a configurable limit, serializes the assignments of one root, injects completed dependency and child outputs, and fails dependents whose prerequisite did not complete. `CrewRunner` registers the crew's agents, enqueues the tasks, and runs the scheduler until idle. Every attempt records one `Run` with `Completed` or `Failed` status and one `ToolCallRecord` per executed tool call, including denied calls.
- Run groups and task worktrees (ADR-0031): `Task.run_group` links every crew task to the submitted task. Desktop `build_standard_crew` sets it on the Planner, Coder, and Reviewer tasks; the owning task stays `pending` and run status is derived from the group's assignments for cards and the overview. A task may request a per-task git worktree: `cowbot-service::WorktreeService` records a `Requested` row, creates the checkout on demand (branch `cowbot/<slug>`, folder `<repo>/.cowbot/worktrees/<slug>`, `.cowbot/` appended to `.git/info/exclude`), reports `git status`/diffstat/patch, discards the checkout and branch, and reconciles ready rows whose folder disappeared. Worktree records live in `task_worktrees` and are local to one machine.
- Worktree environment preparation (ADR-0092): a repository's `cowbot.yaml` (`worktree.shared_dirs`, `setup`, `archive`, timeouts) and device-local per-project overrides in desktop `config.json` feed preparation; existing gitignored untracked directories are cloned (APFS clone where possible) or symlinked into the new checkout, and literal paths in `.worktreeinclude` are copied. Setup runs during preparation and archive before discard; each becomes a `WorktreeScriptRun` on the `TaskWorktree` record (`setup`, `archive`), and a failed setup removes the fresh checkout and keeps the record `Requested`. `status_comment` is a bounded free-text checkpoint updated by user or agent (`set_status_comment`, the read-only `worktree_status` tool offered while a record exists) and published on `WorktreeUpdated` for sidebar cards. Conversations can enable a worktree (`ConversationSettings.worktree_enabled`/`worktree_project_id`/`worktree_task_id`, `enable_for_conversation`, the profile-granted `enable_worktree` tool); the first turn prepares a shared checkout owned by a hidden `TaskSource::ConversationWorktree` task, roots the host tools there (`rooted_worktree_tools`), and adds a checkout note to the platform context. Neither setup nor enabling a worktree touches the conversation's permission mode.
- Assignment transitions publish `AssignmentUpdated` events, worktree transitions publish `WorktreeUpdated`, and tool-call events carry their task id, so the desktop can update background views from the event stream without polling (ADR-0031).
- Session lifecycle and status UI (ADR-0093): `cowbot-core::session_status` derives one status per session — `working`, `needs_you`, `done`, `blocked`, `idle` — from existing turn, assignment, approval, and newest-message rows with precedence needs-you over working over a recent settle (`SESSION_DONE_GRACE_SECONDS`) over idle; only `needs_you` is tinted. Device-local read markers and mutes live in `session-state.json` beside `config.json` keyed by backend scope, workspace database, and channel (with a `"*"` workspace-mute key), with Tauri commands `get_session_status`, `list_session_statuses`, `mark_session_read`, `mark_session_unread`, `set_session_muted`, `get_workspace_muted`, and `set_workspace_muted`. The shell's notifier forwards partial `cowbot-session-status` events for turn, approval, assignment, task-settle, and reply events (deduplicating streamed deltas), skips host notifications for muted sessions/tasks, and maps the `notifications_sound` choice to a platform sound name. The desktop shows status glyphs, unread bells, and mute marks on sidebar rows, a header status line, an inspector status line, a Session board view grouped by status, and Settings → General controls for the sound and workspace mute.
- External bot import (ADR-0094): `cowbot-core::external_bot` classifies folder paths (key, login, session, database, config, and history files are never opened), parses persona, memory notes, skills, schedules, and abilities (credential names only, never values), drops secret-looking lines from imported text, and computes source and imported fingerprints. `ExternalBotService` in `cowbot-service` scans a folder read-only (sorted, no symlinks or vendor directories, bounded files/depth/size) and builds an `ExternalBotPlan` grouped **Comes over** / **Changes** / **Stays behind** with a reconnect list; `apply` writes the agent (`Store::upsert_agent` plus its direct conversation), memory entries (`MemorySource::Imported`, `source_ref` `external-bot:{source_key}:{item_key}`), and automations created `enabled: false` with `approval_level: Ask`, and records the manifest in migration `0027_external_bot_imports.sql`. A second run classifies each item from its fingerprint as new, user-edited (kept), unchanged, or changed, so Update adds only new or changed source items. Import is local-only: inherent `LocalClient` methods (`preview_external_bot`, `apply_external_bot`, `import_external_bot`), Tauri commands of the same names, and `cowbot import-bot --folder <dir> [--apply]`.
- Source ratchets and the split refactor (ADR-0095): `ratchets.json` holds per-file line caps (1,000 lines by default, more for files above it at split time) and pinned counts (zero TypeScript suppressions and explicit `any` annotations, 22 Rust `#[allow(...)]`); `desktop/scripts/check-ratchets.mjs` reads it over tracked source files and runs in the workspace CI job and as `pnpm run check:ratchets`. The hot files were split as pure moves into child modules with unchanged tests: Tauri `commands.rs` into 18 domain submodules (`commands/*.rs`) plus `commands/tests.rs`, with `commands.rs` re-exporting each so `lib.rs` keeps `commands::*`; Tauri `config.rs` into `config/providers.rs`, `config/projects.rs`, and `config/tests.rs`; `cowbot-service` `conversations.rs` into `conversations/{compact,prompt,router,reply,group,tests}.rs`, with `tests/conversations.rs` pulling `tests/conversations/*.inc`; `cowbot-client` `local.rs` into `local/client.rs` (the one `impl Client for LocalClient`) and `local/tests.rs`, and `remote.rs` into `remote/connection.rs` and `remote/wire.rs`; `desktop/src/App.tsx` into `AppSidebar.tsx`, `AppChatView.tsx`, `AppTasksView.tsx`, `AppOverlays.tsx`, prop types in `appShell.ts` (Pick of `AppShell`), and `appHelpers.tsx`. No migration is added; the next migration is `0028`.
- Delegation (ADR-0086): an agent whose profile sets `allow_delegation` gets a `delegate` tool bound to its own assignment; the flag is the grant, and the execution's copy of the profile learns the tool's name because a per-execution tool cannot appear in a workspace's tool list. The child is created through `AssignmentService::delegate` and inherits the parent's approval level; the delegating assignment parks in `waiting` once its execution returns with a child still in flight, and the existing `wake_parent` re-enters it as `resume` with the children's outputs when the last one settles. A parked assignment's turn ends normally and is not reported as a settled task — a resumed execution opens a new turn — because the turn contract has no suspended state (ADR-0041). Completion authority belongs to one attempt: `complete` and `fail` carry the expected `executions` value, and a receipt from a superseded attempt is refused. An `ask_requester` tool parks on `needs_input`, carrying its question in that event's detail; `resume` accepts `Waiting` and `NeedsInput`, takes the answer as its detail, and the resumed prompt appends it. `Client::answer_question` is that door, local-only. A delegated task is `TaskSource::Delegated` and is shown as work, not hidden as a turn. Delegation is a local-runtime capability; the server hosts no scheduler.
- Later: DAG workflows and coordinator-owned decision gates. A process-wide resident scheduler arrives with the server phase; the local scheduler lives for one crew run.
- Tasks support prerequisite dependencies (`context_tasks`); prior deliverables are injected into downstream context.
- Phase 1.4 stores the effective approval level on the assignment; inheritance (`max(own, inherited)`) and enforcement are implemented in Phase 1.5.

### 3.5 Tools and Sandbox

- `Tool` trait and `ToolRegistry`: name, description, parameter schema, async execution.
- Built-in tools: code execution, file read, file write; later: network access, retrieval, browser, and more.
- Desktop workspace tools (ADR-0028): `list_agents`, `list_templates`, `create_channel`, `create_task`, and `instantiate_team`, registered by the Tauri shell against `LocalClient`; read-only listings, Medium channel/task creation, and High team creation. Approval cards show the live tool name, arguments, and risk. `create_task` also accepts a registered `project` and optional `base_branch`, validates them, and requests a worktree for the queued task (ADR-0031).
- Worktree runs (ADR-0031, ADR-0092) build a per-run `ToolRegistry` rooted at the checkout: `SubprocessSandbox` and the file tools use the worktree path, and the client-backed workspace tools are registered alongside them. A conversation turn whose conversation has a ready worktree uses the same rooted registry and gets the `worktree_status` tool; an agent profile that grants `enable_worktree` gets the conversation-bound `enable_worktree` tool (risk `worktree.enable`, High) to turn a worktree on for its own session. Channel turns and tasks without a worktree keep the shared app-data registry.
- The built-in Main Assistant template ships its agent as CowBot with the workspace tools; specialist templates keep narrower sets (ADR-0028). A desktop workspace with no agents instantiates the template on startup and provisions its direct conversation, and the first empty conversation offers a one-time rename prompt (ADR-0052). Agent profiles are editable (name, role, tools) through `AgentService`, with unique names per workspace and a direct conversation that follows renames.
- `SandboxBackend`: local subprocess in v1; Docker in P1; WASM evaluated in P2.
- Resource limits: timeout, output truncation, working-directory restriction, environment-variable filtering.
- Static risk classifier (`StaticRiskClassifier`): grades every tool call as `ReadOnly`, `Low`, `Medium`, `High`, or `Critical` using deterministic rules; a shell command is split into segments and its riskiest segment decides; unknown tools default to `High`; a call whose contents the rules cannot read (inline interpreter program, command substitution, unknown tool) is additionally marked ineligible for a model decision (ADR-0069).
- Approval gate: `ToolGate` is consulted before every tool execution. `cowbot-service::ApprovalService` applies the assignment's approval level, creates a pending approval when required, waits for a human decision, and records audit events. Only one decision is accepted per approval: `decide_approval` updates pending rows exclusively, so concurrent reviewers cannot overwrite each other. When the wait times out the approval is persisted as `expired` and the tool call is denied. Approvals left pending by a previous process are expired on startup by `ApprovalService::reconcile_on_startup`.

### 3.6 Model Gateway

- `LlmProvider` abstraction; v1 provides OpenAI Chat Completions, Anthropic Messages, and OpenAI Responses clients (cloud APIs, relays, DeepSeek, Ollama, LocalAI, Codex-style endpoints) plus a Mock provider.
- `LlmProvider::list_models` queries the endpoint's catalogue (`/models` for the OpenAI-style protocols, `/v1/models` for Anthropic); the desktop's vendor-first provider editor uses it to populate a provider's model list (ADR-0021).
- Model configuration is workspace- or agent-scoped, with a connection test.
- Every completion stores normalized token usage per call in `llm_calls`, including cached and cache-write input, and preserves the provider's raw usage object (ADR-0029). Pre-request counts go through a model-aware `TokenCounter`: `o200k_base` and `cl100k_base` OpenAI-compatible models are counted exactly, every other model falls back to the character estimator with an explicit label, and the persisted `tokens` columns stay model-independent history (ADR-0035). Conversation calls carry their channel id, so cache hit rate and context occupancy can be queried without joining through tasks (ADR-0030). A router decision is a `router`-kind call with the conversation channel and no run, task, or agent id, keeping it out of participant figures while counting toward the conversation total (ADR-0032).
- `chat_stream` streams normalized text, reasoning, tool-call, and usage chunks over server-sent events, with cooperative cancellation through a shared `CancelSignal`; a default adapter keeps a non-streaming provider working as a one-chunk stream (ADR-0041). A channel or direct-chat reply publishes its turn with a conversation target naming that channel even though it runs through the assignment pipeline, because the target is what a client places the stream by; a task turn keeps the task target (ADR-0075).
- `GET /api/v1/workspaces/{id}/usage` and `Client::usage_report` read the same rows per range, grouped by model, agent, call kind, or channel; a cost is derived on the device from prices in the provider configuration and never stored (ADR-0076). P1 adds retries/backoff, rate limiting, and a remote streaming transport.

### 3.7 Memory

- Short-term context remains the active conversation branch and channel/task history; long-term memory is implemented as M4 (ADR-0033).
- A workspace note and one note per conversation — shown in the UI as the workspace system prompt and the conversation system prompt, because each becomes a second `system` message on every request in its scope (ADR-0080) — plus memory entries scoped to the workspace, an agent, a conversation, or one agent in one conversation. Both are inspectable, editable, and package-exportable.
- Recall is deterministic and budgeted: active pinned entries in scope plus FTS5 `bm25` matches over the trigram and LIKE fallback paths, ranked by pinning, score, scope, and recency, then fitted into the notes and recall budgets and rendered as a labeled system message.
- Recall selection is shared with a trace: `plan_recalled_entries` returns every ranked candidate with its rendered cost, whether it was selected, and why not (`inactive` or `over_budget` with the remaining tokens), and `select_recalled_entries` delegates to it. `preview_recall_trace` exposes the same decision without touching recall statistics, so the desktop can explain skipped entries (ADR-0036).
- Capture is explicit (desktop editors, "Remember this message", the approval-gated `remember` tool) or opt-in reviewed extraction that stores at most three `pending` candidates per settled conversation turn.
- Task executions recall for their assignee and task channel before their instructions. Memory never crosses workspaces, and credential-shaped text is redacted on write and export.

### 3.8 Persistence and Audit

- `CowStore` abstraction; v1 implements SQLite (WAL); PostgreSQL is deferred to the server phase (P1).
- Stored entities: users, workspaces, members, channels, messages, agents, templates, tasks, assignments, assignment events, runs, tool calls, LLM calls, prompt snapshots, approvals, audit events, channel participants with roster positions, conversation settings with the default responder and worktree enablement, context entries with optional peer authorship, context events, group conversation turns, task worktrees with status comment and script runs, notes, memory entries with their FTS5 index, and workspace memory settings.
- Context entries are append-only rows ordered by `(channel, agent, seq)`; compaction sets an exclusion flag, inserts a summary at the cutoff, and renumbers the kept tail, so the transcript and the model context can be audited separately (ADR-0030, ADR-0034). A summary is stored on the user side with `kind = summary` and sent as a framed "earlier conversation, summarized" user turn, so a provider that lifts system messages into its top-level prompt (Anthropic) cannot give summarized history the weight of the agent's instructions (ADR-0071). Mirrored peer replies are user-role entries with `author_agent_id`; projection and compaction treat them as history, not as the latest user message (ADR-0032).
- Worktree records and the desktop project registry are local to one machine: `.cowpkg` export omits `task_worktrees` and project paths, while a task's optional `run_group` link is part of the task record and does export (ADR-0031).
- Prompt environment text distinguishes local and self-hosted execution. An active IM binding signals possible mirrored delivery, not the reader's identity. Server conversation previews omit device-local project context, just like server turns (ADR-0074).
- The platform paragraph also names the room the agent is speaking into — an agent direct chat, a group conversation with a fixed roster, or a group channel with no roster at all — because the three share one code path and differ in who can be addressed; without it a model described a channel's membership and the settings panel for editing it, neither of which exists (ADR-0081).
- The crew runner records a `Run` per task attempt and a `ToolCallRecord` per tool call, including its arguments, result, and — for human-approved calls — the deciding actor in `tool_calls.approved_by`, so the desktop UI can read per-run tool history. Every run also stores the executing agent profile snapshot, because standard crew roles are transient and would otherwise have no stored identity; the context preview and future audit surfaces read it (ADR-0036).
- Audit events record who approved or rejected what, and which tools an agent executed. Approval decisions are audited with tool name, call ID, risk level, matched rule, and arguments. Expired approvals are persisted with status `expired` so stale approval cards cannot reappear after a restart; the startup sweep covers rows left behind when the waiting process died.
- Every LLM call can store a sealed, redacted prompt snapshot in `llm_prompt_snapshots`: the ordered messages with tool calls and arguments, the tool schemas, the named prompt slots, the memory block and selected entry ids, the model, the call kind, a token count, and a content hash. Sealing redacts credential-shaped content, bounds the payload at 256 KiB with an explicit truncation marker, and hashes exactly the stored document; a payload that no longer matches is reported on read. Usage rows are written first, snapshots second and best-effort, so evidence never fails a turn. A per-workspace switch and retention window (default 30 days) govern capture and expiry; expired rows are swept when a workspace opens, when the setting changes, and on demand, and snapshots are never packaged (ADR-0037).

### 3.9 Access Layer

- **Client abstraction**: `cowbot-client` exposes a transport-neutral `Client` trait. `LocalClient` calls the core in-process, bootstraps the local workspace, and runs startup reconciliation when it opens; `RemoteClient` implements the same trait over HTTP and the workspace-scoped WebSocket (ADR-0045). The trait includes the read-only conversation and task-run context previews and the recorded prompt snapshots (ADR-0036, ADR-0037). Stopping a turn is one member with two implementations: the local runner's registry, and `POST /api/v1/workspaces/{id}/turns/{turn_id}/cancel` for a turn the server runs, since the turn id arrives on the workspace stream either way (ADR-0067).
- **Desktop UI**: Tauri v2 shell (`desktop/src-tauri`) with a React + TypeScript frontend (`desktop/`). It covers first-run onboarding, local session bootstrap, a conversation-first shell (a searchable sidebar of agent contacts with last-message previews, a Conversations section with user-created single-agent and group sessions, group channels below them, a Tasks section, a header Chat action, and a bottom account row that shows the user and the current profile on two lines, whose account menu pairs **Switch profile** with the profile name and opens a picker of every profile this device can open — one local database each, or the account's workspaces in server mode — that restarts into the chosen one, keeps its **Manage profiles** action reachable with a single profile instead of collapsing into a label, and opens a profile dialog for the name, email, and a picture read and scaled in the browser, plus Settings, Language, model configuration, workspace settings, the changelog, and the repository (ADR-0084)); avatars for people and agents are `data:` URLs stored in their own row, so every place that renders a name renders the picture too (ADR-0068), a bubble chat timeline with a typing indicator and a floating composer, chat, task creation, task detail with assignment/run history, cancellation, and desktop-initiated execution, approvals in a right inspector, and a sectioned settings page for model providers, agents, templates, memory, workspace transfer, approvals and audit, projects, version/update controls, and Settings → Team's local-only **Import from another bot app** review (ADR-0094). The interface ships in thirteen languages — English, Simplified and Traditional Chinese, French, German, Hindi, Indonesian, Italian, Japanese, Korean, Brazilian Portuguese, and Latin American and European Spanish — through typed catalogues; a Claude-style language picker stores the device-local preference in `config.json`, and dates and times follow the chosen language (ADR-0050). Every agent gets a direct conversation, provisioned at startup and after adding agents, in which messages reach that agent without a mention (ADR-0024); group channels keep mention-driven replies with a per-channel approval policy (ADR-0022); user-created conversations keep an independent context branch with a header ring and popover, cache hit rate, compaction controls, and a full-context send block (ADR-0030). A conversation either follows the default model or pins its own: the composer shows which, and a changed default is mirrored into every following conversation so meters and compaction keep counting with the model the next turn calls (ADR-0049). The popover adds a colored stacked context bar with a labeled legend, the tokens remaining until auto-compaction, a compact action, a detailed-breakdown toggle, the token-counter source (exact `o200k_base`/`cl100k_base` or an estimate), the per-participant memory estimate, and a conversation system prompt editor (ADR-0033, ADR-0035, ADR-0080). Settings → Memory edits the workspace system prompt, recall and extraction settings, budgets, the filterable entry list, and pending-candidate review; user messages offer "Remember this message" (ADR-0033, ADR-0080). A group conversation adds an ordered participant picker, participant chips with the default responder marked, per-participant context tabs with per-branch compaction, a routing toggle and default-responder selector, an Answered-by line with routing details and per-agent failure/skip chips, group avatars, and a keyboard-accessible mention autocomplete; group sends are not blocked by the composer (ADR-0032). Settings → Projects registers local git repositories for per-task worktrees; a task can opt into a worktree, task detail shows its branch, diff, and discard actions, and a right inspector hosts Task, Context, Approvals, and Background tabs while sidebar cards follow active runs from assignment and worktree events (ADR-0031). The Context tab renders the service's read-only preview with Prompt, Recall, and Budget sub-tabs and an over-budget state; the context popover's **Inspect** action opens it for the active participant with the composer draft, and a task run's **Inspect context** action opens the run's reconstructed first request (ADR-0036). The timeline renders Markdown and sanitized inline HTML; fenced `html` blocks open as sandboxed HTML artifacts with a Preview/Code toggle, and external links open in the system browser (ADR-0027). Agent profiles can be edited from Settings → Team or an agent conversation, and the Main Assistant can create channels, instantiate teams, and queue tasks through desktop workspace tools (ADR-0028). Settings → General can show a translated `bot` tag beside agent names; the device-local switch is off by default (ADR-0052). Settings → Appearance chooses the interface skin and the light/dark/system mode as two independent choices: a skin is a style (CowBot, Mono, Terminal, Meadow, Ocean, or Sepia) and every skin ships a light and a dark palette. Tokens are applied inline on `<html>` from `desktop/src/appearance.tsx`, with the stylesheet's CowBot palette as the no-JS fallback, and the device-local `active_skin` and `appearance_mode` live in `config.json`; the saved choice is cached in `localStorage` so the first paint after a restart is already correct (ADR-0085). The same page creates custom skins — a built-in base plus per-mode color overrides, a font, corner shape, and an optional page background (color, texture preset, or a browser-downscaled image) — and installs `.cowskin` files through the file picker or by drag-and-drop. Custom skins live in `skins.json` beside `config.json`; `desktop/src-tauri/src/skins.rs` validates every field before storing (token whitelist, `#rrggbb` colors, bounded page paint, a size-capped image data URL) and is the single trust boundary for a file from another user (ADR-0085). Workspaces live one per local database; Settings → Workspace creates empty workspaces, exports the active workspace as `.cowpkg`, imports a package into a new database, and switches between registered databases by restarting the app (ADR-0017) — or, with **Open profiles in windows** on (off by default, device-local, and also switchable from the profile picker), opens the chosen, created, or imported profile in its own window and leaves the current one running, focusing the window that already has it (ADR-0089). `.cowpkg` packages include conversation participants with roster positions, settings with the default responder, context entries with peer authorship, context events, notes, memory entries, and memory settings; older packages without them still import, and device-local group turn rows are never packaged (ADR-0030, ADR-0032, ADR-0033). Providers record their protocol — OpenAI Chat Completions, Anthropic Messages, or OpenAI Responses — and are stored in a local `config.json`; Settings → Models separates the one default model from the connections that supply models, and a connection records its endpoint, key, model list, and per-model context windows. Saving a connection never changes the default, and selecting any model makes its connection the active one (ADR-0012, ADR-0016, ADR-0021, ADR-0048). One provider is CowBot's own: Settings → Models leads with a card that signs in to the official account at `api.cowbot.top` (the same username and password as the website), which makes the app create a key for this device, store it in a provider marked `official`, and select it, so a user never pastes a key; signing out removes that provider but keeps the key, and the key's plaintext is never shown. Below the card, two smaller links are the other ways in: a key the user made on `cowbot.top` (a provider marked `official-key`, with CowBot's address, protocol, and model list and no account behind it) and the vendor catalogue. An official provider is drawn by the card instead of a connection card, and neither it nor the key-only one can be edited or deleted from the provider form. While an account is signed in, the card is followed by that account's own wallet: the balance, the amount held against in-flight replies, and the recent ledger, read from the gateway, with a redeem-code form. It is labelled as the CowBot API's, never as a bare balance, because a device connected to a customer's server keeps that server's credits separately (ADR-0077); it is absent for a key-only provider, which has no session to read it with; and an empty balance is named both there and in place of the provider error when the relay answers `402` (ADR-0079). Providers can be added, edited, tested, and switched without restarting, and onboarding records its completion in the same file (ADR-0013). When enabled, the desktop checks GitHub Releases at launch and installs signed updates through the Tauri updater plugin; installing is refused while a crew runs (ADR-0018). All workspace data access goes through `cowbot-client` via Tauri commands, never directly through `cowbot-store` or `cowbot-service`; model provider configuration is desktop runtime state owned by the Tauri backend. A window's runtime — its client, tools, model, running sets, and event subscription — is held per window by the `Sessions` registry in `src/sessions.rs`, because a Tauri managed type is app-global: commands take a `Session` extractor that resolves the calling window, and `config.json` plus the tray stay device-wide (ADR-0089). The window chrome is per platform: the base `tauri.conf.json` draws no native title bar and the React title row supplies the app's own minimize, maximize, and close buttons, while `tauri.macos.conf.json` (merged over the base by Tauri for macOS builds only) restores the native title bar as a transparent overlay over the full-size content view, so AppKit draws the traffic lights at the left and the window keeps its rounded frame; `TitleBar.tsx` keeps the row as the drag surface, hides its own buttons there, and reserves the traffic-light inset for the wordmark. The macOS bundle icon is generated on Apple's icon grid — an 824x824 superellipse tile with transparent margins inside the 1024 canvas — by `assets/brand/generate-macos-icon.py`, while the Windows and Linux icons stay square because a tray icon on a light tile would not read against a dark menu bar (ADR-0087). The shell is resident: closing the window hides it to a system tray icon instead of ending the process that agent turns and crew runs execute in, the tray reveals the window and offers Quit, and Quit is refused — with the window brought back and an explanation — while a run or a reply is still in flight. While the window is hidden or minimised, a settled task run, a waiting approval, and an agent channel reply raise a system notification that returns to the window when clicked; a muted session or workspace is skipped, and a device-local notification sound is chosen in Settings → General (ADR-0064, ADR-0065, ADR-0093). Release installers are built by the release workflow (ADR-0014). (feat(desktop): show the official API's credit in Settings → Models)
- **Automations** (ADR-0090): `cowbot-core::automation` defines the `Automation` record (schedule or connector event, prompt, assignee, optional channel, precheck, `ApprovalLevel`, enabled, missed-run grace) and the bounded schedule grammar (four presets that expand to an RRULE, five-field cron, `FREQ=HOURLY|DAILY|WEEKLY` with `BYDAY`/`BYHOUR`/`BYMINUTE`, IANA timezone, DST rules). `cowbot-service::AutomationService` validates and stores records; `AutomationEngine` claims due occurrences, applies the missed-run grace and the precheck shell command (exit 0 continues, anything else records `skipped_precheck`), holds and settles the requester's budget through an `AutomationHost`, creates a `TaskSource::Automation` task, and enqueues one root assignment through `AssignmentScheduler::enqueue` with `AssignmentOrigin::Routine`; every attempt writes an `AutomationRun` row. The server's `TurnExecutor` and the desktop's `LocalClient` each implement `AutomationHost`; the server ticks every 30 s when `COWBOT_SERVER_LLM_*` is configured and the desktop starts a per-window ticker for local profiles. Connector-event triggers fire after an inbound IM message is stored via `ConnectorEvents`/`EngineEventHook`; manual "Run now" bypasses the precheck. Settings → Automations and `cowbot automation` manage them.
- **Connector authorization and attribution** (ADR-0091): migration `0025_connector_authorization_attribution.sql` adds `integration_askers` keyed by `(integration_id, external_id, user_id)` plus `tasks.asked_by`. `inbound::ingest` derives the bridge user id, checks `Store::integration_asker_allowed` (the workspace owner or a listed asker) before provisioning an account, downloading attachments, or posting; an outside sender releases the event claim, writes an `integration.ask_refused` audit row, produces `Ingested::Skipped(Skipped::NotAllowed)`, and the sink calls `Integration::deliver_private` (default `Ok(false)` → conversation fallback) with the shared `asker_refusal` note. `Store::connector_attribution` resolves a non-owner bridge sender to `AskerAttribution { name, platform, user_id }` (line `asked by <name> via <Connector>`, name clipped to 140 chars), which channel and conversation turns persist on the task, `ApprovalService` appends to audit targets, `ApprovalPrompt` shows on IM cards, `ConnectorEvent` forwards to automation tasks, and a bridged channel's `where_from` platform context adds the external-content rule (the `remember` tool description and memory extraction carry the same instruction). The server adds `GET/PUT .../bindings/{external}/askers` and `POST/DELETE .../askers/{member_id}` (Member read, admin mutate, audited `integration.asker_added`/`integration.asker_removed`, non-member `404`, owner not removable), mirrored through `Client`, `LocalClient`, `RemoteClient`, and the Tauri commands; Settings → Security is a read-only enforced-vs-told page and `IntegrationSettings` edits each binding's askers.
- **HTTP/WebSocket API**: `cowbot-server` serves desktop team mode, the CLI, and a future browser entry point. A deployment that sets the four `COWBOT_SERVER_LLM_*` variables answers channel turns in the server process through `TurnExecutor`, which holds one `ChannelAgentService` per workspace and runs the turn after the message is stored, so the reply arrives as an ordinary `MessagePosted` event (ADR-0055). Only self-hosted turns get code execution and file tools rooted at `COWBOT_SERVER_WORKSPACE_DIR`; hosted turns omit those tools (ADR-0078). The desktop's workspace tools stay desktop-only. A deployment can also run the **hosted profile** (`COWBOT_SERVER_PROFILE=hosted`): open registration, and a per-account prepaid credit wallet that `TurnExecutor` reserves before a turn and settles afterwards, refusing an empty balance before any provider call (ADR-0077).
- **CLI**: `cowbot` initializes and runs the local runtime through `cowbot-client`: `init` prepares the database and workspace; `run` executes the crew through the assignment scheduler with persisted history, `--channel`, `--concurrency`, and interactive approval prompts; `channel` and `message` list/create channels and list/post messages, and `message post --wait` lets the mentioned agents answer before the command exits. Settings resolve from `--config`, `COWBOT_CONFIG`, or `cowbot.toml`, with command-line and environment values taking precedence (ADR-0020). `import-bot --folder <dir> [--apply]` previews or applies an external bot folder (ADR-0094). Template-driven crews are not wired into the CLI yet.
- **Webhooks / IM** (P1): Mattermost, Telegram, Slack, Feishu, and others. The
  prerequisite — a server that answers a turn without a desktop — is ADR-0055;
  the adapters and their build order are planned in
  [P3 IM integrations](plans/P3-im-integrations.md).

---

## 4. Core Flows

### 4.1 From Channel to Deliverable

1. A user posts a channel message that mentions one or more agents, or creates a task in the Tasks view.
2. The orchestrator creates an assignment (root/parent, requester, assignee) and the scheduler dispatches it: one assignment per root at a time, independent roots concurrently. A channel turn uses a scoped scheduler that claims only the roots it created (ADR-0023). If the task requested a project worktree, the desktop prepares the checkout first and roots the run's tools there (ADR-0031).
3. An agent calls the LLM and produces text or tool-call requests.
4. The approval policy auto-approves, asks for a human decision, or denies the call.
5. Tools execute in the sandbox; results are written back to the task context.
6. The task completes; the channel turn posts the output back to the channel as a message from the agent, and deliverables, assignment events, and audit records are persisted.

### 4.2 Permission Policy (Multiple Modes)

Permission modes are access control and the question of when confirmation is asked. The user chooses one per conversation or task; the mode never decides where work runs. Worktrees (ADR-0031) are a protection and parallel-multitasking mechanism — an isolated checkout and branch — and are orthogonal to permission modes: a worktree presets no mode and implies no `Trusted`, a mode never creates or forbids a worktree, and a user or an agent may enable a worktree for one session manually or automatically while the session's mode stays unchanged.

Inspired by Claude Code's permission modes:

| Mode | Behavior |
| --- | --- |
| **Manual (`Ask`, default)** | ReadOnly auto-approves; Low and above require approval; Critical is denied |
| **Accept edits (`AcceptEdits`)** | ReadOnly auto-approves; `write_file` inside the workspace auto-approves; everything else follows Manual; Critical is denied |
| **Auto (`SafeAuto`)** | ReadOnly/Low auto-approve; Medium and above ask the model evaluator or a human; Critical is denied. A call the static layer could not read — an inline interpreter program (`python -c`), a command substitution, or an unknown tool — skips the evaluator and asks a human |
| **Plan (`PlanOnly`)** | Only ReadOnly is allowed; writes and executions are denied. The agent is asked for a plan, stored with the task; **Approve plan and continue** re-runs the task in Manual with the plan as context |
| **Bypass (`Trusted`)** | Every non-Critical call auto-approves. Critical calls follow the workspace Bypass tri-state: `Allow`, `Ask` (red card), or `Block`; `delete_channel` always asks (#84) |

- Rule order: hard policy denial (Plan mutations, Critical outside Bypass) > workspace **Deny** rule > session decision > **Ask** rule > **Allow** rule > model evaluator > mode policy. Workspace rules match an exact tool (or `*`) and, for `execute_code`, an optional case-insensitive command glob; the most specific match wins a tie.
- Session decisions remember a human approval or rejection per tool (or exact normalized command for `execute_code`) for the lifetime of the app process.
- Assignment inheritance: delegated work uses `inherit_approval_level(parent, requested)`; `PlanOnly` is a hard read-only boundary, otherwise the more permissive level wins (ADR-0006, implemented in Phase 1.5).
- Risk levels: `ReadOnly` / `Low` / `Medium` / `High` / `Critical`. Static classification runs first and grades each segment of a shell command separately, so the riskiest segment decides: a read-only pipeline is `ReadOnly`, a redirection is a write, and a risky segment raises the whole command. An optional LLM evaluator handles Auto-mode calls and can only raise caution, never lower the static floor; a call whose contents the static layer could not read (an inline interpreter program, a command substitution, an unknown tool) is not a model decision at all and asks a human. Undecidable operations default to `High` (ADR-0069).
- Decision record: audit entries carry a source (`rule`, `model`, `session`, `human`, `policy`, or `system`), the matched rule when one decided the call, the approver, and the arguments. Settings → Audit filters by source.

### 4.3 Local Mode vs. Team Mode

- **Local mode**: single user, in-process core, SQLite; no network or server required.
- **Team mode**: multi-user, remote `cowbot-server`, shared workspaces; the desktop app only renders and interacts.
- Both modes share the domain model and UI; differences are encapsulated in `cowbot-client` and the auth layer.
- **Data exchange (v1)**: the two modes keep independent data and migrate via import/export (workspace packages, template packages, task archives); no bidirectional sync.

---

## 5. Logical Data Model (Draft)

| Entity | Key Fields |
| --- | --- |
| `User` | id, name, email, password_hash, created_at |
| `Workspace` | id, name, created_at |
| `Membership` | user_id, workspace_id, role |
| `Session` | id, user_id, token_hash, expires_at, created_at |
| `ApiToken` | id, user_id, workspace_id, token_hash, scopes, revoked_at |
| `Invite` | id, workspace_id, token_hash, role, expires_at |
| `Channel` | id, workspace_id, name, topic, created_at, agent_id (direct conversation owner), pinned, kind (`channel` / `direct` / `conversation`) |
| `Message` | id, channel_id, sender, content, thread_id, created_at |
| `ChannelParticipant` | channel_id, agent_id, joined_at |
| `ConversationSettings` | channel_id, mode, provider_id, model, model_follows_default, router_enabled, auto_compact, compact_threshold, timestamps |
| `ContextEntry` | id, channel_id, agent_id, seq, role, kind, content, tool_calls, tool_call_id, excluded, tokens, created_at |
| `ContextEvent` | id, channel_id, agent_id, kind (`compact` / `clear`), detail, tokens_before, tokens_after, created_at |
| `AgentProfile` | id, workspace_id, name, role, goal, backstory, model, tools, limits |
| `Template` | id, kind (agent/team), name, payload |
| `Task` | id, workspace_id, channel_id, description, expected_output, assignee, status, context_tasks |
| `Assignment` | id, root_id, parent_id, depth, task_id, origin, requester, assignee, mode, reply, status, executions, restarts, approval_level, created_at, updated_at |
| `AssignmentEvent` | id, assignment_id, kind, detail, created_at |
| `Run` | id, task_id, agent_id, agent_profile snapshot, status, started_at, finished_at |
| `ToolCall` | id, run_id, tool_name, arguments, result, approved_by |
| `LlmCall` | id, run_id, task_id, channel_id, agent_id, call_kind, model, normalized tokens, raw_usage, created_at |
| `Approval` | id, task_id, tool_call_id, status (`pending` / `approved` / `rejected` / `expired`), decided_by, decided_at |
| `AuditEvent` | id, workspace_id, actor, action, target, created_at |

> Final field definitions will follow the `cowbot-store` migrations.

---

## 6. Crate Map and Plan

| Crate | Responsibility | Status |
| --- | --- | --- |
| `cowbot-core` | Domain model, errors, events, `Tool` trait, prompt plans for read-only previews | Existing |
| `cowbot-bus` | Event bus and subscriptions | Existing |
| `cowbot-tools` | Tool registry, sandbox backends, and static risk classification | Existing (subprocess) |
| `cowbot-llm` | Model providers and types | Existing (OpenAI, Anthropic, Responses + Mock; model listing) |
| `cowbot-agent` | Agent loop and crew orchestration | Existing (sequential) |
| `cowbot-cli` | `cowbot` CLI | Existing (local runtime, `cowbot.toml`, channels/messages) |
| `cowbot-store` | Persistence abstraction and SQLite/Postgres implementations | Existing (SQLite; memory entries with FTS5; `external_bot_imports` manifest, migration 0027) |
| `cowbot-service` | Local bootstrap, channel/message services, assignment runtime and scheduler with task memory, approval service, worktree service, conversation and group routing, memory recall, capture, and extraction, read-only prompt and recall previews, crew runner, template management, and event wiring | Existing |
| `cowbot-server` | HTTP/WebSocket API, auth, multi-user | Planned |
| `cowbot-client` | Unified local/remote client abstraction | Existing (local mode; memory operations, recall preview, context preview) |
| `desktop/` | Tauri v2 shell + React/TypeScript frontend | Existing (channels, single and group conversations, context tabs and colored bar, prompt/recall inspector, memory settings, tasks, approvals, worktrees, background tasks, settings, model providers) |
| `cowbot-package` | `.cowpkg` / `.cowtemplate` import/export | Existing |
| `cowbot-integrations` | The IM adapters' shared layer: adapter contract and registry, inbound pipeline (dedupe, echo suppression, mention translation), outbound mirror with platform-sized chunking, and per-account CowBot users | Existing (shared layer; no platform adapter yet, ADR-0056) |
| `cowbot-desktop` | Tauri shell and frontend integration | Existing (`desktop/src-tauri`) |
| Frontend app | React + TypeScript (channels, conversations, tasks, approvals, worktrees, background tasks, agent management UI) | Existing (`desktop/`) |

---

## 7. Permissions and Approval Model

- **Workspace roles**: Owner (full control), Admin (members/agents/policy management), Member (channels and tasks).
- **Agent permissions**: allowed tool set, allowed models, delegation flag, maximum iterations.
- **Approval decisions**: record approver, time, mode, and rule basis in the audit log.
- **Sensitive operations**: file writes/deletes, command execution, network access, cross-workspace access.

---

## 8. Non-Functional Requirements

- **Security**: deny risky operations by default; encrypt credentials at rest; least privilege; auditable actions.
- **Performance**: local-mode cold start < 2s; real-time channel messages; low-latency task events.
- **Reliability**: recoverable task crashes; transactional SQLite writes; horizontally scalable server (P1).
- **Extensibility**: tools, models, templates, and access methods all extend through interfaces.
- **Observability**: structured logs, task/run tracing, cost accounting (P1).
- **Internationalization**: UI strings localizable (at least English and Chinese).

---

## 9. Confirmed Decisions and Open Questions

### 9.1 Confirmed (2026-11-03)

1. **Orchestration scope**: v1 = single agent + sequential crew; hierarchical manager and DAG are P1.
2. **Memory scope**: v1 = session + channel/task history, extended by workspace, agent, and conversation memory with deterministic recall (ADR-0033); project-level knowledge bases are P1.
3. **Frontend stack**: React + TypeScript (Tauri WebView).
4. **Local/team modes**: independent data, import/export only, no bidirectional sync.
5. **Templates**: JSON, built-in templates compiled into the binary, user templates import/export as `.cowtemplate`; no online marketplace in v1.
6. **Risk determination**: static-rule-first (ReadOnly–Critical), optional LLM classifier can only raise risk; unknown operations default to High.
7. **Import/export**: `.cowpkg` (ZIP + manifest + JSON/JSONL); no secrets, password hashes, or tokens.
8. **Authentication**: local accounts + Argon2id + opaque session tokens + API tokens; OIDC/SSO is P1.
9. **PostgreSQL**: deferred to the server phase; local/offline functionality comes first.

### 9.2 Open Questions

1. Data-at-rest encryption design.
2. Online template marketplace and template signing (P2).
3. TLS termination and reverse-proxy deployment details.
4. Invitation and notification channels (email / IM).

---

## 10. Design References

External projects and the patterns CowBot adopts, defers, or rejects are recorded in `docs/REFERENCES.md` (CrewAI, Mattermost, OpenMausBot, and Orca). The most immediate candidate is a simplified assignment runtime for Phase 1.4, described there.
