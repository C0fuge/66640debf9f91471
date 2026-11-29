//! Locked, pre-Host negative recovery only. Never payload IO or unlink replay.
use crate::{host::HostConfig,runtime::{DataDirectoryLock,RuntimeError}};
use std::sync::Arc;
type Result<T>=std::result::Result<T,RuntimeError>;
fn refused()->RuntimeError {RuntimeError::ManagedLifetimeRecoveryUnavailable}

// Only actual Core DB startup calls this, with its already-bound genuine lock
// captured in the real owned blocking job. No normal/closed callback fallback.
pub(crate) fn retain_pending_ready(db:&ch_db::Db,config:&HostConfig,directory:&Arc<DataDirectoryLock>)->Result<()> {
    directory.check_for(&config.data_dir).map_err(|_|refused())?;
    db.require_full_sync()?;
    let tx=db.transaction()?;db.require_full_sync()?;
    // Validate original bounded owner/birth metadata and any earlier negative
    // handoff first. Neither operation opens a stage/file or issues a binding.
    super::restore::publications(&tx,config)?;
    let _negative=super::restore::retained(&tx,config)?;
    let (count,bytes):(i64,i64)=tx.query_row("SELECT count(*),coalesce(sum(
        length(CAST(stage_id AS BLOB))+length(CAST(nonce AS BLOB))+length(CAST(birth_nonce AS BLOB))+
        length(CAST(client_id AS BLOB))+length(CAST(account_id AS BLOB))+length(CAST(plugin_id AS BLOB))+
        length(CAST(path AS BLOB))+length(CAST(identity_json AS BLOB))+length(CAST(phase AS BLOB))),0)
        FROM (SELECT * FROM managed_ready_retirement ORDER BY stage_id LIMIT 257)",[],|r|Ok((r.get(0)?,r.get(1)?)))
        .map_err(ch_db::Error::from)?;
    if count>256 || bytes>1_048_576 {return Err(refused());}
    let stages={
        let mut query=tx.prepare_cached("SELECT CASE WHEN length(CAST(stage_id AS BLOB))=32 THEN stage_id END
            FROM managed_ready_retirement ORDER BY stage_id LIMIT 257").map_err(ch_db::Error::from)?;
        let mut rows=query.query([]).map_err(ch_db::Error::from)?;let mut stages=Vec::new();
        while let Some(row)=rows.next().map_err(ch_db::Error::from)? {
            let stage=row.get::<_,Option<String>>(0).map_err(ch_db::Error::from)?.ok_or_else(refused)?;
            if !crate::managed_stage::manifest::hex(&stage,32) {return Err(refused());}
            stages.push(stage);
        }
        stages
    };
    for stage in stages {
        tx.execute("INSERT INTO managed_ready_retained(stage_id,retirement_nonce,birth_nonce,client_id,
            account_id,plugin_id,account_created_at,path,version,identity_json,last_phase,created_at,updated_at,retained_at)
            SELECT stage_id,nonce,birth_nonce,client_id,account_id,plugin_id,account_created_at,path,version,
              identity_json,phase,created_at,updated_at,max(?2,created_at,updated_at)
            FROM managed_ready_retirement WHERE stage_id=?1
              AND NOT EXISTS(SELECT 1 FROM managed_ready_retained WHERE stage_id=?1)",
            rusqlite::params![stage,ch_db::now_millis()]).map_err(ch_db::Error::from)?;
        // Also handles an earlier known-negative retained+journal state without
        // interpreting either last_phase as physical progress/FD closure.
        let removed=tx.execute("DELETE FROM managed_ready_retirement AS j WHERE j.stage_id=?1
            AND EXISTS(SELECT 1 FROM managed_ready_retained h WHERE h.stage_id=j.stage_id
              AND h.retirement_nonce=j.nonce AND h.birth_nonce=j.birth_nonce AND h.client_id=j.client_id
              AND h.account_id=j.account_id AND h.plugin_id=j.plugin_id AND h.account_created_at=j.account_created_at
              AND h.path=j.path AND h.version=j.version AND h.identity_json=j.identity_json
              AND h.last_phase=j.phase AND h.created_at=j.created_at AND h.updated_at=j.updated_at)",[stage])
            .map_err(ch_db::Error::from)?;
        if removed!=1 {return Err(refused());}
    }
    // Independently validate the resulting descriptive denies; do not use the
    // number of changed rows as a proof of physical cleanup or namespace absence.
    let _negative=super::restore::retained(&tx,config)?;
    tx.commit().map_err(ch_db::Error::from)?;
    directory.check_for(&config.data_dir).map_err(|_|refused())?;
    Ok(())
}
