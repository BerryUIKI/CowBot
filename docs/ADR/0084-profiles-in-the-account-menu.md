# 0084: Profiles live in the account menu

- Status: Accepted
- Date: 2026-12-12
- Discussion: #326 (this change); #327 tracks concurrent profile windows
- Supersedes: None

## Context

The desktop shows the environment it is in twice. The sidebar footer puts the
account button `Your name · Workspace name` at the bottom, and directly above
it a separate switcher repeats the same name as its own control. The switcher
collapses to a plain text label whenever fewer than two choices exist, which is
every fresh install, so the one place a second profile could be created from is
the control that disappears when there is nothing to switch to.

The concept also had no name. A local environment holds the workspace's
identity, conversations, agents, tasks, and memory in its own SQLite file; a
server environment holds the same things on a CowBot server. The app called
both "workspace", and "Workspace settings" in the account menu opened the
local-database section — so the word meant the data, the page, and the switch
control at once.

The issue settled the vocabulary:

- A **profile** is the independently switchable desktop environment. It
  contains its own personal details, conversations, agents, tasks, and memory.
- A **workspace folder** is an actual directory; a profile may be associated
  with several, and changing folders does not switch profiles.
- Server workspaces keep their own name and are not relabelled as profiles.

## Decision

1. **One control, not two.** The workspace switcher is removed from the footer.
   The account row becomes two lines — the user's name, then the profile — and
   the account menu carries the action. The menu's head shows the current
   profile and **Switch profile** side by side: the name answers which profile
   this device is in, the action answers how to leave it.
2. **The picker is always reachable.** `ProfileSwitcher.tsx` replaces
   `WorkspaceSwitcher.tsx` and opens as a modal instead of a disclosure. It
   lists every choice with the active one marked, and its footer carries
   **Manage profiles**, which opens Settings → Workspace. With a single
   profile the list has one row and the management action is the point of the
   screen, so the entry never degrades to a label.
3. **The identity editor is named for what it edits.** **Edit personal
   details** replaces **Profile** in the menu and **Edit profile** in Settings,
   so it is not confused with switching. It changes the active profile's name,
   picture, and email only.
4. **A running task blocks a switch.** Switching restarts the process, so the
   picker disables its rows and says why while a turn or run is in flight. This
   is the safeguard the old control applied by disabling itself; it is now
   stated rather than implied.
5. **Server mode keeps its own words.** Connected to a server, the same menu
   slot and picker read **Switch workspace**, the picker's title is **Switch
   workspace**, and Settings → Server stays where server workspaces are
   managed. A server workspace is never called a profile.
6. **Local vocabulary follows the profile.** In local mode Settings → Workspace
   titles itself **Profile**, labels the list **Profiles**, and offers **New
   profile** and **Create profile**; the section's hint says each profile keeps
   its own identity in its own local database. The server branch of the same
   page keeps **Workspace**.

Nothing about storage changes: a profile is still one local database, still
registered in `config.json`'s `workspaces`, still switched by restarting the
app, and still exported and imported as a `.cowpkg` package.

## Alternatives considered

- **Keep the footer switcher and add a menu item.** Two controls that do the
  same thing, which is the problem being fixed.
- **Make the footer label a menu when there is one profile.** It would list a
  single entry, which is a disclosure that opens nothing useful. A modal that
  also offers management is honest about there being more to do.
- **Rename local environments to workspaces everywhere, or server workspaces to
  profiles.** The issue rejects the second: server workspaces are a different
  thing with members and roles. Local environments have enough distinct
  behaviour (a file, a restart, an owner of one) to deserve their own word.
- **Open multiple profiles in separate windows now.** That is the other half of
  the request and a different change: it needs window/runtime ownership per
  profile and is tracked in #327.

## Consequences

- The footer no longer has a duplicate control, and the sidebar gains a second
  line of text instead. Long profile names ellipsize on that line.
- Every locale gains the profile vocabulary and loses the switcher's "on this
  device" / "on {server}" sub-labels, which no longer appear.
- `ProfileMenu` grows a `serverMode` prop so the same slot renders either the
  profile or the workspace vocabulary; `App.tsx` owns the picker's open state.
- Concurrent profile windows remain unsupported and are recorded in
  `LIMITATIONS.md`.
