//! Atomic admission of an existing application text destination, without creating stubs.
use super::*;
use ch_db::{ConversationRow, MessageRow, TopicRow};
use ch_protocol::{Capabilities, Flag, common::is_valid_id};

/// Persisted destination identities captured while the caller retains its owner storage lease.
#[derive(Clone)]
pub struct TextAdmissionTarget {
    /// Exact persisted account incarnation, including plugin and creation time.
    pub owner: AccountRow,
    /// Existing whole-chat row. It cannot be recreated by the local echo helper.
    pub conversation: ConversationRow,
    /// Existing topic row when sending into a topic.
    pub topic: Option<TopicRow>,
    /// Previously selected confirmed message, rechecked inside admission.
    pub reply: Option<MessageRow>,
}

/// Revocation authorities held by the owned application job through actual settlement.
pub struct TextAdmissionLifetime {
    /// The exact account storage generation; removal revokes it before awaiting its writer.
    pub owner_revoked: CancellationToken,
    /// Closed application admission service. This is not a network run token.
    pub app_closed: CancellationToken,
    /// Original negotiated capability snapshot captured for a silent text intent.
    pub silent_capabilities: Option<Arc<Capabilities>>,
    /// Original connected interval when this is scheduled text.
    #[cfg(target_os = "linux")]
    pub schedule: Option<TextSchedule>,
}

