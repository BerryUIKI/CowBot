# ADR-0095: Source ratchets and the split refactor

- **Status**: Accepted
- **Date**: 2026-12-21
- **Discussion**: P4.6 of [P4 — Orca-derived patterns](../plans/P4-orca-patterns.md)
- **Supersedes**: None
- **Related**: [ADR-0025](0025-migrations-and-checksums.md), [ADR-0040](0040-generated-desktop-types.md), [ADR-0045](0045-remote-client.md), [ADR-0063](0063-trunk-based-development.md)

## Context

The largest sources had grown unchecked: `desktop/src-tauri/src/commands.rs`
(≈6.6k lines), `desktop/src/App.tsx` (≈5.9k), `desktop/src/styles.css`
(≈7.9k), `crates/cowbot-service/src/conversations.rs` (≈3.1k),
`crates/cowbot-service/tests/conversations.rs` (≈3.0k),
`crates/cowbot-client/src/local.rs` (≈3.1k),
`crates/cowbot-client/src/remote.rs` (≈2.2k), and
`desktop/src-tauri/src/config.rs` (≈2.2k), with a long tail of crate files
between 1k and 1.7k lines. Nothing in CI noticed when a file grew, and
nothing pinned the count of `@ts-nocheck`, `any`, or `#[allow(...)]`
escapes, so a suppression added to silence a type or lint error could stay
forever.

P4.6 adopts Orca's source-size and suppression ratchets: a small script and a
checked-in budget make every cap and pinned count visible and enforced in CI,
so counts can only go down.

## Decision

### 1. Ratchet script and budget

`desktop/scripts/check-ratchets.mjs` reads `ratchets.json` at the repository
root and checks the files `git ls-files` reports (committed or staged):

- **Line caps.** Every tracked `.rs`, `.inc`, `.ts`, `.tsx`, `.js`, `.mjs`,
  `.css`, and `.sql` source file is counted; a file keeps its own cap in
  `line_caps`, otherwise the `default_line_cap` (1,000 lines) applies.
  `desktop/src/generated/` and the i18n catalogues `desktop/src/i18n/*.ts`
  are exempt from the line cap because they are emitted or generated from one
  catalogue each. Every entry in `line_caps` must still be a tracked source
  file, so a rename cannot silently drop a cap. Lines are counted by newline;
  the caps in `ratchets.json` were set to the post-split sizes.
- **TypeScript escapes.** A `@ts-nocheck`, `@ts-ignore`, or
  `@ts-expect-error` comment in `desktop/src` and an explicit `any` type
  annotation (`: any`, `as any`, `<any>`, `any[]`, `Array<any>`, …) are
  each counted and pinned at **0** in `pins.ts_suppressions` and
  `pins.ts_any_annotations`. A count differing from the pin fails, so the pin
  cannot be raised in a feature PR without the diff showing it.
- **Rust escapes.** `#[allow(...)]` attributes across tracked `.rs` files are
  counted and pinned in `pins.rust_allows` (22 today, all
  `#[allow(clippy::too_many_arguments)]` except none). The pin may go down as
  signatures lose arguments; it does not go up.

`pnpm run check:ratchets` (from `desktop/`) runs the script, and the
workspace job in `.github/workflows/ci.yml` runs
`node desktop/scripts/check-ratchets.mjs` before formatting, clippy, and the
test suite. A failure names each offending file, count, and cap or pin. The
script needs only Node's standard library; it has no dependencies.

`ratchets.json` has one entry per file above 800 lines at the time of the
split, plus every file the split refactor created (so a new module cannot be
refilled past its current size without moving its cap). Lowering a cap after
a later split is the only expected edit; raising or adding one is a deliberate
budget change in a PR that says why.

### 2. Split refactor

Each split is a pure move: no behavior or test change, verified by building
and running the unchanged test suites, and the caps lowered to the new sizes
(or set to the post-split file sizes for new modules).

- **Tauri commands.** `desktop/src-tauri/src/commands.rs` is now a small root
  module that declares and re-exports 18 domain submodules under
  `desktop/src-tauri/src/commands/` — `app`, `approvals`, `audit`, `channels`,
  `comms`, `conversations`, `integrations`, `memory`, `models`,
  `official_cmds`, `overview`, `previews`, `projects`, `server`, `tasks`,
  `team`, `workflow`, `workspace` — plus `tests`. `lib.rs` keeps calling
  `commands::*` through the re-exports; each submodule starts with
  `use super::*;`. The official API commands live in `official_cmds` because
  the root module imports `official` as a sibling crate.
