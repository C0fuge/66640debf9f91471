use super::{BTreeSet, Job, Life, Service, Target, filter_cleared, is_valid_id, json, projection};
use crate::wire::{Failure, Result, Thread};
use ch_protocol::{
    Timestamp,
    dto::{Direction, Message},
    methods::{HistorySampleBeforeParams, HistorySampleBeforeResult},
};
use serde_json::Value;
use std::sync::Arc;

const METHOD: &str = "history.sample_before";
const LIMIT: u32 = 100;

impl Service {
    pub(crate) async fn sample_history_before(
        self: &Arc<Self>,
        thread: Thread,
        before_at: Timestamp,
    ) -> Result<Value> {
        if thread.topic_id.is_some()
            || !is_valid_id(&thread.account_id)
            || !is_valid_id(&thread.chat_id)
            || before_at.unix_millis() <= 0
        {
            return Err(Failure::Invalid);
        }
        self.admit(Job::HistorySample { thread, before_at }).await
    }

    pub(super) async fn history_sample_work(
        &self,
        thread: Thread,
        before_at: Timestamp,
        life: Arc<Life>,
    ) -> Result<Value> {
        let owner = self.core.accounts().storage_observation_for(&thread.account_id).await?;
        let plugin = owner.owner().plugin_id.clone();
        let caps = self.core.host().plugin_state(&plugin)
            .and_then(|state| state.capabilities().cloned())
            .ok_or(Failure::Unavailable)?;
        if !matches!(caps.get(METHOD), Some(ch_protocol::Flag::Bool(true))) {
            return Err(Failure::Unsupported);
        }
        let run = self.core.host().running_account_token(&plugin, &thread.account_id)
            .ok_or(Failure::Unavailable)?;
        self.live(&owner, &run, &caps, METHOD)?;
        let binding = self.core.accounts().storage_binding_for_observation(&owner).await?;
        let scope = thread.clone();
        let target = self.read("capture", life.clone(), binding, move |db| Target::capture(db, &scope)).await?;
        self.live(&owner, &run, &caps, METHOD)?;

        let params = HistorySampleBeforeParams {
            account_id: thread.account_id.clone(),
            chat_id: thread.chat_id.clone(),
            before_at,
            limit: LIMIT,
        };
        let raw = self.call_read(&plugin, METHOD, serde_json::to_value(params).map_err(|_| Failure::Invalid)?, &run).await?;
        self.live(&owner, &run, &caps, METHOD)?;
        let mut page: HistorySampleBeforeResult = serde_json::from_value(raw).map_err(|_| Failure::Internal)?;
        check_sample(&thread, before_at, &page.messages)?;
        page.messages.sort_by(|a, b| b.sent_at.cmp(&a.sent_at).then_with(|| a.id.cmp(&b.id)));

        // Observe the current clear fence without ingesting rows or touching any
        // gap/cursor state. Sample rows do not carry action or navigation proofs.
        let binding = self.core.accounts().storage_binding_for_observation(&owner).await?;
        let lease = self.history.projection_lease(&owner).await?;
        let generations = vec![target.generation.clone()];
        let value = self.read("projection", life.clone(), binding, move |db| {
            target.check(db, &thread)?;
            lease.check_generation(db.conn(), &target.generation)?;
            let items = filter_cleared(db, target.chat.id, page.messages)?
                .into_iter().map(|message| json!({
                    "messageId": message.id,
                    "sentAt": message.sent_at.unix_millis().to_string(),
                    "text": message.text.map(|text| excerpt(&text, 2048)),
                    "senderName": message.sender_name.or(message.sender_title).map(|name| excerpt(&name, 128)),
                    "hasAttachment": message.media.is_some() || message.ext.as_ref()
                        .and_then(|ext| ext.get("max"))
                        .and_then(|max| max.get("has_attachments")) == Some(&Value::Bool(true)),
                })).collect::<Vec<_>>();
            Ok(json!({
                "thread": thread,
                "beforeAt": before_at,
                "historyGeneration": projection::generation(&target.generation),
                "items": items,
            }))
        }).await?;
        self.validate_history_projection(&owner, generations, life).await?;
        self.live(&owner, &run, &caps, METHOD)?;
        Ok(value)
    }
}

fn check_sample(thread: &Thread, before_at: Timestamp, messages: &[Message]) -> Result<()> {
    let mut ids = BTreeSet::new();
    if messages.len() > LIMIT as usize || messages.iter().any(|message| {
        message.topic_id.is_some()
            || message.chat_id != thread.chat_id
            || message.sent_at >= before_at
            || !matches!(message.direction, Direction::In | Direction::Out)
            || !is_valid_id(&message.id)
            || message.id.starts_with("local:")
            || !ids.insert(&message.id)
    }) {
        return Err(Failure::Internal);
    }
    Ok(())
}

fn excerpt(value: &str, max_chars: usize) -> String {
    match value.char_indices().nth(max_chars) {
        Some((index, _)) => format!("{}…", &value[..index]),
        None => value.to_owned(),
    }
}
