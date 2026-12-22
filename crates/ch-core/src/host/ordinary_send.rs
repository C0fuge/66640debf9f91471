//! The canonical ordinary-send fence at the last generic Host ingress.
//! Original actual holders survive timeout, caller loss and malformed late frames.
use super::*;
use crate::{outbox::ScheduledTextFrame, runtime::{forward_publication::ForwardPublication, read_receipts::ReadFrame, unread_attention::AttentionFrame}};

pub(super) struct Owners {
    pub(super) lease: Arc<crate::clear_history::SendLease>,
    pub(super) sign_out_work: Option<Arc<super::super::sign_out_fence::Work>>,
    pub(super) album: Option<Arc<crate::album_sends::Frame>>,
    pub(super) receipt: Option<(Arc<ReadFrame>, Arc<Registry>)>,
    pub(super) forward: Option<Arc<ForwardPublication>>,
    pub(super) scheduled: Option<Arc<ScheduledTextFrame>>,
    pub(super) attention: Option<(Arc<AttentionFrame>, Arc<Registry>)>,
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
    receipt: Option<(Arc<ReadFrame>, Arc<Registry>)>,
    forward: Option<Arc<ForwardPublication>>,
    scheduled: Option<Arc<ScheduledTextFrame>>,
    attention: Option<(Arc<AttentionFrame>, Arc<Registry>)>,
    publication: Mutex<()>,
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
        let Owners { lease, sign_out_work, album, receipt, forward, scheduled, attention } = owners;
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
            receipt,
            forward,
            scheduled,
            attention,
            publication: Mutex::new(()),
            published: AtomicBool::new(false),
            retained: AtomicBool::new(false),
            unknown: AtomicBool::new(false),
        })
    }
    fn is_pending(&self, pending: &HashMap<i64, Pending>) -> bool {
        pending.get(&self.id).is_some_and(|p| {
            p.method == self.method
                && matches!(&p.kind, PendingKind::OrdinarySend(record) if std::ptr::eq(record.as_ref(), self))
        })
    }

    pub(super) fn requires_raw_reply(&self) -> bool {
        self.scheduled.is_some() || self.attention.is_some()
            || self.album.as_ref().is_some_and(|album| album.is_scheduled())
            || self.forward.as_ref().is_some_and(|frame| frame.requires_raw_reply())
    }

    pub(super) fn can_request_cancel(&self) -> bool {
        !self.requires_raw_reply() || self.published.load(Ordering::Acquire)
    }

    pub(super) fn is_service_pin(&self) -> bool {
        self.forward.as_ref().is_some_and(|frame| frame.is_service_pin())
    }

    pub(super) fn expire(&self) {
        if self.is_service_pin() {
            self.cancel.cancel();
            self.conn.ordinary_sends().remove(&self.id);
        } else {
            self.retain();
        }
    }

    pub(super) fn retain(&self) {
        self.retained.store(true, Ordering::Release);
        self.cancel.cancel();
    }
    pub(super) fn queue(self: &Arc<Self>, frame: Vec<u8>) -> bool {
        // The publication observer drops after the first positive write. The
        // actual writer retains special-operation owners through flush/drop.
        let actual: Arc<dyn Send + Sync> =
            if self.album.is_some() || self.receipt.is_some() || self.forward.is_some() || self.requires_raw_reply() {
                self.clone()
            } else {
                self.lease.clone()
            };
        self.conn.send_owned_frame(frame, actual, self.clone())
    }
}

/// A terminal read refusal needs an unambiguous original numeric correlation.
/// Duplicate result/body fields can deny adoption without turning it into a
/// mutation of uncertain delivery. Ambiguous IDs remain bounded by the deadline.
fn pin_read_correlated(fields: &[(String, &[u8])], id: i64) -> bool {
    let unique = |key: &str| {
        let mut entries = fields.iter().filter(|(name, _)| name == key);
        let (_, value) = entries.next()?;
        entries.next().is_none().then_some(*value)
    };
    unique("jsonrpc").is_some_and(|value| serde_json::from_slice::<String>(value).is_ok_and(|value| value == "2.0"))
        && unique("id").is_some_and(|value| serde_json::from_slice::<i64>(value).ok() == Some(id))
        && fields.iter().any(|(key, _)| matches!(key.as_str(), "result" | "error"))
        && fields.iter().all(|(key, _)| matches!(key.as_str(), "jsonrpc" | "id" | "result" | "error"))
}
impl FramePublication for Record {
    fn publication_gate(&self) -> Option<&Mutex<()>> {
        // Even an ordinary reply can reach the reader before the first positive
        // write returns. Both sides must observe publication under the same gate.
        Some(&self.publication)
    }

