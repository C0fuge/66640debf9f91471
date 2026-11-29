-- Logical delivery history only: no reader, absence, replay or quota authority.
CREATE TABLE IF NOT EXISTS managed_sent_receipt (
 client_id TEXT PRIMARY KEY NOT NULL CHECK(length(client_id)=32 AND client_id NOT GLOB '*[^0-9a-f]*'),
 outbox_id INTEGER NOT NULL UNIQUE CHECK(outbox_id>0),
 source_id INTEGER NOT NULL UNIQUE CHECK(source_id>0),
 stage_id TEXT NOT NULL UNIQUE CHECK(length(stage_id)=32 AND stage_id NOT GLOB '*[^0-9a-f]*'),
 birth_nonce TEXT NOT NULL UNIQUE CHECK(length(birth_nonce)=32 AND birth_nonce NOT GLOB '*[^0-9a-f]*'),
 dispatch_id INTEGER NOT NULL UNIQUE CHECK(dispatch_id>0),
 dispatch_nonce TEXT NOT NULL UNIQUE CHECK(length(dispatch_nonce)=32 AND dispatch_nonce NOT GLOB '*[^0-9a-f]*'),
 producer_nonce TEXT NOT NULL CHECK(length(producer_nonce)=32 AND producer_nonce NOT GLOB '*[^0-9a-f]*'),
 account_id TEXT NOT NULL REFERENCES account(account_id) ON DELETE CASCADE CHECK(length(CAST(account_id AS BLOB)) BETWEEN 1 AND 256),
 plugin_id TEXT NOT NULL CHECK(length(CAST(plugin_id AS BLOB)) BETWEEN 1 AND 256),
 account_created_at INTEGER NOT NULL CHECK(account_created_at>=0),
 chat_id TEXT NOT NULL CHECK(length(CAST(chat_id AS BLOB)) BETWEEN 1 AND 4096),
 topic_id TEXT CHECK(topic_id IS NULL OR length(CAST(topic_id AS BLOB)) BETWEEN 1 AND 4096),
 path TEXT NOT NULL UNIQUE CHECK(length(CAST(path AS BLOB)) BETWEEN 1 AND 4096),
 fingerprint_json TEXT NOT NULL CHECK(length(CAST(fingerprint_json AS BLOB)) BETWEEN 1 AND 65536 AND json_valid(fingerprint_json) AND json_type(fingerprint_json)='object'),
 params_json TEXT NOT NULL CHECK(length(CAST(params_json AS BLOB)) BETWEEN 1 AND 65536 AND json_valid(params_json) AND json_type(params_json)='object'),
 result_ids_json TEXT NOT NULL CHECK(length(CAST(result_ids_json AS BLOB)) BETWEEN 1 AND 65536 AND json_valid(result_ids_json) AND json_type(result_ids_json)='array' AND json_array_length(result_ids_json)=1),
 response_digest TEXT NOT NULL CHECK(length(response_digest)=64 AND response_digest NOT GLOB '*[^0-9a-f]*'),
 version INTEGER NOT NULL DEFAULT 1 CHECK(version=1),
 item_json TEXT NOT NULL CHECK(length(CAST(item_json AS BLOB)) BETWEEN 1 AND 131072 AND json_valid(item_json) AND json_type(item_json)='object'),
 created_at INTEGER NOT NULL CHECK(created_at>=0),
 settled_at INTEGER NOT NULL CHECK(settled_at>=created_at)
) STRICT;
CREATE INDEX IF NOT EXISTS ix_managed_sent_owner ON managed_sent_receipt(account_id,account_created_at,client_id);
CREATE TRIGGER IF NOT EXISTS managed_sent_lineage BEFORE INSERT ON managed_sent_receipt
BEGIN
 SELECT CASE WHEN NOT EXISTS(SELECT 1 FROM managed_source s
 JOIN managed_stage_publication b ON b.source_id=s.id
 JOIN managed_dispatch d ON d.source_id=s.id
 JOIN managed_producer p ON p.id=d.producer_id
 JOIN managed_outbox_dispatch c ON c.dispatch_id=d.id
 JOIN outbox o ON o.id=c.outbox_id
 JOIN account a ON a.account_id=s.account_id
 WHERE s.id=NEW.source_id AND s.stage_id=NEW.stage_id AND s.client_id=NEW.client_id
 AND s.account_id=NEW.account_id AND s.plugin_id=NEW.plugin_id AND s.account_created_at=NEW.account_created_at
 AND s.chat_id=NEW.chat_id AND s.topic_id IS NEW.topic_id AND s.path=NEW.path
 AND s.fingerprint_json=NEW.fingerprint_json AND s.intent_json=NEW.params_json AND s.state='retained'
 AND b.nonce=NEW.birth_nonce AND b.stage_id=s.stage_id AND b.client_id=s.client_id
 AND b.account_id=s.account_id AND b.plugin_id=s.plugin_id AND b.account_created_at=s.account_created_at AND b.path=s.path
 AND d.id=NEW.dispatch_id AND d.nonce=NEW.dispatch_nonce AND d.outbox_id=NEW.outbox_id
 AND d.client_id=s.client_id AND d.method='messages.send_file' AND d.params_json=s.intent_json
 AND d.source_fingerprint=s.fingerprint_json AND d.result_ids_json=NEW.result_ids_json
 AND d.response_digest=NEW.response_digest AND d.state IN ('positive','unknown') AND p.nonce=NEW.producer_nonce
 AND o.id=NEW.outbox_id AND o.client_id=s.client_id AND o.account_id=s.account_id
 AND o.chat_id=s.chat_id AND o.topic_id IS s.topic_id AND o.kind='send_file' AND o.method=d.method
 AND o.params_json=s.intent_json AND o.state='sent' AND o.result_message_ids=NEW.result_ids_json
 AND o.created_at=NEW.created_at AND o.updated_at=NEW.settled_at
 AND a.plugin_id=s.plugin_id AND a.created_at=s.account_created_at)
 THEN RAISE(ABORT,'Sent history requires exact current native delivery lineage') END;
