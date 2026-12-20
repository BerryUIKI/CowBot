-- Import bookkeeping for another bot application's folder (ADR-0094).
--
-- One row per source item a confirmed import wrote (persona agent, one
-- memory/skill entry, one schedule automation). The two fingerprints let an
-- update tell source changes apart from user edits and deletions. The source
-- key is a hash of the canonical folder path; item keys are stable within it.
--
-- Never edit this file once applied: sqlx records its checksum.

CREATE TABLE external_bot_imports (
    workspace_id           TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    source_key             TEXT NOT NULL,
    item_key               TEXT NOT NULL,
    -- agent | memory | automation
    target_kind            TEXT NOT NULL,
    target_id              TEXT NOT NULL,
    source_fingerprint     TEXT NOT NULL,
    imported_fingerprint   TEXT NOT NULL,
    imported_at            TEXT NOT NULL,
    PRIMARY KEY (workspace_id, source_key, item_key)
);
