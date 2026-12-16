//! Native producer metadata. No file descriptor, process handle or source grant.
use crate::runtime::LogicalOwnerObservation;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub(crate) fn nonce() -> Option<String> {
    let mut bytes=[0u8;16];
    // SAFETY: bytes is valid for its exact length. Never block the Host loop on
    // entropy; failure disables managed capture, not ordinary plugin operation.
    let count=unsafe {libc::getrandom(bytes.as_mut_ptr().cast(),bytes.len(),libc::GRND_NONBLOCK)};
    if count!=bytes.len() as isize {return None;}
    let hex=b"0123456789abcdef";let mut nonce=String::with_capacity(32);
    for byte in bytes {nonce.push(hex[(byte>>4) as usize] as char);nonce.push(hex[(byte&15) as usize] as char);}
    Some(nonce)
}

pub(super) struct Instance { nonce:String,pid:u32 }
impl Instance {
    // Only the actual Host process-spawn path supplies its Child::id().
    pub(super) fn spawned(pid:Option<u32>) -> Option<Arc<Self>> {
        Some(Arc::new(Self {nonce:nonce()?,pid:pid?}))
    }
}

/// Original initialized connection + accepted account interval, not caller PID.
#[derive(Clone)]
pub(crate) struct NativeProducer {
    instance:Arc<Instance>,
    origin:LogicalOwnerObservation,
    run:CancellationToken,
    releases_source:bool,
    supports_silent: bool,
    supports_voice: bool,
    supports_text_schedule: bool,
    supports_file_schedule: bool,
    supports_album_schedule: bool,
    supports_unread_attention: (bool, bool),
    supports_video_note: bool,
}
impl NativeProducer {
    pub(super) fn capture(instance:&Option<Arc<Instance>>,origin:LogicalOwnerObservation,
        run:CancellationToken,capabilities:&ch_protocol::Capabilities) -> Option<Self> {
        // This is the LIVE raw initialize metadata of this exact connection.
        let promised=matches!(capabilities.get("send.file"),Some(ch_protocol::Flag::Params(params))
            if params.get("source_release").and_then(serde_json::Value::as_str)==Some("on_success"));
        if origin.is_revoked() || run.is_cancelled() {return None;}
        use crate::managed_stage::RecordingKind;
        Some(Self {instance:instance.clone()?,origin,run,releases_source:promised,
            supports_silent: matches!(capabilities.get("send.silent"), Some(ch_protocol::Flag::Bool(true))),
            supports_voice: RecordingKind::Voice.supported(capabilities),
            supports_text_schedule: matches!(capabilities.get("send.schedule"), Some(ch_protocol::Flag::Bool(true))),
            supports_file_schedule: matches!(capabilities.get("send.schedule_file"), Some(ch_protocol::Flag::Bool(true))),
            supports_album_schedule: matches!(capabilities.get("send.schedule_album"), Some(ch_protocol::Flag::Bool(true))),
            supports_unread_attention: (
                matches!(capabilities.get("mentions.unread"), Some(ch_protocol::Flag::Bool(true))),
                matches!(capabilities.get("reactions.unread"), Some(ch_protocol::Flag::Bool(true))),
            ),
            supports_video_note: RecordingKind::VideoNote.supported(capabilities)})
    }
    pub(crate) fn supports_silent(&self) -> bool { self.supports_silent }
    pub(crate) fn supports_text_schedule(&self) -> bool { self.supports_text_schedule }
    pub(crate) fn supports_file_schedule(&self) -> bool {
        self.supports_text_schedule && self.supports_file_schedule
    }
    pub(crate) fn supports_album_schedule(&self) -> bool {
        self.supports_text_schedule && self.supports_album_schedule
    }
    pub(crate) fn supports_attention(&self, kind: crate::runtime::AttentionKind) -> bool {
        use crate::runtime::AttentionKind;
        match kind {
            AttentionKind::Mention => self.supports_unread_attention.0,
            AttentionKind::Reaction => self.supports_unread_attention.1,
        }
    }
    pub(crate) fn supports_recording(&self, kind: crate::managed_stage::RecordingKind) -> bool {
        use crate::managed_stage::RecordingKind;
        match kind {
            RecordingKind::Voice => self.supports_voice,
            RecordingKind::VideoNote => self.supports_video_note,
        }
    }
    pub(crate) fn releases_source(&self)->bool {self.releases_source}
    pub(crate) fn nonce(&self) -> &str {&self.instance.nonce}
    pub(crate) fn native_pid(&self) -> u32 {self.instance.pid}
    pub(crate) fn account(&self) -> &str {self.origin.account_id()}
    pub(crate) fn plugin(&self) -> &str {self.origin.plugin_id()}
    pub(crate) fn live(&self) -> bool {!self.origin.is_revoked() && !self.run.is_cancelled()}
    pub(crate) fn origin(&self) -> LogicalOwnerObservation {self.origin.clone()}
    pub(super) fn same_connection(&self,instance:&Option<Arc<Instance>>) -> bool {
        self.live() && instance.as_ref().is_some_and(|actual|Arc::ptr_eq(actual,&self.instance))
    }
}
