//! ADR0071 canonical original-chat admission and sealed ACK application.
//! No renderer values, generic Empty, or equal replacement row can grant entry.
use crate::{
    ingest::{Applied, Change, Ingest},
    runtime::{AccountStorageObservation, Core, RuntimeError},
};
use rusqlite::Connection;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

fn changed() -> RuntimeError {
    RuntimeError::Task("original history clear unavailable".into())
}

/// One coordinator shared by ordinary send admission, actual dispatch, and clear.
/// Its short mutex is never held across DB work or an await.
#[derive(Clone, Default)]
pub(crate) struct SendFence(Arc<Mutex<FenceMap>>);
type FenceMap = HashMap<(String, String), FenceState>;
#[derive(Default)]
struct FenceState {
    sends: usize,
    clear: bool,
}
pub(crate) struct SendLease {
    domain: SendFence,
    key: (String, String),
    clear: bool,
}
impl Drop for SendLease {
    fn drop(&mut self) {
        let mut map = self.domain.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(state) = map.get_mut(&self.key) {
            if self.clear {
                state.clear = false;
            } else {
                state.sends -= 1;
            }
            if !state.clear && state.sends == 0 {
                map.remove(&self.key);
            }
        }
    }
}
impl SendFence {
    pub(crate) fn same(&self, other: &Self) -> bool { Arc::ptr_eq(&self.0, &other.0) }
    pub(crate) fn idle(&self, account: &str, chat: &str) -> bool {
        let map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        map.get(&(account.into(), chat.into()))
            .is_none_or(|state| state.sends == 0 && !state.clear)
    }
    pub(crate) fn send(&self, account: &str, chat: &str) -> ch_db::Result<SendLease> {
        self.acquire(account, chat, false)
    }
    pub(crate) fn acquire(&self, account: &str, chat: &str, clear: bool) -> ch_db::Result<SendLease> {
        let key = (account.to_owned(), chat.to_owned());
        let mut map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let state = map.entry(key.clone()).or_default();
        if state.clear || (clear && state.sends > 0) {
            return Err(ch_db::Error::Invalid("ordinary chat work is busy".into()));
        }
        if clear {
            state.clear = true;
        } else {
            state.sends = state
                .sends
                .checked_add(1)
                .ok_or_else(|| ch_db::Error::Invalid("ordinary work capacity".into()))?;
        }
        Ok(SendLease {
            domain: self.clone(),
            key,
            clear,
        })
    }
}

/// Detached original observation issued only by Core's actual canonical reader.
/// Holds metadata only during human review, never a lock or filesystem lease.
#[derive(Clone)]
pub struct ClearHistoryConversation {
    storage: AccountStorageObservation,
    row: ch_db::ConversationRow,
    generation: ch_db::HistoryGeneration,
    fence: SendFence,
    ingest: std::sync::Weak<Mutex<Ingest>>,
}
impl ClearHistoryConversation {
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
            && ch_db::history_clear_preflight(&tx, self.row.id).is_ok()
            && self.send_work_is_idle();
        valid && tx.commit().is_ok()
    }

    pub(crate) fn send_work_is_idle(&self) -> bool {
        self.fence.idle(self.account_id(), self.chat_id())
    }
    pub(crate) fn uses_send_fence(&self, domain: &SendFence) -> bool {
        Arc::ptr_eq(&self.fence.0, &domain.0)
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
        ch_db::check_history_generation(conn, &self.generation)?;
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
            || !matches!(current.kind.as_str(), "dm" | "group")
        {
            return Err(changed());
        }
        Ok(())
    }
}
/// Nonclone same-original-chat guard. Move it into Host's actual clear task and
/// sealed ACK; dropping a UI waiter must never drop this actual owner's guard.
/// Acquire the existing App account lane, then real thread lock, then this guard.
pub struct ClearHistoryGuard {
    observation: ClearHistoryConversation,
    _lease: SendLease,
    ingest: std::sync::Weak<Mutex<Ingest>>,
}
impl ClearHistoryGuard {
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

