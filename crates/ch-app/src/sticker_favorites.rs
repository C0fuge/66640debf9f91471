//! Purpose-issued sticker metadata and explicit desired favorite state, without IO.
use super::*;
use ch_core::host::AccountPhase;
use ch_protocol::{Empty,dto::{Sticker,StickerFormat},events::AccountState,methods::{StickersFavoritesParams,StickersRecentParams,StickersResult,StickersSetFavoriteParams}};
use serde::{Deserialize,Serialize};
use std::{collections::BTreeMap,sync::atomic::{AtomicBool,Ordering},time::{Duration,Instant}};
const CONTEXTS:usize=128;
const TTL:Duration=Duration::from_secs(300);
const BUDGET:usize=128*1024;
const NATIVE_BYTES:usize=192*1024;
const NATIVE_ROWS:usize=4096;
const PREFIX:usize=200;
const DEADLINE:Duration=Duration::from_secs(60);
#[derive(Clone,Copy,Deserialize,Serialize,PartialEq,Eq)]
#[serde(rename_all="camelCase")]
pub(crate) enum Source {Recent,Favorites}
impl Source {fn method(self)->&'static str {match self {Self::Recent=>"stickers.recent",Self::Favorites=>"stickers.favorites"}}}
fn lock<T>(value:&Mutex<T>)->std::sync::MutexGuard<'_,T> {value.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
pub(super) fn token()->Option<String> {let mut bytes=[0u8;16];getrandom::fill(&mut bytes).ok()?;Some(bytes.iter().map(|byte|format!("{byte:02x}")).collect())}
fn valid_context(value:&str)->bool {!value.is_empty()&&value.len()<=4096}
fn bounded(value:Value)->Result<Value> {if serde_json::to_vec(&value).map_err(|_|Failure::Internal)?.len()>BUDGET {return Err(Failure::Unsupported);}Ok(value)}
fn me(service:&Service,plugin:&str,account:&str)->Option<String> {service.core.host().account(plugin,account)?.me.map(|me|me.id).filter(|id|is_valid_id(id))}
#[derive(Clone)]
pub(super) struct Flight {pub(super) plugin:String,pub(super) account:String,pub(super) run:CancellationToken,pub(super) caps:Arc<Capabilities>,pub(super) me:Option<String>}
impl Flight {
    pub(super) fn capture(service:&Service,account:&str)->Result<Self> {
        let mut accounts=service.core.host().accounts().into_iter().filter(|row|row.account_id==account);
        let info=accounts.next().ok_or(Failure::Unavailable)?;if accounts.next().is_some() {return Err(Failure::Conflict);}
        let caps=service.core.host().plugin_state(&info.plugin_id).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
        let run=service.core.host().running_account_token(&info.plugin_id,account).ok_or(Failure::Unavailable)?;
        let flight=Self {me:info.me.map(|me|me.id).filter(|id|is_valid_id(id)),plugin:info.plugin_id,account:account.into(),run,caps};flight.control(service)?;Ok(flight)
    }
    pub(super) fn control(&self,service:&Service)->Result<()> {
        if service.core.storage_failed() {return Err(Failure::StorageUnavailable);}
        if service.stop.is_cancelled()||self.run.is_cancelled() {return Err(Failure::Unavailable);}
        let info=service.core.host().account(&self.plugin,&self.account).ok_or(Failure::Unavailable)?;
        if info.phase!=AccountPhase::Running||info.state!=AccountState::Connected||info.reconnecting {return Err(Failure::Unavailable);}
        let caps=service.core.host().plugin_state(&self.plugin).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
        if !Arc::ptr_eq(&self.caps,&caps)||me(service,&self.plugin,&self.account)!=self.me {return Err(Failure::Conflict);}Ok(())
    }
    pub(super) fn require(&self,method:&str,params:&Value)->Result<()> {
        let info=ch_protocol::method(method).ok_or(Failure::Internal)?;
        if info.capability.is_some_and(|key|!self.caps.has(key))||info.missing_capabilities(params,|key|self.caps.has(key)).next().is_some() {return Err(Failure::Unsupported);}Ok(())
    }
}
pub(super) struct Scope {pub(super) revoke:CancellationToken}
#[derive(Clone)]
pub(super) struct Original {pub(super) owner:AccountStorageObservation,pub(super) flight:Flight,pub(super) scope:Arc<Scope>}
impl Original {
    pub(super) fn control(&self,service:&Service)->Result<()> {if self.owner.is_revoked() {return Err(Failure::Unavailable);}self.flight.control(service)}
    pub(super) fn current(&self,service:&Service)->Result<()> {if self.scope.revoke.is_cancelled() {return Err(Failure::Conflict);}self.control(service)}
}
#[derive(Clone,PartialEq,Serialize)]
#[serde(rename_all="camelCase")]
pub(super) struct Preview {sticker_id:String,emoji:Option<String>,format:StickerFormat,width:Option<u64>,height:Option<u64>}
pub(super) fn preview(sticker:Sticker)->Result<Preview> {
    if !is_valid_id(&sticker.id)||sticker.pack_id.as_deref().is_some_and(|id|!is_valid_id(id))
        ||!matches!(&sticker.format,StickerFormat::Static|StickerFormat::Animated|StickerFormat::Video)
        ||sticker.emoji.as_ref().is_some_and(|value|value.len()>4096)
        ||sticker.width.is_some_and(|value|value>JS_MAX)||sticker.height.is_some_and(|value|value>JS_MAX) {return Err(Failure::Unsupported);}
    Ok(Preview {sticker_id:sticker.id,emoji:sticker.emoji,format:sticker.format,width:sticker.width,height:sticker.height})
}
#[derive(Clone)]
pub(super) enum Origin {Recent,Favorites,Pack {id:String}}
impl Origin {fn desired(&self)->Option<bool>{match self {Self::Recent=>Some(true),Self::Favorites=>Some(false),Self::Pack {..}=>None}}}
impl From<Source> for Origin {fn from(value:Source)->Self {match value {Source::Recent=>Self::Recent,Source::Favorites=>Self::Favorites}}}
#[derive(Clone)]
pub(super) struct Proof {pub(super) original:Original,pub(super) source:Origin,pub(super) issued:BTreeMap<String,Preview>,pub(super) expires:Instant}
impl Proof {pub(super) fn valid_origin(&self)->bool {match &self.source {Origin::Recent|Origin::Favorites=>true,Origin::Pack {id}=>is_valid_id(id)}}}
#[derive(Default)]
pub(super) struct Controls {entries:BTreeMap<String,Proof>,preview_entries:BTreeMap<String,Proof>,clip_entries:BTreeMap<String,Proof>,scopes:BTreeMap<String,Arc<Scope>>,writing:BTreeSet<String>}
impl Controls {
    pub(super) fn writing(&self,account:&str)->bool {self.writing.contains(account)}
    pub(super) fn close(&mut self) {for scope in self.scopes.values() {scope.revoke.cancel();}self.entries.clear();self.preview_entries.clear();self.clip_entries.clear();self.scopes.clear();}
    fn prune(&mut self) {let now=Instant::now();self.entries.retain(|_,proof|proof.expires>now&&!proof.original.owner.is_revoked()&&!proof.original.flight.run.is_cancelled()&&!proof.original.scope.revoke.is_cancelled());self.preview_entries.retain(|_,proof|proof.expires>now&&!proof.original.owner.is_revoked()&&!proof.original.flight.run.is_cancelled()&&!proof.original.scope.revoke.is_cancelled());self.clip_entries.retain(|_,proof|proof.expires>now&&!proof.original.owner.is_revoked()&&!proof.original.flight.run.is_cancelled()&&!proof.original.scope.revoke.is_cancelled());self.scopes.retain(|_,scope|Arc::strong_count(scope)>1);}
    pub(super) fn scope(&mut self,account:&str)->Arc<Scope> {self.prune();self.scopes.entry(account.into()).or_insert_with(||Arc::new(Scope {revoke:CancellationToken::new()})).clone()}
    pub(super) fn read_scope(&mut self,account:&str)->Result<Arc<Scope>> {if self.writing.contains(account){return Err(Failure::Conflict);}Ok(self.scope(account))}
    fn revoke(&mut self,account:&str) {if let Some(scope)=self.scopes.remove(account) {scope.revoke.cancel();}self.entries.retain(|_,proof|proof.original.flight.account!=account);self.preview_entries.retain(|_,proof|proof.original.flight.account!=account);self.clip_entries.retain(|_,proof|proof.original.flight.account!=account);}
    pub(super) fn issue_preview(&mut self,proof:Proof)->Option<String> {
        self.prune();if self.preview_entries.len()>=CONTEXTS||self.writing.contains(&proof.original.flight.account) {return None;}
        let token=token()?;if self.preview_entries.contains_key(&token)||self.entries.contains_key(&token)||self.clip_entries.contains_key(&token) {return None;}
        self.preview_entries.insert(token.clone(),proof);Some(token)
    }
    pub(super) fn issue_clip(&mut self,mut proof:Proof)->Option<String> {
        self.prune();proof.issued.retain(|_,row|row.format==StickerFormat::Video);
        if proof.issued.is_empty()||proof.original.flight.me.is_none()||!proof.original.flight.caps.has("stickers")||!proof.original.flight.caps.has("stickers.play")||self.clip_entries.len()>=CONTEXTS||self.writing.contains(&proof.original.flight.account) {return None;}
        let token=token()?;if self.entries.contains_key(&token)||self.preview_entries.contains_key(&token)||self.clip_entries.contains_key(&token) {return None;}
        self.clip_entries.insert(token.clone(),proof);Some(token)
    }
    fn issue(&mut self,proof:Proof)->Option<String> {self.prune();if self.entries.len()>=CONTEXTS||self.writing.contains(&proof.original.flight.account) {return None;}let token=token()?;if self.entries.contains_key(&token)||self.preview_entries.contains_key(&token)||self.clip_entries.contains_key(&token) {return None;}self.entries.insert(token.clone(),proof);Some(token)}
}
struct WriteGuard {controls:Arc<Mutex<Controls>>,account:String}
impl Drop for WriteGuard {fn drop(&mut self) {lock(&self.controls).writing.remove(&self.account);}}
enum Intent {List {flight:Flight,source:Source,scope:Option<Arc<Scope>>,send_target:Option<Box<StickerSendTarget>>,reply_owner:Option<Box<AccountStorageObservation>>},Set {account:String,sticker:String,context:String,favorite:bool},SetPack {account:String,pack:String,context:String,installed:bool}}
pub(super) struct Job {intent:Intent,proof:Option<Proof>,guard:Option<Arc<WriteGuard>>,deadline:tokio::time::Instant}
impl Job {
    pub(super) fn admit(mut self,service:&Service)->Result<Self> {
        let mut controls=lock(&service.sticker_favorites);controls.prune();
        match &mut self.intent {
            Intent::List {flight,scope,..}=>{flight.control(service)?;if controls.writing.contains(&flight.account) {return Err(Failure::Conflict);}*scope=Some(controls.scope(&flight.account));},
            Intent::Set {account,sticker,context,favorite}=>{
                // Global admission already happened; account contention also
                // precedes proof consumption/invalidation. No waiting queue.
                if controls.writing.contains(account)||lock(&service.sticker_sends).writing(account) {return Err(Failure::Conflict);}
                let proof=controls.entries.get(context).filter(|proof|proof.original.flight.account==*account).cloned().ok_or(Failure::Conflict)?;proof.original.current(service)?;
                if proof.original.flight.me.is_none() {return Err(Failure::Unsupported);}
                if proof.source.desired()!=Some(*favorite)||!proof.issued.contains_key(sticker) {return Err(Failure::Invalid);}
                proof.original.flight.require("stickers.set_favorite",&json!({"account_id":account,"sticker_id":sticker,"favorite":favorite}))?;
                controls.writing.insert(account.clone());self.guard=Some(Arc::new(WriteGuard {controls:service.sticker_favorites.clone(),account:account.clone()}));
                controls.revoke(account);self.proof=Some(proof);
            },
            Intent::SetPack {account,pack,context,installed}=>{
                if controls.writing.contains(account)||lock(&service.sticker_sends).writing(account){return Err(Failure::Conflict);}
                let proof=lock(&service.sticker_packs).management(account,pack,context)?;proof.original.current(service)?;
                if proof.original.flight.me.is_none(){return Err(Failure::Unsupported);}
                proof.original.flight.require("stickers.install",&json!({"account_id":account,"pack_id":pack,"installed":installed}))?;
                // All fallible checks precede the one-use reservation and revocation.
                controls.writing.insert(account.clone());self.guard=Some(Arc::new(WriteGuard {controls:service.sticker_favorites.clone(),account:account.clone()}));
                lock(&service.sticker_packs).consume_management(context);controls.revoke(account);self.proof=Some(proof);
            },
        }Ok(self)
    }
    fn live(&self,service:&Service,original:&Original,write:bool)->Result<()> {
        if write {original.control(service)?;}else{original.current(service)?;}
        if tokio::time::Instant::now()>=self.deadline||matches!(&self.intent,Intent::SetPack {..})&&self.proof.as_ref().is_some_and(|proof|proof.expires<=Instant::now()) {return Err(Failure::Unavailable);}Ok(())
    }
}
impl Service {
    pub(crate) async fn list_sticker_choices_target(self:&Arc<Self>,account:String,source:Source,send_target:Option<StickerSendTarget>)->Result<Value> {
        if !is_valid_id(&account) {return Err(Failure::Invalid);}
        // A later storage observation may only bind this already captured run,
        // never heal a same-ID reconnect/recreated account during the first await.
        if send_target.as_ref().is_some_and(|target|target.thread.account_id!=account||!is_valid_id(&target.thread.chat_id)||target.thread.topic_id.as_deref().is_some_and(|id|!is_valid_id(id))) {return Err(Failure::Invalid);}
        let reply_owner=send_target.as_ref().and_then(|t|t.reply_to.as_ref()).map(|selection|self.replies.replies.resolve(&account,selection)).transpose()?;
        let flight=Flight::capture(self,&account)?;
        self.admit(super::Job::StickerFavorite(Box::new(Job {intent:Intent::List {flight,source,scope:None,send_target:send_target.map(Box::new),reply_owner:reply_owner.map(Box::new)},proof:None,guard:None,deadline:tokio::time::Instant::now()+DEADLINE}))).await
    }
    pub(crate) async fn set_sticker_favorite(self:&Arc<Self>,account:String,sticker:String,context:String,favorite:bool)->Result<Value> {
        if !is_valid_id(&account)||!is_valid_id(&sticker)||!valid_context(&context) {return Err(Failure::Invalid);}
        self.admit(super::Job::StickerFavorite(Box::new(Job {intent:Intent::Set {account,sticker,context,favorite},proof:None,guard:None,deadline:tokio::time::Instant::now()+DEADLINE}))).await
    }
    pub(crate) async fn set_sticker_pack_installed(self:&Arc<Self>,account:String,pack:String,context:String,installed:bool)->Result<Value>{
        if !is_valid_id(&account)||!is_valid_id(&pack)||!valid_context(&context){return Err(Failure::Invalid);}
        self.admit(super::Job::StickerFavorite(Box::new(Job {intent:Intent::SetPack {account,pack,context,installed},proof:None,guard:None,deadline:tokio::time::Instant::now()+DEADLINE}))).await
    }
    async fn sticker_check(self:&Arc<Self>,job:&Job,original:&Original,life:Arc<Life>,write:bool)->Result<()> {
        job.live(self,original,write)?;
        let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await?;job.live(self,original,write)?;
        let expected=original.clone();let service=self.clone();let deadline=job.deadline;let guard=job.guard.clone();let expires=if matches!(&job.intent,Intent::SetPack {..}){job.proof.as_ref().map(|proof|proof.expires)}else{None};
        self.read("sticker_favorite_check",life,binding,move|_| {
            let _guard=guard;if write {expected.control(&service)?;}else{expected.current(&service)?;}
            if tokio::time::Instant::now()>=deadline||expires.is_some_and(|expires|expires<=Instant::now()) {return Err(Failure::Unavailable);}Ok(())
        }).await?;
        #[cfg(test)] self.at("sticker_favorite_checked");
        job.live(self,original,write)
    }
    async fn sticker_call(&self,job:&Job,original:&Original,method:&'static str,params:Value,write:bool,entered:&AtomicBool)->Result<Value> {
        job.live(self,original,write)?;original.flight.require(method,&params)?;
        if write {entered.store(true,Ordering::SeqCst);}
        let cancel=original.flight.run.child_token();let call=self.core.host().call_raw(&original.flight.plugin,method,params,Some(cancel.clone()));tokio::pin!(call);
        let settled=tokio::select! {biased;_=self.stop.cancelled()=>{cancel.cancel();call.as_mut().await},_=tokio::time::sleep_until(job.deadline)=>{cancel.cancel();call.as_mut().await},result=call.as_mut()=>result};
        #[cfg(test)] self.at("sticker_favorite_reply");
        job.live(self,original,write).map_err(|error|if write {Failure::OutcomeUnknown}else{error})?;
        let value=settled.map_err(|error|if write&&!ordinary_actions::definite(&error) {Failure::OutcomeUnknown}else{Failure::from(&error)})?;
        if write&&!value.is_object() {return Err(Failure::OutcomeUnknown);}Ok(value)
    }
    pub(super) async fn sticker_favorite_work(self:&Arc<Self>,job:Job,life:Arc<Life>)->Result<Value> {
        let _actual_life=life.clone();let entered=AtomicBool::new(false);
        match AssertUnwindSafe(self.sticker_execute(&job,life,&entered)).catch_unwind().await {Ok(value)=>value,Err(_) if entered.load(Ordering::SeqCst)=>Err(Failure::OutcomeUnknown),Err(_)=>Err(Failure::Internal)}
    }
    async fn sticker_execute(self:&Arc<Self>,job:&Job,life:Arc<Life>,entered:&AtomicBool)->Result<Value> {
        match &job.intent {
            Intent::Set {account,sticker,favorite,..}=>{
                let proof=job.proof.as_ref().ok_or(Failure::Internal)?;self.sticker_check(job,&proof.original,life.clone(),true).await?;
                if proof.expires<=Instant::now() {return Err(Failure::Conflict);}
                let params=serde_json::to_value(StickersSetFavoriteParams {account_id:account.clone(),sticker_id:sticker.clone(),favorite:*favorite}).map_err(|_|Failure::Invalid)?;
                let value=self.sticker_call(job,&proof.original,"stickers.set_favorite",params,true,entered).await?;
                let _:Empty=serde_json::from_value(value).map_err(|_|Failure::OutcomeUnknown)?;
                self.sticker_check(job,&proof.original,life, true).await.map_err(|_|Failure::OutcomeUnknown)?;Ok(Value::Null)
            },
            Intent::SetPack {account,pack,installed,..}=>{
                let proof=job.proof.as_ref().ok_or(Failure::Internal)?;self.sticker_check(job,&proof.original,life.clone(),true).await?;
                let params=json!({"account_id":account,"pack_id":pack,"installed":installed});
                let value=self.sticker_call(job,&proof.original,"stickers.install",params,true,entered).await?;
                let _:Empty=serde_json::from_value(value).map_err(|_|Failure::OutcomeUnknown)?;
                self.sticker_check(job,&proof.original,life,true).await.map_err(|_|Failure::OutcomeUnknown)?;Ok(Value::Null)
            },
            Intent::List {flight,source,scope,send_target,reply_owner}=>{
                flight.control(self)?;let scope=scope.as_ref().ok_or(Failure::Internal)?.clone();if scope.revoke.is_cancelled() {return Err(Failure::Conflict);}
                let owner=self.core.accounts().storage_observation_for(&flight.account).await?;flight.control(self)?;
                if owner.owner().plugin_id!=flight.plugin||owner.owner().account_id!=flight.account {return Err(Failure::Conflict);}
                let original=Original {owner,flight:flight.clone(),scope};self.sticker_check(job,&original,life.clone(),false).await?;
                let send_rows=if let Some(target)=send_target {Some(self.capture_sticker_send_target(&original,target.as_ref().clone(),reply_owner.as_ref().map(|owner|owner.as_ref().clone()),life.clone()).await?)}else{None};
                let params=if *source==Source::Recent {serde_json::to_value(StickersRecentParams {account_id:flight.account.clone(),limit:Some(200)})}else{serde_json::to_value(StickersFavoritesParams {account_id:flight.account.clone()})}.map_err(|_|Failure::Invalid)?;
                let raw=self.sticker_call(job,&original,source.method(),params,false,entered).await?;
                if raw.get("stickers").and_then(Value::as_array).is_some_and(|rows|rows.len()>NATIVE_ROWS)||serde_json::to_vec(&raw).map_err(|_|Failure::Internal)?.len()>NATIVE_BYTES {return Err(Failure::Unsupported);}
                let result:StickersResult=serde_json::from_value(raw).map_err(|_|Failure::Internal)?;
                let mut seen=BTreeSet::new();let mut issued=BTreeMap::new();let mut items=Vec::new();let mut associations=BTreeMap::new();
                for (index,row) in result.stickers.into_iter().enumerate() {let association=row.pack_id.clone();let row=preview(row)?;if !seen.insert(row.sticker_id.clone()) {return Err(Failure::Internal);}
                    if index<PREFIX {associations.insert(row.sticker_id.clone(),association);issued.insert(row.sticker_id.clone(),row.clone());items.push(row);}}
                bounded(json!({"accountId":flight.account,"source":source,"items":items,"coverage":"prefix","actionContext":"0".repeat(32),"previewContext":"0".repeat(32),"sendContext":"0".repeat(98),"choicePackContext":"0".repeat(32),"clipContext":"0".repeat(32)}))?;
                let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await?;job.live(self,&original,false)?;
                let known=original.clone();let controls=self.sticker_favorites.clone();let service=self.clone();let account=flight.account.clone();let source=*source;let deadline=job.deadline;let send_target=send_target.clone();
                let value=self.read("sticker_favorite_projection",life,binding,move|db| {
                    known.current(&service)?;if tokio::time::Instant::now()>=deadline {return Err(Failure::Unavailable);}
                    let proof=Proof {original:known.clone(),source:source.into(),issued,expires:Instant::now()+TTL};
                    let choice_context=if known.flight.me.is_some()&&known.flight.caps.has("stickers")&&!proof.issued.is_empty(){lock(&service.sticker_packs).issue_choice(known.clone(),associations,proof.expires)}else{None};
                    let context=if known.flight.me.is_some()&&known.flight.caps.has("stickers.favorites")&&!proof.issued.is_empty() {lock(&controls).issue(proof.clone())}else{None};
                    let preview_context=if known.flight.me.is_some()&&known.flight.caps.has("stickers")&&!proof.issued.is_empty() {lock(&controls).issue_preview(proof.clone())}else{None};
                    let clip_context=lock(&controls).issue_clip(proof.clone());
                    let send_context=if self::send_eligible(&known,&proof)&&service.sticker_ready {
                        match (send_target,send_rows) {
                            (Some(target),Some(rows))=>{
                                let reply=target.reply_to.as_ref().map(|r|r.row_key.parse::<i64>().map(|row|(r.message_id.as_str(),row)).map_err(|_|Failure::Invalid)).transpose()?;
                                let now=ch_core::sticker_sends::Target::capture(db.conn(),&known.owner,&target.thread.chat_id,target.thread.topic_id.as_deref(),reply).map_err(|_|Failure::Conflict)?;
                                if now!=rows{return Err(Failure::Conflict);}
                                lock(&service.sticker_sends).issue(proof,*target,rows)
                            },_=>None,
                        }
                    }else{None};
                    let value=bounded(json!({"accountId":account,"source":source,"items":items,"coverage":"prefix","actionContext":context,"previewContext":preview_context,"sendContext":send_context,"choicePackContext":choice_context,"clipContext":clip_context}))?;known.current(&service)?;Ok(value)
                }).await?;
                #[cfg(test)] self.at("sticker_favorite_projected");
                job.live(self,&original,false)?;Ok(value)
            },
        }
    }
}
#[cfg(test)]
#[path="sticker_favorites_tests.rs"]
mod tests;

#[path="sticker_thumbnail.rs"]
mod thumbnail;
pub(super) use thumbnail::ThumbnailJob;

fn send_eligible(original:&Original,proof:&Proof)->bool {original.flight.me.is_some()&&original.flight.caps.has("stickers.send")&&!proof.issued.is_empty()}

#[path="sticker_clip.rs"]
mod clip;
pub(super) use clip::ClipJob;
