# What CowBot does today, and what it does not

**Applies to:** CowBot 0.1.17 and the `main` branch at the time of writing.
**Last reviewed:** 2026-11-21.

This page is the honest boundary of the product. It says what works, what does
not, and which behaviours are deliberate choices that may surprise you. The
[roadmap](ROADMAP.md) says when the gaps are planned; this page says what they
are.

If something here contradicts what the app does, the app is right and this page
is stale — please open an issue.

## What works today

CowBot 0.1.17 is a local-first **desktop app and CLI**. The default mode runs
everything on your machine against a SQLite database; an optional self-hosted
server shares a workspace with a small team over HTTP and WebSocket.

| Area | What you can do |
| --- | --- |
| Chats | Direct chat with every agent, group channels, and user-created single or group conversations with two to eight participants |
| Context | Per-participant context meters, manual and automatic compaction, a read-only next-request inspector, and race-safe compaction |
| Memory | A workspace system prompt, conversation system prompts, and scoped memory entries with deterministic recall, a `remember` tool, and reviewed extraction |
| Tasks | Create a task, run a crew, watch assignments and tool calls, approve risky steps, cancel, and inspect history |
| Worktrees | Register a local git project and run a task in its own worktree, with a branch, diff, and discard action |
| Approvals | Risk-based policy, workspace rules, session decisions, Plan mode, and a Bypass Critical tri-state |
| Models | OpenAI Chat Completions, Anthropic Messages, and OpenAI Responses, with endpoint model discovery, several models per provider, one default model separate from connections, and per-conversation model scope |
| Audit | Normalized token usage with cache fields, sealed redacted prompt snapshots with a retention window, and a source-filtered audit view |
| Composer | Sixteen `/commands` as desktop actions, and `/btw` for a side question that never enters the conversation |
| Streaming | Turns stream into a live bubble with a Stop button; a stopped turn keeps what it produced |
| Packages | Export a workspace to `.cowpkg` and import it into a new workspace, with credentials redacted |
| Server | Optional self-hosted HTTP/WebSocket API with accounts, sessions, workspace roles and invitations, a live event stream, API tokens, and workspace data surfaces; `RemoteClient` speaks it. Settings → Server signs in, picks a workspace, reconnects on drop, and switches back to the local workspace. An invitation creates the account it was sent to, so a deployment gains members without an operator, and the desktop manages the roster and the codes (ADR-0066). A deployment can configure one model provider and answer channel turns itself, with no desktop running (ADR-0055) |
| Interface | Thirteen languages (English, Simplified and Traditional Chinese, French, German, Hindi, Indonesian, Italian, Japanese, Korean, Brazilian Portuguese, Latin American and European Spanish), with a language picker, a device-local preference, and an account menu |
| Updates | Signed in-app updates from GitHub Releases on Windows (NSIS), macOS (DMG), and Linux (AppImage) |

## What does not work yet

These are the gaps you are most likely to run into. Each links to where it is
tracked.

### Collaboration and hosting

- **Only a configured server or the desktop runs agent turns.** By default a
  turn executes in the desktop's process with its model provider, so a team
  member without that provider configured cannot make an agent answer. A server
  can be configured to answer channel turns itself through four
  `COWBOT_SERVER_LLM_*` variables ([ADR-0055](ADR/0055-server-side-turn-execution.md)),
  but its agent is deliberately less capable: it can run code and read or write
  files inside `COWBOT_SERVER_WORKSPACE_DIR`, and nothing else. The desktop's
  workspace tools and project worktrees remain local. Running crews, compacting
  context, and preparing worktrees are local to the machine that opened the
  workspace.
- **A group channel has no roster, and a conversation's roster is fixed.** These
  are two different things, and only one of them has an editable list. A group
  channel addresses every agent in the workspace and answers only when a message
  mentions one; it has no membership, so nothing in the app adds agents to it and
  the assistant is now told so rather than inventing a settings panel
  ([ADR-0081](ADR/0081-the-prompt-names-the-room.md)). A user-created conversation
  picks two to eight participants once, at creation, and that roster cannot be
  changed afterwards — a different team means a new conversation
  ([ADR-0032](ADR/0032-group-conversations-and-routing.md)).
