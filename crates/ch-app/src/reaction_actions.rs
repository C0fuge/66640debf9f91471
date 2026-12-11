//! Original-owned scoped reaction reads and explicit, one-use paid confirmations.
use crate::{App, events, wire::{Failure, Result, Thread}};
use super::{Service,Life,Job,metadata_actions::{Captured,Observed,canonical}};
use ch_db::{Db, types::{MessageRow, ReactionRow}};
use ch_protocol::{capabilities::{Capabilities, Flag}, common::is_valid_id,
    dto::{Message, Reaction, ReactionKey}, methods::{MessagesGetParams, OptionalMessageResult,
        ReactionsAvailableParams, ReactionsAvailableResult, ReactionsSetParams, ReactionsWhoParams, ReactionsWhoResult, ReactionsPaidParams, ReactionsPaidBalanceResult, AccountParams, ReactionsEffectParams, PathResult}};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, BTreeSet}, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}}, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
use tokio::sync::{broadcast,OwnedMutexGuard};
use std::sync::atomic::AtomicBool as Entered;
use futures_util::FutureExt;

const CONTEXTS:usize=64;
const PAGES:usize=128;
const TTL:Duration=Duration::from_secs(60);
const BUDGET:usize=128*1024;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(tag="kind", rename_all="camelCase", deny_unknown_fields)]
pub(crate) enum Key { Emoji { emoji:String }, Custom { id:String } }
impl Key {
    fn valid(&self)->bool {match self {Self::Emoji{emoji}=>!emoji.is_empty()&&emoji.len()<=128,Self::Custom{id}=>is_valid_id(id)}}
    fn protocol(&self)->ReactionKey {match self {Self::Emoji{emoji}=>ReactionKey::emoji(emoji),Self::Custom{id}=>ReactionKey::custom(id)}}
    pub(super) fn from_protocol(key:&ReactionKey)->Result<Option<Self>> {
        let key=match key {ReactionKey::Emoji{emoji}=>Self::Emoji{emoji:emoji.clone()},ReactionKey::CustomEmoji{custom_emoji_id}=>Self::Custom{id:custom_emoji_id.clone()},ReactionKey::Paid{paid:true}=>return Ok(None),_=>return Err(Failure::Internal)};
        if !key.valid(){return Err(Failure::Internal);}Ok(Some(key))
    }
}
#[derive(Clone)]
struct Policy {keys:Option<Vec<Key>>,allow_custom:bool,max:Option<u64>}
impl Policy {fn project(&self)->Value{json!({"keys":self.keys,"allowCustom":self.allow_custom,"maxPerMessage":self.max.map(|m|m.to_string())})}}
#[derive(Clone)]
struct Target {plugin:String,thread:Thread,id:String,row:i64,captured:Captured}
#[derive(Clone)]
struct Context {
    target:Target,expires:Instant,selected:Option<BTreeSet<Key>>,policy:Option<Policy>,baseline:Vec<ReactionRow>,
    busy:bool,attempts:usize,rows:usize,seen:BTreeSet<(Option<Key>,String)>,
}
#[derive(Clone)]
struct PageReceipt {context:String,key:Option<Key>,native:Option<String>,reply:Option<Result<Value>>,busy:bool}
#[derive(Clone)]
struct PaidProof {target:Target,expires:Instant,count:u64,anonymous:bool,balance:u64,baseline:Vec<ReactionRow>}
type PaidTarget=(String,String,Option<String>,String);
fn paid_target(thread:&Thread,id:&str)->PaidTarget {(thread.account_id.clone(),thread.chat_id.clone(),thread.topic_id.clone(),id.into())}
struct Store {unknown:BTreeSet<PaidTarget>,paid:BTreeMap<String,PaidProof>,contexts:BTreeMap<String,Context>,pages:BTreeMap<String,PageReceipt>,epoch:u64}
pub(crate) struct StateService {
    session:String,store:Arc<Mutex<Store>>,closed:Arc<AtomicBool>,
}
fn lock<T>(m:&Mutex<T>)->std::sync::MutexGuard<'_,T>{m.lock().unwrap_or_else(|e|e.into_inner())}
fn random()->std::io::Result<String>{let mut bytes=[0u8;16];getrandom::fill(&mut bytes).map_err(|_|std::io::Error::other("Could not initialize reaction state."))?;Ok(bytes.iter().map(|b|format!("{b:02x}")).collect())}
fn token()->Result<String>{random().map_err(|_|Failure::Internal)}
fn bounded(value:Value)->Result<Value>{if serde_json::to_vec(&value).map_err(|_|Failure::Internal)?.len()>BUDGET{Err(Failure::Unsupported)}else{Ok(value)}}
fn expires_at()->String{let now=SystemTime::now().duration_since(UNIX_EPOCH).map_or_else(|e|-(e.duration().as_millis() as i128),|d|d.as_millis() as i128);(now+TTL.as_millis() as i128).to_string()}
impl Store {
    fn prune(&mut self){let now=Instant::now();self.paid.retain(|_,p|p.expires>now);self.contexts.retain(|_,c|c.busy||c.expires>now);let contexts=&self.contexts;self.pages.retain(|_,p|contexts.contains_key(&p.context));}
    fn remove(&mut self,id:&str){self.contexts.remove(id);self.pages.retain(|_,p|p.context!=id);}
    fn supersede(&mut self,target:&Target){let old:Vec<_>=self.contexts.iter().filter(|(_,c)|c.target.thread==target.thread&&c.target.id==target.id).map(|(id,_)|id.clone()).collect();for id in old{self.remove(&id);}}
}
impl StateService {
    pub(crate) fn new()->std::io::Result<Self>{Ok(Self{session:random()?,store:Arc::new(Mutex::new(Store{unknown:BTreeSet::new(),paid:BTreeMap::new(),contexts:BTreeMap::new(),pages:BTreeMap::new(),epoch:0})),closed:Arc::new(AtomicBool::new(false))})}
    pub(crate) fn invalidate_account(&self,id:&str){let mut s=lock(&self.store);s.epoch=s.epoch.wrapping_add(1);s.paid.retain(|_,p|p.target.thread.account_id!=id);s.contexts.retain(|_,c|c.target.thread.account_id!=id);let live:BTreeSet<_>=s.contexts.keys().cloned().collect();s.pages.retain(|_,p|live.contains(&p.context));}
    pub(crate) fn invalidate_plugin(&self,id:&str){let mut s=lock(&self.store);s.epoch=s.epoch.wrapping_add(1);s.paid.retain(|_,p|p.target.plugin!=id);s.contexts.retain(|_,c|c.target.plugin!=id);let live:BTreeSet<_>=s.contexts.keys().cloned().collect();s.pages.retain(|_,p|live.contains(&p.context));}
    pub(crate) fn invalidate_all(&self){let mut s=lock(&self.store);s.epoch=s.epoch.wrapping_add(1);s.contexts.clear();s.pages.clear();s.paid.clear();}
    pub(crate) fn close(&self){self.closed.store(true,Ordering::Release);self.invalidate_all();}
}

