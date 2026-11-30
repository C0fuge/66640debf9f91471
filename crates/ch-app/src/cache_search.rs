//! Bounded cache-only search sessions and exact original-owner History navigation.
use super::*;
use ch_core::search::{Scope,SearchRequest};
use ch_db::MessageRow;
use serde::{Deserialize,Deserializer};
use std::{collections::BTreeMap,time::{Duration,Instant}};

const PAGE:u32=32;
const PAGES:u32=8;
const SESSIONS:usize=128;
const TTL:Duration=Duration::from_secs(300);

#[derive(Default)]
pub(crate) enum SearchContext {#[default] Legacy,Session(Option<String>)}
impl<'de> Deserialize<'de> for SearchContext {
    fn deserialize<D:Deserializer<'de>>(decoder:D)->std::result::Result<Self,D::Error> {
        Option::<String>::deserialize(decoder).map(Self::Session)
    }
}
pub(super) struct SearchJob {thread:Thread,query:String,offset:u32,limit:u32,zone:i32,context:SearchContext}
#[derive(Clone,PartialEq,Eq)]
struct CachedTarget {chat:i64,birth:i64,kind:String,topic:Option<(i64,i64)>}
impl CachedTarget {
    fn capture(db:&Db,thread:&Thread)->Result<Self> {
        let target=Target::capture(db,thread)?;
        if target.chat.kind.len()>128 {return Err(Failure::Internal);}
        Ok(Self {chat:target.chat.id,birth:target.chat.created_at,kind:target.chat.kind,topic:target.topic.map(|topic|(topic.id,topic.created_at))})
    }
    fn check(&self,db:&Db,thread:&Thread)->Result<()> {if *self!=Self::capture(db,thread)? {Err(Failure::Conflict)} else {Ok(())}}
}
#[derive(Clone,PartialEq,Eq)]
struct Issued {row:i64,birth:i64,conversation:i64,id:String,topic:Option<String>}
impl Issued {
    fn from(row:&MessageRow)->Self {Self {row:row.id,birth:row.created_at,conversation:row.conversation_id,id:row.message_id.clone(),topic:row.topic_id.clone()}}
    fn check(&self,row:&MessageRow)->Result<()> {if row.is_scheduled || *self!=Self::from(row) {Err(Failure::Conflict)} else {Ok(())}}
}
#[derive(Clone)]
struct Session {owner:AccountStorageObservation,thread:Thread,target:CachedTarget,query:String,zone:i32,next:Option<u32>,pages:u32,
    issued:BTreeMap<String,Issued>,expires:Instant,busy:bool}
#[derive(Default)]
pub(super) struct Sessions(BTreeMap<String,Session>);
impl Sessions {
    pub(super) fn clear(&mut self) {self.0.clear();}
    fn prune(&mut self) {let now=Instant::now();self.0.retain(|_,entry|entry.expires>now&&!entry.owner.is_revoked());}
    fn get(&mut self,token:&str,thread:&Thread)->Result<Session> {
        self.prune();self.0.get(token).filter(|entry|entry.thread==*thread).cloned().ok_or(Failure::Conflict)
    }
}
struct PageAdmission {sessions:Arc<Mutex<Sessions>>,token:String,armed:bool}
impl Drop for PageAdmission {
    fn drop(&mut self) {
        if !self.armed {return;}
        if let Some(session)=self.sessions.lock().unwrap_or_else(|e|e.into_inner()).0.get_mut(&self.token) {session.busy=false;}
    }
}
fn valid_thread(thread:&Thread)->bool {is_valid_id(&thread.account_id)&&is_valid_id(&thread.chat_id)&&thread.topic_id.as_deref().is_none_or(is_valid_id)}
fn valid_token(token:&str)->bool {!token.is_empty()&&token.len()<=4096}
fn ready(core:&Core,stop:&CancellationToken)->Result<()> {
    if core.storage_failed() {return Err(Failure::StorageUnavailable);}
    if stop.is_cancelled() {return Err(Failure::Unavailable);}Ok(())
}
fn active(core:&Core,stop:&CancellationToken,owner:&AccountStorageObservation)->Result<()> {
    ready(core,stop)?;if owner.is_revoked() {return Err(Failure::Unavailable);}Ok(())
}
fn token()->Result<String> {
    let mut bytes=[0u8;16];getrandom::fill(&mut bytes).map_err(|_|Failure::Internal)?;
    Ok(bytes.iter().map(|byte|format!("{byte:02x}")).collect())
}

