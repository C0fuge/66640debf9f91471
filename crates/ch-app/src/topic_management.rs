//! One-use original-page authority and bounded, actually owned forum mutations.
use super::*;
use ch_protocol::{Empty,ErrorCode,dto::Topic,methods::{TopicsCreateParams,TopicsCreateResult,TopicsEditParams,TopicsPinParams}};
use serde::Deserialize;
use std::{collections::BTreeMap,time::{Duration,Instant}};

const PROOFS:usize=128;
const TTL:Duration=Duration::from_secs(300);
const COLORS:[u32;6]=[0x6fb9f0,0xffd67e,0xcb86db,0x8eee98,0xff93b2,0xfb6f5f];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TitlePatch {title:String}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ClosedPatch {closed:bool}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HiddenPatch {hidden:bool}
/// Exactly one requested field; null, extra and mixed fields are not patches.
#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum Patch {Title(TitlePatch),Closed(ClosedPatch),Hidden(HiddenPatch)}

#[derive(Clone,PartialEq,Eq)]
struct Issued {id:String,row:i64,birth:i64}
impl Issued {
    fn from(row:&TopicRow)->Self {Self {id:row.topic_id.clone(),row:row.id,birth:row.created_at}}
}
#[derive(Clone)]
struct Proof {
    remote:topic_picker::Remote,thread:Thread,parent:i64,birth:i64,
    topics:Vec<Issued>,expires:Instant,
}
/// Only observation metadata is retained: no binding, worker or directory lease.
#[derive(Default)]
pub(super) struct Actions {proofs:BTreeMap<String,Proof>,forums:BTreeSet<(String,String)>}
impl Actions {
    pub(super) fn clear(&mut self) {self.proofs.clear();}
    fn prune(&mut self) {
        let now=Instant::now();self.proofs.retain(|_,proof|proof.expires>now
            && !proof.remote.owner.is_revoked() && !proof.remote.run.is_cancelled());
    }
    pub(super) fn issue(&mut self,remote:topic_picker::Remote,thread:Thread,parent:i64,birth:i64,rows:&[TopicRow])->Option<String> {
        self.prune();if self.proofs.len()>=PROOFS || rows.len()>100 || remote.owner.is_revoked() || remote.run.is_cancelled() {return None;}
        let mut bytes=[0u8;16];getrandom::fill(&mut bytes).ok()?;
        let token=bytes.iter().map(|byte|format!("{byte:02x}")).collect::<String>();
        if self.proofs.contains_key(&token) {return None;}
        self.proofs.insert(token.clone(),Proof {remote,thread,parent,birth,topics:rows.iter().map(Issued::from).collect(),expires:Instant::now()+TTL});Some(token)
    }
}
struct Forum {state:Arc<Mutex<Actions>>,key:(String,String)}
impl Drop for Forum {
    fn drop(&mut self) {self.state.lock().unwrap_or_else(|error|error.into_inner()).forums.remove(&self.key);}
}
enum Intent {Create {title:String,color:u32},Edit(Patch),Pin(bool)}
pub(super) struct Action {thread:Thread,token:String,intent:Intent,proof:Option<Proof>,forum:Option<Forum>}
impl Action {
    fn new(thread:Thread,token:String,intent:Intent)->Result<Self> {
        if !is_valid_id(&thread.account_id) || !is_valid_id(&thread.chat_id) || token.is_empty() || token.len()>4096 {return Err(Failure::Invalid);}
        match &intent {
            Intent::Create {title,color} if thread.topic_id.is_none() && valid_title(title) && COLORS.contains(color)=>{},
            Intent::Edit(patch) if thread.topic_id.as_deref().is_some_and(valid_topic)=>match patch {
                Patch::Title(value) if valid_title(&value.title)=>{},
                Patch::Closed(_)=>{},
                Patch::Hidden(_) if thread.topic_id.as_deref()==Some("1")=>{},
                _=>return Err(Failure::Invalid),
            },
            Intent::Pin(_) if thread.topic_id.as_deref().is_some_and(valid_topic)=>{},
            _=>return Err(Failure::Invalid),
        }
        Ok(Self {thread,token,intent,proof:None,forum:None})
    }
    // Called only under the shared actual-job admission lock, after its real
    // semaphore permit was acquired, and before spawning/awaiting any work.
    pub(super) fn admit(mut self,state:Arc<Mutex<Actions>>)->Result<Self> {
        let key=(self.thread.account_id.clone(),self.thread.chat_id.clone());
        let proof={
            let mut actions=state.lock().unwrap_or_else(|error|error.into_inner());actions.prune();
            if actions.forums.contains(&key) {return Err(Failure::Conflict);}
            let proof=actions.proofs.get(&self.token).filter(|proof|
                proof.thread.account_id==self.thread.account_id && proof.thread.chat_id==self.thread.chat_id
                    && self.thread.topic_id.as_deref().is_none_or(|id|proof.topics.iter().any(|topic|topic.id==id)))
                .ok_or(Failure::Conflict)?;
            let proof=proof.clone();actions.proofs.remove(&self.token);actions.forums.insert(key.clone());proof
        };
        self.proof=Some(proof);self.forum=Some(Forum {state,key});Ok(self)
    }
    fn capability(&self)->&'static str {if matches!(self.intent,Intent::Pin(_)) {"topics.pin"} else {"topics.manage"}}
    fn method(&self)->&'static str {match self.intent {Intent::Create {..}=>"topics.create",Intent::Edit(_)=>"topics.edit",Intent::Pin(_)=>"topics.pin"}}
    fn params(&self)->Result<Value> {
        let account_id=self.thread.account_id.clone();let chat_id=self.thread.chat_id.clone();
        match &self.intent {
            Intent::Create {title,color}=>serde_json::to_value(TopicsCreateParams {account_id,chat_id,title:title.clone(),icon_color:Some(*color),icon_custom_emoji_id:None}),
            Intent::Edit(patch)=>{
                let mut params=TopicsEditParams {account_id,chat_id,topic_id:self.thread.topic_id.clone().ok_or(Failure::Invalid)?,..Default::default()};
                match patch {Patch::Title(value)=>params.title=Some(value.title.clone()),Patch::Closed(value)=>params.closed=Some(value.closed),Patch::Hidden(value)=>params.hidden=Some(value.hidden)}
                serde_json::to_value(params)
            },
            Intent::Pin(pinned)=>serde_json::to_value(TopicsPinParams {account_id,chat_id,topic_id:self.thread.topic_id.clone().ok_or(Failure::Invalid)?,pinned:*pinned}),
        }.map_err(|_|Failure::Internal)
    }
}
fn valid_title(title:&str)->bool {!title.trim().is_empty() && title.len()<=128}
fn valid_topic(id:&str)->bool {id.parse::<i32>().is_ok_and(|value|value>0 && value.to_string()==id)}
fn active(core:&Core,stop:&CancellationToken,proof:&Proof,capability:&str)->Result<()> {
    if core.storage_failed() {return Err(Failure::StorageUnavailable);}
    if stop.is_cancelled() || proof.remote.owner.is_revoked() || proof.remote.run.is_cancelled() {return Err(Failure::Unavailable);}
    let caps=core.host().plugin_state(&proof.remote.owner.owner().plugin_id).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
    if !Arc::ptr_eq(&caps,&proof.remote.caps) {return Err(Failure::Conflict);}
    if !caps.has(capability) {return Err(Failure::Unsupported);}Ok(())
}
fn target(db:&Db,proof:&Proof,thread:&Thread)->Result<(ConversationRow,Option<TopicRow>)> {
    let parent=ch_db::get_conversation(db.conn(),&thread.account_id,&thread.chat_id)?
        .filter(|row|!row.is_gone).ok_or(Failure::Missing)?;
    if parent.id!=proof.parent || parent.created_at!=proof.birth || parent.kind!="group" || parent.is_forum!=Some(true) {return Err(Failure::Conflict);}
    let row=thread.topic_id.as_deref().map(|id| {
        let expected=proof.topics.iter().find(|topic|topic.id==id).ok_or(Failure::Conflict)?;
        let row=ch_db::get_topic(db.conn(),parent.id,id)?.filter(|row|!row.is_gone).ok_or(Failure::Missing)?;
        if Issued::from(&row)!=*expected {return Err(Failure::Conflict);}Ok(row)
    }).transpose()?;Ok((parent,row))
}
fn desired(intent:&Intent,row:&TopicRow)->bool {
    match intent {
        Intent::Create {title,color}=>row.title==*title && row.icon_color==Some(i64::from(*color)) && !row.is_general,
        Intent::Edit(Patch::Title(value))=>row.title==value.title,
        Intent::Edit(Patch::Closed(value))=>row.closed==value.closed,
        Intent::Edit(Patch::Hidden(value))=>row.hidden==value.hidden,
        Intent::Pin(value)=>row.pinned==*value,
    }
}
fn definite(error:&ch_core::host::HostError)->bool {
    use ch_core::host::HostError;
    match error {
        HostError::UnknownPlugin(_) | HostError::UnknownAccount(_) | HostError::PluginNotRunning {..}
        | HostError::InvalidMethod(..) | HostError::AccountBusy(..) | HostError::AccountAlreadyStarted(_)
        | HostError::SingleAccount(_)=>true,
        HostError::Rpc(error)=>matches!(error.code(),ErrorCode::InvalidParams|ErrorCode::InvalidRequest|ErrorCode::NotFound
            |ErrorCode::UnknownAccount|ErrorCode::MethodNotFound|ErrorCode::NotSupported|ErrorCode::AuthRequired|ErrorCode::Forbidden),
        _=>false,
    }
}
impl Service {
    pub(crate) async fn create_topic(self:&Arc<Self>,thread:Thread,title:String,color:u32,token:String)->Result<Value> {
        self.admit(Job::TopicAction(Box::new(Action::new(thread,token,Intent::Create {title,color})?))).await
    }
    pub(crate) async fn edit_topic(self:&Arc<Self>,thread:Thread,patch:Patch,token:String)->Result<Value> {
        self.admit(Job::TopicAction(Box::new(Action::new(thread,token,Intent::Edit(patch))?))).await
    }
    pub(crate) async fn pin_topic(self:&Arc<Self>,thread:Thread,pinned:bool,token:String)->Result<Value> {
        self.admit(Job::TopicAction(Box::new(Action::new(thread,token,Intent::Pin(pinned))?))).await
    }
    pub(super) async fn topic_action_work(&self,mut action:Action,life:Arc<Life>)->Result<Value> {
        // Actual forum admission and directory/job lifetime span every native,
        // acknowledged metadata and blocking projection, even without a caller.
        let _actual_life=life.clone();let _forum=action.forum.take().ok_or(Failure::Internal)?;
        let proof=action.proof.take().ok_or(Failure::Internal)?;let capability=action.capability();
        active(&self.core,&self.stop,&proof,capability)?;
        let binding=self.core.accounts().storage_binding_for_observation(&proof.remote.owner).await?;
        let observed=proof.clone();let thread=action.thread.clone();let core=self.core.clone();let stop=self.stop.clone();
        let (parent,_)=self.read("topic_action_capture",life.clone(),binding,move|db| {
            active(&core,&stop,&observed,capability)?;target(db,&observed,&thread)
        }).await?;
        active(&self.core,&self.stop,&proof,capability)?;
        let params=action.params()?;let plugin=proof.remote.owner.owner().plugin_id.clone();
        let cancel=proof.remote.run.child_token();
        let request=self.core.host().call_raw(&plugin,action.method(),params,Some(cancel.clone()));tokio::pin!(request);
        let raw=tokio::select! {biased;
            _=self.stop.cancelled()=>{cancel.cancel();request.as_mut().await},
            result=request.as_mut()=>result,
        }.map_err(|error|if definite(&error) {Failure::from(&error)} else {Failure::OutcomeUnknown})?;
        #[cfg(test)] self.at("topic_action_reply");
        // From this point even a valid Empty can describe an applied write.
        active(&self.core,&self.stop,&proof,capability).map_err(|_|Failure::OutcomeUnknown)?;
        let created=if matches!(action.intent,Intent::Create {..}) {
            let result:TopicsCreateResult=serde_json::from_value(raw).map_err(|_|Failure::OutcomeUnknown)?;
            let topic=result.topic;
            if !valid_created(&action,&topic) {return Err(Failure::OutcomeUnknown);}
            Some(self.materialize_created(&proof,parent,topic,capability,life.clone()).await.map_err(|_|Failure::OutcomeUnknown)?)
        } else {
            // The verified native implementation returns Empty only after its
            // canonical partial topics.upsert ACK, including a genuine no-op.
            // We do not invent a Core receipt or optimistically write a patch.
            if !raw.is_object() {return Err(Failure::OutcomeUnknown);}
            serde_json::from_value::<Empty>(raw).map_err(|_|Failure::OutcomeUnknown)?;None
        };
        let binding=self.core.accounts().storage_binding_for_observation(&proof.remote.owner).await.map_err(|_|Failure::OutcomeUnknown)?;
        let observed=proof.clone();let thread=action.thread.clone();let core=self.core.clone();let stop=self.stop.clone();
        let intent=action.intent;
        let result=self.read("topic_action_projection",life,binding,move|db| {
            active(&core,&stop,&observed,capability)?;
            let (parent,issued)=target(db,&observed,&thread)?;
            let row=if let Some(created)=created {
                let row=ch_db::get_topic(db.conn(),parent.id,&created.id)?.filter(|row|!row.is_gone).ok_or(Failure::Missing)?;
                if Issued::from(&row)!=created {return Err(Failure::Conflict);}row
            } else {issued.ok_or(Failure::Missing)?};
            if !desired(&intent,&row) {return Err(Failure::Conflict);}
            let value=topic_picker::summary(&thread,row)?;
            active(&core,&stop,&observed,capability)?;Ok(value)
        }).await.map_err(|_|Failure::OutcomeUnknown)?;
        active(&self.core,&self.stop,&proof,capability).map_err(|_|Failure::OutcomeUnknown)?;Ok(result)
    }
    async fn materialize_created(&self,proof:&Proof,parent:ConversationRow,topic:Topic,capability:&'static str,life:Arc<Life>)->Result<Issued> {
        let binding=self.core.accounts().storage_binding_for_observation(&proof.remote.owner).await?;
        let proof=proof.clone();let core=self.core.clone();let stop=self.stop.clone();let bus=self.core.bus().clone();
        #[cfg(test)] let checkpoint=self.checkpoint.clone();
        self.core.ingest().with_ingest(move|ing| {
            let (_life,_binding)=(life,binding);
            let (applied,rows)=ing.apply_topics_page_owned(&proof.remote.owner,&stop,&parent,&[topic],|_conn| {
                #[cfg(test)] {let hook=checkpoint.lock().unwrap_or_else(|error|error.into_inner()).clone();if let Some(hook)=hook {hook("topic_action_commit");}}
                active(&core,&stop,&proof,capability).map_err(|_|ch_core::ingest::IngestError::from(ch_db::Error::Invalid("topic action generation changed".into())))
            }).map_err(|_|Failure::OutcomeUnknown)?;
            let row=rows.first().ok_or(Failure::Internal)?;let identity=Issued::from(row);
            bus.publish_local("topic-management",applied);Ok(identity)
        }).await?
    }
}
fn valid_created(action:&Action,topic:&Topic)->bool {
    let Intent::Create {title,color}=&action.intent else {return false;};
    valid_topic(&topic.id) && topic.id!="1" && topic.chat_id==action.thread.chat_id && topic.title==*title
        && topic.icon_color==Some(*color) && topic.is_general==Some(false)
        && topic.unread_count.is_some() && topic.unread_mentions.is_some() && topic.unread_reactions.is_some()
        && topic.pinned.is_some() && topic.closed.is_some() && topic.hidden.is_some()
}

#[cfg(test)]
#[path="topic_management_tests.rs"]
mod tests;
