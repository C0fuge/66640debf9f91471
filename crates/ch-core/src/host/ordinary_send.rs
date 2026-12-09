//! The canonical ordinary-send fence at the last generic Host ingress.
//! Original actual holders survive timeout, caller loss and malformed late frames.
use super::*;

pub(super) struct Owners {
    pub(super) lease: Arc<crate::clear_history::SendLease>,
    pub(super) sign_out_work: Option<Arc<super::super::sign_out_fence::Work>>,
    pub(super) album: Option<Arc<crate::album_sends::Frame>>,
}

pub(super) struct Record {
    conn: Arc<Conn>,
    id: i64,
    method: &'static str,
    chat: Option<String>,
    deadline: Instant,
    cancel: CancellationToken,
    lease: Arc<crate::clear_history::SendLease>,
    _sign_out_work:Option<Arc<super::super::sign_out_fence::Work>>,
    album: Option<Arc<crate::album_sends::Frame>>,
    album_publication: Mutex<()>,
    published: AtomicBool,
    retained: AtomicBool,
    unknown: AtomicBool,
}
impl Record {
    pub(super) fn new(
        conn: Arc<Conn>,
        id: i64,
        method: &'static str,
        params: &Value,
        deadline: Instant,
        cancel: Option<&CancellationToken>,
        owners: Owners,
    ) -> Arc<Self> {
        let Owners { lease, sign_out_work, album } = owners;
        Arc::new(Self {
            conn,
            id,
            method,
            chat: params
                .get(if method == "messages.forward" {
                    "to_chat_id"
                } else {
                    "chat_id"
                })
                .and_then(Value::as_str)
                .map(str::to_owned),
            deadline,
            cancel: cancel.map_or_else(CancellationToken::new, CancellationToken::child_token),
            lease,
            _sign_out_work:sign_out_work,
            album,
            album_publication: Mutex::new(()),
            published: AtomicBool::new(false),
            retained: AtomicBool::new(false),
            unknown: AtomicBool::new(false),
        })
    }
    pub(super) fn retain(&self) {
        self.retained.store(true, Ordering::Release);
        self.cancel.cancel();
    }
    pub(super) fn queue(self: &Arc<Self>, frame: Vec<u8>) -> bool {
        // The publication observer drops after the first positive write. The
        // actual writer must independently retain all album sources to flush/drop.
        let actual: Arc<dyn Send + Sync> = if self.album.is_some() { self.clone() } else { self.lease.clone() };
        self.conn.send_owned_frame(frame, actual, self.clone())
    }
}
impl FramePublication for Record {
    fn publication_gate(&self) -> Option<&Mutex<()>> {
        self.album.as_ref().map(|_| &self.album_publication)
    }

