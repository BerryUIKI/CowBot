# 0089: One runtime per window, and profiles that stay open

- Status: Accepted
- Date: 2026-12-15
- Discussion: [issue #327](https://github.com/BerryUIKI/CowBot/issues/327)
- Supersedes: None

## Context

ADR-0084 put profiles in the account menu and made switching one a restart. That
is correct for the device that shows one profile at a time, and wrong for the
person who keeps two profiles side by side — a personal one and a work one, or
two sets of conversations they compare. Issue #327 asks for what a browser does
with profiles: **Allow multiple profiles to be open**, off by default, with the
profile already open focused instead of opened twice.

The obstacle is not the frontend. Tauri resolves `State<T>` through the app
manager, and `Webview::app_manager` returns the shared `AppManager`, so a type
registered with `app.manage` is **application-global**. Two windows cannot each
manage their own `AppState` — the second `manage` replaces the first, and every
command from either window would then read one window's client.

The rest of the device already has the right shape. A profile is one SQLite
database; `LocalClient` owns an in-process runtime (bus, scheduler, approval
service, worktree service) per database; and `config.json` is one file per
device. What has to change is only where that runtime is held.

## Decision

A `Sessions` registry, managed once, maps a window label to that window's
runtime. Commands take `Session` — a `CommandArg` that resolves the invoking
`WebviewWindow`, looks up its label, and returns that window's `WindowSession`
or a typed refusal (`this window has not opened a profile yet`). No command
reads per-window state from a global any more.

**Device-wide:** `config.json` (model providers, skin, close-to-tray,
notifications, the window switch, the remembered window list) and the tray. A
provider saved in one window is handed to every open window, because the file is
one file and a window still calling a replaced provider would be surprising.

**Per window:** the client, its tools, its model runtime, its `running` and
`replies` sets, its event subscription, its notifications, and its workspace
(conversations, agents, memory, tasks, approvals — all of which live in that
profile's database).

Three behaviours follow, and the implementation keeps them:

1. **Off is the old behaviour.** `open_profiles_in_windows` defaults to false
   and every switch command still restarts. The account menu and Settings →
   Workspace read the switch and call `open_profile_window` only when it is on;
   the backend's `switch_workspace` checks it too, so the two cannot disagree.
2. **One window per profile.** Opening a profile that already has a window
   reveals and focuses that window and answers `false`. Two windows over one
   SQLite file would each run turns and compact the same context.
3. **Opening and closing do not interrupt.** A profile window closes for real,
   and refuses while **its own** work is running. Other windows keep running.
   Quitting from the tray is still refused while any window has work in flight.
   The main window keeps ADR-0064's hide-to-tray behaviour.

The windows are built from the main window's `WindowConfig` (same chrome,
hidden until their runtime is installed, label `profile-1`, `profile-2`, …),
which is also why `capabilities/default.json` now lists `profile-*`. A profile
window never shows a startup question: its database is opened before the window,
and a failure is reported to the window that asked, so the startup screen stays
the main window's. The remembered list (`secondary_windows` in `config.json`)
holds each open profile window's label, database, size, and position; the main
window is deliberately absent from it. Closing the feature off closes every
profile window and clears the list.

## Alternatives considered

- **A map in a thread-local or a `Webview::state`.** Tauri has no per-webview
  managed state; a thread-local breaks under async commands, which are not
  pinned to one thread.
- **One app process per profile.** A real browser does this, and it would give
  true isolation, but it doubles the tray, the updater, and the notification
  identity, and CowBot's tray is already the way back to one app.
- **Only a frontend change.** Impossible: the backend has to stop reading one
  window's client for another's commands.

## Consequences

- Two windows can show two profiles at once, each with its own runs.
- One more piece of state to keep honest: a command that reads a managed global
  instead of its `Session` would silently see the main window's runtime. The
  compiler helps only for fields; the `Client` trait and the tray are the two
  places to check when adding one.
- Notifications carry the window label in their payload, so a tap reveals the
  right profile.
- A provider change reaches every open window; a skin and the interface locale
  are already written through the same device file.
- Out of scope: concurrent server sessions in separate windows (the device is in
  exactly one backend mode), and independent device-wide preferences per window.
