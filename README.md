<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/cowbot-wordmark-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/brand/cowbot-wordmark-light.svg">
    <img src="assets/brand/cowbot-wordmark-light.svg" alt="CowBot — a cow icon beside serif lettering" width="560">
  </picture>
</p>

<p align="center">
  <strong>Agents that work together. A workspace you control.</strong><br>
  An open-source, local-first multi-agent collaboration platform built in Rust.
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-Apache--2.0-blue.svg" alt="License: Apache-2.0"></a>
  <a href="docs/ROADMAP.md"><img src="https://img.shields.io/badge/status-Phase_2_in_progress-c9a66b.svg" alt="Phase 2 in progress"></a>
  <a href="CONTRIBUTING.md"><img src="https://img.shields.io/badge/contributions-welcome-22c55e.svg" alt="Contributions welcome"></a>
</p>

<p align="center">
  <a href="https://cowbot.top/">Website</a> ·
  <a href="https://github.com/BerryUIKI/CowBot/releases">Download</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="docs/USER_GUIDE.md">User guide</a> ·
  <a href="#what-works-today">Features</a> ·
  <a href="docs/ARCHITECTURE.md">Architecture</a> ·
  <a href="docs/ROADMAP.md">Roadmap</a> ·
  <a href="docs/LIMITATIONS.md">Limitations</a> ·
  <a href="assets/README.md">Brand assets</a>
</p>

---

