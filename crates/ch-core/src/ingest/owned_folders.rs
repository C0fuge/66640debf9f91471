//! Canonical folder-definition snapshots and original-owner wholesale replacement.
use super::*;
use crate::runtime::AccountStorageObservation;
use tokio_util::sync::CancellationToken;
use sha2::{Digest,Sha256};

const BYTES:usize=1024*1024;
fn invalid()->ch_db::Error {ch_db::Error::Invalid("invalid folder definition snapshot".into())}

/// One account's actual semantic folder definitions, without local timestamps.
#[derive(Clone,Debug)]
pub struct FolderSnapshot {
    /// Stored definitions in their native/cache order; unknown enum literals remain literal.
    pub rows:Vec<FolderRow>,
    /// Exact source=folder evidence: `(folder_id, account_id, chat_id)` in canonical order.
    pub explicit:Vec<(String,String,String)>,
    /// SHA256 of canonical semantic bytes for CAS, never an ownership generation.
    pub revision:[u8;32],
}

/// Validate the complete ordinary Folder payload, including hidden suffix vectors.
pub fn validate_folder_definitions(folders:&[Folder])->ch_db::Result<()> {
    validate_shapes(folders)?;
    for folder in folders {
        if folder.matching==FolderMatching::Telegram {
            match folder.kind {
                FolderKind::Default if folder.id!="0"||!folder.title.is_empty()||folder.emoticon.is_some()||folder.rules.is_some()||folder.chat_ids.as_ref().is_some_and(|ids|!ids.is_empty())||folder.is_shared!=Some(false)=>return Err(invalid()),
                FolderKind::Custom|FolderKind::Chatlist if folder.id=="0"=>return Err(invalid()),
                _=>{},
            }
        }
    }
    Ok(())
}
fn validate_shapes(folders:&[Folder])->ch_db::Result<()> {
    if folders.len()>128 {return Err(invalid());}
    let mut ids=std::collections::BTreeSet::new();let mut peers=0usize;
    for folder in folders {
        if !ch_protocol::common::is_valid_id(&folder.id)||!ids.insert(&folder.id)||folder.title.len()>4096
            ||folder.emoticon.as_ref().is_some_and(|value|value.len()>256)
            ||folder.position.is_some_and(|value|value>i64::MAX as u64)
            ||folder.kind.as_str().len()>256||folder.matching.as_str().len()>256 {return Err(invalid());}
        let rules=folder.rules.as_ref();
        for vector in [folder.chat_ids.as_deref(),rules.and_then(|value|value.exclude_chat_ids.as_deref()),rules.and_then(|value|value.pinned_chat_ids.as_deref())].into_iter().flatten() {
            if vector.len()>4096||vector.iter().any(|id|!ch_protocol::common::is_valid_id(id)) {return Err(invalid());}
            peers=peers.checked_add(vector.len()).ok_or_else(invalid)?;
        }
        if rules.is_some_and(|value|value.include_kinds.as_ref().is_some_and(|kinds|kinds.len()>128||kinds.iter().any(|kind|kind.as_str().len()>256))) {return Err(invalid());}
    }
    if peers>16384||serde_json::to_vec(folders)?.len()>BYTES {return Err(invalid());}Ok(())
}

