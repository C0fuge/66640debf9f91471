-- Negative retained uncertainty only. No runtime handoff/cleanup is enabled.
-- A known FULL handoff may preserve these exact facts before removing its live
-- journal. This table never certifies absence/FD closure or releases resources.
CREATE TABLE IF NOT EXISTS managed_ready_retained (
 stage_id TEXT PRIMARY KEY NOT NULL REFERENCES managed_stage_publication(stage_id)
   ON DELETE NO ACTION DEFERRABLE INITIALLY DEFERRED,
 retirement_nonce TEXT NOT NULL UNIQUE CHECK(length(retirement_nonce)=32 AND retirement_nonce NOT GLOB '*[^0-9a-f]*'),
 birth_nonce TEXT NOT NULL UNIQUE CHECK(length(birth_nonce)=32 AND birth_nonce NOT GLOB '*[^0-9a-f]*'),
 client_id TEXT NOT NULL UNIQUE CHECK(length(client_id)=32 AND client_id NOT GLOB '*[^0-9a-f]*'),
 account_id TEXT NOT NULL REFERENCES account(account_id) ON DELETE CASCADE
   CHECK(length(CAST(account_id AS BLOB)) BETWEEN 1 AND 256),
 plugin_id TEXT NOT NULL CHECK(length(CAST(plugin_id AS BLOB)) BETWEEN 1 AND 256),
 account_created_at INTEGER NOT NULL CHECK(account_created_at>=0),
 path TEXT NOT NULL UNIQUE CHECK(length(CAST(path AS BLOB)) BETWEEN 1 AND 4096),
 version INTEGER NOT NULL DEFAULT 1 CHECK(version=1),
 identity_json TEXT NOT NULL CHECK(length(CAST(identity_json AS BLOB)) BETWEEN 1 AND 65536
   AND json_valid(identity_json) AND json_type(identity_json)='object'),
 last_phase TEXT NOT NULL CHECK(last_phase IN ('intent','marked','bytes_absent','stage_absent')),
 created_at INTEGER NOT NULL CHECK(created_at>=0),
 updated_at INTEGER NOT NULL CHECK(updated_at>=0),
 retained_at INTEGER NOT NULL CHECK(retained_at>=created_at AND retained_at>=updated_at)
) STRICT;
CREATE INDEX IF NOT EXISTS ix_managed_ready_retained_owner
 ON managed_ready_retained(account_id,account_created_at,stage_id);
CREATE TRIGGER IF NOT EXISTS managed_ready_retained_lineage BEFORE INSERT ON managed_ready_retained
BEGIN
 SELECT CASE WHEN NOT EXISTS(SELECT 1 FROM managed_ready_retirement j
   JOIN managed_stage_publication p ON p.stage_id=j.stage_id
   JOIN account a ON a.account_id=j.account_id
   WHERE j.stage_id=NEW.stage_id AND j.nonce=NEW.retirement_nonce AND j.birth_nonce=NEW.birth_nonce
   AND j.client_id=NEW.client_id AND j.account_id=NEW.account_id AND j.plugin_id=NEW.plugin_id
   AND j.account_created_at=NEW.account_created_at AND j.path=NEW.path AND j.version=NEW.version
   AND j.identity_json=NEW.identity_json AND j.phase=NEW.last_phase
   AND j.created_at=NEW.created_at AND j.updated_at=NEW.updated_at
   AND p.nonce=j.birth_nonce AND p.client_id=j.client_id AND p.account_id=j.account_id
   AND p.plugin_id=j.plugin_id AND p.account_created_at=j.account_created_at AND p.path=j.path
   AND p.version=j.version AND p.identity_json=j.identity_json AND p.source_id IS NULL
   AND a.plugin_id=j.plugin_id AND a.created_at=j.account_created_at)
   THEN RAISE(ABORT,'retained Ready outcome requires exact current journal and birth') END;
 SELECT CASE WHEN EXISTS(SELECT 1 FROM managed_source
   WHERE stage_id=NEW.stage_id OR client_id=NEW.client_id OR path=NEW.path)
   OR EXISTS(SELECT 1 FROM outbox WHERE client_id=NEW.client_id)
   OR EXISTS(SELECT 1 FROM managed_ready_receipt
   WHERE stage_id=NEW.stage_id OR client_id=NEW.client_id OR path=NEW.path
     OR birth_nonce=NEW.birth_nonce OR retirement_nonce=NEW.retirement_nonce)
   THEN RAISE(ABORT,'retained Ready outcome conflicts with admission or success') END;
