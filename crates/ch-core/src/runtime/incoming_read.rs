//! Ephemeral identity of one genuinely live, committed incoming message.
use std::{sync::Arc, time::{Duration, Instant}};

use ch_db::{AccountRow, ConversationRow, HistoryGeneration, MessageRow};
use ch_protocol::common::is_valid_id;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use super::{AccountStorageObservation, LogicalOwnerObservation, incoming_receipt_anchor};
use crate::{
    history::ChatKey,
    ingest::{Applied, Change},
};

const MAX_TARGETS: usize = 32;
const MAX_PENDING: Duration = Duration::from_secs(8);
const MESSAGE_LOOKBACK_MS: i64 = 300_000;
const MESSAGE_FUTURE_MS: i64 = 30_000;

#[derive(Clone, Debug)]
pub(crate) struct IncomingReadSource {
    accepted_at: Instant,
    connected: CancellationToken,
    storage: Arc<AccountStorageObservation>,
}

impl IncomingReadSource {
    pub(crate) fn capture(connected: CancellationToken, storage: Arc<AccountStorageObservation>) -> Self {
        Self {
            accepted_at: Instant::now(),
            connected,
            storage,
        }
    }

    fn live(&self) -> bool {
        !self.connected.is_cancelled() && self.accepted_at.elapsed() <= MAX_PENDING
    }
}

/// A refresh hint scoped to one original committed whole-chat or topic message.
/// It contains no message content and does not authorize a receipt.
#[derive(Clone, Debug)]
pub struct IncomingReadTarget {
    thread: ChatKey,
    message_id: String,
    row_key: i64,
    generation: HistoryGeneration,
    scope_revision: String,
    me_user_id: Option<String>,
    owner: LogicalOwnerObservation,
    source: IncomingReadSource,
}

impl IncomingReadTarget {
    /// The original chat and optional topic.
    pub fn thread(&self) -> &ChatKey {
        &self.thread
    }
    /// The original platform message ID.
    pub fn message_id(&self) -> &str {
        &self.message_id
    }
    /// The original cache row key, scoped to this observation.
    pub fn row_key(&self) -> i64 {
        self.row_key
    }
    /// Matching identity of this original history scope and cached anchor.
    pub fn scope_revision(&self) -> &str {
        &self.scope_revision
    }
    /// Time of acceptance by the original connected Host reader, before queueing.
    pub fn accepted_at(&self) -> Instant {
        self.source.accepted_at
    }
    /// A negative freshness/ownership gate only. No action may rely on it as proof.
    pub fn is_current(&self) -> bool {
        self.source.live() && !self.owner.is_revoked()
    }

    /// Check the fresh canonical row before publishing the refresh signal.
    pub fn current_in(&self, conn: &Connection) -> bool {
        self.is_current() && self.check_in(conn).unwrap_or(false) && self.is_current()
    }

    pub(crate) fn notification_scope(
        &self,
    ) -> (&AccountStorageObservation, &HistoryGeneration, &CancellationToken, Option<&str>) {
        (&self.source.storage, &self.generation, &self.source.connected, self.me_user_id.as_deref())
    }

    /// The original notification's account storage identity. An enqueue still
    /// needs to reacquire the matching storage binding and validate the target.
    pub fn notification_owner(&self) -> &AccountStorageObservation {
        &self.source.storage
    }

    pub(crate) fn notification_current(&self, conn: &Connection) -> bool {
        !self.source.connected.is_cancelled()
            && !self.owner.is_revoked()
            && !self.source.storage.is_revoked()
            && self.check_in(conn).unwrap_or(false)
    }

    fn check_in(&self, conn: &Connection) -> ch_db::Result<bool> {
        let Some(owner) = current_owner(conn, &self.owner)? else {
            return Ok(false);
        };
        let Some(chat) =
            ch_db::get_conversation(conn, &self.thread.account_id, &self.thread.chat_id)?.filter(
                |chat| {
                    eligible_scope(chat, &self.thread) && chat.id == self.generation.conversation_id
                },
            )
        else {
            return Ok(false);
        };
        if ch_db::history_generation(conn, chat.id)? != self.generation {
            return Ok(false);
        }
        let Some(topic) = topic_scope(conn, &self.thread, chat.id)? else {
            return Ok(false);
        };
        Ok(
            ch_db::get_message_by_id(conn, self.row_key)?.is_some_and(|row| {
                row.conversation_id == chat.id
                    && row.message_id == self.message_id
                    && row.topic_id == self.thread.topic_id
                    && eligible(&row, ch_db::now_millis())
                    && scope_stamps(&owner, &chat, &self.generation, topic, &row).revision
                        == self.scope_revision
            }),
        )
    }
}

fn current_owner(
    conn: &Connection,
    owner: &LogicalOwnerObservation,
) -> ch_db::Result<Option<AccountRow>> {
    Ok(ch_db::get_account(conn, owner.account_id())?.filter(|row| {
        row.enabled
            && row.plugin_id == owner.plugin_id()
            && row.state == "connected"
            && !row.reconnecting
    }))
}

