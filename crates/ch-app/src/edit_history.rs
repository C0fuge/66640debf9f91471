use super::contacts_controls::bot_reads::HistorySource;
use super::{Job as ServiceJob, Life, Service, Target, is_valid_id, json};
use crate::{
    replies::Selection,
    wire::{Failure, Result, Thread},
};
use ch_core::runtime::AccountStorageObservation;
use ch_db::rusqlite::params;
use serde_json::Value;
use std::sync::Arc;

const PAGE: usize = 16;
const TEXT_LIMIT: i64 = 4096;
const BYTE_BUDGET: usize = 96 * 1024;

pub(super) struct Job {
    thread: Thread,
    selection: Selection,
    owner: AccountStorageObservation,
    before: Option<i64>,
}

fn cursor(raw: &str) -> Result<i64> {
    raw.parse::<i64>()
        .ok()
        .filter(|id| *id > 0 && id.to_string() == raw)
        .ok_or(Failure::Invalid)
}

impl Service {
    pub(crate) async fn list_edit_history(
        self: &Arc<Self>,
        thread: Thread,
        selection: Selection,
        owner: AccountStorageObservation,
        before: Option<String>,
    ) -> Result<Value> {
        if !is_valid_id(&thread.account_id)
            || !is_valid_id(&thread.chat_id)
            || !thread.topic_id.as_deref().is_none_or(is_valid_id)
        {
            return Err(Failure::Invalid);
        }
        let before = before.as_deref().map(cursor).transpose()?;
        self.admit(ServiceJob::EditHistory(Box::new(Job {
            thread,
            selection,
            owner,
            before,
        })))
        .await
    }

    pub(super) async fn edit_history_work(&self, job: Job, life: Arc<Life>) -> Result<Value> {
        let Job {
            thread,
            selection,
            owner,
            before,
        } = job;
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&owner)
            .await?;
        let lease = self.history.projection_lease(&owner).await?;
        let (generation, value) = self.read_with_enabled("edit_history", life.clone(), binding, false, move |db| {
            let target = Target::capture(db, &thread)?;
            lease.check_generation(db.conn(), &target.generation)?;
            HistorySource::capture(db, &thread, &selection)?;
            let row = cursor(&selection.row_key)?;
            let conn = db.conn();
            let (current, current_truncated) = conn.query_row(
                "SELECT substr(text,1,?2), coalesce(length(text)>?2,0) FROM message WHERE id=?1",
                params![row, TEXT_LIMIT],
                |row| Ok((row.get::<_,Option<String>>(0)?, row.get::<_,bool>(1)?)),
            ).map_err(ch_db::Error::from)?;
            let mut query = conn.prepare_cached(
                "SELECT id, substr(text,1,?3), coalesce(length(text)>?3,0), replaced_at
                 FROM message_version WHERE message_id=?1 AND (?2 IS NULL OR id<?2)
                 ORDER BY id DESC LIMIT ?4",
            ).map_err(ch_db::Error::from)?;
            let mut rows = query.query(params![row, before, TEXT_LIMIT, PAGE as i64 + 1])
                .map_err(ch_db::Error::from)?;
            let mut bytes = serde_json::to_vec(&current).map_err(|_| Failure::Internal)?.len();
            let mut entries = Vec::new();
            let mut last_id = None;
            let mut next_before = None;
            while let Some(row) = rows.next().map_err(ch_db::Error::from)? {
                let (id, text, truncated, at): (i64, Option<String>, bool, i64) = (
                    row.get(0).map_err(ch_db::Error::from)?, row.get(1).map_err(ch_db::Error::from)?,
                    row.get(2).map_err(ch_db::Error::from)?, row.get(3).map_err(ch_db::Error::from)?,
                );
                let entry = json!({"id":id.to_string(),"text":text,"truncated":truncated,"replacedAt":at.to_string()});
                bytes += serde_json::to_vec(&entry).map_err(|_|Failure::Internal)?.len() + 1;
                if entries.len() == PAGE || bytes > BYTE_BUDGET {
                    next_before = last_id;
                    break;
                }
                entries.push(entry);
                last_id = Some(id.to_string());
            }
            Ok((target.generation, json!({
                "thread":thread,"messageId":selection.message_id,"rowKey":selection.row_key,
                "currentText":current,"currentTruncated":current_truncated,
                "entries":entries,"nextBefore":next_before
            })))
        }).await?;
        self.validate_history_projection(&owner, vec![generation], life)
            .await?;
        Ok(value)
    }
}
