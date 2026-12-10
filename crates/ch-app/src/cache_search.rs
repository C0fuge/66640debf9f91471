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
const GLOBAL_PAGE: u32 = 16;
const GLOBAL_MAX_OFFSET: u32 = 4096;
const GLOBAL_SESSIONS: usize = 64;

pub(super) struct GlobalJob {
    account_id: Option<String>,
    query: String,
    offset: u32,
    zone: i32,
}

#[derive(Default)]
pub(crate) enum SearchContext {#[default] Legacy,Session(Option<String>)}
impl<'de> Deserialize<'de> for SearchContext {
    fn deserialize<D:Deserializer<'de>>(decoder:D)->std::result::Result<Self,D::Error> {
        Option::<String>::deserialize(decoder).map(Self::Session)
    }
}
pub(super) struct SearchJob {thread:Thread,query:String,offset:u32,limit:u32,zone:i32,context:SearchContext}
#[derive(Clone,PartialEq,Eq)]
struct CachedTarget {chat:i64,birth:i64,kind:String,topic:Option<(i64,i64)>,generation:ch_db::HistoryGeneration}
impl CachedTarget {
    fn capture(db:&Db,thread:&Thread)->Result<Self> {
        let target=Target::capture(db,thread)?;
        if target.chat.kind.len()>128 {return Err(Failure::Internal);}
        Ok(Self {generation:target.generation,chat:target.chat.id,birth:target.chat.created_at,kind:target.chat.kind,topic:target.topic.map(|topic|(topic.id,topic.created_at))})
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
#[derive(Clone)]
struct PreviewSession {owner:AccountStorageObservation,thread:Thread,target:CachedTarget,issued:BTreeMap<String,Issued>,expires:Instant,
    topics:BTreeMap<String,Option<CachedTopic>>,run:CancellationToken,caps:Arc<Capabilities>,capability:&'static str}
#[derive(Clone)]
struct GlobalContext {
    owner: AccountStorageObservation,
    thread: Thread,
    target: CachedTarget,
    issued: BTreeMap<String, Issued>,
    expires: Instant,
}
pub(super) struct PreviewOrigin {pub(super) owner:AccountStorageObservation,pub(super) run:CancellationToken,
    pub(super) caps:Arc<Capabilities>,pub(super) capability:&'static str}
#[derive(Clone)]
struct CachedTopic {key:String,id:i64,birth:i64}
fn check_preview_topic(db:&Db,chat:i64,expected:&Option<Option<CachedTopic>>)->Result<()> {
    if let Some(Some(expected))=expected {
        let topic=ch_db::get_topic(db.conn(),chat,&expected.key)?.filter(|row|!row.is_gone).ok_or(Failure::Conflict)?;
        if topic.id!=expected.id||topic.created_at!=expected.birth {return Err(Failure::Conflict);}
    }Ok(())
}
#[derive(Clone)]
enum Context {Search(Session),Preview(PreviewSession),Global(GlobalContext)}
impl Context {
    fn owner(&self)->&AccountStorageObservation {match self {Self::Search(value)=>&value.owner,Self::Preview(value)=>&value.owner,Self::Global(value)=>&value.owner}}
    fn thread(&self)->&Thread {match self {Self::Search(value)=>&value.thread,Self::Preview(value)=>&value.thread,Self::Global(value)=>&value.thread}}
    fn target(&self)->&CachedTarget {match self {Self::Search(value)=>&value.target,Self::Preview(value)=>&value.target,Self::Global(value)=>&value.target}}
    fn issued(&self)->&BTreeMap<String,Issued> {match self {Self::Search(value)=>&value.issued,Self::Preview(value)=>&value.issued,Self::Global(value)=>&value.issued}}
    fn expires(&self)->Instant {match self {Self::Search(value)=>value.expires,Self::Preview(value)=>value.expires,Self::Global(value)=>value.expires}}
    #[cfg(test)] fn search(&self)->&Session {let Self::Search(value)=self else {panic!("expected search context")};value}
}
#[derive(Default)]
pub(super) struct Sessions(BTreeMap<String,Context>, BTreeMap<String,Vec<GlobalContext>>);
impl Sessions {
    pub(super) fn clear(&mut self) {self.0.clear();self.1.clear();}
    pub(super) fn invalidate_history(&mut self,account:&str,chat:&str) {
        let unaffected=|thread:&Thread|thread.account_id!=account||thread.chat_id!=chat;
        self.0.retain(|_,context|unaffected(context.thread()));
        self.1.retain(|_,contexts| {contexts.retain(|entry|unaffected(&entry.thread));!contexts.is_empty()});
    }
    fn prune(&mut self) {let now=Instant::now();self.0.retain(|_,entry|entry.expires()>now&&!entry.owner().is_revoked()
        && !matches!(entry,Context::Preview(value) if value.run.is_cancelled()));
        self.1.retain(|_,contexts| {contexts.retain(|entry|entry.expires>now&&!entry.owner.is_revoked());!contexts.is_empty()});
    }
    fn get(&mut self,token:&str,thread:&Thread)->Result<Context> {
        self.prune();self.0.get(token).filter(|entry|entry.thread()==thread).cloned()
            .or_else(||self.1.get(token)?.iter().find(|entry|&entry.thread==thread).cloned().map(Context::Global))
            .ok_or(Failure::Conflict)
    }
}
struct PageAdmission {sessions:Arc<Mutex<Sessions>>,token:String,armed:bool}
impl Drop for PageAdmission {
    fn drop(&mut self) {
        if !self.armed {return;}
        if let Some(Context::Search(session))=self.sessions.lock().unwrap_or_else(|e|e.into_inner()).0.get_mut(&self.token) {session.busy=false;}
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

pub(super) struct PreviewCapture {target:CachedTarget,issued:BTreeMap<String,Issued>,topics:BTreeMap<String,Option<CachedTopic>>}
// Called inside the preview's existing original-owner read snapshot. Only the
// first32 observations can receive a proof; no message/reference is materialized.
pub(super) fn preview_rows(db:&Db,thread:&Thread,items:&[Value])->Result<PreviewCapture> {
    let target=CachedTarget::capture(db,thread)?;let mut issued=BTreeMap::new();let mut topics=BTreeMap::new();
    for item in items.iter().take(PAGE as usize) {
        let id=item["messageId"].as_str().ok_or(Failure::Internal)?;
        let topic=item["topicId"].as_str();
        if let Some(row)=ch_db::get_message(db.conn(),target.chat,id)?
            && !row.is_scheduled && !row.message_id.starts_with("local:") && row.topic_id.as_deref()==topic {
            let actual_topic=match row.topic_id.as_deref() {
                None=>None,
                Some(key)=>{let Some(topic)=ch_db::get_topic(db.conn(),target.chat,key)?.filter(|row|!row.is_gone) else {continue;};
                    Some(CachedTopic {key:key.to_owned(),id:topic.id,birth:topic.created_at})},
            };
            topics.insert(id.to_owned(),actual_topic);
            issued.insert(id.to_owned(),Issued::from(&row));
        }
    }
    target.check(db,thread)?;Ok(PreviewCapture {target,issued,topics})
}

impl Service {
    pub(crate) async fn search_global(self:&Arc<Self>,account_id:Option<String>,query:String,offset:u32,zone:i32)->Result<Value> {
        if query.len()>4096 || query.trim().is_empty() || !(-1440..=1440).contains(&zone)
            || offset>GLOBAL_MAX_OFFSET || !offset.is_multiple_of(GLOBAL_PAGE)
            || account_id.as_deref().is_some_and(|id|!is_valid_id(id)) {
            return Err(Failure::Invalid);
        }
        self.admit(Job::GlobalSearch(Box::new(GlobalJob {account_id,query,offset,zone}))).await
    }

    pub(super) async fn search_global_work(&self,job:GlobalJob,life:Arc<Life>)->Result<Value> {
        ready(&self.core,&self.stop)?;
        let request=SearchRequest {query:job.query,scope:Scope::Global {account_id:job.account_id.clone()},
            offset:job.offset,limit:GLOBAL_PAGE,utc_offset_minutes:job.zone,..Default::default()};
        let read=self.db.clone();
        let query=request.clone();
        let actual=life.clone();
        // Discover the small set of owners. The real search below starts only
        // after their exact scopes have been acquired.
        let owners=projection::blocking(move || {
            let _actual=actual;
            let db=read.lock().unwrap_or_else(|e|e.into_inner());
            Ok(ch_core::search::search(db.conn(),&query)?.hits.into_iter().map(|hit|hit.account_id).collect::<BTreeSet<_>>())
        }).await?;
        let mut bindings=BTreeMap::new();
        for id in owners {
            ready(&self.core,&self.stop)?;
            let binding=self.core.accounts().storage_binding_for(&id).await?;
            bindings.insert(id,binding);
        }
        let db=self.db.clone();
        let core=self.core.clone();
        let stop=self.stop.clone();
        let sessions=self.cache_sessions.clone();
        #[cfg(test)] let checkpoint=self.checkpoint.clone();
        projection::blocking(move || {
            let _actual=life;
            ready(&core,&stop)?;
            let db=db.lock().unwrap_or_else(|e|e.into_inner());
            let tx=db.conn().unchecked_transaction().map_err(ch_db::Error::from)?;
            let page=ch_core::search::search(&tx,&request)?;
            let expires=Instant::now()+TTL;
            let mut contexts:Vec<GlobalContext>=Vec::new();
            let mut hits=Vec::new();
            for hit in page.hits {
                let thread=Thread {account_id:hit.account_id,chat_id:hit.chat_id,topic_id:hit.topic_id};
                if !valid_thread(&thread)||!is_valid_id(&hit.message_id)||hit.message_id.starts_with("local:") {continue;}
                let binding=bindings.get(&thread.account_id).ok_or(Failure::Conflict)?;
                let owner=binding.observation();
                active(&core,&stop,&owner)?;
                // Gone topics and chats may still hold FTS rows. They cannot
                // offer an exact navigation target.
                let target=match CachedTarget::capture(&db,&thread) {
                    Ok(value)=>value,Err(Failure::Missing)=>continue,Err(error)=>return Err(error),
                };
                let row=ch_db::get_message_by_id(&tx,hit.message_rowid)?.ok_or(Failure::Conflict)?;
                if hit.conversation_id!=target.chat||row.conversation_id!=target.chat
                    ||row.message_id!=hit.message_id||row.topic_id!=thread.topic_id||row.is_scheduled
                    ||!page.generations.contains(&target.generation) {return Err(Failure::Conflict);}
                let issued=Issued::from(&row);
                if let Some(context)=contexts.iter_mut().find(|value|value.thread==thread) {
                    context.issued.insert(hit.message_id.clone(),issued);
                } else {
                    contexts.push(GlobalContext {owner,thread:thread.clone(),target,
                        issued:BTreeMap::from([(hit.message_id.clone(),issued)]),expires});
                }
                let title=hit.chat_title.map(|title|title.chars().take(128).collect::<String>());
                let highlights=hit.snippet.highlights.into_iter().map(|span|json!({"offset":span.offset,"length":span.length})).collect::<Vec<_>>();
                hits.push(json!({"thread":thread,"messageId":hit.message_id,"chatTitle":title,
                    "sentAt":hit.sent_at.to_string(),"snippet":hit.snippet.text,"snippetHighlights":highlights}));
            }
            tx.commit().map_err(ch_db::Error::from)?;
            #[cfg(test)] if let Some(hook)=checkpoint.lock().unwrap_or_else(|e|e.into_inner()).clone() {hook("global_search_projected");}
            let mut cache=sessions.lock().unwrap_or_else(|e|e.into_inner());
            cache.prune();
            for context in &contexts {
                active(&core,&stop,&context.owner)?;
                let owner=context.owner.owner();
                if !ch_db::get_account(db.conn(),&context.thread.account_id)?.is_some_and(|current|
                    current.created_at==owner.created_at&&current.plugin_id==owner.plugin_id) {return Err(Failure::Conflict);}
                context.target.check(&db,&context.thread)?;
                for issued in context.issued.values() {
                    issued.check(&ch_db::get_message_by_id(db.conn(),issued.row)?.ok_or(Failure::Conflict)?)?;
                }
            }
            ready(&core,&stop)?;
            let context=if contexts.is_empty() {None} else {Some(token()?)};
            let next=page.next_offset.filter(|offset|*offset<=GLOBAL_MAX_OFFSET);
            let reply=json!({"accountId":job.account_id,"offset":job.offset,"nextOffset":next,"context":context,
                "hits":hits,"invalidFilters":page.parsed.invalid});
            if serde_json::to_vec(&reply).map_err(|_|Failure::Internal)?.len()>120*1024 {return Err(Failure::Invalid);}
            if let Some(context)=context {
                if cache.0.contains_key(&context)||cache.1.contains_key(&context) {return Err(Failure::Internal);}
                if cache.1.len()>=GLOBAL_SESSIONS
                    && let Some(old)=cache.1.iter().min_by_key(|(_,rows)|rows[0].expires).map(|(key,_)|key.clone()) {
                    cache.1.remove(&old);
                }
                cache.1.insert(context,contexts);
            }
            Ok(reply)
        }).await
    }

    pub(super) fn issue_preview_context(&self,origin:PreviewOrigin,thread:&Thread,mut value:Value,capture:PreviewCapture)->Result<Value> {
        let PreviewOrigin {owner,run,caps,capability}=origin;
        self.live(&owner,&run,&caps,capability)?;
        if !capture.issued.is_empty() {
            let mut sessions=self.cache_sessions.lock().unwrap_or_else(|e|e.into_inner());sessions.prune();
            if sessions.0.len()>=SESSIONS {return Err(Failure::Conflict);}
            let token=token()?;if sessions.0.contains_key(&token) {return Err(Failure::Internal);}
            let items=value["items"].as_array_mut().ok_or(Failure::Internal)?;
            for item in items {if item["messageId"].as_str().is_some_and(|id|capture.issued.contains_key(id)) {item["cachedContext"]=json!(token);}}
            self.live(&owner,&run,&caps,capability)?;
            sessions.0.insert(token,Context::Preview(PreviewSession {owner:owner.clone(),thread:thread.clone(),target:capture.target,issued:capture.issued,
                topics:capture.topics,expires:Instant::now()+TTL,run:run.clone(),caps:caps.clone(),capability}));
        }
        self.live(&owner,&run,&caps,capability)?;Ok(value)
    }
    fn check_context(&self,context:&Context)->Result<()> {
        active(&self.core,&self.stop,context.owner())?;
        if let Context::Preview(value)=context {self.live(&value.owner,&value.run,&value.caps,value.capability)?;}
        Ok(())
    }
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
            let Context::Search(previous)=sessions.get(token,&thread)? else {return Err(Failure::Conflict);};
            if previous.busy||previous.pages>=PAGES||previous.next!=Some(offset)||previous.query!=query||previous.zone!=zone {return Err(Failure::Conflict);}
            let Some(Context::Search(stored))=sessions.0.get_mut(token) else {return Err(Failure::Conflict);};stored.busy=true;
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
        let lease=self.history.projection_lease(&owner).await?;
        let (mut value,target,issued)=self.read_with_enabled("cache_search_sql",life.clone(),binding,false,move|db| {
            active(&core,&stopped,&observed)?;
            let target=CachedTarget::capture(db,&scope)?;if let Some(expected)=&expected {expected.check(db,&scope)?;}
            let page=ch_core::search::search(db.conn(),&request)?;
            lease.check_generation(db.conn(),&target.generation)?;
            for generation in &page.generations {lease.check_generation(db.conn(),generation)?;}
            let mut issued=BTreeMap::new();
            for hit in &page.hits {
                let row=ch_db::get_message_by_id(db.conn(),hit.message_rowid)?.ok_or(Failure::Missing)?;
                if row.conversation_id!=target.chat||hit.conversation_id!=target.chat||hit.account_id!=scope.account_id||hit.chat_id!=scope.chat_id
                    ||row.message_id!=hit.message_id||row.topic_id!=hit.topic_id||row.sent_at!=hit.sent_at||row.is_scheduled
                    ||!is_valid_id(&row.message_id)||row.topic_id.as_deref().is_some_and(|topic|!is_valid_id(topic))
                    ||scope.topic_id.is_some()&&row.topic_id!=scope.topic_id {return Err(Failure::Conflict);}
                issued.insert(row.message_id.clone(),Issued::from(&row));
            }
            let generations=page.generations.clone();
            let mut value=projection::search(page);value["historyGeneration"]=json!(projection::generation(&target.generation));
            #[cfg(test)] {let hook=checkpoint.lock().unwrap_or_else(|e|e.into_inner()).clone();if let Some(hook)=hook {hook("cache_search_projected");}}
            target.check(db,&scope)?;lease.check_generation(db.conn(),&target.generation)?;
            for generation in &generations {lease.check_generation(db.conn(),generation)?;}active(&core,&stopped,&observed)?;
            Ok((value,target,issued))
        }).await?;
        self.validate_history_projection(&owner,vec![target.generation.clone()],life).await?;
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
            if let Some(admission)=admission.as_mut() {admission.armed=false;}sessions.0.insert(context,Context::Search(session));
        }
        drop(admission);active(&self.core,&self.stop,&owner)?;Ok(value)
    }
    pub(super) async fn open_cached_work(&self,thread:Thread,message_id:String,limit:u32,context:Option<String>,life:Arc<Life>)->Result<Value> {
        let _request_life=life.clone();
        ready(&self.core,&self.stop)?;
        let session=context.as_deref().map(|token|self.cache_sessions.lock().unwrap_or_else(|e|e.into_inner()).get(token,&thread)).transpose()?;
        if let Some(session)=&session {self.check_context(session)?;}
        let owner=match &session {Some(session)=>session.owner().clone(),None=>self.core.accounts().storage_observation_for(&thread.account_id).await?};
        active(&self.core,&self.stop,&owner)?;
        let expected=session.as_ref().map(|session|session.target().clone());
        let issued=session.as_ref().map(|session|session.issued().get(&message_id).cloned().ok_or(Failure::Conflict)).transpose()?;
        let preview_topic=match &session {Some(Context::Preview(value))=>Some(value.topics.get(&message_id).cloned().ok_or(Failure::Conflict)?),_=>None};
        let captured_topic=preview_topic.clone();
        let binding=self.core.accounts().storage_binding_for_observation(&owner).await?;
        let scope=thread.clone();let id=message_id.clone();let core=self.core.clone();let stopped=self.stop.clone();let observed=owner.clone();
        let (target,issued)=self.read_with_enabled("cache_open_capture",life.clone(),binding,false,move|db| {
            active(&core,&stopped,&observed)?;let target=CachedTarget::capture(db,&scope)?;if let Some(expected)=expected {expected.check(db,&scope)?;}
            check_preview_topic(db,target.chat,&captured_topic)?;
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
        let page_generation=page.history_generation().cloned();
        let actual=(*matches[0]).clone();drop(matches);let lease=self.history.projection_lease(&owner).await?;
        let binding=self.core.accounts().storage_binding_for_observation(&owner).await?;
        let scope=thread.clone();let core=self.core.clone();let stopped=self.stop.clone();let observed=owner.clone();
        #[cfg(test)] let checkpoint=self.checkpoint.clone();
        let adopted_generation=target.generation.clone();
        let mut value=self.read_with_enabled("cache_open_projection",life.clone(),binding,false,move|db| {
            active(&core,&stopped,&observed)?;lease.check_generation(db.conn(),&target.generation)?;
            if let Some(generation)=&page_generation {lease.check_generation(db.conn(),generation)?;}target.check(db,&scope)?;
            check_preview_topic(db,target.chat,&preview_topic)?;
            let current=ch_db::get_message_by_id(db.conn(),issued.row)?.ok_or(Failure::Missing)?;issued.check(&current)?;
            if current!=actual {return Err(Failure::Conflict);}
            let value=crate::reactions::project_cached_history(db,page)?;
            #[cfg(test)] {let hook=checkpoint.lock().unwrap_or_else(|e|e.into_inner()).clone();if let Some(hook)=hook {hook("cache_open_projected");}}
            target.check(db,&scope)?;check_preview_topic(db,target.chat,&preview_topic)?;lease.check_generation(db.conn(),&target.generation)?;
            if let Some(generation)=&page_generation {lease.check_generation(db.conn(),generation)?;}active(&core,&stopped,&observed)?;Ok(value)
        }).await?;
        self.validate_history_projection(&owner,vec![adopted_generation],life).await?;
        active(&self.core,&self.stop,&owner)?;
        if let Some(token)=context {let context=self.cache_sessions.lock().unwrap_or_else(|e|e.into_inner()).get(&token,&thread)?;self.check_context(&context)?;}
        let registered=self.replies.replies.register(owner.clone()).ok_or(Failure::Unavailable)?;
        value["ownerContext"]=serde_json::to_value(registered).map_err(|_|Failure::Internal)?;
        active(&self.core,&self.stop,&owner)?;
        if let Some(session)=&session {self.check_context(session)?;}
        Ok(value)
    }
}

#[cfg(test)]
#[path="cache_search_tests.rs"]
mod tests;

#[cfg(test)]
#[path="preview_navigation_tests.rs"]
mod preview_tests;
