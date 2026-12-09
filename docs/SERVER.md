# CowBot server

CowBot runs two ways from one codebase: a **local** desktop app (one person, one
machine, SQLite in the app data folder) and a **self-hosted server** (a small
team sharing a workspace over HTTPS). This page covers the server.

> **Status.** The server is Phase 2 and under active development. It hosts
> accounts, workspaces, roles, channels, messages, tasks, approvals, audit, API
> tokens, a live event stream, memory, conversations and their context,
> previews, recorded prompts, templates, and package transfer. A desktop
> connects to it from Settings → Server (ADR-0053). Agent turns run in the
> desktop's process with its model provider unless you set the four
> `COWBOT_SERVER_LLM_*` variables, which let the server answer channel turns
> itself (ADR-0055); without them the server stores and serves state rather
> than executing work. Treat it as a small-team deployment on a network you
> control, not a public service.

## What it needs

- One machine, or a container runtime.
- One writable directory for the SQLite database.
- A domain name and a TLS-terminating proxy if it is reachable from outside the
  host. The server does not terminate TLS itself.

## Configuration

Every setting has an environment variable and a default that keeps a
single-machine trial working.

| Variable | Default | Meaning |
| --- | --- | --- |
| `COWBOT_SERVER_DATABASE` | `cowbot-server.db` | SQLite file the server owns |
| `COWBOT_SERVER_ADDRESS` | `127.0.0.1:8787` | Listen address |
| `COWBOT_SERVER_OWNER_NAME` | `Owner` | Display name of the first account |
| `COWBOT_SERVER_OWNER_EMAIL` | `owner@cowbot.local` | Sign-in email of the first account |
| `COWBOT_SERVER_WORKSPACE` | `Team Workspace` | Workspace created on an empty database |
| `COWBOT_SERVER_SESSION_HOURS` | `336` (two weeks) | Session lifetime |
| `COWBOT_SERVER_LOGIN_ATTEMPTS` | `10` | Failed sign-ins per source before refusal |
| `COWBOT_SERVER_LOGIN_WINDOW_SECS` | `900` | Rate-limit window |
| `COWBOT_SERVER_WORKSPACE_DIR` | `cowbot-workspace` | Directory the file tools are rooted at and the sandbox runs in |
| `COWBOT_SERVER_LLM_PROTOCOL` | unset | `openai-chat`, `anthropic`, `openai-responses`, or `mock` |
| `COWBOT_SERVER_LLM_BASE_URL` | unset | Provider endpoint; required for every protocol but `mock` |
| `COWBOT_SERVER_LLM_API_KEY` | unset | Provider key; never written or returned by the API |
| `COWBOT_SERVER_LLM_MODEL` | unset (or `mock`) | Model every channel turn is answered with |
| `COWBOT_SERVER_LLM_CONTEXT_WINDOW` | unset | The model's context window, so a full conversation is skipped rather than sent |
| `COWBOT_SERVER_LLM_MAX_OUTPUT_TOKENS` | unset | The model's output limit, subtracted from the window |
| `COWBOT_SERVER_PROFILE` | `self-hosted` | `self-hosted` or `hosted` ([ADR-0077](ADR/0077-credits-and-hosted-profile.md)) |
| `COWBOT_SERVER_REGISTRATION_ENABLED` | `false` (`true` on `hosted`) | Whether `POST /api/v1/auth/register` creates accounts |
| `COWBOT_SERVER_SIGNUP_BONUS_USD` | `0` | Trial credit a new account receives |
| `COWBOT_SERVER_PRICING_FILE` | unset (required for hosted with an LLM) | JSON price table, USD per million tokens |

### Credits and the hosted profile

`COWBOT_SERVER_PROFILE=hosted` turns the deployment into the official hosted
server: open registration and per-account credit billing
([ADR-0077](ADR/0077-credits-and-hosted-profile.md)). Money is stored as
micro-USD; a turn reserves its worst case before the provider is called and
settles to the actual usage afterwards, and an account with nothing spendable is
answered with a top-up notice instead of a model reply.

