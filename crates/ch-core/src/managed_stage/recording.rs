use ch_protocol::{Capabilities, Flag, methods::FileKind};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RecordingKind {
    Voice,
    VideoNote,
}

impl RecordingKind {
    pub(crate) fn from_wire(kind: &str) -> Option<Self> {
        match kind {
            "voice" => Some(Self::Voice),
            "video_note" => Some(Self::VideoNote),
            _ => None,
        }
    }

    pub(crate) fn capability(self) -> &'static str {
        match self {
            Self::Voice => "send.voice",
            Self::VideoNote => "send.video_note",
        }
    }

    pub fn supported(self, caps: &Capabilities) -> bool {
        matches!(caps.get(self.capability()), Some(Flag::Bool(true)))
    }

    pub fn max_bytes(self) -> u64 {
        match self {
            Self::Voice => super::voice::MAX_VOICE_BYTES,
            Self::VideoNote => 32 * 1024 * 1024,
        }
    }

    pub(super) fn max_seconds(self) -> u64 {
        match self {
            Self::Voice => super::voice::MAX_VOICE_SECONDS,
            Self::VideoNote => 60,
        }
    }

    pub(crate) fn file_kind(self) -> FileKind {
        match self {
            Self::Voice => FileKind::Voice,
            Self::VideoNote => FileKind::VideoNote,
        }
    }

    pub(super) fn mime(self) -> &'static str {
        match self {
            Self::Voice => "audio/ogg",
            Self::VideoNote => "video/mp4",
        }
    }
}
