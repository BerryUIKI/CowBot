# ADR 0074: Describe the prompt's actual environment

- Status: Accepted
- Date: 2026-12-05
- Supersedes: None. Refines [ADR-0028](0028-main-assistant-and-workspace-actions.md) and [ADR-0036](0036-context-preview-and-recall-trace.md).

## Context

The shared prompt described every workspace as a single person's desktop and assumed the reader could see the CowBot UI. Server turns and IM mirrors do not share those assumptions. Remote previews also accepted device-local project descriptions that server turns never received.

## Decision

The runtime supplies the local or self-hosted environment. For a posted reply, an active channel binding indicates possible IM delivery, not the sender's origin or the reader's identity. In that case, suggest simple Markdown or plain text instead of desktop HTML artifacts. A private side question stays on the surface that requested it.

Server previews use the server environment and omit device-local project context, matching server execution for the platform slot. Remote clients stop sending that field; the server still accepts it for older clients but ignores it. Local group previews and turns continue to include the local project description.

## Alternatives considered

- Forward device-local project descriptions to server turns. Rejected: the server cannot use the desktop's project registry and should not need its filesystem paths.
- Infer the reader from a channel binding. Rejected: CowBot and one or more integrations can display the same reply.

## Consequences

No database migration or wire-format break is required. If multiple integrations are bound, the prompt names one active platform as a possible destination; it does not enumerate every mirror or guarantee delivery. Other preview inputs, such as tool schemas, are unchanged by this decision.
