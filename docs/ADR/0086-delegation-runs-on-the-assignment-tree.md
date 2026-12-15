# 0086: Delegation runs on the assignment tree

- Status: Accepted
- Date: 2026-12-13
- Discussion: None yet. Recorded after reviewing the assignment runtime against Orca's orchestration model; implemented in 0.1.25 with the deviations recorded under [Implementation status](#implementation-status).
- Supersedes: None. Implements the delegation half of [ADR-0006](0006-assignment-runtime.md) and narrows the "agent-facing delegation remains deferred" line of [ADR-0019](0019-assignment-scheduler.md).

## Context

`Assignment` already models a tree of work. `crate::assignment` carries
`root_id`, `parent_id`, `depth`, a per-root budget of requests, executions and
wakes, the stall guard's counters, and `MAX_ASSIGNMENT_DEPTH = 8`.
`AssignmentService::delegate` refuses a terminal parent, a parent at the depth
limit, an exhausted request budget, and a delegation back to an ancestor.
`AssignmentService::wake_parent` turns a `Waiting` parent back into `Resume`
when a child settles, and charges the wake budget. The scheduler claims
`Queued` and `Resume`, serializes one root, and injects a settled child's
output into the parent's context on re-entry.

None of that is reachable. In production code `delegate`, `mark_waiting`,
`resume` and `needs_input` have no caller at all; they are exercised only from
`crates/cowbot-service/tests`. `CrewRunner` enqueues every task as a root, so a
crew's assignments all sit at `depth = 0` and the tree never grows. The one
agent-facing path, `create_task`, enqueues a root that the scheduler running
the caller will not claim — channel and group turns scope their scheduler to
the roots they enqueued themselves — so the work waits for an unrelated
unscoped crew run to drain the queue, and its result is never delivered back to
the agent that asked for it.

So the failure is not a missing model. It is a missing edge: the states exist
and the transitions between them are not wired. An agent that says "I will have
the reviewer look at this" today either leaves the work queued and moves on, or
blocks the turn on a task whose outcome it will never see.

Two smaller gaps follow from the same cause:

- **No attempt identity.** `AssignmentService::complete` refuses an assignment
  that is already terminal, but it cannot refuse a receipt from an *earlier*
  attempt of an assignment that has since re-run. `start` increments
  `executions` and that counter is the only record of which attempt is current;
  nothing compares a completion against it.
- **`needs_input` has no exit.** The status and its event kind exist, the
  desktop already renders the label, and nothing ever sets it. There is also no
  transition out of it: `resume` requires `Waiting`, and the scheduler does not
  claim `NeedsInput`.

The comparison with Orca is instructive but not prescriptive. Orca coordinates
its workers over a general mailbox — `send`, `ask`, `worker_done`, delivery
ids and acknowledgements — because a worker there is an *external CLI process*
on an unknown machine whose only reliable channel is its terminal. CowBot's
worker is an assignment in the same database, executed by the same scheduler.
It does not need a mailbox; it needs the transitions its own record already
declares.

## Decision

### 1. Delegation is a per-assignment tool, not a second orchestration path

A new `delegate` tool is registered on an execution the same way `remember`
is: the scheduler binds the *caller's* assignment id into the tool when it
builds the execution, and only registers it when
`AgentProfile::allow_delegation` is true and the profile grants the tool. The
model supplies a description, an expected output, and an assignee; it never
names a parent assignment. A model that could name its own parent could
delegate from any row in the tree, which would make the depth, ancestor and
budget checks meaningless.

The tool calls `AssignmentService::delegate` unchanged. Its four refusals are
returned as a **failed tool result**, not as an error that ends the loop: an
agent that hits the depth limit should finish its own task and say so, not fail
the whole assignment. This is the same rule ADR-0072 applies to capabilities —
the model is not told about a tool it cannot use, and a tool it was granted
reports its refusal in the conversation.

