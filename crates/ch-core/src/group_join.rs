//! Conditional ordinary new-chat ingestion for the sealed Host ADR0070 path.
//! No caller DTO, chat ID, synthetic Thread or generic RPC result grants entry.
use std::sync::Arc;
use crate::{host::{JoinOrigin,JoinedGroupObservation},runtime::{Core,RuntimeError}};
use tokio_util::sync::CancellationToken;

/// Opaque exact inserted row. Holds no job/lease/FD; a receipt may retain it for
/// Open. It cannot be serialized, cloned, recaptured or replaced by an equal row.
pub struct JoinedGroupRow {
    origin: JoinOrigin,
    chat_id: String,
    row: crate::ingest::joined_group::InsertedRow,
}
impl JoinedGroupRow {
    /// Original routing account, never a display label.
    pub fn account_id(&self)->&str {self.origin.account_id()}
    /// Exact routing chat, never a display label or new joining authority.
    pub fn chat_id(&self)->&str {&self.chat_id}
}
fn changed()->RuntimeError {RuntimeError::Task("original new group unavailable".into())}

impl Core {
    /// Optional pre-import collision read. App maps a known collision to an
    /// unavailable review. This grants no insertion permission; the writer
    /// repeats the absence check transactionally after final/read settlement.
    pub async fn group_join_target_is_absent(&self,review:&crate::host::JoinReview)->Result<bool,RuntimeError> {
        if !review.origin().live() || std::time::Instant::now()>=review.expires_at() || !review.preview().can_join {return Ok(false);}
        let Some(chat)=review.preview().chat_id.clone() else {return Ok(false);};
        let owner=review.origin().storage().clone();let account=review.origin().account_id().to_owned();
        let absent=self.ingest().with_ingest(move|ingest| {
            owner.check(ingest.db().conn()).is_ok()
                && ch_db::get_account(ingest.db().conn(),&account).ok().flatten().is_some_and(|row|row.enabled)
                && ch_db::get_conversation(ingest.db().conn(),&account,&chat).ok().is_some_and(|row|row.is_none())
        }).await?;
        Ok(absent && review.origin().live() && std::time::Instant::now()<review.expires_at())
    }

    /// Caller already holds its existing settings4/account lane, then acquired
    /// the real whole-thread guard for this new ID (in that order). The sealed
    /// observation retains BOTH guards from read_joined_group. `adopt` only
    /// vetoes adoption; it cannot grant owner/read/row authority. Move the same
    /// App attempt/deadline/owner predicate here, never a synthetic replacement.
    /// A lost caller vetoes adoption while the SAME owned DB worker drains.
    pub async fn ingest_joined_group(&self,mut observed:JoinedGroupObservation,adopt:Arc<dyn Fn()->bool+Send+Sync>)->Result<JoinedGroupRow,RuntimeError> {
        struct Caller(CancellationToken);
        impl Drop for Caller {fn drop(&mut self) {self.0.cancel();}}
        let cancel=observed.cancel.child_token();let _caller=Caller(cancel.clone());
        observed.cancel=cancel;
        let accounts=self.accounts().clone();let sink=self.ingest().clone();let bus=self.bus().clone();
        let (send,receive)=tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let result=async {
                if !observed.live() || !adopt() {return Err(changed());}
                let binding=accounts.storage_binding_for_observation(observed.storage()).await?;
                if !observed.live() || !adopt() {return Err(changed());}
                sink.with_ingest(move|ingest| {
                    // These SAME actual original guards live in this counted
                    // writer through commit/error even if every waiter drops.
                    let _held=(&observed.actual,&observed.thread,&binding);
                    let (applied,row)=ingest.apply_joined_group_owned(&observed,&binding,adopt.as_ref()).map_err(|_|changed())?;
                    bus.publish_local("group_join",applied);
                    if !observed.live() || !adopt() {return Err(changed());}
                    Ok(JoinedGroupRow {chat_id:observed.conversation.id,origin:observed.origin,row})
                }).await?
            }.await;
            let _=send.send(result);
        });
        receive.await.map_err(|_|changed())?
    }

    /// Check the exact original row immediately before the normal Open route,
    /// while holding account lane then the same real whole-thread coordination.
    /// This never captures a replacement row and performs no local/remote write,
    /// read receipt, selection change, message, repair or joining.
    pub async fn joined_group_row_is_current(&self,row:&JoinedGroupRow)->Result<bool,RuntimeError> {
        if !row.origin.live() {return Ok(false);}
        let owner=row.origin.storage().clone();
        let account=row.account_id().to_owned();let chat=row.chat_id.clone();
        let id=row.row.id;let born=row.row.born;let kind=row.row.kind.clone();
        let valid=self.ingest().with_ingest(move|ingest| {
            owner.check(ingest.db().conn()).is_ok()
                && ch_db::get_account(ingest.db().conn(),&account).ok().flatten().is_some_and(|row|row.enabled)
                && ch_db::get_conversation_by_id(ingest.db().conn(),id).ok().flatten().is_some_and(|row|
                    row.account_id==account && row.chat_id==chat && row.created_at==born && row.kind==kind && !row.is_gone)
        }).await?;
        Ok(valid && row.origin.live())
    }
}
