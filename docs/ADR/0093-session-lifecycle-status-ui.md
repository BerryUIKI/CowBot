# ADR-0093: Session lifecycle and status UI

- **Status**: Accepted
- **Date**: 2026-12-21
- **Discussion**: P4.4 of [P4 — Orca-derived patterns](../plans/P4-orca-patterns.md)
- **Supersedes**: None
- **Related**: [ADR-0041](0041-turn-streaming-and-cancellation.md), [ADR-0064](0064-desktop-background-residency.md), [ADR-0065](0065-desktop-notifications.md)

## Context

The desktop already knows what every session is doing from rows it holds:
turns stream on `cowbot-event`, assignments change state on
`AssignmentUpdated`, approvals arrive on `ApprovalRequested`, and a reply is
stored before its terminal event (ADR-0041). None of that reaches the sidebar
as one readable state. The user sees a spinner for the open chat and background
cards for running task groups, but no single answer to "which chats need me,
which are working, what just finished, and what is quiet?". There is no unread
aggregation, no per-session mute, no board view, and system notifications cover
only a settled task and a waiting approval, in English, with the platform's
default sound (ADR-0065).

The P4.4 stream adopts Orca's session lifecycle UI on existing boundaries:
one derived status per session, status glyphs on sidebar rows and the
inspector, a small board grouped by that status, an unread bell with
mark-unread, per-workspace mute, and a custom notification sound, plus
notification coverage for channel replies that arrive while the window is
hidden. It must not add detection machinery, a migration, or a server route:
the status is derived from existing turn, assignment, approval, and message
records and events, and the read markers and mute switches are device-local.

## Decision

### 1. One derived status in `cowbot-core::session_status`

`SessionStatus` is a five-value enum — `working`, `needs_you`, `done`,
`blocked`, `idle` — serialized in snake case. `derive_session_status` takes a
`SessionStatusInput` (whether a turn streams, pending approvals, parked,
running, queued, completed and failed assignments, the latest activity time,
and whether that settle failed) and `now`:

1. **needs_you** wins when a pending approval exists or an assignment is parked
   on `waiting`/`needs_input` — the two states that wait on a person.
2. **working** when a turn streams or an assignment is running or queued.
3. within `SESSION_DONE_GRACE_SECONDS` (120 s) of the latest activity: **blocked**
   when that settle failed or was cancelled, otherwise **done** when any
   assignment completed; after the grace window, or with no activity,
   **idle**.

Only `needs_you` is tinted in the UI: colour means "look here". The module also
holds the shared helpers both the desktop and the notifier use:
`message_marks_unread` (an agent-sender reply), `event_channel` and
`status_after_event` to map an event onto its session and state without a
reload, `count_assignment`, and `effective_muted(workspace_muted,
session_muted)` with `WORKSPACE_MUTE_KEY` (`"*"`).

### 2. Device-local read markers and mutes

The unread bell and mute switch describe one device's view and are not shared
through the server, so they live in `session-state.json` beside `config.json`,
keyed `"<scope>/<channel_id>"` where scope is `"local/<database>"` or
`"server/<workspace>"`. Each entry is `SessionFlags { channel_id, muted,
last_read_at }`; a reply after `last_read_at` is unread, and a missing marker
means every agent reply is unread. A workspace-wide mute is the same flag
stored under the `"*"` channel key. No migration is added — the next migration
number remains `0027`.

Tauri commands expose the state: `get_session_status`, `list_session_statuses`,
`mark_session_read`, `mark_session_unread`, `set_session_muted`,
`get_workspace_muted`, and `set_workspace_muted`. The snapshot folds each
channel's non-turn tasks, their assignments, pending approvals whose task is in
the channel, and the newest message into `SessionStatusInput`;
`SessionStatusView { channel_id, status, unread, muted, updated_at }` is the
wire shape. Mutations persist the flags and emit a partial
`cowbot-session-status` event so every window updates without a round trip.

### 3. Live updates from the existing event stream

The shell's notifier already subscribes to each window's client. It now
forwards a partial `cowbot-session-status` event to its own window for
turn-started, approval, assignment, task-settled, and message-posted events,
deduplicating streamed deltas (they all say "working", which `TurnStarted`
already said) so a reply does not flood the webview. A message-posted event
carries the unread and mute flags as well, so the bell appears while the window
is visible too. The frontend subscribes to `cowbot-session-status` and resyncs
from `list_session_statuses` when a task, approval, channel, or stream-resume
event lands; a local overlay keeps an optimistic status until the snapshot
agrees. A 30-second tick re-derives `done` into `idle` after the grace window
without a backend call.

