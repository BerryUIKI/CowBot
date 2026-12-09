# P3 — The official CowBot API as a model provider

- Status: Proposed
- Date: 2026-12-09
- Related: [ADR-0077](../ADR/0077-credits-and-hosted-profile.md) (the self-hosted
  server's own credits), [ADR-0080] (to be written with this work),
  [API.md](../../../api-cowbot/docs/API.md) and
  [APP-INTEGRATION.md](../../../api-cowbot/docs/APP-INTEGRATION.md) in the
  gateway repository.
- Follow-ups: third-party OAuth (GitHub/Google) once the gateway exposes a
  callback; online payment inside the app.

## Goal

A CowBot user signs in with the account they use on `cowbot.top`, and CowBot
configures the official model API for them without them touching a key. The
official API is a **model provider** — the same rank as OpenAI — so it works in
local mode and while connected to a customer's own CowBot server.

## Two services, easy to confuse

This work exists because two different products share the CowBot name. Keep them
apart in every document and in the UI copy:

| | CowBot official API | CowBot server (customer-deployed) |
|---|---|---|
| Who runs it | We do, at `https://api.cowbot.top` | The customer, on their own host |
| What it is | Accounts, keys, prepaid balance, `/v1` model relay | Workspaces, members, channels, approvals, server-run turns |
| Account system | `POST /api/user/login`, session `usc_…`, keys `sk-…` | `POST /api/v1/auth/sign-in`, bearer session |
| Balance | `/api/user/billing` | per-account credits settled by `TurnExecutor` (ADR-0077) |
| In this app | **A model provider** | **Settings → Server** (team mode) |
| Who configures it | The user, by signing in | The customer, with `COWBOT_SERVER_*` |

We do not deploy the second one for anybody; we publish how to.

The two are unrelated at runtime. A server deployment uses our API as its
upstream model; a desktop can use either our API (locally) or the customer's
server (collaboration). Nothing in this work changes the server.

## Decisions confirmed with the user

1. **The account is the same account as the website.** `cowbot.top` and
   `api.cowbot.top` share one user table, so "verify the password" is exactly
   `POST /api/user/login`. No second credential, no local password store.
2. **The official API is a model provider, not a connection mode.** It joins the
   provider catalogue beside OpenAI and Anthropic. It is available in local mode
   and in server mode.
3. **Signing in issues the key automatically.** After a successful login CowBot
   calls `POST /api/user/keys`, stores the `sk-…` key in the provider it just
   created, and selects it. The plaintext is returned once, so this must happen
   in the same step.
4. **Balance and redeem come from the official account.** `/api/user/billing`
   and `/api/user/redeem` feed the credits panel whenever the official provider
   is the active one.
5. **OAuth is later.** Until the gateway exposes a callback endpoint, the only
   door is username/password. The design keeps one `sign_in` entry point so a
   callback can reuse it.
6. **Registration links to the website.** The card offers "Create an account"
   as a link to `https://cowbot.top`, so there is one registration UI to
   maintain.
7. **Signing out keeps the key and says nothing about it.** Re-signing in reuses
   the stored key. Removing a key is a separate, explicit action.

### Sign-in: in-app form now, browser handoff later

The user asked whether signing in could also move to the website. Evaluated:

| Option | Backend work | UX | Verdict |
|---|---|---|---|
| **A. In-app form** (`POST /api/user/login`) | None — endpoint exists and is documented | Password typed once, key created automatically | **Do this now** |
| B. Browser handoff (loopback listener or custom URL scheme returns a one-time code) | New authorize/token endpoints, plus CSRF/state handling | Password never touches the app; 2FA and CAPTCHA become possible later | **Later**, when the gateway offers it |
| C. No in-app login: sign in on the site, paste an API key | None | Breaks "type your password and CowBot sets itself up" | Rejected — it was the original requirement |

Recommendation: **A now, B later.** A is small and uses a documented endpoint.
B only removes password handling, which A does in memory and never stores; it
pays for itself when the account gains 2FA or social login, and then it replaces
A behind the same `sign_in` seam described in §A. C would drop the automatic
key, so it is not on the table.

## The provider screen

The official API is recommended, so it comes first, and the other paths recede
by weight and size. One screen, three layers:

```
┌──────────────────────────────────────────────────────────┐
│  Connect a model                                          │
│                                                           │
│  ┌────────────────────────────────────────────────────┐  │
│  │  Sign in with your CowBot account                  │  │  ← primary card
│  │  Use the same account as cowbot.top.               │  │
│  │  [ username            ]                           │  │
│  │  [ password            ]                           │  │
│  │  [        Sign in        ]                         │  │
│  └────────────────────────────────────────────────────┘  │
│                                                           │
│  Use an API key                       ← small link        │
│     [ sk-…                          ]                     │
│     Base URL is set for you.          ← no URL fields     │
│                                                           │
│  Use another provider's API      ← smaller, quieter link  │
└──────────────────────────────────────────────────────────┘
```

- **Card**: the recommended path. Signing out of the account removes the
  provider it created and returns this screen.
- **Use an API key**: reveals a single field. The base URL, protocol
  (`openai`), and model list are CowBot's and are not shown or editable. This is
  for someone who already made a key on `cowbot.top`, or who keeps several
  devices.
- **Use another provider's API**: opens the existing vendor-first catalogue
  unchanged. It stays the last way in, never the first.

Once signed in, the same screen shows the account, the active model, the
balance, and a "Manage on cowbot.top" link instead of the form.

### Proposed copy

English canonical, then the Chinese the user will see:

| Key | English | 中文 |
|---|---|---|
| `models.official.title` | Sign in with your CowBot account | 用 CowBot 账号登录 |
| `models.official.hint` | The same account you use on cowbot.top. CowBot creates and saves an API key for you. | 和 cowbot.top 网页是同一个账号。登录后 CowBot 会自动创建并保存 API 密钥。 |
| `models.official.signIn` | Sign in | 登录 |
| `models.official.useKey` | Use an API key | 使用 API 密钥 |
| `models.official.keyHint` | Created on cowbot.top. The address is already set. | 在 cowbot.top 创建。地址已为你填好。 |
| `models.official.otherProviders` | Use another provider's API | 使用其他供应商 API |
| `models.official.signedInAs` | Signed in as {name} | 已登录：{name} |
| `models.official.manage` | Manage on cowbot.top | 在 cowbot.top 管理 |
| `models.official.signOut` | Sign out | 退出登录 |
| `models.official.emptyBalance` | Your CowBot credit is empty. Top up to keep chatting. | CowBot 额度已用完，充值后继续对话。 |

"Use another provider's API" is deliberately longer than "Use an API key" so
that it reads as the fallback even at the same font size.

## Design

### A. One account, verified upstream

The desktop stores no password. It keeps what the gateway returns:

```rust
/// The signed-in official account (desktop runtime state).
pub struct OfficialAccount {
    /// `usc_…`; sent on /api/user/* calls.
    pub session: String,
    /// When the session stops being valid (from `expires_in_ms`).
    pub expires_at: DateTime<Utc>,
    pub username: String,
    pub user_id: i64,
}
```

Stored in `config.json` beside the provider keys, which are already plaintext
there. A `401 auth_error` on any account call clears it and shows the sign-in
card again.

Session lifetime is 720 hours per `/api/public/config`; the desktop refreshes
the cached profile on launch and treats a failed refresh as signed out.

### B. The key is created, stored, and never shown

On a successful login:

1. `POST /api/user/login` → `{session, user}`.
2. `POST /api/user/keys` with `{name: "CowBot · <device name>", models: ""}` →
   `{key, token}`.
3. Write a `ProviderConfig` with `protocol: openai`,
   `base_url: https://api.cowbot.top/v1`, `api_key: Some(key)`, and the models
   from `GET /api/public/models`.
4. Set `active_provider_id` to it.

The plaintext key lives in `config.json` only. It never crosses to the frontend
(the existing `has_api_key` rule), and the UI toggles sign-in state by whether
an official provider exists, not by holding the key.

**The UI never names the key.** There is no "your key" panel, no copy button, and
no way to read it — a customer who wants the plaintext makes one on
`cowbot.top`. CowBot's own key is an implementation detail: it is created once,
reused on every later sign-in on the same device, and only replaced if the
stored one is missing or the gateway rejects it with 401.

Signing out keeps the key so a later sign-in on the same device reuses it.
Removing it is a separate action ("Remove the key from this device"), which also
calls `DELETE /api/user/keys/{id}` so the account's key list stays honest.

`POST /api/user/keys` is called once per device. If the user signs in again on
a device that already has an official provider, the existing key is reused
rather than minting duplicates. `GET /api/user/keys` exposes `key_prefix` so
the app can tell a live key from a revoked one without ever holding plaintext.

### C. Models, prices, and context windows

`GET /api/public/models` returns ids and USD-per-million prices, not context
windows. CowBot needs a window for the capacity check and compaction, and a
guessed window is worse than none.

**Decision: the gateway must report the window, and CowBot reads it.** The
backend adds `context_window` (and `max_output_tokens` where known) to each
`data[]` entry of `/api/public/models`, and to the `/v1/models` response. See
"Backend requests" below for the exact shape.

With that field present:

- Discovery fills `model_metadata` when the provider is created, so the context
  meter and the capacity check work on the official provider exactly as they do
  for any hand-configured one.
- Seeding `pricing_usd_per_mtok` from the same response makes Settings → Usage
  correct for the official provider with no extra work.

Until the field ships, the official provider loads with an **empty**
`model_metadata`. That is already a supported state: CowBot falls back to the
character estimator and skips the window-based capacity check rather than
guessing (ADR-0035). The UI says "estimated" in that case, so the gap is
visible rather than silent.

### D. Balance and redeem

The credits panel reads `/api/user/billing` when an official provider exists:

| Gateway field | Panel |
|---|---|
| `balance_usd` | Balance |
| `reserved_usd` | Held |
| `available_usd` | Available |
| `can_call` | Whether the composer warns |
| `ledger.data[]` | Ledger rows |
| `redeem_enabled` | Shows the redeem form |

Redeem is `POST /api/user/redeem {code}`; show the returned `balance_usd`. The
error mapping is the gateway's: `404` unknown, `409` used, `410` expired or
disabled, `429` throttled.

This is a **different** source from the server-mode wallet (ADR-0077). Both may
exist at once: a user can be connected to a customer's server and still have an
official provider configured locally. The panel is labelled "CowBot API" so the
two balances are never confused. When both are shown, the server wallet stays
inside Settings → Server and the official one inside Settings → Models.

`402 Insufficient balance` from `/v1` during a turn surfaces as "Your CowBot
credit is empty" with a link to the panel, in place of a raw provider error.

### E. Where the provider lives in the code

No migration: the account and the provider are device-local state, like every
other provider. The work sits at the desktop boundary:

- `desktop/src-tauri/src/official.rs` (new): a small HTTP client for
  `/api/user/login`, `/api/user/keys`, `/api/user/billing`,
  `/api/user/redeem`, `/api/public/models`, `DELETE /api/user/keys/:id`. Built on
  `reqwest` + `rustls` against the system trust store — no leaf pin (the
  gateway's own guide says so; the certificate renews).
- `config.rs`: `OfficialAccount` plus a marker on `ProviderConfig`
  (`source: ProviderSource::{Manual, Official}`) so the UI knows which provider
  is CowBot's and cannot be edited like a normal one.
- `commands.rs`: `official_sign_in`, `official_sign_out`, `official_sign_in_key`,
  `official_status`. The first returns a view without the key.
- Frontend: the new card inside `ModelProviderSettings.tsx` above the catalogue,
  `Onboarding.tsx`'s model step reusing the same component (it already does),
  and the credits panel reading the official source when present.
- 13 locale catalogues, plus `docs/` and ADR-0080.

`base_url` is a single constant, `https://api.cowbot.top`, matching the gateway
guide's rule that every URL is built from one constant.

### F. Failure modes the copy must cover

| Situation | What the user sees |
|---|---|
| Wrong password | Inline "Wrong username or password", form stays |
| Disabled account (`403`) | "This account is disabled. Contact support." |
| Throttled (`429`) | "Too many attempts, try again later." |
| Balance zero | "Your CowBot credit is empty", redeem/top-up link |
| Key deleted on the site | A turn fails with 401 → "Your key was removed. Sign in again." |
| Network down | The existing provider error, unchanged |

## Backend requests (for the gateway team)

These are the only things CowBot needs that `API.md` does not already provide.

### 1. Context windows on the model list

Add to every entry of `GET /api/public/models` (and mirror it in `/v1/models`
so a keyed client sees the same facts):

```json
{
  "data": [
    {
      "id": "deepseek-v4.1-flash-1017",
      "input_price_usd_per_mtok": 0.27,
      "output_price_usd_per_mtok": 1.1,
      "cached_price_usd_per_mtok": 0.07,
      "context_window": 131072,
      "max_output_tokens": 8192
    }
  ]
}
```

- `context_window` — the model's usable input window in tokens. Required by
  CowBot: without it the app can only estimate, and it says so in the UI.
- `max_output_tokens` — optional; used to subtract the reply budget from the
  window, exactly as the app does for a hand-configured provider.
- Both fields **optional in the JSON** so the app can run against a gateway
  that has not shipped them yet. Absent means "unknown", never `0`.

### 2. A key name that reads well in the console

CowBot creates one key per device. The name appears in the account's key list
on `cowbot.top`, so it should say where the key is, not what made it.

Recommendation: **`CowBot · <device name>`**, e.g. `CowBot · Berry's laptop`.

- Include the device, because a user with two computers will see two keys and
  needs to revoke the right one.
- Include the app name, so an unknown key on the list is obviously not CowBot's.
- Do not include a timestamp in the name; the gateway already shows creation
  time and the date in the name makes it harder to scan.

CowBot will send this string. The gateway needs no change for it — this is
copy, not protocol — but the console should keep long names (≥ 40 characters
should truncate, not wrap the row).

### 3. Nothing else

Sign-up, login, key creation, billing, redeem, and `/v1` all already exist and
are documented. No new endpoint is required for the first version.

## Work breakdown

1. **Official client in the Tauri backend** — `official.rs`, typed request and
   response structs matching `API.md`, unit tests against a local stub server.
2. **Config and commands** — `OfficialAccount`, `ProviderSource`, the four
   commands, sign-out removing the provider and (optionally) deleting the key.
3. **Provider lifecycle** — create on sign-in, adopt on app start, refuse to
   edit or delete it as a normal provider (offer "Sign out" instead).
4. **The provider screen** — the card, the key link, the catalogue link; the
   onboarding step inherits it.
5. **Credits** — billing, ledger, redeem, and the empty-balance state, labelled
   as the CowBot API wallet.
6. **i18n** — the copy above in 13 catalogues.
7. **Docs** — ADR-0080, `docs/ARCHITECTURE.md`, `docs/ROADMAP.md`,
   `docs/LIMITATIONS.md`, `docs/USER_GUIDE.md`; `CLAUDE.md`'s Current Status.

Step 1 must tolerate an unknown `context_window` from the day it lands, so it
does not wait on the gateway change in "Backend requests".

Each step is its own PR against `main`. CI gates: workspace fmt/clippy/test and
the desktop frontend/Tauri trio.

## Resolved while aligning

1. **Context windows.** The gateway reports them (`context_window`,
   optional `max_output_tokens`); the app fills `model_metadata` from the list.
   Until then it estimates and says so. See "Backend requests".
2. **Key name.** `CowBot · <device name>`, recommended to the backend team and
   not user-editable.
3. **Sign-out policy.** Keep the key; removing it is a separate action.
4. **Registration.** A link to `https://cowbot.top`; no in-app sign-up form.
5. **Sign-in location.** In-app form now, browser handoff when the gateway adds
   the endpoints — same seam either way.

Still open for implementation: whether the in-app credits panel also needs a
"top up on cowbot.top" link while online payment does not exist (recommend
yes — `cowbot.top` is where codes are bought).
