# ADR 0071: A compaction summary is history, not a system prompt

- Status: Accepted
- Date: 2026-12-01
- Discussion: [#317](https://github.com/BerryUIKI/CowBot/issues/317)
- Supersedes: None. Refines [ADR-0030](0030-conversation-sessions-and-context.md) and [ADR-0034](0034-compaction-concurrency.md).

## Context

Compaction stores its result as a `ContextEntry` with `kind = Summary` and
`role = System`. `entry_to_message` turned a system-role entry into
`ChatMessage::system`, and the three providers disagree about what that means:

- **OpenAI Chat Completions** serializes messages as given. A system message
  mid-history is an ordinary prompt position.
- **OpenAI Responses** sends every system message as a `{"role":"system"}`
  input item — again, in place.
- **Anthropic** lifts **every** `ChatRole::System` message into the single
  top-level `system` field, concatenated with `\n\n` and placed *outside* the
  message list.

So on Anthropic a compaction summary did not sit where the summarizer put it.
It was promoted to sit beside the agent's profile and the platform context —
the two things that define what the agent is and what it may do. A summary is a
compressed transcript of user and assistant turns, so any instruction-shaped
text inside it (something the user typed, something an agent wrote, text that
survived summarization from a tool result) arrived at system weight. After the
first compaction, "the user said X" and "you are this agent" shared a channel.

The same conversation behaved differently depending on its provider, which is
the second half of the problem: a prompt assembled from identical entries had
different authority on Anthropic than on the OpenAI protocols.

## Decision

### 1. A summary is stored on the user side

`ContextEntry::summary` now creates a `ContextRole::User` entry. The `kind`
still distinguishes it, so every consumer that asks "is this a summary?" keeps
working; only the role changes.

The user side is the honest one. A summary is what both sides already said,
compressed — history, not a directive. Anthropic has no place to put history
except the message list, and the message list is where it now goes.

### 2. `ChatMessage::context` frames it

The conversion uses a dedicated constructor rather than a bare `user()`:

```
[Earlier conversation, summarized]
<summary text>
```

with `name = Some("context")`. Two reasons. The framing tells the model what it
is looking at, so it does not read a summary as a fresh request from the user;
and the marker survives into prompt snapshots, so an audit can tell a summary
from a real user message.

`name` is set for the audit trail only. OpenAI accepts a `name` field on a
message; Anthropic ignores it, so the bracket marker is what carries the
meaning on every provider.

### 3. A summary is never "the latest user turn"

Storing a summary on the user side makes it look like a user message to any
code that asks "what did the user just say?". Two places do exactly that, and
both now exclude summaries:

- `project_context` marks the latest user entry separately from history, and
  the context meter reports it as the newest request.
- `PreviewService::latest_user_entry` marks the turn a reply answers.

Without this, a compaction would make the meter claim the newest message was
the summary, and a preview would mark the summary as the message being replied
to. A test asserts both.

## Alternatives considered

- **Give `PromptRole` a `Context` variant and teach every adapter.** Rejected:
  it changes a public type that crosses the client boundary and the generated
  desktop types, for a distinction the user role plus framing already carries.
- **Keep the summary on the system side and special-case Anthropic** to leave
  non-leading system messages in the list. Rejected: it would make the
  providers agree by making one of them lie about its own protocol, and it
  still leaves the summary at system weight on the other two.
- **Put the summary in the first user message.** Rejected: it would merge two
  turns, and the summary has to sit at the cutoff — that is the whole point of
  compaction.
- **Drop summaries from the request entirely.** Rejected: they are what the
  compacted history becomes.

## Consequences

- Existing databases keep summaries stored as `system` entries. They are read
  back with the role they were written with, so a conversation compacted before
  this change still sends its summary as a system message on Anthropic until it
  is compacted again. No migration rewrites stored rows: the role reflects what
  was written at the time, and rewriting history to change how it is *sent* is
  the kind of quiet data edit this project avoids. New compactions are correct.
- A summary now counts as `history_tokens` rather than as part of the system
  prompt in `ContextProjection`. The total is unchanged.
- The `name = "context"` marker appears in prompt snapshots. An audit that
  matched on a null name for user messages will see one.
- Any future provider that treats user-side messages specially needs to know
  that a summary is one of them.
