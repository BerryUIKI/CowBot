# 0090: Scheduled automations run on the assignment tree

- Status: Accepted
- Date: 2026-12-16
- Discussion: P4.1 of [the Orca-derived patterns plan](../plans/P4-orca-patterns.md)
- Supersedes: None

## Context

CowBot can run work the user or an agent asks for, but nothing creates work on
a clock or when an external chat event arrives. The assignment runtime already
carries the guarantees recurring work needs — per-root budgets, the stall
guard, restart reconciliation, approval gating, usage rows, and audit — and
`AssignmentScheduler::enqueue` is the one path every root assignment takes.

Orca's automations show the shape people expect: a named automation with a
trigger, a prompt, an optional precheck shell command that decides whether
there is anything to do, run history, paused creation, missed-run grace, and a
timezone. Its runs start a terminal session, which CowBot does not have; its
equivalent unit of work is a task on the assignment tree.

## Decision

### 1. One automation record, two trigger shapes

An `Automation` holds a name, a prompt, the assignee agent, an optional channel,
an optional schedule, an optional connector-event trigger, an optional precheck,
the permission mode (`ApprovalLevel`), the missed-run grace in minutes, and an
`enabled` flag. At least one trigger must be set.

- **Schedule** — a canonical five-field cron expression or a bounded RRULE
  (`FREQ=HOURLY|DAILY|WEEKLY`, `BYDAY` for weekly only, `BYHOUR` for daily and
  weekly, `BYMINUTE`; every other part is refused), plus an IANA timezone. The
  four presets (`hourly`, `daily`, `weekdays`, `weekly`) are builders for that
  same RRULE form, so the stored value has one grammar and one evaluator.
  Occurrences are computed in the named zone so a wall-clock time survives DST:
  an ambiguous fall-back time fires once on its first pass, and a time skipped
  by spring-forward fires at the first later valid instant. A schedule that can
  never occur (for example February 30) is refused at save time.
- **Connector event** — `message` (any non-bot inbound message that reaches a
  bound channel) or `mention` (a message that addresses the bot), optionally
  narrowed to one platform kind. The inbound pipeline already drops bot echoes,
  unbound conversations, and duplicates; it invokes a hook after a message is
  stored. P4.2 will add the asker list on top of that hook boundary.

Automation state is workspace data (`0024_automations.sql`). It is not
included in `.cowpkg` packages in this phase: an exported precheck is a shell
command the importing device would run, and the review-before-import path for
precheck-bearing automations belongs with P4.5.

### 2. Every run is a root assignment