impl Service {
    pub(crate) async fn search_cache(self:&Arc<Self>,thread:Thread,query:String,offset:u32,limit:u32,zone:i32,context:SearchContext)->Result<Value> {
        if !valid_thread(&thread)||!(-1440..=1440).contains(&zone) {return Err(Failure::Invalid);}
        if let SearchContext::Session(cursor)=&context
            && (limit!=PAGE||query.len()>4096||cursor.as_deref().is_some_and(|value|!valid_token(value))
                ||cursor.is_none()&&offset!=0) {
            return Err(Failure::Invalid);
        }
        self.admit(Job::CacheSearch(Box::new(SearchJob {thread,query,offset,limit,zone,context}))).await
    }
    pub(crate) async fn open_cached(self:&Arc<Self>,thread:Thread,message_id:String,limit:u32,context:Option<String>)->Result<Value> {
        if !valid_thread(&thread)||!is_valid_id(&message_id)||!(1..=100).contains(&limit)
            ||context.as_deref().is_some_and(|value|!valid_token(value)) {return Err(Failure::Invalid);}
        self.admit(Job::OpenCached {thread,message_id,limit,context}).await
    }
    pub(super) async fn cache_search_work(&self,job:SearchJob,life:Arc<Life>)->Result<Value> {
        let _request_life=life.clone();
        ready(&self.core,&self.stop)?;
        let SearchJob {thread,query,offset,limit,zone,context}=job;
        let mut admission=None;
        let previous=if let SearchContext::Session(Some(token))=&context {
            let mut sessions=self.cache_sessions.lock().unwrap_or_else(|e|e.into_inner());
            let previous=sessions.get(token,&thread)?;
            if previous.busy||previous.pages>=PAGES||previous.next!=Some(offset)||previous.query!=query||previous.zone!=zone {return Err(Failure::Conflict);}
            sessions.0.get_mut(token).ok_or(Failure::Conflict)?.busy=true;
            admission=Some(PageAdmission {sessions:self.cache_sessions.clone(),token:token.clone(),armed:true});Some(previous)
        } else {None};
        let owner=match &previous {Some(session)=>session.owner.clone(),None=>self.core.accounts().storage_observation_for(&thread.account_id).await?};
        active(&self.core,&self.stop,&owner)?;
        #[cfg(test)] {
            let checkpoint=self.checkpoint.clone();let life=life.clone();
            projection::blocking(move|| {let _life=life;let hook=checkpoint.lock().unwrap_or_else(|e|e.into_inner()).clone();
                if let Some(hook)=hook {hook("cache_search_metadata");}Ok(())}).await?;
        }
        let binding=self.core.accounts().storage_binding_for_observation(&owner).await?;
        let scope=thread.clone();let expected=previous.as_ref().map(|value|value.target.clone());
        let request=SearchRequest {query:query.clone(),scope:Scope::Chat {account_id:thread.account_id.clone(),chat_id:thread.chat_id.clone(),topic_id:thread.topic_id.clone()},
            limit,offset,utc_offset_minutes:zone,..Default::default()};
        let core=self.core.clone();let stopped=self.stop.clone();let observed=owner.clone();
        #[cfg(test)] let checkpoint=self.checkpoint.clone();
        let (mut value,target,issued)=self.read_with_enabled("cache_search_sql",life,binding,false,move|db| {
            active(&core,&stopped,&observed)?;
            let target=CachedTarget::capture(db,&scope)?;if let Some(expected)=&expected {expected.check(db,&scope)?;}
            let page=ch_core::search::search(db.conn(),&request)?;
            let mut issued=BTreeMap::new();
            for hit in &page.hits {
                let row=ch_db::get_message_by_id(db.conn(),hit.message_rowid)?.ok_or(Failure::Missing)?;
                if row.conversation_id!=target.chat||hit.conversation_id!=target.chat||hit.account_id!=scope.account_id||hit.chat_id!=scope.chat_id
                    ||row.message_id!=hit.message_id||row.topic_id!=hit.topic_id||row.sent_at!=hit.sent_at||row.is_scheduled
                    ||!is_valid_id(&row.message_id)||row.topic_id.as_deref().is_some_and(|topic|!is_valid_id(topic))
                    ||scope.topic_id.is_some()&&row.topic_id!=scope.topic_id {return Err(Failure::Conflict);}
                issued.insert(row.message_id.clone(),Issued::from(&row));
            }
            let value=projection::search(page);
            #[cfg(test)] {let hook=checkpoint.lock().unwrap_or_else(|e|e.into_inner()).clone();if let Some(hook)=hook {hook("cache_search_projected");}}
            target.check(db,&scope)?;active(&core,&stopped,&observed)?;
            Ok((value,target,issued))
        }).await?;
        active(&self.core,&self.stop,&owner)?;
        if !matches!(&context,SearchContext::Legacy) {
            let expected_next=offset.checked_add(PAGE).ok_or(Failure::Conflict)?;
            let next=match &value["nextOffset"] {Value::Null=>None,value=>Some(value.as_u64().filter(|value|*value==u64::from(expected_next)).ok_or(Failure::Internal)? as u32)};
            let mut session=previous.unwrap_or_else(||Session {owner:owner.clone(),thread:thread.clone(),target,query,zone,next:None,pages:0,issued:BTreeMap::new(),expires:Instant::now()+TTL,busy:false});
            session.pages+=1;
            for (id,row) in issued {
                if session.issued.get(&id).is_some_and(|previous|previous!=&row) {return Err(Failure::Conflict);}
                session.issued.insert(id,row);
            }
            if session.issued.len()>256 {return Err(Failure::Conflict);}
            session.next=if session.pages==PAGES {None} else {next};session.busy=false;
            let mut sessions=self.cache_sessions.lock().unwrap_or_else(|e|e.into_inner());sessions.prune();
            active(&self.core,&self.stop,&owner)?;
            let context=match context {
                SearchContext::Session(Some(token))=>{if !sessions.0.contains_key(&token) {return Err(Failure::Conflict);}token},
                _=>{if sessions.0.len()>=SESSIONS {return Err(Failure::Conflict);}let token=token()?;if sessions.0.contains_key(&token) {return Err(Failure::Internal);}token},
            };
            value["context"]=json!(context);value["nextOffset"]=json!(session.next);
            if let Some(admission)=admission.as_mut() {admission.armed=false;}sessions.0.insert(context,session);
        }
        drop(admission);active(&self.core,&self.stop,&owner)?;Ok(value)
    }
    pub(super) async fn open_cached_work(&self,thread:Thread,message_id:String,limit:u32,context:Option<String>,life:Arc<Life>)->Result<Value> {
        let _request_life=life.clone();
        ready(&self.core,&self.stop)?;
        let session=context.as_deref().map(|token|self.cache_sessions.lock().unwrap_or_else(|e|e.into_inner()).get(token,&thread)).transpose()?;
        let owner=match &session {Some(session)=>session.owner.clone(),None=>self.core.accounts().storage_observation_for(&thread.account_id).await?};
        active(&self.core,&self.stop,&owner)?;
        let expected=session.as_ref().map(|session|session.target.clone());
        let issued=session.as_ref().map(|session|session.issued.get(&message_id).cloned().ok_or(Failure::Conflict)).transpose()?;
        let binding=self.core.accounts().storage_binding_for_observation(&owner).await?;
        let scope=thread.clone();let id=message_id.clone();let core=self.core.clone();let stopped=self.stop.clone();let observed=owner.clone();
        let (target,issued)=self.read_with_enabled("cache_open_capture",life.clone(),binding,false,move|db| {
            active(&core,&stopped,&observed)?;let target=CachedTarget::capture(db,&scope)?;if let Some(expected)=expected {expected.check(db,&scope)?;}
            let row=ch_db::get_message(db.conn(),target.chat,&id)?.filter(|row|!row.is_scheduled&&scope.topic_id.as_ref().is_none_or(|topic|row.topic_id.as_ref()==Some(topic))).ok_or(Failure::Missing)?;
            if let Some(issued)=issued {issued.check(&row)?;}
            Ok((target,Issued::from(&row)))
        }).await?;
        active(&self.core,&self.stop,&owner)?;
        let page=self.history.open_cached_message_owned(&thread.chat_key(),&message_id,limit,&owner).await.map_err(|error|match error {
            ch_core::history::HistoryError::UnknownMessage(_)=>Failure::Missing,error=>Failure::from(error),
        })?;
        if page.owner_observation()!=Some(&owner)||page.target.as_deref()!=Some(message_id.as_str()) {return Err(Failure::Conflict);}
        let matches=page.messages().filter(|row|row.message_id==message_id).collect::<Vec<_>>();
        if matches.len()!=1 {return Err(Failure::Missing);}issued.check(matches[0])?;
        let actual=(*matches[0]).clone();drop(matches);let lease=self.history.projection_lease(&owner).await?;
        let binding=self.core.accounts().storage_binding_for_observation(&owner).await?;
        let scope=thread.clone();let core=self.core.clone();let stopped=self.stop.clone();let observed=owner.clone();
        #[cfg(test)] let checkpoint=self.checkpoint.clone();
        let mut value=self.read_with_enabled("cache_open_projection",life,binding,false,move|db| {
            active(&core,&stopped,&observed)?;lease.check(db.conn())?;target.check(db,&scope)?;
            let current=ch_db::get_message_by_id(db.conn(),issued.row)?.ok_or(Failure::Missing)?;issued.check(&current)?;
            if current!=actual {return Err(Failure::Conflict);}
            let value=crate::reactions::project_cached_history(db,page)?;
            #[cfg(test)] {let hook=checkpoint.lock().unwrap_or_else(|e|e.into_inner()).clone();if let Some(hook)=hook {hook("cache_open_projected");}}
            target.check(db,&scope)?;lease.check(db.conn())?;active(&core,&stopped,&observed)?;Ok(value)
        }).await?;
        active(&self.core,&self.stop,&owner)?;
        if let Some(token)=context {self.cache_sessions.lock().unwrap_or_else(|e|e.into_inner()).get(&token,&thread)?;}
        let registered=self.replies.replies.register(owner.clone()).ok_or(Failure::Unavailable)?;
        value["ownerContext"]=serde_json::to_value(registered).map_err(|_|Failure::Internal)?;
        active(&self.core,&self.stop,&owner)?;Ok(value)
    }
}

#[cfg(test)]
#[path="cache_search_tests.rs"]
mod tests;
