# ADR-0092: Worktree environment preparation

- **Status**: Accepted
- **Date**: 2026-12-20
- **Discussion**: P4.3 of [P4 — Orca-derived patterns](../plans/P4-orca-patterns.md)
- **Supersedes**: None
- **Related**: [ADR-0031](0031-task-worktrees-and-background-cards.md)

## Context

[ADR-0031](0031-task-worktrees-and-background-cards.md) creates a clean git
checkout per task at `<repo>/.cowbot/worktrees/<slug>` on `cowbot/<slug>`.
A clean checkout is isolated but not ready to work: `node_modules`, caches,
and ignored local configuration such as `.env` are missing, so every task
starts by reinstalling or re-creating them by hand. Worktree tasks also have
no way to say where they stand without the user opening the chat, and there
is no hook for repository-specific setup (install dependencies, copy a
template, warm a build cache) or archive (export logs, stop a service) around
a checkout's lifetime.

A conversation can also be run in an isolated worktree, but only as a per-task
opt-in. The P4.3 stream adds per-conversation/session scope — a user or an
agent may turn a worktree on for one conversation — and must keep worktrees
orthogonal to permission modes: an isolated checkout is a protection and
parallel-multitasking mechanism and never presets or changes how approvals
are asked for.

## Decision

### 1. Repository configuration (`cowbot.yaml`) and device overrides

A repository may carry a `worktree:` section in `cowbot.yaml` at its root:

```yaml
worktree:
  shared_dirs:
    - node_modules
  setup: npm ci
  archive: npm run clean
  setup_timeout_seconds: 300
  archive_timeout_seconds: 300
```

`cowbot-core::worktree` defines `WorktreeRepoConfig`, its parser
(`parse_worktree_repo_config` / `load_worktree_repo_config`), and the path
normalizer `normalize_worktree_relative_path`. A missing or blank file is the
default config; malformed YAML is a configuration error that names
`cowbot.yaml`. Only literal relative paths are accepted: absolute paths, `~`,
`..` segments, negation, globs, and brace patterns are dropped.

On the desktop, each registered project in `config.json` gains device-local
overrides (`worktree_shared_dirs`, `worktree_setup`, `worktree_archive`),
edited in Settings → Projects (`ProjectWorktreeConfig`). The service merges
them over the repository config: user shared dirs append to the repo list
(deduplicated), and a non-empty user script or timeout replaces the repo value.
The overrides never travel in a `.cowpkg` package (ADR-0031).

### 2. Shared directories

For every entry in the merged `shared_dirs` list, preparation checks that the
path exists in the main checkout and is both git-ignored and untracked there.
Tracked paths, tracked files, and missing paths are skipped. An eligible
directory is cloned into the new worktree — `cp -cR` (APFS clone) when
available on macOS, falling back to `cp -R` and then to copying — or symlinked
when cloning fails. A shared directory is a clone or link, never a move, and
the main checkout is untouched.

Ancestor directories of a nested shared path are appended to the new
worktree's `.git/info/exclude` so copies do not appear as untracked changes.

### 3. Included ignored files (`.worktreeinclude`)

A repository may carry `.worktreeinclude` at its root: one literal relative
path per line (`parse_worktree_include` / `load_worktree_include`). Blank
lines and `#` comments are ignored; globs, absolute paths, and escaping paths
are skipped; duplicates collapse. Each listed path that exists in the main
checkout and is git-ignored and untracked there is **copied** (not linked)
into the new worktree — files such as `.env` or `.vscode/settings.json` are
private to the checkout. The copied paths and their nested ancestors are
added to the worktree's `.git/info/exclude`.

### 4. Setup and archive scripts

`worktree.setup` runs in the new worktree during preparation after the
shared/included paths are in place. `worktree.archive` runs in the existing
worktree before `discard` removes it. Both run through `sh -c` on Unix and
`cmd /C` on Windows with the configured timeout (default 300 seconds); output
is combined and capped at `WORKTREE_SCRIPT_OUTPUT_LIMIT` (4,000 characters).
Each run is stored on the worktree record as `WorktreeScriptRun { command,
success, exit_code, timed_out, output }` in `TaskWorktree.setup` and
`TaskWorktree.archive`, so Task detail shows whether the script ran and its
output.

A failed or timed-out setup script removes the freshly created checkout and
branch and keeps the record `Requested` with the failed run recorded; the
error names the setup failure. A later `prepare` retries. An invalid
`cowbot.yaml` likewise cleans up the checkout and returns the configuration
error. An archive script failure is recorded but does not block discard.

Scripts run with the local user's environment and the worktree as working
directory. They are not sandboxed further than the checkout they run in, and
they never touch the conversation's or task's permission mode.

### 5. Worktree status comment

`TaskWorktree` gains `status_comment: Option<String>`, trimmed and limited to
`WORKTREE_STATUS_COMMENT_LIMIT` (280) characters; an empty value clears it.
`WorktreeService::set_status_comment` persists it and publishes
`EventPayload::WorktreeUpdated` with the latest comment so sidebar cards
refresh without reopening the chat. The desktop exposes
`set_task_worktree_status_comment` and an inline editor on Task detail; the
background task card and the Background inspector show the comment in place
of the activity line when present.

