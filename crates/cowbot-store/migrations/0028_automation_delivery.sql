-- Automation delivery status (issue #375).
--
-- `automation_runs.delivery_error` records a failed post-run channel delivery
-- while keeping `outcome` as the execution result. A retry can then post the
-- stored task output again without re-running the agent.
--
-- Never edit this file once applied: sqlx records its checksum.

ALTER TABLE automation_runs ADD COLUMN delivery_error TEXT;