A run creates a `Task` (`source = TaskSource::Automation`, visible in the task
list as work rather than a turn, titled with the automation's name) and
enqueues one root assignment through `AssignmentScheduler::enqueue` with
`AssignmentOrigin::Routine`. The requester is the account that created the
automation (`AssignmentRequester::User(created_by)`), so approval cards and
billing point at a real person. Budgets, the stall guard, restart
reconciliation, approvals, usage, and audit are therefore the same mechanisms
as any other task, with no automation-specific copy.

The scheduler needs a provider and tools, which belong to the runtime that
hosts the automation rather than to the database:

- the server runs scheduled and event-triggered automations with the
  deployment's configured provider and rooted tools (`TurnExecutor`);
- the desktop runs local-profile automations with the window's active model
  provider and its tool registry, while the app is open;
- `cowbot-service` owns validation, due calculation, precheck, run rows, and
  lifecycle, and takes an `AutomationHost` for the actual execution.

### 3. Precheck is a bounded shell command

A precheck is `{ command, timeout_seconds }` with a 60-second default. It runs
only before a scheduled attempt, in a shell (`sh -c`, or `cmd /C` on Windows),
with the host's working directory (the server workspace directory, or the
profile's database folder locally). Exit 0 continues; a non-zero exit, a spawn
failure, or a timeout records `skipped_precheck` with the exit code and a
bounded tail of the output. A manual "Run now" and a connector-event run
bypass the precheck, matching Orca's behaviour: an event already states that
there is something to do.

### 4. Run history records every attempt

Each attempt writes an `AutomationRun` row: id, automation, trigger
(`scheduled`, `event`, `manual`), `scheduled_for`, outcome, optional task id,
detail, precheck exit code and output, and start/finish timestamps. Outcomes
are `running` while the row is in flight and then one of:

- `ran` — the task completed (the output is stored on the task, and posted to
  the automation's channel when one is set);
- `failed` — the scheduler or assignment returned an error;
- `skipped_precheck` — the precheck did not exit 0;
- `skipped_budget` — the requester account has no available credit under an
  enforced credit policy;
- `skipped_missed` — the stored occurrence was older than the automation's
  missed-run grace when the ticker ran.

`scheduled_for` is the stored `next_run_at` occurrence. After a tick processes
an automation, `next_run_at` advances to the next occurrence strictly after
the current time, so downtime produces at most one missed row and a long sleep
does not replay every slot. A manual run writes a row but does not move the
schedule. `last_run_at` records the last attempt that passed the grace check.

On the hosted profile the server reserves the worst-case cost of an automation
run against the creator's wallet before enqueuing and settles it from the
task's recorded LLM usage afterwards, releasing the hold on failure — the same
reserve/settle contract a channel turn uses (ADR-0077). Per-automation quotas
remain out of scope.

### 5. Where the ticker lives

- **Server** — a background loop started with `TurnExecutor` in `main.rs`,
  ticking every 30 seconds over every workspace. It is only started when a
  model provider is configured; a deployment without one stores automations
  but runs none, as with channel turns (ADR-0055).
- **Desktop** — each window whose profile is local starts a loop alongside its
  event forwarder and stops when the window's session disappears. Nothing
  ticks for a server-mode window: the server owns that workspace's clock.
- The CLI manages automation records and history; it is not a daemon.

### 6. Result delivery

When an automation names a channel, the task carries that channel (usage
attribution and memory scope follow it) and a successful run posts the
output to the channel as the assignee's `Sender::Agent` message, so the
existing outbound IM mirror carries it to a bound platform. Without a channel
the output stays on the task, which is visible in the task list and detail.
The assignee's permission mode is the automation's `approval_level`; an
automation never presets a worktree, and approval behaviour is the same mode
every other run uses.

### 7. Surfaces

`Client` gains list/get/create/update/delete for automations, a run-history
read, and a "Run now" that records the row immediately; `LocalClient` uses
`AutomationService`, `RemoteClient` calls the server's authenticated routes
under `/api/v1/workspaces/{id}/automations` (write routes require
`Role::can_write`, reads any member; another workspace's automation reads as
missing). The Tauri commands expose the same; a local "Run now" starts the run
detached with the window's runtime, and a server-mode window triggers the
server route. Settings gains an **Automations** section with the list, an
editor (presets or custom expression, timezone, grace, precheck, permission
mode, enabled) and run history. The `cowbot` CLI gains
`automation list|create|show|toggle|remove|runs|run-now`.

## Alternatives considered

- **A cron crate and a general RRULE crate.** RFC 5545's full grammar is much
  larger than the four presets and one expression the feature needs, and a
  general cron crate would still have to be wrapped for timezone and DST rules.
  A small parser in `cowbot-core` keeps the accepted grammar explicit, testable
  with a fixed clock, and refused parts are named in the error.
- **A separate automation executor.** Running prompts through a parallel
  pipeline would duplicate budgets, approval gates, usage accounting, restart
  reconciliation, and the task detail view. Enqueuing on the assignment tree is
  strictly less code and makes an automation run inspectable like any task.
- **Keeping schedules server-only.** Local profiles are the main way CowBot is
  used; a schedule that only advances in a self-hosted deployment would be a
  missing feature for most users. The ticker is small and shares one service
  behind an `AutomationHost` trait.
- **Per-automation model provider.** The server has one provider from the
  environment (ADR-0055) and a desktop uses its active provider; a per-record
  provider would need a key-at-rest story and a per-workspace provider table,
  both larger prerequisites.

## Consequences

- Automations reuse the assignment runtime without a second execution path;
  the only new runtime pieces are the schedule evaluator, the precheck shell
  runner, and the two small host adapters.
- Local automations run only while the desktop app is open; the missed-run
  grace decides whether a slept-through slot runs once or is recorded as
  `skipped_missed`.
- Connector-event triggers fire only where integrations run (the server), and
  until P4.2 lands the gate is the inbound pipeline's existing bot, binding,
  and dedupe rules.
- `chrono-tz` is added for IANA timezone data; it is the one new dependency.
- Automations are not yet exported in `.cowpkg`, and there is no per-automation
  provider or quota.
