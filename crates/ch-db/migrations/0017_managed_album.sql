-- A committed attempt burns all of its original stage IDs together. Recovery
-- can read this evidence but cannot mint a native dispatch for an old attempt.
CREATE TABLE IF NOT EXISTS managed_album_attempt (
    id TEXT PRIMARY KEY NOT NULL CHECK(length(id)=32 AND id NOT GLOB '*[^0-9a-f]*'),
    account_id TEXT NOT NULL REFERENCES account(account_id) ON DELETE CASCADE,
    message_id TEXT CHECK(message_id IS NULL OR length(message_id) BETWEEN 1 AND 256)
) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS managed_album_member (
    stage_id TEXT PRIMARY KEY NOT NULL CHECK(length(stage_id)=32 AND stage_id NOT GLOB '*[^0-9a-f]*'),
    attempt_id TEXT NOT NULL REFERENCES managed_album_attempt(id) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS ix_managed_album_member_attempt ON managed_album_member(attempt_id);
