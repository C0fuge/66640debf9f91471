//! Original-issued user reads and one-use main-blocklist mutations, never raw RPC.
use super::*;
use crate::cached_media::ScopedPreviewTarget;
use ch_core::host::AccountPhase;
use ch_protocol::{Empty,events::AccountState,dto::Profile,methods::{BlockedListParams,BlockedListResult,BlockedSetParams,ContactsCommonChatsParams,ContactsCommonChatsResult,StoriesListParams,StoriesListResult}};
use serde::de::DeserializeOwned;
use std::{collections::BTreeMap,sync::atomic::{AtomicBool,Ordering},time::{Duration,Instant}};

const CONTEXTS:usize=128;
const TTL:Duration=Duration::from_secs(300);
const BUDGET:usize=128*1024;
fn lock<T>(value:&Mutex<T>)->std::sync::MutexGuard<'_,T> {value.lock().unwrap_or_else(|error|error.into_inner())}
fn token()->Option<String> {let mut bytes=[0u8;16];getrandom::fill(&mut bytes).ok()?;Some(bytes.iter().map(|byte|format!("{byte:02x}")).collect())}
fn bounded(value:Value)->Result<Value> {if serde_json::to_vec(&value).map_err(|_|Failure::Internal)?.len()>BUDGET {Err(Failure::Unsupported)} else {Ok(value)}}
fn valid_user(id:&str)->bool {is_valid_id(id)&&!id.starts_with("local:")}
fn valid_token(value:&str)->bool {!value.is_empty()&&value.len()<=4096}
fn self_id(core:&Core,owner:&AccountStorageObservation)->Option<String> {
    core.host().account(&owner.owner().plugin_id,&owner.owner().account_id)?.me.map(|me|me.id).filter(|id|valid_user(id))
}
struct Scope {revoked:CancellationToken}
#[derive(Clone)]
pub(super) struct Original {owner:AccountStorageObservation,run:CancellationToken,caps:Arc<Capabilities>,self_id:Option<String>,scope:Arc<Scope>}
impl Original {
    pub(super) fn known_self(&self)->Option<&str> {self.self_id.as_deref()}
    pub(super) fn revocation(&self)->CancellationToken {self.scope.revoked.clone()}
    fn control(&self,core:&Core,stop:&CancellationToken)->Result<()> {
        if core.storage_failed() {return Err(Failure::StorageUnavailable);}
        if stop.is_cancelled() || self.owner.is_revoked() || self.run.is_cancelled() {return Err(Failure::Unavailable);}
        let plugin=&self.owner.owner().plugin_id;let account=&self.owner.owner().account_id;
        let info=core.host().account(plugin,account).ok_or(Failure::Unavailable)?;
        if info.phase!=AccountPhase::Running || info.state!=AccountState::Connected || info.reconnecting {return Err(Failure::Unavailable);}
        let caps=core.host().plugin_state(plugin).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
        if !Arc::ptr_eq(&caps,&self.caps) || self_id(core,&self.owner)!=self.self_id {return Err(Failure::Conflict);}Ok(())
    }
    pub(super) fn current(&self,core:&Core,stop:&CancellationToken)->Result<()> {if self.scope.revoked.is_cancelled() {return Err(Failure::Conflict);}self.control(core,stop)}
    fn require(&self,method:&str,params:&Value)->Result<()> {
        let info=ch_protocol::method(method).ok_or(Failure::Internal)?;
        if info.capability.is_some_and(|key|!self.caps.has(key)) || info.missing_capabilities(params,|key|self.caps.has(key)).next().is_some() {return Err(Failure::Unsupported);}Ok(())
    }
}
#[derive(Clone,PartialEq)]
pub(super) struct Identity {parent:(i64,i64,String),topic:Option<(i64,i64)>,row:i64,birth:i64,conversation:i64,message:String,message_topic:Option<String>,sent_at:i64,direction:String,sender:Option<String>}
impl Identity {
    pub(super) fn from(target:&profile_cards::MessageTarget,db:&Db)->Result<Self> {
        let row=&target.message;
        let topic=row.topic_id.as_deref().map(|id|ch_db::get_topic(db.conn(),target.scope.chat.id,id)).transpose()?.flatten();
        if row.topic_id.is_some() && topic.as_ref().is_none_or(|row|row.is_gone) {return Err(Failure::Missing);}
        Ok(Self {parent:(target.scope.chat.id,target.scope.chat.created_at,target.scope.chat.kind.clone()),
            topic:topic.as_ref().map(|row|(row.id,row.created_at)),row:row.id,birth:row.created_at,conversation:row.conversation_id,message:row.message_id.clone(),message_topic:row.topic_id.clone(),sent_at:row.sent_at,direction:row.direction.clone(),sender:row.sender_id.clone()})
    }
}
#[derive(Clone)]
struct Sender {thread:Thread,selection:crate::replies::Selection,identity:Identity,user:String,blocked:Option<bool>}
impl Sender {
    fn check(&self,db:&Db)->Result<()> {let current=profile_cards::MessageTarget::capture_sender(db,&self.thread,&self.selection)?;
        if Identity::from(&current,db)?!=self.identity || current.message.sender_id.as_ref()!=Some(&self.user) {return Err(Failure::Conflict);}Ok(())}
}
#[derive(Clone)]
struct Paging {limit:u32,next:Option<String>,pages:u32,rows:usize,seen_ids:BTreeSet<String>,seen_cursors:BTreeSet<String>,used:bool}
#[derive(Clone)]
enum Source {Sender(Box<Sender>),Blocked {users:BTreeSet<String>,paging:Paging}}
#[derive(Clone)]
struct Proof {original:Original,source:Source,expires:Instant}
impl Proof {
    fn check(&self,db:&Db)->Result<()> {match &self.source {Source::Sender(sender)=>sender.check(db),Source::Blocked {..}=>Ok(())}}
    fn blocked(&self,user:&str)->Option<bool> {match &self.source {Source::Sender(sender) if sender.user==user=>sender.blocked,Source::Blocked {users,..} if users.contains(user)=>Some(true),_=>None}}
}
type UserKey=(String,String,String);
/// Only bounded lease-free observations survive a request. Active guards are
/// released by the actual job/callback, never by invalidation or a dropped caller.
#[derive(Default)]
pub(super) struct Registry {entries:BTreeMap<String,Proof>,scopes:BTreeMap<(String,String),Arc<Scope>>,users:BTreeSet<UserKey>,contact_entries:BTreeMap<String,contact_management::ContactProof>,own_contexts:BTreeMap<String,own_profile::Context>,own_scopes:BTreeMap<String,Arc<Scope>>,own_receipts:BTreeMap<String,own_profile::Receipt>}
impl Registry {
    pub(super) fn close(&mut self) {for scope in self.scopes.values() {scope.revoked.cancel();}self.entries.clear();self.contact_entries.clear();self.scopes.clear();self.close_own();}
    fn prune(&mut self) {let now=Instant::now();self.prune_own();self.prune_contacts(now);self.entries.retain(|_,proof|proof.expires>now&&!proof.original.owner.is_revoked()&&!proof.original.run.is_cancelled()&&!proof.original.scope.revoked.is_cancelled());self.scopes.retain(|_,scope|Arc::strong_count(scope)>1);}
    fn scope(&mut self,owner:&AccountStorageObservation)->Arc<Scope> {self.prune();self.scopes.entry((owner.owner().plugin_id.clone(),owner.owner().account_id.clone())).or_insert_with(||Arc::new(Scope {revoked:CancellationToken::new()})).clone()}
    fn issue(&mut self,proof:Proof)->Option<String> {self.prune();if self.context_count()>=CONTEXTS {return None;}let token=token()?;if self.context_token_used(&token) {return None;}self.entries.insert(token.clone(),proof);Some(token)}
    fn invalidate_account(&mut self,account:&str) {
        self.invalidate_own(account);
        self.invalidate_contacts(account);
        for ((_,id),scope) in &self.scopes {if id==account {scope.revoked.cancel();}}
        self.entries.retain(|_,proof|proof.original.owner.owner().account_id!=account);self.scopes.retain(|(_,id),_|id!=account);
    }
}
/// Called inside the original sender-profile projection, with only typed actual
/// profile facts. Unknown/self identity is read-only, without extra native RPCs.
pub(super) fn issue_sender(registry:&Arc<Mutex<Registry>>,original:Original,core:&Core,stop:&CancellationToken,db:&Db,
    sender:(&Thread,&crate::replies::Selection,&profile_cards::MessageTarget),profile:&Profile)->Option<String> {
    let (thread,selection,target)=sender;
    original.current(core,stop).ok()?;
    let can_read=original.caps.has("common_chats")||original.caps.has("stories");
    let can_write=original.caps.has("blocked")&&profile.is_blocked.is_some();
    if !valid_user(&profile.user_id) || original.self_id.as_ref().is_none_or(|id|id==&profile.user_id)
        || !can_read&&!can_write {return None;}
    let proof=Proof {original,source:Source::Sender(Box::new(Sender {thread:thread.clone(),selection:selection.clone(),identity:Identity::from(target,db).ok()?,user:profile.user_id.clone(),blocked:profile.is_blocked})),expires:Instant::now()+TTL};
    lock(registry).issue(proof)
}
struct UserGuard {registry:Arc<Mutex<Registry>>,key:UserKey}
impl Drop for UserGuard {fn drop(&mut self) {lock(&self.registry).users.remove(&self.key);}}
enum Intent {Common {account:String,token:String,limit:u32},Stories {account:String,token:String,story_id:Option<String>},List {account:String,limit:u32,cursor:Option<String>},Set {account:String,user:String,token:String,blocked:bool}}
pub(super) struct Job {intent:Intent,proof:Option<Proof>,guard:Option<Arc<UserGuard>>}
impl Job {
    pub(super) fn opens_story(&self)->bool {matches!(self.intent,Intent::Stories {story_id:Some(_),..})}
    fn account(&self)->&str {match &self.intent {Intent::Common {account,..}|Intent::Stories {account,..}|Intent::List {account,..}|Intent::Set {account,..}=>account}}
    // Actual global admission has already succeeded under Service.state. No
    // proof is consumed on global/per-user contention; no user lock is queued.
    pub(super) fn admit(mut self,service:&Service)->Result<Self> {
        let token=match &self.intent {Intent::Common {token,..}|Intent::Stories {token,..}|Intent::Set {token,..}=>Some(token),Intent::List {cursor,..}=>cursor.as_ref()};
        let Some(token)=token else {return Ok(self);};
        let mut registry=lock(&service.user_controls);registry.prune();
        let proof=registry.entries.get(token).filter(|proof|proof.original.owner.owner().account_id==self.account()).cloned().ok_or(Failure::Conflict)?;
        proof.original.current(&service.core,&service.stop)?;
        match &self.intent {
            Intent::Common {..}|Intent::Stories {..} if !matches!(proof.source,Source::Sender(_))=>return Err(Failure::Invalid),
            Intent::List {limit,..}=> {
                let Source::Blocked {paging,..}=&proof.source else {return Err(Failure::Invalid);};
                if paging.limit!=*limit || paging.used || paging.next.is_none() || paging.pages>=8 || paging.rows>=256 {return Err(Failure::Conflict);}
                let Source::Blocked {paging,..}=&mut registry.entries.get_mut(token).ok_or(Failure::Conflict)?.source else {return Err(Failure::Internal);};paging.used=true;
            },
            Intent::Set {account,user,blocked,..}=> {
                if proof.original.self_id.as_ref().is_none_or(|id|id==user) {return Err(Failure::Unsupported);}
                if proof.blocked(user).is_none_or(|old|old==*blocked) {return Err(Failure::Conflict);}
                let params=serde_json::to_value(BlockedSetParams {account_id:account.clone(),user_id:user.clone(),blocked:*blocked}).map_err(|_|Failure::Invalid)?;proof.original.require("blocked.set",&params)?;
                let key=(proof.original.owner.owner().plugin_id.clone(),account.clone(),user.clone());if registry.users.iter().any(|(_,id,_)|id==account)||!registry.users.insert(key.clone()) {return Err(Failure::Conflict);}
                self.guard=Some(Arc::new(UserGuard {registry:service.user_controls.clone(),key}));
                // The admitted worker uses original controls, not the revoked
                // issued epoch. All old reads/proofs in this account are dead.
                registry.invalidate_account(account);
            },
            _=>{},
        }
        self.proof=Some(proof);Ok(self)
    }
}
impl Service {
    pub(crate) fn admit_sign_out_sibling(&self, account: &str) {
        #[cfg(target_os = "linux")]
        if let Some(settings) = self.settings.upgrade() {
            settings.invalidate_account_sign_out_internal(
                &self.core, is_valid_id(account).then_some(account),
            );
        }
        #[cfg(not(target_os = "linux"))]
        let _ = account;
    }
    pub(super) fn user_original(&self,owner:AccountStorageObservation,run:CancellationToken,caps:Arc<Capabilities>)->Result<Original> {
        let id=self_id(&self.core,&owner);let scope=lock(&self.user_controls).scope(&owner);Ok(Original {owner,run,caps,self_id:id,scope})
    }
    pub(crate) async fn common_chats(self:&Arc<Self>,account:String,token:String,limit:u32)->Result<Value> {
        self.admit_sign_out_sibling(&account);
        if !is_valid_id(&account)||!valid_token(&token)||!(1..=32).contains(&limit) {return Err(Failure::Invalid);}
        self.admit(super::Job::UserControl(Box::new(Job {intent:Intent::Common {account,token,limit},proof:None,guard:None}))).await
    }
    pub(crate) async fn blocked_users(self:&Arc<Self>,account:String,limit:u32,cursor:Option<String>)->Result<Value> {
        self.admit_sign_out_sibling(&account);
        if !is_valid_id(&account)||!(1..=32).contains(&limit)||cursor.as_deref().is_some_and(|cursor|!valid_token(cursor)) {return Err(Failure::Invalid);}
        self.admit(super::Job::UserControl(Box::new(Job {intent:Intent::List {account,limit,cursor},proof:None,guard:None}))).await
    }
    pub(crate) async fn profile_stories(self:&Arc<Self>,account:String,token:String,story_id:Option<String>)->Result<Value> {
        self.admit_sign_out_sibling(&account);
        if !is_valid_id(&account)||!valid_token(&token)
            ||story_id.as_ref().is_some_and(|id|!id.parse::<i32>().is_ok_and(|value|value>0&&value.to_string()==*id)) {return Err(Failure::Invalid);}
        self.admit(super::Job::UserControl(Box::new(Job {intent:Intent::Stories {account,token,story_id},proof:None,guard:None}))).await
    }
    pub(crate) async fn set_user_blocked(self:&Arc<Self>,account:String,user:String,token:String,blocked:bool)->Result<Value> {
        self.admit_sign_out_sibling(&account);
        if !is_valid_id(&account)||!valid_user(&user)||!valid_token(&token) {return Err(Failure::Invalid);}
        self.admit(super::Job::UserControl(Box::new(Job {intent:Intent::Set {account,user,token,blocked},proof:None,guard:None}))).await
    }
    pub(super) async fn user_control_work(self:&Arc<Self>,job:Job,life:Arc<Life>)->Result<Value> {
        let entered=AtomicBool::new(false);
        match AssertUnwindSafe(self.user_control_execute(&job,life,&entered)).catch_unwind().await {
            Ok(result)=>result,Err(_) if entered.load(Ordering::SeqCst)=>Err(Failure::OutcomeUnknown),Err(_)=>Err(Failure::Internal),
        }
    }
    async fn user_check(self:&Arc<Self>,proof:&Proof,life:Arc<Life>,guard:Option<Arc<UserGuard>>,write:bool)->Result<()> {
        if write {proof.original.control(&self.core,&self.stop)?;}else {proof.original.current(&self.core,&self.stop)?;}
        let binding=self.core.accounts().storage_binding_for_observation(&proof.original.owner).await?;
        let expected=proof.clone();let service=self.clone();
        self.read("user_control_check",life,binding,move|db| {
            let _guard=guard;if write {expected.original.control(&service.core,&service.stop)?;}else {expected.original.current(&service.core,&service.stop)?;}
            expected.check(db)?;
            if write {expected.original.control(&service.core,&service.stop)}else {expected.original.current(&service.core,&service.stop)}
        }).await?;
        #[cfg(test)] self.at("user_control_checked");
        if write {proof.original.control(&self.core,&self.stop)}else {proof.original.current(&self.core,&self.stop)}
    }
    async fn user_call<R:DeserializeOwned>(&self,original:&Original,method:&'static str,params:Value,write:bool,entered:&AtomicBool)->Result<R> {
        if write {original.control(&self.core,&self.stop)?;}else {original.current(&self.core,&self.stop)?;}
        original.require(method,&params)?;if write {entered.store(true,Ordering::SeqCst);}
        let cancel=original.run.child_token();let request=self.core.host().call_raw(&original.owner.owner().plugin_id,method,params,Some(cancel.clone()));tokio::pin!(request);
        let raw=tokio::select! {biased;_=self.stop.cancelled()=>{cancel.cancel();request.as_mut().await},result=request.as_mut()=>result}
            .map_err(|error|if write&&!ordinary_actions::definite(&error) {Failure::OutcomeUnknown} else {Failure::from(&error)})?;
        #[cfg(test)] self.at("user_control_reply");
        let current=if write {original.control(&self.core,&self.stop)}else {original.current(&self.core,&self.stop)};current.map_err(|error|if write {Failure::OutcomeUnknown}else{error})?;
        if write&&!raw.is_object() {return Err(Failure::OutcomeUnknown);}
        serde_json::from_value(raw).map_err(|_|if write {Failure::OutcomeUnknown}else{Failure::Internal})
    }
    async fn user_control_execute(self:&Arc<Self>,job:&Job,life:Arc<Life>,entered:&AtomicBool)->Result<Value> {
        match &job.intent {
            Intent::Common {account,limit,..}=> {
                let proof=job.proof.as_ref().ok_or(Failure::Internal)?;let Source::Sender(sender)=&proof.source else {return Err(Failure::Invalid);};
                self.user_check(proof,life.clone(),None,false).await?;
                let params=serde_json::to_value(ContactsCommonChatsParams {account_id:account.clone(),user_id:sender.user.clone(),limit:Some(*limit)}).map_err(|_|Failure::Invalid)?;
                let result:ContactsCommonChatsResult=self.user_call(&proof.original,"contacts.common_chats",params,false,entered).await?;
                if result.conversations.len()>*limit as usize {return Err(Failure::Internal);}let mut ids=BTreeSet::new();let mut items=Vec::new();
                for chat in result.conversations {
                    if !valid_user(&chat.id)||!ids.insert(chat.id.clone())||!matches!(chat.kind.as_str(),"group"|"channel") {return Err(Failure::Internal);}
                    items.push(json!({"chatId":chat.id,"kind":chat.kind,"title":chat.title,"username":chat.username,"isForum":chat.is_forum}));
                }
                let answer=bounded(json!({"accountId":account,"userId":sender.user,"items":items,"coverage":"prefix","limit":limit}))?;
                self.user_check(proof,life,None,false).await?;Ok(answer)
            },
            Intent::Stories {account,story_id,..}=> {
                let proof=job.proof.as_ref().ok_or(Failure::Internal)?;
                let Source::Sender(sender)=&proof.source else {return Err(Failure::Invalid);};
                self.user_check(proof,life.clone(),None,false).await?;
                let params=serde_json::to_value(StoriesListParams {account_id:account.clone(),user_id:sender.user.clone(),story_id:story_id.clone()}).map_err(|_|Failure::Invalid)?;
                let mut result:StoriesListResult=self.user_call(&proof.original,"stories.list",params,false,entered).await?;
                if let Some(id)=story_id {
                    if result.stories.len()!=1 {return Err(Failure::Missing);}
                    let story=result.stories.remove(0);
                    if story.user_id!=sender.user||&story.id!=id||!matches!(story.media.kind.as_str(),"photo"|"video") {return Err(Failure::Conflict);}
                    let expires=story.expires_at.ok_or(Failure::Internal)?;
                    if story.posted_at.is_none_or(|posted|posted.unix_millis()>=expires.unix_millis()) {return Err(Failure::Internal);}
                    let path=story.media.path.filter(|path|!path.is_empty()&&path.len()<=4096).ok_or(Failure::Unsupported)?;
                    let original=proof.original.clone();
                    let owner=original.owner.clone();let run=original.run.clone();let scope=original.revocation();
                    let core=self.core.clone();let stop=self.stop.clone();
                    let proof=proof.clone();
                    let ttl=proof.expires;
                    let check=Arc::new(move|| {
                        if Instant::now()>=ttl || ch_protocol::common::Timestamp::now().unix_millis()>=expires.unix_millis() {return Err(Failure::Conflict);}
                        original.current(&core,&stop)
                    });
                    return self.viewer.open_scoped_preview(ScopedPreviewTarget {
                        owner,run,scope,video:story.media.kind.as_str()=="video",check,
                        db_check:Arc::new(move|db|proof.check(db)),
                    },path.into(),life).await;
                }
                if result.stories.len()>128 {return Err(Failure::Internal);}
                let mut ids=BTreeSet::new();
                let mut items=Vec::new();
                let now=ch_protocol::common::Timestamp::now().unix_millis();
                for story in result.stories {
                    if story.user_id!=sender.user||!valid_user(&story.id)||!ids.insert(story.id.clone())
                        ||!matches!(story.media.kind.as_str(),"photo"|"video") {return Err(Failure::Internal);}
                    let posted=story.posted_at.ok_or(Failure::Internal)?.unix_millis();
                    let expires=story.expires_at.ok_or(Failure::Internal)?.unix_millis();
                    if expires<=posted {return Err(Failure::Internal);}
                    if expires>now {
                        items.push(json!({"storyId":story.id,"kind":story.media.kind.as_str(),"caption":story.caption,"postedAt":posted,"expiresAt":expires}));
                    }
                }
                let answer=bounded(json!({"accountId":account,"userId":sender.user,"items":items}))?;
                self.user_check(proof,life,None,false).await?;
                Ok(answer)
            },
            Intent::Set {account,user,blocked,..}=> {
                let proof=job.proof.as_ref().ok_or(Failure::Internal)?;self.user_check(proof,life.clone(),job.guard.clone(),true).await?;
                let params=serde_json::to_value(BlockedSetParams {account_id:account.clone(),user_id:user.clone(),blocked:*blocked}).map_err(|_|Failure::Invalid)?;
                let _:Empty=self.user_call(&proof.original,"blocked.set",params,true,entered).await?;
                self.user_check(proof,life,job.guard.clone(),true).await.map_err(|_|Failure::OutcomeUnknown)?;Ok(Value::Null)
            },
            Intent::List {account,limit,..}=>self.blocked_page(job,account,*limit,life,entered).await,
        }
    }
    async fn blocked_page(self:&Arc<Self>,job:&Job,account:&str,limit:u32,life:Arc<Life>,entered:&AtomicBool)->Result<Value> {
        let (original,previous)=if let Some(proof)=&job.proof {
            self.user_check(proof,life.clone(),None,false).await?;let Source::Blocked {paging,..}=&proof.source else {return Err(Failure::Invalid);};(proof.original.clone(),paging.clone())
        } else {
            let owner=self.core.accounts().storage_observation_for(account).await?;let plugin=&owner.owner().plugin_id;
            let caps=self.core.host().plugin_state(plugin).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
            let run=self.core.host().running_account_token(plugin,account).ok_or(Failure::Unavailable)?;let original=self.user_original(owner,run,caps)?;
            let proof=Proof {original:original.clone(),source:Source::Blocked {users:BTreeSet::new(),paging:Paging {limit,next:None,pages:0,rows:0,seen_ids:BTreeSet::new(),seen_cursors:BTreeSet::new(),used:false}},expires:Instant::now()+TTL};
            self.user_check(&proof,life.clone(),None,false).await?;
            let Source::Blocked {paging,..}=proof.source else {return Err(Failure::Internal);};(original,paging)
        };
        let params=serde_json::to_value(BlockedListParams {account_id:account.into(),limit:Some(limit),cursor:previous.next.clone()}).map_err(|_|Failure::Invalid)?;
        let result:BlockedListResult=self.user_call(&original,"blocked.list",params,false,entered).await?;
        if result.contacts.len()>limit as usize || result.next_cursor.as_deref().is_some_and(|value|!valid_token(value)) {return Err(Failure::Internal);}
        let mut ids=BTreeSet::new();let mut seen=previous.seen_ids.clone();let mut cursors=previous.seen_cursors.clone();let count=result.contacts.len();let mut items=Vec::new();
        for user in result.contacts {
            if !valid_user(&user.id)||original.self_id.as_ref()==Some(&user.id)||!ids.insert(user.id.clone())||!seen.insert(user.id.clone()) {return Err(Failure::Internal);}
            items.push(json!({"userId":user.id,"displayName":user.display_name,"firstName":user.first_name,"lastName":user.last_name,"username":user.username,"isDeleted":user.is_deleted,"isBot":user.is_bot}));
        }
        if let Some(next)=&result.next_cursor && (Some(next)==previous.next.as_ref() || !cursors.insert(next.clone())) {return Err(Failure::Internal);}
        if previous.pages>=8 || previous.rows+count>256 {return Err(Failure::Conflict);}
        let next_native=result.next_cursor.clone();let can_write=original.self_id.is_some();let known=original.clone();
        let proof=Proof {original:original.clone(),source:Source::Blocked {users:ids,paging:Paging {limit,next:next_native.clone(),pages:previous.pages+1,rows:previous.rows+count,seen_ids:seen,seen_cursors:cursors,used:false}},expires:Instant::now()+TTL};
        let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await?;let service=self.clone();let registry=self.user_controls.clone();let account=account.to_owned();
        let answer=self.read("user_control_projection",life,binding,move|_db| {
            known.current(&service.core,&service.stop)?;
            // Build before issuance so oversized output cannot consume capacity.
            bounded(json!({"accountId":account,"items":items,"nextCursor":next_native,"userContext":null}))?;
            let context=if can_write||next_native.is_some() {lock(&registry).issue(proof)} else {None};
            if next_native.is_some()&&context.is_none() {return Err(Failure::Conflict);}
            let answer=bounded(json!({"accountId":account,"items":items,"nextCursor":if next_native.is_some() {context.clone()}else{None},"userContext":if can_write {context}else{None}}))?;
            known.current(&service.core,&service.stop)?;Ok(answer)
        }).await?;original.current(&self.core,&self.stop)?;Ok(answer)
    }
}

