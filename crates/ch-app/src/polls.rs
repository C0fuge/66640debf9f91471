//! Stored poll actions; no creation path or renderer-selected RPC.
use crate::{App, wire::{Result, Thread}};
use serde_json::Value;
pub(crate) enum Operation { Vote(Vec<String>), Close, Refresh }
impl App {
    pub(crate) async fn poll_action(&self,thread:Thread,id:String,operation:Operation)->Result<Value> {
        let guard=self.action_lock(&thread).await?;
        self.pinned.poll_action(thread,id,operation,guard,self.changes.clone()).await
    }
}