pub(crate) enum Operation { Balance, PaidRefresh {count:String,anonymous:bool}, PaidSend {session:String,confirmation:String,count:String,anonymous:bool}, Effect {session:String,context:String,key:Key}, Refresh, Set {session:String,context:String,keys:Vec<Key>}, Who {session:String,context:String,key:Option<Key>,cursor:Option<String>} }
impl App {
    pub(crate) async fn reaction_operation(&self,thread:Thread,id:String,op:Operation)->Result<Value>{
        let guard=self.action_lock(&thread).await?;
        self.pinned.reaction_action(thread,id,op,guard,self.reactions.clone(),self.changes.clone()).await
    }
    pub(crate) async fn project_reaction_history(&self,page:ch_core::history::Page)->Result<Value>{
        let owner=page.owner_observation().cloned().ok_or(Failure::Unavailable)?;
        let lease=self.history.projection_lease(&owner).await?;
        let generation=page.history_generation().cloned();
        let mut value=self.read(move|db|{
            lease.check(db.conn())?;
            if let Some(g)=&generation {lease.check_generation(db.conn(),g)?;}
            let value=project_cached_history(db,page)?;
            if let Some(g)=&generation {lease.check_generation(db.conn(),g)?;}
            lease.check(db.conn())?;
            Ok(value)
        }).await?;
        if owner.is_revoked(){return Err(Failure::Unavailable);}
        value["ownerContext"]=serde_json::to_value(self.text_admissions.replies.register(owner.clone())).map_err(|_|Failure::Internal)?;
        if owner.is_revoked(){return Err(Failure::Unavailable);}
        Ok(value)
    }
}

pub(crate) fn project_cached_history(db:&Db,page:ch_core::history::Page)->Result<Value> {
    let telegram = page.owner_observation().is_some_and(|owner| owner.owner().plugin_id == "telegram");
    let source = if let (Some(owner), Some(generation)) = (page.owner_observation(), page.history_generation()) {
        ch_db::get_conversation_by_id(db.conn(), generation.conversation_id)?
            .filter(|chat| chat.account_id == owner.owner().account_id && !chat.is_gone)
    } else { None };
    let mut cached = BTreeMap::new();
    for message in page.messages() {
        let comments = source.as_ref().filter(|chat| telegram && chat.kind == "channel").and_then(|chat| {
            let discussion = message.replies_chat_id.as_deref()?;
            (message.conversation_id == chat.id && discussion != chat.chat_id && !message.is_deleted()
                && !message.is_scheduled && message.topic_id.is_none() && message.action.is_none()
                && matches!(message.direction.as_str(), "in" | "out")
                && !matches!(message.delivery.as_deref(), Some("sending" | "failed"))
                && ch_db::canonical_history_id(&message.message_id).is_some()
                && ch_protocol::clear_history::canonical_chat_id(discussion)
                && discussion.parse::<i64>().is_ok_and(|id| id < -1_000_000_000_000))
                .then_some(message.replies_count)
                .flatten()
                .filter(|count| (0..=((1i64 << 53)-1)).contains(count))
        });
        let pin = if let Some(chat) = source.as_ref().filter(|_| message.action.is_some()) {
            crate::service_timeline::pin_target(db.conn(), chat, message, telegram && cfg!(target_os = "linux"))?
        } else { None };
        cached.insert(message.id.to_string(), (cached_snapshot(db,message)?, comments, pin));
    }
    let mut value=crate::projection::history(page);
    if let Some(items)=value["items"].as_array_mut(){for item in items{if let Some(message)=item.get_mut("message"){
        let key=message["rowKey"].as_str().unwrap_or("");
        let observation = cached.get(key);
        message["reactions"] = observation.map(|entry| entry.0.clone()).unwrap_or(Value::Null);
        if let Some(count) = observation.and_then(|entry| entry.1) { message["commentCount"] = json!(count); }
        if let Some(pin) = observation.and_then(|entry| entry.2.as_ref()) { message["serviceAction"]["pinTargetMessageId"] = json!(pin); }
    }}}
    Ok(value)
}

