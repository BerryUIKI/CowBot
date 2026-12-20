-- Worktree environment preparation (ADR-0092).
--
-- A worktree record carries its free-text status comment and the setup and
-- archive script outcomes. A conversation can opt into running its turns in
-- worktrees of a registered project; project ids stay device-local references.
--
-- Never edit this file once applied: sqlx records its checksum.

ALTER TABLE task_worktrees ADD COLUMN status_comment TEXT;
ALTER TABLE task_worktrees ADD COLUMN setup_script TEXT;
ALTER TABLE task_worktrees ADD COLUMN archive_script TEXT;

ALTER TABLE conversation_settings ADD COLUMN worktree_enabled INTEGER NOT NULL DEFAULT 0;
ALTER TABLE conversation_settings ADD COLUMN worktree_project_id TEXT;
ALTER TABLE conversation_settings ADD COLUMN worktree_task_id TEXT;
