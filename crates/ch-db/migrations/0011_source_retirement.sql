-- Source cleanup descriptions and negative handoff only. No runtime FD,
-- native reader, unlink, replay or resource-release authority is enabled.
CREATE TABLE IF NOT EXISTS managed_source_retirement (
 source_id INTEGER PRIMARY KEY NOT NULL REFERENCES managed_source(id) ON DELETE NO ACTION DEFERRABLE INITIALLY DEFERRED CHECK(source_id>0),
 stage_id TEXT NOT NULL UNIQUE CHECK(length(stage_id)=32 AND stage_id NOT GLOB '*[^0-9a-f]*'),
 nonce TEXT NOT NULL UNIQUE CHECK(length(nonce)=32 AND nonce NOT GLOB '*[^0-9a-f]*'),
 birth_nonce TEXT NOT NULL CHECK(length(birth_nonce)=32 AND birth_nonce NOT GLOB '*[^0-9a-f]*'),
 client_id TEXT NOT NULL UNIQUE CHECK(length(client_id)=32 AND client_id NOT GLOB '*[^0-9a-f]*'),
 dispatch_id INTEGER NOT NULL CHECK(dispatch_id>0),
 dispatch_nonce TEXT NOT NULL CHECK(length(dispatch_nonce)=32 AND dispatch_nonce NOT GLOB '*[^0-9a-f]*'),
 producer_nonce TEXT NOT NULL CHECK(length(producer_nonce)=32 AND producer_nonce NOT GLOB '*[^0-9a-f]*'),
 account_id TEXT NOT NULL REFERENCES account(account_id) ON DELETE CASCADE CHECK(length(CAST(account_id AS BLOB)) BETWEEN 1 AND 256),
 plugin_id TEXT NOT NULL CHECK(length(CAST(plugin_id AS BLOB)) BETWEEN 1 AND 256),
 account_created_at INTEGER NOT NULL CHECK(account_created_at>=0),
 chat_id TEXT NOT NULL CHECK(length(CAST(chat_id AS BLOB)) BETWEEN 1 AND 4096),
 topic_id TEXT CHECK(topic_id IS NULL OR length(CAST(topic_id AS BLOB)) BETWEEN 1 AND 4096),
 path TEXT NOT NULL UNIQUE CHECK(length(CAST(path AS BLOB)) BETWEEN 1 AND 4096),
 version INTEGER NOT NULL DEFAULT 1 CHECK(version=1),
 fingerprint_json TEXT NOT NULL CHECK(length(CAST(fingerprint_json AS BLOB)) BETWEEN 1 AND 65536 AND json_valid(fingerprint_json) AND json_type(fingerprint_json)='object'),
 canonical_evidence_json TEXT NOT NULL CHECK(length(CAST(canonical_evidence_json AS BLOB)) BETWEEN 1 AND 1048576 AND json_valid(canonical_evidence_json) AND json_type(canonical_evidence_json)='object'),
 response_digest TEXT NOT NULL CHECK(length(response_digest)=64 AND response_digest NOT GLOB '*[^0-9a-f]*'),
 created_at INTEGER NOT NULL CHECK(created_at>=0),
 updated_at INTEGER NOT NULL CHECK(updated_at>=created_at),
 phase TEXT NOT NULL DEFAULT 'intent' CHECK(phase IN ('intent','marked','bytes_absent','stage_absent'))
) STRICT;
CREATE INDEX IF NOT EXISTS ix_managed_source_retirement_owner ON managed_source_retirement(account_id,account_created_at,stage_id);
CREATE TABLE IF NOT EXISTS managed_source_retained (
 source_id INTEGER PRIMARY KEY NOT NULL REFERENCES managed_source(id) ON DELETE NO ACTION DEFERRABLE INITIALLY DEFERRED CHECK(source_id>0),
 stage_id TEXT NOT NULL UNIQUE CHECK(length(stage_id)=32 AND stage_id NOT GLOB '*[^0-9a-f]*'),
 nonce TEXT NOT NULL UNIQUE CHECK(length(nonce)=32 AND nonce NOT GLOB '*[^0-9a-f]*'),
 birth_nonce TEXT NOT NULL CHECK(length(birth_nonce)=32 AND birth_nonce NOT GLOB '*[^0-9a-f]*'),
 client_id TEXT NOT NULL UNIQUE CHECK(length(client_id)=32 AND client_id NOT GLOB '*[^0-9a-f]*'),
 dispatch_id INTEGER NOT NULL CHECK(dispatch_id>0),
 dispatch_nonce TEXT NOT NULL CHECK(length(dispatch_nonce)=32 AND dispatch_nonce NOT GLOB '*[^0-9a-f]*'),
 producer_nonce TEXT NOT NULL CHECK(length(producer_nonce)=32 AND producer_nonce NOT GLOB '*[^0-9a-f]*'),
 account_id TEXT NOT NULL REFERENCES account(account_id) ON DELETE CASCADE CHECK(length(CAST(account_id AS BLOB)) BETWEEN 1 AND 256),
 plugin_id TEXT NOT NULL CHECK(length(CAST(plugin_id AS BLOB)) BETWEEN 1 AND 256),
 account_created_at INTEGER NOT NULL CHECK(account_created_at>=0),
 chat_id TEXT NOT NULL CHECK(length(CAST(chat_id AS BLOB)) BETWEEN 1 AND 4096),
 topic_id TEXT CHECK(topic_id IS NULL OR length(CAST(topic_id AS BLOB)) BETWEEN 1 AND 4096),
 path TEXT NOT NULL UNIQUE CHECK(length(CAST(path AS BLOB)) BETWEEN 1 AND 4096),
 version INTEGER NOT NULL DEFAULT 1 CHECK(version=1),
 fingerprint_json TEXT NOT NULL CHECK(length(CAST(fingerprint_json AS BLOB)) BETWEEN 1 AND 65536 AND json_valid(fingerprint_json) AND json_type(fingerprint_json)='object'),
 canonical_evidence_json TEXT NOT NULL CHECK(length(CAST(canonical_evidence_json AS BLOB)) BETWEEN 1 AND 1048576 AND json_valid(canonical_evidence_json) AND json_type(canonical_evidence_json)='object'),
 response_digest TEXT NOT NULL CHECK(length(response_digest)=64 AND response_digest NOT GLOB '*[^0-9a-f]*'),
 created_at INTEGER NOT NULL CHECK(created_at>=0),
 updated_at INTEGER NOT NULL CHECK(updated_at>=created_at),
 last_phase TEXT NOT NULL CHECK(last_phase IN ('intent','marked','bytes_absent','stage_absent')),
 retained_at INTEGER NOT NULL CHECK(retained_at>=created_at AND retained_at>=updated_at)
) STRICT;
CREATE INDEX IF NOT EXISTS ix_managed_source_retained_owner ON managed_source_retained(account_id,account_created_at,stage_id);
CREATE TRIGGER IF NOT EXISTS managed_source_retirement_lineage BEFORE INSERT ON managed_source_retirement
BEGIN
 SELECT CASE WHEN NEW.phase!='intent' THEN RAISE(ABORT,'Source retirement starts at intent') END;
 SELECT CASE WHEN NOT EXISTS(SELECT 1 FROM managed_source s
 JOIN managed_stage_publication b ON b.source_id=s.id
 JOIN managed_dispatch d ON d.id=s.settled_dispatch_id AND d.source_id=s.id
 JOIN managed_producer p ON p.id=d.producer_id
 JOIN managed_sent_receipt h ON h.source_id=s.id
 JOIN account a ON a.account_id=s.account_id
 WHERE s.id=NEW.source_id AND s.stage_id=NEW.stage_id AND s.client_id=NEW.client_id
 AND s.account_id=NEW.account_id AND s.plugin_id=NEW.plugin_id AND s.account_created_at=NEW.account_created_at
 AND s.chat_id=NEW.chat_id AND s.topic_id IS NEW.topic_id AND s.path=NEW.path
 AND s.fingerprint_json=NEW.fingerprint_json AND s.state='retained'
 AND b.nonce=NEW.birth_nonce AND b.stage_id=s.stage_id AND b.client_id=s.client_id
 AND b.account_id=s.account_id AND b.plugin_id=s.plugin_id AND b.account_created_at=s.account_created_at AND b.path=s.path
 AND d.id=NEW.dispatch_id AND d.nonce=NEW.dispatch_nonce AND d.state='positive' AND d.source_release='on_success'
 AND d.client_id=s.client_id AND d.params_json=s.intent_json AND d.source_fingerprint=s.fingerprint_json
 AND d.response_digest=NEW.response_digest AND p.nonce=NEW.producer_nonce
 AND h.client_id=s.client_id AND h.stage_id=s.stage_id AND h.birth_nonce=b.nonce
 AND h.dispatch_id=d.id AND h.dispatch_nonce=d.nonce AND h.producer_nonce=p.nonce
 AND h.outbox_id=d.outbox_id AND h.params_json=d.params_json AND h.fingerprint_json=s.fingerprint_json
 AND h.result_ids_json=d.result_ids_json AND h.response_digest=d.response_digest
 AND h.account_id=s.account_id AND h.plugin_id=s.plugin_id AND h.account_created_at=s.account_created_at
 AND h.chat_id=s.chat_id AND h.topic_id IS s.topic_id AND h.path=s.path
 AND a.plugin_id=s.plugin_id AND a.created_at=s.account_created_at)
 THEN RAISE(ABORT,'Source retirement requires exact native Sent lineage') END;
 SELECT CASE WHEN EXISTS(SELECT 1 FROM managed_retirement WHERE source_id=NEW.source_id)
 OR EXISTS(SELECT 1 FROM managed_source_retained WHERE source_id=NEW.source_id OR stage_id=NEW.stage_id OR client_id=NEW.client_id OR path=NEW.path)
 OR EXISTS(SELECT 1 FROM managed_ready_retirement WHERE stage_id=NEW.stage_id OR client_id=NEW.client_id OR path=NEW.path)
 OR EXISTS(SELECT 1 FROM managed_ready_retained WHERE stage_id=NEW.stage_id OR client_id=NEW.client_id OR path=NEW.path)
 OR EXISTS(SELECT 1 FROM managed_ready_receipt WHERE stage_id=NEW.stage_id OR client_id=NEW.client_id OR path=NEW.path)
 THEN RAISE(ABORT,'Source retirement conflicts with existing uncertainty') END;
