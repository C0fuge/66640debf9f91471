//! Immutable descriptive native receipts. Never reconstructs active rows or IO grants.
use super::*;
use rusqlite::OptionalExtension;
#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct SentSnapshot {
    version:u8,
    id:i64,
    account_id:String,
    chat_id:Id,
    #[serde(deserialize_with="Deserialize::deserialize")]
    topic_id:Option<Id>,
    client_id:String,
    kind:OutboxKind,
    state:OutboxState,
    attempts:u32,
    #[serde(deserialize_with="Deserialize::deserialize")]
    next_attempt_at:Option<Millis>,
    #[serde(default, deserialize_with="present_schedule", skip_serializing_if="Option::is_none")]
    schedule_at:Option<Millis>,
    #[serde(deserialize_with="Deserialize::deserialize")]
    last_error:Option<ErrorObject>,
    #[serde(deserialize_with="Deserialize::deserialize")]
    echo_message_id:Option<i64>,
    #[serde(deserialize_with="Deserialize::deserialize")]
    result_message_ids:Option<Vec<Id>>,
    #[serde(deserialize_with="Deserialize::deserialize")]
    done_bytes:Option<i64>,
    #[serde(deserialize_with="Deserialize::deserialize")]
    total_bytes:Option<i64>,
    created_at:Millis,
    updated_at:Millis,
}
fn present_schedule<'de, D: serde::Deserializer<'de>>(deserializer: D)
    -> std::result::Result<Option<Millis>, D::Error> {
    Millis::deserialize(deserializer).map(Some)
}

impl SentSnapshot {
    #[cfg(target_os="linux")]
    fn capture(item:OutboxItem)->Self {Self {version:if item.schedule_at.is_some() {2} else {1},
        id:item.id,
        account_id:item.account_id,
        chat_id:item.chat_id,
        topic_id:item.topic_id,
        client_id:item.client_id,
        kind:item.kind,
        state:item.state,
        attempts:item.attempts,
        next_attempt_at:item.next_attempt_at,
        schedule_at:item.schedule_at,
        last_error:item.last_error,
        echo_message_id:item.echo_message_id,
        result_message_ids:item.result_message_ids,
        done_bytes:item.done_bytes,
        total_bytes:item.total_bytes,
        created_at:item.created_at,
        updated_at:item.updated_at,
    }}
    fn item(self)->OutboxItem {OutboxItem {
        id:self.id,
        account_id:self.account_id,
        chat_id:self.chat_id,
        topic_id:self.topic_id,
        client_id:self.client_id,
        kind:self.kind,
        state:self.state,
        attempts:self.attempts,
        next_attempt_at:self.next_attempt_at,schedule_at:self.schedule_at,
        retry_blocked:false,
        last_error:self.last_error,
        echo_message_id:self.echo_message_id,
        result_message_ids:self.result_message_ids,
        done_bytes:self.done_bytes,
        total_bytes:self.total_bytes,
        created_at:self.created_at,
        updated_at:self.updated_at,
    }}
}
pub(super) struct Receipt {pub(super) item:OutboxItem,pub(super) params:serde_json::Value,
    pub(super) plugin:String,pub(super) birth:i64}

