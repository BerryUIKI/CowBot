# ADR 0070: A side question's tool approvals need an anchor

- Status: Accepted
- Date: 2026-12-01
- Discussion: [#316](https://github.com/BerryUIKI/CowBot/issues/316)
- Supersedes: None. Refines [ADR-0039](0039-side-questions.md) and [ADR-0041](0041-turn-streaming-and-cancellation.md).

## Context

A `/btw` side question reuses the agent loop so approval policy, tool gating,
and usage recording behave exactly as they do in a turn. That reuse was never
wired up, and the gap was invisible because a side question that stays
conversational never touches it.

The desktop built its gate from a fabricated identifier:

```rust
.side_question_gate(AssignmentId::new(format!("side-question-{}", channel_id.0)))
```

`ApprovalService::authorize` starts by loading the assignment that id names, so
every tool call from a side question failed with `assignment '…' was not found`.
The failure was not a denial a user could action — it was an error that ended
the loop. Nothing in the UI produced such a call by default, and the service's
own comment claimed the opposite of what the code did ("Tools are passed
through, so a side question that touches the workspace still asks first").

An approval row cannot float on its own: `approvals.task_id` is a foreign key
to `tasks`. And a gate needs an assignment, because the approval level and the
requester — who may answer the card — are read from it.

## Decision

### 1. The service anchors the question, not the caller

`ChannelAgentService::ask_side_question` persists two rows before the agent loop
starts:

- a `Task` whose source is the new `TaskSource::SideQuestion`, so the task list
  already hides it (`TaskSource::is_turn` is what the desktop filters on) and
  the row says plainly what it is for;
- an `Assignment` for that task, carrying the caller's approval level and the
  workspace owner as requester, which is what the approval card needs to decide
  who may act on it.

The assignment is stored `Cancelled`. The scheduler's claim path reads `Queued`
and `Resume` only, so an anchor can never be executed as work, and a test
asserts the status rather than leaving it to a comment.

This makes the caller's `gate` parameter optional rather than required: the
desktop passes `None`, and the service supplies a gate scoped to the anchor it
just created. A caller that passes its own gate still owns the scope.

### 2. Approval is unconditional; session memory is not

The first version of this fix only attached the service-built gate when a
session-decision registry was configured, which is the same conditional shape
that hid the original bug. A side question with no registry then ran every tool
call **unapproved**. That is the worse failure of the two, so the gate is now
always attached and the registry only controls whether a human's decision is
remembered across calls.

### 3. The side question still changes nothing observable

The anchor rows are the only writes. No message is posted, no context entry is
appended, no routing turn is recorded, and the answer still returns to the
ephemeral panel. `TaskSource::SideQuestion` tasks are never listed as work and
never completed: `AssignmentService::complete` is not called, so no
`TaskCompleted` reaches the bus.

## Alternatives considered

- **Skip approvals for side questions.** Rejected: it makes `/btw` a way to run
  a tool the conversation would have had to approve, which is a policy hole
  dressed as a feature.
- **Refuse tools in side questions entirely.** Simpler and safe, but the
  question "what is in this file?" is a legitimate reason to use `/btw`, and
  the loop already has the machinery.
- **Let the desktop create the task and assignment.** Rejected: the approval
  scope is what the service's loop consumes, so the service should own the row
  it hands to its own gate. A caller that forgets — as the desktop did — gets a
  working path rather than a silent failure.
- **Reuse the channel's most recent task.** Rejected: the approval would be
  attributed to unrelated work, and `may_decide` would then consult the wrong
  requester.

## Consequences

- Every side question now writes two rows. A user who asks many `/btw`
  questions accumulates `side_question` tasks and `cancelled` assignments.
  They are small, never scheduled, and hidden from the task list, but nothing
  prunes them yet.
- A side question can now raise an approval card. That is the point, and it is
  the first time `/btw` can block on a human.
- `TaskSource` gained a variant, so any future exhaustive match over it needs
  updating; `is_turn` exists so the common question ("is this a work item?")
  does not have to be re-answered at each site.
