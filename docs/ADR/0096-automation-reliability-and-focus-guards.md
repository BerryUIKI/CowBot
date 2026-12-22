# ADR-0096: Automation run reliability, delivery retry, and desktop focus guards

- **Status**: Accepted
- **Date**: 2026-12-23
- **Discussion**: Bug issues #367–#378 fixed on `feature/audit-bugfixes`
- **Supersedes**: None
- **Related**: [ADR-0025](0025-migrations-and-checksums.md), [ADR-0040](0040-generated-desktop-types.md), [ADR-0045](0045-remote-client.md), [ADR-0067](0067-server-run-turn-cancel.md), [ADR-0089](0089-one-runtime-per-window.md), [ADR-0090](0090-scheduled-automations.md), [ADR-0095](0095-source-ratchets-and-splits.md)

## Context

A port of the unmerged automation/profile fixes and a source audit left twelve
open defects (#367–#378) in the automation runtime, the desktop process shell,
and two shared UI primitives:

- Automations could double-run a due slot, overwrite a concurrent pause or
  edit, leave a whole batch marked `running` after one row's claim failed,
  and skip normal ticks when the missed-run grace was zero.
- A run that completed its agent work but failed to post the channel message
  kept `outcome = ran` with no record of the delivery failure and no way to
  retry the post without re-running the agent (#375).
- Run history stayed on `running` in the open panel, had no link to the task,
  and the precheck controls did not show which shell runs a command or allow
  trying a precheck alone (#367, #374).
- Add-automation was offered while assignees were still loading, and the UI
  did not distinguish loading, an empty team, and a failed request (#376).
- `Modal` set initial focus but let Tab escape to the page and did not restore
  the opener; `SelectMenu` moved a numeric index without scrolling the active
  option into view or announcing it via `aria-activedescendant` (#377).
- A failed `.cowpkg` export replacement deleted the previous backup (#378).
- Quit/restart guards only saw the current window's runs, profile opens had no
  atomic check, and a reused window label could revive the old profile's
  background tasks (#368–#370).

## Decision

### 1. Automation runtime and profile guards

- `Store::advance_automation` claims a due automation conditionally and
  `Store::update_automation` takes the expected revision so a concurrent pause
  or edit is not overwritten (issue #371).
- A failed claim on one automation is isolated to that row; the rest of the
  batch proceeds and only claimed rows are marked `running` (#372).
- `MIN_MISSED_RUN_GRACE_MINUTES` is 1 in `cowbot-core`; validation and the form
  both refuse `0`, so a normal polling delay is never treated as missed (#373).
- `Store::finish_interrupted_automation_runs` marks runs left `running` by a
  previous process as failed with a detail line. The desktop calls it before
  opening a profile (`LocalClient::reconcile_automation_runs`), and the server
  calls it once at startup after `Store::migrate` (#370, #374).
- `Sessions` tracks per-profile dispatch guards (`begin_dispatch`) and runs the
  local automation ticker through a `Weak<LocalClient>` with a label check so
  a reused label never revives old background work (#368). Profile opens and
  startup window restoration share one async `opening` mutex and recheck the
  database before allocating a label (#369).
- Quit, restart, and workspace switch checks (`ensure_idle`, `restart_if_idle`,
  `ensure_no_running_tasks`) call `shell::work_in_flight`, which spans every
  window in the process, including detached automation dispatch, and
  `quit_app(force)` returns whether it stopped; the frontend asks only when
  the user must confirm (#370).

### 2. Delivery status and retry (migration 0028)

Migration `0028_automation_delivery.sql` adds `automation_runs.delivery_error`.
`AutomationRun` carries `delivery_error: Option<String>` (serialized only when
present) with `delivery_failed()` and `delivered_message_id()` helpers. When a
successful run's channel post fails, the run keeps `outcome = ran` and stores
the error. `AutomationService::retry_delivery` reads the run's stored task
output (`TaskStatus::Completed { output }`) and posts it again without calling
the agent; success clears `delivery_error` and records the delivered message
id in `detail`, failure updates the error and returns it. It is exposed on the
`Client` trait (`retry_automation_delivery`), the server route
`POST /api/v1/workspaces/{id}/automations/{automation_id}/runs/{run_id}/retry`,
and the Tauri command `retry_automation_delivery`.

### 3. Precheck test and run history

`PrecheckOutcome` moves to `cowbot-core::automation` with `ts(export)` fields
(`success`, `exit_code`, `timed_out`, `output`, `detail`, `shell`);
`precheck_shell_label()` reports `cmd /C` on Windows and `sh -c` elsewhere.
`AutomationService::test_precheck` runs one command in the profile's precheck
directory without scheduling a run; the client trait (`test_automation_precheck`),
server route `POST .../automations/precheck`, and Tauri command
`test_automation_precheck` mirror it. Settings → Automations shows the shell
and a test button whose result names the shell, exit code, and output (#367).

### 4. Desktop UI

- Run history is its own component (`AutomationRunHistory.tsx`), links each row
  with a task id to that task, shows precheck exit code and output for
  `skipped_precheck`, shows a delivery warning with a retry button, and the
  panel polls every 1.5 s while an expanded run is `running` (#374, #375).
- Assignee loading is a three-state model (`loading` / `loaded` / `failed`);
  Add is disabled until a loaded team has at least one agent, a failed request
  offers Retry, and an empty team links to Settings → Team (#376). Form state
  and conversions live in `automationForm.ts`.
- `Modal` marks everything outside the dialog's ancestor chain `inert`, traps
  Tab/Shift+Tab inside the dialog, redirects focus that leaves, and restores
  focus to the opener on unmount. `SelectMenu` scrolls the active option into
  view, exposes `aria-activedescendant`/`aria-controls`, and closes on blur
  outside the menu or on Tab (#377).

### 5. Recoverable package replacement

`commands/package_file.rs::replace_package_file` writes a temporary sibling,
moves an existing destination to a backup name, renames the temporary file,
and restores the backup if the final rename fails. A failed replacement never
deletes the previous bytes; tests inject a forced rename failure (#378).

## Alternatives considered

- **Re-running the agent to retry delivery**: expensive and non-deterministic;
  the completed task output is already persisted.
- **Deleting the old package before rename (previous behavior)**: not
  recoverable when the rename fails, especially on Windows.
- **Per-window quit checks only**: another window or a detached automation can
  still be running, so the check must span the process.
- **Platform-specific atomic replace APIs**: `ReplaceFileW`/`renameat2` vary by
  target and cannot be forced to fail in a portable test; backup-then-restore
  keeps the logic testable and recoverable everywhere.

## Consequences

- One new migration (`0028`); the next migration number is `0029`.
- `AutomationRun` gains an optional field and `PrecheckOutcome` is exported in
  the generated desktop types (ADR-0040), so the desktop build must regenerate
  `desktop/src/generated`.
- Resolving `delivery_error` is a per-run retry, not an automatic re-delivery;
  if the task row is gone the retry reports that no output exists.
- The source ratchet (ADR-0095) stays green: new behavior was split into child
  modules (`local/automations.rs`, `remote/credit.rs`, `commands/automations.rs`,
  `commands/app_guards.rs`, `commands/package_file.rs`, `commands/payloads.rs`,
  `sessions/tests.rs`, `automations/tests.rs`, `AutomationRunHistory.tsx`,
  `automationForm.ts`, `apiAutomations.ts`, `automation.css`) without raising
  any cap or pin.
- The next ADR number is `0097`.
