//! NDJSON framing (spec §2.2): one JSON value per `\n`-terminated line, at most 16 MiB.

use ch_protocol::MAX_FRAME_BYTES;
use serde::Serialize;
use tokio::io::{
    AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt,
};
use tokio::sync::{mpsc, oneshot};

use crate::error::EmitError;

/// One line read from the peer.
pub(crate) enum Incoming {
    /// A non-empty frame, without its line terminator.
    Frame(Vec<u8>),
    /// End of stream.
    Eof,
    /// The line exceeded [`MAX_FRAME_BYTES`]: a fatal protocol error.
    TooLong,
}

/// Reads frames, tolerating `\r\n` and skipping empty lines.
pub(crate) struct FrameReader<R> {
    inner: R,
    buf: Vec<u8>,
}

impl<R: AsyncBufRead + Unpin> FrameReader<R> {
    pub(crate) fn new(inner: R) -> Self {
        Self {
            inner,
            buf: Vec::new(),
        }
    }

    pub(crate) async fn next(&mut self) -> std::io::Result<Incoming> {
        loop {
            self.buf.clear();
            let n = (&mut self.inner)
                .take(MAX_FRAME_BYTES as u64)
                .read_until(b'\n', &mut self.buf)
                .await?;
            if n == 0 {
                return Ok(Incoming::Eof);
            }
            if self.buf.last() == Some(&b'\n') {
                self.buf.pop();
            } else if n == MAX_FRAME_BYTES {
                return Ok(Incoming::TooLong);
            }
            // else: a final line without a newline before EOF; accept it.
            if self.buf.last() == Some(&b'\r') {
                self.buf.pop();
            }
            if self.buf.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            return Ok(Incoming::Frame(std::mem::take(&mut self.buf)));
        }
    }
}

/// What the writer task receives.
pub(crate) enum Out {
    /// A complete frame including its trailing newline.
    Frame(Vec<u8>),
    /// Flush everything queued so far, then stop and acknowledge.
    Close(oneshot::Sender<()>),
}

/// Serialise one message into a frame. Fails when it would exceed the frame limit.
pub(crate) fn encode<T: Serialize>(msg: &T) -> Result<Vec<u8>, EmitError> {
    let mut v = serde_json::to_vec(msg).expect("protocol messages serialise");
    v.push(b'\n');
    if v.len() > MAX_FRAME_BYTES {
        return Err(EmitError::FrameTooLarge(v.len()));
    }
    check_sign_out_frame(&v).map_err(|failure| EmitError::Rejected(failure.error))?;
    check_photo_frame(&v, "sources.group_photo", |_| false)
        .map_err(|failure| EmitError::Rejected(failure.error))?;
    Ok(v)
}

/// The single writer: frames go out in queue order; flushes whenever the queue drains.
pub(crate) async fn writer_task<W: AsyncWrite + Unpin>(
    mut w: W,
    mut rx: mpsc::UnboundedReceiver<Out>,
) {
    while let Some(out) = rx.recv().await {
        match out {
            Out::Frame(f) => {
                if let Err(e) = w.write_all(&f).await {
                    tracing::debug!("stdout write failed: {e}");
                    break;
                }
                if rx.is_empty() && w.flush().await.is_err() {
                    break;
                }
            }
            Out::Close(ack) => {
                let _ = w.flush().await;
                let _ = w.shutdown().await;
                let _ = ack.send(());
                return;
            }
        }
    }
    let _ = w.flush().await;
    // Drain so `Close` acks are still answered after a write error.
    rx.close();
    while let Some(out) = rx.recv().await {
        if let Out::Close(ack) = out {
            let _ = ack.send(());
        }
    }
}

