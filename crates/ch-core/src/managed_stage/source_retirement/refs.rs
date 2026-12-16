//! Only the exact references captured by the actual native observer may detach.
use super::*;
use crate::outbox::{RetirementEvidence, native_canonical::NativeCanonicalRefs};
use rusqlite::{Connection,params};
use std::{ffi::CString,fs::File,os::{fd::FromRawFd,unix::fs::MetadataExt}};
type Cursor=[String;4];
struct Reference {cursor:Cursor,path:String}

fn evidence(original: &NativeRetirement) -> Result<&RetirementEvidence> {
    original.native().map_err(|_| Error::Integrity)?.evidence().ok_or(Error::Busy)
}

fn own_media(original: &NativeRetirement, refs: &NativeCanonicalRefs) -> Result<bool> {
    let media = refs.media_json.as_deref().map(serde_json::from_str::<ch_protocol::dto::Media>)
        .transpose().map_err(|_| Error::Busy)?;
    Ok(media.is_some_and(|media| media.path.as_deref() == original.identity().path().to_str()))
}

fn owned(original: &NativeRetirement, entry: &Reference) -> Result<bool> {
    if Some(entry.path.as_str()) != original.identity().path().to_str() { return Ok(false); }
    let evidence = evidence(original)?;
    let [table,key,column,slot] = &entry.cursor;
    if table == "outbox" && key == &evidence.outbox().to_string() && column == "params_json" && slot == "$.path" {
        return Ok(true);
    }
    let RetirementEvidence::History(refs) = evidence else { return Ok(false); };
    Ok((table=="message" && key==&refs.message.to_string() && column=="media_json" && slot=="$.path" && own_media(original,refs)?)
        || (table=="media_file" && Some(key.as_str())==original.identity().path().to_str() && column=="path" && slot=="$scalar" && refs.cache.is_some()))
}

// Independently re-read actual current owners/values; captured metadata alone
// never exempts another consumer, version, extension, cache or alias.
pub(super) fn check(conn:&Connection,original:&NativeRetirement)->Result<()> {
    if !original.current() {return Err(Error::TargetChanged);}
    let evidence = evidence(original)?;
    let native = original.native().map_err(|_| Error::Integrity)?;
    let m = original.identity().manifest();
    native.validate_receipt(conn, original.identity()).map_err(|_| Error::Busy)?;
    let bounded:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM outbox WHERE id=?1
        AND length(CAST(account_id AS BLOB))<=256 AND length(CAST(chat_id AS BLOB))<=4096
        AND coalesce(length(CAST(topic_id AS BLOB)),0)<=4096 AND length(CAST(client_id AS BLOB))=32
        AND length(CAST(kind AS BLOB))<=32 AND length(CAST(method AS BLOB))<=128
        AND coalesce(length(CAST(request_id AS BLOB)),0)<=4096 AND length(CAST(params_json AS BLOB))<=65536 AND coalesce(length(CAST(result_message_ids AS BLOB)),0)<=65536
        AND coalesce(length(CAST(last_error_json AS BLOB)),0)<=65536)",[evidence.outbox()],|r|r.get(0)).map_err(|_|Error::Storage)?;
    if !bounded {return Err(Error::Busy);}
    let row=ch_db::get_outbox(conn,evidence.outbox()).map_err(|_|Error::Storage)?.ok_or(Error::Busy)?;
    let request=original.identity().request()?;
    let expected=serde_json::to_value(request).map_err(|_|Error::Integrity)?;
    if row.state!="sent" || row.method!="messages.send_file" || row.kind!="send_file" || row.client_id!=m.client_id
        || row.account_id!=m.scope.account || row.chat_id!=m.scope.chat || row.topic_id!=m.scope.topic
        || row.params!=expected["params"]
        || !row.result_message_ids.as_ref().is_some_and(|ids|ids.len()==1 && ids[0]==native.message()) {return Err(Error::Busy);}
    match evidence {
        RetirementEvidence::History(refs) if row.echo_message_id == Some(refs.message) => {
            check_history(conn, original, refs, native.message())
        }
        RetirementEvidence::Scheduled { .. } if row.echo_message_id.is_none() => {
            // The queue ID can equal a real History ID. Only a local echo for
            // this exact admission, or a reference to its staged path, can veto.
            let echo: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM message m JOIN conversation c ON c.id=m.conversation_id
                WHERE c.account_id=?1 AND c.chat_id=?2 AND m.message_id=?3)",
                params![m.scope.account,m.scope.chat,format!("local:{}",m.client_id)], |r|r.get(0)).map_err(|_|Error::Storage)?;
            if echo { return Err(Error::Busy); }
            check_no_cache(conn, original)
        }
        _ => Err(Error::Busy),
    }
}