Hosted model traffic requires a price table. Point
`COWBOT_SERVER_PRICING_FILE` at a JSON file in the same shape the `api-cowbot`
gateway documents, so its table can be copied as-is:

```json
{
  "deepseek-v4.1-flash-1017": { "input": 0.27, "output": 1.1, "cached": 0.07 },
  "gpt-4o-mini": { "input": 0.15, "output": 0.6, "cached": 0.075 }
}
```

Prices are USD per million tokens; `cached` is optional and falls back to the
input rate. Hosted startup with an LLM requires an entry for its configured
model, with finite positive input/output rates and a finite nonnegative cache
rate if specified. Hosted conversations using another model also need a valid
entry before they can call the provider. Self-hosted deployments do not bill
turns.

To put the official server in front of the `api-cowbot` relay, point the four
`COWBOT_SERVER_LLM_*` variables at it — it speaks `openai-chat`, or `anthropic`
for its `/v1/messages` endpoint:

```bash
COWBOT_SERVER_PROFILE=hosted \
COWBOT_SERVER_PRICING_FILE=data/pricing.json \
COWBOT_SERVER_LLM_PROTOCOL=openai-chat \
COWBOT_SERVER_LLM_BASE_URL=https://api-cowbot.example/api/v1 \
COWBOT_SERVER_LLM_API_KEY=sk-... \
COWBOT_SERVER_LLM_MODEL=deepseek-v4.1-flash-1017 \
cowbot-server
```

Only the deployment's owner account (`COWBOT_SERVER_OWNER_EMAIL`) may mint
redeem codes:

```bash
curl -X POST https://your-server/api/v1/credit/redeem-codes \
  -H "Authorization: Bearer $OWNER_SESSION" \
  -d '{"count": 10, "amount_usd": 5, "batch": "launch"}'
```

The response carries the plaintext codes once; the database keeps only their
hashes. A customer redeems one from Settings → Server, or with
`POST /api/v1/credit/redeem`.


A value that does not parse stops the server with a message rather than silently
falling back — a mistyped listen address should not move the server somewhere
unexpected.

### Answering channel turns

The four `COWBOT_SERVER_LLM_*` variables are all-or-nothing. Set none and the
server stores a posted message and runs no turn, which is what a server has
always done: the reply is the job of whichever desktop holds the model
provider. Set all of them and the server answers a message that mentions an
agent itself, with no desktop in the loop — see
[ADR-0055](ADR/0055-server-side-turn-execution.md).

```bash
COWBOT_SERVER_LLM_PROTOCOL=openai-chat \
COWBOT_SERVER_LLM_BASE_URL=https://api.openai.com/v1 \
COWBOT_SERVER_LLM_API_KEY=sk-... \
COWBOT_SERVER_LLM_MODEL=gpt-4o \
cowbot-server
```

Setting only some of them is a startup error naming the missing one, rather than
a server that starts and then fails every turn.

`COWBOT_SERVER_LLM_PROTOCOL=mock` answers with an echo provider and needs
neither a key nor an endpoint. It exists so a deployment can be stood up and
tested end to end without spending on a model, and so the acceptance tests run
in CI.

**Host tools are self-hosted only.** Self-hosted turns can run code and use
file tools rooted at `COWBOT_SERVER_WORKSPACE_DIR`. Risky calls are subject to
approvals, listed at `GET /api/v1/workspaces/{id}/approvals`. A subprocess
working directory is not a tenant isolation boundary. Hosted turns do not
register `execute_code`, `read_file`, or `write_file`, even if an agent or an
approval rule names them ([ADR-0078](ADR/0078-hosted-turns-without-host-tools.md)).
The directory is still used to store IM attachments. Neither profile registers
the desktop's workspace tools.

Two limits are worth knowing before deploying this: a turn running inside
someone's desktop process is not streamed to another device, and only the roles
that can write can stop a turn. A turn the server runs itself is streamed as it
is written and can be stopped through the API.

### IM integrations