END;
CREATE TRIGGER IF NOT EXISTS managed_source_retirement_immutable BEFORE UPDATE OF source_id,stage_id,nonce,birth_nonce,client_id,dispatch_id,dispatch_nonce,producer_nonce,account_id,plugin_id,account_created_at,chat_id,topic_id,path,version,fingerprint_json,canonical_evidence_json,response_digest,created_at ON managed_source_retirement
BEGIN SELECT RAISE(ABORT,'Source retirement identity is immutable'); END;
CREATE TRIGGER IF NOT EXISTS managed_source_retirement_phase BEFORE UPDATE OF phase ON managed_source_retirement
WHEN NEW.phase!=OLD.phase
BEGIN
 SELECT CASE WHEN NOT ((OLD.phase='intent' AND NEW.phase='marked') OR (OLD.phase='marked' AND NEW.phase='bytes_absent')
 OR (OLD.phase='bytes_absent' AND NEW.phase='stage_absent')) THEN RAISE(ABORT,'Source retirement phase is not the next step') END;
END;
CREATE TRIGGER IF NOT EXISTS managed_source_retained_lineage BEFORE INSERT ON managed_source_retained
BEGIN
 SELECT CASE WHEN NOT EXISTS(SELECT 1 FROM managed_source_retirement j
 JOIN managed_source s ON s.id=j.source_id JOIN managed_stage_publication b ON b.source_id=s.id
 JOIN account a ON a.account_id=s.account_id
 WHERE NEW.source_id IS j.source_id AND NEW.stage_id IS j.stage_id AND NEW.nonce IS j.nonce AND NEW.birth_nonce IS j.birth_nonce AND NEW.client_id IS j.client_id AND NEW.dispatch_id IS j.dispatch_id AND NEW.dispatch_nonce IS j.dispatch_nonce AND NEW.producer_nonce IS j.producer_nonce AND NEW.account_id IS j.account_id AND NEW.plugin_id IS j.plugin_id AND NEW.account_created_at IS j.account_created_at AND NEW.chat_id IS j.chat_id AND NEW.topic_id IS j.topic_id AND NEW.path IS j.path AND NEW.version IS j.version AND NEW.fingerprint_json IS j.fingerprint_json AND NEW.canonical_evidence_json IS j.canonical_evidence_json AND NEW.response_digest IS j.response_digest AND NEW.created_at IS j.created_at AND NEW.last_phase=j.phase AND NEW.updated_at=j.updated_at
 AND b.nonce=j.birth_nonce AND b.stage_id=j.stage_id AND b.client_id=j.client_id
 AND s.stage_id=j.stage_id AND s.client_id=j.client_id AND s.path=j.path AND s.fingerprint_json=j.fingerprint_json
 AND s.account_id=j.account_id AND s.plugin_id=j.plugin_id AND s.account_created_at=j.account_created_at
 AND a.plugin_id=j.plugin_id AND a.created_at=j.account_created_at)
 THEN RAISE(ABORT,'retained Source requires exact current journal and birth') END;
