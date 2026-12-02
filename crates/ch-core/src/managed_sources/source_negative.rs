//! Cold descriptive Source uncertainty only. Never reopen, unlink or replay.
use crate::{host::HostConfig,managed_stage::{StageIdentity,PublicationIdentity},runtime::{DataDirectoryLock,RuntimeError}};
use rusqlite::Connection;
use std::{path::Path,sync::Arc};
type Result<T>=std::result::Result<T,RuntimeError>;
fn refused()->RuntimeError {RuntimeError::ManagedLifetimeRecoveryUnavailable}
const FIELDS:&str="source_id,stage_id,nonce,birth_nonce,client_id,dispatch_id,dispatch_nonce,producer_nonce,account_id,plugin_id,account_created_at,chat_id,topic_id,path,version,fingerprint_json,canonical_evidence_json,response_digest,created_at,updated_at";

// Fixed internal tables only. Bound allocations before reading any JSON, then
// validate original lineage independently of SQL labels and schema triggers.
pub(super) fn validate(conn:&Connection,config:&HostConfig)->Result<Vec<i64>> {
    let mut pending=Vec::new();let mut count=0i64;let mut bytes=0i64;
    for (table,phase) in [("managed_source_retirement","phase"),("managed_source_retained","last_phase")] {
        let budget=format!("SELECT count(*),coalesce(sum(length(CAST(stage_id AS BLOB))+length(CAST(nonce AS BLOB))+
            length(CAST(birth_nonce AS BLOB))+length(CAST(client_id AS BLOB))+length(CAST(dispatch_nonce AS BLOB))+
            length(CAST(producer_nonce AS BLOB))+length(CAST(account_id AS BLOB))+length(CAST(plugin_id AS BLOB))+
            length(CAST(chat_id AS BLOB))+coalesce(length(CAST(topic_id AS BLOB)),0)+length(CAST(path AS BLOB))+
            length(CAST(fingerprint_json AS BLOB))+length(CAST(canonical_evidence_json AS BLOB))+length(CAST(response_digest AS BLOB))),0)
            FROM (SELECT * FROM {table} ORDER BY source_id LIMIT 257)");
        let (n,b):(i64,i64)=conn.query_row(&budget,[],|r|Ok((r.get(0)?,r.get(1)?))).map_err(ch_db::Error::from)?;
        count=count.checked_add(n).ok_or_else(refused)?;bytes=bytes.checked_add(b).ok_or_else(refused)?;
        if count>256 || bytes>1_048_576 {return Err(refused());}
        let retained=if table=="managed_source_retained" {"AND j.retained_at>=j.created_at AND j.retained_at>=j.updated_at"} else {""};
        let sql=format!("SELECT j.source_id,j.stage_id,j.client_id,j.account_id,j.plugin_id,j.account_created_at,j.chat_id,j.topic_id,j.path,
            CASE WHEN length(CAST(j.fingerprint_json AS BLOB)) BETWEEN 1 AND 65536 THEN j.fingerprint_json END,
            CASE WHEN length(CAST(b.identity_json AS BLOB)) BETWEEN 1 AND 65536 THEN b.identity_json END,
            j.source_id>0 AND j.dispatch_id>0 AND j.version=1 AND j.created_at>=0 AND j.updated_at>=j.created_at
            AND j.{phase} IN ('intent','marked','bytes_absent','stage_absent') {retained}
            AND length(j.nonce)=32 AND j.nonce NOT GLOB '*[^0-9a-f]*'
            AND length(j.birth_nonce)=32 AND j.birth_nonce NOT GLOB '*[^0-9a-f]*'
            AND length(j.dispatch_nonce)=32 AND j.dispatch_nonce NOT GLOB '*[^0-9a-f]*'
            AND length(j.producer_nonce)=32 AND j.producer_nonce NOT GLOB '*[^0-9a-f]*'
            AND length(j.response_digest)=64 AND j.response_digest NOT GLOB '*[^0-9a-f]*'
            AND json_valid(j.canonical_evidence_json) AND json_type(j.canonical_evidence_json)='object'
            AND s.stage_id=j.stage_id AND s.client_id=j.client_id AND s.account_id=j.account_id AND s.plugin_id=j.plugin_id
            AND s.account_created_at=j.account_created_at AND s.path=j.path AND s.fingerprint_json=j.fingerprint_json
            AND s.chat_id=j.chat_id AND s.topic_id IS j.topic_id AND s.state='retained' AND s.settled_dispatch_id=j.dispatch_id
            AND b.stage_id=j.stage_id AND b.client_id=j.client_id AND b.nonce=j.birth_nonce AND b.path=j.path
            AND b.account_id=j.account_id AND b.plugin_id=j.plugin_id AND b.account_created_at=j.account_created_at
            AND d.nonce=j.dispatch_nonce AND d.client_id=j.client_id AND d.state='positive' AND d.source_release='on_success'
            AND d.params_json=s.intent_json AND d.source_fingerprint=j.fingerprint_json AND d.response_digest=j.response_digest
            AND p.nonce=j.producer_nonce AND h.stage_id=j.stage_id AND h.birth_nonce=j.birth_nonce
            AND h.dispatch_id=j.dispatch_id AND h.dispatch_nonce=j.dispatch_nonce AND h.producer_nonce=j.producer_nonce
            AND h.outbox_id=d.outbox_id AND h.params_json=d.params_json AND h.result_ids_json=d.result_ids_json
            AND h.fingerprint_json=j.fingerprint_json AND h.response_digest=j.response_digest AND h.path=j.path
            AND h.account_id=j.account_id AND h.plugin_id=j.plugin_id AND h.account_created_at=j.account_created_at
            AND h.chat_id=j.chat_id AND h.topic_id IS j.topic_id AND a.plugin_id=j.plugin_id AND a.created_at=j.account_created_at
            FROM {table} j LEFT JOIN managed_source s ON s.id=j.source_id
            LEFT JOIN managed_stage_publication b ON b.source_id=s.id
            LEFT JOIN managed_dispatch d ON d.id=j.dispatch_id AND d.source_id=s.id
            LEFT JOIN managed_producer p ON p.id=d.producer_id
            LEFT JOIN managed_sent_receipt h ON h.source_id=s.id AND h.client_id=j.client_id
            LEFT JOIN account a ON a.account_id=j.account_id ORDER BY j.source_id LIMIT 257");
        let mut query=conn.prepare_cached(&sql).map_err(ch_db::Error::from)?;
        let mut rows=query.query([]).map_err(ch_db::Error::from)?;
        while let Some(row)=rows.next().map_err(ch_db::Error::from)? {
            if row.get::<_,Option<bool>>(11).map_err(ch_db::Error::from)?!=Some(true) {return Err(refused());}
            let text=|i|->Result<String> {Ok(row.get::<_,String>(i).map_err(ch_db::Error::from)?)};
            let raw:Option<String>=row.get(9).map_err(ch_db::Error::from)?;
            let birth:Option<String>=row.get(10).map_err(ch_db::Error::from)?;
            let identity=StageIdentity::from_persisted_json(&raw.ok_or_else(refused)?).map_err(|_|refused())?;
            bytes=bytes.checked_add(birth.as_ref().map_or(0,|s|s.len()) as i64).ok_or_else(refused)?;
            if bytes>1_048_576 {return Err(refused());}
            let original=PublicationIdentity::from_persisted_json(&birth.ok_or_else(refused)?).map_err(|_|refused())?;
            let m=identity.manifest();let path=text(8)?;
            // Photo has no dispatch/receipt/release authority or Source retirement lineage.
            if m.is_group_photo() {return Err(refused());}
            if m.stage_id!=text(1)? || m.client_id!=text(2)? || m.scope.account!=text(3)? || m.scope.plugin!=text(4)?
                || m.scope.account_created!=row.get::<_,i64>(5).map_err(ch_db::Error::from)? || m.scope.chat!=text(6)?
                || m.scope.topic!=row.get::<_,Option<String>>(7).map_err(ch_db::Error::from)?
                || identity.path()!=Path::new(&path) || identity.path()!=config.upload_dir(&m.scope.account).join(&m.stage_id).join("bytes")
                || PublicationIdentity::from_source(&identity).map_err(|_|refused())?!=original {return Err(refused());}
            if table=="managed_source_retirement" {pending.push(row.get(0).map_err(ch_db::Error::from)?);}
        }
    }
    Ok(pending)
}

