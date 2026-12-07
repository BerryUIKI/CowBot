# ADR 0077: Credits, open registration, and the hosted deployment profile

- Status: Accepted
- Date: 2026-12-07
- Discussion: CowBot's official hosted server; upstream model access goes through the
  separately deployed `api-cowbot` relay gateway.
- Supersedes: None. Adds to [ADR-0043](0043-self-hosted-server-auth.md),
  [ADR-0055](0055-server-side-turn-execution.md), and
  [ADR-0066](0066-invites-as-account-credentials.md).

## Context

CowBot is a self-hosted team server. A deployment creates exactly one owner at
bootstrap and grows by invitation (ADR-0043, ADR-0066); there is no open sign-up,
no notion of money, and one deployment-wide model provider read from
`COWBOT_SERVER_LLM_*` (ADR-0055).

We are standing up the **official hosted server**. Three product requirements
follow from that, and each cuts across a boundary the current design does not
have:

1. **A user signs in and just works.** No provider key is configured on their
   machine; a sent message is answered by the deployment's model.
2. **The service is paid for.** Money must be tracked per account, and a turn
   must not reach a provider when the account cannot pay for it.
3. **Sign-up is open**, because a hosted service has customers who were never
   invited by an existing team.

The upstream model is the `api-cowbot` relay gateway: OpenAI-compatible
`/v1/chat/completions` and native `/v1/messages`, prepaid USD balance, redeem
codes, and `402 insufficient_quota` at zero. It is a *provider*, never the
backend a desktop connects to — its `/health` has no `api_version`, so
`RemoteClient` would refuse it as a CowBot server.

## Decision

### 1. A deployment has a profile

`COWBOT_SERVER_PROFILE` is `self-hosted` (the default) or `hosted`. The binary is
the same; the profile changes which doors are open:

- **Self-hosted** keeps every existing behaviour: no registration route answers,
  no turn is charged, and a wallet read reports a free balance.
- **Hosted** opens registration and charges turns against account credits.

`COWBOT_SERVER_REGISTRATION_ENABLED` remains an explicit switch and always wins;
on the hosted profile it defaults to on, because "hosted" without sign-up is a
team server with extra steps.

### 2. Credit lives on the account, in micro-USD

Two tables (migration `0023`):

- `credit_accounts(user_id, balance_uc, reserved_uc, updated_at)` — one wallet per
  account, spendable in every workspace it can enter. `balance_uc` is checked
  `>= 0` and `reserved_uc` holds the worst case of turns in flight.
- `credit_ledger(id, user_id, amount_uc, kind, reference, note, created_at)` — the
  audit. `kind` is `signup | redeem | manual | usage | adjust`. A usage row is
  referenced by the run (`message.id`) and a **partial unique index** on
  `(reference) WHERE kind = 'usage'` guarantees one charge per run in the
  database, not in a caller's discipline.

Money is a signed 64-bit **micro-USD** integer (1 USD = 1,000,000 uc). Floats
drift once a ledger is summed; the conversion to dollars happens once, at the
API boundary, for rendering.

`credit_reserve` is a single `UPDATE ... WHERE balance_uc - reserved_uc >= ?`, so
two concurrent turns cannot both pass a check only one can afford.

### 3. A turn is reserved before it runs and settled after

In `TurnExecutor::reply` the payer is the message's `Sender::User` — the sender
pays for the answer, and a bridged IM message pays as the principal's account.

1. **Reserve** the worst case: `price(model) × (prompt_bound + output_bound)`,
   bounded by the configured window and output limit.
2. If the reservation is refused, **no upstream call happens**. The channel gets
   a system notice ("Your credit is empty — top up to continue.") and the turn
   ends.
3. Run the turn.
4. **Settle** on the channel's usage delta across the turn, keyed by the message
   id so a repeated settlement charges once. A failed turn, or one that addressed
   nobody, releases the hold and charges nothing.

A settlement failure never fails a turn that already answered; it is logged for
the operator.

### 4. Prices are a file, in the gateway's shape

`COWBOT_SERVER_PRICING_FILE` points at a JSON table
`{model: {input, output, cached}}` in USD per million tokens — the same document
the `api-cowbot` gateway documents, so an operator copies its price table rather
than inventing one. A missing file is an empty table and no turn is charged; a
malformed one stops the server (the rule every `COWBOT_SERVER_*` value follows).
An unlisted model prices at zero, which keeps a forgotten model from failing a
user's turn.

A missing price table on the hosted profile means nobody is charged. That is a
misconfiguration an operator can see in the startup log, not a silent free tier.