END;
CREATE TRIGGER IF NOT EXISTS managed_ready_retained_immutable BEFORE UPDATE ON managed_ready_retained
BEGIN SELECT RAISE(ABORT,'retained Ready outcome is immutable'); END;
CREATE TRIGGER IF NOT EXISTS managed_ready_retained_preserve BEFORE DELETE ON managed_ready_retained
WHEN EXISTS(SELECT 1 FROM account WHERE account_id=OLD.account_id)
BEGIN SELECT RAISE(ABORT,'retained Ready uncertainty cannot be forgotten'); END;
CREATE TRIGGER IF NOT EXISTS managed_ready_retained_excludes_source BEFORE INSERT ON managed_source
WHEN EXISTS(SELECT 1 FROM managed_ready_retained
 WHERE stage_id=NEW.stage_id OR client_id=NEW.client_id OR path=NEW.path)
BEGIN SELECT RAISE(ABORT,'retained Ready uncertainty excludes Source admission'); END;
CREATE TRIGGER IF NOT EXISTS managed_ready_retained_excludes_link BEFORE UPDATE OF source_id ON managed_stage_publication
WHEN NEW.source_id IS NOT NULL AND EXISTS(SELECT 1 FROM managed_ready_retained WHERE stage_id=NEW.stage_id)
BEGIN SELECT RAISE(ABORT,'retained Ready uncertainty excludes Source linkage'); END;
CREATE TRIGGER IF NOT EXISTS managed_ready_retained_excludes_birth BEFORE INSERT ON managed_stage_publication
WHEN EXISTS(SELECT 1 FROM managed_ready_retained
 WHERE stage_id=NEW.stage_id OR client_id=NEW.client_id OR path=NEW.path OR birth_nonce=NEW.nonce)
BEGIN SELECT RAISE(ABORT,'retained Ready uncertainty excludes publication reuse'); END;
CREATE TRIGGER IF NOT EXISTS managed_ready_retained_excludes_journal BEFORE INSERT ON managed_ready_retirement
WHEN EXISTS(SELECT 1 FROM managed_ready_retained
 WHERE stage_id=NEW.stage_id OR client_id=NEW.client_id OR path=NEW.path
   OR birth_nonce=NEW.birth_nonce OR retirement_nonce=NEW.nonce)
BEGIN SELECT RAISE(ABORT,'retained Ready outcome cannot resume physical retirement'); END;
CREATE TRIGGER IF NOT EXISTS managed_ready_retained_stops_journal BEFORE UPDATE OF phase ON managed_ready_retirement
WHEN EXISTS(SELECT 1 FROM managed_ready_retained WHERE stage_id=NEW.stage_id)
BEGIN SELECT RAISE(ABORT,'retained Ready outcome stops physical progress'); END;
CREATE TRIGGER IF NOT EXISTS managed_ready_retained_excludes_receipt BEFORE INSERT ON managed_ready_receipt
WHEN EXISTS(SELECT 1 FROM managed_ready_retained
 WHERE stage_id=NEW.stage_id OR client_id=NEW.client_id OR path=NEW.path
   OR birth_nonce=NEW.birth_nonce OR retirement_nonce=NEW.retirement_nonce)
BEGIN SELECT RAISE(ABORT,'retained Ready uncertainty is not successful retirement'); END;