fn check_no_cache(conn: &Connection, original: &NativeRetirement) -> Result<()> {
    let exists: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM media_file WHERE path=?1)",
        [original.identity().path().to_str()], |r| r.get(0)).map_err(|_| Error::Storage)?;
    if exists { return Err(Error::Busy); }
    Ok(())
}

fn check_history(conn: &Connection, original: &NativeRetirement, refs: &NativeCanonicalRefs,
    message: &str) -> Result<()> {
    let m = original.identity().manifest();
    let exact:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM message m JOIN conversation c ON c.id=m.conversation_id
        WHERE m.id=?1 AND c.id=?2 AND m.message_id=?3 AND m.direction='out' AND m.topic_id IS ?4
        AND c.account_id=?5 AND c.chat_id=?6 AND c.is_gone=0 AND m.media_json IS ?7)",
        params![refs.message,refs.conversation,message,m.scope.topic,m.scope.account,m.scope.chat,refs.media_json],|r|r.get(0)).map_err(|_|Error::Storage)?;
    if !exact {return Err(Error::Busy);}
    let Some(cache) = &refs.cache else { return check_no_cache(conn, original); };
    let cache_ok: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM media_file WHERE path=?1 AND account_id=?2 AND message_id=?3
        AND kind='full' AND media_kind IS ?4 AND bytes IS ?5 AND created_at=?6)",
        params![cache.path,cache.account,cache.message,cache.media_kind,cache.bytes,cache.created],|r|r.get(0)).map_err(|_|Error::Storage)?;
    if !cache_ok {return Err(Error::Busy);}Ok(())
}