- **Some actions are hidden in server mode, not supported remotely.** Settings →
  Server switches between the local workspace and a server, and the controls
  that need this machine disappear rather than failing: running a task, project
  worktrees and repositories, local workspace management, package export and
  import, and compaction. See
  [ADR-0053](ADR/0053-desktop-server-mode.md).
- **An avatar is stored inside the row.** It is a `data:` URL capped at 64 KB,
  so a member list carries every picture rather than a link to one, and a server
  turn that reads thirty members reads their pictures too. A picture is scaled
  to 128×128 in the app before it is sent, which keeps a real one around 10 KB.
  There is no crop control: the middle of the chosen image is used.
- **Switching backends restarts CowBot.** The transport is chosen at startup, so
  connecting, switching a server workspace, or returning to local mode reloads
  the window. The saved session survives the restart; only Disconnect forgets it.
- **A profile is a whole environment, and by default switching one restarts CowBot.**
  Locally each profile is its own database — its own name, picture,
  conversations, agents, tasks, and memory — and a restart-based switch opens a
  different file, which the process cannot do in place
  ([ADR-0084](ADR/0084-profiles-in-the-account-menu.md)). A switch is refused
  while a turn or run is in flight rather than interrupting it.
- **Profiles in windows only cover local profiles.** With **Open profiles in
  windows** on, each profile opens in its own window with its own runtime
  ([ADR-0089](ADR-0089-one-runtime-per-window.md)). The switch and the restored
  window list describe the local mode only: a device in server mode has one
  saved session and no second server window, and the window switch itself is
  one device-wide preference. There is still one window per profile — opening
  one that is already open focuses it — and the device still runs one process,
  so a crash in one window ends them all.
- **Hosted turns cannot run commands or read or write host files through agent tools.**
  These tools are self-hosted only. Their absence does not establish full tenant
  isolation ([ADR-0078](ADR/0078-hosted-turns-without-host-tools.md)).
- **Credits have no payment provider.** A hosted deployment charges an account
  for the turns it starts, and the only way to add money is a redeem code minted
  by the deployment owner — there is no card, app-store purchase, or invoice
  flow ([ADR-0077](ADR-0077-credits-and-hosted-profile.md)). Billing is also
  one-provider-deployment-wide: there is no per-workspace provider or budget
  yet. Settlement uses provider-reported usage per reply; the initial hold is
  sized for one call, not every possible call in a multi-call reply.
- **The official API's wallet is read-only apart from redeem codes.** Settings →
  Models shows the balance, the holds, and the ledger of the account shared with
  `cowbot.top`, and redeems a code there, so an empty balance is visible before a
  turn fails
  ([ADR-0079](ADR/0079-official-api-as-a-model-provider.md)). Nothing in the app
  creates money: there is no card or crypto checkout, and a top-up happens on
  `cowbot.top`. The panel needs a signed-in account, because a key entered
  through **Use an API key** carries no session to read a balance with — that
  state shows the key and its models only. That key is checked against
  `/v1/models` and is accepted even when the balance is empty — every account
  starts at $0 — and the provider it creates takes the gateway's public model
  list, not what that particular key may call. Removing it from the device leaves
  the key itself on `cowbot.top`, where it has to be revoked. The official model
  list reports no context windows yet, so those models are counted with the
  estimator.
- **An avatar is stored inside the row.** It is a `data:` URL capped at 64 KB,
- **An invitation code travels out of band.** The server sends no mail, so an
  inviter copies the code from Settings → Server and delivers it however they
  already talk to that person. The code is shown once — the server keeps only a
  hash — so a lost code means revoking it and minting another.
- **The member list is a snapshot.** There is no membership event on the live
  stream, so someone joining or changing role from another device appears after
  **Refresh** or the next time the panel opens, not immediately.
- **A workspace is created through the API, not the app.** Settings → Server
  manages the roster and invitations of the workspace this device has open; it
  cannot create a workspace.
- **Remote access is limited to the served surfaces.** The server exposes HTTP
  and a workspace-scoped WebSocket, and `RemoteClient` implements the `Client`
  trait, but there is no public API reference or SDK beyond that Rust client. A
  local-mode workspace still lives in one SQLite file on one machine.
