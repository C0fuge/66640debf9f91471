//! Addressed cached topics and partial original-owner native-page materialization.
use super::*;
use ch_protocol::methods::{TopicsListParams,TopicsListResult};
use serde::{Deserialize,Serialize};
use std::{collections::BTreeMap,time::{Duration,Instant}};

#[derive(Clone,Copy,Deserialize,Serialize,PartialEq,Eq)]
#[serde(rename_all="camelCase")]
pub(crate) enum Source {Cache,Remote}
#[derive(Clone,PartialEq,Eq)]
struct Parent {row:i64,birth:i64}
impl Parent {
    fn from(row:&ConversationRow)->Self {Self {row:row.id,birth:row.created_at}}
    fn check(&self,row:&ConversationRow)->Result<()> {if *self!=Self::from(row) {Err(Failure::Conflict)} else {Ok(())}}
}
#[derive(Clone)]
enum Point {Cache(ch_db::TopicPageKey),Remote {cursor:String,run:CancellationToken}}
#[derive(Clone)]
pub(super) struct Remote {pub(super) owner:AccountStorageObservation,pub(super) caps:Arc<Capabilities>,pub(super) run:CancellationToken}
#[derive(Clone)]
struct Context {owner:AccountStorageObservation,thread:Thread,source:Source,parent:Parent,point:Point,expires:Instant}
#[derive(Default)]
pub(super) struct Cursors(BTreeMap<String,Context>);
impl Cursors {
    pub(super) fn clear(&mut self) {self.0.clear();}
    fn prune(&mut self) {let now=Instant::now();self.0.retain(|_,item|item.expires>now && !item.owner.is_revoked()
        && !matches!(&item.point,Point::Remote {run,..} if run.is_cancelled()));}
    fn resolve(&mut self,token:&str,owner:&AccountStorageObservation,thread:&Thread,source:Source)->Result<Context> {
        self.prune();self.0.get(token).filter(|item|item.owner==*owner && item.owner.owner().created_at==owner.owner().created_at
            && item.owner.owner().plugin_id==owner.owner().plugin_id && item.thread==*thread && item.source==source)
            .cloned().ok_or(Failure::Conflict)
    }
    fn issue(&mut self,owner:AccountStorageObservation,thread:Thread,source:Source,parent:Parent,point:Point)->Result<String> {
        self.prune();if self.0.len()>=128 {return Err(Failure::Conflict);}
        let mut bytes=[0u8;16];getrandom::fill(&mut bytes).map_err(|_|Failure::Internal)?;
        let token=bytes.iter().map(|byte|format!("{byte:02x}")).collect::<String>();
        if self.0.contains_key(&token) {return Err(Failure::Internal);}
        self.0.insert(token.clone(),Context {owner,thread,source,parent,point,expires:Instant::now()+Duration::from_secs(600)});Ok(token)
    }
}
pub(super) fn parent(db:&Db,thread:&Thread)->Result<ConversationRow> {
    let row=ch_db::get_conversation(db.conn(),&thread.account_id,&thread.chat_id)?.filter(|row|!row.is_gone).ok_or(Failure::Missing)?;
    if row.kind!="group" || row.is_forum!=Some(true) {return Err(Failure::Unsupported);}Ok(row)
}
pub(super) fn summary(thread:&Thread,row:TopicRow)->Result<Value> {
    if !is_valid_id(&row.topic_id) || row.topic_id.starts_with("local:") || row.is_gone
        || row.title.len()>32768 || row.icon_emoji.as_ref().is_some_and(|value|value.len()>32768)
        || row.last_message_preview.as_ref().is_some_and(|value|value.len()>32768)
        || row.icon_custom_emoji_id.as_deref().is_some_and(|id|!is_valid_id(id))
        || row.unread_count<0 || row.unread_mentions<0 || row.unread_reactions<0 {return Err(Failure::Internal);}
    Ok(json!({"thread":Thread {topic_id:Some(row.topic_id),..thread.clone()},"title":row.title,
        "iconEmoji":row.icon_emoji,"iconCustomEmojiId":row.icon_custom_emoji_id,
        "iconColor":row.icon_color.filter(|value|(0..=0xffffff).contains(value)),"isGeneral":row.is_general,
        "pinned":row.pinned,"closed":row.closed,"hidden":row.hidden,
        "unreadCount":row.unread_count.to_string(),"unreadMentions":row.unread_mentions.to_string(),"unreadReactions":row.unread_reactions.to_string(),
        "lastMessageAt":row.last_message_at.map(|value|value.to_string()),"lastMessagePreview":row.last_message_preview}))
}
fn valid_thread(thread:&Thread)->bool {
    is_valid_id(&thread.account_id) && is_valid_id(&thread.chat_id) && thread.topic_id.as_deref().is_none_or(is_valid_id)
}
impl Service {
    pub(crate) async fn topics(self:&Arc<Self>,thread:Thread,source:Source,limit:u32,cursor:Option<String>)->Result<Value> {
        if !valid_thread(&thread) || thread.topic_id.is_some() || !(1..=100).contains(&limit)
            || cursor.as_ref().is_some_and(|value|value.is_empty() || value.len()>4096) {return Err(Failure::Invalid);}
        self.admit(Job::Topics {thread,source,limit,cursor}).await
    }
    pub(crate) async fn get_topic(self:&Arc<Self>,thread:Thread)->Result<Value> {
        if !valid_thread(&thread) || thread.topic_id.is_none() {return Err(Failure::Invalid);}
        self.admit(Job::GetTopic {thread}).await
    }
    pub(super) async fn get_topic_work(&self,thread:Thread,life:Arc<Life>)->Result<Value> {
        let owner=self.core.accounts().storage_observation_for(&thread.account_id).await?;
        let binding=self.core.accounts().storage_binding_for_observation(&owner).await?;
        let result=self.read_with_enabled("topics_cache",life,binding,false,move|db| {
            let chat=parent(db,&thread)?;
            let row=ch_db::get_topic(db.conn(),chat.id,thread.topic_id.as_ref().ok_or(Failure::Invalid)?)?
                .filter(|row|!row.is_gone).ok_or(Failure::Missing)?;summary(&thread,row)
        }).await?;
        if owner.is_revoked() || self.stop.is_cancelled() {return Err(Failure::Unavailable);}Ok(result)
    }
    pub(super) async fn topics_work(&self,thread:Thread,source:Source,limit:u32,cursor:Option<String>,life:Arc<Life>)->Result<Value> {
        let _request_life=life.clone();
        let owner=self.core.accounts().storage_observation_for(&thread.account_id).await?;
        let remote=if source==Source::Remote {
            let plugin=&owner.owner().plugin_id;
            let caps=self.core.host().plugin_state(plugin).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
            if !caps.has("topics") {return Err(Failure::Unsupported);}
            let run=self.core.host().running_account_token(plugin,&thread.account_id).ok_or(Failure::Unavailable)?;
            self.live(&owner,&run,&caps,"topics")?;Some(Remote {owner:owner.clone(),caps,run})
        } else {None};
        let previous=cursor.as_deref().map(|token|self.topic_cursors.lock().unwrap_or_else(|e|e.into_inner()).resolve(token,&owner,&thread,source)).transpose()?;
        // A cursor never upgrades its originally observed owner from fresh SQL metadata.
        let owner=previous.as_ref().map(|context|context.owner.clone()).unwrap_or(owner);
        let binding=self.core.accounts().storage_binding_for_observation(&owner).await?;let scope=thread.clone();let expected=previous.as_ref().map(|context|context.parent.clone());
        let chat=self.read_with_enabled("topics_capture",life.clone(),binding,source==Source::Remote,move|db| {
            let row=parent(db,&scope)?;if let Some(expected)=expected {expected.check(&row)?;}Ok(row)
        }).await?;
        let target=Parent::from(&chat);let final_remote=remote.clone();
        let (rows,next)=match source {
            Source::Cache=> {
                let after=match previous.map(|value|value.point) {Some(Point::Cache(key))=>Some(key),None=>None,_=>return Err(Failure::Invalid)};
                let binding=self.core.accounts().storage_binding_for_observation(&owner).await?;let scope=thread.clone();let check=target.clone();
                self.read_with_enabled("topics_cache",life,binding,false,move|db| {
                    check.check(&parent(db,&scope)?)?;
                    let mut rows=ch_db::list_topics_page(db.conn(),chat.id,after.as_ref(),limit+1)?;
                    let more=rows.len()>limit as usize;if more {rows.pop();}
                    let next=if more {rows.last().map(|row|Point::Cache(ch_db::TopicPageKey {pinned:row.pinned,last_message_at:row.last_message_at,row_id:row.id}))} else {None};
                    Ok((rows,next))
                }).await?
            },
            Source::Remote=>self.remote_topics(remote.ok_or(Failure::Internal)?,thread.clone(),chat,limit,previous,life).await?,
        };
        if self.stop.is_cancelled() || owner.is_revoked() {return Err(Failure::Unavailable);}
        let identities=rows.clone();let parent_identity=(target.row,target.birth);
        let items=rows.into_iter().map(|row|summary(&thread,row)).collect::<Result<Vec<_>>>()?;
        let next=next.map(|point|self.topic_cursors.lock().unwrap_or_else(|e|e.into_inner()).issue(owner.clone(),thread.clone(),source,target,point)).transpose()?;
        if self.stop.is_cancelled() || owner.is_revoked() {return Err(Failure::Unavailable);}
        if let Some(remote)=&final_remote {self.live(&owner,&remote.run,&remote.caps,"topics")?;}
        // Issue only for an otherwise successful page. These identities came
        // from its original materialization transaction, never a new cache read.
        let action_context=final_remote.and_then(|remote|self.topic_actions.lock().unwrap_or_else(|e|e.into_inner())
            .issue(remote,thread.clone(),parent_identity.0,parent_identity.1,&identities));
        Ok(json!({"thread":thread,"source":source,"items":items,"nextCursor":next,"actionContext":action_context}))
    }
    async fn remote_topics(&self,remote:Remote,thread:Thread,chat:ConversationRow,limit:u32,previous:Option<Context>,life:Arc<Life>)->Result<(Vec<TopicRow>,Option<Point>)> {
        let Remote {owner,caps,run}=remote;let plugin=owner.owner().plugin_id.clone();
        self.live(&owner,&run,&caps,"topics")?;
        let cursor=match previous.map(|value|value.point) {
            Some(Point::Remote {cursor,run}) if !run.is_cancelled()=>Some(cursor),None=>None,_=>return Err(Failure::Conflict)
        };
        let requested=cursor.clone();
        let raw=self.call_read(&plugin,"topics.list",serde_json::to_value(TopicsListParams {account_id:thread.account_id.clone(),chat_id:thread.chat_id.clone(),limit:Some(limit),cursor}).map_err(|_|Failure::Internal)?,&run).await?;
        #[cfg(test)] self.at("topics_reply");
        self.live(&owner,&run,&caps,"topics")?;
        let page:TopicsListResult=serde_json::from_value(raw).map_err(|_|Failure::Internal)?;
        if page.topics.len()>limit as usize || page.next_cursor.as_ref().is_some_and(|value|value.is_empty() || value.len()>4096) {return Err(Failure::Internal);}
        if requested.is_some() && page.next_cursor==requested {return Err(Failure::Conflict);}
        let binding=self.core.accounts().storage_binding_for_observation(&owner).await?;
        let observed=owner.clone();let stop=self.stop.clone();let host=self.core.host().clone();let running=run.clone();let original_caps=caps.clone();
        let bus=self.core.bus().clone();
        #[cfg(test)] let checkpoint=self.checkpoint.clone();
        let rows=self.core.ingest().with_ingest(move|ing| {
            let (_life,_binding)=(life,binding);
            #[cfg(test)] let checks=std::sync::atomic::AtomicUsize::new(0);
            let (applied,rows)=ing.apply_topics_page_owned(&observed,&stop,&chat,&page.topics,|_conn| {
                #[cfg(test)] {let hook=checkpoint.lock().unwrap_or_else(|e|e.into_inner()).clone();if let Some(hook)=hook {
                    hook(if checks.fetch_add(1,std::sync::atomic::Ordering::SeqCst)==0 {"topics_begin"} else {"topics_before_commit"});
                }}
                if stop.is_cancelled() || observed.is_revoked() || running.is_cancelled()
                    || !host.plugin_state(&plugin).and_then(|state|state.capabilities().cloned()).is_some_and(|current|Arc::ptr_eq(&current,&original_caps) && current.has("topics")) {
                    return Err(ch_db::Error::Invalid("topic read generation changed".into()).into());
                }Ok(())
            }).map_err(|_|Failure::Conflict)?;
            bus.publish_local("topic-picker",applied);Ok::<_,Failure>(rows)
        }).await??;
        self.live(&owner,&run,&caps,"topics")?;
        Ok((rows,page.next_cursor.map(|cursor|Point::Remote {cursor,run})))
    }
}

#[cfg(test)]
#[path="topic_picker_tests.rs"]
mod tests;
