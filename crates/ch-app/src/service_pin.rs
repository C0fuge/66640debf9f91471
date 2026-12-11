//! Read-only navigation from one exact service pin in the original history.
use super::{AccountStorageObservation, Job, Life, Service, Target};
use crate::{
    projection,
    replies::Selection,
    service_timeline,
    wire::{Failure, Result, Thread},
};
use ch_core::history::HistoryError;
use ch_db::{HistoryGeneration, MessageRow, rusqlite::Connection};
use ch_protocol::{Flag, Timestamp, common::is_valid_id, methods::MessagesGetParams};
use serde_json::Value;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

const METHOD: &str = "messages.get";

pub(super) struct Open {
    thread: Thread,
    selection: Selection,
    generation: String,
    target_message_id: String,
    limit: u32,
    owner: AccountStorageObservation,
    caller: CancellationToken,
}

#[derive(Clone)]
struct Source {
    thread: Thread,
    scope: Target,
    row: MessageRow,
    target: String,
}

impl Source {
    fn check(&self, conn: &Connection) -> Result<()> {
        let current = ch_db::get_conversation(conn, &self.thread.account_id, &self.thread.chat_id)?
            .filter(|row| !row.is_gone)
            .ok_or(Failure::Missing)?;
        if current.id != self.scope.chat.id
            || current.created_at != self.scope.chat.created_at
            || current.kind != self.scope.chat.kind
            || current.is_forum != self.scope.chat.is_forum
        {
            return Err(Failure::Conflict);
        }
        ch_db::check_history_generation(conn, &self.scope.generation)
            .map_err(|_| Failure::Conflict)?;
        if let Some(topic) = &self.scope.topic
            && !ch_db::get_topic(conn, current.id, &topic.topic_id)?.is_some_and(|row| {
                row.id == topic.id
                    && row.created_at == topic.created_at
                    && !row.is_gone
                    && !row.hidden
            })
        {
            return Err(Failure::Conflict);
        }
        if ch_db::get_message(conn, current.id, &self.row.message_id)?.as_ref() != Some(&self.row)
            || service_timeline::pin_target(conn, &current, &self.row, true)?.as_deref()
                != Some(self.target.as_str())
        {
            return Err(Failure::Conflict);
        }
        Ok(())
    }

    fn generation(&self) -> &HistoryGeneration {
        &self.scope.generation
    }
}

impl Service {
    pub(crate) async fn open_service_pin(
        self: &Arc<Self>,
        thread: Thread,
        selection: Selection,
        generation: String,
        target_message_id: String,
        limit: u32,
        caller: CancellationToken,
    ) -> Result<Value> {
        if !is_valid_id(&thread.account_id)
            || !is_valid_id(&thread.chat_id)
            || thread
                .topic_id
                .as_deref()
                .is_some_and(|id| !is_valid_id(id))
            || !selection.bounded()
            || !is_valid_id(&target_message_id)
            || target_message_id.starts_with("local:")
            || generation.is_empty()
            || generation.len() > 128
            || !(1..=100).contains(&limit)
        {
            return Err(Failure::Invalid);
        }
        let owner = self
            .replies
            .replies
            .resolve(&thread.account_id, &selection)?;
        self.admit(Job::OpenServicePin(Box::new(Open {
            thread,
            selection,
            generation,
            target_message_id,
            limit,
            owner,
            caller,
        })))
        .await
    }

