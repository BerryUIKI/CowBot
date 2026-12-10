# ADR 0081: A prompt says which room the agent is speaking into

- Status: Accepted
- Date: 2026-12-10
- Discussion: #324
- Supersedes: None. Builds on [ADR-0072](0072-capabilities-follow-the-grant.md)
  (a prompt names only the tools an agent was granted) and
  [ADR-0074](0074-prompt-environment-and-server-previews.md) (a prompt says
  where the reader is), and leaves
  [ADR-0032](0032-group-conversations-and-routing.md)'s fixed membership
  untouched.

## Context

The platform paragraph told an agent what it could do and where its reader was,
but never what kind of room it was answering in. Three kinds share one code path
and differ in exactly the way that omission gets wrong:

| Room | Membership | How an agent is addressed |
|---|---|---|
| Agent direct conversation | one agent, fixed | every message, no mention needed |
| Group conversation | two to eight, fixed at creation | `@name`, or `@team` |
| Group channel | none | only when the message mentions it |

Asked to staff a group channel, the Main Assistant answered that its tools did
not include the action — true — and then sent the user to a **频道设置 → 成员管理**
panel that does not exist (#324). It had no fact to check the second half
against: nothing in its prompt said a channel has no member list, so it filled
the gap with the shape it does know from conversations.

The first half is not a missing tool. A group channel's `channel_participants`
rows are only ever written when a *conversation* is created; a channel's
addressees come from `resolve_mentions` against the whole workspace roster. A
`add_channel_participant` tool would write rows that nothing in the turn path
reads.

## Decision

### 1. The paragraph gains a room, beside the environment

`Room::{Direct, Conversation, GroupChannel}` is passed to
`ChannelAgentService::platform_context` and rendered as one sentence:

- **Direct** — one agent; every message reaches it.
- **Conversation** — a fixed roster; adding or removing an agent means creating a
  new conversation; addressed with `@name` or `@team`.
- **Group channel** — no member list; every agent in the workspace can be
  addressed; an agent answers only when mentioned; there is no panel for adding
  agents, and none is needed.

Every call site names its room rather than defaulting, because a default is how
the wrong one would come back: the turn path derives it from the channel, the
group prompt passes `Conversation`, and the single-conversation prompt passes
`Direct`.

### 2. The rules line forbids describing menus that do not exist

The paragraph already forbade claiming tools and integrations. It now also says
to describe only the rooms and menus this environment actually has, because
"claims no tool it lacks" left the door open for "describes a panel it never
saw".

### 3. Membership stays fixed

This record does not make a conversation's roster mutable and does not give a
channel one. Both were deliberate in ADR-0032 and the missing tool is not the
reason either should change. If editing a roster becomes a product goal, it is
its own decision with its own migration and its own UI — and the room sentence
here is what currently tells the model that today's answer is "create a new
conversation".

## Alternatives considered

- **Add `add_channel_participant` / `set_channel_participants`.** The issue's
  first suggestion. It would write `channel_participants` rows for a channel that
  nothing reads, so it would appear to succeed and change nothing about who
  answers. It would also imply a channel has a roster, which is the false idea
  behind the invented panel.
- **Make a conversation's roster editable.** The plausible reading of "staff it".
  Larger than the bug, reverses ADR-0032, and needs its own UI — a channel has no
  roster panel today, so one would have to be built first.
- **Fix the copy only, without the room sentence.** The paragraph is one string;
  adding "channels have no members" without saying which room the reader is in
  would be true everywhere and decisive nowhere.

## Consequences

- An agent states the limitation of a group channel correctly instead of
  inventing a settings screen, and answers "create a conversation" when the user
  wants a fixed team.
- The paragraph is longer by one sentence, which every turn pays for. It is
  static text with no new lookup.
- `platform_context` takes one more parameter, and a caller that names the wrong
  room is a compile-time omission rather than a silent default.
- The model still cannot create a conversation with a chosen roster, and nothing
  here claims otherwise: the capability paragraph lists what the profile was
  granted, and a conversation is created from the sidebar.
- Prompt snapshots recorded before this change describe no room. They stay
  readable; a snapshot is a record of what was sent, not a live template.