``cowbot-integrations` is the shared layer every IM adapter sits on: channel
bindings, an inbound pipeline that dedupes a platform's retried delivery and
attributes the message to the person who wrote it, and an outbound mirror that
posts an agent's reply back into the IM
([ADR-0056](ADR-0056-im-integrations.md)).

An Owner or Admin configures one from the desktop's **Settings → Integrations**,
or directly:

```
POST   /api/v1/workspaces/{ws}/integrations                    create
GET    /api/v1/workspaces/{ws}/integrations                    list (any member)
DELETE /api/v1/workspaces/{ws}/integrations/{id}               retire
GET    /api/v1/workspaces/{ws}/integrations/{id}/bindings      list
POST   /api/v1/workspaces/{ws}/integrations/{id}/bindings      bind
DELETE /api/v1/workspaces/{ws}/integrations/{id}/bindings/{external}
```

The configuration — endpoint, bot token, signing secret — is sent once on create
and **never returned**. It is stored as JSON in the database with no encryption at
rest, so a reader of that file sees a bot token.

**All four platforms this build names are supported**
([ADR-0057](ADR-0057-mattermost-adapter.md),
[ADR-0058](ADR-0058-telegram-adapter.md),
[ADR-0059](ADR-0059-slack-adapter.md),
[ADR-0061](ADR-0061-feishu-adapter.md)). Their configurations are:

```json
{ "base_url": "https://chat.example.com", "bot_token": "…" }
```

```json
{ "bot_token": "123456:ABC-DEF…" }
```

```json
{ "bot_token": "xoxb-…", "app_token": "xapp-…" }
```

```json
{ "app_id": "cli_…", "app_secret": "…", "domain": "feishu" }
```

The Mattermost bot's own user id and the server's post size limit are read from
the server, so those are the only two values to supply. Telegram needs only the
token BotFather issued; `api_base` is optional and points a deployment at a
self-hosted Bot API server. Slack needs two tokens — the `xoxb-` bot token for the
Web API and an `xapp-` app token with `connections:write` for Socket Mode — and
its signing secret is **not** required, because Socket Mode has no inbound
request to verify. Feishu needs the app id and secret; `domain` selects
`feishu` (default) or `lark`, and an encrypt key is neither accepted nor needed,
because this build uses Feishu's long connection rather than its webhook.

**No adapter needs an inbound surface.** A Mattermost bot opens a WebSocket to its
own server; a Telegram bot long-polls `getUpdates`; a Slack app opens a Socket
Mode WebSocket; a Feishu app opens its long connection. None needs a public DNS
name, a reverse proxy, or TLS termination in front of CowBot, which also means
none needs a signature check or a replay window.

**One Slack or Feishu app, one CowBot process.** Slack reports the number of
connections an app holds and Feishu delivers each event to one connection at
random, so two servers started on the same app token each receive a subset of the
events — and answer with the wrong binding table or twice. Run one process per
app. Telegram has the same rule for a different reason: `getUpdates` returns `409`
to a second poller, which the adapter reports rather than retries.

**A Telegram binding is a chat id, which is a signed integer.** Get it from the
group or channel, or from the person's first message to the bot. A bot cannot open
a private chat: the person has to message it once before the binding can post. A
Slack binding is a channel id beginning `C`, `G`, or `D`, and the bot has to be
invited with `/invite`. A Feishu binding is a `oc_…` chat id, and the bot has to
be added to the chat.

**A webhook transport is the alternative to dialling out**
([ADR-0062](ADR/0062-webhook-transports.md)). Each adapter's `transport` field
chooses, and the default for every one of them is the outbound transport that
needs no public URL:

```json
{ "bot_token": "xoxb-…", "app_token": "xapp-…",
  "transport": "events_api", "signing_secret": "…" }
```

```json
{ "bot_token": "123456:ABC…", "transport": "webhook", "secret_token": "…" }
```

```json
{ "app_id": "cli_…", "app_secret": "…", "transport": "webhook",
  "verification_token": "…", "encrypt_key": "…" }
