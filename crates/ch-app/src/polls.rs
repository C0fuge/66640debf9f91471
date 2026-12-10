//! Typed poll creation and actions on stored polls.
use crate::{App, wire::{Result, Thread}};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
pub(crate) struct PollSettings {
    pub anonymous: bool,
    pub multiple: bool,
    pub quiz: Option<Quiz>,
}

#[derive(Deserialize)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
pub(crate) struct Quiz {
    pub correct_option: u64,
    pub solution: Option<String>,
}

impl Default for PollSettings {
    fn default() -> Self {
        Self { anonymous: true, multiple: false, quiz: None }
    }
}

pub(crate) enum Operation { Vote(Vec<String>), Close, Refresh }
impl App {
    pub(crate) async fn create_poll(&self,thread:Thread,question:String,options:Vec<String>,settings:PollSettings)->Result<Value> {
        let guard=self.action_lock(&thread).await?;
        self.pinned.create_poll(thread,question,options,settings,guard).await
    }

    pub(crate) async fn poll_action(&self,thread:Thread,id:String,operation:Operation)->Result<Value> {
        let guard=self.action_lock(&thread).await?;
        self.pinned.poll_action(thread,id,operation,guard,self.changes.clone()).await
    }
}
