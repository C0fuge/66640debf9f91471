//! Bounded negative restoration only. No replay, source reader or closure grant.
use crate::{host::HostConfig, runtime::RuntimeError};
use rusqlite::{Connection, params};
use std::{collections::{HashMap, HashSet}, path::{Path,PathBuf}};

const SOURCES:usize=256;
const ATTEMPTS:usize=1024;
const PAGE:i64=64;
type Result<T>=std::result::Result<T,RuntimeError>;

pub(super) struct Recovered { pub(super) roots:HashMap<String,PathBuf> }
fn unavailable() -> RuntimeError { RuntimeError::ManagedLifetimeRecoveryUnavailable }

pub(super) fn load(conn:&Connection,config:&HostConfig) -> Result<Recovered> {
    let tx=rusqlite::Transaction::new_unchecked(conn,rusqlite::TransactionBehavior::Deferred)
        .map_err(ch_db::Error::from)?;
    let pending:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM managed_ready_retirement LIMIT 1) OR EXISTS(SELECT 1 FROM managed_source_retirement LIMIT 1)",
        [],|r|r.get(0)).map_err(ch_db::Error::from)?;
    if pending {return Err(unavailable());}
    // Descriptive publication facts may survive interrupted Ready publication.
    // Restore validates bounded metadata only; no reader/claim/dispatch is minted.
    // A later explicit admission must independently verify the actual Ready inode.
    publications(&tx,config)?;
    super::source_negative::validate(&tx,config)?;
    let noncanonical:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM managed_source WHERE id<=0)
        OR EXISTS(SELECT 1 FROM managed_dispatch WHERE id<=0)
        OR EXISTS(SELECT 1 FROM managed_retirement WHERE source_id<=0)",[],|row|row.get(0))
        .map_err(ch_db::Error::from)?;
    if noncanonical { return Err(unavailable()); }
    let mut roots=retained(&tx,config)?;let mut ids=HashSet::new();let mut cursor=0i64;let mut metadata=0usize;
    loop {
        // Do not load attacker-sized raw SQL strings. One page is at most 64
        // bounded scalar identities; fingerprint/intent/response JSON stays in DB.
        let mut query=tx.prepare_cached("SELECT id,
            CASE WHEN length(CAST(stage_id AS BLOB))=32 THEN stage_id END,
            CASE WHEN length(CAST(account_id AS BLOB)) BETWEEN 1 AND 4096 THEN account_id END,
            CASE WHEN length(CAST(path AS BLOB)) BETWEEN 1 AND 4096 THEN path END
            FROM managed_source WHERE id>?1 ORDER BY id LIMIT ?2").map_err(ch_db::Error::from)?;
        let page=query.query_map(params![cursor,PAGE],|row|Ok((row.get::<_,i64>(0)?,
            row.get::<_,Option<String>>(1)?,row.get::<_,Option<String>>(2)?,row.get::<_,Option<String>>(3)?)))
            .map_err(ch_db::Error::from)?.collect::<rusqlite::Result<Vec<_>>>().map_err(ch_db::Error::from)?;
        if page.is_empty() { break; }
        for (id,stage,account,path) in page {
            if roots.len()==SOURCES { return Err(unavailable()); }
            let stage=stage.ok_or_else(unavailable)?;
            let account=account.ok_or_else(unavailable)?;
            let path=path.ok_or_else(unavailable)?;
            metadata+=stage.len()+account.len()+path.len();
            if metadata>1_048_576 { return Err(unavailable()); }
            if !crate::managed_stage::manifest::hex(&stage,32)
                || Path::new(&path)!=config.upload_dir(&account).join(&stage).join("bytes").as_path()
            { return Err(unavailable()); }
            let root=config.state_dir(&account).parent().ok_or_else(unavailable)?.to_owned();
            if roots.insert(stage,root).is_some() { return Err(unavailable()); }
            ids.insert(id);cursor=id;
        }
    }
    // Inspect ALL historical attempts, regardless of current binding, source
    // label, outbox state or a newer positive reply. Never infer physical closure
    // from producer exit, missing pointers or a released/positive SQL label.
    for (table,key,budget) in [("managed_dispatch","id",ATTEMPTS),("managed_retirement","source_id",SOURCES)] {
        let mut cursor=0i64;let mut count=0usize;
        loop {
            let sql=format!("SELECT {key},source_id FROM {table} WHERE {key}>?1 ORDER BY {key} LIMIT ?2");
            let mut query=tx.prepare_cached(&sql).map_err(ch_db::Error::from)?;
            let page=query.query_map(params![cursor,PAGE],|row|Ok((row.get::<_,i64>(0)?,row.get::<_,i64>(1)?)))
                .map_err(ch_db::Error::from)?.collect::<rusqlite::Result<Vec<_>>>().map_err(ch_db::Error::from)?;
            if page.is_empty() { break; }
            for (id,source) in page {
                count+=1;
                if count>budget || !ids.contains(&source) { return Err(unavailable()); }
                cursor=id;
            }
        }
    }
    tx.commit().map_err(ch_db::Error::from)?;
    Ok(Recovered { roots })
}