    pub(super) async fn open_service_pin_work(
        self: &Arc<Self>,
        open: Open,
        life: Arc<Life>,
    ) -> Result<Value> {
        let Open {
            thread,
            selection,
            generation,
            target_message_id,
            limit,
            owner,
            caller,
        } = open;
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&owner)
            .await?;
        let telegram = owner.owner().plugin_id == "telegram";
        let source = self
            .read_with_enabled(
                "service_pin_source",
                life.clone(),
                binding,
                false,
                move |db| {
                    let scope = Target::capture(db, &thread)?;
                    if generation != projection::generation(&scope.generation) {
                        return Err(Failure::Conflict);
                    }
                    let row = ch_db::get_message(db.conn(), scope.chat.id, &selection.message_id)?
                        .ok_or(Failure::Missing)?;
                    if row.id.to_string() != selection.row_key || row.topic_id != thread.topic_id {
                        return Err(Failure::Conflict);
                    }
                    let target =
                        service_timeline::pin_target(db.conn(), &scope.chat, &row, telegram)?
                            .ok_or(Failure::Missing)?;
                    if target != target_message_id {
                        return Err(Failure::Conflict);
                    }
                    Ok(Source {
                        thread,
                        scope,
                        row,
                        target,
                    })
                },
            )
            .await?;
        if caller.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        let scope = source.thread.chat_key();
        let open = || {
            self.history
                .open_cached_message_owned(&scope, &source.target, limit, &owner)
        };
        let page = match open().await {
            Ok(page) => page,
            Err(HistoryError::UnknownMessage(_)) if telegram => {
                self.fetch_service_pin(&source, &owner, &caller, life.clone())
                    .await?;
                open().await.map_err(|error| match error {
                    HistoryError::UnknownMessage(_) => Failure::Missing,
                    error => Failure::from(error),
                })?
            }
            Err(HistoryError::UnknownMessage(_)) => return Err(Failure::Missing),
            Err(error) => return Err(Failure::from(error)),
        };
        if page.owner_observation() != Some(&owner)
            || page.history_generation() != Some(source.generation())
            || page.target.as_deref() != Some(source.target.as_str())
        {
            return Err(Failure::Conflict);
        }
        let target = {
            let mut matching = page
                .messages()
                .filter(|row| row.message_id == source.target);
            let target = matching.next().cloned().ok_or(Failure::Missing)?;
            if matching.next().is_some()
                || !service_timeline::matches_pin_target(&source.row, &target)
            {
                return Err(Failure::Conflict);
            }
            target
        };
        let lease = self.history.projection_lease(&owner).await?;
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&owner)
            .await?;
        let current = source.clone();
        let expected = target.clone();
        let still_waiting = caller.clone();
        let mut value = self
            .read_with_enabled(
                "service_pin_project",
                life.clone(),
                binding,
                false,
                move |db| {
                    current.check(db.conn())?;
                    lease.check_generation(db.conn(), current.generation())?;
                    if still_waiting.is_cancelled()
                        || ch_db::get_message(db.conn(), current.scope.chat.id, &current.target)?
                            .as_ref()
                            != Some(&expected)
                    {
                        return Err(Failure::Conflict);
                    }
                    crate::reactions::project_cached_history(db, page)
                },
            )
            .await?;
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&owner)
            .await?;
        self.read_with_enabled("service_pin_adopt", life, binding, false, move |db| {
            source.check(db.conn())?;
            if ch_db::get_message(db.conn(), source.scope.chat.id, &source.target)?.as_ref()
                != Some(&target)
            {
                return Err(Failure::Conflict);
            }
            Ok(())
        })
        .await?;
        if owner.is_revoked() || caller.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        let context = self
            .replies
            .replies
            .register(owner.clone())
            .ok_or(Failure::Unavailable)?;
        value["ownerContext"] = serde_json::to_value(context).map_err(|_| Failure::Internal)?;
        Ok(value)
    }

    async fn fetch_service_pin(
        &self,
        source: &Source,
        owner: &AccountStorageObservation,
        caller: &CancellationToken,
        life: Arc<Life>,
    ) -> Result<()> {
        let plugin = &owner.owner().plugin_id;
        let caps = self
            .core
            .host()
            .plugin_state(plugin)
            .and_then(|state| state.capabilities().cloned())
            .filter(|caps| matches!(caps.get(METHOD), Some(Flag::Bool(true))))
            .ok_or(Failure::Unsupported)?;
        let run = self
            .core
            .host()
            .connected_account_token(plugin, &source.thread.account_id)
            .ok_or(Failure::Unavailable)?;
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(owner)
            .await?;
        let checked = source.clone();
        self.read(
            "service_pin_native_scope",
            life.clone(),
            binding,
            move |db| checked.check(db.conn()),
        )
        .await?;
        if caller.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        self.live(owner, &run, &caps, METHOD)?;
        let params = MessagesGetParams {
            account_id: source.thread.account_id.clone(),
            chat_id: source.thread.chat_id.clone(),
            message_id: source.target.clone(),
        };
        let kept_owner = self
            .core
            .accounts()
            .storage_binding_for_observation(owner)
            .await?;
        let checked = source.clone();
        let original_run = run.clone();
        let waiting = caller.clone();
        let stopped = self.stop.clone();
        let not_after = Timestamp::from_unix_millis(source.row.sent_at).ok_or(Failure::Conflict)?;
        let target = self
            .core
            .read_reviewed_service_pin(
                plugin,
                params,
                source.thread.topic_id.clone(),
                not_after,
                run.child_token(),
                move |db| {
                    !kept_owner.is_revoked()
                        && !stopped.is_cancelled()
                        && !original_run.is_cancelled()
                        && !waiting.is_cancelled()
                        && checked.check(db.conn()).is_ok()
                },
            )
            .await
            .map_err(|error| Failure::from(&error))?;
        self.live(owner, &run, &caps, METHOD)?;
        let message = target.ok_or(Failure::Missing)?;
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(owner)
            .await?;
        let owner = owner.clone();
        let caller = caller.clone();
        let stopped = self.stop.clone();
        let source = source.clone();
        let applied = self
            .core
            .ingest()
            .with_ingest(move |ingest| {
                let (_binding, _life) = (binding, life);
                ingest.apply_original_service_pin_target(
                    &owner,
                    &source.thread.chat_key(),
                    source.generation(),
                    &message,
                    |conn| {
                        !run.is_cancelled()
                            && !stopped.is_cancelled()
                            && !caller.is_cancelled()
                            && source.check(conn).is_ok()
                    },
                )
            })
            .await
            .map_err(|_| Failure::Unavailable)?
            .map_err(|_| Failure::Conflict)?;
        self.core.bus().publish_local("servicePin", applied);
        Ok(())
    }
}

#[cfg(test)]
#[path = "service_pin_tests.rs"]
mod tests;
