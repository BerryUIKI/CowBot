# ADR 0075: A channel reply's turn names its channel

- Status: Accepted
- Date: 2026-12-07
- Discussion: #325
- Supersedes: None. Refines [ADR-0041](0041-turn-streaming-and-cancellation.md).

## Context

A turn's stream is placed by its target. `TurnTarget::Conversation` names a
channel; `TurnTarget::Task` names a task and run. The desktop draws a live
bubble only for a turn whose target is a conversation in the channel it has
open (`channelStreams` filters on `turn.channelId === selectedId`), and it
routes a task turn's progress to the composer instead.

A channel or direct-chat reply reuses the assignment pipeline: the turn becomes
a task row with `TaskSource::ChannelTurn`, runs through the scheduler, and its
output is stored and posted by `ChannelAgentService::post_outcome`. The
scheduler published those turns as `TurnTarget::Task`, because no prepared
conversation turn existed for them.

The result was a stream with no reader. Every delta and tool event was
published, forwarded to the window, and dropped by the frontend, which had no
bubble for that turn. The user saw the typing dots until the stored message
arrived, so a fully streaming provider looked like a non-streaming one.

## Decision

The scheduler chooses the target from what the turn is, not from which pipeline
it reuses. A task with `TaskSource::ChannelTurn` and a channel publishes
`TurnTarget::Conversation { channel_id, agent_id, message_id }`, with an empty
message id because the reply is not addressed to one message. Everything else
keeps `TurnTarget::Task`.

The sink stays `TurnSink::Caller`. `post_outcome` posts the reply and the
assignment service records the task output; letting the runner store a
conversation reply as well would post it twice. Target and sink answer
different questions — where the stream is shown, and who persists the result —
and a channel turn answers them differently.

## Alternatives considered

- **Make the desktop accept a task target for a chat turn.** It would have to
  look up the task's channel on every delta, and it would still not know which
  chat bubble to grow when several turns run in the same channel. The target
  already carries that answer. Rejected.
- **Route channel turns through `enqueue_conversation_turn`.** It would make
  the target correct by construction, but it also changes context recording,
  reply cleanup, and the task list, because that path is built for
  user-created conversation sessions. Too large a change for a placement bug.
  Rejected.
- **Drop the target distinction and carry the channel separately.** Every
  client would then have to handle a target that may or may not describe a
  chat, and the server's socket admission (`TurnStarted` decides which
  workspace and channel a turn belongs to) would lose its input. Rejected.

## Consequences

- A channel reply now streams into the bubble the desktop shows, which is the
  behavior ADR-0041 described.
- The typing placeholder is suppressed for an agent that already has a live
  bubble, so the two no longer render together.
- The turn target no longer matches the task row's shape for a channel turn.
  A consumer that wants the task should read the run or task id from the
  assignment, not infer it from the target; the composer's task-run indicator
  keys on `runId`, which a conversation target does not carry, so a task the
  user launched still shows there.
- The server's socket admission is unchanged: a conversation target admits by
  channel, and a channel turn now takes that path.
- No migration and no wire-format break. `TurnTarget` already had both
  variants.