The child task copies the parent's `channel_id` and `run_group`. The channel is
what attributes the child's usage rows and memory recall to the room the work
was asked in, and `Task::channel_id` is also what decides whether the resumed
execution publishes a `Conversation` turn rather than a `Task` turn — so a
delegation inside a channel would otherwise stream into a task no chat has
open. (Approval cards do not depend on it: they are listed workspace-wide.)
`StaticRiskClassifier` gains a `delegate` rule at `RiskLevel::Medium`, matching
`create_task`, so the audit trail names it even though the tool is not gated.

The tool passes `AssignmentRequester::Agent(caller)` as the child's requester.
That is what makes the child's question come back to its coordinator rather
than to the user, and it is why the parent's own requester is not inherited:
the parent may itself have been delegated to.

The delegate tool always passes the caller's own approval level, so
`inherit_approval_level` resolves to the parent's level unchanged. `PlanOnly`
still wins over everything, so a planning agent can create children that are
read-only, and a child cannot ask its way to a higher level than its parent.
The existing `max(parent, requested)` rule stays for service callers; the tool
is simply not a caller that can request more.

### 2. A delegating turn parks, and the child's settlement wakes it

After the agent loop returns, the scheduler decides the assignment's outcome.
Today it always calls `complete`. It now checks for non-terminal children
first: if any exist, the assignment goes to `Waiting` instead. `wake_parent`
already handles everything after that — it flips the parent to `Resume` when
the last child settles, charges the wake budget, and fails the parent with a
`BudgetExhausted` event when the budget is spent. The scheduler already
re-claims `Resume`, already requires all children terminal, and already injects
their outputs through `context_for`. No second dispatch path is added.

A parked assignment is **not** settled. `run_until_idle_inner` reports a task to
`settled` when its execution returns, which is what channel and group replies
use to post as each participant finishes. A parked assignment returns too, so
the scheduler re-reads the assignment after execution and reports the task —
and records it in the run's result map — only when its status is terminal. The
reply posters already ignore a task whose status is still `in_progress`, so
this is not fixing a live double-post; it keeps the settled signal meaning one
thing, and it stops a parked execution's partial text from standing in as the
run's result for that task.

Task status stays a projection of the **root** assignment and has no waiting
state, so a parked task keeps reading `in_progress` while its assignment reads
`waiting`. That is deliberate: the task is not done, and a fourth task status
would have to be taught to every view for no gain. The background panel reads
assignment rows, where the distinction already exists.

Parking also frees the root. While an assignment runs, `active_roots` holds its
root id, which is what serializes one root's assignments; the parked
assignment's task ends, so its children become claimable in the same
`run_until_idle_inner` call. The parent is re-claimed as `Resume` once every
child is terminal, so a delegation normally finishes inside the call that
started it.

### 3. A turn is not suspended across a wait

The turn contract (ADR-0041) has no suspended terminal state: a turn ends
`TurnDone` or `TurnError`. A delegation can wait for minutes or, with a parked
`NeedsInput`, for a day. Keeping one turn open across that would put a spinner
on screen indefinitely and leave the turn registry holding an id that nothing
will ever close.

So a parking turn ends normally. It publishes `TurnDone` with whatever text the
agent produced — an agent that delegates should say what it handed off — and
the assignment stays `Waiting`. The resumed execution starts a **new** turn
with a new id, and its prompt carries the children's outputs plus a line saying
this is a re-entry. The same holds for a resumed question: the answer arrives
on a new turn.

### 4. The attempt counter is the dispatch identity

`start` already increments `executions` and persists it before the model is
called. That number is the attempt. `complete` and `fail` take the caller's
expected attempt and refuse a mismatch with a typed error, so a receipt from an
attempt that has since been superseded cannot settle the newer one.

This is deliberately not a new column. A `dispatch_id` would say the same thing
as `(assignment_id, executions)` and would need migration `0024`; the counter is
already written, already read back on every transition, and already in the API
surface. The invariant being bought is the one Orca enforces by requiring both
a task id and a dispatch id on `worker_done`: *completion authority belongs to
one attempt, not to a task*.

### 5. A question parks on `NeedsInput` and resumes like any other wake

An `ask_requester` tool records its question and ends the turn: the assignment
goes to `NeedsInput` through the service call that already exists, and the
question travels in that event's `detail`, so the existing `AssignmentUpdated`
event and the background panel's assignment rows show it without a new event
kind or table.