Inside the agent runtime, the scheduler registers and offers the read-only
`worktree_status` tool (`WorktreeStatusTool`, risk `worktree.status`,
ReadOnly) only while a worktree record exists for the turn's owner task. A
conversation turn resolves the owner from `conversation_settings.worktree_task_id`
at call time, so enabling a worktree later in the session still finds the
checkout. The tool only updates the local record.

### 6. Per-conversation worktree enablement

`ConversationSettings` gains `worktree_enabled`, `worktree_project_id`, and
`worktree_task_id`. Enabling is possible three ways:

- At creation: `NewConversation.worktree_project_id` /
  `create_group_in_worktree`, or the device-local project picker in the New
  conversation form (desktop).
- In Context settings: the desktop conversation context panel writes
  `worktree_enabled` / `worktree_project_id` through `update_conversation_settings`.
- From the agent or user: `WorktreeService::enable_for_conversation(channel,
  project)` validates the conversation and a registered project, sets the
  fields, and refuses switching projects while an existing worktree is live.
  The profile-granted `enable_worktree` tool (`EnableWorktreeTool`, risk
  `worktree.enable`, High) wraps this for the bound conversation; the scheduler
  replaces the catalogue stub with the conversation-bound instance only when
  the participant's profile lists `enable_worktree` and the task belongs to a
  conversation.

On the first turn of an enabled conversation, `ConversationService::reply`
calls `prepare_worktree`: it creates a hidden owner task
(`TaskSource::ConversationWorktree`, which `is_turn()` hides from task lists
and the desktop overview), stores it in `worktree_task_id`, and calls
`prepare_conversation`. The owner task's worktree record is reused by later
turns; preparation errors post a system notice in the conversation and fail
the turn. When the record is `Ready`, the platform context gains
`worktree_checkout_note` (path, branch, base branch, and the instruction to
keep the main checkout untouched), which is included in the system prompt,
previews, and assembled messages. The scheduler roots the agent's
`execute_code`, `read_file`, and `write_file` tools at the checkout
(`rooted_worktree_tools`), leaving workspace tools untouched.

Enablement changes only the worktree settings of the conversation. The
conversation's mode, approval level, and permission rules are unchanged:
worktrees and permission modes stay orthogonal, and no full-autonomy launch
flags are pre-applied.

### 7. Persistence

Migration `0026_worktree_environment_preparation.sql` adds `status_comment`,
`setup_script`, and `archive_script` to `task_worktrees`, and
`worktree_enabled`, `worktree_project_id`, and `worktree_task_id` to
`conversation_settings`. The migration is additive; older records default to
no comment, no script runs, and worktrees off. Worktree state is local to the
machine and is not exported.

## Alternatives considered

- **Link all shared directories with symlinks.** Symlinks into the main
  checkout are cheap and let installs share a cache, but tools that resolve
  real paths and write build artifacts can mutate the main checkout or cross
  filesystem boundaries. Cloning (APFS clone where available) gives each
  worktree an independent copy at near-zero cost; symlink remains the fallback
  when cloning fails.
- **Copy included paths by reference or link them.** `.worktreeinclude` names
  secrets and local editor settings that a task may edit; copies keep the main
  checkout's local configuration intact and avoid two checkouts racing on one
  file.
- **Run setup scripts through the approval sandbox.** Setup runs before the
  first turn, with no human present to approve it, and is repository-supplied
  just like the build tooling the agent later runs. It is opt-in configuration
  in the checkout; the conversation's permission mode governs the agent's
  tools afterward. Tying setup to approvals would either block every first
  turn or silently grant approvals, so it stays outside that mechanism.
- **Store the conversation worktree on the conversation row only.** The
  existing worktree record is keyed by task; a hidden owner task lets the
  conversation reuse the same record, diff, discard, and reconciliation paths
  without a parallel schema.
- **Pre-apply full-autonomy flags inside worktrees.** Explicitly rejected:
  isolation is not a permission grant.

## Consequences

- New worktrees can start ready to work when a repository declares its shared
  directories, included files, or scripts; without configuration the behavior
  is the unchanged clean checkout.
- Every preparation step that fails cleans up the newly created checkout and
  branch, and leaves the record `Requested` with any failed script run kept
  for display.
- The desktop exposes the configuration in Settings → Projects, the status
  comment editor on Task detail and background cards, and project selection
  for conversations; the server forwards the new conversation fields and
  returns `local_only` errors for worktree operations, as before.
- The new `WorktreeScriptRun` type and updated `TaskWorktree`,
  `ConversationSettings`, `ConversationSettingsUpdate`, and `TaskSource`
  discriminants are generated into `desktop/src/generated` (ADR-0040).
- Scripts are local and unsandboxed besides their working directory; a
  repository's `cowbot.yaml` is trusted only as far as the user opens that
  repository. Archive scripts are best-effort before discard and cannot block
  removal indefinitely beyond their timeout.
- `.worktreeinclude`, `cowbot.yaml`, and shared dirs apply to both task
  worktrees and conversation worktrees. Existing local databases are
  upgraded forward-only by migration `0026`.