```

Each secret is required by the transport that reads it and refused at create time
when it is missing: an endpoint that accepts unsigned traffic is an endpoint
anyone can drive.

The URL to register with the platform is
`https://<your-host>/api/v1/integrations/<integration id>/webhook`. Telegram and
Slack both take it in their own console; Feishu wants it under Event Subscriptions
with the transport set to a request URL rather than a long connection.

**A webhook deployment must be reachable from the internet.** That means a public
hostname and TLS in front of CowBot — `deploy/` already runs Caddy for this — and
it means the reverse proxy's request-size limit is the only bound on what an
unauthenticated caller can make CowBot read. Set one. The endpoint itself verifies
every request before parsing it, and answers 404 for any integration id it does not
serve, so an id that was revoked or never existed is indistinguishable from one
this build cannot run.

Telegram cannot poll and receive a webhook at the same time: `getUpdates` answers
`409 Conflict` to whichever asks second, so choosing the webhook transport stops
polling rather than racing it.

**An agent that needs approval asks in the IM**
([ADR-0060](ADR-0060-im-approvals.md)). Telegram gets an inline keyboard, Slack a
Block Kit message, Feishu an interactive card; Mattermost gets a post whose reply
is read as the answer, because it has no native buttons outside an interactive
integration. Only the person who asked and a workspace administrator may decide;
anyone else is refused, and the refusal is shown to them. The card is revised once
decided. `COWBOT_SERVER_APPROVAL_TIMEOUT_SECS` sets how long a request waits
(default `900`) — the desktop's five minutes is one meeting away from expiring.

An integration starts with the server, and only when a model provider is
configured: a bot that stores a question and cannot answer it is worse than one
that is not running. Retire one through the API and restart to stop it.

**The bot must be able to reach the conversation it is bound to.** Mattermost
delivers posts only for channels the bot has joined; Telegram delivers only from
chats the bot was added to, and in a Telegram channel it must be an administrator
to post at all; Slack needs the bot invited and `conversations.members` to list
it; Feishu needs `is_in_chat` to answer true. Either way a binding that misses the requirement is silent rather
than broken. Two things check it: a bind responds with a `health` of `reachable`,
`unreachable`, or `unknown` and the reason, and startup posts a notice into the
CowBot channel of any binding that cannot receive. `unknown` means the check could
not run — it is never treated as success. A bot removed from a chat after startup
is not noticed until the next restart.

Setting `COWBOT_SERVER_LLM_CONTEXT_WINDOW` is worth the effort. A conversation
whose branch no longer fits is then skipped with a notice instead of being sent
and failing at the provider — and compaction, when the conversation has
auto-compaction on, runs inside the turn with the same provider. Without it the
server has no idea how large the model's window is, so it does not attempt
either.

## Running from source

```bash
cargo build --release -p cowbot-server
./target/release/cowbot-server
```

On an empty database the server creates the owner account and one workspace and
prints the generated password **once**:

```
Created owner account owner@cowbot.local
  password: 4ac739fc9c9982c619346ac2fa4e48328c6b
  Change it from POST /api/v1/auth/password after signing in.
```

Save it, sign in, and change it. On an existing database the server starts
unchanged and prints nothing.

## Running with Docker Compose

`deploy/` has a two-service Compose file: the server, and Caddy in front of it
terminating TLS.

```bash
cd deploy
cp .env.example .env          # set COWBOT_OWNER_EMAIL and the domain
# edit Caddyfile: replace team.example.com with your name
docker compose up -d
docker compose logs server | grep "password:"
```

The server binds to loopback inside the compose network, so only the proxy can
reach it. That is what lets the server trust `X-Forwarded-For` for sign-in rate
limiting and keeps the raw port off the internet.

## Operations

### Health

`GET /health` returns `{"status":"ok","api_version":1}` without a token. The
container image declares it as its health check; point your own probe at it. The
desktop reads it before signing in or resuming a session and refuses a server
that speaks another API version, naming both. A protocol bump therefore means
deploying the server and updating the desktops together; the message tells the
user which side is older.

### Backup

