//! Conditional ordinary new-chat ingestion for the sealed Host ADR0069 path.
//! No caller DTO, chat ID, synthetic Thread or generic RPC result grants entry.
use std::sync::Arc;
use crate::{host::{CreationOrigin,NewGroupObservation},runtime::{Core,RuntimeError}};
use tokio_util::sync::CancellationToken;

/// Opaque exact inserted row. Holds no job/lease/FD; a receipt may retain it for
/// Open. It cannot be serialized, cloned, recaptured or replaced by an equal row.
pub struct CreatedGroupRow {
    origin: CreationOrigin,
    chat_id: String,
    row: crate::ingest::created_group::InsertedRow,
}
impl CreatedGroupRow {
    /// Original routing account, never a display label.
    pub fn account_id(&self)->&str {self.origin.account_id()}
    /// Exact routing chat, never a display label or new creation authority.
    pub fn chat_id(&self)->&str {&self.chat_id}
}
fn changed()->RuntimeError {RuntimeError::Task("original new group unavailable".into())}

impl Core {
    /// Caller already holds its existing settings4/account lane, then acquired
    /// the real whole-thread guard for this new ID (in that order). The sealed
    /// observation retains BOTH guards from read_created_group. `adopt` only
    /// vetoes adoption; it cannot grant owner/read/row authority. Move the same
    /// App attempt/deadline/owner predicate here, never a synthetic replacement.
    /// A lost caller vetoes adoption while the SAME owned DB worker drains.
    pub async fn ingest_created_group(&self,mut observed:NewGroupObservation,adopt:Arc<dyn Fn()->bool+Send+Sync>)->Result<CreatedGroupRow,RuntimeError> {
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
                    let (applied,row)=ingest.apply_created_group_owned(&observed,&binding,adopt.as_ref()).map_err(|_|changed())?;
                    bus.publish_local("group_creation",applied);
                    if !observed.live() || !adopt() {return Err(changed());}
                    Ok(CreatedGroupRow {chat_id:observed.conversation.id,origin:observed.origin,row})
                }).await?
            }.await;
            let _=send.send(result);
        });
        receive.await.map_err(|_|changed())?
    }

    /// Check the exact original row immediately before the normal Open route,
    /// while holding account lane then the same real whole-thread coordination.
    /// This never captures a replacement row and performs no local/remote write,
    /// read receipt, selection change, message, repair or creation.
    pub async fn created_group_row_is_current(&self,row:&CreatedGroupRow)->Result<bool,RuntimeError> {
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