- **A turn running in another device's process is not streamed here.** A
  *server-run* turn streams as it is written, its bubble closes when it ends, and
  the composer's stop control reaches it through the API (ADR-0067). What does
  not cross the network is a turn a desktop runs itself: the socket carries the
  stored message, not the deltas, because the turn lives in that process and not
  on the server. So a remote viewer of a desktop turn sees the answer when it
  lands, and cannot stop it. A dropped stream reconnects on its own and the
  window reloads what it missed.
- **A server turn has no spending ceiling.** A deployment that answers turns
  itself spends on a model with nobody present. The approval gate bounds which
  tools run, not how many tokens a turn uses, and there is no per-workspace
  budget yet. A turn's context size *is* bounded when the operator sets
  `COWBOT_SERVER_LLM_CONTEXT_WINDOW`: a full conversation branch is then skipped
  rather than sent, the same way a full group participant is.
- **Server-side group routing skips the capacity gate unless a window is set.**
  A group conversation normally skips a participant whose context branch is
  full, using the window the desktop knows from its model metadata. The server
  passes one only when the operator declares `COWBOT_SERVER_LLM_CONTEXT_WINDOW`,
  so without it a full branch surfaces as a turn failure instead of a skip.
- **The server has no rate limiting.** A shared deployment has no per-user or
  per-workspace request ceiling; an API token or session can issue requests as
  fast as the client and proxy allow. `429` responses are handled by the desktop
  client if a proxy adds them, but the server does not produce them.
- **A write that fails mid-flight is not retried.** Reads are retried up to three
  times over about 600 ms; a create, edit, or approval decision that fails is
  reported so you can decide whether to repeat it, because the API has no
  idempotency key and a silent replay could duplicate it.
- **The desktop checks the server's API version and refuses a mismatch.** A
  server and a desktop from different protocol versions report the mismatch with
  both numbers instead of failing later on an unexpected response; update the
  older side.

- **Four IM platform adapters ship: Mattermost, Telegram, Slack, and Feishu.**
  All four dial out — a Mattermost or Slack bot over a WebSocket, a Telegram bot
  by long polling, a Feishu app over its long connection — so the deployment needs
  no inbound surface for any of them
  ([ADR-0057](ADR/0057-mattermost-adapter.md),
  [ADR-0058](ADR-0058-telegram-adapter.md),
  [ADR-0059](ADR-0059-slack-adapter.md),
  [ADR-0061](ADR-0061-feishu-adapter.md)).
- **A webhook transport means exposing CowBot to the internet**
  ([ADR-0062](ADR/0062-webhook-transports.md)). Every adapter defaults to an
  outbound transport precisely so that is not required; choosing a webhook trades
  that away for a public hostname, a certificate, and a reverse proxy. The
  endpoint verifies every request before parsing it, but the proxy's request-size
  limit is the only bound on an unauthenticated caller.
- **The three webhook transports are not tested against the live platforms.** The
  signing and decryption schemes are covered by unit tests, a published AES test
  vector, and route tests; a deployment is the first place a real platform's
  signature is checked end to end.
- **One process per Slack or Feishu app.** Slack reports how many connections an
  app holds and Feishu delivers each event to one connection at random, so two
  servers on the same app token each see a subset of the traffic and answer with
  the wrong binding table or twice.
- **A Telegram bot cannot read history and cannot open a private chat.** It sees
  only updates delivered while it is polling, so a CowBot channel cannot be
  backfilled from an existing Telegram conversation, and a person has to message
  the bot once before it can post to them.
- **Attachments are stored and named, not understood.** A file somebody sends is
  written below the deployment's tool root and its path is appended to the message
  text, so an agent can read a text file with `read_file` and inspect anything with
  `execute_code` ([ADR-0060](ADR-0060-im-approvals.md)). **It cannot see an
  image**: the LLM layer's message content is a string in every protocol, so a
  photo of a whiteboard is a path, not a picture. Up to four files per message are
  kept and each may be up to 20 MB; the rest are named in the text as not kept.
- **An answer is never sent back as a file.** There is no rule for which of the
  files a turn wrote is the deliverable, so outbound attachments are not built.
