//! Linux-only rules for the private managed-upload stage namespace.
//! Manifest metadata is descriptive; only Accounts can issue owner authority.
pub mod manifest;
mod fd;
mod verify;
mod mp4;
mod claim;
mod phase_metadata;
mod identity;
mod account_root;
pub(crate) use account_root::{AccountRootAnchor, AccountRootIdentity};
pub(crate) mod catalog;
mod mutations;
mod readers;
pub use readers::StageReadScope;
mod photo;
pub(crate) use photo::check_retained_source;
pub use photo::{VerifiedPhotoStage,PhotoStageClaim,PhotoSnapshot,RetainedPhotoSource};
mod copy;
pub use copy::{CopyDescription,CopyInput};
mod import_spool;
pub use import_spool::ImportSpool;
mod publisher;
mod retirement;
pub(crate) mod source_retirement;
pub use retirement::{ReadyDiscard,ClosedReadySelection};
pub use publisher::StagePublisher;
pub use mutations::{StageMutations, StageMutation};
pub(crate) use claim::PreparedStageClaim;
pub(crate) use identity::{StageIdentity,PublicationIdentity};
pub use claim::{LiveStageClaim, checked_file_request};
mod voice;
mod recording;
pub use recording::RecordingKind;
pub use verify::VerifiedStageBinding;

pub const MAX_BYTES: u64 = 1 << 31;
pub type Result<T> = std::result::Result<T, Error>;

// Never expose paths or OS messages through this boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    UnsafeSource, SourceChanged, StageChanged, TooLarge, Storage, Integrity,
    Unknown, Cancelled, TargetChanged, Busy, InvalidVoice, InvalidVideoNote,
}
impl From<std::io::Error> for Error {
    fn from(_: std::io::Error) -> Self { Self::Storage }
}
