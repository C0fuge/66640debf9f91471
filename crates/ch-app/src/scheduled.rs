//! Chat-wide original queue observations, never ordinary History or outbox rows.
use super::*;
use ch_core::host::{AccountPhase, PluginSnapshot, PluginState};
use ch_protocol::{Flag, Timestamp,dto::{Contact,Delivery,Direction,MediaKind,Message},events::AccountState,
    methods::{ScheduledListResult,ScheduledEditResult}};
use serde::{Deserialize,Serialize};
use std::{collections::BTreeMap,sync::atomic::{AtomicBool,Ordering},time::{Duration,Instant}};

const CONTEXTS:usize=128;
const ROWS:usize=128;
const BUDGET:usize=128*1024;
const NATIVE_BUDGET:usize=1024*1024;
const TTL:Duration=Duration::from_secs(300);
const DEADLINE:Duration=Duration::from_secs(60);
const WHEN_ONLINE_MS:i64=2_147_483_646_000;
fn lock<T>(value:&Mutex<T>)->std::sync::MutexGuard<'_,T> {value.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
fn bounded(value:Value)->Result<Value> {
    if serde_json::to_vec(&value).map_err(|_|Failure::Internal)?.len()>BUDGET {Err(Failure::Unsupported)}else{Ok(value)}
}
fn valid_thread(thread:&Thread)->bool {
    is_valid_id(&thread.account_id)&&is_valid_id(&thread.chat_id)&&thread.topic_id.as_deref().is_none_or(is_valid_id)
}
fn scheduled_id(id:&str)->bool {id.parse::<i32>().is_ok_and(|value|value>0&&value.to_string()==id)}
fn valid_text(text:&str)->bool {!text.trim().is_empty()&&text.encode_utf16().count()<=4096}
fn concrete_time(time:Timestamp)->bool {
    let ms=time.unix_millis();let seconds=ms/1000;
    ms>0&&ms%1000==0&&seconds<=i64::from(i32::MAX)
}
fn planned_time(time:Timestamp)->bool {concrete_time(time)&&time.unix_millis()!=WHEN_ONLINE_MS}
fn future(time:Timestamp)->bool {planned_time(time)
    &&time.unix_millis()>=Timestamp::now().unix_millis()+60_000}
fn parse_time(value:&str)->Result<Timestamp> {
    let ms=value.parse::<i64>().map_err(|_|Failure::Invalid)?;
    let time=Timestamp::from_unix_millis(ms).ok_or(Failure::Invalid)?;
    if ms.to_string()!=value||!future(time) {return Err(Failure::Invalid);}Ok(time)
}

