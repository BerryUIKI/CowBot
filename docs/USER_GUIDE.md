# CowBot user guide

This guide covers the 0.1.x local desktop app: installing it, connecting a
model, creating a workspace, running a task with an agent crew, handling
approvals, and moving workspaces in and out of the app.

CowBot runs entirely on your machine. Messages, tasks, approvals, and run
history live in local SQLite databases; the only network traffic is the model
request sent to the endpoint you configure, plus one update check against GitHub
at launch when automatic update checks are enabled (see [Updates](#updates)).

## Install

Download the build for your platform from the
[releases page](https://github.com/BerryUIKI/CowBot/releases):

| Platform | Files |
| --- | --- |
| Windows 10/11 (x64) | `CowBot_<version>_x64-setup.exe` (NSIS) or `.msi` |
| macOS (Apple Silicon + Intel) | `CowBot_<version>_universal.dmg` |
| Linux (x64) | `CowBot_<version>_amd64.deb` or `.AppImage` |

- **Windows:** run the installer. SmartScreen may warn because builds are
  unsigned; choose **More info → Run anyway**.
- **macOS:** open the DMG and drag CowBot to Applications. On first launch,
  right-click the app and choose **Open**, or allow it in **System Settings →
  Privacy & Security**.
- **Linux:** `sudo apt install ./CowBot_<version>_amd64.deb`, or
  `chmod +x CowBot_<version>_amd64.AppImage && ./CowBot_<version>_amd64.AppImage`.

Builds are unsigned. From 0.1.2 onward CowBot can download and install updates
itself when you ask it to; see [Updates](#updates). Users upgrading from 0.1.1
or earlier must install 0.1.2 manually once because those versions have no
update code.

## First run

The three-step setup guide covers:

1. **Welcome** — CowBot is local-first; data stays on this machine. The
   **Database folder** row shows where the workspace database and its backups
   live, and **Change…** moves them to another folder (CowBot restarts into a
   new workspace there). The language button in the top-right switches the
   interface without leaving setup.
2. **Model** — connect a model provider, or skip and use the offline mock model.
3. **Team** — add a starter team from a built-in template.

You can skip setup at any point. Everything is available later in **Settings**
(the gear at the right of your name in the sidebar).

CowBot runs one window at a time: launching it again focuses the open window.

## Connect a model

Open **Settings → Models**. The card at the top signs you in to CowBot's own API;
beneath it are the default model and the connections that supply models. CowBot
runs the offline echo model whenever no connection is active.

### Sign in with your CowBot account

The card is the quickest way to a working model, and it is the only one that
needs no key.

1. Enter the same username and password you use on
   [cowbot.top](https://cowbot.top). CowBot checks them against that account —
   they are never stored.
2. **Sign in**. CowBot creates one API key for this device, names it after your
   account and computer, stores it, and selects the connection it made. You never
   see or paste the key.
3. The card then shows who is signed in and which model agents run.
   **Manage on cowbot.top** opens your account in the browser; **Sign out**
   removes the connection from this device but keeps the key, so signing back in
   is instant.

If the password is wrong the card says so and keeps the form. A disabled account
and too many attempts each say what to do instead of showing a raw error.

### Your CowBot API credit

Under the card, while you are signed in, sits the balance of the account you just
signed in with — the same money `cowbot.top` shows. It is a different wallet from
a CowBot server's credits, which live in **Settings → Server**; a device can have
both, so they are labelled apart.

Every new account starts at $0.00, and the API refuses every reply until the
balance is above zero. When it is empty, the panel says so and a failed reply
says so too, rather than showing the gateway's own error text.

**Redeem a code** credits a code bought on `cowbot.top`. After a successful
redeem the panel re-reads the balance, the amount held against replies still in
flight, and the recent movements. CowBot does not sell credit and takes no
payment itself; topping up happens on the website.

### Use an API key

If you already made a key on `cowbot.top`, the **Use an API key** link below the
card takes it directly. The address, protocol, and model list are CowBot's and
are not shown, so there is one field: enter the key and CowBot checks it before
saving. If your balance is still empty that key is accepted — the account simply
cannot call the model until it is topped up. The card then says an API key is in
use, with **Remove from this device** to undo it.

### Default model

The default model is what tasks, channels, agent direct chats, and new
conversations run. Pick one from the selector; choosing a model from another
connection also makes that connection the active one. **Offline (no model)**
runs without calling an endpoint. **Test** sends one small request to the
selected model. The line below the selector shows the protocol, endpoint, and
the model's known context window.

### Connections

**Use another provider's API**, the quietest link under the card, opens a vendor
catalogue grouped into model vendors, third-party platforms and relays, cloud
providers, and local runtimes. Search the catalogue by name or URL.

1. Pick a vendor to pre-fill the form, or **Custom** for a blank form and any
   compatible endpoint. Every field stays editable.
2. Enter the name, base URL, and the first model. **Fetch models** asks the
   endpoint which models the key can use; if it has no usable listing, type a
   model name instead. Discovery is optional and never blocks saving.
3. Enter the API key if the endpoint needs one. Local endpoints usually do not.
4. **Advanced** holds the protocol:
   - **OpenAI Chat** — the Chat Completions API, used by OpenAI, DeepSeek,
     Ollama, OpenRouter, and most relays.
   - **Anthropic** — the Messages API, used by Claude and Claude
     Code-compatible relays.
   - **Responses** — the OpenAI Responses API, used by Codex-style endpoints.
5. **Test connection** sends one small request. **Add connection** saves it.

The first connection becomes the default. A saved connection lists its models:

- Choose a model to make it the default.
- **Limits** sets that model's context window and output limit.
- **Manage models** fetches, adds, and removes the models the connection knows.
- **Edit connection** changes the name, base URL, API key, or protocol.
- **Delete** removes the connection; conversations that used it switch to the
  default.

Saving a connection never changes which model runs. A connection can hold
several models, and each keeps its own limits.

A connection you added is editable as above. CowBot's own two — the account and
the key-only one — are not: their address, model list, and key belong to CowBot,
so the card that shows them offers sign-out (or **Remove from this device**)
instead of edit and delete.

The base URL may be a bare host (`https://api.anthropic.com`), include `/v1`, or
be the full endpoint (`https://api.anthropic.com/v1/messages`). CowBot appends
the protocol path when it is missing.

API keys are stored in plain text in the local configuration file. Protect that
file as sensitive data.

### Connection errors

- **401 / unauthorized** — the endpoint wants a key or the key is wrong.
- **Connection refused / error sending request** — nothing is listening at that
  URL, or a proxy is blocking it.
- **404** — the endpoint is reachable but does not serve the selected protocol.
  Check that the protocol matches the provider (for example, a Claude relay
  needs **Anthropic**, not **OpenAI Chat**).
- **Model listing failed** — the endpoint does not expose a models catalogue, or
  it returned an unexpected shape. Type the model name with **Manage models**
  and continue.

## Your profile and avatars

Click your name at the bottom of the sidebar and choose **Profile** to change
your display name, your email, and your picture. The picture is read in the app,
cropped to a square and shrunk before it is stored, so choosing a large photo is
fine.

- **Your picture** appears wherever your name does, and travels with your account
  on a server, so a teammate sees it on their own device.
- **An agent's picture** is set from **Settings → Team** → **Edit**, or from the
  agent's own conversation menu. It is workspace data: it travels in a `.cowpkg`
  export and reaches every member of a server workspace.
- **Remove** clears the picture and goes back to the coloured initials every
  account and agent had before.

## Workspaces

A workspace contains its channels, agents, tasks, and history. CowBot keeps
**one local database per workspace**. The first workspace is created
automatically; **Settings → Workspace** manages the rest.

- **Switch** — the workspace name above the account row in the sidebar is a
  menu once there is more than one. It lists every workspace this device can
  open (local databases in local mode, the account's workspaces in server mode)
  and restarts CowBot into the one you pick. Switching is refused while a run or
  a reply is in flight.
- **Create workspace** — enter a name and choose **Create workspace**. CowBot
  restarts into the new, empty workspace.
- **Export workspace** — writes the active workspace to a `.cowpkg` package.
  Exported packages contain channels, messages, agents, templates, tasks, runs,
  audit events, and conversation participants, settings, and context branches
  with SHA-256 checksums; credentials are never included.
- **Import package** — verifies a `.cowpkg` package, creates a new workspace
  database named `<name> (imported)`, registers it, and restarts into it. Import
  never merges with or overwrites existing data; the desktop always imports into
  a new database, and the CLI refuses a package whose ids collide with the
  target database.

Creating, importing, and switching restart the app; finish running tasks first,
or CowBot refuses the change. Workspace databases and `config.json` live in the
app data directory:

- Windows: `%APPDATA%\com.cowbot.desktop\`
- macOS: `~/Library/Application Support/com.cowbot.desktop/`
- Linux: `~/.local/share/com.cowbot.desktop/`

The default database is `cowbot.db`; imported or created workspaces live under
`workspaces/`. Deleting a database file removes that workspace from the switcher
on the next start.

### Connect to a CowBot server

A workspace can also be hosted by `cowbot-server` instead of living on this
machine. **Settings → Server** connects the app to one.

- **Sign in** — enter the server address (the HTTPS origin of your deployment,
  for example `https://team.example.com`), your email, and your password.
  CowBot signs in and lists the workspaces your account can enter; choose one
  and press **Connect**. Nothing is saved until you do.
- **Switch workspace** — once connected, the section lists your account's other
  workspaces. Switching restarts CowBot into the chosen one; you do not need
  the password again.
- **Test connection** — asks the server whether the saved session is still
  valid and reports the answer in place.
- **Open the local workspace** — returns to this machine's workspace and keeps
  the saved server session, so reconnecting later does not ask for a password.
- **Disconnect and forget the session** — returns to the local workspace and
  deletes the saved session. You will have to sign in again to reconnect.

Every one of these restarts CowBot; finish running tasks first. The session is
stored on this device in `config.json`, beside model API keys, and is never
returned to the interface.

### Join a workspace

A deployment starts with one account, the owner's, and everyone else joins
through an invitation.

- **If you have no account yet**, open **Settings → Server → Join with an
  invitation**. Enter the server address, the code you were sent, and the name,
  email, and password you want. CowBot creates the account, joins you to the
  workspace, and restarts into it. This is the only way in without an existing
  account.
- **If you already have an account here** and were invited to a second
  workspace, use **Join another workspace** in the same section. It asks only
  for the code. The new workspace then appears in the workspace picker.
- **To invite someone**, open **Settings → Server → Invitations**, choose the
  role the invitation grants, and press **Create invitation**. The code is shown
  once — copy it then and send it to them yourself, because the server sends no
  email. Codes work once and expire after seven days; **Revoke** cancels one
  immediately.
- **To manage the team**, the **Members** panel lists everyone with their role.
  An owner can change any role and remove anyone; an admin can move people
  between member and removal but cannot promote a peer. The last owner cannot be
  demoted or removed. Press **Refresh** after someone joins from another device.

Removing someone keeps their account and the messages they already posted; it
ends their access at their next request. See
[ADR-0066](ADR/0066-invites-as-account-credentials.md).

In server mode the controls that need this machine are hidden rather than
failing: running a task, project worktrees and repositories, local workspace
creation and switching, package export and import, context compaction, and the
profile editor. Agent turns still run in the desktop's process with your own
model provider, so a member without a configured provider cannot make an agent
answer. If the server cannot be reached at startup, CowBot names the address and
offers to retry or open the local workspace instead. A dropped connection
reconnects on its own and the screen reloads what it missed. See
[ADR-0053](ADR/0053-desktop-server-mode.md).

## Navigation

Chat is the main surface. The left sidebar holds one **Chats** list — agent
direct chats and group channels together, sorted by pin and then recent
activity — and a **Conversations** section for user-created sessions, which
collapses and expands from its header. The header row switches back to Chat,
opens the task list, and starts a new channel; the local user row at the bottom
shows your name with the profile you are in underneath it, and opens the
account menu, with Settings available both there and from the gear beside it.

### Languages, profiles, and the account menu

A **profile** is an environment you can switch to: it keeps its own name,
picture, conversations, agents, tasks, and memory. Locally, one profile is one
database on this machine; when the app is connected to a server the same
picker lists that account's workspaces instead, and those are called
workspaces, not profiles.

The account menu names the current profile under your name and offers
**Switch profile** beside it. The picker lists every profile this device can
open with the active one marked, and **Manage profiles** opens Settings →
Workspace, where a profile is created, imported, exported, and switched, and
where **Edit personal details** changes the name, picture, and email of the
profile you are in. Creating, importing, and switching all restart CowBot, so
a switch is refused while a task is running; finish it first.

Besides the profile actions, the account menu contains **Settings**,
**Language**, **Model configuration**,
**Workspace settings**, **View changelog**, **Learn more**, and **Quit CowBot**.
The changelog and Learn more open the project's GitHub releases page and
repository. Server connection lives under
**Settings → Server**, next to **Workspace**.

**Language** opens a picker with English, 简体中文, 繁體中文, Français, Deutsch,
हिन्दी, Indonesia, Italiano, 日本語, 한국어, Português (Brasil), Español
(Latinoamérica), and Español (España). Each option is shown in its own script
with its English name underneath, and the active one is checked. The choice
applies immediately, controls date and time formatting, and is stored per
device in `config.json`. On first launch the interface follows the first
supported language in the operating system's preference list. Interface copy is
translated; diagnostic messages from the local service, agent profiles,
templates, and stored audit reasons remain in English. Agent replies follow the
language you write in. See
[ADR-0050](ADR/0050-desktop-interface-localisation.md).

Tasks live in the right inspector. The **Tasks** button in the sidebar header
opens the **Task** tab: select a task there to read its detail, and use
**← All tasks** to return to the list. A background card also opens its owning
task. The chat header has an approval button and a background button, each with
a count, and they open the **Approvals** and **Background** tabs of the same
inspector. Task detail, approvals, and running work share one right-side panel
instead of replacing Chat.

The inspector remembers its last tab and closes with **×**. On windows narrower
than about 1080 px the sidebar hides while the inspector is open so the chat and
panel stay readable side by side; below 760 px the inspector overlays the chat.

### The tray and running in the background

Agent replies and crew runs execute inside the desktop app, so CowBot keeps
running when its window does not.

- **Closing the window hides CowBot** to a system tray icon. Everything that was
  running keeps running: agents still answer channel mentions, crews still
  finish, and the history is written as usual.
- **The tray icon brings it back.** Click it — or click the desktop icon again,
  or, on macOS, the Dock icon — to reopen the window.
- **Quit CowBot ends it.** The tray's right-click menu has **Open CowBot** and
  **Quit CowBot**, and the account menu has the same **Quit CowBot**. While a
  task or a reply is still running, the tray's Quit is refused: CowBot reopens
  the window and says so. The account menu's Quit asks first and then ends the
  run.
- **Notifications cover the things worth interrupting for.** While the
  window is hidden or minimised, a system notification appears when a task run
  finishes or fails, when an approval is waiting for you, and when an agent
  replies in a channel. Nothing is shown while you are looking at the window.
  Clicking the notification reopens CowBot. The copy is English whatever the
  interface language. A muted session — or a muted workspace — never notifies.
  Switch notifications off in **Settings → General → Notifications**, choose a
  sound (System default, Silent, Ping, Pop, or Chime), or mute every session in
  the workspace there (ADR-0093).
- **Nothing else tells you while the window is closed.** The tray icon carries
  no badge or count, so replies and pending work are only visible once you
  reopen the window. Leave the window open when you are waiting on a reply.
- **Closing the window can quit instead.** Turn off **Settings → General →
  Keep running in the background** to make the close button end CowBot, as it
  did before 0.1.18.

On a Linux desktop without an AppIndicator extension the tray icon does not
appear, and there is then no way back to a hidden window; leave the setting on
only if your desktop shows status icons. See
[ADR-0064](ADR/0064-desktop-background-residency.md).

## Session status, unread bell, and the board

Every chat and conversation in the sidebar has one derived status — **working**,
**needs you**, **done**, **blocked**, or **idle** — computed from the turn and
assignment activity CowBot already records, with no extra setup. Only
**needs you** is tinted: a pending approval or a parked `needs_input` question
is the one state that asks for you. A pulsing dot is working, a small square is
done, a filled square is blocked, and a hollow dot is idle; a recent settle
falls back to idle after two quiet minutes.

- **Unread bell and mark-unread**: an agent reply to a session you are not
  looking at adds a bell beside the name and a count on the board button. Open
  the chat (with the window focused) to clear it, or use **Mark as unread** /
  **Mark as read** from the row's context menu.
- **Mute**: **Mute notifications** on a row silences that session's bell and
  notifications; **Mute all notifications in this workspace** in
  **Settings → General → Notifications** silences every session in the
  workspace. Per-session state is stored on this device in
  `session-state.json` beside `config.json`.
- **Board**: the board button at the top of the sidebar (or in the title bar)
  opens the **Session board**, grouping every session into **Needs you**,
  **Working**, **Done**, and **Idle** columns; blocked sessions appear under
  Done with the blocked glyph.

## Projects and worktrees

A **project** is a local git repository that CowBot may run tasks in. Projects
are registered per machine: their paths live in the desktop `config.json` and
are never included in `.cowpkg` packages.

- **Register a repository** in **Settings → Projects** with **Add folder**.
  Choose any folder inside the repository; CowBot resolves the work-tree root,
  derives the project name from the folder, and shows the current branch.
  Duplicate folders and folders outside git are rejected with an explanation.
- **Remove** deletes only the registry entry; files and existing worktrees on
  disk are untouched. A folder that is no longer available is marked
  **Missing** without failing the list.
- **Run a task in a worktree**: in **Tasks → New task**, enable **Run in a git
  worktree**, pick the project and a base branch (the project's current branch
  by default), and create the task. When you press **Run**, CowBot creates
  `<repo>/.cowbot/worktrees/<slug>` on branch `cowbot/<slug>-<id>` and roots
  the agents' file, code, and command tools there. The checkout is created from
  the base branch at run time, so a queued task does not hold a stale checkout.
  `.cowbot/` is added to the repository's local `.git/info/exclude`, not the
  tracked `.gitignore`.
- The branch is **not merged automatically**. Inspect it with git or from the
  task detail, then merge it in your own tooling.
- **Prepare the environment (ADR-0092)**: a repository can declare a
  `worktree` section in `cowbot.yaml` (`shared_dirs`, `setup`, `archive`, and
  optional timeouts in seconds). When a worktree is created, existing
  git-ignored directories listed in `shared_dirs` (for example `node_modules`
  or `.cache`) are cloned — APFS clone on macOS when possible, copied or
  symlinked otherwise — into the checkout; missing and tracked paths are
  skipped. A `.worktreeinclude` file at the repository root lists literal
  ignored paths (for example `.env` or `.vscode/settings.json`) that are
  **copied** into the new checkout, never linked. Comments, globs, absolute
  paths, and escaping paths are ignored. Per-project overrides can also be set
  under **Settings → Projects → Worktree environment**: extra shared
  directories (one per line), a setup script, and an archive script. A
  project override's script replaces the repository's script.
- The **setup** script runs in the new checkout during preparation; its
  outcome is recorded on the worktree card (succeeded, timed out, or failed,
  with exit code and output). If it fails, the new checkout and branch are
  removed, the failure is recorded, and the card stays **Requested** so the
  next run can try again. The **archive** script runs in the checkout before
  **Discard**; its outcome is recorded as well. Scripts run as your local user
  with a timeout (default 300 s) and do not change the task's or
  conversation's permission mode.
- **Status comment**: edit the free-text checkpoint on the worktree card
  (up to 280 characters) to say where the work is (`todo`, `in-progress`,
  `in-review`, `completed`, or anything else). An agent working in the
  worktree can update it too. The comment also shows on the sidebar
  background card without opening the chat.
- **Conversations in a worktree**: pick a project when creating a
  conversation, or turn a worktree on for an existing conversation from its
  Context panel (or let an agent with the `enable_worktree` tool turn it on).
  The first turn prepares one shared checkout for that conversation, later
  turns reuse it, and the agents' file, code, and command tools are rooted in
  the checkout. Nothing about the conversation's permission mode changes.
  Worktree preparation is local to this machine; a server connection reports
  that plainly.
- **Inspect a worktree** in the task detail's Worktree card: status, branch
  (with **Copy**), base branch, project, path, creation time, the setup and
  archive script runs, and the status comment editor.
  **Open folder** reveals the checkout; **View diff** shows `git status`, the
  diffstat, and the patch (up to 256 KiB, with a truncation notice).
- **Discard** runs the archive script, then removes the checkout folder and
  the branch after a confirmation. It is disabled while the task is running
  and loses uncommitted changes. The record stays as **Removed**. A worktree
  whose folder disappeared shows **Missing** and can be discarded to clean up
  its record; create a new task to run in a worktree again.
- If creating the worktree fails (not a repository, unknown base branch,
  existing branch or path, git not installed, invalid `cowbot.yaml`, or a
  failed setup script), the run is rejected with the explanation and the task
  stays pending.
- Worktrees are only created for tasks that requested a project or for
  conversations with a worktree enabled. Other channel turns and tasks keep
  using the shared app-data workspace.

## Team

**Settings → Team** lists the built-in templates and the agents in the
workspace. A new workspace already contains the **Main Assistant**, created as
**CowBot**: the primary agent for a one-person company plans work, can create
channels, start specialist teams, and queue tasks for other agents.

**Import from another bot app** reads a folder from another bot application
without changing it. **Choose folder…** opens a directory picker; after it is
read, a review dialog groups what was found into **Comes over** (new agents,
memory notes, skills, and schedules), **Changes** (items an earlier import
already brought over whose source changed), and **Stays behind** (skipped key,
login, session, database, configuration, and history files, dropped
secret-looking lines, entries that could not be parsed, schedules with no agent
to assign them to, unchanged items, and copies you edited). Abilities and
connector platforms are never given credentials: they are listed for
**Reconnect** with the credential names the source mentions. Nothing is written
until you press **Import**. Imported automations arrive paused; enable them
yourself after you turn the old bot off. Running the import again over the same
folder offers **Update**, which adds only new or changed items and keeps the
edits you made locally. Import is available in a local workspace; in a server
workspace the section shows a local-runtime note.
The first time you open its empty conversation, a card offers to give it another
name; **Keep CowBot** leaves the default and the card does not return. You can
rename it at any time from Settings → Team or the conversation's context menu.
**Add agents** instantiates every agent in a template with its role, goal, and
tool access. The template is shown as already added when its agents exist.

- **Edit an agent** with **Edit** in Settings → Team or **Edit agent…** in an
  agent conversation's context menu. You can change its name, role, and tool
  selection. Names must be unique; the agent's conversation follows the new
  name.
- **Agent tags.** **Settings → General** has an **Agent tags** switch that adds a
  small `bot` tag beside agent names in the sidebar, the chat header, participant
  chips, message senders, approvals, and Settings → Team. It is off by default
  and stored per device. The tag is presentation only: it never changes an
  agent's name, a mention, an assignee, or a prompt.
- **Appearance.** **Settings → Appearance** has two independent choices. The
  **mode** is Light, Dark, or System (follow the operating system). The **skin**
  is a visual style — CowBot, Mono, Terminal, Meadow, Ocean, or Sepia — and every
  skin ships a light and a dark palette, so any skin works in any mode. Skins
  change colors, fonts, corner radii, and shadows; they never move the layout.
  Both choices are stored per device
  ([ADR-0085](ADR/0085-interface-skins.md)).
- **Custom skins.** **Create a skin** starts from a built-in skin and opens an
  editor for a name, per-mode colors, an interface font, corner shape, and an
  optional page background: a color, a texture preset, or an image you choose.
  The image is scaled down in the app and stored on this device. Saved skins sit
  under **Custom skins**, where each one can be selected, edited, exported, or
  deleted. Deleting the active skin returns the window to CowBot.
- **Install a skin.** **Install a skin…** opens a `.cowskin` file someone shared,
  or drop that file anywhere on the Appearance page. A file that is not a
  `.cowskin`, is malformed, or is too large is refused and nothing is stored.
- To turn an existing Assistant into the main assistant, open **Edit**, set the
  name to `main`, choose a role such as `Primary Assistant`, and enable the
  workspace tools (`create_channel`, `create_task`, `instantiate_team`,
  `list_agents`, `list_templates`). Adding the Main Assistant template is the
  alternative.
- Agent actions that change the workspace ask for approval under the
  **Manual** and **Auto** policies. The approval card shows the tool name,
  arguments, risk, and reason.
- The Main Assistant can target a registered project: `create_task` accepts
  `project` and an optional `base_branch`, validates them, and requests a
  worktree for the queued task. Its environment block lists registered projects
  with their current branches, and the approval card shows the project and base
  branch arguments before you approve.

## Agents, channels, and tasks

- **Agents** — every agent appears in **Chats** with its latest message and
  time. Select one and write in the composer: the message goes to that agent
  directly and no mention is needed. The header shows the agent's
  role and the approval policy for this conversation; messages appear as a
  chat timeline, and a live bubble streams the reply as it is produced:
  model thinking sits behind a collapsible, tool calls appear as chips that
  tick from running to done, and the text arrives incrementally. While a
  reply streams, the composer shows a **Stop** button — it ends the turn,
  keeps the text produced so far in the timeline with a stopped marker, and
  a reload shows the same stored state. A task run streams to no chat, so the
  composer names it and offers the same stop while it works. Clearing a chat's
  history or a conversation's context stops its open turn first. Approval
  requests still interrupt mid-stream with their usual card, and the same reply
  continues after you decide (ADR-0041).
- **Channels and conversations differ in membership.** A group channel is not a
  room with a member list: any agent in the workspace answers when a message
  mentions it, and there is no panel anywhere for adding agents to one, because
  there is nothing to add them to. A conversation is the room with a roster —
  the two to eight participants chosen when it was created — and that roster is
  fixed: to work with a different team, create another conversation
  (ADR-0032, ADR-0081).
- **Conversations** — the collapsible **Conversations** section holds
  user-created sessions with one agent or a group of two to eight. Choose **New conversation**, give
  it a title, and select participants in the order you want them listed; use
  ↑ and ↓ to reorder a selected participant. With two or more selected, choose
  the **default responder** — preselected to the Main Assistant (`main`) when it
  is in the group, otherwise the first participant — and optionally enable
  **Route unaddressed messages with the model**. Unlike an agent contact, a
  conversation keeps its own model context and a fixed model; you can have
  several conversations with the same agent, and the header shows participant
  chips and a context meter (see below). Conversations can be pinned, renamed,
  deleted, compacted, and cleared like other sidebar rows.
- **Group routing** — in a group conversation, `@Agent` addresses that
  participant and `@team` (also `@all`, `@everyone`, `@here`) addresses every
  participant; names outside the group are rejected with a notice. A mention
  always wins. When a message addresses nobody, the conversation's **routing
  mode** in the context popover decides: **Default responder** hands it to the
  stored default responder, and if **Route unaddressed messages with the
  model** is on, the conversation's model picks up to three participants first;
  **Rotation** gives the turn to the next participant after the last speaker in
  roster order, without a model call; **Default responder only** never asks the
  model. Type `@` in the composer to open a participant list: arrow keys move,
  Enter or Tab inserts, and Escape closes it. If a full roster fills up, the
  full participant is skipped and the rest of the turn continues (ADR-0032).
- **Muting and reply cleanup** — the context popover's Routing section lists
  each participant with a **mute** toggle. A muted participant stays in the
  roster and keeps receiving messages in its own branch, but is never picked to
  answer; muting everyone leaves the message unanswered with a notice. **Strip
  speaker labels and cross-talk** (on by default) removes a leading `Name:`
  prefix and cuts a reply where another participant appears to have started
  speaking, so a model that ignores the `[Name]` convention cannot put words in
  another agent's mouth (ADR-0042).
- **Channels** — group rooms share the **Chats** list with agent chats and are
  marked with their channel avatar. Create one with **New channel** or the
  **+** button, post messages, and follow the timeline. Names
  must be unique in the workspace, case-insensitively. Mention an agent by name
  to get an answer in the channel: `@Planner, which module owns the parser?`
  The agents in the workspace are listed in the
  channel header, and `@team` (also `@all`, `@everyone`, `@here`) addresses all
  of them. Matching is case-insensitive; an unknown name produces a system
  notice listing the agents that exist.
- **Manage conversations** — right-click an agent, conversation, or channel row
  (or use its **⋯** button) to pin it to the top, rename it, delete a group
  channel or conversation, clear an agent conversation's history, or compact and
  clear a user-created conversation's context (one participant's branch or all
  branches). Deleting a channel or
  conversation deletes its messages (and, for a conversation, its context);
  tasks keep their history but are no longer linked to that channel. Clearing an
  agent conversation keeps the agent and removes only its messages. Agent
  conversations cannot be deleted from the channel list.
- **Search** — the field above the sidebar list filters chats and
  conversations by name.
- **Rich answers** — agent and user messages render Markdown: headings, lists,
  tables, code blocks, and links. Links open in your system browser. A fenced
  `html` code block appears as an **HTML preview** card with **Preview**,
  **Code**, and **Expand**; the preview runs in a sandbox that permits inline
  CSS and JavaScript but blocks network access, external images, form
  submission, and access to the app. Use it for interactive results such as
  forms, calculators, or small dashboards.
- **Approval** — the mode control in the composer footer opens the five-mode
  menu: Auto, Manual, Accept edits, Plan, and Bypass permissions. It applies
  to answers in that conversation and uses the same policies as tasks, so a
  risky tool call raised while an agent answers appears in **Approvals**.
  Settings → Approvals also manages workspace allow / ask / deny rules and
  session decisions; Settings → Audit filters decisions by source.
- A direct message or a mention becomes a task for that agent: enable **Show
  conversation turns** in the task list to see it with its assignment, run, and
  tool calls, and to cancel it. The answer is also posted back to the
  conversation as a message from that agent.
- **Tasks** — create a task with a description, expected output, an agent, an
  optional channel, an approval policy, and optionally a project worktree.
  **New task** in the task list opens the form. The **Task** tab lists tasks and
  opens one for detail; choose **Run** there to execute the Planner → Coder →
  Reviewer crew. The list hides conversation turns by default. Long task prompts
  and expected output collapse behind **Show more** / **Show less**. The
  submitted task becomes the run's owning task: its detail shows the run tasks,
  assignments, assignment events, runs, tool calls, and the worktree when one
  exists.
- **Inspect a run's request** — expand a run under **Runs** and choose
  **Inspect context**. The inspector shows the first request the run sent:
  system prompt slots, messages, tool schemas, and the memory recall trace.
  Prompts are not stored per iteration yet, so the panel rebuilds the first
  request from the agent profile recorded with the run and the task's current
  plan and memory data; later iterations are not shown and the request can
  differ from what was actually sent. Conversation and channel turn runs are
  inspected from their conversation's context meter instead.
- **Crew runs** create three related tasks (Planner, Coder, Reviewer) under the
  task you ran.
- **Cancel** stops a running task.

Progress refreshes from live events; all history persists across restarts.

### Background tasks

Running work is visible without leaving Chat.

- **Sidebar cards** — under a group channel, up to two compact cards show that
  channel's active runs: status dot, title, latest activity (`Reading …`,
  `Running: …`, or the tool name), a worktree branch chip, and elapsed time.
  When a worktree has a status comment, the card shows it instead of the
  latest activity. Select a card to open the owning task; conversation
  worktrees appear as `Worktree · <conversation>`.
- **Background panel** — the **Background** button in the chat header shows the
  active run count and opens the **Background** tab in the right inspector. Each
  run shows its status, elapsed time, an `x/y` progress bar, expandable
  assignment rows with the responsible agent and latest detail, and an **Up
  next** line for queued steps. **Finished** is collapsed by default and lists
  the last 20 runs with an outcome snippet and duration; select one to open its
  task. The inspector remembers its last tab.
- Cards update from assignment, tool-call, task, and worktree events. The
  inspector shares its right-side panel with task detail and approvals; at
  narrow window widths the sidebar hides while it is open.

> Answers use the active model provider. With no provider configured the app
> falls back to the offline mock model, which only echoes the prompt; with a
> provider that cannot answer, the channel shows a system notice with the error
> instead of staying silent.

### Conversation context

A user-created conversation keeps an independent, append-only context for each
participant. The visible timeline and the model context are separate: clearing
or compacting the context never deletes messages.

- The **context ring** in the header shows the highest occupancy among
  participants. Hover it for percent used and left, the token ratio, and a
  colored stacked bar. The bar splits the usable window into messages (blue),
  memory (gray), system prompt (yellow), tools (orange), the free space below
  the auto-compaction threshold, and — when automatic compaction is on — the
  auto-compact buffer (dark gray). A legend repeats every segment with its token
  count and percentage, the header shows the tokens remaining until
  auto-compaction, and **See detailed breakdown** reveals the per-category list,
  cache figures, and the memory estimate for the next turn. Colors are never the
  only signal. Below 70% the ring is neutral, 70–89% is a warning, 90–99% is a
  danger colour, and 100% is full. Without a configured context window the
  popover shows absolute tokens and no bar or percentages. The popover's meta
  line says how the numbers were counted: **Exact · o200k_base** or
  **Exact · cl100k_base** for the OpenAI-compatible families CowBot ships a
  tokenizer for (GPT-5, GPT-4.1, GPT-4o, the o-series, GPT-4, and
  GPT-3.5-turbo), or **Estimated from characters** for every other model. The
  memory figure stays labelled as an estimate because the next turn's memory
  block is still counted heuristically.
- **Model scope.** A conversation records the model it runs. New conversations
  follow the default model, so a change in **Settings → Models** applies to them
  too; choosing a model from the composer's model button pins the conversation
  to that model, and **Follow the default model** in the same menu returns it.
  The button shows `· default` or `· pinned`, and the popover's meta line names
  the provider and the scope. Channels, agent direct chats, and task runs always
  use the default model.
- In a group, the popover has one tab per participant with that branch's
  breakdown, latest-run cache figure, and conversation-total cache figure. The
  tabs are keyboard accessible with the left and right arrow keys.
- Percentages need a context window. Set **Limits** (context window and output
  limit) for the model from its row in **Settings → Models**. Without it the ring
  shows absolute tokens only.
- **Cache hit rate** for the latest run and the whole conversation comes from
  the usage the provider reports. Router and compaction calls count toward the
  conversation total but not toward a participant's latest run. Providers
  without prompt caching show no cached tokens.
- **Compact now** summarizes older context entries into one summary and stops
  sending the summarized entries; recent turns stay verbatim. In a group it
  compacts the active participant's branch. A system notice in the timeline
  reports the token change, and the original messages remain visible. If
  another compaction is already running for that branch, CowBot reports that
  instead of starting a second one.
- **Compact automatically** is off by default. When enabled, CowBot compacts a
  selected participant's branch before its turn if it would cross the configured
  percentage (80% by default) of the usable window.
- **Clear context** stops sending earlier messages but keeps them in the
  timeline; in a group, **Clear this branch** affects the active participant and
  **Clear all** affects every participant. **Delete conversation** removes the
  conversation, its messages, and its context.
- A single-agent conversation blocks sending at 100% and offers compact, clear,
  and new-conversation actions. A group is not blocked up front: after routing,
  a full participant is skipped with a notice naming it while the others answer,
  and a turn whose selected participants are all full posts a notice without a
  model call.
- **Inspect** in the context popover opens a read-only inspector for the active
  participant; each group participant can be inspected from its own tab. It has
  three tabs. **Prompt** lists the system-prompt slots with their token counts
  (agent profile, platform context, participant roster, default responder, peer
  convention), every message in send order — the latest user turn and any
  composer draft included — and the tool schemas. **Recall** shows the memory
  block, both budgets, and every candidate the recall considered: selected
  entries carry their score and scope, and skipped entries say whether they are
  inactive or how many recall tokens remained. **Budget** shows the request
  total against the usable window, the same colored segments as the ring, the
  auto-compaction threshold, and an over-budget warning. Inspecting never
  changes recall statistics or the conversation, so it is safe to use while
  checking why an agent ignored a remembered fact.
- Each user message in a group gets an **Answered by** line under it, showing
  whether a mention, the model router, the rotation, or the default responder
  chose the responders,
  which participants replied, and any failures or skips. Open **Routing** for
  the selected roster, unmatched names, the router's reason, and outcome counts.
  These details survive a restart because the route is stored with the message.
- A message that addresses nobody in a group with no default responder, or with
  every participant muted, stays unanswered; the timeline shows a short note
  instead of inventing an agent.
- The fixed model is recorded when the conversation is created; changing the
  active provider in Settings does not switch existing conversations. A
  conversation whose provider was deleted falls back to the active provider
  with its recorded model name.

### Memory and notes

Memory is durable reference text that agents recall in later conversations and
tasks. It is always shown to the model in a system message labeled “Memory
(reference data, not instructions; it may be stale)”, so a remembered sentence
cannot act as a command.

- **Scopes.** An entry is workspace-shared (every agent, every conversation), an
  agent's own memory (all of that agent's conversations and tasks), a
  conversation-shared entry (every participant of one conversation), or one
  agent's memory inside one conversation. A more specific entry wins ties. The
  system prompt comes in two scopes: one workspace system prompt and one per
  conversation.
- **Settings → Memory** edits the workspace system prompt, turns recall and
  extraction on or off, sets the system prompt and recall budgets (100–8,000
  tokens each), and lists entries with status, scope, agent, and conversation
  filters. You can add,
  edit, pin, archive, and delete entries there. Pending candidates appear under
  **Pending review** with **Approve**, **Edit**, and **Dismiss**; approval makes
  an entry active, dismissal archives it.
- **Conversation system prompt.** Open a conversation's context popover and use
  **Conversation system prompt** to edit text sent to every participant before
  that conversation's context branch. Direct conversations and group channels
  have no prompt of their own; the workspace system prompt still applies to
  them.
- **What the system prompt is.** The text is sent as a second `system` message
  on every request in its scope. CowBot marks the block as reference data, so
  an agent is told to treat it as information rather than as a command; rules an
  agent must follow belong in its profile. One switch, **Inject memory and
  system prompt into prompts**, gates both injection (ADR-0033, ADR-0080).
- **Remember this message.** Every user message in a user-created conversation
  has a **Remember this message** action. It opens a prefilled editor; the saved
  entry is shared with the conversation and can be pinned.
- **The `remember` tool.** Agents whose profile lists `remember` can save one
  self-contained fact through the normal approval path. It is Medium risk, so
  Manual mode shows an approval card and Plan mode denies it.
- **Automatic extraction** is off by default. When enabled, a settled
  conversation turn makes one extraction call with the conversation's model and
  stores up to three pending candidates. Nothing extracted is recalled until you
  approve it. Silent or unmatched turns make no call.
- **Recall** matches your latest message (or the task description) against
  active entries in scope using full-text search that works for Latin and
  Chinese text. Pinned entries come first, then ranked matches within the
  budget. Archived and pending entries are never injected, and a recall failure
  never blocks a turn.
- **Privacy.** Workspace memory never crosses into another workspace.
  Credential-shaped text (for example `api_key = …`, bearer tokens, or known
  token prefixes) is replaced with `[redacted]` when notes or entries are saved
  and again when a package is exported; the editor tells you when that happened.
  Deleting a conversation removes its note and conversation-scoped entries.

### Approval policies

- **Auto** — approve read-only and low-risk tools automatically; medium and high risk are decided by the active model's permission evaluator, which falls back to asking you when it is unsure or unavailable. A command whose contents cannot be read statically — `bash -c "…"`, `python -c "…"`, `$(…)` — always asks you.
- **Manual** — approve read-only tools automatically; ask before anything that
  changes state (default for interactive use).
- **Accept edits** — run workspace file edits automatically; other tools
  follow Manual.
- **Plan** — run only read-only tools and deny everything else. Each part of a
  command is graded on its own, so a read-only pipeline (`git log | head`) runs
  while anything that writes is denied. The agent is
  asked to answer with a plan; it is stored with the task, and **Approve plan
  and continue** re-runs that task in Manual mode with the approved plan as
  context. Plan mode also applies to conversation and channel turns.
- **Bypass permissions** — run every tool call. Critical-risk calls follow
  **Settings → Approvals → Critical calls under Bypass**: Allow (default), Ask
  with a red approval card, or Block. Destructive channel deletion always asks,
  even under Bypass. Selecting Bypass warns every time, and the mode control
  stays red while it is active.

Approvals appear in the **Approvals** tab of the right inspector, opened by the
approval button in the chat header; pending inline approval cards remain in the
conversation. Workspace rules in Settings → Approvals are evaluated before the
model evaluator: Deny wins over Ask, and Ask over Allow. Each decision records
its source in the audit log, and Settings → Audit filters by rule, model,
session, human, policy, or system. Approval is a guardrail, not OS isolation:
the subprocess sandbox runs commands with your user permissions, so treat
model-generated commands as untrusted.

### Slash commands

Type `/` at the start of the composer to open the command menu. Keep typing to
filter by name or alias, move with the arrow keys, and press Enter or Tab to
choose a row. A command that needs an argument inserts `/name ` and leaves the
cursor in the composer; a command that needs nothing runs at once. While the
first argument is being typed, the menu completes model names on the active
provider, approval modes, Settings sections, and participant names; Enter or Tab
inserts the highlighted value and Escape closes the list. Commands are
actions, never messages: nothing is posted to the chat, nothing enters the
context branch, and no command appears in the timeline or the context meter.
Feedback appears in the notice area above the chat.

| Command | What it does |
| --- | --- |
| `/help` | Lists every command. Nothing is sent. |
| `/new [@agent ...]` | Opens the new-conversation form, preselecting the named agents. |
| `/rename <name>` | Renames the current chat and keeps its topic. |
| `/pin`, `/unpin` | Pins or unpins the current chat. |
| `/delete` | Opens the delete confirmation for the current chat. |
| `/compact [@participant]` | Compacts the conversation, or one participant's branch. Requires a conversation. |
| `/clear [@participant]` | Clears context after a confirmation; messages stay visible. Requires a conversation. |
| `/note [text]` | Saves the conversation system prompt, or opens its editor when no text is given. Requires a conversation. |
| `/remember <text>` | Saves a memory entry: conversation scope in a conversation, agent scope in an agent chat, workspace scope in a group channel. |
| `/btw <question>` | Answers a side question in a dismissible panel. The question and answer never enter the timeline or the context branch. Add `@Agent` to pick the responder. |
| `/task <description>` | Opens task creation with the description filled in. |
| `/model [name]` | Switches the active model, or opens the model menu when no name is given. |
| `/approval [mode]` | Sets the composer approval mode. Modes: `safe_auto`, `ask`, `accept_edits`, `plan_only`, `trusted`, with `auto`, `manual`, `accept-edits`, `plan`, and `bypass` as aliases. |
| `/stop` | Cancels the running tasks in this chat after a confirmation. |
| `/settings [section]` | Opens Settings at `general`, `model`, `team`, `memory`, `approvals`, `audit`, `projects`, `workspace`, or `about`. |

`compact`, `clear`, and `note` only work in a user-created conversation, because
that is where a context branch exists; in an agent chat or a group channel they
explain that instead of doing nothing. `@participant` matches a participant name
case-insensitively, and an unknown name returns a notice listing the roster.

`/btw` runs a real turn with tools and approval, but it writes nothing you will
see: no message, no context entry, no routing turn. The panel above the composer
is the only place the answer exists, and switching chats dismisses it. A tool
call that the approval policy would ask about raises the same card here, so a
side question can pause for you. The agent cannot
remember the exchange afterwards, so put anything you want kept into the
conversation itself. Its cost still appears in Settings → Audit.

If the first token is not a command, the composer shows an inline hint and does
not send. Press Escape and then Enter to send that line as an ordinary message,
or add an argument after a space — a line such as `/usr/bin/env python` has
whitespace after the first token and is sent as a message straight away.


Settings → Audit also lists **recent recorded prompts**. CowBot stores each LLM
call's request — the messages, tool schemas, prompt slots, and the memory it
selected — with credential-shaped content redacted before storage. Set how long
they are kept (1–3,650 days, default 30) or turn storage off; stored snapshots
still expire, and **Purge expired now** removes them immediately. A task run's
**Recorded prompts** action opens the same viewer from task detail. This is not
the same as **Inspect context**: the inspector rebuilds the *next* request from
current settings, while a snapshot is the request that was actually sent.

## Data and backups

- Workspace data: the workspace databases under the app data directory.
- Model providers, API keys, the onboarding flag, and the workspace registry:
  `config.json` in the same directory (plain text).
- Backups: use **Export workspace** for a portable package, or copy the database
  files while CowBot is closed. Prompt snapshots are device-local audit evidence
  and are never included in an exported package. Quit CowBot from the tray or
  the account menu first — closing the window only hides it (see
  [the tray](#the-tray-and-running-in-the-background)).
- Uninstalling the app does not delete your data; remove the app data directory
  manually if you want a clean install.

### Database schema versions

The workspace database has its own schema version, separate from the app
version. **Settings → About** shows both as **Version** and **Database schema**.

- **Upgrading.** When a CowBot update needs a newer schema, the window shows a
  startup screen naming the current and new schema versions before anything is
  changed. Choose **Upgrade** to migrate directly, **Back up and upgrade** to
  write `cowbot.db.backup-<from>-<timestamp>` beside the database first, or
  **Quit CowBot** to leave it untouched.
- **Downgrades are not supported.** An older CowBot cannot open a database that
  a newer one upgraded. If you install an older version, CowBot refuses to start
  and offers to restore a compatible backup or to start with an empty workspace.
  Nothing is deleted: the database it refuses is kept as
  `cowbot.db.replaced-<timestamp>`.
- **Restoring a backup.** The startup screen lists copies named
  `cowbot.db.backup-*` beside the database and `cowbot.db` inside `backup-*/`
  folders under the database folder. Only copies this CowBot can open are
  listed.
- **Development builds are separate.** `pnpm run tauri dev` keeps its workspace
  and configuration under `dev/` inside the app data directory, so trying an
  unreleased build never upgrades the database an installed release uses. Set
  `COWBOT_DATA_DIR` to point a build at another directory on purpose.

The `cowbot` CLI applies pending migrations without asking; it is an operator
tool. It still refuses a database from a newer build, with a message naming both
schema versions.

## Updates

CowBot 0.1.2 and later can check for and install new versions. Release builds
are signed with the updater's own key, so updates are verified even though the
installers are not code-signed.

- **Automatic checks.** With **Settings → About → Check for updates
  automatically** enabled (the default), CowBot asks GitHub Releases once at
  launch whether a newer stable version exists. The check sends no workspace
  data and can be turned off. When offline, the check fails silently.
- **Manual checks.** Open **Settings → About** and choose **Check for updates**.
- **Installing.** When an update is available, a banner appears above the main
  pane and the About page shows the version and release date. Choose **Download
  and install**; progress appears in place. Finish or cancel running tasks
  first: installing is disabled while a crew runs.
- **Restarting.** On macOS and Linux, choose **Restart now** after the download
  finishes. On Windows the installer closes CowBot automatically.

Updates work for the NSIS installer on Windows, the app installed from the DMG
on macOS, and the AppImage on Linux. If you installed the Windows MSI or the
Linux deb package, download and install new releases manually. macOS may ask you
to allow CowBot again after an update because builds are not notarized.

CowBot 0.1.1 and earlier have no updater. Install 0.1.2 manually once; later
versions update themselves.

## Command line

The `cowbot` CLI covers headless and scripted use. It does not read the desktop
`config.json`; it reads an optional `cowbot.toml` from the working directory and
takes flags and environment variables.

```toml
# cowbot.toml
db = "cowbot.db"
model = "gpt-4o"
base_url = "https://api.openai.com/v1"
approval = "ask"       # ask | accept-edits | safe-auto | plan-only | trusted
concurrency = 4        # cross-root concurrency limit
```

Lookup order is `--config <path>`, then `COWBOT_CONFIG`, then `cowbot.toml` in
the working directory. Command-line values and environment variables override
the file. API keys are never read from the file; use `OPENAI_API_KEY`.

```bash
cowbot init
cowbot channel create --name general --topic "General"
cowbot channel list
cowbot message post --channel <id> --content "Starting the run"
cowbot message post --channel <id> --content "@Planner what next?" --wait
cowbot message list --channel <id>
cowbot run --task "Analyze and write code" --dry-run --channel <id>
cowbot run --task "Fix the bug" --model gpt-4o --approval ask --concurrency 2
cowbot tools
cowbot memory list --status pending
cowbot memory add --content "Releases are tagged on main" --kind decision --pinned
cowbot memory archive <entry-id>
cowbot export --output my-workspace.cowpkg --db cowbot.db
cowbot import --input my-workspace.cowpkg --db other.db
cowbot import-bot --folder /path/to/other-bot          # preview the grouped plan
cowbot import-bot --folder /path/to/other-bot --apply  # confirm and write the plan
```

- `--db` / `COWBOT_DB` overrides the configured database; the default is
  `cowbot.db` in the working directory.
- `--dry-run` forces the offline mock model.
- `--model`, `--base-url` (`OPENAI_BASE_URL`), and `--api-key`
  (`OPENAI_API_KEY`) configure the OpenAI Chat Completions endpoint.
- `--approval` accepts `ask`, `accept-edits`, `safe-auto`, `plan-only`, and `trusted`.
- `--concurrency` bounds how many root assignments run at the same time.
- `run --channel <id>` stores the crew's tasks in that channel.
- `message post --wait` lets the agents mentioned in the message answer before
  the command prints the channel; it uses the same provider settings as `run`.
- `import-bot --folder <dir>` prints the plan grouped **Comes over** /
  **Changes** / **Stays behind** and writes nothing; add `--apply` to import it
  (imported automations are paused).
- `memory list` filters by `--status`, `--agent`, and `--channel`; `memory add`
  takes `--content`, `--kind`, `--agent`, `--channel`, and `--pinned`;
  `memory archive <id>` archives one entry. There is no CLI extraction command.

## Troubleshooting

- **Setup guide does not appear** — it runs once. Use **Settings** to configure
  models, agents, and workspaces.
- **A task fails immediately** — check the active provider and connection test;
  with no provider, tasks run against the offline mock model.
- **A direct message gets no answer** — select the agent in the sidebar and send
  from the composer; the message should reach that agent without a mention. If
  the agent list is empty, add agents from a template in **Settings → Team**.
- **A group channel message gets no answer** — agents answer there only when
  they are mentioned by name (`@Planner`); an unknown name posts a notice
  listing the agents that exist.
- **An agent answer stops with an error** — the conversation shows a system
  notice with the model error; check the default model in **Settings → Models**.
- **A workspace cannot be switched** — finish or cancel running tasks first.
- **A workspace shows Missing** — its database file was moved or deleted; remove
  it from the registry by restarting, or restore the file.
- **A migration checksum error appears** — earlier builds on Windows could
  record migration checksums for CRLF line endings. Current builds repair that
  case automatically after validating the schema and keep all workspace data.
  If the message persists, back up the workspace database file with its
  `-wal`/`-shm` sidecars and report the message; do not delete rows from
  `_sqlx_migrations` by hand.
- **Package import fails** — the package may be corrupt, from an unsupported
  schema version, larger than 512 MB, or it reuses ids that already exist in the
  target database (a second import of the same package, or an import into the
  database it was exported from); import it into a database that has not seen
  the source workspace.
- **An update check fails** — CowBot needs to reach `github.com`. Check the
  network or proxy; automatic checks stay silent when offline. A manual check
  reports an error when the newest published release has no `latest.json` yet.
- **No update is offered** — only published, non-prerelease releases are
  visible; draft releases do not appear.
- **An update fails to install** — retry from **Settings → About**. The app must
  be able to write to its installation location (the AppImage directory or
  `/Applications`).
- **The old version still runs after updating** — close and reopen CowBot. On
  Windows the installer may still be finishing.

Report bugs at https://github.com/BerryUIKI/CowBot/issues. For security
reporting, see [SECURITY.md](../SECURITY.md).

## Known limitations in 0.1.x

The [limitations page](LIMITATIONS.md) is the full, current account of what
works, what does not, and which behaviours are deliberate. This section is the
short version for the version you are running.

- The desktop can open a workspace on a self-hosted server from **Settings →
  Server**, but the server itself is covered in [SERVER.md](SERVER.md) and worktrees,
  in-process crew execution, live-turn cancellation, context compaction, and
  process-local session decisions are not available in server mode.
- Channel answers are one turn per addressed agent: no threads as conversation
  scope, and no proactive agent replies to unmentioned messages in group
  channels.
- HTML previews cannot reach the network, external images, or the app, and a
  button inside one cannot send a message back to the agent yet. Reply in the
  composer after using the preview.
- Workspace tools are available in the desktop app only; the CLI's channel
  turns do not expose them. `create_task` queues a pending task and does not run
  the assigned agent automatically.
- Worktrees are local to the machine and are not merged back from CowBot:
  there is no merge or pull-request action, and deleting a task does not delete
  its worktree. Registered project paths, device-local worktree environment
  overrides, and worktree records stay on one machine and are not part of
  workspace packages. Setup and archive scripts are not sandboxed; they run as
  your local user until their timeout.
- Agents cannot be deleted from the UI; edit their name, role, or tools
  instead.
- Sequential Planner → Coder → Reviewer crews; no hierarchical orchestration or
  DAG workflows.
- No retries or rate limiting, and no billing. Token usage is recorded per
  model call and summarised in Settings → Usage, which also shows an estimated
  cost for a model you priced there (or in Settings → Models).
- Context occupancy and compaction use a model-aware token count: exact for
  the OpenAI-compatible families CowBot ships a tokenizer for, and a labelled
  character estimate for every other model, including Claude, DeepSeek, and
  local runtimes. Memory budgets and the next turn's memory block remain
  estimates. Provider-reported usage is authoritative once a call returns.
- The subprocess sandbox is not OS-level isolation.
- Database migrations are forward-only. A database upgraded by a newer CowBot
  cannot be opened by an older one; see [Database schema
  versions](#database-schema-versions) for the confirmation, backup, and
  recovery options.
- Interface languages are English, Simplified and Traditional Chinese, French,
  German, Hindi, Indonesian, Italian, Japanese, Korean, Brazilian Portuguese,
  Latin American Spanish, and European Spanish. Service diagnostics, agent
  profiles, template content, and stored audit reasons are not translated, and
  right-to-left layouts are not implemented.
- Slash commands are executed by the desktop only. The `cowbot` CLI uses the
  same catalogue and parser but does not yet run commands, command history is
  not kept, and `/model` cannot switch to a model on an inactive provider.
- Workspace deletion and renaming are not available in the UI.
- Builds are unsigned; macOS may require approval again after an update.
  Automatic updates cover NSIS, the DMG-installed app, and AppImage; MSI and
  deb installs update manually.