pub(super) struct Action {thread:Thread,id:String,op:Operation,guard:Arc<OwnedMutexGuard<()>>,state:Arc<StateService>,changes:broadcast::Sender<events::Invalidation>}
impl Action {
    pub(super) fn opens_media(&self)->bool {matches!(self.op,Operation::Effect {..})}
}
impl Service {
    pub(crate) async fn reaction_action(self:&Arc<Self>,thread:Thread,id:String,op:Operation,guard:OwnedMutexGuard<()>,state:Arc<StateService>,changes:broadcast::Sender<events::Invalidation>)->Result<Value> {
        if !is_valid_id(&thread.account_id) || !is_valid_id(&thread.chat_id) || thread.topic_id.as_deref().is_some_and(|id|!is_valid_id(id)) || !is_valid_id(&id) || id.starts_with("local:") {return Err(Failure::Invalid);}
        self.admit(Job::ReactionAction(Box::new(Action {thread,id,op,guard:Arc::new(guard),state,changes}))).await
    }
    pub(super) async fn reaction_work(self:&Arc<Self>,action:Action,life:Arc<Life>)->Result<Value> {
        let entered=Entered::new(false);
        let result=match std::panic::AssertUnwindSafe(self.reaction_execute(&action,life,&entered)).catch_unwind().await {
            Ok(result)=>result,Err(_) if entered.load(Ordering::SeqCst)=>Err(Failure::OutcomeUnknown),Err(_)=>Err(Failure::Internal),
        };
        if matches!(result,Err(Failure::OutcomeUnknown)) {
            if matches!(action.op,Operation::PaidSend{..}) {lock(&action.state.store).unknown.insert(paid_target(&action.thread,&action.id));}
            events::notify(&action.changes,&action.thread.account_id);
        }result
    }
    async fn reaction_execute(self:&Arc<Self>,action:&Action,life:Arc<Life>,entered:&Entered)->Result<Value> {
        if action.state.closed.load(Ordering::Acquire) {return Err(Failure::Unavailable);}
        let epoch=lock(&action.state.store).epoch;
        let captured=match &action.op {
            Operation::Refresh|Operation::Balance|Operation::PaidRefresh{..}=>self.metadata_capture(action.thread.clone(),action.id.clone(),true,life.clone(),action.guard.clone()).await?,
            Operation::PaidSend {session,confirmation,..}=>{
                if session!=&action.state.session||!is_valid_id(confirmation){return Err(Failure::Invalid);}
                let mut store=lock(&action.state.store);store.prune();let proof=store.paid.get(confirmation).ok_or(Failure::Conflict)?;
                if proof.target.thread!=action.thread||proof.target.id!=action.id{return Err(Failure::Missing);}proof.target.captured.clone()
            },
            Operation::Set {session,context,..}|Operation::Who {session,context,..}|Operation::Effect {session,context,..}=> {
                // Resolve the issued original only after the shared admission;
                // never recapture current account ownership by the same ID.
                if session!=&action.state.session || !is_valid_id(context) {return Err(Failure::Invalid);}
                let mut store=lock(&action.state.store);store.prune();
                let context=store.contexts.get(context).filter(|context|context.expires>Instant::now()).ok_or(Failure::Conflict)?;
                if context.target.thread!=action.thread || context.target.id!=action.id {return Err(Failure::Missing);}
                context.target.captured.clone()
            },
        };
        captured.original.live(self)?;
        let owner=captured.original.owner.owner();
        let target=Target {plugin:owner.plugin_id.clone(),thread:action.thread.clone(),id:action.id.clone(),row:captured.row().id,captured};
        let worker=Worker {service:self.clone(),life,guard:action.guard.clone(),entered,changes:action.changes.clone(),store:action.state.store.clone(),closed:action.state.closed.clone(),session:action.state.session.clone(),target,epoch};
        match &action.op {Operation::Balance=>worker.balance().await,Operation::PaidRefresh {count,anonymous}=>worker.paid_refresh(count,*anonymous).await,Operation::PaidSend {session,confirmation,count,anonymous}=>worker.paid_send(session,confirmation,count,*anonymous).await,Operation::Effect {session,context,key}=>worker.effect(session,context,key.clone()).await,Operation::Refresh=>worker.refresh().await,Operation::Set {session,context,keys}=>worker.set(session,context,keys.clone()).await,Operation::Who {session,context,key,cursor}=>worker.who(session,context,key.clone(),cursor.clone()).await}
    }
}
struct Worker<'a> {service:Arc<Service>,life:Arc<Life>,guard:Arc<OwnedMutexGuard<()>>,entered:&'a Entered,changes:broadcast::Sender<events::Invalidation>,store:Arc<Mutex<Store>>,closed:Arc<AtomicBool>,session:String,target:Target,epoch:u64}
impl Worker<'_> {
    fn caps(&self)->Result<Arc<Capabilities>> {
        if self.closed.load(Ordering::Acquire) {return Err(Failure::Unavailable);}
        self.target.captured.original.live(&self.service)?;Ok(self.target.captured.original.caps.clone())
    }
    async fn check(&self)->Result<Vec<ReactionRow>> {
        self.caps()?;
        let (_,baseline)=self.service.metadata_check(&self.target.captured,self.life.clone(),self.guard.clone()).await?;
        baseline.ok_or(Failure::Internal)
    }
    async fn call<P:Serialize,R:DeserializeOwned>(&self,method:&'static str,params:&P,write:bool)->Result<(R,Value)> {
        self.service.metadata_call(&self.target.captured.original,method,params,write,self.entered).await
    }
    fn match_message(&self,message:&mut Message)->Result<()> {self.target.captured.match_message(message)}
    async fn apply(&self,message:Message)->Result<Vec<ReactionRow>> {
        if let Some(reactions)=message.reactions {
            let result=self.service.metadata_apply(&self.target.captured,Observed::Reactions(reactions),message.sender_id,self.life.clone(),self.guard.clone()).await?;
            self.caps()?;result.reactions.ok_or(Failure::Internal)
        } else {self.check().await}
    }
    fn context(&self,store:&Store,id:&str,session:&str)->Result<Context>{
        if session!=self.session||!is_valid_id(id){return Err(Failure::Invalid);}
        let c=store.contexts.get(id).filter(|c|c.expires>Instant::now()).ok_or(Failure::Conflict)?;
        if c.target.thread!=self.target.thread||c.target.id!=self.target.id||c.target.row!=self.target.row||c.target.plugin!=self.target.plugin{return Err(Failure::Missing);}Ok(c.clone())
    }
    fn paid_eligible(&self)->Result<()> {
        self.caps()?;
        if self.target.plugin!="telegram"||self.target.thread.topic_id.is_some()||self.target.captured.target.message.chat.kind!="channel" {return Err(Failure::Unsupported);}
        Ok(())
    }
    async fn balance_value(&self)->Result<u64>{
        self.paid_eligible()?;self.check().await?;
        let params=AccountParams {account_id:self.target.thread.account_id.clone()};
        let (reply,_)=self.call::<_,ReactionsPaidBalanceResult>("reactions.paid_balance",&params,false).await?;
        self.check().await?;
        if reply.currency.as_deref()!=Some("XTR"){return Err(Failure::Unsupported);}reply.balance.ok_or(Failure::Unavailable)
    }
    async fn balance(&self)->Result<Value>{Ok(json!({"balance":self.balance_value().await?.to_string(),"currency":"XTR"}))}
    async fn paid_current(&self)->Result<Message>{
        self.paid_eligible()?;self.check().await?;
        let params=MessagesGetParams {account_id:self.target.thread.account_id.clone(),chat_id:self.target.thread.chat_id.clone(),message_id:self.target.id.clone()};
        let (reply,raw)=self.call::<_,OptionalMessageResult>("messages.get",&params,false).await?;
        wire_message(&raw)?;let mut message=reply.message.ok_or(Failure::Missing)?;self.match_message(&mut message)?;
        if message.is_scheduled==Some(true)||message.action.is_some(){return Err(Failure::Conflict);}
        self.check().await?;Ok(message)
    }
    async fn paid_refresh(&self,count:&str,anonymous:bool)->Result<Value>{
        {
            let s=lock(&self.store);
            if s.unknown.contains(&paid_target(&self.target.thread,&self.target.id)) {return Err(Failure::OutcomeUnknown);}
            if s.unknown.len()>=CONTEXTS {return Err(Failure::Conflict);}
        }
        let count=paid_count(count)?;
        let current=self.paid_current().await?;paid_personal(current.reactions.as_deref())?;
        let baseline=self.apply(current).await?;let balance=self.balance_value().await?;
        if count>balance{return Err(Failure::Conflict);}
        let params=ReactionsPaidParams {account_id:self.target.thread.account_id.clone(),chat_id:self.target.thread.chat_id.clone(),message_id:self.target.id.clone(),count,anonymous:Some(anonymous)};
        self.target.captured.original.require("reactions.paid",&serde_json::to_value(params).map_err(|_|Failure::Internal)?)?;
        self.check().await?;let id=token()?;
        let answer=bounded(json!({"sessionId":self.session,"confirmationToken":id,"expiresAt":expires_at(),"balance":balance.to_string(),"currency":"XTR","cost":count.to_string(),"count":count.to_string(),"anonymous":anonymous}))?;
        let mut s=lock(&self.store);s.prune();if self.closed.load(Ordering::Acquire)||s.epoch!=self.epoch{return Err(Failure::Conflict);}
        s.paid.retain(|_,p|p.target.thread!=self.target.thread||p.target.id!=self.target.id);
        if s.paid.len()>=CONTEXTS||s.paid.contains_key(&id){return Err(Failure::Conflict);}
        let mut target=self.target.clone();target.captured.target.reactions=Some(baseline.clone());
        s.paid.insert(id,PaidProof{target,expires:Instant::now()+TTL,count,anonymous,balance,baseline});Ok(answer)
    }
    async fn paid_send(&self,session:&str,id:&str,count:&str,anonymous:bool)->Result<Value>{
        // Consume before any await, including malformed/mismatched attempts. A
        // network ambiguity can never replay the authorization or auto-retry.
        let proof={let mut s=lock(&self.store);s.prune();if session!=self.session{return Err(Failure::Invalid);}s.paid.remove(id).ok_or(Failure::Conflict)?};
        if lock(&self.store).unknown.contains(&paid_target(&self.target.thread,&self.target.id)){return Err(Failure::OutcomeUnknown);}
        let count=paid_count(count)?;
        if proof.target.thread!=self.target.thread||proof.target.id!=self.target.id||proof.target.row!=self.target.row||count!=proof.count||anonymous!=proof.anonymous||count>proof.balance{return Err(Failure::Conflict);}
        self.paid_eligible()?;
        if canonical(&self.check().await?)?!=canonical(&proof.baseline)?{return Err(Failure::Conflict);}
        // Fresh original-owned read revalidates the post and exact personal
        // baseline. Telegram independently validates channel paid eligibility.
        let current=self.paid_current().await?;
        let before=paid_personal(current.reactions.as_deref())?;
        let expected=before.checked_add(count).ok_or(Failure::Invalid)?;
        if count>self.balance_value().await?{return Err(Failure::Conflict);}
        if proof.expires<=Instant::now()||lock(&self.store).epoch!=self.epoch{return Err(Failure::Conflict);}
        if canonical(&self.check().await?)?!=canonical(&proof.baseline)?{return Err(Failure::Conflict);}
        let params=ReactionsPaidParams {account_id:self.target.thread.account_id.clone(),chat_id:self.target.thread.chat_id.clone(),message_id:self.target.id.clone(),count,anonymous:Some(anonymous)};
        let (reply,raw)=self.call::<_,OptionalMessageResult>("reactions.paid",&params,true).await?;
        let finish:Result<Value>=async {
            wire_message(&raw)?;let mut message=reply.message.ok_or(Failure::OutcomeUnknown)?;
            self.match_message(&mut message)?;
            if paid_personal(message.reactions.as_deref())?!=expected{return Err(Failure::OutcomeUnknown);}
            let (snapshot,_)=fresh_snapshot(message.reactions.as_deref())?;
            let answer=bounded(json!({"snapshot":snapshot,"receipt":{"count":count.to_string(),"anonymous":anonymous,"myCount":expected.to_string()}}))?;
            self.apply(message).await?;self.caps()?;events::notify(&self.changes,&self.target.thread.account_id);Ok(answer)
        }.await;
        finish.map_err(|_|Failure::OutcomeUnknown)
    }
    async fn effect(&self,session:&str,id:&str,key:Key)->Result<Value>{
        if !key.valid(){return Err(Failure::Invalid);}
        if !matches!(&key,Key::Emoji {..}) {return Err(Failure::Unsupported);}
        let context={let s=lock(&self.store);self.context(&s,id,session)?};
        // Effects are issued only for a key actually observed on this post or
        // in its original fresh availability, never arbitrary account lookup.
        let observed=context.baseline.iter().any(|r|Key::from_protocol(&r.key_json).ok().flatten().as_ref()==Some(&key));
        let offered=context.policy.as_ref().and_then(|p|p.keys.as_ref()).is_some_and(|keys|keys.contains(&key));
        if !observed&&!offered{return Err(Failure::Invalid);}
        self.check().await?;
        let params=ReactionsEffectParams {account_id:self.target.thread.account_id.clone(),key:key.protocol()};
        let (reply,raw)=self.call::<_,PathResult>("reactions.effect",&params,false).await?;
        if serde_json::to_vec(&raw).map_err(|_|Failure::Internal)?.len()>16384{return Err(Failure::Unsupported);}
        let path=reply.path.filter(|p|!p.is_empty()&&p.len()<=8192).ok_or(Failure::Unavailable)?;
        self.check().await?;
        let captured=self.target.captured.clone();let db_captured=captured.clone();let service=self.service.clone();let db_service=service.clone();
        let store=self.store.clone();let closed=self.closed.clone();let context_id=id.to_owned();let epoch=self.epoch;
        let check=Arc::new(move|| {
            if closed.load(Ordering::Acquire){return Err(Failure::Unavailable);}
            captured.original.live(&service)?;
            let s=lock(&store);if s.epoch!=epoch||s.contexts.get(&context_id).is_none_or(|c|c.expires<=Instant::now()){return Err(Failure::Conflict);}Ok(())
        });
        let admission=check.clone();
        let target=crate::cached_media::ReactionEffectTarget {owner:self.target.captured.original.owner.clone(),run:self.target.captured.original.run.clone(),scope:tokio_util::sync::CancellationToken::new(),check,admission,
            db_check:Arc::new(move|db|{db_captured.original.live(&db_service)?;super::metadata_actions::checked(db,&db_captured)?;Ok(())})};
        let descriptor=self.service.viewer.open_reaction_effect(target,std::path::PathBuf::from(path),self.life.clone()).await?;
        if let Err(error)=self.check().await {if let Some(token)=descriptor["sessionId"].as_str(){let _=self.service.viewer.close_session(token);}return Err(error);}Ok(descriptor)
    }
    async fn refresh(&self)->Result<Value>{
        let caps=self.caps()?;if !caps.has("messages.get"){return Err(Failure::Unsupported);}self.check().await?;
        let get=MessagesGetParams{account_id:self.target.thread.account_id.clone(),chat_id:self.target.thread.chat_id.clone(),message_id:self.target.id.clone()};
        let available=ReactionsAvailableParams{account_id:self.target.thread.account_id.clone(),chat_id:Some(self.target.thread.chat_id.clone())};
        let read=self.call::<_,OptionalMessageResult>("messages.get",&get,false);
        let policy=async{if !caps.has("reactions.set"){return None;}let (p,raw)=self.call::<_,ReactionsAvailableResult>("reactions.available",&available,false).await.ok()?;wire_keys(&raw,"reactions",false).ok()?;Policy::from_result(p).ok()};
        let (result,policy)=tokio::join!(read,policy);let (result,raw)=result?;
        wire_message(&raw)?;
        let Some(mut message)=result.message else{
            self.check().await?;self.caps()?;
            let answer=bounded(json!({"sessionId":self.session,"contextToken":null,"expiresAt":null,"snapshot":null,"availability":policy.as_ref().map(Policy::project),"canSet":false}))?;
            let mut s=lock(&self.store);s.prune();if self.closed.load(Ordering::Acquire)||s.epoch!=self.epoch{return Err(Failure::Conflict);}s.supersede(&self.target);return Ok(answer);
        };
        self.match_message(&mut message)?;let (snapshot,selected)=fresh_snapshot(message.reactions.as_deref())?;
        let baseline=self.apply(message).await?;self.check().await?;let live_caps=self.caps()?;
        let can_set=selected.is_some()&&policy.is_some()&&handshake_limit(&live_caps).is_ok();let id=token()?;
        let answer=bounded(json!({"sessionId":self.session,"contextToken":id,"expiresAt":expires_at(),"snapshot":snapshot,"availability":policy.as_ref().map(Policy::project),"canSet":can_set}))?;
        let mut s=lock(&self.store);s.prune();if self.closed.load(Ordering::Acquire)||s.epoch!=self.epoch{return Err(Failure::Conflict);}
        s.supersede(&self.target);
        if s.contexts.len()>=CONTEXTS{return Err(Failure::Conflict);}
        if s.contexts.contains_key(&id){return Err(Failure::Internal);}
        let mut target=self.target.clone();target.captured.target.reactions=Some(baseline.clone());
        s.contexts.insert(id,Context{target,expires:Instant::now()+TTL,selected,policy,baseline,busy:false,attempts:0,rows:0,seen:BTreeSet::new()});Ok(answer)
    }
    async fn set(&self,session:&str,id:&str,keys:Vec<Key>)->Result<Value>{
        let caps=self.caps()?;
        let context={let mut s=lock(&self.store);s.prune();let context=self.context(&s,id,session)?;if context.busy{return Err(Failure::Conflict);}s.remove(id);context};
        let selected=context.selected.as_ref().ok_or(Failure::Conflict)?;let policy=context.policy.as_ref().ok_or(Failure::Unsupported)?;
        let requested:BTreeSet<_>=keys.iter().cloned().collect();
        if keys.len()>16||requested.len()!=keys.len()||keys.iter().any(|k|!k.valid()){return Err(Failure::Invalid);}
        if &requested==selected{return Err(Failure::Conflict);}
        if !caps.has("reactions.set")||keys.iter().any(|k|matches!(k,Key::Custom{..})&&!caps.has("reactions.custom")){return Err(Failure::Unsupported);}
        let cap_limit=Some(handshake_limit(&caps)?);
        if [cap_limit,policy.max].into_iter().flatten().any(|m|keys.len() as u64>m){return Err(Failure::Invalid);}
        if keys.iter().any(|key|match &policy.keys{Some(allowed)=>!allowed.contains(key),None=>matches!(key,Key::Custom{..})}){return Err(Failure::Invalid);}
        if canonical(&self.check().await?)?!=canonical(&context.baseline)?{return Err(Failure::Conflict);}
        let params=ReactionsSetParams{account_id:self.target.thread.account_id.clone(),chat_id:self.target.thread.chat_id.clone(),message_id:self.target.id.clone(),reactions:keys.iter().map(Key::protocol).collect(),big:Some(false)};
        let (reply,raw)=self.call::<_,OptionalMessageResult>("reactions.set",&params,true).await?;
        wire_message(&raw).map_err(|_|Failure::OutcomeUnknown)?;
        let Some(mut message)=reply.message else{self.check().await.map_err(|_|Failure::OutcomeUnknown)?;self.caps().map_err(|_|Failure::OutcomeUnknown)?;events::notify(&self.changes,&self.target.thread.account_id);return Ok(json!({"snapshot":null}));};
        self.match_message(&mut message).map_err(|_|Failure::OutcomeUnknown)?;
        let (snapshot,confirmed)=fresh_snapshot(message.reactions.as_deref()).map_err(|_|Failure::OutcomeUnknown)?;
        if confirmed.as_ref().is_some_and(|c|c!=&requested){return Err(Failure::OutcomeUnknown);}
        let answer=bounded(json!({"snapshot":snapshot})).map_err(|_|Failure::OutcomeUnknown)?;
        self.apply(message).await.map_err(|_|Failure::OutcomeUnknown)?;Ok(answer)
    }
    async fn who(&self,session:&str,id:&str,key:Option<Key>,cursor:Option<String>)->Result<Value>{
        if key.as_ref().is_some_and(|k|!k.valid())||cursor.as_deref().is_some_and(|c|!is_valid_id(c)){return Err(Failure::Invalid);}
        if !self.caps()?.has("reactions.who"){return Err(Failure::Unsupported);}self.check().await?;
        // Receipt replay is still an original-owned read, not just a token hit.
        let replay={let s=lock(&self.store);self.context(&s,id,session)?;
            if let Some(cursor)=&cursor {s.pages.get(cursor).filter(|page|page.context==id&&page.key==key).ok_or(Failure::Invalid)?.reply.clone()}
            else {s.pages.values().find(|page|page.context==id&&page.key==key&&page.native.is_none()).and_then(|page|page.reply.clone())}
        };
        if let Some(reply)=replay {self.check().await?;self.caps()?;return reply;}
        let (page_id,native)={let mut s=lock(&self.store);s.prune();let c=self.context(&s,id,session)?;
            let existing=if let Some(cursor)=&cursor{let p=s.pages.get(cursor).filter(|p|p.context==id&&p.key==key).ok_or(Failure::Invalid)?;Some((cursor.clone(),p.clone()))}else{s.pages.iter().find(|(_,p)|p.context==id&&p.key==key&&p.native.is_none()).map(|(id,p)|(id.clone(),p.clone()))};
            if let Some((_,page))=&existing && page.busy {return Err(Failure::Conflict);}
            if c.busy||c.attempts>=8||c.rows>=256{return Err(Failure::Conflict);}
            let (page_id,native)=match existing{Some((id,p))=>(id,p.native),None=>{if s.pages.len()>=PAGES{return Err(Failure::Conflict);}let page_id=token()?;if s.pages.contains_key(&page_id){return Err(Failure::Internal);}s.pages.insert(page_id.clone(),PageReceipt{context:id.into(),key:key.clone(),native:None,reply:None,busy:false});(page_id,None)}};
            let c=s.contexts.get_mut(id).ok_or(Failure::Conflict)?;c.busy=true;c.attempts+=1;s.pages.get_mut(&page_id).ok_or(Failure::Internal)?.busy=true;(page_id,native)
        };
        let _usage=Usage{store:self.store.clone(),context:id.into(),page:page_id.clone()};
        let result=self.who_page(id,key.clone(),native).await;
        let mut s=lock(&self.store);let _=self.context(&s,id,session)?;
        if let Some(page)=s.pages.get_mut(&page_id){page.reply=Some(result.clone());}result
    }
    async fn who_page(&self,id:&str,key:Option<Key>,native:Option<String>)->Result<Value>{
        let params=ReactionsWhoParams{account_id:self.target.thread.account_id.clone(),chat_id:self.target.thread.chat_id.clone(),message_id:self.target.id.clone(),key:key.as_ref().map(Key::protocol),limit:32,cursor:native.clone()};
        let (reply,raw)=self.call::<_,ReactionsWhoResult>("reactions.who",&params,false).await?;wire_keys(&raw,"reactors",true)?;
        if reply.reactors.len()>32||reply.next_cursor.as_ref().is_some_and(|c|c.is_empty()||c.len()>4096){return Err(Failure::Internal);}
        let mut items=Vec::new();for row in &reply.reactors{let ordinary=Key::from_protocol(&row.key)?;
            if !is_valid_id(&row.user_id)||key.as_ref().is_some_and(|filter|ordinary.as_ref()!=Some(filter)){return Err(Failure::Internal);}
            if let Some(key)=ordinary{items.push(json!({"userId":row.user_id,"key":key,"name":row.name.as_deref().map(short_name),"at":row.at.map(|t|t.unix_millis().to_string())}));}
        }
        self.check().await?;self.caps()?;
        let mut s=lock(&self.store);let c=s.contexts.get(id).filter(|c|c.expires>Instant::now()).ok_or(Failure::Conflict)?;
        if c.rows+reply.reactors.len()>256{return Err(Failure::Conflict);}
        if let Some(next)=&reply.next_cursor
            && (Some(next)==native.as_ref()||c.seen.contains(&(key.clone(),next.clone())))
        {return Err(Failure::Internal);}
        let next=if let Some(native)=&reply.next_cursor{if s.pages.len()>=PAGES{return Err(Failure::Conflict);}let next=token()?;if s.pages.contains_key(&next){return Err(Failure::Internal);}Some((next,native.clone()))}else{None};
        let answer=bounded(json!({"items":items,"nextCursor":next.as_ref().map(|(id,_)|id)}))?;
        let c=s.contexts.get_mut(id).ok_or(Failure::Conflict)?;c.rows+=reply.reactors.len();
        if let Some((next,native))=next{c.seen.insert((key.clone(),native.clone()));s.pages.insert(next,PageReceipt{context:id.into(),key,native:Some(native),reply:None,busy:false});}Ok(answer)
    }
}
struct Usage {store:Arc<Mutex<Store>>,context:String,page:String}
impl Drop for Usage {fn drop(&mut self){
    let mut s=lock(&self.store);
    if let Some(c)=s.contexts.get_mut(&self.context){c.busy=false;}
    if let Some(p)=s.pages.get_mut(&self.page){p.busy=false;}
}}
impl Policy {
    fn from_result(result:ReactionsAvailableResult)->Result<Self>{
        let keys=if let Some(keys)=result.reactions{if keys.len()>256{return Err(Failure::Unsupported);}let mut values=Vec::new();let mut unique=BTreeSet::new();for key in keys{if let Some(key)=Key::from_protocol(&key)?{if !unique.insert(key.clone()){return Err(Failure::Internal);}values.push(key);}}if values.len()>256{return Err(Failure::Unsupported);}Some(values)}else{None};
        Ok(Self{keys,allow_custom:result.allow_custom,max:result.max_per_message})
    }
}
fn fresh_snapshot(reactions:Option<&[Reaction]>)->Result<(Option<Value>,Option<BTreeSet<Key>>)>{
    let Some(reactions)=reactions else{return Ok((None,None));};if reactions.len()>128{return Err(Failure::Unsupported);}let mut items=Vec::new();let mut unique=BTreeSet::new();let mut selected=BTreeSet::new();let mut paid_seen=false;
    for reaction in reactions{if let Some(key)=Key::from_protocol(&reaction.key)?{
        if !unique.insert(key.clone()){return Err(Failure::Internal);}
        if reaction.mine{selected.insert(key.clone());}
        items.push(json!({"key":key,"count":reaction.count.to_string(),"mine":reaction.mine}));
    }else{if paid_seen{return Err(Failure::Internal);}paid_seen=true;}}
    if items.len()>128{return Err(Failure::Unsupported);}Ok((Some(json!({"items":items})),Some(selected)))
}
fn wire_key(value:&Value)->Result<()>{let object=value.as_object().ok_or(Failure::Internal)?;let keys=["emoji","custom_emoji_id","paid"];if keys.into_iter().filter(|k|object.contains_key(*k)).count()!=1||object.get("paid").is_some_and(|v|v.as_bool()!=Some(true)){return Err(Failure::Internal);}Ok(())}
fn wire_keys(value:&Value,field:&str,nested:bool)->Result<()>{if let Some(values)=value.get(field).filter(|v|!v.is_null()){for value in values.as_array().ok_or(Failure::Internal)?{wire_key(if nested{value.get("key").ok_or(Failure::Internal)?}else{value})?;}}Ok(())}
fn wire_message(value:&Value)->Result<()>{if let Some(message)=value.get("message").filter(|v|!v.is_null()){wire_keys(message,"reactions",true)?;}Ok(())}
fn short_name(name:&str)->String{if name.len()<=256{return name.into();}let mut end=253;while !name.is_char_boundary(end){end-=1;}format!("{}…",&name[..end])}
fn handshake_limit(caps:&Capabilities)->Result<u64>{match caps.get("reactions.set"){
    Some(Flag::Bool(true))=>Ok(1),Some(Flag::Params(p))=>match p.get("max"){None=>Ok(1),Some(v)=>v.as_u64().filter(|m|*m>=1).ok_or(Failure::Unsupported)},_=>Err(Failure::Unsupported),
}}
fn cached_snapshot(db:&Db,row:&MessageRow)->Result<Value>{
    if row.action.is_some()||row.deleted_at.is_some()||row.message_id.starts_with("local:")||matches!(row.delivery.as_deref(),Some("sending"|"failed")){return Ok(Value::Null);}
    let mut items=Vec::new();for reaction in ch_db::list_reactions(db.conn(),row.id)?{let key=match Key::from_protocol(&reaction.key_json){Ok(key)=>key,Err(_)=>return Ok(Value::Null)};if let Some(key)=key{items.push(json!({"key":key,"count":if reaction.count>=0{Some(reaction.count.to_string())}else{None},"mine":null}));if items.len()==8{break;}}}
    Ok(if items.is_empty(){Value::Null}else{json!({"items":items})})
}

#[cfg(test)]
#[path="reactions_tests.rs"]
mod tests;

fn paid_count(value:&str)->Result<u64>{
    if value.is_empty()||value.len()>20||value.starts_with('0')||!value.bytes().all(|b|b.is_ascii_digit()){return Err(Failure::Invalid);}
    value.parse::<u64>().ok().filter(|n|*n>0&&*n<=i32::MAX as u64).ok_or(Failure::Invalid)
}
fn paid_personal(rows:Option<&[Reaction]>)->Result<u64>{
    let rows=rows.ok_or(Failure::Conflict)?;fresh_snapshot(Some(rows))?;
    match rows.iter().find(|r|matches!(r.key,ReactionKey::Paid{paid:true})){
        Some(row)=>{let own=row.my_count.ok_or(Failure::Conflict)?;if own>row.count||row.mine!=(own>0){return Err(Failure::Conflict);}Ok(own)},None=>Ok(0),
    }
}