- **An answer a platform refuses for rate limiting loses that chunk.** Telegram's
  poll loop honours `retry_after`; a mirrored reply is posted once per chunk and a
  refusal is logged rather than retried.
- **The bot must be able to reach every conversation it is bound to.**
  Mattermost delivers posts only for channels the bot has joined; Telegram only
  from chats the bot was added to, and in a Telegram channel only when it is an
  administrator; Slack needs the bot invited; Feishu needs `is_in_chat` to answer
  true. A binding that misses the requirement is silent rather than broken.
  Bindings are checked when they are created — the response says `reachable`,
  `unreachable`, or `unknown` — and at startup, where a problem posts a notice
  into the CowBot channel it points at
  ([ADR-0057](ADR/0057-mattermost-adapter.md),
  [ADR-0058](ADR/0058-telegram-adapter.md),
  [ADR-0060](ADR-0060-im-approvals.md)). A bot removed from a chat after startup
  is not noticed until the next restart.
- **An approval decided in the IM is attributed to a bridge user id.** The audit
  trail and `tool_calls.approved_by` join on `users.id`, so what they show is
  `bridge:slack:i1:U024` rather than a name; the name is on the bridge user row
  and rendering it is a UI change that has not been made. A refusal is invisible in
  Slack, whose interaction socket has no way to show a toast without an inbound
  request.
- **A refused attachment leaves the message but not the file.** A download that
  fails — a private file the bot cannot read, one deleted between the event and
  the fetch — is reported in the text as "not kept"; nothing retries it later.
- **A stored attachment is readable by any turn on the server.** The tool root is
  per deployment rather than per workspace, and the file tools are rooted rather
  than confined, so an agent that walks out of the root is stopped by the approval
  gate and not by the filesystem.
- **A second bot in a bound channel is treated as a person.** Mattermost does not
  mark a post as coming from a bot, so the adapter cannot reuse the shared echo
  guard for one and two bots would answer each other.
- **A Mattermost disconnect does not recover what was missed.** The socket reconnects
  with backoff, but posts sent while it was down are gone; Mattermost has no
  resume-from-id over this transport.
- **An integration's configuration is stored unencrypted.** A bot token is kept
  as JSON in the deployment's database; a reader of that file sees it. It never
  appears in an API response, a log line, or a `.cowpkg`, but there is no
  encryption at rest and no key management.
- **Each IM account becomes a CowBot user.** A platform account that writes to a
  bound channel is provisioned a `Member` row on first sight, with no password so
  it cannot sign in. In a large tenant the user list grows with the IM directory,
  and no retention action removes an account that stopped writing.
- **Automations run only where a runtime is open.** A local profile's automations
  tick while the desktop app is open (a slept-through slot runs once or is
  recorded as `skipped_missed` within the grace); a deployment without
  `COWBOT_SERVER_LLM_*` stores automations but runs none. Automations are not
  yet part of `.cowpkg` and have no per-automation quota. A failed post-run
  channel delivery is recorded on the run and retried on demand
  (`retry_automation_delivery`), not re-delivered automatically, and the retry
  needs the stored task output (ADR-0096).
- **Desktop focus and export guards are covered by unit tests only.** `Modal`
  focus containment/inert background and `SelectMenu` scroll/`aria-activedescendant`
  are implemented (ADR-0096) but there is no browser component test runner, and
  `replace_package_file` uses backup-then-restore rather than an atomic
  platform replace API.
- **Connector authorization is per binding and enforced per process.** A
  binding's asker list is checked when an inbound IM message reaches the
  pipeline, so a sender outside it cannot store a message, start a turn, or
  decide an approval card in that room. The desktop has no tool to add an asker
  from the refusal note itself: the workspace owner or an administrator edits
  the list in Settings → Integrations. The private refusal note requires the
  platform to open a direct channel; when it cannot, the note goes to the
  conversation. Attribution covers channel-turn tasks, conversation-turn tasks,
  automation tasks from connector events, approval audit targets, and IM
  approval cards; an outbound mirrored reply carries no attribution line of its
  own.
