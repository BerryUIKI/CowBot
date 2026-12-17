-- Connector authorization and attribution (ADR-0091).
--
-- One asker list per binding: besides the workspace owner, only the users
-- listed here may send messages through a bound IM conversation. The rows
-- follow the binding: unbinding a conversation removes its asker list.
--
-- `tasks.asked_by` stores the AskerAttribution JSON for a turn a non-owner
-- asked for through a connector; NULL for every other task.
--
-- Never edit this file once applied.  sqlx records its checksum.

CREATE TABLE integration_askers (
    integration_id TEXT NOT NULL,
    external_id    TEXT NOT NULL,
    user_id        TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    added_at       TEXT NOT NULL,
    PRIMARY KEY (integration_id, external_id, user_id),
    FOREIGN KEY (integration_id, external_id)
        REFERENCES integration_channels(integration_id, external_id) ON DELETE CASCADE
);

CREATE INDEX idx_integration_askers_user ON integration_askers(user_id);

ALTER TABLE tasks ADD COLUMN asked_by TEXT;
