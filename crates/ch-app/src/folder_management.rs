//! Fresh original-owned manual-folder authority. Cached picker contexts never authorize writes.
use super::*;
use crate::wire::MaxFolderRules;
use ch_core::host::{AccountPhase,PluginState};
use ch_protocol::{dto::{Contact,Folder,FolderKind,FolderMatching},events::AccountState,common::Empty,methods::{FoldersListResult,FoldersCreateResult}};
use std::{collections::BTreeMap,sync::atomic::{AtomicBool,Ordering},time::{Duration,Instant}};
const TTL:Duration=Duration::from_secs(60);
const BUDGET:usize=256*1024;
fn lock<T>(v:&Mutex<T>)->std::sync::MutexGuard<'_,T> {v.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
fn bounded(v:&Value)->Result<()> {if serde_json::to_vec(v).map_err(|_|Failure::Internal)?.len()>BUDGET {Err(Failure::Unsupported)}else{Ok(())}}
fn title(v:&str)->bool {!v.trim().is_empty()&&v.encode_utf16().count()<=12}
fn folder_id(v:&str)->bool {v.parse::<i32>().is_ok_and(|id|id>=2&&id.to_string()==v)}
fn chat_id(v:&str)->bool {is_valid_id(v)&&!v.starts_with("local:")}
fn ordinary(row:&ConversationRow)->bool {!row.is_gone&&chat_id(&row.chat_id)&&row.parent_chat_id.is_none()&&matches!(row.kind.as_str(),"dm"|"group"|"channel")}
fn opaque()->Result<String> {sticker_favorites::token().ok_or(Failure::Unavailable)}
#[derive(Clone)]
struct Flight {plugin:String,account:String,run:CancellationToken,caps:Arc<Capabilities>,me:Contact,version:String}
impl Flight {
    fn capture(service:&Service,account:&str)->Result<Self> {
        let mut rows=service.core.host().accounts().into_iter().filter(|row|row.account_id==account);
        let row=rows.next().ok_or(Failure::Unavailable)?;if rows.next().is_some() {return Err(Failure::Conflict);}
        let (version,caps)=match service.core.host().plugin_state(&row.plugin_id) {Some(PluginState::Running {api_version,capabilities,..})=>(api_version,capabilities),_=>return Err(Failure::Unavailable)};
        let run=service.core.host().running_account_token(&row.plugin_id,account).ok_or(Failure::Unavailable)?;
        let me=row.me.filter(|me|is_valid_id(&me.id)).ok_or(Failure::Unavailable)?;
        let value=Self {plugin:row.plugin_id,account:account.into(),run,caps,me,version};value.live(service)?;Ok(value)
    }
    fn live(&self,service:&Service)->Result<()> {
        if service.core.storage_failed() {return Err(Failure::StorageUnavailable);}
        if service.stop.is_cancelled()||self.run.is_cancelled() {return Err(Failure::Unavailable);}
        let row=service.core.host().account(&self.plugin,&self.account).ok_or(Failure::Unavailable)?;
        if row.phase!=AccountPhase::Running||row.state!=AccountState::Connected||row.reconnecting||row.me.as_ref()!=Some(&self.me) {return Err(Failure::Conflict);}
        match service.core.host().plugin_state(&self.plugin) {
            Some(PluginState::Running {api_version,capabilities,..}) if api_version==self.version&&Arc::ptr_eq(&capabilities,&self.caps)=>{},_=>return Err(Failure::Conflict),
        }
        let mut version=self.version.split('.');
        if version.next()!=Some("1")||!version.next().and_then(|v|v.parse::<u32>().ok()).is_some_and(|v|v>=3)
            ||!self.caps.has("folders")||!self.caps.has("folders.matching") {return Err(Failure::Unsupported);}Ok(())
    }
    fn require(&self,method:&str,params:&Value)->Result<()> {
        let spec=ch_protocol::method(method).ok_or(Failure::Internal)?;
        if spec.capability.is_some_and(|key|!self.caps.has(key))||spec.missing_capabilities(params,|key|self.caps.has(key)).next().is_some() {return Err(Failure::Unsupported);}Ok(())
    }
}
pub(super) struct Scope(CancellationToken);
impl Scope {pub(super) fn live(&self)->bool {!self.0.is_cancelled()}}
#[derive(Clone)]
struct Original {owner:AccountStorageObservation,flight:Flight,scope:Arc<Scope>}
impl Original {
    fn live(&self,service:&Service)->Result<()> {if self.owner.is_revoked() {return Err(Failure::Unavailable);}self.flight.live(service)}
    fn current(&self,service:&Service)->Result<()> {self.live(service)?;if self.scope.0.is_cancelled() {return Err(Failure::Conflict);}Ok(())}
}
#[derive(Clone)]
struct Member {chat:String,removable:bool}
#[derive(Clone)]
struct Proof {original:Original,definitions:Arc<Vec<Folder>>,members:BTreeMap<String,BTreeMap<String,Member>>,choices:BTreeMap<String,ConversationRow>,expires:Instant}
#[derive(Default)]
pub(super) struct Controls {entries:BTreeMap<String,Proof>,scopes:BTreeMap<String,Arc<Scope>>,busy:BTreeSet<String>}
impl Controls {
    pub(super) fn close(&mut self) {for scope in self.scopes.values() {scope.0.cancel();}self.entries.clear();self.scopes.clear();}
    fn prune(&mut self) {let now=Instant::now();self.entries.retain(|_,p|p.expires>now&&!p.original.owner.is_revoked()&&!p.original.flight.run.is_cancelled()&&!p.original.scope.0.is_cancelled());self.scopes.retain(|_,s|Arc::strong_count(s)>1);}
    fn revoke(&mut self,account:&str) {if let Some(scope)=self.scopes.remove(account) {scope.0.cancel();}self.entries.retain(|_,p|p.original.flight.account!=account);}
    fn enter(&mut self,account:&str)->Result<Arc<Scope>> {
        self.prune();if self.busy.contains(account) {return Err(Failure::Conflict);}
        self.revoke(account);let scope=Arc::new(Scope(CancellationToken::new()));self.scopes.insert(account.into(),scope.clone());self.busy.insert(account.into());Ok(scope)
    }
    fn issue(&mut self,proof:Proof)->Option<String> {self.prune();if self.entries.len()>=64 {return None;}let token=opaque().ok()?;if self.entries.contains_key(&token) {return None;}self.entries.insert(token.clone(),proof);Some(token)}
}
pub(super) struct Guard {controls:Arc<Mutex<Controls>>,account:String,scope:Arc<Scope>}
impl Guard {pub(super) fn scope(&self)->Arc<Scope> {self.scope.clone()}}
impl Drop for Guard {fn drop(&mut self) {lock(&self.controls).busy.remove(&self.account);}}
// Existing refreshChatFolders also acquires this lane before native-read admission.
pub(super) fn admit_refresh(service:&Service,account:&str)->Result<Arc<Guard>> {
    let scope=lock(&service.folder_management).enter(account)?;Ok(Arc::new(Guard {controls:service.folder_management.clone(),account:account.into(),scope}))
}
#[derive(Clone)]
pub(crate) enum Mutation {Create {title:String,choices:Vec<String>},Rename {folder:String,title:String},Delete {folder:String},Set {folder:String,add:Vec<String>,remove:Vec<String>},Rules {folder:String,rules:MaxFolderRules}}
impl Mutation {
    fn method(&self)->&'static str {match self {Self::Create {..}=>"folders.create",Self::Rename {..}=>"folders.rename",Self::Delete {..}=>"folders.delete",Self::Set {..}=>"folders.set_chats",Self::Rules {..}=>"folders.set_rules"}}
    fn params(&self,proof:&Proof)->Result<Value> {
        let account=&proof.original.flight.account;
        let resolve=|ids:&[String]|->Result<Vec<String>> {
            let mut seen=BTreeSet::new();if ids.len()>128 {return Err(Failure::Invalid);}
            ids.iter().map(|id| {if !seen.insert(id) {return Err(Failure::Invalid);}proof.choices.get(id).map(|row|row.chat_id.clone()).ok_or(Failure::Conflict)}).collect()
        };
        if let Self::Create {title:new,choices}=self {if !title(new)||choices.is_empty() {return Err(Failure::Invalid);}return Ok(json!({"account_id":account,"title":new,"chat_ids":resolve(choices)?}));}
        if let Self::Rules {folder,rules}=self {
            if !rules.valid() {return Err(Failure::Invalid);}
            let original=proof.definitions.iter().find(|f|&f.id==folder)
                .and_then(|f|max_rule_review(f,&proof.original.flight)).ok_or(Failure::Conflict)?;
            if original.rules==*rules {return Err(Failure::Conflict);}
            return Ok(json!({"account_id":account,"folder_id":folder,"x-max-folder-proof":original.proof,
                "rules":{"include_kinds":rules.include_kinds,"exclude_muted":rules.exclude_muted,"exclude_read":rules.exclude_read}}));
        }
        let folder=match self {Self::Rename {folder,..}|Self::Delete {folder}|Self::Set {folder,..}=>folder,_=>unreachable!()};
        let target=proof.definitions.iter().find(|f|&f.id==folder&&manual(f,&proof.original.flight.plugin)).ok_or(Failure::Conflict)?;
        match self {
            Self::Rename {title:new,..}=>{
                if !title(new) {return Err(Failure::Invalid);}
                if target.title==*new {return Err(Failure::Conflict);}
                Ok(json!({"account_id":account,"folder_id":folder,"title":new}))
            },
            Self::Delete {..}=>Ok(json!({"account_id":account,"folder_id":folder})),
            Self::Set {add,remove,..}=>{
                if add.is_empty()&&remove.is_empty()||remove.len()>128 {return Err(Failure::Invalid);}
                let adds=resolve(add)?;let mut seen=BTreeSet::new();let members=proof.members.get(folder).ok_or(Failure::Conflict)?;
                let removes=remove.iter().map(|id| {if !seen.insert(id) {return Err(Failure::Invalid);}members.get(id).filter(|m|m.removable).map(|m|m.chat.clone()).ok_or(Failure::Conflict)}).collect::<Result<Vec<_>>>()?;
                let explicit=target.chat_ids.as_ref().ok_or(Failure::Unsupported)?;let excluded=target.rules.as_ref().and_then(|r|r.exclude_chat_ids.as_ref());
                if adds.iter().any(|id|removes.contains(id)||explicit.contains(id)||excluded.is_some_and(|v|v.contains(id))) {return Err(Failure::Conflict);}
                if explicit.iter().all(|id|removes.contains(id))&&adds.is_empty() {return Err(Failure::Conflict);}
                Ok(json!({"account_id":account,"folder_id":folder,"add":adds,"remove":removes}))
            },_=>unreachable!(),
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MaxRuleReview {proof:String,rules:MaxFolderRules}

fn max_rule_review(f:&Folder,flight:&Flight)->Option<MaxRuleReview> {
    if flight.plugin!="max"||!flight.caps.has("folders.rules")||f.kind!=FolderKind::Custom
        ||f.matching!=FolderMatching::Generic||f.chat_ids.is_none() {
        return None;
    }
    let evidence=f.ext.as_ref()?.get("max")?;
    if evidence.get("membership_supported")?.as_bool()!=Some(true) {return None;}
    let review:MaxRuleReview=serde_json::from_value(evidence.get("rules_review")?.clone()).ok()?;
    (review.rules.valid()&&review.proof.len()==64&&review.proof.bytes().all(|byte| matches!(byte,b'0'..=b'9'|b'a'..=b'f'))).then_some(review)
}

fn manual(f:&Folder,plugin:&str)->bool {
    let source=if plugin=="max" {
        f.matching==FolderMatching::Generic && is_valid_id(&f.id)
            && f.ext.as_ref().and_then(|ext|ext.get("max")).and_then(|max|max.get("manual")).and_then(Value::as_bool)==Some(true)
    }else{folder_id(&f.id)&&f.matching==FolderMatching::Telegram};
    source&&f.kind==FolderKind::Custom&&f.is_shared==Some(false)
        &&f.chat_ids.is_some()&&f.rules.as_ref().is_none_or(|r|r.include_kinds.as_ref().is_none_or(Vec::is_empty)&&!r.exclude_muted&&!r.exclude_read&&!r.exclude_archived)
}
// Complete fresh explicit roster; excluded-only rows have identity but no removal authority.
fn roster(f:&Folder)->Result<Vec<(String,bool,bool)>> {
    let explicit=f.chat_ids.as_ref().ok_or(Failure::Unsupported)?;let rules=f.rules.as_ref();
    let pins=rules.and_then(|r|r.pinned_chat_ids.as_ref()).cloned().unwrap_or_default();let excludes=rules.and_then(|r|r.exclude_chat_ids.as_ref()).cloned().unwrap_or_default();
    for vector in [explicit,&pins,&excludes] {let mut seen=BTreeSet::new();if vector.len()>4096||vector.iter().any(|id|!chat_id(id)||!seen.insert(id)) {return Err(Failure::Unsupported);}}
    if pins.iter().any(|id|!explicit.contains(id))||excludes.iter().any(|id|explicit.contains(id)) {return Err(Failure::Unsupported);}
    let mut result=Vec::new();for id in explicit {result.push((id.clone(),pins.contains(id),false));}for id in excludes {result.push((id,false,true));}
    if result.len()>4096 {return Err(Failure::Unsupported);}Ok(result)
}
enum Intent {Read {flight:Box<Flight>,query:String,scope:Option<Arc<Scope>>},Write {account:String,token:String,mutation:Mutation}}
pub(super) struct Job {intent:Intent,proof:Option<Proof>,guard:Option<Arc<Guard>>,deadline:tokio::time::Instant}
impl Job {
    fn new(intent:Intent)->Self {Self {intent,proof:None,guard:None,deadline:tokio::time::Instant::now()+TTL}}
    pub(super) fn admit(mut self,service:&Service)->Result<Self> {
        let mut controls=lock(&service.folder_management);controls.prune();
        let actual_scope;
        let account=match &self.intent {Intent::Read {flight,..}=>flight.account.clone(),Intent::Write {account,..}=>account.clone()};
        if controls.busy.contains(&account) {return Err(Failure::Conflict);}
        match &mut self.intent {
            Intent::Read {flight,scope,..}=>{flight.live(service)?;let entered=controls.enter(&account)?;actual_scope=entered.clone();*scope=Some(entered);},
            Intent::Write {token,mutation,..}=>{
                let proof=controls.entries.get(token).filter(|p|p.original.flight.account==account).cloned().ok_or(Failure::Conflict)?;
                proof.original.current(service)?;let params=mutation.params(&proof)?;proof.original.flight.require(mutation.method(),&params)?;
                actual_scope=controls.enter(&account)?;self.proof=Some(proof);
            },
        }
        self.guard=Some(Arc::new(Guard {controls:service.folder_management.clone(),account,scope:actual_scope}));Ok(self)
    }
    fn check(&self,service:&Service,original:&Original,write:bool)->Result<()> {
        if self.guard.as_ref().is_some_and(|guard|!guard.scope.live()) {return Err(Failure::Conflict);}
        if write {original.live(service)?;}else{original.current(service)?;}
        if tokio::time::Instant::now()>=self.deadline||self.proof.as_ref().is_some_and(|p|p.expires<=Instant::now()) {return Err(Failure::Conflict);}Ok(())
    }
}
impl Service {
    pub(crate) async fn read_folder_management(self:&Arc<Self>,account:String,query:String,admission:&crate::RequestAdmission)->Result<Value> {
        self.admit_folder_rules_sibling(&account,admission);
        if !is_valid_id(&account)||query.len()>4096 {return Err(Failure::Invalid);}
        let flight=Flight::capture(self,&account)?;self.admit(super::Job::FolderManagement(Box::new(Job::new(Intent::Read {flight:Box::new(flight),query,scope:None})))).await
    }
    pub(crate) async fn mutate_folder(self:&Arc<Self>,account:String,token:String,mutation:Mutation,admission:&crate::RequestAdmission)->Result<Value> {
        self.admit_folder_rules_sibling(&account,admission);
        if !is_valid_id(&account)||token.is_empty()||token.len()>4096 {return Err(Failure::Invalid);}
        self.admit(super::Job::FolderManagement(Box::new(Job::new(Intent::Write {account,token,mutation})))).await
    }
    async fn folder_call(&self,job:&Job,original:&Original,method:&'static str,params:Value,write:bool,entered:&AtomicBool)->Result<Value> {
        job.check(self,original,write)?;original.flight.require(method,&params)?;
        if write {entered.store(true,Ordering::SeqCst);}
        let cancel=original.flight.run.child_token();let call=self.core.host().call_raw(&original.flight.plugin,method,params,Some(cancel.clone()));tokio::pin!(call);
        let raw=tokio::select! {biased;_=self.stop.cancelled()=>{cancel.cancel();call.as_mut().await},_=tokio::time::sleep_until(job.deadline)=>{cancel.cancel();call.as_mut().await},raw=call.as_mut()=>raw};
        #[cfg(test)] self.at("folder_management_reply");
        job.check(self,original,write).map_err(|e|if write {Failure::OutcomeUnknown}else{e})?;
        raw.map_err(|e|if write&&!ordinary_actions::definite(&e) {Failure::OutcomeUnknown}else{Failure::from(&e)})
    }
    pub(super) async fn folder_management_work(self:&Arc<Self>,job:Job,life:Arc<Life>)->Result<Value> {
        let _actual=life.clone();let entered=AtomicBool::new(false);
        match AssertUnwindSafe(self.folder_management_execute(&job,life,&entered)).catch_unwind().await {Ok(v)=>v,Err(_) if entered.load(Ordering::SeqCst)=>Err(Failure::OutcomeUnknown),Err(_)=>Err(Failure::Internal)}
    }
    async fn folder_management_execute(self:&Arc<Self>,job:&Job,life:Arc<Life>,entered:&AtomicBool)->Result<Value> {
        match &job.intent {
            Intent::Read {flight,query,scope}=>{
                let owner=self.core.accounts().storage_observation_for(&flight.account).await?;flight.live(self)?;
                if owner.owner().plugin_id!=flight.plugin {return Err(Failure::Conflict);}
                let original=Original {owner,flight:flight.as_ref().clone(),scope:scope.as_ref().ok_or(Failure::Internal)?.clone()};job.check(self,&original,false)?;
                let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await?;
                let service=self.clone();let capture=original.clone();let guard=job.guard.clone();let deadline=job.deadline;
                self.read("folder_management_capture",life.clone(),binding,move|_| {let _guard=guard;capture.current(&service)?;if tokio::time::Instant::now()>=deadline {return Err(Failure::Conflict);}Ok(())}).await?;
                let raw=self.folder_call(job,&original,"folders.list",json!({"account_id":flight.account}),false,entered).await?;
                if serde_json::to_vec(&raw).map_err(|_|Failure::Internal)?.len()>1024*1024 {return Err(Failure::Unsupported);}
                let page:FoldersListResult=serde_json::from_value(raw).map_err(|_|Failure::Unsupported)?;
                ch_core::ingest::validate_folder_definitions(&page.folders).map_err(|_|Failure::Unsupported)?;
                let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await?;job.check(self,&original,false)?;
                let service=self.clone();let expected=original.clone();let guard=job.guard.clone();let query=query.clone();let deadline=job.deadline;
                let value=self.read("folder_management_projection",life,binding,move|db| {
                    let _guard=guard;expected.current(&service)?;if tokio::time::Instant::now()>=deadline {return Err(Failure::Conflict);}
                    let (mut value,proof)=project(db,expected.clone(),page.folders,&query,deadline)?;
                    bounded(&value)?;expected.current(&service)?;if tokio::time::Instant::now()>=deadline {return Err(Failure::Conflict);}
                    let token=lock(&service.folder_management).issue(proof);let available=token.is_some();value["context"]=json!(token);
                    if !available {value["canCreate"]=json!(false);for folder in value["manualFolders"].as_array_mut().ok_or(Failure::Internal)? {for gate in ["canRename","canDelete","canSetChats"] {folder[gate]=json!(false);}}}
                    bounded(&value)?;Ok(value)
                }).await?;job.check(self,&original,false)?;Ok(value)
            },
            Intent::Write {mutation,..}=>{
                let proof=job.proof.as_ref().ok_or(Failure::Internal)?;let original=&proof.original;job.check(self,original,true)?;
                let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await?;job.check(self,original,true)?;
                let expected=proof.clone();let service=self.clone();let guard=job.guard.clone();let deadline=job.deadline;
                self.read("folder_management_check",life,binding,move|db| {
                    let _guard=guard;expected.original.live(&service)?;if expected.expires<=Instant::now()||tokio::time::Instant::now()>=deadline {return Err(Failure::Conflict);}
                    for row in expected.choices.values() {let current=ch_db::get_conversation(db.conn(),&row.account_id,&row.chat_id)?.filter(ordinary).ok_or(Failure::Conflict)?;
                        if current.id!=row.id||current.created_at!=row.created_at||current.kind!=row.kind {return Err(Failure::Conflict);}}
                    expected.original.live(&service)
                }).await?;
                let raw=self.folder_call(job,original,mutation.method(),mutation.params(proof)?,true,entered).await?;
                if serde_json::to_vec(&raw).map_err(|_|Failure::OutcomeUnknown)?.len()>1024*1024 {return Err(Failure::OutcomeUnknown);}
                if let Mutation::Create {title:new,choices}=mutation {
                    let observed:FoldersCreateResult=serde_json::from_value(raw).map_err(|_|Failure::OutcomeUnknown)?;
                    ch_core::ingest::validate_folder_definitions(std::slice::from_ref(&observed.folder)).map_err(|_|Failure::OutcomeUnknown)?;
                    let requested=choices.iter().map(|id|proof.choices[id].chat_id.clone()).collect::<BTreeSet<_>>();
                    let roster=roster(&observed.folder).map_err(|_|Failure::OutcomeUnknown)?;
                    if !manual(&observed.folder,&original.flight.plugin)||observed.folder.title!=*new||proof.definitions.iter().any(|f|f.id==observed.folder.id)
                        ||roster.iter().any(|(_,pin,excluded)|*pin||*excluded)||roster.into_iter().map(|(id,_,_)|id).collect::<BTreeSet<_>>()!=requested {return Err(Failure::OutcomeUnknown);}
                }else if matches!(mutation,Mutation::Rules {..}) {
                    if raw!=json!({}) {return Err(Failure::OutcomeUnknown);}
                }else{let _:Empty=serde_json::from_value(raw).map_err(|_|Failure::OutcomeUnknown)?;}
                job.check(self,original,true).map_err(|_|Failure::OutcomeUnknown)?;Ok(Value::Null)
            },
        }
    }
}
fn project(db:&Db,original:Original,definitions:Vec<Folder>,query:&str,deadline:tokio::time::Instant)->Result<(Value,Proof)> {
    if definitions.len()>128 {return Err(Failure::Unsupported);}
    let account=&original.flight.account;let manage=original.flight.caps.has("folders.manage");let edit=original.flight.caps.has("folders.edit");
    let mut members=BTreeMap::new();let mut folders=Vec::new();let mut total=0usize;
    for f in definitions.iter().filter(|f|manual(f,&original.flight.plugin)) {
        let refs=roster(f)?;total+=refs.len();if total>16384 {return Err(Failure::Unsupported);}
        let mut mapping=BTreeMap::new();let mut rows=Vec::new();
        for (chat,pinned,excluded) in refs {let id=opaque()?;let title=ch_db::get_conversation(db.conn(),account,&chat)?.filter(|r|!r.is_gone).and_then(|r|r.title);
            rows.push(json!({"memberId":id,"title":title,"pinned":pinned,"excluded":excluded}));
            if mapping.insert(id,Member {chat,removable:!excluded}).is_some() {return Err(Failure::Unavailable);}}
        members.insert(f.id.clone(),mapping);folders.push(json!({"folderId":f.id,"title":f.title,"canRename":manage,"canDelete":manage,"canSetChats":edit,"members":rows}));
    }
    let term=query.trim().to_lowercase();let mut choices=BTreeMap::new();let mut rows=Vec::new();let mut truncated=false;
    let mut statement=db.conn().prepare("SELECT id FROM conversation WHERE account_id=?1 AND is_gone=0 ORDER BY COALESCE(pinned,0) DESC,pin_order,last_message_at DESC,id DESC").map_err(ch_db::Error::from)?;
    let mut candidates=statement.query([account]).map_err(ch_db::Error::from)?;
    while let Some(row)=candidates.next().map_err(ch_db::Error::from)? {
        if tokio::time::Instant::now()>=deadline||original.owner.is_revoked()||original.scope.0.is_cancelled() {return Err(Failure::Conflict);}
        let row=ch_db::get_conversation_by_id(db.conn(),row.get(0).map_err(ch_db::Error::from)?)?.ok_or(Failure::Conflict)?;
        if !ordinary(&row)||!term.is_empty()&&!row.title.as_deref().unwrap_or("").to_lowercase().contains(&term) {continue;}
        if rows.len()>=200 {truncated=true;break;}
        let id=opaque()?;rows.push(json!({"choiceId":id,"title":row.title,"kind":row.kind}));if choices.insert(id,row).is_some() {return Err(Failure::Unavailable);}
    }
    let mut value=json!({"accountId":account,"query":query,"context":"0".repeat(32),"canCreate":manage,"manualFolders":folders,"choices":[],"choicesTruncated":truncated});
    if original.flight.plugin=="max"&&original.flight.caps.has("folders.rules") {
        value["maxRuleFolders"]=json!(definitions.iter().filter_map(|folder|max_rule_review(folder,&original.flight)
            .map(|review|json!({"folderId":folder.id,"title":folder.title,"rules":review.rules}))).collect::<Vec<_>>());
    }
    bounded(&value)?;
    // Only the choices may be prefixed for the response bound. The complete member roster is never truncated.
    let mut projected=Vec::new();let mut bytes=serde_json::to_vec(&value).map_err(|_|Failure::Internal)?.len();
    for row in rows {let size=serde_json::to_vec(&row).map_err(|_|Failure::Internal)?.len()+1;
        if bytes+size>BUDGET {truncated=true;break;}bytes+=size;projected.push(row);}
    let issued=projected.iter().filter_map(|row|row["choiceId"].as_str()).collect::<BTreeSet<_>>();choices.retain(|key,_|issued.contains(key.as_str()));
    value["choices"]=json!(projected);value["choicesTruncated"]=json!(truncated);bounded(&value)?;
    Ok((value,Proof {original,definitions:Arc::new(definitions),members,choices,expires:Instant::now()+TTL}))
}
#[cfg(test)]
#[path="folder_management_tests.rs"]
mod tests;

impl Service {
    pub(crate) fn invalidate_folder_management(&self,account:Option<&str>) {
        let mut controls=lock(&self.folder_management);
        let accounts:BTreeSet<_>=controls.scopes.keys().chain(controls.entries.values().map(|p|&p.original.flight.account))
            .filter(|id|account.is_none_or(|a|a==id.as_str())).cloned().collect();
        for account in accounts {controls.revoke(&account);}
    }
    pub(crate) fn retain_folder_rules_lane(self:&Arc<Self>,account:&str)->Result<Arc<dyn Send+Sync>> {
        if self.stop.is_cancelled() {return Err(Failure::Unavailable);}
        Ok(admit_refresh(self,account)?)
    }
    pub(super) fn admit_folder_rules_sibling(&self,account:&str,admission:&crate::RequestAdmission) {
        if let Some(settings)=self.settings.upgrade() {
            settings.invalidate_folder_rules_account(&self.core,is_valid_id(account).then_some(account),None,admission);
            settings.invalidate_account_sign_out_account(&self.core,is_valid_id(account).then_some(account),None,admission);
        }
    }
}