#[cfg(test)]
#[path="contacts_controls_tests.rs"]
mod tests;

#[path="contact_management.rs"]
pub(in crate::pinned) mod contact_management;

#[path="bot_reads.rs"]
pub(in crate::pinned) mod bot_reads;

#[path="own_profile.rs"]
pub(in crate::pinned) mod own_profile;

impl Service {
    /// Existing account-wide user/contact mutation lane, retained by the actual
    /// leave worker rather than a UI waiter. This grants no native authority.
    pub(crate) fn retain_chat_leave_account(self:&Arc<Self>,account:&str)->Result<Arc<dyn Send+Sync>> {
        self.retain_settings_account(account,"chat-leave")
    }
    pub(crate) fn retain_pinned_order_account(self:&Arc<Self>,account:&str)->Result<Arc<dyn Send+Sync>> {
        self.retain_settings_account(account,"pinned-order")
    }
    pub(crate) fn retain_folder_rules_account(self:&Arc<Self>,account:&str)->Result<Arc<dyn Send+Sync>> {
        self.retain_settings_account(account,"folder-rules")
    }
    pub(crate) fn retain_account_sign_out_account(self:&Arc<Self>,account:&str)->Result<Arc<dyn Send+Sync>> {
        self.retain_settings_account(account,"account-sign-out")
    }
    fn retain_settings_account(self:&Arc<Self>,account:&str,purpose:&str)->Result<Arc<dyn Send+Sync>> {
        #[cfg(target_os="linux")]
        if purpose!="account-sign-out" && let Some(settings)=self.settings.upgrade() {
            settings.invalidate_account_sign_out_internal(&self.core,Some(account));
        }
        let mut registry=lock(&self.user_controls);
        registry.prune();
        if self.stop.is_cancelled()||registry.users.iter().any(|(_,id,_)|id==account) {return Err(Failure::Conflict);}
        let key=(String::new(),account.to_owned(),purpose.to_owned());
        registry.users.insert(key.clone());
        registry.invalidate_account(account);
        Ok(Arc::new(UserGuard {registry:self.user_controls.clone(),key}))
    }
}