The answer is checked against the assignment's `requester` — the field the IM
approval path already uses in `may_decide` to decide who may act on a card, so
a delegated child's question goes to the coordinator that delegated it and a
root's question goes to the user. `AssignmentService::resume` widens to accept
`NeedsInput` as well as `Waiting`, and takes the answer as the `Resumed` event's
detail. A new `Client::answer_question` (with the Tauri command and server route
behind it) is that call's one door. `context_for` appends the answer to the
resumed prompt, which is the only place it reaches the model.

The requester check has one hole this ADR does not paper over: a channel turn
whose message came from a person records that person, but any other sender
records `System`, and a `System`-requested assignment has no one to ask. A
question from such an assignment is refused by the tool with a plain reason
("no one can answer here; finish and report what you know") rather than
parking an assignment nobody can resume.

A question left unanswered does not hang forever. The assignment is parked, and
the desktop's existing cancel reaches it through `TaskService::cancel`, which
cascades to descendants.

### 6. Delegated work is its own task source

`TaskSource::Delegated` is added, and `is_turn` becomes a positive list
(`ChannelTurn | ConversationTurn | SideQuestion`) instead of `!User`. A
delegated task is real work the user wants to see; it is not a turn and must
not be hidden with them, and it is not user-created, so labelling it `User`
would make the agent's work look like the user's. `run_group` still links it to
the run, so the existing background cards group it under the task that started
the run.

The places that ask "is this a user's work item?" by comparing to `User`
instead of asking `is_turn` must be revisited rather than inherited:
`PreviewService::build_task_run_preview` refuses a run whose task is not
`User`, and the desktop task list filters on `source === "user"`. Both should
accept `Delegated`; neither breaks if it does not, which is why they are easy
to get wrong.

### 7. Delegation is a local-runtime capability

The server hosts no scheduler (ADR-0019; its approval route says so in as many
words). Delegation therefore cannot work over `RemoteClient` in this change,
and it does not pretend to: the server mode reports it as unavailable the way
worktrees and in-process crew execution already do. A half-wired delegation
that queues children nothing will ever claim is worse than a refusal.

### 8. No mailbox, no gates, no DAG

There is no message-passing layer. A child reports once, by settling; a parent
reads its children's outputs on re-entry; a question and its answer are the only
other exchange. ADR-0006 fixed "one wake path; no second orchestration
mechanism", and a mailbox would be exactly that second mechanism — with its own
delivery semantics, its own retry rules, and its own way to be wrong.

Decision gates and DAG process types stay deferred. A gate is a coordinator's
decision that holds a *different* task until it is recorded; `NeedsInput`
parks the asking assignment itself. The two differ in who owns the answer and
in which task waits, not in mechanism, so a gate is worth adding only once a
coordinator actually needs to block work it is not itself waiting on.

### Implementation status

Implemented in 0.1.25, with three deviations the code forced and which this
section records rather than hides:

1. **`delegate` is granted by `allow_delegation`, not by a tool name.** The
   decision says the tool is registered when the profile grants it, like
   `remember`. That cannot work: tool definitions are filtered by
   `profile.tools`, and no workspace catalogue can list a tool that only exists
   inside one execution, so a profile could never name it to grant it. The flag
   is the grant instead — it is what the profile editor and every built-in
   template already carry, and what the capability paragraph describes. The
   execution's copy of the profile gains the name so the model sees the tool;
   nothing is written back.
