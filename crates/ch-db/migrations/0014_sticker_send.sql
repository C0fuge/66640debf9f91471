-- Local admission/delivery evidence, never a native replay grant.
CREATE TABLE sticker_send (
 id TEXT PRIMARY KEY NOT NULL CHECK(length(id)=32 AND id NOT GLOB '*[^0-9a-f]*'),
 account_id TEXT NOT NULL REFERENCES account(account_id) ON DELETE CASCADE CHECK(length(CAST(account_id AS BLOB)) BETWEEN 1 AND 256),
 request_key TEXT NOT NULL CHECK(length(request_key) BETWEEN 1 AND 64 AND request_key NOT GLOB '*[^a-zA-Z0-9_-]*'),
 proof_hash BLOB NOT NULL CHECK(length(proof_hash)=32),
 intent_hash BLOB NOT NULL CHECK(length(intent_hash)=32),
 plugin_id TEXT NOT NULL CHECK(length(CAST(plugin_id AS BLOB)) BETWEEN 1 AND 256),
 account_created_at INTEGER NOT NULL,
 target_json TEXT NOT NULL CHECK(length(CAST(target_json AS BLOB)) BETWEEN 1 AND 4096 AND json_valid(target_json) AND json_type(target_json)='object'),
 phase TEXT NOT NULL CHECK(phase IN ('queued','sending','sent','refused','unknown')),
 message_id TEXT CHECK(message_id IS NULL OR (length(message_id) BETWEEN 1 AND 10 AND message_id NOT GLOB '*[^0-9]*' AND substr(message_id,1,1) BETWEEN '1' AND '9' AND CAST(message_id AS INTEGER) BETWEEN 1 AND 2147483647)),
 error_code TEXT CHECK(error_code IS NULL OR error_code IN ('conflict','unavailable','unsupported','invalidResult','outcomeUnknown')),
 created_at INTEGER NOT NULL,
 updated_at INTEGER NOT NULL,
 UNIQUE(account_id,request_key),
 CHECK((phase='sent' AND message_id IS NOT NULL AND length(message_id) BETWEEN 1 AND 256 AND error_code IS NULL)
 OR (phase IN ('queued','sending') AND message_id IS NULL AND error_code IS NULL)
 OR (phase='refused' AND message_id IS NULL AND error_code IS NOT NULL AND error_code!='outcomeUnknown')
 OR (phase='unknown' AND message_id IS NULL AND error_code IS NOT NULL AND error_code='outcomeUnknown'))
) STRICT;
CREATE TRIGGER sticker_send_identity BEFORE UPDATE OF id,account_id,request_key,proof_hash,intent_hash,plugin_id,account_created_at,target_json,created_at ON sticker_send
BEGIN SELECT RAISE(ABORT,'Sticker admission identity is immutable'); END;
CREATE TRIGGER sticker_send_preserve BEFORE DELETE ON sticker_send
WHEN EXISTS(SELECT 1 FROM account WHERE account_id=OLD.account_id)
BEGIN SELECT RAISE(ABORT,'Sticker admission evidence cannot be forgotten'); END;
CREATE TRIGGER sticker_send_phase BEFORE UPDATE OF phase ON sticker_send
WHEN OLD.phase IN ('sent','refused','unknown')
 OR NOT ((OLD.phase='queued' AND NEW.phase IN ('sending','refused','unknown'))
      OR (OLD.phase='sending' AND NEW.phase IN ('sent','refused','unknown')))
BEGIN SELECT RAISE(ABORT,'Sticker evidence has no replay transition'); END;
