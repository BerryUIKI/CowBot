# ADR 0082: A schema upgrade runs at launch, behind a backup

- Status: Accepted
- Date: 2026-12-10
- Discussion: #321
- Supersedes: None. Amends [ADR-0051](0051-desktop-database-lifecycle.md),
  which put the upgrade on a confirmation screen, and leaves the rest of its
  lifecycle safeguards — refusing a newer database, keeping the replaced file,
  naming backups — in place.

## Context

ADR-0051 introduced a startup screen for a workspace database older than the
build. It offered **Upgrade**, **Back up and upgrade**, and **Quit CowBot**, with
a warning that the upgrade is one-way.

Every release that carries a migration therefore cost every user one click. And
the click was not a decision: a user opening the app they already installed has
no reason to prefer an unbacked upgrade, and no way to judge a one-way warning
about a schema number. The screen asked a question whose only sensible answer
was one of its buttons (#321). Its other cost was a moment of "is something
wrong?" at exactly the point the app should look like it just works.

The safeguards around the screen are a different matter. They exist because a
migration can fail for a database nobody anticipated, and because a database
written by a newer build must never be opened by an older one.

## Decision

### 1. The upgrade happens at launch, and it backs up first

`StartupState::back_up_pending_upgrade` copies the database and its sidecars to
the same `<db>.backup-<from>-<timestamp>` path the screen used to name, then
reports that startup may open the database. Opening it runs the migrations.
`initialize` does this before the window decides what to show, so the user sees
the workspace rather than a question.

The backup is not optional. It is what makes removing the click safe: a
migration that turns out wrong for one database is recoverable from the copy,
and the cost of that safety is disk space rather than attention.

### 2. A failed backup keeps the question

If the copy cannot be written — a full disk, a permissions change — the upgrade
must not run, because running it unbacked is the state the screen existed to
prevent. The status stays `Upgrade` and gains an `error` naming the cause. The
screen offers **Try again**, which re-runs the backed-up upgrade, and **Quit**.

Keeping `Upgrade` rather than replacing it with `Failed` matters: the database is
perfectly readable, and offering to restore or replace it would be advice for a
problem the user does not have.

### 3. The other startup states keep their screens

They are real decisions and this record does not touch them:

- **Newer** — the database was written by a later build; restore a compatible
  backup, start empty, or quit.
- **Failed** — the database could not be read at all; the same recovery choices.
- **ServerUnavailable** — the configured server did not answer; retry, go local,
  or quit.

### 4. One action fewer, and one narrower

`StartupAction::Upgrade` — the unbacked path — is removed, because reaching it
would mean choosing to migrate without the copy that is now unconditional.
`UpgradeWithBackup` remains, but only as the retry behind a failed backup.

## Alternatives considered

- **Keep the screen and default to "Back up and upgrade".** Still a click, and a
  click whose default the user has to trust without reading. The screen also
  blocks the window from opening, which is the part that reads as a problem.
- **Upgrade with no backup.** One branch smaller, and it removes the only
  recovery path for a database where a migration misbehaves. The copy costs disk,
  not time.
- **Ask only when the schema gap is large.** The size of the gap says nothing
  about risk; a numbering convention that happened to skip would be a decision
  made by accident.
- **Move the upgrade to a background task after the window opens.** The
  workspace cannot be served from a database whose schema is older than the code
  reading it, so there is nothing to show while it runs.

## Consequences

- A release with a migration no longer interrupts anyone, and the workspace's
  first launch after an update looks like any other.
- Every upgrade leaves one more `.backup-<from>-<timestamp>` file beside the
  database. Cleanup is the user's, as it already was; the file is named
  identically to the one the screen used to offer.
- The upgrade's progress is a log line rather than a screen, so a slow migration
  on a very large database looks like a slow start. That was already true of the
  click that followed the screen.
- A failed backup is now the only way to reach the upgrade screen, which means
  the screen's copy had to change from a choice to an explanation.
- Prompt snapshots, backups from a newer build, and the CLI's unbacked upgrade
  are unchanged; the CLI still upgrades without asking and does not back up.