/// Bridge the process's stdin into an async reader through a dedicated OS thread.
///
/// A thread rather than `tokio::io::stdin()`: tokio's stdin uses the blocking pool, and a read
/// stuck there would keep the runtime from shutting down after `shutdown`. The thread is
/// detached; process exit ends it.
pub(crate) fn stdin_reader() -> impl AsyncRead + Unpin + Send + 'static {
    let (mut tx, rx) = tokio::io::duplex(256 * 1024);
    let handle = tokio::runtime::Handle::current();
    std::thread::Builder::new()
        .name("ch-sdk-stdin".into())
        .spawn(move || {
            use std::io::Read;
            let mut stdin = std::io::stdin().lock();
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                match stdin.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if handle.block_on(tx.write_all(&buf[..n])).is_err() {
                            break;
                        }
                    }
                }
            }
            // Dropping `tx` signals EOF to the reader.
        })
        .expect("spawn stdin thread");
    rx
}

// Borrow original values: no generic Value has discarded duplicate fields or raw
// whitespace yet. The frame reader bounds this pass to MAX_FRAME_BYTES.
struct RawMembers<'a>(Vec<(String, &'a serde_json::value::RawValue)>);

impl<'de> serde::Deserialize<'de> for RawMembers<'de> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct MembersVisitor;
        impl<'de> serde::de::Visitor<'de> for MembersVisitor {
            type Value = RawMembers<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON-RPC object")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                mut map: M,
            ) -> Result<Self::Value, M::Error> {
                let mut fields = Vec::new();
                while let Some(field) = map.next_entry()? {
                    fields.push(field);
                }
                Ok(RawMembers(fields))
            }
        }
        d.deserialize_map(MembersVisitor)
    }
}

pub(crate) struct PhotoFailure {
    pub(crate) id: Option<ch_protocol::RequestId>,
    pub(crate) response: bool,
    pub(crate) error: crate::error::PluginError,
}

/// Check only the named new photo request or a live source callback response.
/// Errors on unrelated frames are left to the existing generic decoder.
pub(crate) fn check_photo_frame(
    frame: &[u8],
    request_method: &str,
    expects_source: impl Fn(&ch_protocol::RequestId) -> bool,
) -> Result<(), PhotoFailure> {
    use ch_protocol::group_photo::{
        GroupPreviewPhotoParams, SourcesGroupPhotoParams, decode_source_result,
    };
    let Ok(fields) = serde_json::from_slice::<RawMembers<'_>>(frame) else {
        return Ok(());
    };
    let methods: Vec<_> = fields.0.iter().filter(|(k, _)| k == "method").collect();
    let request = methods
        .iter()
        .any(|(_, v)| serde_json::from_str::<String>(v.get()).is_ok_and(|m| m == request_method));
    let ids: Vec<_> = fields
        .0
        .iter()
        .filter(|(k, _)| k == "id")
        .filter_map(|(_, v)| serde_json::from_str::<ch_protocol::RequestId>(v.get()).ok())
        .collect();
    let correlated = ids.iter().find(|id| expects_source(id));
    // Independent inbound request IDs may overlap pending callback IDs. Preserve
    // those requests, but never let a method member disguise a correlated result.
    let has_result = fields.0.iter().any(|(key, _)| key == "result");
    if !request && (correlated.is_none() || (!methods.is_empty() && !has_result)) {
        return Ok(());
    }
    let id = if request { ids.last() } else { correlated }.cloned();
    let invalid = || PhotoFailure {
        id: id.clone(),
        response: !request,
        error: if request {
            crate::error::invalid_params("params", "invalid raw photo params")
        } else {
            crate::error::internal("invalid raw photo result")
        },
    };
    let mut keys = std::collections::HashSet::new();
    if fields.0.iter().any(|(key, _)| !keys.insert(key)) {
        return Err(invalid());
    }
    if !request && fields.0.iter().any(|(key, _)| key == "error") {
        return Ok(()); // Existing error policy remains unchanged.
    }
    let expected: &[&str] = if request {
        &["jsonrpc", "id", "method", "params"]
    } else {
        &["jsonrpc", "id", "result"]
    };
    if fields.0.len() != expected.len()
        || fields
            .0
            .iter()
            .any(|(key, _)| !expected.contains(&key.as_str()))
        || !fields.0.iter().any(|(key, value)| {
            key == "jsonrpc"
                && serde_json::from_str::<String>(value.get()).is_ok_and(|v| v == "2.0")
        })
        || (request && !matches!(id.as_ref(), Some(ch_protocol::RequestId::Number(n)) if *n > 0))
    {
        return Err(invalid());
    }
    let key = if request { "params" } else { "result" };
    let raw = fields
        .0
        .iter()
        .find(|(k, _)| k == key)
        .ok_or_else(invalid)?
        .1
        .get();
    // RawValue borrows a subslice of frame. Include surrounding JSON whitespace,
    // which serde skips, so padding cannot evade the actual result byte budget.
    let mut start = raw.as_ptr() as usize - frame.as_ptr() as usize;
    let mut end = start + raw.len();
    while start > 0 && frame[start - 1].is_ascii_whitespace() {
        start -= 1;
    }
    while end < frame.len() && frame[end].is_ascii_whitespace() {
        end += 1;
    }
    let raw = std::str::from_utf8(&frame[start..end]).map_err(|_| invalid())?;
    let valid = if request {
        if request_method == "sources.group_photo" {
            serde_json::from_str::<SourcesGroupPhotoParams>(raw).map(drop)
        } else {
            serde_json::from_str::<GroupPreviewPhotoParams>(raw).map(drop)
        }
    } else {
        decode_source_result(raw).map(drop)
    };
    valid.map_err(|_| invalid())
}