    fn admit(&self) -> bool {
        let mut pending = self.conn.pending();
        let same=pending.get(&self.id).is_some_and(|p|p.method==self.method && matches!(&p.kind,PendingKind::OrdinarySend(record) if std::ptr::eq(record.as_ref(),self)));
        if same && !self.cancel.is_cancelled() && Instant::now() < self.deadline
            && self.album.as_ref().is_none_or(|album| album.can_publish())
        {
            return true;
        }
        let old = if same { pending.remove(&self.id) } else { None };
        drop(pending);
        self.conn.ordinary_sends().remove(&self.id);
        if let Some(old) = old {
            let _ = old.reply.send(Err(ErrorObject::new(
                ErrorCode::Cancelled,
                "ordinary send not published",
            )));
        }
        false
    }
    fn published(&self) {
        self.published.store(true, Ordering::Release);
    }
}
/// Validate the original method before the generic raw/typed projection can
/// release its actual holder. An echoed message must belong to its retained chat.
fn success(record: &Record, raw: &[u8]) -> bool {
    if let Some(album) = &record.album { return album.confirmed(raw); }
    use ch_protocol::methods::{MessageResult, MessagesResult, ScheduledSendNowResult};
    let Some(chat) = record.chat.as_deref() else {
        return false;
    };
    let matches_target = |message: &ch_protocol::dto::Message| message.chat_id == chat;
    match record.method {
        "messages.send" | "messages.send_file" | "stickers.send" | "gifs.send" | "polls.create" => {
            serde_json::from_slice::<MessageResult>(raw)
                .is_ok_and(|result| matches_target(&result.message))
        }
        "messages.send_album" | "messages.forward" => serde_json::from_slice::<MessagesResult>(raw)
            .is_ok_and(|result| result.messages.iter().all(matches_target)),
        // This frozen method returns Empty, with no echoed target. Correlation
        // to the original request retains its original dispatch target.
        "scheduled.send_now" => serde_json::from_slice::<ScheduledSendNowResult>(raw).is_ok(),
        _ => false,
    }
}
/// Observe original bytes before generic projection. True means a malformed or
/// retained late frame was privately handled. Genuine live ordinary responses
/// continue into the existing generic decoder after settlement is established.
pub(super) fn observe_response(conn: &Arc<Conn>, raw: &[u8]) -> bool {
    let Some(fields) = photo_raw::members(raw) else {
        return false;
    };
    let ids: std::collections::BTreeSet<_> = fields
        .iter()
        .filter(|(k, _)| k == "id")
        .filter_map(|(_, v)| photo_raw::id_candidate(v))
        .collect();
    let records: Vec<_> = {
        let work = conn.ordinary_sends();
        ids.iter().filter_map(|id| work.get(id).cloned()).collect()
    };
    if clear_history::independent_request(raw, &fields) {
        return false;
    }
    let mut handled = false;
    for record in records {
        let _publication = record.publication_gate().map(|gate| {
            gate.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
        });
        let checked = (|| {
            if !photo_raw::unique(raw) || fields.len() != 3 {
                return None;
            }
            let get = |key: &str| fields.iter().find(|(k, _)| k == key).map(|(_, v)| *v);
            if serde_json::from_slice::<String>(get("jsonrpc")?)
                .ok()?
                .as_str()
                != "2.0"
                || serde_json::from_slice::<i64>(get("id")?).ok()? != record.id
            {
                return None;
            }
            if let Some(error) = get("error") {
                let error_fields = photo_raw::members(error)?;
                let numeric = serde_json::from_slice::<i64>(
                    error_fields.iter().find(|(k, _)| k == "code")?.1,
                )
                .ok()?;
                let error: ErrorObject = serde_json::from_slice(error).ok()?;
                let data = photo_raw::members(error_fields.iter().find(|(k, _)| k == "data")?.1)?;
                let code: ErrorCode =
                    serde_json::from_slice(data.iter().find(|(k, _)| k == "code")?.1).ok()?;
                if !code.is_known() || code != error.code() || numeric != code.numeric() {
                    return None;
                }
                // Native may finish the SDK waiter while MTProto still owns
                // this request. Generic errors carry no request-local drain
                // certificate, regardless of optional reason/outcome strings.
                Some(true)
            } else {
                let result = get("result")?;
                photo_raw::members(result)?;
                success(&record, result).then_some(false)
            }
        })();
        let mut pending = conn.pending();
        let same=pending.get(&record.id).is_some_and(|p|p.method==record.method && matches!(&p.kind,PendingKind::OrdinarySend(actual) if Arc::ptr_eq(actual,&record)));
        let correlated = record.published.load(Ordering::Acquire)
            && (same
                || (!pending.contains_key(&record.id) && record.retained.load(Ordering::Acquire)));
        if correlated && let Some(unknown) = checked {
            record.unknown.fetch_or(unknown, Ordering::AcqRel);
            if unknown {
                record.retain();
            }
            if !record.unknown.load(Ordering::Acquire) {
                conn.ordinary_sends().remove(&record.id);
            }
            // Waiter errors and revoked adoption cannot certify original work
            // completion. Retain this process until all actual workers drain.
            if !same {
                handled = true;
            }
        } else {
            record.unknown.store(true, Ordering::Release);
            if same && let Some(old) = pending.remove(&record.id) {
                let _ = old.reply.send(Err(ErrorObject::new(
                    ErrorCode::Internal,
                    "ordinary send outcome unknown",
                )));
            }
            record.retain();
            conn.send_cancel(record.id);
            handled = true;
        }
    }
    handled
}
