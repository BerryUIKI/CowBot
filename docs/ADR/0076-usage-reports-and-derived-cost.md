# ADR 0076: A usage report prices nothing it does not own

- Status: Accepted
- Date: 2026-12-07
- Discussion: #329
- Supersedes: None. Extends [ADR-0029](0029-token-usage-accounting.md).

## Context

ADR-0029 records normalized token usage for every model call in `llm_calls` and
notes that a number of later views were expected to read it: cache hit rate,
context occupancy, and cost. The first two shipped with the context meter. The
third never did, and `docs/USER_GUIDE.md` still says there are no cost views.

`llm_calls` already holds everything a total needs: model, agent, channel,
task, call kind, the five token fields, and a timestamp. What it does not hold,
and should not, is a price. A price is a statement about the user's contract
with a provider. Prices change, relays alias model names, and a wrong price is
worse than none — the same reasoning ADR-0029 §5 gives for a context window.

`llm_calls` also has no workspace column. A call belongs to whatever it was for,
so the workspace comes from the channel or the task it references.

## Decision

### 1. The report is a read, and it is scoped through joins

`Store::usage_report` returns one `UsageReport` for `[start, now]`: every call's
totals, one entry per active day, and rows grouped by model, agent, call kind,
or channel. One predicate — `COALESCE(channels.workspace_id,
tasks.workspace_id)` plus the time window — is used by the totals, the days,
and the groups, so the three can never disagree. A call with neither a channel
nor a task cannot be placed in a workspace and is excluded; every current
recorder sets one or the other.

A call with no value for the grouping key (a router call has no agent; a task
may have no channel) collapses into one bucket rather than being dropped, so
the groups always add up to the totals. Labels are resolved in the same
statement, and a label that resolves to nothing is the UI's to name.

### 2. A range boundary is UTC midnight

The store records `created_at` in UTC and has no notion of the device's zone.
A window computed from a local clock would silently include or drop calls near
the boundary, so a range starts at UTC midnight and the view says so. This is
less pretty than local midnight and more honest.

### 3. Prices live in the device, cost is derived per view

`ModelMetadata` gains optional `input_per_million`, `output_per_million`,
`cache_read_per_million`, `cache_write_per_million`, and `pricing_currency`.
`desktop/src-tauri/src/pricing.rs` multiplies the tokens of a model group by the
price the device holds *now*. A price is never written to a usage row, so
correcting a price corrects the whole history.

- No price is not a zero price. A model with no price shows no cost, and the
  view names it so a total that looks low can be explained.
- A partially priced model shows **no** cost rather than a number that
  undercounts. A user who set only an input price would otherwise see less than
  they paid with nothing on screen saying why.
- A cached read with no cache price is billed at the input rate; a cache write
  is priced only when its own price is given, because assuming a write is free
  would understate the bill.

There is no bundled price catalogue. A bundled table goes stale silently, and
an import the user reviews is the only form of a default this decision allows.

### 4. Any member may read the token totals

Token counts are not content, so `GET /api/v1/workspaces/{id}/usage` needs only
membership (`require_member`), unlike the audit log, which carries tool
arguments and needs `can_administer`. The desktop's `Settings → Usage` reads
the same report through the `Client` trait, so a local workspace and a server
workspace show the same numbers.

## Alternatives considered

- **Store a computed cost per call.** Correct when written and wrong forever
  after the first price correction, and it bakes a price into a row whose
  provider may have reported no usage at all. Rejected.
- **Ship a model price table.** Convenient, and silently wrong as soon as a
  vendor changes a price or a relay renames a model. Rejected for an explicit,
  editable entry; a user can still paste a table they reviewed.
- **Add a `workspace_id` column to `llm_calls`.** A migration to denormalize a
  value the channel and task already carry, with a backfill that could still
  miss a call. Rejected while the joins are cheap.
- **Attribute usage to the user who typed the message.** `llm_calls` has no
  user column, so a per-member breakdown needs a new migration and touches
  every recorder. Left out of this change rather than guessed at.
- **Enforce a budget from the report.** A turn would fail on data a provider
  may not have reported; the view states what it knows instead.

## Consequences

- Usage data is finally visible: totals, a daily chart, and a breakdown by
  model, agent, call kind, or channel, with a cost where a price exists.
- Nothing is pruned. The table grows one row per call and an all-time report
  scans it; a retention policy and a daily rollup are the obvious follow-ups
  once a workspace is large.
- Deleting a task deletes its calls (the `runs` cascade), so a historical
  total can move backwards. The view does not claim otherwise.
- The price fields are device-local and never enter a workspace package, the
  server, or an agent prompt, matching `ui_locale` and `model_metadata`.
- Server-mode cost is the *reader's* prices, not the operator's. Two people on
  one workspace can see different costs for the same tokens; this is the same
  trust boundary as the model configuration it reads.