pub(super) fn read(conn:&rusqlite::Connection,client:&str)->Result<Option<Receipt>> {
    // Indexed point lookup. Each text value is bounded in SQL before allocating.
    let raw=conn.query_row("SELECT CASE WHEN version=1
        AND length(CAST(fingerprint_json AS BLOB))<=65536 AND length(CAST(params_json AS BLOB))<=65536
        AND length(CAST(result_ids_json AS BLOB))<=65536 AND length(CAST(item_json AS BLOB))<=131072
        AND length(CAST(plugin_id AS BLOB))<=256 AND length(CAST(account_id AS BLOB))<=256
        AND length(CAST(chat_id AS BLOB))<=4096 AND coalesce(length(CAST(topic_id AS BLOB)),0)<=4096
        AND length(CAST(path AS BLOB))<=4096 AND length(response_digest)=64
        AND length(stage_id)=32 AND length(birth_nonce)=32 AND length(dispatch_nonce)=32 AND length(producer_nonce)=32
        THEN json_array(outbox_id,account_id,plugin_id,account_created_at,chat_id,topic_id,path,
          fingerprint_json,params_json,result_ids_json,response_digest,item_json,created_at,settled_at,stage_id)
        END FROM managed_sent_receipt WHERE client_id=?1",[client],|row|row.get::<_,Option<String>>(0))
        .optional().map_err(ch_db::Error::from)?;
    let Some(raw)=raw else {return Ok(None);};
    let values:serde_json::Value=serde_json::from_str(&raw.ok_or(OutboxError::AdmissionConflict)?)?;
    let string=|i:usize|values[i].as_str().ok_or(OutboxError::AdmissionConflict);
    let snapshot_value:serde_json::Value=serde_json::from_str(string(11)?)?;
    if !snapshot_value.is_object() {return Err(OutboxError::AdmissionConflict);}
    let snapshot:SentSnapshot=serde_json::from_value(snapshot_value)?;
    let version = snapshot.version;
    let item=snapshot.item();
    let params:serde_json::Value=serde_json::from_str(string(8)?)?;
    let ids:Vec<Id>=serde_json::from_str(string(9)?)?;
    let file: MessagesSendFileParams = serde_json::from_value(params.clone())?;
    match (version, file.schedule_at, item.schedule_at) {
        (1, None, None) => {}
        (2, Some(date), Some(ms)) if valid_text_schedule(date, 0) && ms == date.unix_millis()
            && item.echo_message_id.is_none() && string(2)? == "telegram"
            && ids.first().is_some_and(|id| scheduled_file_id(id)) => {}
        _ => return Err(OutboxError::AdmissionConflict),
    }
    let request = OutboxRequest::SendFile(file);
    request.validate()?;
    if item.state!=OutboxState::Sent || item.kind!=OutboxKind::SendFile || item.client_id!=client
        || Some(item.id)!=values[0].as_i64() || item.account_id!=string(1)? || item.chat_id.as_str()!=string(4)?
        || item.topic_id.as_deref()!=values[5].as_str() || item.result_message_ids.as_ref()!=Some(&ids)
        || ids.len()!=1 || ids[0].is_empty() || ids[0].len()>4096 || ids[0].starts_with("local:")
        || Some(item.created_at)!=values[12].as_i64() || Some(item.updated_at)!=values[13].as_i64()
        || request.params(&item.account_id,client)!=params || request.chat_id()!=&item.chat_id
        || request.topic_id()!=item.topic_id.as_ref() || params["path"].as_str()!=Some(string(6)?)
        || !string(10)?.bytes().all(|b|b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {return Err(OutboxError::AdmissionConflict);}
    #[cfg(target_os="linux")]
    {
        let identity=crate::managed_stage::StageIdentity::from_persisted_json(string(7)?)
            .map_err(|_|OutboxError::AdmissionConflict)?;
        let m=identity.manifest();
        if m.stage_id!=string(14)? || m.client_id!=client || m.scope.account!=item.account_id
            || m.scope.plugin!=string(2)? || Some(m.scope.account_created)!=values[3].as_i64()
            || identity.path().to_str()!=Some(string(6)?)
            || identity.request().map_err(|_|OutboxError::AdmissionConflict)?.params(&item.account_id,client)!=params
        {return Err(OutboxError::AdmissionConflict);}
    }
    #[cfg(not(target_os="linux"))]
    return Err(OutboxError::AdmissionConflict);
    #[cfg(target_os="linux")]
    {
        let plugin=string(2)?;
        if !ch_db::get_account(conn,&item.account_id)?.is_some_and(|owner|owner.plugin_id==plugin
            && Some(owner.created_at)==values[3].as_i64()) {return Err(OutboxError::AdmissionConflict);}
    }
    #[cfg(target_os="linux")]
    Ok(Some(Receipt {item,params,plugin:string(2)?.into(),birth:values[3].as_i64().ok_or(OutboxError::AdmissionConflict)?}))
}

/// Recent exact-thread queue confirmations remain readable after physical compaction.
#[cfg(target_os = "linux")]
pub(super) fn compacted_scheduled(conn: &rusqlite::Connection, account: &str, chat: &str,
    topic: Option<&str>) -> Result<Vec<OutboxItem>> {
    let mut query = conn.prepare_cached("SELECT h.client_id FROM managed_sent_receipt h
        JOIN account a ON a.account_id=h.account_id AND a.plugin_id=h.plugin_id AND a.created_at=h.account_created_at
        WHERE h.account_id=?1 AND h.chat_id=?2 AND h.topic_id IS ?3 AND h.plugin_id='telegram'
            AND json_type(h.item_json, '$.schedule_at')='integer'
            AND NOT EXISTS(SELECT 1 FROM outbox o WHERE o.client_id=h.client_id)
        ORDER BY h.outbox_id DESC LIMIT 128").map_err(ch_db::Error::from)?;
    let ids = query.query_map(rusqlite::params![account, chat, topic], |row| row.get::<_, String>(0))
        .map_err(ch_db::Error::from)?;
    let mut items = Vec::new();
    for id in ids {
        if let Some(receipt) = read(conn, &id.map_err(ch_db::Error::from)?)?
            && receipt.item.schedule_at.is_some()
        {
            items.push(receipt.item);
        }
    }
    Ok(items)
}

#[cfg(target_os="linux")]
pub(super) fn record(conn:&rusqlite::Connection,dispatch:i64,digest:&str,row:&OutboxRow)->Result<()> {
    let item=OutboxItem::from_row(row);
    if item.state!=OutboxState::Sent {return Ok(());}
    if let Some(existing)=read(conn,&row.client_id)? {
        let exact:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM managed_sent_receipt
            WHERE client_id=?1 AND dispatch_id=?2 AND response_digest=?3)",
            rusqlite::params![row.client_id,dispatch,digest],|r|r.get(0)).map_err(ch_db::Error::from)?;
        if !exact || existing.item!=item || existing.params!=row.params {return Err(OutboxError::AdmissionConflict);}
        return Ok(());
    }
    let snapshot=serde_json::to_string(&SentSnapshot::capture(item))?;
    let count=conn.execute("INSERT INTO managed_sent_receipt(client_id,outbox_id,source_id,stage_id,birth_nonce,
        dispatch_id,dispatch_nonce,producer_nonce,account_id,plugin_id,account_created_at,chat_id,topic_id,path,
        fingerprint_json,params_json,result_ids_json,response_digest,item_json,created_at,settled_at)
        SELECT s.client_id,o.id,s.id,s.stage_id,b.nonce,d.id,d.nonce,p.nonce,s.account_id,s.plugin_id,
        s.account_created_at,s.chat_id,s.topic_id,s.path,s.fingerprint_json,s.intent_json,d.result_ids_json,
        d.response_digest,?3,o.created_at,o.updated_at FROM managed_dispatch d
        JOIN managed_source s ON s.id=d.source_id JOIN managed_stage_publication b ON b.source_id=s.id
        JOIN managed_producer p ON p.id=d.producer_id JOIN outbox o ON o.id=d.outbox_id
        WHERE d.id=?1 AND d.response_digest=?2 AND o.client_id=?4 AND o.id=?5",
        rusqlite::params![dispatch,digest,snapshot,row.client_id,row.id]).map_err(ch_db::Error::from)?;
    if count!=1 || read(conn,&row.client_id)?.is_none() {return Err(OutboxError::AdmissionConflict);}
    Ok(())
}
