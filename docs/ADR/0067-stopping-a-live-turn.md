# ADR 0067: Stopping a live turn over the API

- Status: Accepted
- Date: 2026-11-29
- Discussion: PR for `feature/server-turn-cancel`
- Related: [ADR-0041](0041-turn-streaming-and-cancellation.md), [ADR-0045](0045-collaboration-api-and-remote-client.md), [ADR-0053](0053-desktop-server-mode.md), [ADR-0055](0055-server-side-turn-execution.md)

## Context

ADR-0041 made every turn stoppable: chat replies, group replies, channel
mentions, and task runs all register their turn id with one `TurnRunner`,
which holds the cancel signal, writes the partial reply, and publishes the
terminal event. On the desktop that is exactly what the stop button does.

ADR-0055 then let a *server* run channel turns. That server has the same runner,
the same open-turn registry, and the same `cancel_turn` — `TurnExecutor` keeps
one `ChannelAgentService` per workspace precisely so a stop reaches the turn
rather than a per-request copy of the registry. The comment on that cache says so.

What was missing was a way in. `RemoteClient::cancel_turn` answered
`local_only("stopping a live turn")`, so the stop control was a lie: the desktop
shows it whenever a turn is streaming, and pressing it in server mode produced
"stopping a live turn is not available in server mode; it needs the local
runtime" — for a turn the server was visibly still running.

The stream already carries the piece a client needs. `TurnStarted` is admitted
for the socket's own workspace, so an id that arrives on this device is a turn
this workspace runs. Nothing else has to be invented to name the target.

## Decision

### 1. The turn id is the address

`POST /api/v1/workspaces/{ws}/turns/{turn_id}/cancel`. The workspace is in the
path because the socket that delivered the id belongs to one workspace, and
`require_member` then answers the same `404` for a non-member that every other
workspace route does.

No new identifier, no per-turn subscription, no "current turn of this channel".
The client saw the turn open; that is the whole handshake.

### 2. `false` is not a failure

The answer is `{"stopped": true|false}`. `false` means there was nothing to
stop — the turn already ended, or somebody else stopped it first. Two people
watching one channel, or one click that lands a moment late, must not turn a
stop into an error. `TurnRunner::cancel` is already idempotent in that sense and
the route passes the answer through rather than making one up.

The desktop shows a short notice for `false` rather than an error banner.

### 3. A deployment with no provider refuses distinctly

`state.turns` is `None` when `COWBOT_SERVER_LLM_*` is unset. That deployment
runs no turns, so there is nothing a stop could mean, and `{"stopped": false}`
would read as "it already finished". It answers `400` with a message naming the
reason instead.

### 4. Stopping is a write

Any role that `can_write` may stop a turn in its own workspace — which is every
role in this build, so the check is a guard against a future read-only role
rather than a restriction today. What it must not become is "anyone who can read
a channel can end somebody else's answer in it".

There is no narrower rule such as "only the person who asked". The turn was
started by whoever posted the message, and in a shared channel the people
watching are the ones who would notice it going wrong; requiring the requester
would make a stuck turn stoppable by exactly one person, who may have closed
their laptop.

### 5. The desktop keeps one stop control

The composer's stop button calls the same command in both modes, because the
command is the `Client` trait's `cancel_turn` and the trait already means "stop
the turn with this id". Before this change the two modes diverged only in that
one refused.

## Alternatives considered

- **Reuse `POST /api/v1/tasks/{id}/cancel`.** A channel mention turn does create
  a task, and cancelling it does settle the assignment as cancelled. But the
  client does not know that task id — `TurnStarted` names the turn and the
  agent, not the task — so this would mean a lookup by turn id, and it would be
  the wrong verb for a conversation reply, which is a turn with no task the
  user ever saw.
- **Cancel by channel** (`cancel every turn in this channel`). Simpler to call,
  but in a shared channel it stops work the caller was not looking at, and the
  desktop knows exactly which turn its stop button belongs to.
- **Authenticate the turn id with a per-turn secret.** The id is a UUID minted
  per turn and delivered only over the workspace socket, which already requires
  membership. A second secret would add nothing that the socket handshake does
  not already establish.
- **Leave it as `local_only` and hide the control in server mode.** That was the
  status quo's stated intent and the opposite of what the UI did. Hiding it
  would be honest but would leave a server turn unstoppable by everyone,
  including the person who started it.

## Consequences

- **A server turn can be stopped by anyone in the workspace who can write.**
  That is deliberate (§4), and it matches how clearing a channel already works.
- **What is kept is what was produced.** The stopped turn stores its partial
  reply with the `_[Stopped]_` marker and publishes `TurnDone { stopped: true }`,
  the same shape the desktop has always used; a reload shows what the reader
  saw.
- **The assumption is that the id came from the stream.** A client that
  fabricates a turn id gets `false` unless it guesses a live one, and guessing
  one stops a turn in a workspace the caller is already a member of. There is
  no cross-workspace reach: the path's workspace is checked against membership
  and the executor looks the turn up in that workspace's own registry.
- **A turn that runs in a desktop process still cannot be stopped remotely.**
  The server never had its cancel signal, and this ADR does not change that. A
  remote viewer of a desktop turn also does not see its deltas, which
  `docs/LIMITATIONS.md` records as the remaining gap.