2. **The ancestor rail checks the assignee, not the requester.** As written, and
   as `AssignmentService::delegate` implemented it, the check walked the parent
   chain looking for the _requester_ — which for a delegated child is always the
   coordinator that delegated it, i.e. an ancestor by construction. It only ever
   passed because no production caller used an agent requester. Checking the
   assignee is what ADR-0006 states ("no assignment may be delegated back to an
   ancestor") and what actually prevents a cycle.
3. **A refusal is decided before the task is written.** The decision has the
   tool call `delegate` unchanged, but the tool must persist a task before the
   service can see one, and the store has no task deletion. `check_delegation`
   exposes the same rails so the tool refuses first and writes only what will be
   enqueued.

`ask_requester` is offered to every assignment with a known requester, not gated
by a profile tool list, for the same reason: it needs no grant, it changes no
workspace state, and an assignment that cannot ask is the one that hangs.

The remainder landed as decided: `TaskSource::Delegated` with `is_turn` as a
positive list, `complete`/`fail` taking the expected attempt, `resume` accepting
`Waiting` and `NeedsInput` with the answer as its detail, the scheduler parking
after the loop instead of settling, `run_until_idle_inner` reporting a task as
settled only when its assignment is terminal, `PreviewService` and the desktop
task list filtering on `is_turn` rather than comparing to `User`,
`Client::answer_question` with its Tauri command, and server mode refusing it.

## Alternatives considered

- **Let `create_task` run the task it creates.** It is the cheap fix, and it
  tests nothing: the task would be a root on a scheduler scoped to another
  run's roots, the caller would never see the result, and the depth, ancestor
  and budget rails would stay dead. The return path is the part that matters.
- **Add an agent-to-agent mailbox, as Orca has.** It solves a problem CowBot
  does not have. Orca's worker is an external process that can only be reached
  through its terminal, so mail is the honest transport. A CowBot assignment is
  a row in the same database, and `requester`, `reply` and the wake transition
  already carry everything mail would carry — with one sender, one recipient,
  and no delivery to lose. Building the mailbox would also violate ADR-0006's
  single-wake-path invariant.
- **Keep the turn open while the child runs.** It preserves one bubble per
  request, which is nicer to look at, but it breaks the turn contract, holds a
  registry entry indefinitely, and makes a stop ambiguous: stopping would have
  to mean either "stop the child too" or "stop only the parent's wait". A new
  turn per execution keeps stop meaning exactly one thing.
- **A `dispatch_id` column.** Correct in principle, unnecessary here:
  `executions` is already the per-attempt counter, already persisted by
  `start`, and already visible in the assignment API.
- **Authorize the delegate tool through the approval gate.** Delegating is a
  workspace mutation of medium risk, and `StaticRiskClassifier` would grade it
  like `create_task`. But a card is answered by whoever the assignment's
  requester is, and inside a delegated child that is an agent — a card no
  surface signs for and no agent can answer, which would leave the turn waiting
  until the five-minute approval timeout. Delegation is bounded by the depth,
  ancestor and budget checks instead, which hold without a human present.

## Consequences

- The assignment tree becomes live: `depth` grows, `wake_parent` runs, and the
  wake budget stops being dead code. A delegation that exceeds a rail fails the
  child with a typed reason the coordinator can read and act on.
- A coordinator's turn can end while its children run. The background panel's
  existing per-assignment rows already render `waiting` and `resume`, and
  `needs_input` gains its first real writer, so the statuses finally mean
  something.
- `TaskSource` gains a variant and `is_turn` changes shape. Every exhaustive
  match over `TaskSource` needs visiting; `crates/cowbot-store`'s string
  mapping needs the new value, and `desktop/src/generated/TaskSource.ts` must be
  regenerated. The desktop task filter changes from `source === "user"` to
  "user or delegated".
- `complete` and `fail` gain a parameter. Their callers in
  `crate::scheduler` supply the attempt they started; a caller that does not
  have one is a bug the type now catches. The scheduler's dependency-failure
  path calls `fail` for an assignment it never started, so it passes that
  assignment's current `executions` rather than an attempt of its own.
- The scheduler reads the assignment once more after each execution to decide
  whether it settled. That is one indexed read per assignment and it removes a
  class of double-report bugs rather than adding one.
- The client surface grows by one member. `answer_question` needs an
  implementation in `LocalClient` and `RemoteClient`, a Tauri command, a server
  route, and an i18n string; a resumed turn also needs the desktop's background
  panel to stop showing the assignment as waiting, which the existing
  `AssignmentUpdated` event already carries.
- Delegation is unavailable in server mode, and this must be said where the
  other machine-bound members are listed, not discovered by an agent whose
  child never runs.
- Once delegation lands, the depth limit of 8 and the per-root budgets are the
  only things standing between a coordinator and runaway fan-out. They are
  enforced in the service, not in the prompt, which is where they need to be.