`openChannel` marks a session read optimistically and posts `mark_session_read`,
and the visible-chat effect marks a streamed-in reply read only while the
window is actually visible and focused, so a hidden window keeps its bell.

### 4. Sidebar, header, inspector, and board

Every sidebar row — agent direct chat, group channel, conversation — shows a
`SessionStatusGlyph` whose dot shape carries the state without colour: a
ring for `needs_you` (the only tinted glyph), a pulsing dot for `working`, a
square tick for `done`, a square for `blocked`, and a hollow dot for `idle`.
An unread reply adds a bell beside the name and a mute adds a muted-speaker
mark. The chat header repeats the open session's glyph and label with the bell
and mute mark; the inspector carries the same line at its top. The row context
menu gains **Mark as unread** / **Mark as read** and **Mute notifications** /
**Unmute notifications**.

A `SessionBoard` view (opened from the sidebar and the title-bar board button,
which also shows the unread count) groups all sessions into **Needs you**,
**Working**, **Done**, and **Idle** columns from the same `SessionStatusView`
map; blocked sessions sort under Done because a failure is a finished attempt
that wants a look rather than a new action, and the board's cards offer open
and mark read/unread. No board state is persisted.

### 5. Notifications, per-workspace mute, and custom sound

`notify.rs` keeps its hidden-and-enabled gate (ADR-0065) and adds agent channel
replies as a third event, with a collapsed and capped preview (`preview_text`,
180 characters) and the channel name in the title. A muted session — its own
flag or嫂 the workspace mute — skips the notification, and a task or approval
whose task belongs to a muted channel is skipped too. The device-local
`notifications_sound` in `config.json` chooses `default`, `silent`, `ping`,
`pop`, or `chime`; `NotificationSound` maps it to the platform sound name
(`NSUserNotificationDefaultSoundName` on macOS, `Default` elsewhere), and
`silent` sends no sound name. Settings → General exposes the sound picker and a
**Mute all notifications in this workspace** switch; the copy is translated in
all thirteen catalogues.

## Alternatives considered

- **Persisting the status in SQLite.** A status column would need a migration
  and a writer on every turn, assignment, and approval transition, and would go
  stale across restarts, devices, and the server's shared database. Deriving it
  from the rows that already exist keeps one source of truth and lets a reload
  recompute it.
- **Deriving status only in the frontend.** The notifier is a separate task in
  the Tauri backend and must decide whether a reply or task is muted before it
  shows anything; deriving in `cowbot-core` gives both sides the same
  precedence and makes the rules unit-testable without a window.
- **Storing read markers and mutes in a new table or `cowbot-service`.** Those
  are per-device view state (a bell is not shared with teammates, and a mute is
  this machine's choice). Keeping them in `session-state.json` beside the
  device config avoids a migration and keeps server mode working without a new
  route.
- **Emitting one status event per turn delta.** A long streamed reply would
  emit hundreds of identically-typed events. Emitting only on transitions
  (start, approval, settle, message) and skipping deltas that say "working"
  already keeps the sidebar live.
- **A separate notification on every message, including the user's own.** The
  user's own messages are not news and they are looking at the reply they
  asked for; only an agent reply while the window is hidden notifies.
- **Colouring each status.** A rainbow of statuses turns the sidebar into
  decoration and makes "needs you" indistinguishable from routine activity.
  Shape and one accent carry the signal.

## Consequences

- A sidebar scan shows which sessions are working, waiting on the user, done
  recently, blocked, or idle, and the unread bell and mute are visible without
  opening each chat.
- No migration, no new server route, and no new detection code; status
  derivation lives in `cowbot-core` with unit tests, and the desktop tests
  cover the input folding, state-file round trip, and sound mapping.
- `session-state.json` is device-local and per workspace database; a
  workspace's read markers and mutes do not travel with a `.cowpkg` package or
  to another device. Deleting the file resets them.
- Notifications are still English-only and covered by ADR-0065's constraint:
  a notification can fire while no window exists to report a locale.
- A session's `done`/`blocked` state ages to `idle` after two quiet minutes;
  the board's Done column lists both `done` and `blocked` sessions and shows
  the blocked glyph on those cards.
- Not covered: a tray badge, a per-window unread count in the title, a
  cross-device bell, or grouping notifications by channel.