pub(super) fn publications(conn:&Connection,config:&HostConfig)->Result<()> {
    use crate::managed_stage::{PublicationIdentity,StageIdentity};
    let mut query=conn.prepare_cached("SELECT stage_id,client_id,account_id,plugin_id,account_created_at,path,
        CASE WHEN length(CAST(identity_json AS BLOB))<=65536 THEN identity_json END,source_id
        FROM managed_stage_publication ORDER BY stage_id LIMIT 257").map_err(ch_db::Error::from)?;
    let mut rows=query.query([]).map_err(ch_db::Error::from)?;let mut count=0;let mut bytes=0;
    while let Some(row)=rows.next().map_err(ch_db::Error::from)? {
        count+=1;if count>SOURCES {return Err(unavailable());}
        let stage:String=row.get(0).map_err(ch_db::Error::from)?;
        let client:String=row.get(1).map_err(ch_db::Error::from)?;
        let account:String=row.get(2).map_err(ch_db::Error::from)?;
        let plugin:String=row.get(3).map_err(ch_db::Error::from)?;
        let birth:i64=row.get(4).map_err(ch_db::Error::from)?;
        let path:String=row.get(5).map_err(ch_db::Error::from)?;
        let json:Option<String>=row.get(6).map_err(ch_db::Error::from)?;
        let source:Option<i64>=row.get(7).map_err(ch_db::Error::from)?;
        let json=json.ok_or_else(unavailable)?;bytes+=json.len();
        if bytes>1_048_576 {return Err(unavailable());}
        let identity=PublicationIdentity::from_persisted_json(&json).map_err(|_|unavailable())?;
        let m=identity.manifest();
        let owner=ch_db::get_account(conn,&account)?.ok_or_else(unavailable)?;
        if m.stage_id!=stage || m.client_id!=client || m.scope.account!=account || m.scope.plugin!=plugin
            || m.scope.account_created!=birth || owner.plugin_id!=plugin || owner.created_at!=birth
            || identity.path()!=Path::new(&path)
            || Path::new(&path)!=config.upload_dir(&account).join(&stage).join("bytes").as_path()
        {return Err(unavailable());}
        if let Some(source)=source {
            let stored:Option<String>=conn.query_row("SELECT CASE
                WHEN length(CAST(fingerprint_json AS BLOB))<=65536 THEN fingerprint_json END
                FROM managed_source WHERE id=?1 AND stage_id=?2 AND client_id=?3 AND account_id=?4
                AND plugin_id=?5 AND account_created_at=?6 AND path=?7",
                params![source,stage,client,account,plugin,birth,path],|r|r.get(0))
                .map_err(|_|unavailable())?;
            let stored=StageIdentity::from_persisted_json(&stored.ok_or_else(unavailable)?)
                .map_err(|_|unavailable())?;
            if PublicationIdentity::from_source(&stored).map_err(|_|unavailable())?!=identity {return Err(unavailable());}
            let intent:Option<String>=conn.query_row("SELECT CASE WHEN length(CAST(intent_json AS BLOB))<=65536
                THEN intent_json END FROM managed_source WHERE id=?1",[source],|r|r.get(0)).map_err(|_|unavailable())?;
            let intent=intent.ok_or_else(unavailable)?;bytes+=intent.len();
            if bytes>1_048_576 {return Err(unavailable());}
            stored.check_source_intent(&intent).map_err(|_|unavailable())?;
            if stored.manifest().is_group_photo() {
                crate::managed_stage::check_retained_source(conn,&stored,source).map_err(|_|unavailable())?;
            }
        }
    }
    Ok(())
}

// Retained uncertainty restores ONLY the same bounded deny barriers as unknown
// history. No descriptor, source, resume/retry or success result is constructed.
pub(super) fn retained(conn:&Connection,config:&HostConfig)->Result<HashMap<String,PathBuf>> {
    let mut query=conn.prepare_cached("SELECT
        CASE WHEN length(CAST(h.stage_id AS BLOB))=32 THEN h.stage_id END,
        CASE WHEN length(CAST(h.account_id AS BLOB)) BETWEEN 1 AND 256 THEN h.account_id END,
        CASE WHEN length(CAST(h.path AS BLOB)) BETWEEN 1 AND 4096 THEN h.path END,
        CASE WHEN length(CAST(h.birth_nonce AS BLOB))=32 THEN h.birth_nonce END,
        CASE WHEN length(CAST(h.retirement_nonce AS BLOB))=32 THEN h.retirement_nonce END,
        CASE WHEN length(CAST(h.identity_json AS BLOB)) BETWEEN 1 AND 65536 THEN h.identity_json END,
        h.version=1 AND h.last_phase IN ('intent','marked','bytes_absent','stage_absent')
          AND h.created_at>=0 AND h.updated_at>=0
          AND h.retained_at>=h.created_at AND h.retained_at>=h.updated_at
          AND EXISTS(SELECT 1 FROM managed_stage_publication p WHERE p.stage_id=h.stage_id
            AND p.nonce=h.birth_nonce AND p.client_id=h.client_id AND p.account_id=h.account_id
            AND p.plugin_id=h.plugin_id AND p.account_created_at=h.account_created_at
            AND p.path=h.path AND p.version=h.version AND p.identity_json=h.identity_json AND p.source_id IS NULL)
          AND EXISTS(SELECT 1 FROM account a WHERE a.account_id=h.account_id
            AND a.plugin_id=h.plugin_id AND a.created_at=h.account_created_at)
          AND NOT EXISTS(SELECT 1 FROM managed_source s
            WHERE s.stage_id=h.stage_id OR s.client_id=h.client_id OR s.path=h.path)
          AND NOT EXISTS(SELECT 1 FROM outbox o WHERE o.client_id=h.client_id)
          AND NOT EXISTS(SELECT 1 FROM managed_ready_receipt r WHERE r.stage_id=h.stage_id
            OR r.client_id=h.client_id OR r.path=h.path OR r.birth_nonce=h.birth_nonce
            OR r.retirement_nonce=h.retirement_nonce)
        FROM managed_ready_retained h ORDER BY h.stage_id LIMIT 257")
        .map_err(ch_db::Error::from)?;
    let mut rows=query.query([]).map_err(ch_db::Error::from)?;
    let mut roots=HashMap::new();let mut bytes=0usize;
    while let Some(row)=rows.next().map_err(ch_db::Error::from)? {
        if roots.len()==SOURCES {return Err(unavailable());}
        let text=|column|->Result<String> {
            row.get::<_,Option<String>>(column).map_err(ch_db::Error::from)?.ok_or_else(unavailable)
        };
        let stage=text(0)?;let account=text(1)?;let path=text(2)?;
        let birth=text(3)?;let retirement=text(4)?;let json=text(5)?;
        bytes+=stage.len()+account.len()+path.len()+birth.len()+retirement.len()+json.len();
        if bytes>1_048_576 || !row.get::<_,bool>(6).map_err(ch_db::Error::from)?
            || !crate::managed_stage::manifest::hex(&stage,32)
            || !crate::managed_stage::manifest::hex(&birth,32)
            || !crate::managed_stage::manifest::hex(&retirement,32)
            || Path::new(&path)!=config.upload_dir(&account).join(&stage).join("bytes").as_path()
        {return Err(unavailable());}
        let identity=crate::managed_stage::PublicationIdentity::from_persisted_json(&json).map_err(|_|unavailable())?;
        if identity.manifest().stage_id!=stage || identity.manifest().scope.account!=account
            || identity.path()!=Path::new(&path) {return Err(unavailable());}
        let root=config.state_dir(&account).parent().ok_or_else(unavailable)?.to_owned();
        if roots.insert(stage,root).is_some() {return Err(unavailable());}
    }
    Ok(roots)
}
