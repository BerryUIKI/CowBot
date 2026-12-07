-- Credits, redeem codes, and per-workspace model providers.
--
-- Credits are money, so they are stored as signed 64-bit micro-USD (1 USD =
-- 1,000,000 uc).  Integer arithmetic is exact; a float would drift once a
-- ledger is summed.  `credit_accounts.balance_uc` is the fast read and
-- `credit_ledger` is the audit: the two always agree after a settlement.
--
-- Never edit this file once applied.  sqlx records its checksum.

CREATE TABLE credit_accounts (
    -- One wallet per account.  Spendable in every workspace the account can
    -- enter; the sender of a message pays for the turn it starts.
    user_id     TEXT PRIMARY KEY NOT NULL,
    balance_uc  INTEGER NOT NULL DEFAULT 0 CHECK (balance_uc >= 0),
    -- Worst-case cost of turns in flight, held back from `balance_uc`.
    reserved_uc INTEGER NOT NULL DEFAULT 0 CHECK (reserved_uc >= 0),
    updated_at  TEXT NOT NULL,
    FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
);

CREATE TABLE credit_ledger (
    id           TEXT PRIMARY KEY NOT NULL,
    user_id      TEXT NOT NULL,
    -- Positive credits, negative debits.  `usage` rows are always negative.
    amount_uc    INTEGER NOT NULL,
    -- signup | redeem | manual | usage | adjust
    kind         TEXT NOT NULL,
    -- The run id (usage) or the redeem code id (redeem), so a settlement is
    -- idempotent when this is a run id.
    reference    TEXT,
    note         TEXT,
    created_at   TEXT NOT NULL,
    FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
);

CREATE INDEX idx_credit_ledger_user ON credit_ledger(user_id, created_at);

-- One redemption row per run settlement: a run is charged once.
CREATE UNIQUE INDEX idx_credit_ledger_usage ON credit_ledger(reference)
    WHERE kind = 'usage';

CREATE TABLE redeem_codes (
    id           TEXT PRIMARY KEY NOT NULL,
    -- Only the hash is stored, like a session token: a leaked database does
    -- not yield working codes.
    code_hash    TEXT NOT NULL UNIQUE,
    -- First characters of the plaintext, so an operator can identify a code
    -- without reading it out.
    code_prefix  TEXT NOT NULL,
    amount_uc    INTEGER NOT NULL,
    batch        TEXT,
    -- active | redeemed | disabled
    status       TEXT NOT NULL DEFAULT 'active',
    redeemed_by  TEXT REFERENCES users(id) ON DELETE SET NULL,
    redeemed_at  TEXT,
    expires_at   TEXT,
    created_at   TEXT NOT NULL
);

CREATE INDEX idx_redeem_codes_batch ON redeem_codes(batch);
CREATE INDEX idx_redeem_codes_status ON redeem_codes(status);