/// Definite rejection or a commit whose outcome could not be established.
#[derive(Debug, thiserror::Error)]
pub enum TextAdmissionError {
    /// No local admission; the transaction was never committed.
    #[error(transparent)]
    Rejected(#[from] OutboxError),
    /// A commit may have succeeded. The caller must never repeat admission automatically.
    #[error("text admission outcome is unknown")]
    CommitUnknown,
}
impl From<ch_db::Error> for TextAdmissionError {
    fn from(error: ch_db::Error) -> Self { Self::Rejected(OutboxError::Db(error)) }
}

impl TextAdmissionTarget {
    pub(super) fn validate(&self, conn: &rusqlite::Connection, params: &MessagesSendParams) -> Result<()> {
        let owner = &self.owner;
        let expected = &self.conversation;
        if !is_valid_id(&params.account_id) || !is_valid_id(&params.chat_id)
            || params.topic_id.as_deref().is_some_and(|id| !is_valid_id(id))
            || params.account_id != owner.account_id || expected.account_id != owner.account_id
            || params.chat_id != expected.chat_id || params.text.trim().is_empty()
            || params.comment_to.is_some() || params.silent == Some(false)
            || params.no_webpage.is_some() || params.effect_id.is_some()
        {
            return Err(OutboxError::InvalidRequest("invalid checked text destination or options".into()));
        }
        if !ch_db::get_account(conn, &owner.account_id)?.is_some_and(|a|
            a.plugin_id == owner.plugin_id && a.created_at == owner.created_at)
        {
            return Err(OutboxError::AdmissionConflict);
        }
        let current = ch_db::get_conversation(conn, &owner.account_id, &params.chat_id)?
            .filter(|c| !c.is_gone && c.id == expected.id && c.created_at == expected.created_at && c.kind == expected.kind)
            .ok_or(OutboxError::AdmissionConflict)?;
        if current.can_post == Some(false) { return Err(OutboxError::AdmissionConflict); }
        match (&self.topic, &params.topic_id) {
            (None, None) => {}
            (Some(expected), Some(id)) if expected.conversation_id == current.id && &expected.topic_id == id => {
                if !ch_db::get_topic(conn, current.id, id)?.is_some_and(|t|
                    !t.is_gone && !t.closed && t.id == expected.id && t.created_at == expected.created_at)
                { return Err(OutboxError::AdmissionConflict); }
            }
            _ => return Err(OutboxError::AdmissionConflict),
        }
        match (&self.reply, &params.reply_to) {
            (None, None) => {}
            (Some(selected), Some(reply)) if reply.quote_text.is_none() && reply.quote_offset.is_none()
                && reply.message_id == selected.message_id && is_valid_id(&reply.message_id)
                && !reply.message_id.starts_with("local:") => {
                let message = ch_db::get_message(conn, current.id, &reply.message_id)?
                    .ok_or(OutboxError::AdmissionConflict)?;
                if selected.conversation_id != current.id || selected.topic_id != params.topic_id
                    || message.id != selected.id || message.created_at != selected.created_at
                    || message.sent_at != selected.sent_at || message.sender_id != selected.sender_id
                    || message.direction != selected.direction || message.topic_id != params.topic_id
                    || message.deleted_at.is_some() || message.is_scheduled || message.action.is_some()
                    || matches!(message.delivery.as_deref(), Some("sending" | "failed"))
                { return Err(OutboxError::AdmissionConflict); }
            }
            _ => return Err(OutboxError::AdmissionConflict),
        }
        Ok(())
    }
}
impl TextAdmissionLifetime {
    fn check(&self, outbox: &Outbox, plugin_id: &str, silent: bool) -> Result<()> {
        if self.owner_revoked.is_cancelled() || self.app_closed.is_cancelled() || outbox.inner.stopping.is_cancelled() {
            return Err(OutboxError::Stopped);
        }
        if silent && !self.silent_capabilities.as_ref().is_some_and(|original| {
            matches!(original.get("send.silent"), Some(Flag::Bool(true)))
                && outbox.inner.transport.negotiated_capabilities(plugin_id)
                    .is_some_and(|current| Arc::ptr_eq(&current, original))
        }) {
            return Err(OutboxError::AdmissionConflict);
        }
        Ok(())
    }
}
impl Outbox {
    /// Atomically recheck a text destination and insert one fresh echo/queued item.
    /// The caller must retain the exact owner's storage read guard until this function settles.
    /// The last successful lifetime check is the logical admission point: a later remover
    /// waits for that guard before deleting old rows/namespace and allowing ID reuse.
    pub fn enqueue_text_checked(
        &self,
        target: &TextAdmissionTarget,
        params: MessagesSendParams,
        lifetime: &TextAdmissionLifetime,
        sender: Option<EchoSender>,
    ) -> std::result::Result<OutboxItem, TextAdmissionError> {
        self.enqueue_original_text(target, params, lifetime, sender, #[cfg(target_os = "linux")] None)
    }

    /// Admit a single notification reply. The durable marker forbids generic dispatch
    /// or restart recovery when the original native publication scope is gone.
    #[cfg(target_os = "linux")]
    pub fn enqueue_notification_text(
        &self,
        target: &TextAdmissionTarget,
        params: MessagesSendParams,
        lifetime: &TextAdmissionLifetime,
        original: &NotificationText,
    ) -> std::result::Result<OutboxItem, TextAdmissionError> {
        if !original.matches(target, &params) {
            return Err(OutboxError::AdmissionConflict.into());
        }
        self.enqueue_original_text(target, params, lifetime, None, Some(original))
    }

    fn enqueue_original_text(
        &self,
        target: &TextAdmissionTarget,
        mut params: MessagesSendParams,
        lifetime: &TextAdmissionLifetime,
        sender: Option<EchoSender>,
        #[cfg(target_os = "linux")] notification: Option<&NotificationText>,
    ) -> std::result::Result<OutboxItem, TextAdmissionError> {
        let plugin_id = &target.owner.plugin_id;
        let silent = params.silent == Some(true);
        #[cfg(target_os = "linux")]
        if match (&lifetime.schedule, params.schedule_at) {
            (None, None) => false,
            (Some(original), Some(_)) => !original.matches(&params, target),
            _ => true,
        } { return Err(OutboxError::AdmissionConflict.into()); }
        #[cfg(not(target_os = "linux"))]
        if params.schedule_at.is_some() { return Err(OutboxError::ManagedUnavailable.into()); }
        lifetime.check(self, plugin_id, silent)?;
        params.client_id = None;
        let account = &target.owner.account_id;
        let request = OutboxRequest::SendText(params.clone());
        let (applied, item) = {
            let ingest = self.inner.ingest();
            let tx = ingest.db().transaction()?;
            target.validate(&tx, &params)?;
            lifetime.check(self, plugin_id, silent)?;
            let client_id: String = tx.query_row("SELECT lower(hex(randomblob(16)))", [], |row| row.get(0))
                .map_err(ch_db::Error::from)?;
            let inserted = self.insert_in(&ingest, &tx, account, &client_id, &request, sender.as_ref())?;
            #[cfg(test)] self.at_text("before-commit");
            lifetime.check(self, plugin_id, silent)?;
            #[cfg(target_os = "linux")]
            let original = match notification {
                Some(original) => {
                    let frame = ScheduledTextFrame::for_notification(&self.inner, original, target, &params, &inserted.1)?;
                    if !frame.target_current(&tx) {
                        return Err(OutboxError::AdmissionConflict.into());
                    }
                    tx.execute("UPDATE outbox SET params_json=?2 WHERE id=?1",
                        rusqlite::params![inserted.1.id, serde_json::to_string(frame.stored()).map_err(OutboxError::from)?])
                        .map_err(ch_db::Error::from)?;
                    Some(frame)
                }
                None => lifetime.schedule.as_ref()
                    .map(|original| ScheduledTextFrame::new(&self.inner, original, target, &params, &inserted.1))
                    .transpose()?,
            };
            #[cfg(target_os = "linux")]
            let original = original.map(|frame| -> Result<_> {
                let mut pending = scheduled_text::lock(&self.inner.scheduled_text);
                pending.retain(|_, frame| frame.live());
                if !frame.live() || pending.len() >= scheduled_text::CAPACITY {
                    return Err(OutboxError::ManagedUnavailable);
                }
                Ok((frame, pending))
            }).transpose()?;
            #[cfg(target_os = "linux")]
            let inserted = (inserted.0, OutboxItem { retry_blocked: notification.is_some(), ..inserted.1 });
            #[cfg(target_os = "linux")]
            let _notification_admission = notification.map(|notification| {
                notification.enter().ok_or(OutboxError::AdmissionConflict)
            }).transpose()?;
            #[cfg(target_os = "linux")]
            if notification.is_some_and(|notification| !notification.matches(target, &params)) {
                return Err(OutboxError::AdmissionConflict.into());
            }
            #[cfg(test)] self.at_text("linearized");
            tx.commit().map_err(|_| TextAdmissionError::CommitUnknown)?;
            #[cfg(target_os = "linux")]
            if let Some((frame, mut pending)) = original {
                pending.insert(client_id, frame);
            }
            inserted
        };
        #[cfg(test)] self.at_text("committed");
        if let Some(applied) = applied { self.inner.publish(OutboxChange::Ingested(applied)); }
        self.inner.publish(OutboxChange::Item(item.clone()));
        // A scheduling failure cannot turn a known durable admission into a refusal.
        if Self::refresh_worker(&self.inner, account).is_err() {
            tracing::warn!(account, id=item.id, "outbox: text admitted but worker refresh failed");
        }
        Ok(item)
    }
    #[cfg(test)]
    fn at_text(&self, phase: &str) {
        let checkpoint = self.inner.text_checkpoint.lock().unwrap().clone();
        if let Some(checkpoint) = checkpoint { checkpoint(phase); }
    }
}

#[cfg(test)]
#[path = "text_admission_tests.rs"]
mod tests;
