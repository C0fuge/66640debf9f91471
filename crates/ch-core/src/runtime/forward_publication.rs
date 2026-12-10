//! First-write guard for one member of a reviewed forward batch.
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use ch_db::Db;
use ch_protocol::{
    common::is_valid_id,
    dto::{Direction, Message},
    methods::MessagesForwardParams,
};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::Core;
use crate::{host::HostError, ingest::Ingest};

type Check = dyn Fn(&Db) -> bool + Send + Sync;

pub(crate) struct ForwardPublication {
    ingest: Arc<Mutex<Ingest>>,
    current: Box<Check>,
    sealed: Mutex<bool>,
    published: AtomicBool,
    source: (String, String),
}

impl ForwardPublication {
    pub(crate) fn with_current<T>(&self, write: impl FnOnce() -> T) -> Option<T> {
        let sealed = self
            .sealed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *sealed {
            return None;
        }
        let ingest = self.ingest.try_lock().ok()?;
        let db = ingest.db();
        let _snapshot = db.conn().unchecked_transaction().ok()?;
        (self.current)(db).then(write)
    }

    pub(crate) fn accepts(&self, message: &Message) -> bool {
        message.direction == Direction::Out
            && message.topic_id.is_none()
            && is_valid_id(&message.id)
            && !message.id.starts_with("local:")
            && message.is_scheduled != Some(true)
            && (message.chat_id != self.source.0 || message.id != self.source.1)
    }

    pub(crate) fn note_publication(&self) {
        self.published.store(true, Ordering::Release);
    }
}

impl Core {
    /// Send through the ordinary guarded writer, conditionally on the exact
    /// cached inputs still being current when the first bytes are written.
    /// The second return value records whether those bytes were exposed.
    pub async fn forward_reviewed_message(
        &self,
        plugin: &str,
        params: MessagesForwardParams,
        cancel: CancellationToken,
        current: impl Fn(&Db) -> bool + Send + Sync + 'static,
    ) -> (Result<Value, HostError>, bool) {
        let [message] = params.message_ids.as_slice() else {
            return (
                Err(HostError::InvalidMethod(
                    "messages.forward".into(),
                    "requires one reviewed message",
                )),
                false,
            );
        };
        let publication = Arc::new(ForwardPublication {
            ingest: self.ingest().shared_ingest(),
            current: Box::new(current),
            sealed: Mutex::new(false),
            published: AtomicBool::new(false),
            source: (params.from_chat_id.clone(), message.clone()),
        });
        let result = self
            .host()
            .call_reviewed_forward(plugin, params, cancel, publication.clone())
            .await;
        // Serialize a terminal waiter result with the original first poll.
        // A timeout racing a positive write must report exposure, while a
        // timed-out frame still in the queue can never write afterward.
        let mut sealed = publication
            .sealed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *sealed = true;
        (result, publication.published.load(Ordering::Acquire))
    }
}