pub(crate) struct CreatePreviewFailure {
    pub(crate) id: Option<ch_protocol::RequestId>,
    pub(crate) error: crate::error::PluginError,
}

/// The API1.9 preview request is admitted from original bytes before Value decoding.
/// Frozen group.create and unrelated/photo frames retain their existing policy.
pub(crate) fn check_create_preview_frame(frame: &[u8]) -> Result<(), CreatePreviewFailure> {
    use ch_protocol::group_create::{RawMembers, decode_preview_request};
    let Ok(fields) = serde_json::from_slice::<RawMembers<'_>>(frame) else {
        return Ok(());
    };
    if !fields.0.iter().any(|(key, value)| {
        key == "method"
            && serde_json::from_str::<String>(value.get())
                .is_ok_and(|m| m == "group.preview_create")
    }) {
        return Ok(());
    }
    let id = fields
        .0
        .iter()
        .filter(|(key, _)| key == "id")
        .filter_map(|(_, value)| serde_json::from_str::<ch_protocol::RequestId>(value.get()).ok())
        .next_back();
    let valid = std::str::from_utf8(frame)
        .ok()
        .is_some_and(|raw| decode_preview_request(raw).is_ok());
    if valid {
        Ok(())
    } else {
        Err(CreatePreviewFailure {
            id,
            error: crate::error::invalid_params("params", "invalid raw creation preview"),
        })
    }
}

pub(crate) struct JoinPreviewFailure {
    pub(crate) id: Option<ch_protocol::RequestId>,
    pub(crate) error: crate::error::PluginError,
}

/// The API1.10 preview request is admitted from original bytes before Value decoding.
/// Frozen group.join_by_link and unrelated/photo frames retain their existing policy.
pub(crate) fn check_join_preview_frame(frame: &[u8]) -> Result<(), JoinPreviewFailure> {
    use ch_protocol::group_join::{RawMembers, decode_preview_request};
    let Ok(fields) = serde_json::from_slice::<RawMembers<'_>>(frame) else {
        return Ok(());
    };
    if !fields.0.iter().any(|(key, value)| {
        key == "method"
            && serde_json::from_str::<String>(value.get())
                .is_ok_and(|m| m == "group.preview_join_by_link")
    }) {
        return Ok(());
    }
    let id = fields
        .0
        .iter()
        .filter(|(key, _)| key == "id")
        .filter_map(|(_, value)| serde_json::from_str::<ch_protocol::RequestId>(value.get()).ok())
        .next_back();
    let valid = std::str::from_utf8(frame)
        .ok()
        .is_some_and(|raw| decode_preview_request(raw).is_ok());
    if valid {
        Ok(())
    } else {
        Err(JoinPreviewFailure {
            id,
            error: crate::error::invalid_params("params", "invalid raw join preview"),
        })
    }
}

