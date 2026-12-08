# ADR 0078: Hosted turns do not get host tools

- Status: Accepted
- Date: 2026-12-07
- Discussion: Hosted deployment hardening before public rollout.
- Supersedes: The tool profile in [ADR-0055](0055-server-side-turn-execution.md) for the `hosted` profile only; builds on [ADR-0077](0077-credits-and-hosted-profile.md).

## Context

The narrow self-hosted server tool set includes subprocess execution and file access. A subprocess working directory and workspace approvals are not tenant isolation. Hosted registration also gives accounts ownership of their own workspaces, so workspace permissions must not grant access to the deployment host.

## Decision

The deployed turn executor registers `execute_code`, `read_file`, and `write_file` only in the `self-hosted` profile. In `hosted`, none of those tools is registered, regardless of the account role, agent configuration, approval rules, or whether billing is enabled. There is no hosted override. Channel replies and billing still run; workspace-scoped application features, including agent memory, are unchanged. The configured directory still serves as the attachment storage root for integrations.

## Alternatives considered

- Require approval for every host tool: approval is consent, not process or filesystem isolation.
- Give each workspace a separate working directory: that does not confine a subprocess or establish an isolation boundary.

## Consequences

Hosted agents can answer messages but cannot execute commands or operate on files through those tools. Self-hosted behavior is unchanged. This is a capability restriction, not a claim of full tenant isolation or readiness for public deployment.