    pub(crate) fn matches(&self, original: &ClearHistoryConversation) -> bool {
        Arc::ptr_eq(&self.observation.fence.0, &original.fence.0)
            && self.observation.storage == original.storage
            && self.observation.generation == original.generation
            && self.observation.row.id == original.row.id
    }
    pub(crate) fn check(
        &self,
        original: &ClearHistoryConversation,
        conn: &Connection,
    ) -> Result<(), RuntimeError> {
        if !self.matches(original) {
            return Err(changed());
        }
        original.check(conn)?;
        ch_db::history_clear_preflight(conn, original.row.id)?;
        Ok(())
    }
}
impl Ingest {
    pub(crate) fn ordinary_send_fence(&self) -> SendFence {
        self.send_fence.clone()
    }
}
impl Core {
    /// Capture the existing canonical target and first readiness check. Host must
    /// independently establish its original native read/proof/run authority.
    pub async fn capture_clear_history_conversation(
        &self,
        storage: &AccountStorageObservation,
        chat: &str,
    ) -> Result<ClearHistoryConversation, RuntimeError> {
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
                let row = ch_db::get_conversation(
                    ingest.db().conn(),
                    &storage.owner().account_id,
                    &chat,
                )?
                .ok_or_else(changed)?;
                let generation = ch_db::history_generation(ingest.db().conn(), row.id)?;
                let observation = ClearHistoryConversation {
                    storage,
                    row,
                    generation,
                    fence: ingest.ordinary_send_fence(),
                    ingest: writer,
                };
                observation.check(ingest.db().conn())?;
                let _ready = observation.fence.acquire(
                    observation.account_id(),
                    observation.chat_id(),
                    true,
                )?;
                ch_db::history_clear_preflight(ingest.db().conn(), observation.row.id)?;
                Ok(observation)
            })
            .await?
    }
    /// Recheck readiness after the exact Host review, before showing it as
    /// actionable. This holds no lock during human waiting and grants no ACK.
    pub async fn clear_history_is_ready(
        &self,
        original: &ClearHistoryConversation,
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
                    && ch_db::history_clear_preflight(ingest.db().conn(), original.row.id).is_ok())
            })
            .await?
    }
    /// Nonwaiting final admission, after the account lane and real thread lock.
    /// Busy sends remain untouched. Recheck under the original actual writer.
    pub async fn admit_clear_history(
        &self,
        original: &ClearHistoryConversation,
    ) -> Result<ClearHistoryGuard, RuntimeError> {
        let original = original.clone();
        let writer = Arc::downgrade(&self.ingest().shared_ingest());
        self.ingest()
            .with_ingest(move |ingest| {
                if !Arc::ptr_eq(&original.fence.0, &ingest.ordinary_send_fence().0) {
                    return Err(changed());
                }
                let lease =
                    original
                        .fence
                        .acquire(original.account_id(), original.chat_id(), true)?;
                let guard = ClearHistoryGuard {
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
    /// Consume the sole genuine zero-offset Host ACK. Failure is unknown/cache
    /// stale to the App; this never retries, recaptures, repairs, or undoes remote work.
    #[cfg(target_os = "linux")]
    pub async fn apply_clear_history_ack(
        &self,
        mut ack: crate::host::ClearHistoryAck,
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
        let bus = self.bus().clone();
        // Detach actual ownership from the caller; no dropped future aborts a DB
        // worker or releases the Host/ordinary-send guards before settlement.
        let (send, receive) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let result = async {
                if !ack.live() || !adopt() {
                    return Err(changed());
                }
                let binding = accounts
                    .storage_binding_for_observation(ack.observation.storage())
                    .await?;
                sink.with_ingest(move |ingest| {
                    let _held = (&ack.actual, &ack.thread, &ack.guard, &binding);
                    let authority = || -> Result<(), RuntimeError> {
                        if !ack.live()
                            || !adopt()
                            || binding.is_revoked()
                            || binding.observation() != *ack.observation.storage()
                            || !Arc::ptr_eq(
                                &ack.observation.fence.0,
                                &ingest.ordinary_send_fence().0,
                            )
                        {
                            return Err(changed());
                        }
                        ack.guard.check(&ack.observation, ingest.db().conn())
                    };
                    authority()?;
                    let tx = ingest.db().transaction()?;
                    authority()?;
                    let original = &ack.observation;
                    let removed = ch_db::clear_history_in_transaction(
                        &tx,
                        &original.generation,
                        ack.boundary_id(),
                    )?;
                    let latest = ch_db::latest_message(&tx, original.row.id)?;
                    let (at, kind, preview) = latest
                        .as_ref()
                        .map(|m| {
                            let (kind, preview) = crate::ingest::merge::preview_of(m);
                            (Some(m.sent_at), kind, preview)
                        })
                        .unwrap_or((None, None, None));
                    ch_db::set_conversation_last_message(
                        &tx,
                        original.row.id,
                        at,
                        kind.as_deref(),
                        preview.as_deref(),
                    )?;
                    // Generation intentionally advanced above; validate the original
                    // row/storage/run once more, without comparing old generation.
                    if !ack.live() || !adopt() || binding.is_revoked() {
                        return Err(changed());
                    }
                    original.check_identity(&tx)?;
                    tx.commit().map_err(ch_db::Error::from)?;
                    bus.publish_local(
                        "history_clear",
                        Applied {
                            account_id: original.account_id().into(),
                            event: "local.history_clear".into(),
                            changes: vec![
                                Change::MessagesDeleted {
                                    chat_id: original.chat_id().into(),
                                    message_ids: removed,
                                    tombstoned: false,
                                },
                                Change::ConversationUpserted {
                                    chat_id: original.chat_id().into(),
                                    created: false,
                                },
                            ],
                            dropped_paths: 0,
                        },
                    );
                    Ok(())
                })
                .await?
            }
            .await;
            let _ = send.send(result);
        });
        receive.await.map_err(|_| changed())?
    }
}

#[cfg(test)]
#[path = "clear_history_tests.rs"]
mod tests;