pub(super) fn aliases(writer:&ExclusiveProof<'_>,original:&NativeRetirement,proof:&VerifiedStageBinding,
    observed_revision:&mut Option<i64>,mut live:impl FnMut(&str)->Result<()>)->Result<i64> {
    let (manifest,metadata)=super::super::verify::read_manifest_file(&proof.dir)?;
    if manifest!=*proof.manifest() {return Err(Error::StageChanged);}
    let metadata_id=super::super::fd::id(&metadata)?;
    let mut revision=None;let mut cursor:Option<Cursor>=None;
    loop {
        live("alias_page")?;proof.recheck_ready()?;proof.dir.bind(c"manifest.json",&metadata)?;
        let (current,rows)=writer.with_transaction(|scope|->Result<_> {
            let tx=scope.transaction();check(tx,original)?;
            let coverage=ch_db::managed_reference_coverage(tx).map_err(|_|Error::Storage)?;
            if !coverage.complete || coverage.dirty || coverage.blocked {return Err(Error::Busy);}
            let current:i64=tx.query_row("SELECT revision FROM managed_ref_clock WHERE singleton=1",[],|r|r.get(0)).map_err(|_|Error::Storage)?;
            if current<0 || revision.is_some_and(|old|old!=current) {return Err(Error::Busy);}
            let fields=[("consumer_kind",32),("consumer_key",4096),("column_name",128),("slot",4096),("path",4096)]
                .map(|(name,limit)|format!("CASE WHEN length(CAST({name} AS BLOB)) BETWEEN 1 AND {limit} THEN {name} END")).join(",");
            let filter=if cursor.is_some() {"WHERE (consumer_kind,consumer_key,column_name,slot)>(?1,?2,?3,?4)"} else {""};
            let sql=format!("SELECT {fields} FROM managed_ref {filter} ORDER BY consumer_kind,consumer_key,column_name,slot LIMIT 64");
            let mut statement=tx.prepare_cached(&sql).map_err(|_|Error::Storage)?;
            let params:Vec<&dyn rusqlite::ToSql>=cursor.as_ref().map(|key|key.iter().map(|v|v as &dyn rusqlite::ToSql).collect()).unwrap_or_default();
            let mut query=statement.query(params.as_slice()).map_err(|_|Error::Storage)?;let mut rows=Vec::new();
            while let Some(row)=query.next().map_err(|_|Error::Storage)? {
                let text=|i|->Result<String> {row.get::<_,Option<String>>(i).map_err(|_|Error::Busy)?.ok_or(Error::Busy)};
                rows.push(Reference {cursor:[text(0)?,text(1)?,text(2)?,text(3)?],path:text(4)?});
            }
            Ok((current,rows))
        }).map_err(proof_error)??;
        // Negative retry scheduling remembers the actual inspected page,
        // including a later alias veto; early metadata may predate backfill.
        revision=Some(current);*observed_revision=Some(current);if rows.is_empty() {break;}
        for entry in rows {
            live("alias_probe")?;
            if !owned(original,&entry)? {
                let first=target(&entry.path)?;let a=first.metadata().map_err(|_|Error::Busy)?;
                let bytes=proof.bytes.metadata()?;
                if (a.dev(),a.ino())==(bytes.dev(),bytes.ino()) || (a.dev(),a.ino())==(metadata_id.dev,metadata_id.ino) {return Err(Error::Busy);}
                let second=target(&entry.path)?;let b=second.metadata().map_err(|_|Error::Busy)?;
                if (a.dev(),a.ino())!=(b.dev(),b.ino()) {return Err(Error::Busy);}
            }
            cursor=Some(entry.cursor);
        }
    }
    proof.recheck_ready()?;proof.dir.bind(c"manifest.json",&metadata)?;
    live("aliases_checked")?;drop(metadata);revision.ok_or(Error::Busy)
}
fn target(path:&str)->Result<File> {
    super::super::fd::parts(std::path::Path::new(path)).map_err(|_|Error::Busy)?;
    let path=CString::new(path).map_err(|_|Error::Busy)?;
    // SAFETY: zero initialized syscall structure; CString/pointers stay alive.
    let mut how:libc::open_how=unsafe {std::mem::zeroed()};
    how.flags=(libc::O_PATH|libc::O_CLOEXEC) as u64;how.resolve=libc::RESOLVE_NO_MAGICLINKS|libc::RESOLVE_CACHED;
    let raw=unsafe {libc::syscall(libc::SYS_openat2,libc::AT_FDCWD,path.as_ptr(),&how,std::mem::size_of_val(&how))};
    if raw<0 {return Err(Error::Busy);}
    // SAFETY: successful syscall transfers exactly this owned descriptor.
    let file=unsafe {File::from_raw_fd(raw as i32)};
    if !file.metadata().map_err(|_|Error::Busy)?.is_file() {return Err(Error::Busy);}Ok(file)
}

pub(super) fn detach(conn:&Connection,original:&NativeRetirement)->Result<()> {
    check(conn,original)?;
    let evidence = evidence(original)?;
    if let RetirementEvidence::History(refs) = evidence {
        if own_media(original, refs)?
            && conn.execute("UPDATE message SET media_json=json_remove(media_json,'$.path') WHERE id=?1 AND media_json IS ?2",
                params![refs.message,refs.media_json]).map_err(|_|Error::Storage)?!=1 {return Err(Error::Busy);}
        if let Some(cache)=&refs.cache
            && !ch_db::delete_media_file(conn,&cache.path).map_err(|_|Error::Storage)? {return Err(Error::Busy);}
    }
    if !ch_db::delete_outbox(conn,evidence.outbox()).map_err(|_|Error::Storage)? {return Err(Error::Busy);}
    // Invoke the actual bounded trigger extraction/acknowledgement, before any
    // pending journal fence exists. No DTO rewrite, version or dirty-bit hint.
    let coverage=ch_db::backfill_managed_references(conn).map_err(|_|Error::Storage)?.coverage;
    if !coverage.complete || coverage.dirty || coverage.blocked {return Err(Error::Busy);}
    let remaining:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM managed_ref WHERE source_id=?1 OR path=?2)",
        params![original.id(),original.identity().path().to_str()],|r|r.get(0)).map_err(|_|Error::Storage)?;
    if remaining {return Err(Error::Busy);}Ok(())
}
