# ADR 0079: The official API is a model provider

- Status: Accepted
- Date: 2026-12-09
- Discussion: [P3 official API provider plan](../plans/P3-official-api-provider.md).
- Supersedes: None. Builds on [ADR-0048](0048-default-model-and-connections.md)
  (one default model, connections supply one), [ADR-0012](0012-local-model-configuration.md)
  (device-local providers), and [ADR-0077](0077-credits-and-hosted-profile.md)
  (the customer-deployed server's own credits, which this does not replace).

## Context

CowBot ships with two ways to run a model: a provider configured on this device,
or a customer-deployed CowBot server that answers turns itself. Neither covered
the product we actually sell: an account on `cowbot.top`, a prepaid balance, and
an OpenAI-compatible relay at `https://api.cowbot.top/v1`.

Users told us the intended experience was short: type the password they already
use on the website, and the app is ready to chat. Everything else — an API key,
an endpoint, a model list — is implementation detail nobody wants to look at.

Two products share the CowBot name and must stay apart:

| | Official API | Customer-deployed server |
|---|---|---|
| Operator | Us | The customer |
| Surface | `/api/user/*`, `/v1` | `/api/v1/*` |
| In the app | A model provider | Settings → Server |

## Decision

### 1. A provider, not a backend mode

The official API joins the provider catalogue beside OpenAI and Anthropic. It
is available in local mode and while a device is connected to a customer's
server, and selecting it never changes which workspace the app is open on.

This matters because the two may be used together: a team on a customer's server
can still choose CowBot's official relay as the model behind the server's turns,
or behind their own local runs.

### 2. The account is the website's account

Sign-in is `POST /api/user/login` with the same username and password as
`cowbot.top`. The gateway and the website share a user table, so verifying the
password once is the whole credential exchange. CowBot stores no password: what
is written to `config.json` is the gateway's session and the username.

A rejected password keeps the form; a `403` names a disabled account; a `429`
asks the user to wait. The app never invents a local password, never offers
"forgot password" logic, and never caches the credential.

### 3. The key is CowBot's, and the UI never shows it

On a successful sign-in the app creates one key per device,
`POST /api/user/keys`, names it `CowBot · <device>`, and stores it in the
provider it also creates. The plaintext is returned once and never leaves the
backend: no panel, no copy button, no field a user can read it from.

- A sign-in on the same device reuses the stored key when the account still
  lists it as active; a duplicate is only minted when the stored one is missing
  or revoked.
- Signing out keeps the key, so signing back in is instant and history stays
  continuous.
- Deleting a key is a separate, explicit action (`official_remove_key`), because
  it is the only irreversible half.

A customer who wants a plaintext key makes one on `cowbot.top`; that is a
different key from CowBot's.

### 4. The provider is recognised by a marker, not by a name

`ProviderConfig` gains `source: ProviderSource`, `Manual` or `Official`. A
marker rather than a naming convention because the app must know this on the
next launch, offline, with nobody signed in.

Three rules follow from it:

- The provider form cannot edit or delete an official provider; the UI offers
  sign-out instead.
- `delete_model_provider` refuses an official provider, so the only path that
  removes it is a sign-out that also clears the account.
- The provider id is `official-<user id>`, so a second sign-in replaces rather
  than duplicates.

### 5. Context windows are the gateway's to report

CowBot's capacity check and compaction want a model's window. The official
model list does not report one yet, and a guessed window is worse than none.

`OfficialModel` therefore carries `context_window` and `max_output_tokens` as
**optional** fields. The gateway is asked to add them (see the plan's "Backend
requests"); until it does, an official provider loads with unknown windows, and
CowBot estimates rather than assuming (ADR-0035). Prices, which the gateway does
report, are stored in the same metadata, so Settings → Usage prices official
turns correctly from the first version.

`normalized_metadata` keeps an entry when **any** field says something, not just
a window. Without that exception an official model's price would be discarded
and every turn would report as free.

### 6. TLS: the system trust store, no pin

The certificate is a public CA's and is renewed every ~60 days. A leaf pin would
break the app at the first renewal, so the client uses the system store, which
is also what the gateway's own integration guide requires.

### 7. Browser sign-in is the later half, not a different design

Signing in inside the app is what ships first: it uses a documented endpoint and
puts the password in memory once. When the gateway exposes an authorize endpoint,
a browser handoff replaces only the first step — the account, the key lifecycle,
and the provider are unchanged. A version that asked users to sign in on the
website and paste a key was rejected because it drops the automatic setup that
prompted this work.

## Alternatives considered

- **A second backend mode.** It would have made the official API and a
  customer's server mutually exclusive, which they are not; and it would have
  duplicated the provider stack for no gain.
- **A bundled key or a shared account.** Every user would share one balance,
  and no per-account billing would be possible.
- **Showing the key.** It turns a managed credential into something users can
  copy into other software, leak, and then blame CowBot for; and the gateway
  already has a place to make a personal key.
- **User-editable name for CowBot's key.** Two devices become indistinguishable
  in the account's key list, and revoking the right one is guesswork.

## Consequences

- A user gets a working model after typing a password, with no key pasting.
- The app stores a session and a key in `config.json`, which already holds
  provider keys in plaintext; no new class of secret is introduced.
- An official provider cannot be edited like a manual one, which is a smaller
  surface than a feature: the model list refreshes on sign-in.
- Until the gateway reports context windows, official turns use the estimator
  and the capacity check skips, which the UI states rather than hides.
- A revoked key surfaces as a turn failure with a 401; the user signs in again
  and the app reuses or re-mints as needed.
- The customer-deployed server is untouched. A deployment can still point at
  the official relay through `COWBOT_SERVER_LLM_*` as it always could.
- A second source, `official-key`, covers the user who already made a key on
  `cowbot.top`: CowBot still owns the address, protocol, and model list, but no
  account is signed in. Both sources share one slot — the id of whichever
  official provider exists — so switching between them replaces the provider in
  place and conversations pinned to it keep working. `is_official()` covers both
  (they cannot be edited or deleted as connections); `is_account()` tells the
  sign-in state apart.
- The account's wallet is shown where the account is managed. Settings → Models
  reads `GET /api/user/billing` and prints the balance, the reserved hold, and
  the recent ledger, and `POST /api/user/redeem` credits a code from there. Two
  facts shape it: the panel appears only for a signed-in account, because a key
  made on `cowbot.top` carries no session to read a balance with; and it is
  labelled as the **CowBot API's** wallet, never a bare "balance", because a
  device may also be connected to a customer's server that keeps its own credits
  (ADR-0077). Nothing here creates money — a top-up still happens on
  `cowbot.top`, and `redeem_enabled` decides whether the code form is offered at
  all. The empty state is named twice, once in the panel and once in place of a
  turn's provider error when the relay answers `402 Insufficient balance`, since
  every new account starts in exactly that state.
