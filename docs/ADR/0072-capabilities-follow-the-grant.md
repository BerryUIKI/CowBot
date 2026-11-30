# ADR 0072: A system prompt names only the tools the agent was granted

- Status: Accepted
- Date: 2026-12-01
- Discussion: [#318](https://github.com/BerryUIKI/CowBot/issues/318)
- Supersedes: None. Refines [ADR-0028](0028-main-assistant-and-workspace-actions.md).

## Context

Every channel turn's system prompt carried one fixed paragraph:

> Workspace actions (only when enabled for you): `create_channel` creates a
> group channel; `create_task` queues work for another agent but does not run
> it; `instantiate_team` adds agents from a template; `list_agents`,
> `list_channels`, and `list_templates` inspect the workspace. `delete_channel`
> deletes a group channel and always requires human approval; agent direct
> conversations cannot be deleted. Deleting agents is a UI action you cannot
> perform.

The list is unconditional. The tools a request actually carries come from
`definitions_for(&profile.tools)`, so an agent granted only `read_file` still
read a paragraph offering six workspace actions — and `ToolRegistry::execute`
returns `ToolNotFound` for every one of them.

"Only when enabled for you" was meant to cover this. It cannot: the model has
no way to see its own tool list from inside a prompt, so the qualifier is a
claim the model cannot check. Observing a call fail is the only evidence it
gets, and by then it has already told the user it would do the thing.

A run-history review turned this up as a correctness problem, not a wording
one: a model that cannot know its abilities guesses, and the guess is wrong in
the direction that produces a broken conversation.

## Decision

### 1. The paragraph is built from the profile

`capability_paragraph(agent)` maps each of the agent's granted tools through
`workspace_capability` and joins the sentences. A tool the build supports but
the profile does not list is not mentioned at all.

An agent granted no workspace tool reads:

> Workspace actions: you have no workspace action tools. Adding agents,
> channels, and tasks is a UI action the user takes; explain it plainly when
> asked.

That is true, actionable, and stops the model from promising an action it will
fail to take.

### 2. Tools with no workspace meaning stay out

`read_file`, `write_file`, `execute_code`, and `remember` are not described
here. Their schemas already travel with the request and say what they do; a
system-prompt paraphrase would be a second, drifting copy. The paragraph is
about *workspace* actions — the ones whose availability depends on the
profile's grant rather than on the tool registry alone.

### 3. The context is computed per addressee

`platform_context` took `(agents, extra)` and was called once per turn, outside
the loop that builds tasks. It now takes `(agents, agent, extra)` and, in the
channel-turn path, is called inside the loop.

One message can address several agents, and two agents in the same channel may
have different grants. A shared paragraph would describe each of them wrongly
in one direction or the other — either advertising actions to an agent that
cannot take them, or hiding actions from an agent that can.

## Alternatives considered

- **Pass the tool definitions into the prompt builder and render them.** The
  schemas already do this. A rendered list would duplicate them in prose and
  cost tokens twice.
- **Let the model call a `list_tools` tool to discover its abilities.** Adds a
  round trip to every turn that wants to know, and asks the model to introspect
  before acting — a worse default than telling it once.
- **Keep the full list and rely on `ToolNotFound` to correct the model.**
  Rejected: this is the behaviour being fixed. The correction arrives after the
  model has already made a promise to the user.
- **Give every agent every workspace tool.** Rejected: the grant exists so an
  agent can be limited, and widening it to make the prompt true changes the
  security posture to fit the wording.

## Consequences

- An agent's system prompt now varies with its tool grant. Two agents in one
  channel produce different prompts from the same message; previews and prompt
  snapshots already record the slots, so the difference is auditable.
- A profile change that removes a tool changes the prompt on the next turn with
  no other action needed, because the paragraph is rebuilt each time.
- `platform_context` gained a required argument, so every caller had to be
  updated; `conversation_system_prompt` and `group_system_prompt` already had
  the agent in hand.
- The platform slot's token count now differs per agent. It was already counted
  per request, so nothing downstream changes.