fn eligible_scope(chat: &ConversationRow, thread: &ChatKey) -> bool {
    !chat.is_gone && thread.topic_id.is_some() == (chat.is_forum == Some(true))
}

pub(super) type TopicReadScope = (i64, i64, bool);

pub(super) struct ReadScopeStamps {
    pub(super) identity: String,
    pub(super) revision: String,
}

// Shared only by the two original read paths. These equality markers convey
// no read or account authority by themselves.
pub(super) fn scope_stamps(
    owner: &AccountRow,
    chat: &ConversationRow,
    history: &HistoryGeneration,
    topic: Option<TopicReadScope>,
    row: &MessageRow,
) -> ReadScopeStamps {
    let scope = serde_json::json!([
        "incoming-read-scope-v2",
        owner.plugin_id,
        owner.account_id,
        owner.created_at,
        owner.me_user_id,
        chat.chat_id,
        chat.created_at,
        chat.is_forum,
        history.conversation_id,
        history.incarnation,
        history.generation,
        topic
    ]);
    let identity = format!("{:x}", Sha256::digest(scope.to_string().as_bytes()));
    let anchor = serde_json::json!([
        "incoming-read-anchor-v2",
        identity,
        history.watermark,
        row.topic_id,
        row.message_id,
        row.id,
        row.created_at,
        row.sent_at
    ]);
    let revision = format!("{:x}", Sha256::digest(anchor.to_string().as_bytes()));
    ReadScopeStamps { identity, revision }
}

fn topic_scope(
    conn: &Connection,
    thread: &ChatKey,
    conversation: i64,
) -> ch_db::Result<Option<Option<TopicReadScope>>> {
    let Some(topic) = thread.topic_id.as_deref() else {
        return Ok(Some(None));
    };
    Ok(ch_db::get_topic(conn, conversation, topic)?
        .filter(|row| !row.is_gone && !row.hidden)
        .map(|row| Some((row.id, row.created_at, row.hidden))))
}

fn ordinary_id(id: &str) -> bool {
    is_valid_id(id) && !id.starts_with("local:")
}

fn eligible(row: &MessageRow, now: i64) -> bool {
    incoming_receipt_anchor(row)
        && row.action.is_none()
        && row.id > 0
        && ordinary_id(&row.message_id)
        && row.topic_id.as_deref().is_none_or(ordinary_id)
        && (now.saturating_sub(MESSAGE_LOOKBACK_MS)..=now.saturating_add(MESSAGE_FUTURE_MS))
            .contains(&row.sent_at)
}

// Captured within the event transaction. The caller publishes only after commit.
pub(super) fn committed_targets(
    conn: &Connection,
    owner: &LogicalOwnerObservation,
    source: IncomingReadSource,
    applied: &Applied,
) -> ch_db::Result<Vec<IncomingReadTarget>> {
    if applied.event != "messages.upsert"
        || applied.account_id != owner.account_id()
        || !source.live()
        || owner.is_revoked()
        || !ordinary_id(owner.account_id())
    {
        return Ok(vec![]);
    }
    let Some(current) = current_owner(conn, owner)? else {
        return Ok(vec![]);
    };
    let now = ch_db::now_millis();
    let mut targets = Vec::new();
    let created = applied
        .changes
        .iter()
        .filter_map(|change| match change {
            Change::MessagesUpserted {
                chat_id, created, ..
            } if ordinary_id(chat_id) => Some((chat_id, created)),
            _ => None,
        })
        .flat_map(|(chat, ids)| ids.iter().map(move |id| (chat, id)))
        .take(MAX_TARGETS);
    for (chat_id, message_id) in created {
        let Some(chat) = ch_db::get_conversation(conn, owner.account_id(), chat_id)?
            .filter(|chat| !chat.is_gone)
        else {
            continue;
        };
        let Some(row) =
            ch_db::get_message(conn, chat.id, message_id)?.filter(|row| eligible(row, now))
        else {
            continue;
        };
        let thread = ChatKey {
            account_id: owner.account_id().into(),
            chat_id: chat_id.clone(),
            topic_id: row.topic_id.clone(),
        };
        let Some(topic_scope) = topic_scope(conn, &thread, chat.id)? else {
            continue;
        };
        if !eligible_scope(&chat, &thread) {
            continue;
        }
        let generation = ch_db::history_generation(conn, chat.id)?;
        let scope_revision = scope_stamps(&current, &chat, &generation, topic_scope, &row).revision;
        targets.push(IncomingReadTarget {
            thread,
            message_id: message_id.clone(),
            row_key: row.id,
            generation,
            scope_revision,
            me_user_id: current.me_user_id.clone(),
            owner: owner.clone(),
            source: source.clone(),
        });
    }
    Ok(targets)
}