END;
CREATE TRIGGER IF NOT EXISTS managed_source_retained_immutable BEFORE UPDATE ON managed_source_retained
BEGIN SELECT RAISE(ABORT,'retained Source uncertainty is immutable'); END;
CREATE TRIGGER IF NOT EXISTS managed_source_retained_preserve BEFORE DELETE ON managed_source_retained
WHEN EXISTS(SELECT 1 FROM account WHERE account_id=OLD.account_id)
BEGIN SELECT RAISE(ABORT,'retained Source uncertainty cannot be forgotten'); END;
CREATE TRIGGER IF NOT EXISTS managed_source_retirement_preserve BEFORE DELETE ON managed_source_retirement
WHEN EXISTS(SELECT 1 FROM account WHERE account_id=OLD.account_id) AND OLD.phase!='stage_absent'
 AND NOT EXISTS(SELECT 1 FROM managed_source_retained h WHERE h.source_id IS OLD.source_id AND h.stage_id IS OLD.stage_id AND h.nonce IS OLD.nonce AND h.birth_nonce IS OLD.birth_nonce AND h.client_id IS OLD.client_id AND h.dispatch_id IS OLD.dispatch_id AND h.dispatch_nonce IS OLD.dispatch_nonce AND h.producer_nonce IS OLD.producer_nonce AND h.account_id IS OLD.account_id AND h.plugin_id IS OLD.plugin_id AND h.account_created_at IS OLD.account_created_at AND h.chat_id IS OLD.chat_id AND h.topic_id IS OLD.topic_id AND h.path IS OLD.path AND h.version IS OLD.version AND h.fingerprint_json IS OLD.fingerprint_json AND h.canonical_evidence_json IS OLD.canonical_evidence_json AND h.response_digest IS OLD.response_digest AND h.created_at IS OLD.created_at AND h.last_phase=OLD.phase AND h.updated_at=OLD.updated_at)
