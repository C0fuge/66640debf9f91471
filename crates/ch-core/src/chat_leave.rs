//! ADR0074 original chat identity and non-destructive leave admission.
//! No renderer values, generic Empty, or equal replacement row can grant entry.
use crate::clear_history::{SendFence, SendLease};
use crate::{
    ingest::Ingest,
    runtime::{AccountStorageObservation, Core, RuntimeError},
};
use rusqlite::Connection;
use std::sync::{Arc, Mutex};

fn changed() -> RuntimeError {
    RuntimeError::Task("original chat leave unavailable".into())
}

// A leave does not depend on cached message identifiers or clear watermarks.
// Only existing unresolved outgoing work and unsupported topic scope can veto it.
fn ready(conn: &Connection, row: &ch_db::ConversationRow) -> Result<(), RuntimeError> {
    let busy: bool = conn.query_row("SELECT
      EXISTS(SELECT 1 FROM outbox WHERE account_id=?1 AND chat_id=?2 AND state NOT IN ('sent','cancelled'))
      OR EXISTS(SELECT 1 FROM sticker_send WHERE account_id=?1 AND (json_extract(target_json,'$.chat.remote') IS NULL OR json_extract(target_json,'$.chat.remote')=?2) AND phase IN ('queued','sending','unknown'))
      OR EXISTS(SELECT 1 FROM topic WHERE conversation_id=?3)
      OR EXISTS(SELECT 1 FROM message WHERE conversation_id=?3 AND topic_id IS NOT NULL)
      OR EXISTS(SELECT 1 FROM message WHERE conversation_id=?3 AND is_scheduled=0 AND message_id LIKE 'local:%')",
      rusqlite::params![row.account_id,row.chat_id,row.id], |value| value.get(0))
      .map_err(ch_db::Error::from)?;
    if busy { Err(changed()) } else { Ok(()) }
}

/// Detached original observation issued only by Core's actual canonical reader.
/// Holds metadata only during human review, never a lock or filesystem lease.
#[derive(Clone)]
pub struct ChatLeaveConversation {
    storage: AccountStorageObservation,
    row: ch_db::ConversationRow,
    fence: SendFence,
    ingest: std::sync::Weak<Mutex<Ingest>>,
}
impl ChatLeaveConversation {
    /// Original read-result readiness veto, without retaining a human-wait lock.
    /// An actual send may settle while the native Get is pending yet leave a
    /// queued/unknown journal record. Idle sender metadata alone is insufficient.
    pub(crate) fn review_check(&self) -> bool {
        let Some(ingest) = self.ingest.upgrade() else {
            return false;
        };
        let Ok(ingest) = ingest.try_lock() else {
            return false;
        };
        let conn = ingest.db().conn();
        if !conn.is_autocommit() || !self.send_work_is_idle() {
            return false;
        }
        let Ok(tx) = conn.unchecked_transaction() else {
            return false;
        };
        let valid = self.uses_send_fence(&ingest.ordinary_send_fence())
            && self.check(&tx).is_ok()
            && ready(&tx, &self.row).is_ok()
            && self.send_work_is_idle();
        valid && tx.commit().is_ok()
    }

    pub(crate) fn send_work_is_idle(&self) -> bool {
        self.fence.idle(self.account_id(), self.chat_id())
    }
    pub(crate) fn uses_send_fence(&self, domain: &SendFence) -> bool {
        self.fence.same(domain)
    }
    pub(crate) fn storage(&self) -> &AccountStorageObservation {
        &self.storage
    }
    pub(crate) fn account_id(&self) -> &str {
        &self.row.account_id
    }
    pub(crate) fn chat_id(&self) -> &str {
        &self.row.chat_id
    }
    pub(crate) fn kind(&self) -> &str {
        &self.row.kind
    }
    pub(crate) fn check(&self, conn: &Connection) -> Result<(), RuntimeError> {
        self.check_identity(conn)?;
        Ok(())
    }
    fn check_identity(&self, conn: &Connection) -> Result<(), RuntimeError> {
        self.storage.check(conn)?;
        let owner = self.storage.owner();
        let account = ch_db::get_account(conn, &owner.account_id)?.ok_or_else(changed)?;
        let current = ch_db::get_conversation(conn, &self.row.account_id, &self.row.chat_id)?
            .ok_or_else(changed)?;
        if !account.enabled
            || account.me_user_id.is_none()
            || account.me_user_id != owner.me_user_id
            || current.id != self.row.id
            || current.created_at != self.row.created_at
            || current.kind != self.row.kind
            || current.is_gone
            || current.is_self_chat
            || current.is_forum == Some(true)
            || current.parent_chat_id.is_some()
            || !matches!(current.kind.as_str(), "group" | "channel")
        {
            return Err(changed());
        }
        Ok(())
    }
}
/// Nonclone same-original-chat guard. Move it into Host's actual leave task and
/// sealed ACK; dropping a UI waiter must never drop this actual owner's guard.
/// Acquire the existing App account lane, then real thread lock, then this guard.
pub struct ChatLeaveGuard {
    observation: ChatLeaveConversation,
    _lease: SendLease,
    ingest: std::sync::Weak<Mutex<Ingest>>,
}
impl ChatLeaveGuard {
    /// Original Host zero-byte publication veto, never an authority capture.
    /// try_lock makes the Host->Ingest edge nonwaiting (the reverse path may
    /// already hold Ingest). No filesystem work or send admission occurs here.
    pub(crate) fn publication_check(&self) -> bool {
        let Some(ingest) = self.ingest.upgrade() else {
            return false;
        };
        let Ok(ingest) = ingest.try_lock() else {
            return false;
        };
        let conn = ingest.db().conn();
        if !conn.is_autocommit() {
            return false;
        }
        let Ok(tx) = conn.unchecked_transaction() else {
            return false;
        };
        let valid = self.check(&self.observation, &tx).is_ok();
        valid && tx.commit().is_ok()
    }