CowBot brings role-based agent teams, tasks, and channel-based collaboration into one modular platform. It draws on [CrewAI](https://github.com/crewAIInc/crewAI)'s role-and-task orchestration and [Mattermost](https://github.com/mattermost/mattermost)'s channel-based collaboration model.

The Rust runtime, CLI, desktop app, and self-hosted server work today. Phase 1 (the local/offline MVP) is complete, and Phase 2 (self-hosted team mode) milestones 2.1–2.5 are implemented: the server, workspace roles and invitations, the collaboration API with `RemoteClient`, Docker deployment, and hosted workspace data. The desktop switches between its local workspace and a server from Settings → Server ([ADR-0053](docs/ADR/0053-desktop-server-mode.md)), where it also manages the roster and invitations and can join a team through an invitation code with no account yet ([ADR-0066](docs/ADR/0066-invites-as-account-credentials.md)); agent turns still execute in the desktop's process unless the server is configured with the four `COWBOT_SERVER_LLM_*` variables to answer channel turns itself ([ADR-0055](docs/ADR/0055-server-side-turn-execution.md)).

## Choosing a setup

| Goal | How to start | What to check |
| --- | --- | --- |
| Try a coding team on one computer | [Install the desktop app](docs/USER_GUIDE.md#install) and give a planner, coder and reviewer a small test task. | Local work needs no CowBot account. Cloud models may charge for requests. |
| Keep model requests on your machine | [Connect a model](docs/USER_GUIDE.md#connect-a-model) using Ollama with OpenAI Chat and `http://localhost:11434/v1`. | Select a locally installed model for each role. Review any tools or integrations that use the network. |
| Review changes before execution | Choose Manual approval and try a file write in a disposable project. | Inspect the decision in the audit log. Use version control for restoring files. |
| Share a workspace | Follow the [Docker Compose guide](docs/SERVER.md#running-with-docker-compose) and [invite members](docs/SERVER.md#adding-people). | You operate the server and pay for hosting and any external model usage. |

## What works today

| Capability | Available now |
| --- | --- |
| Agent crews | Roles, goals, backstories, tool-calling loops, and sequential workflows with context chaining |
| Assignment runtime | Task trees, run groups, lifecycle event logs, budgets, stall guards, restart reconciliation, and a scheduler with wake/re-entry and cross-root concurrency |
| Local persistence | Embedded SQLite migrations and repositories for workspaces, channels, agents, tasks, assignments, approvals, audit events, conversations and context, notes, memory entries and settings with an FTS5 index, per-call token usage, permission rules, and task worktrees |
| Collaboration services | Idempotent local owner/workspace bootstrap; channel and message persistence connected to the event bus; agent direct conversations provisioned per agent; user-created single-agent and group conversations with independent append-only context branches and a header context meter; `@Agent` mentions that turn a message into an assignment-backed answer in the channel; participant-scoped group routing with an opt-in model router and default responder |
| Self-hosted server | Optional `cowbot-server` with Argon2id accounts, hashed bearer sessions, workspace roles and invitations, channels, messages, tasks, approvals, audit, API tokens, a workspace-scoped WebSocket stream, hosted memory/conversation/preview/snapshot/template/package surfaces, and `RemoteClient`; Dockerfile and Compose with Caddy |
| Context management | Per-call token usage with cache hit/miss fields, conversation cache hit rate, manual compaction, optional automatic compaction at a configurable threshold, and a colored stacked context bar with memory and auto-compact-buffer segments |
| Memory and notes | Workspace and conversation notes plus memory entries scoped to the workspace, an agent, a conversation, or one agent in one conversation; deterministic budgeted FTS5 recall for conversation turns, direct conversations, and task executions; an approval-gated `remember` tool; opt-in reviewed extraction; Settings → Memory, a conversation note editor, and "Remember this message" |
| CLI | `init`, `run`, `tools`, `export`, `import`, `channel`, `message`, and `memory`, with optional `cowbot.toml` configuration, `--channel`/`--concurrency` for runs, and `message post --wait` to let mentioned agents answer |
| Agent and team templates | Built-in JSON templates, validation, template management, and `.cowtemplate` import/export |
| Desktop shell | First-run onboarding with a built-in main agent named CowBot (created automatically and renameable, with a first-chat naming prompt) that can create channels, start teams, and queue tasks through desktop workspace tools; an optional device-local `bot` tag beside agent names for team workspaces; a conversation-first React shell with searchable agent contacts, direct conversations that need no mention, user-created single and group conversations with a colored context bar and compaction controls, group channels with mention-driven replies and a per-channel approval policy, right-click channel and conversation management (pin, rename, delete, clear history/context), agent editing (name, role, tools), Markdown and sandboxed HTML artifact rendering, task creation and history, run history and tool calls, cancellation, approval decisions with tool arguments and risk, workspace permission rules, session decisions, Plan mode with approve-to-continue, a Bypass Critical tri-state, a source-filtered audit view, task worktrees and background task cards, crew execution from a task, Settings → Memory with pending review, workspace creation/export/import/switching, a default model with switchable connections, a thirteen-language interface (English, Simplified and Traditional Chinese, French, German, Hindi, Indonesian, Italian, Japanese, Korean, Brazilian Portuguese, and Latin American and European Spanish) with a language picker and account menu, background residency from a system tray with close-to-tray, a quit that refuses to drop running work, and notifications for a settled run or a waiting approval while hidden, and automatic update checks with in-app installation via Tauri |
| Desktop installers | Unsigned NSIS/MSI, universal DMG, and deb/AppImage builds from the release workflow, plus signed updater artifacts and a `latest.json` manifest |
| Tools | Subprocess execution and file operations with execution timeouts and output limits |
| Permission modes | The user chooses the mode per conversation or task — five modes (Auto / Manual / Accept edits / Plan / Bypass permissions) — with static risk classification, workspace allow / ask / deny rules, session decisions, plan artifacts with approve-to-continue, a Bypass Critical tri-state, pending approvals, and source-attributed audit records. A mode decides when a call asks for confirmation; it is orthogonal to worktrees, which give a session its own checkout and branch for isolation and parallel work |
| Git worktrees | Settings → Projects registers device-local repositories; a task can run in a per-task `cowbot/<slug>` worktree with rooted tools, branch/diff/discard actions, run groups, sidebar background cards, and a Background panel. A worktree is a protection and parallel-multitasking mechanism: it never presets a permission mode, and a user or agent may enable one for a single session manually or automatically |
| Workspace packages | `.cowpkg` export and verified import with SHA-256 checksums, including notes and memory with redaction, via the CLI and desktop |
| Model providers | OpenAI Chat Completions, Anthropic Messages, and OpenAI Responses endpoints, including DeepSeek, Ollama, OpenRouter, and Claude Code-compatible relays; one default model separate from connections, model listing and discovery, per-model context windows, several models per provider, per-conversation model scope, and mock providers for offline testing |

**Phase 1 complete:** milestones 1.1–1.7 are implemented. The local client and Tauri desktop shell cover agent direct conversations, user-created single and group conversations with independent context branches and a context meter, group channels, tasks, approval rules and session decisions, Plan mode with approve-to-continue, a Bypass Critical tri-state, source-filtered audit, per-task git worktrees with background task cards, agent memory with shared notes and reviewed extraction, and settings, the assignment scheduler with cross-root concurrency, CLI configuration with `cowbot.toml` and channel/message/memory commands, vendor-first model providers with endpoint model discovery across three API protocols, desktop-initiated crew execution, first-run onboarding, workspace creation and switching, `.cowpkg` export/import through both the CLI and desktop, and signed in-app updates delivered through GitHub Releases. Every LLM completion records normalized token usage, including cache hit/miss fields. The release workflow produces unsigned Windows, macOS, and Linux installers. The [user guide](docs/USER_GUIDE.md) covers installation, model setup, workspaces, tasks, approvals, updates, and troubleshooting. Operating-system code signing remains follow-up work. Phase 2 milestones 2.1–2.5 are implemented, along with the desktop member and invitation panels, a server-run turn that streams and can be stopped, and a resident tray shell; the open work is a per-workspace model provider table and the remaining concurrency and orchestration gaps in the [roadmap](docs/ROADMAP.md).

## Naming and compatibility

**CowBot** is the product and software name. The executable is `cowbot`, the desktop bundle and window use CowBot, local storage defaults to `cowbot.db`, and the database environment variable is `COWBOT_DB`.

The CLI rename is a clean break: it no longer reads `COWAI_DB` or falls back to `cowai.db`. Rename an existing database (`mv cowai.db cowbot.db`) or pass `--db`. The desktop application copies a database from the previous `com.cowai.desktop` app-data directory on first launch, so existing desktop data is preserved automatically.

## Install

Desktop installers are built by the [release workflow](.github/workflows/release.yml) and published on the [Releases](https://github.com/BerryUIKI/CowBot/releases) page when a maintainer publishes a version. Each tag run fills one draft release and nothing is published automatically:

- **Windows:** NSIS `.exe` and `.msi`
- **macOS:** universal `.dmg` for Apple Silicon and Intel
- **Linux:** `.deb` and `.AppImage`

Builds are unsigned: macOS may require allowing the app in System Settings, and Windows may show a SmartScreen prompt. See [ADR-0014](docs/ADR/0014-desktop-release-builds.md) for the release policy. Until a release is published, build from source with the quick start below.

To run CowBot as a self-hosted team server instead, see the [server operations guide](docs/SERVER.md) and the Docker/Compose files under `deploy/`.

From 0.1.2 onward, CowBot checks GitHub Releases at launch and can download and install signed updates from **Settings → About**. Users upgrading from 0.1.1 or earlier must install 0.1.2 manually once. See [ADR-0018](docs/ADR/0018-desktop-auto-updates.md) and the [user guide](docs/USER_GUIDE.md#updates).

## Quick start

Install the [Rust toolchain](https://rustup.rs/), then build from `main`, the trunk:

```bash
git clone https://github.com/BerryUIKI/CowBot.git CowBot
cd CowBot
cargo build --workspace --locked
```

### Initialize local storage

```sh
cargo run -p cowbot-cli -- init --db cowbot.db
```

Both `init` and `run` migrate SQLite, bootstrap the local workspace, and reconcile interrupted assignments and approvals. Database selection is `--db`, then `COWBOT_DB`, then `db` in `cowbot.toml`, then `cowbot.db` in the current directory. Runs persist tasks, assignments, tool calls, approvals, and audit records.

### Configure once with `cowbot.toml`

The CLI reads an optional `cowbot.toml` from the working directory. Pass
`--config <path>` or set `COWBOT_CONFIG` to use another file:

```toml
db = "cowbot.db"
model = "gpt-4o"
base_url = "https://api.openai.com/v1"
approval = "ask"       # ask | accept-edits | safe-auto | plan-only | trusted
concurrency = 4        # cross-root concurrency limit
```

Command-line flags and environment variables override the file. API keys are
never read from the file; keep them in `OPENAI_API_KEY`.

### Try an agent crew offline

The mock provider runs without an API key. It echoes mock deliverables through the three-task pipeline; it does not implement the requested program. Dry runs still initialize storage and record run history:

```bash
cargo run -p cowbot-cli -- run \
  --task "Plan a REST API for a task tracker" \
  --dry-run
```

### Connect a model

With an OpenAI API key, run a task against a live model:

```bash
export OPENAI_API_KEY="your-api-key"
cargo run -p cowbot-cli -- run \
  --task "Implement a snake game in Python" \
  --model gpt-4o
```

For a local Ollama endpoint, use an installed model:

```bash
cargo run -p cowbot-cli -- run \
  --task "Analyze log files" \
  --base-url "http://localhost:11434/v1" \
  --model "llama3"
```

These examples use a POSIX shell. In PowerShell, set the key with `$env:OPENAI_API_KEY = "your-api-key"` and put each `cargo run` command on one line.

### Explore the CLI

```bash
cargo run -p cowbot-cli -- --help
cargo run -p cowbot-cli -- tools
cargo run -p cowbot-cli -- channel create --name general --topic "General"
cargo run -p cowbot-cli -- channel list
cargo run -p cowbot-cli -- message post --channel <id> --content "Starting the run"
cargo run -p cowbot-cli -- message list --channel <id>
```

`run --channel <id>` stores the crew's tasks in that channel, and
`run --concurrency <n>` overrides the cross-root concurrency limit for one
invocation.

### Move a workspace between installations

Workspaces travel as `.cowpkg` packages — verified ZIP archives that never carry
credentials:

```bash
cargo run -p cowbot-cli -- export --output my-workspace.cowpkg --db cowbot.db
cargo run -p cowbot-cli -- import --input my-workspace.cowpkg --db other.db
```

Import always creates a new workspace named `<original> (imported)`; existing
workspaces are never modified or merged. See [the package format](docs/PACKAGE_FORMAT.md).

### Approval policies and execution boundaries

`run --approval <ask|accept-edits|safe-auto|plan-only|trusted>` defaults to `ask`. Approval requests prompt `y/N` and decisions are persisted with the session user. Non-interactive callers should choose a policy deliberately; `ask` can wait for input, EOF rejects, and requests can time out. See [ADR 0003](docs/ADR/0003-risk-classification-and-approval.md) and [ADR 0008](docs/ADR/0008-cli-and-local-execution.md) for policy and execution semantics.

The subprocess backend runs host commands with the current user's permissions. Approval policies, timeouts, and output limits do not provide OS isolation or filesystem containment. Treat model-generated commands as untrusted; see [Security](SECURITY.md).

### Try the desktop shell

```sh
cd desktop
pnpm install
pnpm run tauri dev
```

Install Node.js 22.13+, pnpm, and the platform's Tauri native prerequisites first; see [Desktop setup](desktop/README.md). Desktop data is stored in the app-data directory, separate from the CLI's default database. The shell supports agent conversations, group channels with pin/rename/delete and history management, task creation, crew execution, approvals, model providers, agent memory and notes, workspace export/import with local workspace switching, background residency in the system tray, and update checks with in-app installation; installers come from the release workflow.

## Architecture

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/architecture.svg">
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/architecture-light.svg">
    <img src="docs/assets/architecture-light.svg" alt="Current runtime: CLI and desktop use cowbot-client, the self-hosted server serves the collaboration API, and services persist state and coordinate approvals and agents." width="100%">
  </picture>
</p>

Sixteen focused crates keep the domain model, runtime, application services, and messaging adapters separate:

| Crate | Responsibility |
| --- | --- |
| [`cowbot-core`](crates/cowbot-core) | Domain models, assignments, tools, and events |
| [`cowbot-bus`](crates/cowbot-bus) | Tokio broadcast event bus and in-memory event history |
| [`cowbot-tools`](crates/cowbot-tools) | Tool registry, subprocess sandbox, and file tools |
| [`cowbot-llm`](crates/cowbot-llm) | OpenAI, Anthropic, and Responses clients plus mock providers |
| [`cowbot-agent`](crates/cowbot-agent) | Agent execution loops, roles, and crew orchestration |
| [`cowbot-store`](crates/cowbot-store) | SQLite migrations, persistence, and repositories |
| [`cowbot-client`](crates/cowbot-client) | Transport-neutral client and local backend shared by CLI and desktop |
| [`cowbot-package`](crates/cowbot-package) | `.cowpkg` workspace packages with checksums and verified import |
| [`cowbot-service`](crates/cowbot-service) | Local bootstrap, collaboration, templates, and assignment services |
| [`cowbot-server`](crates/cowbot-server) | Self-hosted HTTP/WebSocket server, accounts, roles, and the collaboration API |
| [`cowbot-integrations`](crates/cowbot-integrations) | Shared IM adapter layer: inbound ingest, outbound mirroring, approvals, and attachments |
| [`cowbot-mattermost`](crates/cowbot-mattermost) | Mattermost WebSocket integration adapter |
| [`cowbot-telegram`](crates/cowbot-telegram) | Telegram Bot API integration adapter |
| [`cowbot-slack`](crates/cowbot-slack) | Slack Socket Mode integration adapter |
| [`cowbot-feishu`](crates/cowbot-feishu) | Feishu long-connection integration adapter |
| [`cowbot-cli`](crates/cowbot-cli) | The `cowbot` command-line interface |

Read the [functional and system architecture](docs/ARCHITECTURE.md) for the desktop and server boundaries.

## Workspace concept

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/workspace-concept.svg">
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/workspace-concept-light.svg">
    <img src="docs/assets/workspace-concept-light.svg" alt="Illustrative CowBot workspace with channels, task progress, and approval cards." width="100%">
  </picture>
</p>

**Illustrative SVG, not an application screenshot.** It visualizes the collaboration-first direction. The current shell already shows agent conversations, group channels, tasks, approvals, and settings, and can start crew execution from a task; this exact layout is not implemented.

## Documentation

Start with the [documentation index](docs/README.md), [developer guide](docs/DEVELOPMENT.md), [contribution guide](CONTRIBUTING.md), and [collaboration workflow](docs/COLLABORATION.md).

| Guide | Purpose |
| --- | --- |
| [Product requirements](docs/PRD.md) | Users, workflows, and product scope |
| [Architecture](docs/ARCHITECTURE.md) | Functional domains and system design |
| [Roadmap](docs/ROADMAP.md) | Local MVP → self-hosted teams → ecosystem extensions |
| [Limitations](docs/LIMITATIONS.md) | What works, what does not, and deliberate surprises |
| [Security](SECURITY.md) | Assets, trust boundaries, known gaps, and an operator checklist |
| [Provider capabilities](docs/PROVIDER_CAPABILITIES.md) | Protocol matrix across Chat Completions, Messages, and Responses |
| [Architecture decisions](docs/ADR) | Recorded design decisions and tradeoffs |
| [Template format](docs/TEMPLATE_FORMAT.md) | Agent and team template schema |
| [Design references](docs/REFERENCES.md) | External references informing the platform |
| [Server deployment](docs/SERVER.md) | Self-hosted team mode: configuration, Docker Compose, backup, and tokens |
| [Brand assets](assets/README.md) | Canonical icon, exports, and asset maintenance |

## Development

Run the workspace quality checks before submitting code changes:

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Keep contributions small and focused. Create a short-lived branch from `main` using `feature/<name>` and open pull requests against `main`; `main` is the trunk and every release is a tag cut from it. Repository documentation, code, and commit messages use English. See [CLAUDE.md](CLAUDE.md) for development conventions.

Report reproducible bugs and discuss proposals through [GitHub Issues](https://github.com/BerryUIKI/CowBot/issues). Follow the [Code of Conduct](CODE_OF_CONDUCT.md); use [Security](SECURITY.md) for vulnerability reporting. Maintainers can use the [release checklist](docs/RELEASING.md).

## License

CowBot is licensed under the [Apache License, Version 2.0](LICENSE). All sixteen workspace crates and the standalone desktop package declare Apache-2.0. Third-party dependencies retain their own licenses.

## Author

Created by [Berry Wahlberg / BerryUIKI](https://berryuiki.com/). Project notes and current status: [berryuiki.com/en/research/cowbot/](https://berryuiki.com/en/research/cowbot/).
