//! Typed ordinary poll creation and actions on stored polls.
use crate::{App, wire::{Result, Thread}};
use serde_json::Value;
pub(crate) enum Operation { Vote(Vec<String>), Close, Refresh }
impl App {
    pub(crate) async fn create_poll(&self,thread:Thread,question:String,options:Vec<String>)->Result<Value> {
        let guard=self.action_lock(&thread).await?;
        self.pinned.create_poll(thread,question,options,guard).await
    }

    pub(crate) async fn poll_action(&self,thread:Thread,id:String,operation:Operation)->Result<Value> {
        let guard=self.action_lock(&thread).await?;
        self.pinned.poll_action(thread,id,operation,guard,self.changes.clone()).await
    }
}