#[derive(Clone,Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub(crate) struct Selection {scheduled_id:String,action_context:String}
#[derive(Serialize)]
#[serde(rename_all="camelCase")]
struct Row {
    scheduled_id:String,scheduled_at:Option<String>,text:Option<String>,media_kind:Option<String>,
    unsupported_reason:Option<&'static str>,can_manage:bool,can_edit:bool,
}
fn owned_ordinary(row:&Message,me:Option<&Contact>)->bool {
    row.is_scheduled==Some(true)&&row.direction==Direction::Out
        && me.is_some_and(|me|is_valid_id(&me.id)&&row.sender_id.as_ref().is_none_or(|sender|sender==&me.id))
        && row.forward_from.is_none()&&row.action.is_none()
        && row.poll.is_none()&&row.location.is_none()&&row.contact_card.is_none()&&row.dice.is_none()
        && row.buttons.as_ref().is_none_or(Vec::is_empty)
        && row.via_bot_id.is_none()&&row.effect_id.is_none()&&row.ttl_seconds.is_none()
}
fn telegram_user_id(id: &str) -> bool {
    id.parse::<i64>().is_ok_and(|value| value > 0 && value.to_string() == id)
}
fn when_online(row: &Message, flight: &Flight, target: &Target) -> bool {
    row.sent_at.unix_millis() == WHEN_ONLINE_MS && flight.exact_member_api.is_some()
        && target.chat.kind == "dm" && target.topic.is_none() && row.topic_id.is_none()
        && row.chat_id == target.chat.chat_id && telegram_user_id(&row.chat_id)
        && flight.me.as_ref().is_some_and(|me| telegram_user_id(&me.id) && me.id != row.chat_id)
}
fn ordinary_attachment(row: &Message) -> bool {
    row.media.as_ref().is_some_and(|media| {
        matches!(media.kind, MediaKind::Photo | MediaKind::Document)
            && media.sticker.is_none() && media.waveform.is_none()
            && media.path.is_none() && media.thumb_path.is_none()
    })
}
fn row_actions(row:&Message,flight:&Flight,target:&Target)->(bool,bool) {
    if !owned_ordinary(row,flight.me.as_ref()) {return (false,false);}
    // The frozen Message DTO omits Telegram business/repeat/etc. facts. Only
    // Native can attest to those checks for the original queued message.
    let telegram=row.ext.as_ref().and_then(|ext|ext.get("telegram"));
    let marker=telegram.and_then(|ext|ext.get("scheduled_editable"));
    let can_manage=telegram.and_then(|ext|ext.get("scheduled_manageable"))==Some(&Value::Bool(true));
    let exact = can_manage && marker == Some(&Value::Bool(false))
        && !matches!(row.delivery, Some(Delivery::Sending | Delivery::Failed));
    if when_online(row,flight,target) {
        let ordinary_payload = if row.media.is_none() {
            row.text.as_ref().is_some_and(|text| !text.is_empty())
        } else {
            ordinary_attachment(row)
        };
        return (exact && row.grouped_id.is_none() && ordinary_payload, false);
    }
    if !future(row.sent_at) {return (false,false);}
    if let Some(group) = &row.grouped_id {
        let manageable = flight.exact_member_api.is_some() && exact
            && group.parse::<i64>().is_ok_and(|id| id != 0 && id.to_string() == *group)
            && ordinary_attachment(row);
        return (manageable, false);
    }
    let editable_text=row.text.as_deref().is_some_and(valid_text)&&row.media.is_none();
    let legacy_plain=editable_text&&row.entities.as_ref().is_none_or(Vec::is_empty)&&row.link_preview.is_none();
    let can_edit=editable_text&&match marker {
        Some(Value::Bool(editable))=>*editable,
        None=>can_manage&&legacy_plain,
        _=>false,
    };
    (can_manage,can_edit)
}
fn project(row:&Message,flight:&Flight,target:&Target)->Row {
    let online=when_online(row,flight,target);
    let available=online||future(row.sent_at);
    let (manageable,editable)=row_actions(row,flight,target);
    let can_manage=available&&manageable&&flight.caps.has("scheduled");
    let can_edit=available&&editable&&flight.caps.has("scheduled.edit");
    Row {scheduled_id:row.id.clone(),scheduled_at:(online||planned_time(row.sent_at)).then(||row.sent_at.unix_millis().to_string()),text:row.text.clone(),
        media_kind:row.media.as_ref().map(|media|media.kind.as_str().to_owned()),
        unsupported_reason:if !available {Some("unavailableTime")}else if !can_manage&&!can_edit {Some("unsupportedMessage")}else{None},
        can_manage,can_edit}
}