    fn read_receipt(&self) -> Option<(&ReadFrame, &Registry)> {
        self.receipt.as_ref().map(|(receipt, registry)| (receipt.as_ref(), registry.as_ref()))
    }

    fn forward_publication(&self) -> Option<&ForwardPublication> {
        self.forward.as_deref()
    }

    fn scheduled_album_publication(&self) -> Option<&crate::album_sends::Frame> {
        self.album.as_deref().filter(|album| album.is_scheduled())
    }

    fn scheduled_publication(&self) -> Option<&ScheduledTextFrame> {
        self.scheduled.as_deref()
    }

    fn unread_attention(&self) -> Option<(&AttentionFrame, &Registry)> {
        self.attention.as_ref().map(|(frame, registry)| (frame.as_ref(), registry.as_ref()))
    }

    fn refuse_publication(&self) {
        self.cancel.cancel();
        self.admit();
    }

    fn admit(&self) -> bool {
        let mut pending = self.conn.pending();
        let same = self.is_pending(&pending);
        if same && !self.cancel.is_cancelled() && Instant::now() < self.deadline
            && self.album.as_ref().is_none_or(|album| {
                if album.is_scheduled() { album.producer().same_connection(&self.conn.producer) }
                else { album.can_publish() }
            })
            && self.scheduled.as_ref().is_none_or(|scheduled| {
                scheduled.live() && scheduled.producer().same_connection(&self.conn.producer)
            })
            && self.attention.as_ref().is_none_or(|(frame, _)| frame.producer().same_connection(&self.conn.producer))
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
        if let Some((receipt, _)) = &self.receipt {
            receipt.note_publication();
        }
        if let Some(forward) = &self.forward {
            forward.note_publication();
        }
        if let Some(scheduled) = &self.scheduled {
            scheduled.note_publication();
        }
        if let Some((frame, _)) = &self.attention { frame.note_publication(); }
        self.published.store(true, Ordering::Release);
    }
}
/// An exact acknowledged MAX event read on the original connection.
pub(super) struct InboxEcho {
    record: Arc<Record>,
    stage_only: bool,
    first_zero: bool,
}

impl InboxEcho {
    pub(super) fn stage_only(&self) -> bool {
        self.stage_only
    }

    pub(super) fn stage(self, origin: Option<&LogicalOwnerObservation>) -> Result<(), String> {
        let Some((receipt, _)) = &self.record.receipt else {
            return Err("original read receipt is unavailable".into());
        };
        let same_origin = origin.is_some_and(|origin| {
            !origin.is_revoked() && self.record.conn.origins.as_ref()
                .and_then(|origins| origins.freeze(receipt.account()))
                .is_some_and(|current| current.same(origin))
        });
        let pending = self.record.conn.pending();
        if !same_origin || !self.record.is_pending(&pending) || !receipt.can_stage_inbox_echo() {
            return Err("original read receipt is unavailable".into());
        }
        if self.first_zero {
            receipt.stage_inbox_zero();
        }
        // Zero stays strictly local to the original pending receipt. Replying
        // to the MAX callback must not yet change the cache or the manual dot.
        Ok(())
    }
}

pub(super) fn acknowledged_inbox_echo(
    conn: &Conn,
    event: &Event,
) -> Result<Option<InboxEcho>, &'static str> {
    let Event::ReadInbox(event) = event else { return Ok(None); };
    const UNAVAILABLE: &str = "original read receipt is unavailable";
    let record = {
        let records = conn.ordinary_sends();
        let mut candidates = records.values().filter(|record| {
            record.receipt.as_ref().is_some_and(|(receipt, _)| receipt.matches_inbox_echo(event))
        });
        let Some(record) = candidates.next().cloned() else { return Ok(None); };
        if candidates.next().is_some() {
            return Err(UNAVAILABLE);
        }
        record
    };
    // Match before enqueuing the event, never against a newer request after
    // delayed delivery. Retained old publications make the tuple ambiguous.
    let gate = record.publication.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let pending = conn.pending();
    let (receipt, _) = record.receipt.as_ref().ok_or(UNAVAILABLE)?;
    if !record.published.load(Ordering::Acquire) || !record.is_pending(&pending)
        || !receipt.can_stage_inbox_echo()
    {
        return Err(UNAVAILABLE);
    }
    let first_zero = receipt.register_inbox_echo(event.unread_count);
    drop(pending);
    drop(gate);
    Ok(Some(InboxEcho {
        record,
        stage_only: event.unread_count.is_none_or(|unread| unread == 0),
        first_zero,
    }))
}