- **Worktree scripts are not sandboxed.** A repository's `cowbot.yaml` setup
  and archive scripts run with the user's environment in the checkout with a
  timeout, not through the approval sandbox, because they run before the first
  turn or at discard. Shared directories use APFS clone/copy when available and
  fall back to symlink; copies of large ignored trees still cost time when the
  filesystem cannot clone. Conversation worktrees are local-only (server mode
  reports that plainly), and a worktree status comment is free text — it does
  not change run status or notify anyone. A worktree is isolation and parallel
  work; it is orthogonal to permission modes and never presets one (ADR-0092).
- **Session status is device-local and derived.** One working / needs you /
  done / blocked / idle status per sidebar session is derived from existing
  turn, assignment, approval, and message rows, with sidebar and inspector
  glyphs, a board view, an unread bell, mark-unread, per-session and
  per-workspace mute, and notification coverage for agent replies plus a
  device-local sound choice (ADR-0093). The read markers and mutes live in
  `session-state.json` on this device and do not travel with a `.cowpkg` or to
  another device; there is no tray badge or cross-device unread count.
  Notifications remain English-only (ADR-0065).
- **Importing another bot application is best effort.** Settings → Team and
  `cowbot import-bot` read a folder's persona, memory notes, skills, and
  schedules through recognised conventions only (ADR-0094). Key, login, session,
  database, configuration, and history files are never opened, secret-looking
  lines are dropped as a best effort (the plan shows the count), and unknown
  file shapes stay behind. Credentials are never imported: abilities and
  connector platforms are listed for reconnect. Imported automations arrive
  paused, and a re-run updates only new or changed source items while keeping
  user edits through a per-workspace manifest (`external_bot_imports`, not
  exported in `.cowpkg`). The import is local-only; a server-mode device shows
  the local-runtime note.
- **Source ratchets cover the largest files only in lowering their caps.**
  `desktop/scripts/check-ratchets.mjs` fails CI when a tracked source file
  exceeds its `ratchets.json` cap (1,000 lines by default) or when a
  TypeScript suppression, explicit `any`, or Rust `#[allow(...)]` moves away
  from its pinned count (ADR-0095). Files such as `styles.css` (≈7.9k lines),
  `App.tsx` (≈3.7k), `commands.rs` (≈100 lines root plus 18 domain modules),
  `crates/cowbot-core/src/conversation.rs` (≈1.7k), and `SettingsView.tsx`
  (≈1.8k) still carry individual caps set to their pre-split sizes; raising
  one is allowed only as a visible change to `ratchets.json` and they are
  lowered as later work splits them. Custom lint rules and performance audits
  are not part of the ratchet.

### Isolation and security

- **The sandbox is not an isolation boundary.** Code execution runs as your host
  user in a subprocess. It is not a container, VM, or OS sandbox, and it does not
  cap memory, block the network, or guarantee that every child process dies. See
  [SECURITY.md](../SECURITY.md).
- **File tools are unrestricted.** They join paths against a base directory but
  do not enforce traversal or symlink containment.
- **Risk classification is a conservative approximation, not a shell parser.**
  A command is split on `&&`, `||`, `;`, `|`, `&`, and newlines, and each part is
  graded on its own. The split does not track quoting, so an operator that only
  appears inside a quoted argument also splits the command; the pieces then
  grade as unrecognised, which makes the call riskier than it is rather than
  safer. The same caution applies the other way for calls whose contents the
  rules cannot read at all — an inline interpreter program (`bash -c`,
  `python -c`), a command substitution, or an unknown tool — which always wait
  for a person instead of a model decision (ADR-0069).
- **No secrets management.** Provider API keys live in environment variables and
  the desktop's local `config.json`; they are never returned to the frontend.
  There is no vault, rotation, or per-agent scoping.

### Orchestration

- **Delegation is bounded and local.** An agent whose profile allows delegation
  can hand part of its task to another agent (ADR-0086). The assignment tree is
  live: the child runs, the parent parks, and the parent is woken with the
  child's output. Three rails bound it — a depth limit of 8, a per-root request
  budget, and a refusal to hand work back to an ancestor agent — and they are
  enforced in the service, so a model cannot talk its way past them. The tool is
  refused in server mode, which hosts no scheduler, and a delegated child's
  question is answered by its coordinator rather than by you.
