//! Durable local sticker admission evidence; no native payload or replay authority.
use crate::{Result,queries::opt};
use rusqlite::{Connection,params};

/// One immutable local intent and its current evidence.
#[derive(Clone,Debug)]
pub struct StickerSendRow {
    /// Local 32hex receipt identity, never a native client identifier.
    pub id:String,
    /// Exact account namespace, cascade-deleted with that owner.
    pub account_id:String,
    /// Caller-chosen local idempotence key.
    pub request_key:String,
    /// Hash of the original purpose proof.
    pub proof_hash:Vec<u8>,
    /// Hash of the complete immutable App intent.
    pub intent_hash:Vec<u8>,
    /// Original plugin identity.
    pub plugin_id:String,
    /// Original persisted account birth.
    pub account_created_at:i64,
    /// Bounded canonical destination incarnation snapshot.
    pub target_json:String,
    /// queued, sending, sent, refused or unknown.
    pub phase:String,
    /// Actual native ID only for a confirmed sent result.
    pub message_id:Option<String>,
    /// Static safe failure classification, never remote error text.
    pub error_code:Option<String>,
    /// Local admission time.
    pub created_at:i64,
    /// Last evidence transition time.
    pub updated_at:i64,
}
/// Exact point lookup. Missing evidence does not establish absence of an active admission.
pub fn get_sticker_send(conn:&Connection,account:&str,key:&str)->Result<Option<StickerSendRow>> {
    opt(conn,"SELECT id,account_id,request_key,proof_hash,intent_hash,plugin_id,account_created_at,target_json,phase,message_id,error_code,created_at,updated_at FROM sticker_send WHERE account_id=?1 AND request_key=?2",&[&account,&key],|r|Ok(StickerSendRow {
        id:r.get(0)?,account_id:r.get(1)?,request_key:r.get(2)?,proof_hash:r.get(3)?,intent_hash:r.get(4)?,plugin_id:r.get(5)?,account_created_at:r.get(6)?,target_json:r.get(7)?,phase:r.get(8)?,message_id:r.get(9)?,error_code:r.get(10)?,created_at:r.get(11)?,updated_at:r.get(12)?,
    }))
}
/// Insert a fresh queued intent inside the caller's genuine FULL transaction.
pub fn insert_sticker_send(conn:&Connection,row:&StickerSendRow)->Result<()> {
    conn.execute("INSERT INTO sticker_send(id,account_id,request_key,proof_hash,intent_hash,plugin_id,account_created_at,target_json,phase,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,'queued',?9,?9)",params![row.id,row.account_id,row.request_key,row.proof_hash,row.intent_hash,row.plugin_id,row.account_created_at,row.target_json,row.created_at])?;Ok(())
}
/// One exact phase transition; the caller supplies original identity and transaction fences.
pub fn transition_sticker_send(conn:&Connection,id:&str,from:&str,to:&str,message:Option<&str>,error:Option<&str>)->Result<bool> {
    Ok(conn.execute("UPDATE sticker_send SET phase=?3,message_id=?4,error_code=?5,updated_at=?6 WHERE id=?1 AND phase=?2",params![id,from,to,message,error,crate::now_millis()])?==1)
}
/// Cold recovery never dispatches: queued lacked a committed possible-send mark, sending is unknown.
pub fn recover_sticker_sends(conn:&Connection)->Result<()> {
    conn.execute("UPDATE sticker_send SET phase=CASE phase WHEN 'queued' THEN 'refused' ELSE 'unknown' END,error_code=CASE phase WHEN 'queued' THEN 'unavailable' ELSE 'outcomeUnknown' END,message_id=NULL,updated_at=?1 WHERE phase IN ('queued','sending')",[crate::now_millis()])?;Ok(())
}
