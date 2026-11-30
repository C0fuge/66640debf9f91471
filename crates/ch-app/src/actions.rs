//! Typed application mutations. No renderer-selected plugin or arbitrary RPC method.
use crate::{App, bridge::validate_spans, wire::{Failure, Result, Span, Thread}};
use ch_protocol::dto::Entity;
use serde_json::Value;

impl App {
    // Concurrent clicks cannot mutate a thread twice while a response is pending.
    pub(crate) async fn action_lock(&self, thread: &Thread) -> Result<tokio::sync::OwnedMutexGuard<()>> {
        let key = serde_json::to_string(thread).map_err(|_| Failure::Invalid)?;
        let lock = {
            let mut locks = self.action_locks.lock().unwrap_or_else(|e| e.into_inner());
            locks.retain(|_, weak| weak.strong_count() > 0);
            let lock = locks.get(&key).and_then(std::sync::Weak::upgrade)
                .unwrap_or_else(|| std::sync::Arc::new(tokio::sync::Mutex::new(())));
            locks.insert(key, std::sync::Arc::downgrade(&lock));
            lock
        };
        lock.try_lock_owned().map_err(|_| Failure::Conflict)
    }

    pub(crate) async fn edit_text(&self, thread: Thread, id: String, text: String, spans: Vec<Span>) -> Result<Value> {
        if text.trim().is_empty() { return Err(Failure::Invalid); }
        let entities: Vec<Entity> = spans.into_iter().map(Entity::from).collect();
        validate_spans(&text, &entities)?;
        let guard=self.action_lock(&thread).await?;
        self.pinned.ordinary_action(thread,crate::pinned::OrdinaryIntent::Edit {id,text,entities},guard,self.changes.clone()).await
    }

    pub(crate) async fn delete_messages(&self, thread: Thread, ids: Vec<String>, revoke: bool) -> Result<Value> {
        let guard=self.action_lock(&thread).await?;
        self.pinned.ordinary_action(thread,crate::pinned::OrdinaryIntent::Delete {ids,revoke},guard,self.changes.clone()).await
    }

    pub(crate) async fn pin_message(&self, thread: Thread, id: String, silent: Option<bool>) -> Result<Value> {
        let guard=self.action_lock(&thread).await?;
        self.pinned.ordinary_action(thread,crate::pinned::OrdinaryIntent::Pin {id,silent},guard,self.changes.clone()).await
    }
}

#[cfg(test)]
#[path = "actions_tests.rs"]
mod tests;