fn stable_member_api(api: &str) -> bool {
    ch_protocol::ApiVersion::parse(api).is_ok_and(|version| {
        version.major == 1 && version.minor >= 20
            && (version.rest.is_empty() || version.rest.strip_prefix('+').is_some_and(|build| {
                build.split('.').all(|part| !part.is_empty()
                    && part.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'))
            }))
    })
}

fn exact_member_api(plugin: &PluginSnapshot) -> Option<&str> {
    let PluginState::Running { api_version, capabilities, .. } = &plugin.state else { return None; };
    (plugin.info.id == "telegram"
        && stable_member_api(ch_protocol::API_VERSION)
        && stable_member_api(api_version)
        && plugin.info.manifest.as_ref().is_some_and(|manifest| manifest.api_version.as_str() == api_version.as_str())
        && matches!(capabilities.get("scheduled"), Some(Flag::Bool(true)))).then_some(api_version.as_str())
}

#[derive(Clone)]
struct Flight {plugin:String,account:String,run:CancellationToken,caps:Arc<Capabilities>,me:Option<Contact>,exact_member_api:Option<String>}
impl Flight {
    fn capture(service:&Service,account:&str)->Result<Self> {
        let mut accounts=service.core.host().accounts().into_iter().filter(|row|row.account_id==account);
        let info=accounts.next().ok_or(Failure::Unavailable)?;if accounts.next().is_some() {return Err(Failure::Conflict);}
        let run=service.core.host().running_account_token(&info.plugin_id,account).ok_or(Failure::Unavailable)?;
        let plugin=service.core.host().plugin(&info.plugin_id).ok_or(Failure::Unavailable)?;
        let caps=plugin.state.capabilities().cloned().ok_or(Failure::Unavailable)?;
        let exact_member_api=exact_member_api(&plugin).map(str::to_owned);
        let flight=Self {plugin:info.plugin_id,account:account.into(),run,caps,me:info.me,exact_member_api};flight.live(service)?;Ok(flight)
    }
    fn live(&self,service:&Service)->Result<()> {
        if service.core.storage_failed() {return Err(Failure::StorageUnavailable);}
        if service.stop.is_cancelled()||self.run.is_cancelled() {return Err(Failure::Unavailable);}
        let info=service.core.host().account(&self.plugin,&self.account).ok_or(Failure::Unavailable)?;
        if info.phase!=AccountPhase::Running||info.state!=AccountState::Connected||info.reconnecting {return Err(Failure::Unavailable);}
        let plugin=service.core.host().plugin(&self.plugin).ok_or(Failure::Unavailable)?;
        let caps=plugin.state.capabilities().ok_or(Failure::Unavailable)?;
        if !Arc::ptr_eq(&self.caps,caps)||info.me!=self.me
            || self.exact_member_api.as_deref().is_some_and(|api| exact_member_api(&plugin) != Some(api)) {return Err(Failure::Conflict);}
        if !caps.has("scheduled") {return Err(Failure::Unsupported);}Ok(())
    }
    fn require(&self,method:&str,params:&Value)->Result<()> {
        let method=ch_protocol::method(method).ok_or(Failure::Internal)?;
        if method.capability.is_some_and(|key|!self.caps.has(key))||method.missing_capabilities(params,|key|self.caps.has(key)).next().is_some() {return Err(Failure::Unsupported);}Ok(())
    }
}
struct Scope {revoke:CancellationToken}
#[derive(Clone)]
struct Original {owner:AccountStorageObservation,flight:Flight,scope:Arc<Scope>}
impl Original {
    fn live(&self,service:&Service)->Result<()> {if self.owner.is_revoked() {return Err(Failure::Unavailable);}self.flight.live(service)}
    fn current(&self,service:&Service)->Result<()> {if self.scope.revoke.is_cancelled() {return Err(Failure::Conflict);}self.live(service)}
}
#[derive(Clone)]
struct Proof {original:Original,thread:Thread,target:Arc<Target>,rows:BTreeMap<String,Message>,expires:Instant}
#[derive(Default)]
pub(super) struct Controls {entries:BTreeMap<String,Proof>,scopes:BTreeMap<String,Arc<Scope>>,busy:BTreeSet<String>}
impl Controls {
    pub(super) fn close(&mut self) {for scope in self.scopes.values() {scope.revoke.cancel();}self.entries.clear();self.scopes.clear();}
    fn prune(&mut self) {
        let now=Instant::now();self.entries.retain(|_,proof|proof.expires>now&&!proof.original.owner.is_revoked()
            &&!proof.original.flight.run.is_cancelled()&&!proof.original.scope.revoke.is_cancelled());
        self.scopes.retain(|_,scope|Arc::strong_count(scope)>1);
    }
    fn revoke(&mut self,account:&str) {
        if let Some(scope)=self.scopes.remove(account) {scope.revoke.cancel();}
        self.entries.retain(|_,proof|proof.thread.account_id!=account);
    }
    fn issue(&mut self,proof:Proof)->Option<String> {
        self.prune();if self.entries.len()>=CONTEXTS {return None;}
        let token=sticker_favorites::token()?;if self.entries.contains_key(&token) {return None;}
        self.entries.insert(token.clone(),proof);Some(token)
    }
}
struct Guard {controls:Arc<Mutex<Controls>>,account:String}
impl Drop for Guard {fn drop(&mut self) {lock(&self.controls).busy.remove(&self.account);}}
enum Mutation {Edit {text:Option<String>,schedule:Option<Timestamp>},Delete,SendNow}
fn replacement<'a>(text:Option<&'a str>,row:&Message)->Option<&'a str> {
    text.filter(|text|Some(*text)!=row.text.as_deref())
}
impl Mutation {
    fn method(&self)->&'static str {match self {Self::Edit {..}=>"scheduled.edit",Self::Delete=>"scheduled.delete",Self::SendNow=>"scheduled.send_now"}}
    fn allowed(&self,row:&Message,flight:&Flight,target:&Target)->bool {
        let (can_manage,can_edit)=row_actions(row,flight,target);
        match self {
            Self::Edit {text,schedule}=>can_edit&&(replacement(text.as_deref(),row).is_some()||schedule.is_some_and(|time|time!=row.sent_at)),
            Self::Delete|Self::SendNow=>can_manage,
        }
    }
    fn params(&self,thread:&Thread,row:&Message)->Value {
        match self {
            Self::Edit {text,schedule}=>{
                let mut params=json!({"account_id":thread.account_id,"chat_id":thread.chat_id,"message_id":row.id,
                    "schedule_at":schedule.unwrap_or(row.sent_at)});
                if let Some(text)=replacement(text.as_deref(),row) {params["text"]=json!(text);}params
            },
            Self::Delete|Self::SendNow=>json!({"account_id":thread.account_id,"chat_id":thread.chat_id,"message_ids":[row.id]}),
        }
    }
}
enum Intent {List {flight:Box<Flight>,scope:Option<Arc<Scope>>},Write {selection:Selection,mutation:Mutation}}
pub(super) struct Job {thread:Thread,intent:Intent,proof:Option<Proof>,guard:Option<Arc<Guard>>,started:Instant,deadline:tokio::time::Instant}
impl Job {
    fn new(thread:Thread,intent:Intent)->Self {Self {thread,intent,proof:None,guard:None,started:Instant::now(),deadline:tokio::time::Instant::now()+DEADLINE}}
    pub(super) fn admit(mut self,service:&Service)->Result<Self> {
        let mut controls=lock(&service.scheduled);controls.prune();
        let account=&self.thread.account_id;if controls.busy.contains(account) {return Err(Failure::Conflict);}
        match &mut self.intent {
            Intent::List {flight,scope}=>{
                flight.live(service)?;
                // Explicit replacement revokes even if this read later fails.
                controls.revoke(account);let next=Arc::new(Scope {revoke:CancellationToken::new()});
                controls.scopes.insert(account.clone(),next.clone());*scope=Some(next);
            },
            Intent::Write {selection,mutation}=>{
                let proof=controls.entries.get(&selection.action_context).filter(|proof|proof.thread==self.thread).cloned().ok_or(Failure::Conflict)?;
                proof.original.current(service)?;
                let row=proof.rows.get(&selection.scheduled_id).ok_or(Failure::Conflict)?;
                if !mutation.allowed(row,&proof.original.flight,&proof.target) {return Err(Failure::Conflict);}
                proof.original.flight.require(mutation.method(),&mutation.params(&self.thread,row))?;
                // No restoration after refusal, caller loss, unknown or restart.
                controls.revoke(account);self.proof=Some(proof);
            },
        }
        controls.busy.insert(account.clone());self.guard=Some(Arc::new(Guard {controls:service.scheduled.clone(),account:account.clone()}));Ok(self)
    }
    fn live(&self,service:&Service,original:&Original,write:bool)->Result<()> {
        if write {original.live(service)?;}else{original.current(service)?;}
        if tokio::time::Instant::now()>=self.deadline||self.proof.as_ref().is_some_and(|proof|proof.expires<=Instant::now()) {return Err(Failure::Conflict);}Ok(())
    }
}
impl Service {
    pub(crate) async fn list_scheduled(self:&Arc<Self>,thread:Thread)->Result<Value> {
        if !valid_thread(&thread) {return Err(Failure::Invalid);}
        let flight=Flight::capture(self,&thread.account_id)?;
        self.admit(super::Job::Scheduled(Box::new(Job::new(thread,Intent::List {flight:Box::new(flight),scope:None})))).await
    }
    pub(crate) async fn edit_scheduled(self:&Arc<Self>,thread:Thread,selection:Selection,text:Option<String>,schedule:Option<String>)->Result<Value> {
        if text.as_deref().is_some_and(|text|!valid_text(text))||text.is_none()&&schedule.is_none() {return Err(Failure::Invalid);}
        let schedule=schedule.as_deref().map(parse_time).transpose()?;
        self.mutate_scheduled(thread,selection,Mutation::Edit {text,schedule}).await
    }
    pub(crate) async fn delete_scheduled(self:&Arc<Self>,thread:Thread,selection:Selection)->Result<Value> {
        self.mutate_scheduled(thread,selection,Mutation::Delete).await
    }
    pub(crate) async fn send_scheduled_now(self:&Arc<Self>,thread:Thread,selection:Selection)->Result<Value> {
        self.mutate_scheduled(thread,selection,Mutation::SendNow).await
    }
    async fn mutate_scheduled(self:&Arc<Self>,thread:Thread,selection:Selection,mutation:Mutation)->Result<Value> {
        if !valid_thread(&thread)||!scheduled_id(&selection.scheduled_id)||selection.action_context.is_empty()||selection.action_context.len()>4096 {return Err(Failure::Invalid);}
        self.admit(super::Job::Scheduled(Box::new(Job::new(thread,Intent::Write {selection,mutation})))).await
    }
    async fn scheduled_check(self:&Arc<Self>,job:&Job,original:&Original,target:Option<Arc<Target>>,life:Arc<Life>,write:bool)->Result<Arc<Target>> {
        job.live(self,original,write)?;
        let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await?;job.live(self,original,write)?;
        let expected=original.clone();let service=self.clone();let thread=job.thread.clone();let guard=job.guard.clone();
        let deadline=job.deadline;let expires=job.proof.as_ref().map(|proof|proof.expires);
        let result=self.read("scheduled_check",life,binding,move|db| {
            let _guard=guard;if write {expected.live(&service)?;}else{expected.current(&service)?;}
            if tokio::time::Instant::now()>=deadline||expires.is_some_and(|expires|expires<=Instant::now()) {return Err(Failure::Conflict);}
            if let Some(target)=target {target.check(db,&thread)?;Ok(target)}else{Ok(Arc::new(Target::capture(db,&thread)?))}
        }).await?;
        job.live(self,original,write)?;Ok(result)
    }
    async fn scheduled_call(&self,job:&Job,original:&Original,method:&'static str,params:Value,write:bool,entered:&AtomicBool)->Result<Value> {
        job.live(self,original,write)?;original.flight.require(method,&params)?;
        if write {entered.store(true,Ordering::SeqCst);}
        let cancel=original.flight.run.child_token();let call=self.core.host().call_raw(&original.flight.plugin,method,params,Some(cancel.clone()));tokio::pin!(call);
        let settled=tokio::select! {biased;
            _=self.stop.cancelled()=>{cancel.cancel();call.as_mut().await},
            _=tokio::time::sleep_until(job.deadline)=>{cancel.cancel();call.as_mut().await},
            result=call.as_mut()=>result,
        };
        #[cfg(test)] self.at("scheduled_reply");
        job.live(self,original,write).map_err(|error|if write {Failure::OutcomeUnknown}else{error})?;
        settled.map_err(|error|if write&&!ordinary_actions::definite(&error) {Failure::OutcomeUnknown}else{Failure::from(&error)})
    }
    pub(super) async fn scheduled_work(self:&Arc<Self>,job:Job,life:Arc<Life>)->Result<Value> {
        let _actual_life=life.clone();let entered=AtomicBool::new(false);
        match AssertUnwindSafe(self.scheduled_execute(&job,life,&entered)).catch_unwind().await {
            Ok(value)=>value,Err(_) if entered.load(Ordering::SeqCst)=>Err(Failure::OutcomeUnknown),Err(_)=>Err(Failure::Internal),
        }
    }
    async fn scheduled_execute(self:&Arc<Self>,job:&Job,life:Arc<Life>,entered:&AtomicBool)->Result<Value> {
        match &job.intent {
            Intent::List {flight,scope}=>{
                flight.live(self)?;let scope=scope.as_ref().ok_or(Failure::Internal)?.clone();
                if scope.revoke.is_cancelled() {return Err(Failure::Conflict);}
                let owner=self.core.accounts().storage_observation_for(&flight.account).await?;flight.live(self)?;
                if owner.owner().plugin_id!=flight.plugin||owner.owner().account_id!=flight.account {return Err(Failure::Conflict);}
                let original=Original {owner,flight:flight.as_ref().clone(),scope};
                let target=self.scheduled_check(job,&original,None,life.clone(),false).await?;
                // topicId identifies the UI origin; native discovery is chat-wide.
                let params=json!({"account_id":job.thread.account_id,"chat_id":job.thread.chat_id});
                let raw=self.scheduled_call(job,&original,"scheduled.list",params,false,entered).await?;
                let rows=validate_page(raw,&job.thread)?;
                let items=rows.values().map(|row|project(row,flight,&target)).collect::<Vec<_>>();
                bounded(json!({"thread":job.thread,"items":items,"coverage":"complete","actionContext":"0".repeat(32)}))?;
                self.scheduled_check(job,&original,Some(target.clone()),life.clone(),false).await?;
                let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await?;job.live(self,&original,false)?;
                let expected=original.clone();let service=self.clone();let controls=self.scheduled.clone();let thread=job.thread.clone();let guard=job.guard.clone();let expires=job.started+TTL;
                let answer=self.read("scheduled_projection",life,binding,move|db| {
                    let _guard=guard;expected.current(&service)?;target.check(db,&thread)?;
                    let eligible=rows.values().any(|row|{
                        let (can_manage,can_edit)=row_actions(row,&expected.flight,&target);
                        can_manage||can_edit&&expected.flight.caps.has("scheduled.edit")
                    });
                    let context=if eligible {lock(&controls).issue(Proof {original:expected.clone(),thread:thread.clone(),target,rows,expires})}else{None};
                    let value=bounded(json!({"thread":thread,"items":items,"coverage":"complete","actionContext":context}))?;
                    expected.current(&service)?;Ok(value)
                }).await?;job.live(self,&original,false)?;Ok(answer)
            },
            Intent::Write {selection,mutation}=>{
                let proof=job.proof.as_ref().ok_or(Failure::Internal)?;
                self.scheduled_check(job,&proof.original,Some(proof.target.clone()),life.clone(),true).await?;
                let row=proof.rows.get(&selection.scheduled_id).ok_or(Failure::Conflict)?;
                if !mutation.allowed(row,&proof.original.flight,&proof.target) {return Err(Failure::Conflict);}
                let params=mutation.params(&job.thread,row);
                if matches!(mutation,Mutation::Edit {..}) {
                    let time=params.get("schedule_at").cloned().and_then(|value|serde_json::from_value::<Timestamp>(value).ok()).ok_or(Failure::Invalid)?;
                    if !future(time) {return Err(Failure::Invalid);}
                }
                // Native consumes its original raw snapshot and performs exact
                // scheduled preflight. There is no extra list or History lookup.
                let raw=self.scheduled_call(job,&proof.original,mutation.method(),params,true,entered).await?;
                confirm_reply(mutation,row,raw)?;
                self.scheduled_check(job,&proof.original,Some(proof.target.clone()),life,true).await.map_err(|_|Failure::OutcomeUnknown)?;
                Ok(Value::Null)
            },
        }
    }
}
fn validate_page(raw:Value,thread:&Thread)->Result<BTreeMap<String,Message>> {
    if raw.get("messages").and_then(Value::as_array).is_none_or(|rows|rows.len()>ROWS)
        ||serde_json::to_vec(&raw).map_err(|_|Failure::Internal)?.len()>NATIVE_BUDGET {return Err(Failure::Unsupported);}
    let result:ScheduledListResult=serde_json::from_value(raw).map_err(|_|Failure::Internal)?;
    let mut rows=BTreeMap::new();
    for row in result.messages {
        if !scheduled_id(&row.id)||row.chat_id!=thread.chat_id||row.is_scheduled!=Some(true)
            ||!matches!(row.direction,Direction::In|Direction::Out)||!concrete_time(row.sent_at)
            ||row.topic_id.as_deref().is_some_and(|id|!is_valid_id(id)) {return Err(Failure::Internal);}
        if rows.insert(row.id.clone(),row).is_some() {return Err(Failure::Internal);}
    }Ok(rows)
}
fn confirm_reply(mutation:&Mutation,old:&Message,raw:Value)->Result<()> {
    if !raw.is_object() {return Err(Failure::OutcomeUnknown);}
    match mutation {
        Mutation::Edit {text,schedule}=>{
            let result:ScheduledEditResult=serde_json::from_value(raw).map_err(|_|Failure::OutcomeUnknown)?;
            let row=result.message.ok_or(Failure::OutcomeUnknown)?;
            let replacement=replacement(text.as_deref(),old);
            // Native verifies the raw formatting and link preview. The App
            // additionally checks metadata carried by the scheduled DTO.
            let formatting_ok=if replacement.is_some() {row.entities.as_ref().is_none_or(Vec::is_empty)}
                else {row.entities==old.entities&&row.link_preview==old.link_preview};
            if row.id!=old.id||row.chat_id!=old.chat_id||row.is_scheduled!=Some(true)||row.topic_id!=old.topic_id
                ||row.direction!=old.direction||row.sender_id!=old.sender_id||row.text.as_deref()!=replacement.or(old.text.as_deref())
                ||row.sent_at!=schedule.unwrap_or(old.sent_at)||row.media!=old.media||!formatting_ok
                ||row.forward_from!=old.forward_from||row.grouped_id!=old.grouped_id||row.reply_to!=old.reply_to {
                return Err(Failure::OutcomeUnknown);
            }Ok(())
        },
        // The native methods return {} only after their distinct queue removal
        // or exact same-peer sent association confirmation. No local inference.
        Mutation::Delete|Mutation::SendNow if raw.as_object().is_some_and(|object|object.is_empty())=>Ok(()),
        _=>Err(Failure::OutcomeUnknown),
    }
}

#[cfg(test)]
#[path="scheduled_tests.rs"]
mod tests;

