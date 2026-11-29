//! Bounded descriptive canonical slots captured by actual native settlement.
use super::*;
use rusqlite::OptionalExtension;

#[derive(serde::Serialize)]
pub(crate) struct NativeCanonicalRefs {
    pub(crate) outbox:i64,pub(crate) message:i64,pub(crate) conversation:i64,
    pub(crate) media_json:Option<String>,pub(crate) cache:Option<NativeOwnedCache>,
}
#[derive(serde::Serialize)]
pub(crate) struct NativeOwnedCache {
    pub(crate) path:String,pub(crate) account:String,pub(crate) message:i64,
    pub(crate) media_kind:Option<String>,pub(crate) bytes:Option<i64>,pub(crate) created:i64,
}
impl std::fmt::Debug for NativeCanonicalRefs {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {f.write_str("NativeCanonicalRefs { .. }")}
}
// Only descriptive data. This function cannot make a native observation,
// Source, reader, exemption grant or FileClosed; the actual callback joins it
// with the original producer promise and known FULL result separately.
pub(super) fn capture(conn:&rusqlite::Connection,row:&OutboxRow,native:&str)->Result<Option<NativeCanonicalRefs>> {
    let Some(message)=row.echo_message_id else {return Ok(None);};
    let raw:Option<Option<String>>=conn.query_row("SELECT CASE
        WHEN coalesce(length(CAST(m.media_json AS BLOB)),0)<=65536
        THEN json_array(m.id,c.id,m.media_json) END
        FROM message m JOIN conversation c ON c.id=m.conversation_id
        WHERE m.id=?1 AND m.message_id=?2 AND m.direction='out' AND m.topic_id IS ?3
          AND c.account_id=?4 AND c.chat_id=?5 AND c.is_gone=0",
        rusqlite::params![message,native,row.topic_id,row.account_id,row.chat_id],|r|r.get(0))
        .optional().map_err(ch_db::Error::from)?;
    let Some(raw)=raw.flatten() else {return Ok(None);};
    let values:serde_json::Value=serde_json::from_str(&raw)?;
    let media_json=values[2].as_str().map(str::to_owned);
    let path=row.params["path"].as_str().ok_or(OutboxError::AdmissionConflict)?;
    let own_media=media_json.as_deref().and_then(|raw|serde_json::from_str::<ch_protocol::dto::Media>(raw).ok())
        .is_some_and(|media|media.path.as_deref()==Some(path));
    let cache=if own_media {cache(conn,path,row,message)?} else {None};
    Ok(Some(NativeCanonicalRefs {outbox:row.id,message,conversation:values[1].as_i64().ok_or(OutboxError::AdmissionConflict)?,media_json,cache}))
}
fn cache(conn:&rusqlite::Connection,path:&str,row:&OutboxRow,message:i64)->Result<Option<NativeOwnedCache>> {
    let raw:Option<Option<String>>=conn.query_row("SELECT CASE WHEN length(CAST(account_id AS BLOB))<=256
        AND coalesce(length(CAST(media_kind AS BLOB)),0)<=32 THEN json_array(account_id,message_id,media_kind,bytes,created_at) END
        FROM media_file WHERE path=?1 AND account_id=?2 AND message_id=?3 AND kind='full'",
        rusqlite::params![path,row.account_id,message],|r|r.get(0)).optional().map_err(ch_db::Error::from)?;
    let Some(raw)=raw.flatten() else {return Ok(None);};
    let values:serde_json::Value=serde_json::from_str(&raw)?;
    Ok(Some(NativeOwnedCache {path:path.into(),account:values[0].as_str().ok_or(OutboxError::AdmissionConflict)?.into(),message,
        media_kind:values[2].as_str().map(str::to_owned),bytes:values[3].as_i64(),
        created:values[4].as_i64().ok_or(OutboxError::AdmissionConflict)?}))
}

impl NativeCanonicalRefs {
    pub(super) fn consistent(&self,identity:&crate::managed_stage::StageIdentity)->bool {
        if self.outbox<=0 || self.message<=0 || self.conversation<=0 {return false;}
        let media=match self.media_json.as_deref() {
            None=>None,
            Some(raw) if raw.len()<=65536 && raw.trim_start().starts_with('{')=>match serde_json::from_str::<ch_protocol::dto::Media>(raw) {
                Ok(media)=>Some(media),Err(_)=>return false,
            },
            _=>return false,
        };
        self.cache.as_ref().is_none_or(|cache|identity.path().to_str()==Some(cache.path.as_str())
            && cache.account==identity.manifest().scope.account && cache.message==self.message && cache.created>=0
            && cache.bytes.is_none_or(|bytes|bytes>=0)
            && media.as_ref().is_some_and(|media|media.path.as_deref()==Some(cache.path.as_str())
                && cache.media_kind.as_deref()==Some(media.kind.as_str())))
    }
}