- **No hierarchical orchestration or DAG workflows.** The assignment scheduler
  handles depth and concurrency but cannot express a graph: there is no
  message-passing layer between assignments, no decision gates, and no plan
  approval that spans a group of tasks. [ADR-0086](ADR/0086-delegation-runs-on-the-assignment-tree.md)
  records why a mailbox and gates stay deferred.
- **`create_task` still queues work nothing runs.** A task the main assistant
  creates is a pending task a person has to start; only `delegate` runs what it
  creates, because only it is bound to the tree that will run it.
- **No consolidated group-plan approval** and no turn grouping in the background
  panel. Each participant's work is approved and shown on its own.
- **Group routing is mention-, router-, or default-based.** Reply rotation,
  participant mute, and reply cleanup are tracked in [#183](https://github.com/BerryUIKI/CowBot/issues/183).
- **A worktree branch cannot be merged back or opened as a pull request from the
  app.** Inspect the diff and use normal git tooling.

### Knowledge and retrieval

- **Recall is lexical, not semantic.** Memory recall is deterministic and
  budgeted over an FTS5 index with a `LIKE` fallback. There are no embeddings, no
  vector store, and no project knowledge base.
- **No prompt-cache optimisation.** Anthropic and Responses prompt caching is M5.

### Audit and accounting

- **Audit events and tool calls are not linked to the prompt snapshot that
  produced them.** The audit view lists snapshots on their own; you cannot yet
  click through from a tool call to the exact request.
- **Token counting is exact only for OpenAI-compatible families.** `o200k_base`
  and `cl100k_base` are compiled in; Claude, DeepSeek, and local runtimes use a
  labelled character estimate.

### Desktop and CLI

- **Closing the window does not quit.** CowBot hides to a tray icon so agent
  turns and crew runs keep going. Settings → General turns that off if you want
  close to mean quit ([ADR-0064](ADR/0064-desktop-background-residency.md)).
- **A skin cannot move the layout.** Settings → Appearance offers six built-in
  skins plus custom ones, each with a light and a dark palette and a
  light/dark/system mode. A skin can change colors, fonts, corner shape,
  shadows, and a page background, but not spacing or structure. A custom skin
  cannot set arbitrary fonts, only the three built-in stacks, and a background
  image is capped at about 2 MB after the app scales it down
  ([ADR-0085](ADR/0085-interface-skins.md)).
- **The window chrome follows the platform.** On macOS the OS draws the traffic
  lights and the rounded frame, and the app's title row only lays out around
  them. On Windows and Linux the app draws its own square title row with its
  own minimize, maximize, and close buttons, because those platforms ship a
  frameless window ([ADR-0087](ADR/0087-native-macos-window-chrome.md)). The
  macOS inset is a fixed 78px: it covers the buttons as the OS positions them
  today, and a future macOS release that moves them would need that number
  adjusted rather than measuring the buttons at runtime.
- **The tray may be invisible on Linux.** A desktop without an AppIndicator
  extension (a bare GNOME session, for instance) does not show status icons, and
  a hidden window is then only reachable through the account menu's quit —
  which is to say not at all. Nothing detects this and warns you.
- **Notifications are English and largely unclickable.** A finished run and a
  waiting approval raise a system notification while the window is hidden
  ([ADR-0065](ADR/0065-desktop-notifications.md)), but its title and body are
  always English whatever the interface language, because the shell cannot read
  the locale. On Windows a click is only reported while the toast is still on
  screen; once it has gone to the Action Center, clicking reopens the app but
  tells it nothing about which task the notification was for. Channel replies
  never notify, so a reply that arrives while you are away is invisible.
- **A notification is not retracted.** A toast shown for a run that was
  cancelled from another device, or that failed a moment later, stays on screen
  until dismissed.
- **Slash commands are executed by the desktop only.** The CLI shares the
  catalogue and parser but does not run commands. There is no command history,
  and `/model` cannot reach a model on an inactive provider.
- **A side question cannot use conversation history**, by design.
- **The CLI cannot create group conversations**, and it does not render the
  desktop's panels.
- **Database migrations are forward-only.** An older CowBot cannot open a
  database a newer one upgraded; the desktop upgrades at launch behind a copy
  it writes first, and refuses a newer database with recovery choices instead
  of starting. A copy that cannot be written is the one case that still asks.
  The CLI upgrades without asking. Development builds use their own `dev` data
  directory so they cannot upgrade an installed workspace.
- **Interface localisation covers the desktop chrome.** Thirteen interface
  languages are shipped: English, Simplified and Traditional Chinese, French,
  German, Hindi, Indonesian, Italian, Japanese, Korean, Brazilian Portuguese,
  Latin American Spanish, and European Spanish. Service diagnostics, agent
  profiles, template content, stored audit reasons, and the CLI remain in
  English; right-to-left layouts and plural categories beyond one/other are not
  implemented.

## Deliberate surprises

These are not bugs. They are choices that behave differently from what you may
expect.

- **Closing the window leaves CowBot running.** It is in the system tray, not
  gone, and it is still answering. Use Quit CowBot in the tray menu or the
  account menu to end it — the × only hides it.
- **Slash commands never become messages.** `/clear`, `/compact`, `/rename`, and
  the rest act on the app; they do not post anything into the chat, and they do
  not appear in the transcript.
- **`/btw` answers are ephemeral.** The answer is in a panel, not the
  conversation. Dismiss it or switch chats and it is gone. The agent will not
  remember it, because nothing was written to the conversation. A side question
  does leave two hidden rows behind — a `side_question` task and a `cancelled`
  assignment, so a tool call has an approval to hang from — and nothing prunes
  them yet. Its cost is still recorded, as a `side_question` call, so audit
  stays honest.
- **A path that starts with `/` is still a message.** `/usr/bin/env python` is
  sent as text; the command menu only takes over while the draft is a single
  `/` token, and Escape overrides an unknown token.
- **Context commands require a user-created conversation.** In a channel or an
  agent's direct chat there is no independent branch to compact or clear, so
  those commands decline instead of guessing.
- **A summary compacted before 0.1.20 keeps its old role.** Summaries used to be
  stored as system entries; they are now stored as user-side history so a
  provider cannot lift them into the agent's system prompt. Existing rows are
  not rewritten — they send as system messages until that branch is compacted
  again.
- **A stopped turn is kept, not discarded.** Stopping mid-reply stores what the
  model produced with a `_[Stopped]_` marker, so a reload shows what you saw.
  The alternative — silently discarding it — loses work you may want.
- **Group replies are not blocked on a full branch.** A full participant is
  skipped with a chip, and the rest of the turn continues, rather than failing
  the whole send.
- **Workspace packages never carry device-local state.** Prompt snapshots, LLM
  usage, group turn rows, and model providers stay on the device that produced
  them.
- **A schema upgrade is one-way.** CowBot warns on a startup screen and offers
  a copy, at launch and without asking ([ADR-0082](ADR/0082-upgrades-run-at-launch.md)),
  but the upgraded file cannot be opened by an older build. Recovery restores a backup or starts an empty
  workspace; it never deletes the database it replaces.
- **Only one CowBot process runs at a time.** Launching the app again focuses an
  open window instead of starting a second copy. With profiles in windows, the
  extra windows belong to that one process and are not separate instances
  ([ADR-0089](ADR-0089-one-runtime-per-window.md)). A development build is
  exempt: it keeps its own data under `dev/`, so it can run beside the installed
  app.
- **Builds are unsigned.** macOS may ask you to allow CowBot again after an
  update, and Windows may show a SmartScreen prompt. See
  [ADR-0014](ADR/0014-desktop-release-builds.md).

## Getting help

- **Something is broken:** open an issue with the app version (Settings →
  About), the platform, and what you expected.
- **A security problem:** follow [SECURITY.md](../SECURITY.md); do not post
  exploit details publicly.
- **You want a feature:** check the [roadmap](ROADMAP.md) and the open issues
  first, then open one describing the workflow you are trying to complete.

See also the [user guide](USER_GUIDE.md), the [developer guide](DEVELOPMENT.md),
and the [decision records](ADR/README.md).