pub(crate) fn retain_pending_source(db:&ch_db::Db,config:&HostConfig,directory:&Arc<DataDirectoryLock>)->Result<()> {
    directory.check_for(&config.data_dir).map_err(|_|refused())?;db.require_full_sync()?;
    let tx=db.transaction()?;db.require_full_sync()?;
    super::restore::publications(&tx,config)?;
    let pending=validate(&tx,config)?;
    let equality=FIELDS.split(',').map(|field|format!("h.{field} IS j.{field}")).collect::<Vec<_>>().join(" AND ");
    for id in pending {
        let insert=format!("INSERT INTO managed_source_retained({FIELDS},last_phase,retained_at)
            SELECT {FIELDS},phase,max(?2,created_at,updated_at) FROM managed_source_retirement
            WHERE source_id=?1 AND NOT EXISTS(SELECT 1 FROM managed_source_retained WHERE source_id=?1)");
        tx.execute(&insert,rusqlite::params![id,ch_db::now_millis()]).map_err(ch_db::Error::from)?;
        let delete=format!("DELETE FROM managed_source_retirement AS j WHERE j.source_id=?1
            AND EXISTS(SELECT 1 FROM managed_source_retained h WHERE {equality} AND h.last_phase=j.phase)");
        if tx.execute(&delete,[id]).map_err(ch_db::Error::from)?!=1 {return Err(refused());}
    }
    if !validate(&tx,config)?.is_empty() {return Err(refused());}
    tx.commit().map_err(ch_db::Error::from)?;
    directory.check_for(&config.data_dir).map_err(|_|refused())?;Ok(())
}