/// Validate the original method before the generic raw/typed projection can
/// release its actual holder. An echoed message must belong to its retained chat.
fn success(record: &Record, raw: &[u8]) -> bool {
    if let Some(album) = &record.album {
        return (!album.is_scheduled() || raw.len() <= 65536 && photo_raw::members(raw)
            .is_some_and(|fields| matches!(fields.as_slice(), [(key, _)] if key == "messages")))
            && album.confirmed(raw);
    }
    use ch_protocol::methods::{MessageResult, MessagesResult, ScheduledSendNowResult};
    if let Some(scheduled) = &record.scheduled {
        return photo_raw::members(raw).is_some_and(|fields| fields.len() == 1)
            && serde_json::from_slice::<MessageResult>(raw)
                .is_ok_and(|result| scheduled.accepts(&result.message));
    }
    if let Some((frame, _)) = &record.attention {
        return photo_raw::members(raw).is_some_and(|fields| {
            if frame.is_mark() { fields.is_empty() } else {
                matches!(fields.as_slice(), [(key, _)] if key == "message_ids")
                    && serde_json::from_slice::<ch_protocol::methods::MessageIdsResult>(raw).is_ok()
            }
        });
    }
    let Some(chat) = record.chat.as_deref() else {
        return false;
    };
    let matches_target = |message: &ch_protocol::dto::Message| message.chat_id == chat;
    if let Some(forward) = &record.forward {
        if forward.requires_raw_reply() { return forward.confirms_raw_reply(raw); }
        return photo_raw::members(raw).is_some_and(|fields| fields.len() == 1)
            && serde_json::from_slice::<MessagesResult>(raw).is_ok_and(|result| {
                matches!(result.messages.as_slice(), [message] if matches_target(message) && forward.accepts(message))
            });
    }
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
        "read.send_receipt" => photo_raw::members(raw).is_some_and(|fields| fields.is_empty()),
        _ => false,
    }
}
/// Observe original bytes before generic projection. True means a malformed or
/// retained late frame was privately handled. Scheduling also settles here,
/// since the generic decoder cannot prove original bytes or writer ownership.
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
        if record.requires_raw_reply() && !record.published.load(Ordering::Acquire) {
            handled = true;
            continue;
        }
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
                Some(Err(error))
            } else {
                let result = get("result")?;
                photo_raw::members(result)?;
                success(&record, result).then_some(Ok(result))
            }
        })();
        let mut pending = conn.pending();
        let same = record.is_pending(&pending);
        if record.is_service_pin() {
            handled = true;
            if !same {
                continue;
            }
            if !pin_read_correlated(&fields, record.id) {
                record.unknown.store(true, Ordering::Release);
                continue;
            }
            let original = pending.remove(&record.id).expect("matched original service-pin read");
            conn.ordinary_sends().remove(&record.id);
            // The original OwnedFrame independently retains its Record through
            // its actual queued/partial write and flush. No receipt is left live.
            let refused = || ErrorObject::new(ErrorCode::Internal, "invalid original service-pin reply");
            let result = if original.deadline <= Instant::now() {
                Err(timeout_error(original.method))
            } else {
                match checked {
                    Some(Ok(bytes)) if !record.unknown.load(Ordering::Acquire) =>
                        serde_json::from_slice(bytes).map_err(|_| refused()),
                    Some(Err(error)) => Err(error),
                    _ => Err(refused()),
                }
            };
            let _ = original.reply.send(result);
            continue;
        }
        let correlated = record.published.load(Ordering::Acquire)
            && (same
                || (!pending.contains_key(&record.id) && record.retained.load(Ordering::Acquire)));
        if correlated && let Some(response) = checked {
            let unknown = response.is_err();
            record.unknown.fetch_or(unknown, Ordering::AcqRel);
            if unknown {
                record.retain();
            }
            if !record.unknown.load(Ordering::Acquire) {
                conn.ordinary_sends().remove(&record.id);
            }
            // Waiter errors and revoked adoption cannot certify original work
            // completion. Retain this process until all actual workers drain.
            if same && record.requires_raw_reply() {
                let original = pending.remove(&record.id).expect("matched original raw response record");
                let result = match response {
                    Ok(bytes) => serde_json::from_slice(bytes).map_err(|_| {
                        ErrorObject::new(ErrorCode::Internal, "invalid original acknowledgement")
                    }),
                    Err(error) => Err(error),
                };
                let _ = original.reply.send(result);
                handled = true;
            } else if !same {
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