/// Read a canonical revision in the caller's existing SQLite snapshot/transaction.
pub fn folder_snapshot(conn:&Connection,account:&str)->ch_db::Result<FolderSnapshot> {
    // Bound raw persisted data before decoding JSON or allocating row vectors.
    let (count,bytes):(i64,i64)=conn.query_row("SELECT count(*),COALESCE(sum(length(CAST(folder_id AS BLOB))+length(CAST(title AS BLOB))+COALESCE(length(CAST(emoticon AS BLOB)),0)+COALESCE(length(CAST(rules_json AS BLOB)),0)+COALESCE(length(CAST(ext_json AS BLOB)),0)+length(CAST(kind AS BLOB))+length(CAST(matching AS BLOB))),0) FROM folder WHERE account_id=?1",[account],|row|Ok((row.get(0)?,row.get(1)?)))?;
    let (references,reference_bytes):(i64,i64)=conn.query_row("SELECT count(*),COALESCE(sum(length(CAST(folder_id AS BLOB))+length(CAST(account_id AS BLOB))+length(CAST(chat_id AS BLOB))),0) FROM folder_chat WHERE folder_account_id=?1 AND source='folder'",[account],|row|Ok((row.get(0)?,row.get(1)?)))?;
    if count>128||bytes>BYTES as i64||references>16384||reference_bytes>BYTES as i64 {return Err(invalid());}
    let rows=ch_db::list_folders(conn,account)?;
    let explicit=conn.prepare("SELECT folder_id,account_id,chat_id FROM folder_chat WHERE folder_account_id=?1 AND source='folder' ORDER BY folder_id,account_id,chat_id")?
        .query_map([account],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?)))?.collect::<std::result::Result<Vec<(String,String,String)>,_>>()?;
    let folders=rows.iter().map(|row|Folder {id:row.folder_id.clone(),title:row.title.clone(),kind:row.kind.clone(),matching:row.matching.clone(),emoticon:row.emoticon.clone(),position:row.position.and_then(|position|u64::try_from(position).ok()),rules:row.rules.clone(),is_shared:row.is_shared,ext:row.ext.clone(),chat_ids:Some(explicit.iter().filter(|(folder,peer,_)|folder==&row.folder_id&&peer==account).map(|(_,_,chat)|chat.clone()).collect())}).collect::<Vec<_>>();
    if rows.iter().any(|row|row.position.is_some_and(|position|position<0)) {return Err(invalid());}
    validate_shapes(&folders)?;
    let mut semantic=rows.iter().map(|row|serde_json::json!({"id":row.folder_id,"title":row.title,"kind":row.kind,"matching":row.matching,"emoticon":row.emoticon,"position":row.position,"rules":row.rules,"is_shared":row.is_shared,"ext":row.ext})).collect::<Vec<_>>();
    semantic.sort_by(|left,right|left["id"].as_str().cmp(&right["id"].as_str()));
    let canonical=serde_json::to_vec(&serde_json::json!({"definitions":semantic,"explicit":explicit}))?;
    if canonical.len()>BYTES {return Err(invalid());}
    let revision=Sha256::digest(canonical).into();Ok(FolderSnapshot {rows,explicit,revision})
}

impl Ingest {
    /// Replace complete observed definitions under the genuine original owner.
    /// Check the old semantic revision before mutation, then verify the newly
    /// materialized snapshot and repeat authority/callback before actual commit.
    pub fn apply_folders_snapshot_owned(&self,owner:&AccountStorageObservation,stop:&CancellationToken,expected_revision:&[u8],folders:&[Folder],check:impl Fn(&Connection)->Result<()>)->Result<(Applied,FolderSnapshot)> {
        validate_folder_definitions(folders)?;
        let account=&owner.owner().account_id;
        self.local_tx(account,"local.folders_snapshot",|conn,out,now| {
            let authority=||->Result<()> {
                if stop.is_cancelled() {return Err(invalid().into());}
                owner.check(conn).map_err(|error|match error {crate::runtime::RuntimeError::Db(error)=>IngestError::Db(error),_=>IngestError::UnknownAccount {account_id:account.clone()}})?;
                if !self.check_account(conn,&owner.owner().plugin_id,account)?.enabled {return Err(invalid().into());}
                check(conn)
            };
            authority()?;
            if folder_snapshot(conn,account)?.revision.as_slice()!=expected_revision {return Err(invalid().into());}
            self.on_folders_synced(conn,account,&FoldersSyncedEvent {account_id:account.clone(),folders:folders.to_vec()},now,out)?;
            let actual=folder_snapshot(conn,account)?;
            authority()?;
            if folder_snapshot(conn,account)?.revision!=actual.revision {return Err(invalid().into());}
            Ok(actual)
        })
    }
}

#[cfg(test)]
#[path="owned_folders_tests.rs"]
mod tests;