- **Tauri config.** `desktop/src-tauri/src/config.rs` keeps the shared config
  types and declares `config/providers.rs` (provider construction),
  `config/projects.rs` (project registry and provider resolution), and
  `config/tests.rs`.
- **Service conversations.** `crates/cowbot-service/src/conversations.rs`
  declares `conversations/compact.rs` (compaction and clearing),
  `conversations/prompt.rs` (system prompts and request assembly),
  `conversations/router.rs` (routing, parsing, and selection),
  `conversations/reply.rs` (single-agent and side-question replies),
  `conversations/group.rs` (group replies, and the turn recording helpers it
  shares), and `conversations/tests.rs`. The integration test file
  `crates/cowbot-service/tests/conversations.rs` keeps one import header and
  pulls its fixtures and cases from `tests/conversations/*.inc`.
- **Client.** `crates/cowbot-client/src/local.rs` declares
  `local/client.rs` (the single `impl Client for LocalClient`, kept as one
  block because Rust allows one trait impl per type) and `local/tests.rs`.
  `crates/cowbot-client/src/remote.rs` declares `remote/connection.rs`
  (resume, sign-in, and request plumbing) and `remote/wire.rs` (wire response
  shapes and their conversions).
- **Desktop shell.** `desktop/src/App.tsx` keeps state, effects, and handlers
  and mounts four extracted views: `AppSidebar.tsx` (search, chat and
  conversation lists, account row), `AppChatView.tsx` (chat header, timeline,
  composer), `AppTasksView.tsx` (task form and list), and `AppOverlays.tsx`
  (inspector, onboarding, dialogs, context menus, remember-modal). The props
  each view takes are `Pick`s of `AppShell` in `desktop/src/appShell.ts`, whose
  field types are inferred from App's own declarations, so the interface
  cannot drift. Presentation helpers (`senderLabel`, `PinMark`, previews,
  sorting) live in `desktop/src/appHelpers.tsx`.

### 3. What is not copied from Orca

Only the source-budget and suppression ratchets are adopted. Orca's large set
of custom lint rules and performance audits is not; the existing
`fmt`/`clippy -D warnings`/test gates already cover those areas.

## Alternatives considered

- **Rely on review to keep files small.** Rejected: the largest files grew
  through many reviewed PRs because no gate named a size limit, and the same
  drift would return.
- **Enforce a single default line cap with no per-file caps.** Rejected: it
  would force splitting a long tail of files in one change, and a file could
  grow to just under the cap in any single PR anyway. Per-file caps pin every
  large file to its current size and let future PRs lower them one at a time.
- **A full custom lint suite (Orca's rule set).** Rejected: most rules
  duplicate `clippy` and `tsc`; the two counts that `tsc` does not catch —
  suppressions and `any` — are the ones worth pinning.
- **Split by copying traits or splitting `impl Client for LocalClient` into
  several impl blocks.** Rejected: Rust allows only one trait impl per type
  per crate, so the client impl is one block inside a child module that can
  still reach `LocalClient`'s private fields.

## Consequences

- CI fails when a source file exceeds its cap or a TypeScript suppression,
  explicit `any`, or Rust `#[allow(...)]` moves away from its pin. Counts can
  only go down; raising one is a visible, reviewable change to `ratchets.json`.
- `commands.rs`, `config.rs`, the service conversation module, both client
  implementations, and `App.tsx` are decomposed by concern; their new modules
  are pinned at the split sizes in `ratchets.json`, and later work lowers the
  remaining large-file caps as those files are split.
- `styles.css`, `api.ts`, `SettingsView.tsx`, `ModelProviderSettings.tsx`,
  `crates/cowbot-core/src/conversation.rs`, and the other files still above
  the 1,000-line default carry individual caps until later splits; they
  cannot grow further in the meantime.
- Tests are unchanged by the split: the workspace, desktop frontend, and
  Tauri backend suites pass with the same counts, and generated desktop types
  did not change because no `cowbot-core` type did.
- The next migration number remains `0028`, and the next ADR number is `0096`.