/// Reviewed API1.12 profile syntax is checked before Value collapses members.
/// Legacy calls with no review member retain their broad parameter semantics.
pub(crate) fn check_profile_update_frame(frame: &[u8]) -> Result<(), JoinPreviewFailure> {
    use ch_protocol::profile_update::{decode_profile_request, profile_request_present};
    let Ok(raw) = std::str::from_utf8(frame) else {return Ok(())};
    if !profile_request_present(raw) {return Ok(())}
    let fields: ch_protocol::group_create::RawMembers<'_> = serde_json::from_str(raw).expect("presence parsed members");
    let id = fields.0.iter().filter(|(k,_)| k == "id")
        .filter_map(|(_,v)| serde_json::from_str::<ch_protocol::RequestId>(v.get()).ok()).next_back();
    if decode_profile_request(raw).is_ok() {Ok(())} else {
        Err(JoinPreviewFailure {id,error:crate::error::invalid_params("params","invalid raw reviewed profile")})
    }
}

/// Closed profile syntax is admitted from original bytes before Value decoding.
/// Ordinary broad final calls retain their frozen optional/null meanings.
pub(crate) fn check_clear_profile_frame(frame: &[u8]) -> Result<(), JoinPreviewFailure> {
    use ch_protocol::clear_history::{RawMembers, decode_profile_request, profile_request_present};
    let Ok(raw) = std::str::from_utf8(frame) else {
        return Ok(());
    };
    if !profile_request_present(raw) {
        return Ok(());
    }
    let fields: RawMembers<'_> = serde_json::from_str(raw).expect("presence parsed members");
    let id = fields
        .0
        .iter()
        .filter(|(k, _)| k == "id")
        .filter_map(|(_, v)| serde_json::from_str::<ch_protocol::RequestId>(v.get()).ok())
        .next_back();
    if decode_profile_request(raw).is_ok() {
        Ok(())
    } else {
        Err(JoinPreviewFailure {
            id,
            error: crate::error::invalid_params("params", "invalid raw clear profile"),
        })
    }
}

/// A reviewed comment cannot disappear through duplicate method or params keys.
pub(crate) fn check_comment_review_frame(frame: &[u8]) -> Result<(), JoinPreviewFailure> {
    use ch_protocol::comments::{send_review_request_present, validate_send_review_request};
    let Ok(raw) = std::str::from_utf8(frame) else { return Ok(()) };
    if !send_review_request_present(raw) || validate_send_review_request(raw).is_ok() {
        return Ok(());
    }
    let fields: ch_protocol::group_create::RawMembers<'_> =
        serde_json::from_str(raw).expect("presence parsed members");
    let id = fields.0.iter().filter(|(k, _)| k == "id")
        .filter_map(|(_, v)| serde_json::from_str::<ch_protocol::RequestId>(v.get()).ok())
        .next_back();
    Err(JoinPreviewFailure {
        id,
        error: crate::error::invalid_params("params", "invalid reviewed comment params"),
    })
}

