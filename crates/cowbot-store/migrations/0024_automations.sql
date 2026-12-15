-- Scheduled and connector-event automations (ADR-0090).
--
-- An automation is workspace data: a prompt, a trigger, an optional precheck,
-- and the permission mode its runs carry. Every attempt writes one row in
-- `automation_runs`, including the skips (precheck, budget, missed grace), so
-- the run history tells the whole story.
--
-- Never edit this file once applied.  sqlx records its checksum.

CREATE TABLE automations (
    id                        TEXT PRIMARY KEY NOT NULL,
    workspace_id              TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    name                      TEXT NOT NULL,
    prompt                    TEXT NOT NULL,
    -- The agent that runs the automation; no FK because an agent row under
    -- another workspace must never be referenced, which the service checks.
    assignee                  TEXT NOT NULL,
    channel_id                TEXT REFERENCES channels(id) ON DELETE SET NULL,
    -- ask | accept_edits | safe_auto | plan_only | trusted
    approval_level            TEXT NOT NULL,
    -- Schedule as a canonical cron or bounded RRULE plus its IANA timezone.
    -- Both NULL for an event-only automation.
    schedule_expression       TEXT,
    schedule_timezone         TEXT,
    -- Connector event trigger; both NULL when the automation is schedule-only.
    -- event_kind: message | mention; event_platform: an IntegrationKind name.
    event_kind                TEXT,
    event_platform            TEXT,
    -- Precheck shell command and its timeout, both NULL when there is none.
    precheck_command          TEXT,
    precheck_timeout_seconds  INTEGER,
    enabled                   INTEGER NOT NULL DEFAULT 1,
    missed_run_grace_minutes  INTEGER NOT NULL DEFAULT 30,
    -- The account the runs are requested on behalf of (AssignmentRequester).
    created_by                TEXT NOT NULL,
    last_run_at               TEXT,
    next_run_at               TEXT,
    created_at                TEXT NOT NULL,
    updated_at                TEXT NOT NULL
);

CREATE INDEX idx_automations_workspace ON automations(workspace_id);
CREATE INDEX idx_automations_due ON automations(enabled, next_run_at);

CREATE TABLE automation_runs (
    id                 TEXT PRIMARY KEY NOT NULL,
    automation_id      TEXT NOT NULL REFERENCES automations(id) ON DELETE CASCADE,
    -- scheduled | event | manual
    trigger            TEXT NOT NULL,
    -- running | ran | failed | skipped_precheck | skipped_budget | skipped_missed
    outcome            TEXT NOT NULL,
    scheduled_for      TEXT NOT NULL,
    task_id            TEXT,
    detail             TEXT,
    precheck_exit_code INTEGER,
    precheck_output    TEXT,
    started_at         TEXT NOT NULL,
    finished_at        TEXT
);

CREATE INDEX idx_automation_runs_automation
    ON automation_runs(automation_id, scheduled_for DESC);
