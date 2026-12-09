//! Contact Hub core: ingest, plugin host, services, search, outbox.

pub(crate) mod group_photo_image;
pub mod clear_history;
pub mod chat_leave;
#[cfg(target_os = "linux")]
pub mod album_sends;
pub mod history;
pub mod host;
pub mod ingest;
pub mod outbox;
pub mod runtime;
pub mod search;
pub mod sticker_sends;
pub mod secrets;

#[cfg(target_os = "linux")]
pub mod managed_stage;

#[cfg(target_os = "linux")]
mod managed_sources;

#[cfg(target_os="linux")]
pub mod group_creation;
#[cfg(target_os="linux")]
pub mod group_join;