/// Closed API1.13 reviewed leave syntax is validated before Value collapse.
pub(crate) fn check_chat_leave_frame(frame:&[u8])->Result<(),JoinPreviewFailure> {
    use ch_protocol::chat_leave::{decode_profile_request,profile_request_present};
    let Ok(raw)=std::str::from_utf8(frame) else {return Ok(());};
    if !profile_request_present(raw) {return Ok(());}
    let fields:ch_protocol::group_create::RawMembers<'_>=serde_json::from_str(raw).expect("presence parsed members");
    let id=fields.0.iter().filter(|(k,_)|k=="id").filter_map(|(_,v)|serde_json::from_str::<ch_protocol::RequestId>(v.get()).ok()).next_back();
    if decode_profile_request(raw).is_ok() {Ok(())} else {Err(JoinPreviewFailure {id,error:crate::error::invalid_params("params","invalid raw reviewed leave")})}
}

/// API1.14 preview/review syntax is checked before any original map collapse.
pub(crate) fn check_pinned_order_frame(frame: &[u8]) -> Result<(), JoinPreviewFailure> {
    use ch_protocol::pinned_order::{read_request_present, profile_request_present, decode_read_request, decode_profile_request};
    let Ok(raw)=std::str::from_utf8(frame) else {return Ok(());};
    let read=read_request_present(raw);
    if !read && !profile_request_present(raw) {return Ok(());}
    let fields:ch_protocol::group_create::RawMembers<'_>=serde_json::from_str(raw).expect("presence parsed members");
    let id=fields.0.iter().filter(|(k,_)|k=="id").filter_map(|(_,v)|serde_json::from_str::<ch_protocol::RequestId>(v.get()).ok()).next_back();
    let valid=if read {decode_read_request(raw)} else {decode_profile_request(raw)};
    if valid.is_ok() {Ok(())} else {Err(JoinPreviewFailure {id,error:crate::error::invalid_params("params","invalid original pinned order params")})}
}

/// API1.15 preview/review syntax is checked before any original map collapse.
pub(crate) fn check_folder_rules_frame(frame: &[u8]) -> Result<(), JoinPreviewFailure> {
    use ch_protocol::folder_rules::{read_request_present, profile_request_present, decode_read_request, decode_profile_request};
    let Ok(raw)=std::str::from_utf8(frame) else {return Ok(());};
    let read=read_request_present(raw);
    if !read && !profile_request_present(raw) {return Ok(());}
    let fields:ch_protocol::group_create::RawMembers<'_>=serde_json::from_str(raw).expect("presence parsed members");
    let id=fields.0.iter().filter(|(k,_)|k=="id").filter_map(|(_,v)|serde_json::from_str::<ch_protocol::RequestId>(v.get()).ok()).next_back();
    let valid=if read {decode_read_request(raw)} else {decode_profile_request(raw)};
    if valid.is_ok() {Ok(())} else {Err(JoinPreviewFailure {id,error:crate::error::invalid_params("params","invalid original folder rules params")})}
}

/// Original API1.16 read/final and declared cleanup syntax before map collapse.
pub(crate) fn check_sign_out_frame(frame:&[u8])->Result<(),JoinPreviewFailure> {
    use ch_protocol::sign_out::{read_request_present,profile_request_present,callback_request_present,decode_read_request,decode_profile_request,decode_callback_request};
    let Ok(raw)=std::str::from_utf8(frame) else {return Ok(());};
    let read=read_request_present(raw);let callback=callback_request_present(raw);
    if !read&&!callback&&!profile_request_present(raw){return Ok(());}
    let fields:ch_protocol::group_create::RawMembers<'_>=serde_json::from_str(raw).expect("presence parsed members");
    let id=fields.0.iter().filter(|(k,_)|k=="id").filter_map(|(_,v)|serde_json::from_str::<ch_protocol::RequestId>(v.get()).ok()).next_back();
    let valid=if read {decode_read_request(raw)} else if callback {decode_callback_request(raw)} else {decode_profile_request(raw)};
    if valid.is_ok(){Ok(())}else{Err(JoinPreviewFailure{id,error:crate::error::invalid_params("params","invalid original sign-out params")})}
}
