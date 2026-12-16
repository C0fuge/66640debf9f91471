use crate::{
    App,
    replies::Selection,
    wire::{Failure, Result, Thread},
};
use serde_json::Value;

#[cfg(target_os = "linux")]
use {
    super::{Job as ServiceJob, Life, Service},
    crate::events,
    ch_core::{
        history::{Page, TimestampHistory},
        runtime::{MarkReadError, ReadObservation, incoming_receipt_anchor},
    },
    std::sync::Arc,
    tokio::sync::OwnedMutexGuard,
};

#[cfg(target_os = "linux")]
pub(super) struct Job {
    thread: Thread,
    observed: ReadObservation,
    _action: OwnedMutexGuard<()>,
}

impl App {
    #[cfg(target_os = "linux")]
    pub(super) async fn mark_original_read(
        &self,
        thread: Thread,
        observed: ReadObservation,
    ) -> Result<Value> {
        let action = self.action_lock(&thread).await?;
        self.pinned.admit_with(|| Ok(ServiceJob::MarkRead(Box::new(Job {
            thread,
            observed,
            _action: action,
        })))).await
    }

    #[cfg(target_os = "linux")]
    pub(crate) async fn project_original_read_history(
        &self,
        page: Page,
        thread: Thread,
    ) -> Result<Value> {
        let observed = if let Some(row) = original_anchor(&page)
            && let (Some(owner), Some(generation)) =
                (page.owner_observation(), page.history_generation())
        {
            self.core
                .observe_conversation_read(
                    owner.clone(),
                    thread.chat_key(),
                    generation.clone(),
                    row,
                )
                .await
                .ok()
                .map(|proof| {
                    (
                        row.message_id.clone(),
                        row.id.to_string(),
                        proof.scope_revision().to_owned(),
                        proof.scope_identity().to_owned(),
                        proof,
                    )
                })
        } else {
            None
        };
        let mut value = self.project_reaction_history(page).await?;
        if let Some((message_id, row_key, read_scope_revision, read_scope_identity, observed)) =
            observed
            && let Ok(owner_context) = serde_json::from_value(value["ownerContext"].clone())
            && let Some(selection) = self.text_admissions.replies.remember_read_anchor(
                thread.chat_key(),
                Selection {
                    message_id,
                    row_key,
                    owner_context,
                },
                observed,
            )
        {
            value["readSelection"] =
                serde_json::to_value(selection).map_err(|_| Failure::Internal)?;
            value["readScopeRevision"] = Value::String(read_scope_revision);
            value["readScopeIdentity"] = Value::String(read_scope_identity);
        }
        Ok(value)
    }

    pub(crate) async fn mark_conversation_read(
        &self,
        thread: Thread,
        selection: Selection,
    ) -> Result<Value> {
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (thread, selection);
            Err(Failure::Unsupported)
        }
        #[cfg(target_os = "linux")]
        {
            self.thread(&thread).await?;
            let action = self.action_lock(&thread).await?;
            self.pinned
                .admit_with(|| {
                    let observed = self
                        .text_admissions
                        .replies
                        .take_read_anchor(&thread.chat_key(), &selection)?;
                    Ok(ServiceJob::MarkRead(Box::new(Job {
                        thread,
                        observed,
                        _action: action,
                    })))
                })
                .await
        }
    }
}

#[cfg(target_os = "linux")]
fn original_anchor(page: &Page) -> Option<&ch_db::MessageRow> {
    if page.more_newer
        || page.target.is_some()
        || page.timestamp_history == Some(TimestampHistory::NoProgress)
    {
        return None;
    }
    let message = page
        .messages()
        .filter(|row| incoming_receipt_anchor(row))
        .last()?;
    if page.gaps().any(|gap| {
        !page.messages().any(|boundary| {
            gap.before_message_id.as_deref() == Some(&boundary.message_id)
                && (boundary.sent_at, boundary.id) <= (message.sent_at, message.id)
        })
    }) {
        return None;
    }
    Some(message)
}

#[cfg(target_os = "linux")]
impl Service {
    pub(super) async fn mark_read_work(
        self: &Arc<Self>,
        job: Job,
        _life: Arc<Life>,
    ) -> Result<Value> {
        if self.stop.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        match self.core.mark_conversation_read(job.observed).await {
            Ok(()) => Ok(Value::Null),
            Err(MarkReadError::Conflict) => Err(Failure::Conflict),
            Err(MarkReadError::Unsupported) => Err(Failure::Unsupported),
            Err(MarkReadError::Unavailable) => Err(Failure::Unavailable),
            Err(MarkReadError::OutcomeUnknown) => {
                events::notify(&self.changes, &job.thread.account_id);
                Err(Failure::OutcomeUnknown)
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "read_receipts_tests.rs"]
mod tests;
