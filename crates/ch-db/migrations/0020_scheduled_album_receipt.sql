-- One original scheduled album admission and its ordered remote receipt.
-- This is durable evidence only. Physical disposal still requires the live Ready verifier.
CREATE TABLE IF NOT EXISTS managed_scheduled_album (
    attempt_id TEXT PRIMARY KEY NOT NULL REFERENCES managed_album_attempt(id) ON DELETE CASCADE,
    account_created_at INTEGER NOT NULL CHECK(account_created_at>=0),
    chat_id TEXT NOT NULL CHECK(length(CAST(chat_id AS BLOB)) BETWEEN 1 AND 4096),
    topic_id TEXT CHECK(topic_id IS NULL OR length(CAST(topic_id AS BLOB)) BETWEEN 1 AND 4096),
    reply_id TEXT CHECK(reply_id IS NULL OR length(CAST(reply_id AS BLOB)) BETWEEN 1 AND 4096),
    schedule_at INTEGER NOT NULL CHECK(schedule_at BETWEEN 60000 AND 2147483647000
        AND schedule_at%1000=0 AND schedule_at!=2147483646000),
    stage_ids_json TEXT NOT NULL CHECK(length(stage_ids_json)<=400 AND json_valid(stage_ids_json)
        AND json_type(stage_ids_json)='array' AND json_array_length(stage_ids_json) BETWEEN 2 AND 10),
    result_ids_json TEXT CHECK(result_ids_json IS NULL OR (length(result_ids_json)<=132 AND json_valid(result_ids_json)
        AND json_type(result_ids_json)='array' AND json_array_length(result_ids_json)=json_array_length(stage_ids_json))),
    grouped_id TEXT CHECK(grouped_id IS NULL OR (length(grouped_id) BETWEEN 1 AND 20
        AND CAST(grouped_id AS INTEGER)!=0 AND CAST(CAST(grouped_id AS INTEGER) AS TEXT)=grouped_id)),
    CHECK((result_ids_json IS NULL)=(grouped_id IS NULL))
) STRICT, WITHOUT ROWID;

CREATE TRIGGER IF NOT EXISTS managed_scheduled_album_admit BEFORE INSERT ON managed_scheduled_album
BEGIN
    SELECT CASE WHEN NEW.result_ids_json IS NOT NULL OR NOT EXISTS(
        SELECT 1 FROM managed_album_attempt album JOIN account a ON a.account_id=album.account_id
        WHERE album.id=NEW.attempt_id AND album.message_id IS NULL AND a.plugin_id='telegram'
            AND a.created_at=NEW.account_created_at)
        OR json_array_length(NEW.stage_ids_json)!=(SELECT count(*) FROM managed_album_member WHERE attempt_id=NEW.attempt_id)
        OR json_array_length(NEW.stage_ids_json)!=(SELECT count(DISTINCT value) FROM json_each(NEW.stage_ids_json))
        OR EXISTS(SELECT 1 FROM json_each(NEW.stage_ids_json) stage WHERE stage.type!='text' OR NOT EXISTS(
            SELECT 1 FROM managed_album_member WHERE attempt_id=NEW.attempt_id AND stage_id=stage.value))
    THEN RAISE(ABORT,'scheduled album requires its original admitted stages') END;
END;

CREATE TRIGGER IF NOT EXISTS managed_scheduled_album_identity BEFORE UPDATE OF
    attempt_id,account_created_at,chat_id,topic_id,reply_id,schedule_at,stage_ids_json ON managed_scheduled_album
BEGIN SELECT RAISE(ABORT,'scheduled album identity is immutable'); END;

CREATE TRIGGER IF NOT EXISTS managed_scheduled_album_confirm BEFORE UPDATE OF result_ids_json,grouped_id ON managed_scheduled_album
BEGIN
    SELECT CASE WHEN OLD.result_ids_json IS NOT NULL OR NEW.result_ids_json IS NULL
        OR json_array_length(NEW.result_ids_json)!=(SELECT count(DISTINCT value) FROM json_each(NEW.result_ids_json))
        OR EXISTS(SELECT 1 FROM json_each(NEW.result_ids_json) result WHERE result.type!='text'
            OR CAST(result.value AS INTEGER) NOT BETWEEN 1 AND 2147483647
            OR CAST(CAST(result.value AS INTEGER) AS TEXT)!=result.value)
    THEN RAISE(ABORT,'scheduled album requires a fresh ordered receipt') END;
END;

CREATE TRIGGER IF NOT EXISTS managed_scheduled_album_terminal BEFORE UPDATE OF message_id ON managed_album_attempt
WHEN EXISTS(SELECT 1 FROM managed_scheduled_album WHERE attempt_id=OLD.id)
BEGIN
    SELECT CASE WHEN OLD.message_id IS NOT NULL OR NEW.message_id IS NULL OR NOT EXISTS(
        SELECT 1 FROM managed_scheduled_album receipt WHERE receipt.attempt_id=OLD.id
            AND json_extract(receipt.result_ids_json,'$[0]')=NEW.message_id)
    THEN RAISE(ABORT,'scheduled album disposal requires its receipt') END;
END;

CREATE TRIGGER IF NOT EXISTS managed_scheduled_album_preserve BEFORE DELETE ON managed_scheduled_album
WHEN EXISTS(SELECT 1 FROM managed_album_attempt album JOIN account a ON a.account_id=album.account_id WHERE album.id=OLD.attempt_id)
BEGIN SELECT RAISE(ABORT,'scheduled album evidence cannot be forgotten'); END;

CREATE TRIGGER IF NOT EXISTS managed_scheduled_album_preserve_attempt BEFORE DELETE ON managed_album_attempt
WHEN EXISTS(SELECT 1 FROM managed_scheduled_album WHERE attempt_id=OLD.id)
    AND EXISTS(SELECT 1 FROM account WHERE account_id=OLD.account_id)
BEGIN SELECT RAISE(ABORT,'scheduled album evidence cannot be forgotten'); END;

CREATE TRIGGER IF NOT EXISTS managed_scheduled_album_attempt_identity BEFORE UPDATE OF id,account_id ON managed_album_attempt
WHEN EXISTS(SELECT 1 FROM managed_scheduled_album WHERE attempt_id=OLD.id)
BEGIN SELECT RAISE(ABORT,'scheduled album attempt identity is immutable'); END;

CREATE TRIGGER IF NOT EXISTS managed_scheduled_album_member_insert BEFORE INSERT ON managed_album_member
WHEN EXISTS(SELECT 1 FROM managed_scheduled_album WHERE attempt_id=NEW.attempt_id)
BEGIN SELECT RAISE(ABORT,'scheduled album members are immutable'); END;

CREATE TRIGGER IF NOT EXISTS managed_scheduled_album_member_update BEFORE UPDATE ON managed_album_member
WHEN EXISTS(SELECT 1 FROM managed_scheduled_album WHERE attempt_id IN (OLD.attempt_id,NEW.attempt_id))
BEGIN SELECT RAISE(ABORT,'scheduled album members are immutable'); END;

CREATE TRIGGER IF NOT EXISTS managed_scheduled_album_member_delete BEFORE DELETE ON managed_album_member
WHEN EXISTS(SELECT 1 FROM managed_scheduled_album receipt
    JOIN managed_album_attempt album ON album.id=receipt.attempt_id
    JOIN account a ON a.account_id=album.account_id WHERE receipt.attempt_id=OLD.attempt_id)
BEGIN SELECT RAISE(ABORT,'scheduled album members are immutable'); END;
