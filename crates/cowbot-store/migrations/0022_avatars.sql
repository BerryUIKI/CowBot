-- Avatars for users and agents (ADR-0068).
--
-- Both columns hold either an empty string (no avatar) or a `data:` URL of a
-- square JPEG the desktop scaled before sending. Storing the image in the row
-- rather than in an upload directory keeps every path that already moves a row
-- working unchanged: the server's JSON, a .cowpkg, and a local database.
--
-- Empty rather than NULL, so a reader never has to distinguish "column absent"
-- from "person chose none"; the migration backfills every existing row.

ALTER TABLE users
    ADD COLUMN avatar TEXT NOT NULL DEFAULT '';

ALTER TABLE agent_profiles
    ADD COLUMN avatar TEXT NOT NULL DEFAULT '';