BEGIN SELECT RAISE(ABORT,'pending Source needs exact negative handoff'); END;
CREATE TRIGGER IF NOT EXISTS managed_source_pending_preserve BEFORE DELETE ON managed_source
WHEN EXISTS(SELECT 1 FROM account WHERE account_id=OLD.account_id)
 AND (EXISTS(SELECT 1 FROM managed_source_retained WHERE source_id=OLD.id)
 OR EXISTS(SELECT 1 FROM managed_source_retirement WHERE source_id=OLD.id AND phase!='stage_absent'))
BEGIN SELECT RAISE(ABORT,'pending or retained Source cannot be forgotten'); END;
CREATE TRIGGER IF NOT EXISTS managed_source_ref_insert BEFORE INSERT ON managed_ref
WHEN EXISTS(SELECT 1 FROM managed_source_retirement LIMIT 1)
BEGIN SELECT RAISE(ABORT,'pending Source retirement fences reference writes'); END;
CREATE TRIGGER IF NOT EXISTS managed_source_ref_blocked_insert BEFORE INSERT ON managed_ref_row
WHEN NEW.state='blocked' AND EXISTS(SELECT 1 FROM managed_source_retirement LIMIT 1)
BEGIN SELECT RAISE(ABORT,'pending Source retirement fences ambiguous references'); END;
CREATE TRIGGER IF NOT EXISTS managed_source_ref_update BEFORE UPDATE ON managed_ref
WHEN EXISTS(SELECT 1 FROM managed_source_retirement LIMIT 1)
BEGIN SELECT RAISE(ABORT,'pending Source retirement fences reference writes'); END;
CREATE TRIGGER IF NOT EXISTS managed_source_ref_blocked_update BEFORE UPDATE OF state ON managed_ref_row
WHEN NEW.state='blocked' AND EXISTS(SELECT 1 FROM managed_source_retirement LIMIT 1)
BEGIN SELECT RAISE(ABORT,'pending Source retirement fences ambiguous references'); END;
CREATE TRIGGER IF NOT EXISTS managed_source_retirement_excludes_managed_source BEFORE INSERT ON managed_source
WHEN EXISTS(SELECT 1 FROM managed_source_retirement WHERE stage_id=NEW.stage_id OR client_id=NEW.client_id OR path=NEW.path)
BEGIN SELECT RAISE(ABORT,'Source cleanup history excludes identity reuse'); END;
CREATE TRIGGER IF NOT EXISTS managed_source_retirement_excludes_managed_stage_publication BEFORE INSERT ON managed_stage_publication
WHEN EXISTS(SELECT 1 FROM managed_source_retirement WHERE stage_id=NEW.stage_id OR client_id=NEW.client_id OR path=NEW.path)
BEGIN SELECT RAISE(ABORT,'Source cleanup history excludes identity reuse'); END;
CREATE TRIGGER IF NOT EXISTS managed_source_retained_excludes_managed_source BEFORE INSERT ON managed_source
WHEN EXISTS(SELECT 1 FROM managed_source_retained WHERE stage_id=NEW.stage_id OR client_id=NEW.client_id OR path=NEW.path)
BEGIN SELECT RAISE(ABORT,'Source cleanup history excludes identity reuse'); END;
CREATE TRIGGER IF NOT EXISTS managed_source_retained_excludes_managed_stage_publication BEFORE INSERT ON managed_stage_publication
WHEN EXISTS(SELECT 1 FROM managed_source_retained WHERE stage_id=NEW.stage_id OR client_id=NEW.client_id OR path=NEW.path)
BEGIN SELECT RAISE(ABORT,'Source cleanup history excludes identity reuse'); END;