END;
CREATE TRIGGER IF NOT EXISTS managed_sent_immutable BEFORE UPDATE ON managed_sent_receipt
BEGIN SELECT RAISE(ABORT,'Sent history is immutable'); END;
CREATE TRIGGER IF NOT EXISTS managed_sent_preserve BEFORE DELETE ON managed_sent_receipt
WHEN EXISTS(SELECT 1 FROM account WHERE account_id=OLD.account_id)
BEGIN SELECT RAISE(ABORT,'Sent history cannot be forgotten'); END;
CREATE TRIGGER IF NOT EXISTS managed_sent_excludes_source BEFORE INSERT ON managed_source
WHEN EXISTS(SELECT 1 FROM managed_sent_receipt WHERE stage_id=NEW.stage_id OR client_id=NEW.client_id OR path=NEW.path OR source_id=NEW.id)
BEGIN SELECT RAISE(ABORT,'Sent history excludes Source reuse'); END;
CREATE TRIGGER IF NOT EXISTS managed_sent_excludes_birth BEFORE INSERT ON managed_stage_publication
WHEN EXISTS(SELECT 1 FROM managed_sent_receipt WHERE stage_id=NEW.stage_id OR client_id=NEW.client_id OR path=NEW.path OR birth_nonce=NEW.nonce)
BEGIN SELECT RAISE(ABORT,'Sent history excludes publication reuse'); END;
CREATE TRIGGER IF NOT EXISTS managed_sent_excludes_outbox AFTER INSERT ON outbox
WHEN EXISTS(SELECT 1 FROM managed_sent_receipt WHERE client_id=NEW.client_id OR outbox_id=NEW.id)
BEGIN SELECT RAISE(ABORT,'Sent history excludes outbox reuse'); END;
CREATE TRIGGER IF NOT EXISTS managed_sent_outbox_identity BEFORE UPDATE OF client_id,account_id,chat_id,topic_id,kind,method,params_json,id ON outbox
WHEN EXISTS(SELECT 1 FROM managed_sent_receipt WHERE client_id=OLD.client_id OR outbox_id=OLD.id OR client_id=NEW.client_id OR outbox_id=NEW.id)
 AND (OLD.client_id IS NOT NEW.client_id OR OLD.account_id IS NOT NEW.account_id OR OLD.chat_id IS NOT NEW.chat_id
 OR OLD.topic_id IS NOT NEW.topic_id OR OLD.kind IS NOT NEW.kind OR OLD.method IS NOT NEW.method
 OR OLD.params_json IS NOT NEW.params_json OR OLD.id IS NOT NEW.id)
BEGIN SELECT RAISE(ABORT,'Sent history excludes outbox identity replacement'); END;