    pub(crate) fn matches(&self, original: &ChatLeaveConversation) -> bool {
        self.observation.fence.same(&original.fence)
            && self.observation.storage == original.storage
            && self.observation.row.id == original.row.id
    }
    pub(crate) fn check(
        &self,
        original: &ChatLeaveConversation,
        conn: &Connection,
    ) -> Result<(), RuntimeError> {
        if !self.matches(original) {
            return Err(changed());
        }
        original.check(conn)?;
        ready(conn, &original.row)?;
        Ok(())
    }
}
impl Core {
    /// Capture the existing canonical target and first readiness check. Host must
    /// independently establish its original native read/proof/run authority.
    pub async fn capture_chat_leave_conversation(
        &self,
        storage: &AccountStorageObservation,
        chat: &str,
    ) -> Result<ChatLeaveConversation, RuntimeError> {
        #[cfg(target_os = "linux")]
        if !self.accounts().owns_storage_observation(storage) {
            return Err(changed());
        }
        let storage = storage.clone();
        let chat = chat.to_owned();
        let writer = Arc::downgrade(&self.ingest().shared_ingest());
        self.ingest()
            .with_ingest(move |ingest| {
                storage.check(ingest.db().conn())?;
                if !ch_protocol::chat_leave::canonical_chat_id(&chat) {
                    return Err(changed());
                }
                let row = ch_db::get_conversation(
                    ingest.db().conn(),
                    &storage.owner().account_id,
                    &chat,
                )?
                .ok_or_else(changed)?;
                let observation = ChatLeaveConversation {
                    storage,
                    row,
                    fence: ingest.ordinary_send_fence(),
                    ingest: writer,
                };
                observation.check(ingest.db().conn())?;
                let _ready = observation.fence.acquire(
                    observation.account_id(),
                    observation.chat_id(),
                    true,
                )?;
                ready(ingest.db().conn(), &observation.row)?;
                Ok(observation)
            })
            .await?
    }
    /// Recheck readiness after the exact Host review, before showing it as
    /// actionable. This holds no lock during human waiting and grants no ACK.
    pub async fn chat_leave_is_ready(
        &self,
        original: &ChatLeaveConversation,
    ) -> Result<bool, RuntimeError> {
        let original = original.clone();
        self.ingest()
            .with_ingest(move |ingest| {
                if !original.uses_send_fence(&ingest.ordinary_send_fence()) {
                    return Ok(false);
                }
                let Ok(_ready) =
                    original
                        .fence
                        .acquire(original.account_id(), original.chat_id(), true)
                else {
                    return Ok(false);
                };
                Ok(original.check(ingest.db().conn()).is_ok()
                    && ready(ingest.db().conn(), &original.row).is_ok())
            })
            .await?
    }
    /// Nonwaiting final admission, after the account lane and real thread lock.
    /// Busy sends remain untouched. Recheck under the original actual writer.
    pub async fn admit_chat_leave(
        &self,
        original: &ChatLeaveConversation,
    ) -> Result<ChatLeaveGuard, RuntimeError> {
        let original = original.clone();
        let writer = Arc::downgrade(&self.ingest().shared_ingest());
        self.ingest()
            .with_ingest(move |ingest| {
                if !original.fence.same(&ingest.ordinary_send_fence()) {
                    return Err(changed());
                }
                let lease =
                    original
                        .fence
                        .acquire(original.account_id(), original.chat_id(), true)?;
                let guard = ChatLeaveGuard {
                    observation: original.clone(),
                    _lease: lease,
                    ingest: writer,
                };
                let tx = ingest.db().transaction()?;
                guard.check(&original, &tx)?;
                tx.commit().map_err(ch_db::Error::from)?;
                Ok(guard)
            })
            .await?
    }
    /// Revalidate the exact original row while retaining the genuine ACK's
    /// actual job/thread guards. A leave acknowledgement never mutates cache.
    #[cfg(target_os = "linux")]
    pub async fn complete_chat_leave_ack(
        &self,
        mut ack: crate::host::ChatLeaveAck,
        adopt: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<(), RuntimeError> {
        struct Caller(tokio_util::sync::CancellationToken);
        impl Drop for Caller {
            fn drop(&mut self) {
                self.0.cancel();
            }
        }
        let cancel = ack.cancel.child_token();
        let _caller = Caller(cancel.clone());
        ack.cancel = cancel;
        let accounts = self.accounts().clone();
        let sink = self.ingest().clone();
        let (send, receive) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let result = async {
                if !ack.is_current() || !adopt() {
                    return Err(changed());
                }
                let binding = accounts
                    .storage_binding_for_observation(ack.observation.storage())
                    .await?;
                sink.with_ingest(move |ingest| {
                    let _held = (&ack.actual, &ack.thread, &ack.guard, &binding);
                    if !ack.is_current()
                        || !adopt()
                        || binding.is_revoked()
                        || binding.observation() != *ack.observation.storage()
                        || !ack
                            .observation
                            .uses_send_fence(&ingest.ordinary_send_fence())
                    {
                        return Err(changed());
                    }
                    ack.guard.check(&ack.observation, ingest.db().conn())
                })
                .await?
            }
            .await;
            let _ = send.send(result);
        });
        receive.await.map_err(|_| changed())?
    }
}