The database is one file. Stop the server (or use SQLite's online backup) and
copy `cowbot-server.db`:

```bash
docker compose stop server
docker run --rm -v cowbot-data:/data -v "$PWD":/backup alpine \
  tar czf /backup/cowbot-$(date +%F).tar.gz -C /data .
docker compose start server
```

A copy taken while the server is running is likely to be inconsistent; stop it
first.

### Restore

Stop the server, replace the file, start it again. Migrations run at startup, so
restoring an older database than the binary expects is safe — it upgrades — but
restoring a *newer* one is not; keep the backup's version beside it.

### Upgrading

Pull the new image and restart. Schema migrations are embedded in the binary and
run on open. Back up first; migrations are forward-only.

### Rotating the owner password

Sign in and `POST /api/v1/auth/password` with `current_password` and
`new_password`. That drops every other session for the account.

## API tokens

A script authenticates with a token instead of a session.

```bash
# Mint one (Owner or Admin). The secret is printed once.
curl -sX POST https://team.example.com/api/v1/workspaces/$WS/tokens \
  -H "authorization: Bearer $SESSION" -H 'content-type: application/json' \
  -d '{"scopes":["workspace"]}'
```

A token acts as its owner: it carries that person's current role, so demoting
them narrows their tokens immediately. Revoke with
`DELETE /api/v1/workspaces/{ws}/tokens/{id}`.

## The event stream

`GET /api/v1/workspaces/{ws}/stream?token=…` upgrades to a WebSocket and sends
each workspace event as JSON. A turn is placed by the id the socket admitted at
`TurnStarted`, so a server-run turn streams its deltas and its terminal event to
every connected client. A client that falls behind receives
`{"type":"Resync"}` and should reload the affected view.

## Stopping a turn

`POST /api/v1/workspaces/{ws}/turns/{turn_id}/cancel` stops a turn the server is
running. The turn id comes from `TurnStarted` on the stream, so a client that saw
a turn open has everything it needs; the desktop's stop control calls it
directly. The answer is `{"stopped": true|false}`: `false` means the turn had
already finished, which is not an error. Any role that can write may stop a turn
in its own workspace, and a deployment with no model provider answers `400`
rather than a bare `false`, because it runs no turns to stop.

## Editing an account

`PUT /api/v1/me/profile` changes the caller's own name, email, and avatar, and
answers with the same body `/api/v1/me` returns. `avatar` is omitted to keep the
current picture and `""` to remove it; an avatar is a `data:` URL of a JPEG, PNG,
or WebP under 64 KB, which the desktop produces by scaling a chosen photo to
128×128 before sending (ADR-0068). The route does not reissue the session — only
a password change does that.

Agent pictures travel the same way, through the existing
`PATCH /api/v1/workspaces/{ws}/agents` route: pass `avatar`, omit it to keep the
current picture, or pass `""` to clear it.

## Connecting the desktop

Enter the server's HTTPS origin in **Settings → Server** in the desktop app,
sign in with an account in this deployment, and choose a workspace. CowBot
stores the session on that device, so a restart resumes it without asking for
the password, and the event stream reconnects on its own after a network drop.
A session the server revokes — a password change ends every session, and
`POST /api/v1/auth/sign-out` ends one — shows up as a request to sign in again.
The section also offers switching between the account's workspaces, returning to
the device's local workspace, and disconnecting. See
[ADR-0053](ADR/0053-desktop-server-mode.md).

Agent turns still execute in the desktop's process with that machine's model
provider; the server hosts the data and the collaboration surface, not the
scheduler.

## Adding people

An empty database has one account — the owner's — and nothing in the server
creates another. A team joins through an invitation.

1. **An Owner or Admin mints a code.** In **Settings → Server → Invitations**,
   choose the role it grants and press **Create invitation**. The code is shown
   once; the server stores only its hash, so it cannot be shown again. Copy it
   now.
2. **Send it by whatever means you already use.** The server sends no email.
3. **The invited person redeems it.** In their desktop app, **Settings →
   Server → Join with an invitation** asks for this server's address, the code,
   and the name, email, and password for their new account. CowBot creates the
   account, joins them to the workspace at the invited role, and restarts into
   it.

A code is single use and expires after seven days. **Revoke** in the same panel
cancels one immediately; redeeming a revoked or expired code fails with
"the invitation is not valid" or "the invitation has expired", and the person
should ask for a new one.

Someone who already has an account here does not redeem — they use **Join
another workspace** in the same section, which asks only for the code, adds the
workspace to their account, and offers it in the workspace picker. Redeeming
with an address that already has an account answers `409` and points at this
path.

Once inside, **Settings → Server → Members** lists everyone with their role. An
Owner may change any role; an Admin may only move people between Member and a
removal, and cannot promote a peer. The last Owner cannot be demoted or removed.
The list is read when the panel opens — press **Refresh** after someone joins
from another device.

The routes behind this are `POST /api/v1/invites/redeem` (public; the invitation
is the credential), `POST /api/v1/invites/accept` (signed in; adds a workspace),
and the invitation and member routes 2.2 introduced. See
[ADR-0066](ADR/0066-invites-as-account-credentials.md).

## Workspace data: memory, conversations, templates, packages

Milestone 2.5 serves the rest of the workspace. Every route resolves the
workspace first, then the caller's role in it; a row from another workspace
reads as `404`.

| Area | Routes | Role |
| --- | --- | --- |
| Notes | `GET/PUT /workspaces/{ws}/memory/notes`, `PUT/DELETE .../notes/{channel}` | read: member; write: Member |
| Memory entries | `GET/POST /workspaces/{ws}/memory/entries`, `PATCH/DELETE .../entries/{id}`, `POST .../entries/{id}/{approve,dismiss,archive}` | read: member; write: Member |
| Memory settings | `GET/PATCH /workspaces/{ws}/memory/settings` | administer |
| Recall preview | `GET /workspaces/{ws}/memory/recall` | member |
| Conversations | `GET/POST /workspaces/{ws}/conversations`, `GET/PATCH .../{ch}`, `GET .../{ch}/context`, `DELETE .../{ch}/context[/{agent}]`, `GET .../{ch}/participants`, `GET .../{ch}/turns`, `GET .../{ch}/preview` | read: member; write: Member |
| Previews | `GET /runs/{run}/preview?model=…&tools=…` | member |
| Recorded prompts | `GET /workspaces/{ws}/snapshots`, `GET /snapshots/settings`, `PATCH /snapshots/settings`, `POST /snapshots/purge`, `GET /snapshots/{llm_call_id}`, `GET /runs/{run}/snapshots` | administer |
| Templates | `GET/POST /workspaces/{ws}/templates`, `GET/DELETE .../{id}`, `GET .../{id}/export`, `POST .../{id}/instantiate` | read: member; write: administer |
| Integrations | `GET/POST /workspaces/{ws}/integrations`, `DELETE .../{id}`, `GET/POST .../{id}/bindings`, `DELETE .../{id}/bindings/{external}` | read: member; write: administer |
| Packages | `POST /packages/import` (body: the archive), `GET /workspaces/{ws}/packages/export` | import: any signed-in user; export: administer |

Two details an operator should know:

- **Templates are workspace-scoped** since migration `0019`. A template written
  by an older build belongs to the first workspace in the database.
- **Import creates a new workspace owned by the importing user.** The package
  never carries credentials, so the exporting owner is not recreated as an
  account. Import into a database that has not seen the source workspace: a
  package whose ids collide is refused rather than merged.

## Troubleshooting

- **Sign-in returns 429.** The source hit the failure limit; wait out the
  window, or raise `COWBOT_SERVER_LOGIN_ATTEMPTS` if it is a shared proxy IP.
- **Every request 401s.** The session expired (two weeks by default) or the
  password changed, which drops all sessions.
- **403 on an action a member could do.** Check the role: creating channels and
  tasks needs Member, deleting or clearing a channel needs Owner or Admin
  (ADR-0044, ADR-0045).
- **The server will not start after an edit.** A configuration value did not
  parse; the error names the variable.