### 5. Registration creates the account and its workspace

`POST /api/v1/auth/register` takes name, email, and password, and answers with the
sign-in document (session, user, workspaces). It shares the **same per-source
rate-limit bucket as sign-in**, because it hashes a password on an unauthenticated
request — the same reasoning as invitation redemption (ADR-0066).

The new account gets **its own workspace** it owns, so the app lands somewhere
after signup rather than asking the user to create one. `COWBOT_SERVER_SIGNUP_BONUS_USD`
credits a trial balance when set; it defaults to zero, which the UI renders as
"top up".

### 6. Only the deployment owner mints codes

`POST /api/v1/credit/redeem-codes` (and the list/disable routes beside it) mint
and revoke prepaid codes. They are gated on the **deployment's owner account**
(`COWBOT_SERVER_OWNER_EMAIL`), not on "an Owner of some workspace".

That distinction matters on a hosted server: open registration gives every
account a workspace it owns, so "owner of a workspace" would let any customer
mint money. A code is stored as a SHA-256 hash plus a short prefix; the plaintext
is returned exactly once, like an invitation token.

### 7. No upstream key ever leaves the server

The desktop never obtains a model-provider key. It signs in, the server holds the
gateway key, and turns run server-side with `COWBOT_SERVER_LLM_*` pointed at the
gateway. A `Client` surface (`credit`, `redeem_code`) lets the app read the
balance and redeem a code, but nothing on it carries a provider secret.

The `Client` seam is also where a future external identity plugs in: `AuthService`
issues sessions for a known user, so a GitHub or Google callback only has to
resolve to a `users` row and call the same issuance. No schema change is needed
for that later step.

### 8. Local mode and self-hosting are unchanged

`CreditService::free` is the default `AppState` carries, and the local client
answers `credit()` with a free wallet. The desktop hides the credits panel where
`can_call` is true and the balance is zero, so one screen serves both modes.

## Alternatives considered

- **Charge per workspace instead of per account.** A team pooling money is a real
  product, but it is a second wallet model: who tops up, who may spend, what
  happens when one member drains it. Per account is the smaller change and
  matches the gateway's per-key model.
- **Mint a gateway API key per account and hand it to the desktop.** That is the
  one thing we must not do: it puts a billable secret in a plain-text
  `config.json`, and it cannot be revoked per turn. The server holding the key is
  what makes "sign in and just work" safe.
- **Track money in the ledger only, read the balance by summing.** Correct and
  slower: every availability check would scan the account's ledger. The account
  row is a cached total that the same transaction updates, and the ledger remains
  the audit that proves it.
- **Reserve the exact cost.** The prompt is assembled inside the service, so the
  exact input is unknown before the run. A bound with settlement to the actual is
  the standard shape and the only one that cannot overspend under concurrency.
- **Charge for a stopped or failed turn.** Settlement on the run's recorded usage
  already does this for a turn that produced tokens, which is what the provider
  bills for. A turn that fails before any call releases its hold.
- **A per-workspace provider table now.** Deferred again: the hosted deployment
  uses one provider, and the table would need a key-sealing story that this ADR
  does not require. The `TurnExecutor` does not change shape when it lands.

## Consequences

- **Money is enforced at one chokepoint.** `TurnExecutor::reply` is the only place
  a server turn starts, so no path can reach a provider without a reservation.
- **A hosted deployment can be run today.** `COWBOT_SERVER_PROFILE=hosted`,
  `COWBOT_SERVER_LLM_*` pointed at the gateway, and a price file; the desktop signs
  in, registers, reads a balance, redeems a code, and chats.
- **The gateway's `402` is not surfaced verbatim.** The server refuses before it
  calls the gateway, so the user sees our notice rather than an upstream error.
  A gateway that is up but unpaid still surfaces as a turn failure.
- **Concurrency guard is one statement**, so two simultaneous turns in one
  channel cannot both spend the last of a balance. The channel-level usage delta
  attributes each turn's tokens by before/after, which is exact for one turn at a
  time per channel and approximate if two run concurrently there — a limitation
  worth revisiting before multi-user chat on the hosted profile.
- **Redeem codes are the only top-up.** There is no payment provider; the app
  says so. A gateway that adds online payment changes only where a code is
  minted.
- **The credits panel is server-only.** A local workspace reports a free wallet
  and hides the panel, so no local user is offered a top-up that cannot work.
- **No external identity yet.** GitHub/Google login is a callback that resolves to
  a user and issues a session; the account model and `AuthService::issue` are
  ready for it, and nothing else in this ADR changes.
