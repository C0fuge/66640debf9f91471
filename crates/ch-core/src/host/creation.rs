//! Original account-scoped ADR0069 transport. No JSON value can construct these
//! ownership objects. Human waits retain metadata only; actual work is retained
//! by the original Conn independently of its Pending entry and outer waiter.
#![allow(missing_docs)]
use super::*;
use ch_protocol::group_create::{self, GroupPreviewCreateParams, GroupPreviewCreateResult};
use crate::runtime::AccountStorageObservation;

pub type CreationWorkOwner = Arc<dyn Send + Sync>;

#[derive(Debug,Clone,PartialEq,Eq)]
pub struct CreationCandidate {pub user_id:String,pub label:String,pub username:Option<String>}
const MESSAGE: &str = "The group was not created.";
const METHODS: [&str; 4] = ["contacts.list", "group.preview_create", "group.create", "chats.get"];

pub struct CreationOrigin {
    connection: std::sync::Weak<Conn>,
    producer: super::super::NativeProducer,
    storage: AccountStorageObservation,
    self_id: String,
    support: Support,
}
impl CreationOrigin {
    pub fn account_id(&self) -> &str { self.producer.account() }
    pub fn self_id(&self) -> &str { &self.self_id }
    pub fn storage(&self) -> &AccountStorageObservation { &self.storage }
    /// The reviewed MAX profile takes bounded account-local cached candidates.
    pub fn uses_cached_choices(&self) -> bool { self.support.manifest.id == "max" }
    fn detached(&self) -> Self {
        Self {connection:self.connection.clone(),producer:self.producer.clone(),storage:self.storage.clone(),self_id:self.self_id.clone(),support:self.support.clone()}
    }
    pub(crate) fn live(&self) -> bool {self.connection.upgrade().is_some_and(|conn|self.current(&conn))}
    fn current(&self,conn:&Conn)->bool {
        self.producer.live() && !self.storage.is_revoked() && self.producer.same_connection(&conn.producer)
            && conn.initialized.load(Ordering::Acquire)
            && conn.creation_support_raw.load(Ordering::Acquire)
            && conn.origins.as_ref().and_then(|v|v.freeze(self.account_id()))
                .is_some_and(|v|v.same(&self.producer.origin()))
            && conn.registry.upgrade().is_some_and(|registry| {
                let state=registry.lock();
                state.get(self.producer.plugin()).is_some_and(|entry|
                    self.support.state_matches(&entry.state)
                    && entry.accounts.get(self.account_id()).is_some_and(|record|
                        record.same_storage(&self.storage) && record.info.wanted
                        && record.info.phase==AccountPhase::Running
                        && record.info.me.as_ref().is_some_and(|me|me.id==self.self_id)))
            })
    }
}

/// Lease-free original preview. It is consumed exactly once by the final path.
pub struct CreationReview {
    origin: CreationOrigin,
    intent: GroupPreviewCreateParams,
    native: GroupPreviewCreateResult,
    read_id: i64,
    pub(crate) deadline: Instant,
}
impl CreationReview {
    pub fn preview(&self)->&GroupPreviewCreateResult {&self.native}
    pub fn expires_at(&self)->Instant {self.deadline}
    pub fn origin(&self)->&CreationOrigin {&self.origin}
}

/// Private correlated evidence, intentionally neither Clone nor Serialize nor a
/// HostError variant. Only an actual original raw error response can mint it.
pub struct SettledCreationRefusal {
    _wire_id: i64,
    _method: &'static str,
    origin: CreationOrigin,
    basis: String,
    deadline: Instant,
    _actual: CreationWorkOwner,
}
impl SettledCreationRefusal {
    pub fn basis(&self)->&str {&self.basis}
    pub fn origin(&self)->&CreationOrigin {&self.origin}
    pub fn expires_at(&self)->Instant {self.deadline}
}
pub enum CreationOutcome { Acknowledged(CreationAck), Refused(SettledCreationRefusal) }

/// Genuine original Native ACK, not yet a persisted local thread.
pub struct CreationAck {
    _wire_id: i64,
    origin: CreationOrigin,
    chat_id: String,
    title: String,
    selected_user: String,
    ttl: i32,
    deadline: Instant,
    pub(crate) actual: CreationWorkOwner,
    pub(crate) thread: Option<CreationWorkOwner>,
}
impl CreationAck {
    pub fn chat_id(&self)->&str {&self.chat_id}
    pub fn origin(&self)->&CreationOrigin {&self.origin}
    pub fn expires_at(&self)->Instant {self.deadline}
}

/// One genuine targeted ordinary Conversation received after the original ACK.
/// Only Core's conditional writer consumes it; no caller DTO/ID constructor.
pub struct NewGroupObservation {
    _create_wire_id: i64,
    _read_wire_id: i64,
    pub(crate) origin: CreationOrigin,
    pub(crate) conversation: ch_protocol::dto::Conversation,
    pub(crate) deadline: Instant,
    pub(crate) actual: CreationWorkOwner,
    pub(crate) cancel: CancellationToken,
    pub(crate) thread: CreationWorkOwner,
}
impl NewGroupObservation {
    pub fn chat_id(&self)->&str {&self.conversation.id}
    pub fn storage(&self)->&AccountStorageObservation {&self.origin.storage}
    pub fn expires_at(&self)->Instant {self.deadline}
    pub(crate) fn live(&self)->bool {self.origin.live() && !self.cancel.is_cancelled() && Instant::now()<self.deadline}
}

#[derive(Clone,PartialEq)]
struct Support {
    manifest: ch_protocol::manifest::Manifest,
    api: String,
    version: Option<String>,
    capabilities: ch_protocol::Capabilities,
    methods: [ch_protocol::MethodInfo;4],
}
impl Support {
    fn capture(supervisor:&Supervisor,conn:&Conn)->Option<Self> {
        if !conn.initialized.load(Ordering::Acquire) || !conn.creation_support_raw.load(Ordering::Acquire) {return None;}
        let manifest=supervisor.info.manifest.as_ref()?;
        let PluginState::Running {api_version,plugin_version,capabilities}=supervisor.registry.plugin_state(&conn.plugin_id)? else {return None;};
        if !profile_supported(&manifest.id,&manifest.api_version,&capabilities)
            || !profile_supported(&manifest.id,&api_version,&capabilities) {return None;}
        let methods=[*ch_protocol::method(METHODS[0])?,*ch_protocol::method(METHODS[1])?,*ch_protocol::method(METHODS[2])?,*ch_protocol::method(METHODS[3])?];
        for (m,cap,schema) in methods.iter().zip(["contacts.list","group.create.preview","group.create","chat.get"]).map(|(m,c)|(m,c,if m.name=="contacts.list" {"contacts.json"} else if m.name=="chats.get" {"chats.json"} else {"groups.json"})) {
            if m.direction!=ch_protocol::CallDirection::CoreToPlugin || m.capability!=Some(cap)
                || m.timeout_seconds!=60 || m.progress || m.schema!=schema || !m.gated_params.is_empty() {return None;}
        }
        Some(Self {manifest:manifest.clone(),api:api_version,version:plugin_version,capabilities:(*capabilities).clone(),methods})
    }
    fn state_matches(&self,state:&PluginState)->bool {
        matches!(state,PluginState::Running {api_version,plugin_version,capabilities}
            if api_version==&self.api && plugin_version==&self.version && capabilities.as_ref()==&self.capabilities)
    }
}

fn profile_supported(plugin: &str, api: &str, caps: &ch_protocol::Capabilities) -> bool {
    if plugin != "max" {
        return group_create::declarations_supported(ch_protocol::API_VERSION,api,caps,&METHODS);
    }
    use ch_protocol::capabilities::Flag;
    [ch_protocol::API_VERSION, api].iter()
        .all(|v| ch_protocol::ApiVersion::parse(v).is_ok_and(|v| v.major == 1 && v.minor >= 18))
        && matches!(caps.get("chat.get"), Some(Flag::Bool(true)))
        && matches!(caps.get("group.create.preview"), Some(Flag::Bool(true)))
        && matches!(caps.get("group.create"), Some(Flag::Params(params))
            if params.len() == 2 && params.get("review_profile") == Some(&serde_json::json!(2))
                && params.get("kinds") == Some(&serde_json::json!(["group"])))
}

pub(crate) enum Input {
    Capture {producer:super::super::NativeProducer,storage:AccountStorageObservation},
    Choices {origin:CreationOrigin,deadline:Instant},
    Preview {origin:CreationOrigin,intent:GroupPreviewCreateParams,deadline:Instant},
    Create(CreationReview),
    Get(CreationAck),
}
impl Input {
    pub(crate) fn account(&self)->&str {match self {Self::Capture {producer,..}=>producer.account(),Self::Choices {origin,..}|Self::Preview {origin,..}=>origin.account_id(),Self::Create(v)=>v.origin.account_id(),Self::Get(v)=>v.origin.account_id()}}
    pub(crate) fn plugin(&self)->&str {
        match self {Self::Capture {producer,..}=>producer.plugin(),Self::Choices {origin,..}|Self::Preview {origin,..}=>origin.producer.plugin(),Self::Create(v)=>v.origin.producer.plugin(),Self::Get(v)=>v.origin.producer.plugin()}
    }
    pub(crate) fn choices(origin:&CreationOrigin,deadline:Instant)->Self {Self::Choices {origin:origin.detached(),deadline}}
    pub(crate) fn preview(origin:&CreationOrigin,intent:GroupPreviewCreateParams,deadline:Instant)->Self {Self::Preview {origin:origin.detached(),intent,deadline}}
}
pub(crate) enum Output { Origin(Box<CreationOrigin>),Choices(Vec<CreationCandidate>),Preview(Box<CreationReview>),Create(Box<CreationOutcome>),Get(Box<NewGroupObservation>) }
pub(crate) struct Call {
    pub input: Input,
    pub cancel: CancellationToken,
    pub actual: Option<CreationWorkOwner>,
    pub reply: oneshot::Sender<Result<Output,HostError>>,
}
struct Work {
    input: Option<Input>,
    actual: Option<CreationWorkOwner>,
    reply: Option<oneshot::Sender<Result<Output,HostError>>>,
}
pub(super) struct Record {
    connection: Arc<Conn>,
    id: i64,
    method: &'static str,
    cancel: CancellationToken,
    deadline: Instant,
    finished: CancellationToken,
    published: AtomicBool,
    work: Mutex<Work>,
}
impl Record {
    fn lock(&self)->std::sync::MutexGuard<'_,Work> {self.work.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
    pub(super) fn cancel(&self) {
        self.cancel.cancel();
        if let Some(reply)=self.lock().reply.take() {let _=reply.send(Err(unavailable()));}
    }
    pub(super) fn process_exited(&self) {self.cancel();self.finish(None);}
    fn finish(&self,raw:Option<&str>) {
        let (input,actual,reply)={let mut work=self.lock();
            let Some(input)=work.input.take() else {return;};
            (input,work.actual.take(),work.reply.take())};
        // raw=Some ONLY comes from strict original live/late correlation below.
        let result=raw.ok_or_else(unavailable).and_then(|raw| {
            if !self.published.load(Ordering::Acquire) || self.cancel.is_cancelled() || Instant::now()>=self.deadline {return Err(unavailable());}
            let (origin,_,_)=request(&input)?;
            if !origin.current(&self.connection) {return Err(unavailable());}
            let fields=photo_raw::members(raw.as_bytes()).ok_or_else(unavailable)?;
            let get=|key:&str| fields.iter().find(|(k,_)|k==key).map(|(_,v)|*v);
            let actual=actual.ok_or_else(unavailable)?;
            if let Some(error)=get("error") {
                if self.method=="group.create" && let Some(refusal)=group_create::match_refusal_response(raw,MESSAGE) {
                    return Ok(Output::Create(Box::new(CreationOutcome::Refused(SettledCreationRefusal {
                        _wire_id:self.id,_method:self.method,origin:origin.detached(),basis:refusal.error.data.group_create.basis,deadline:self.deadline,_actual:actual,
                    }))));
                }
                return Err(HostError::rpc(serde_json::from_slice::<ErrorObject>(error)?));
            }
            let body=get("result").ok_or_else(unavailable)?;
            match input {
                Input::Choices {origin,..}=>Ok(Output::Choices(choices(body,&origin.self_id).ok_or_else(unavailable)?)),
                Input::Preview {origin,intent,deadline}=>{
                    let native=group_create::decode_preview_result(std::str::from_utf8(body).map_err(|_|unavailable())?)?;
                    native.validate_intent(&intent).map_err(|_|unavailable())?;
                    Ok(Output::Preview(Box::new(CreationReview {origin,intent,native,read_id:self.id,deadline})))
                },
                Input::Create(review)=>{
                    let value:Value=serde_json::from_slice(body)?;
                    let chat_id=value["chat_id"].as_str().ok_or_else(unavailable)?.to_owned();
                    Ok(Output::Create(Box::new(CreationOutcome::Acknowledged(CreationAck {_wire_id:self.id,origin:review.origin,chat_id,title:review.intent.title,selected_user:review.intent.user_id,ttl:review.native.auto_delete_seconds.ok_or_else(unavailable)?,deadline:self.deadline,actual,thread:None}))))
                },
                Input::Get(ack)=>{
                    let value:Value=serde_json::from_slice(body)?;
                    let mut conversation:ch_protocol::dto::Conversation=serde_json::from_value(value["conversation"].clone())?;
                    if conversation.id!=ack.chat_id || conversation.kind.as_str()!="group" || conversation.title.as_deref()!=Some(ack.title.as_str()) {return Err(unavailable());}
                    // Do not ingest a draft, unread/read state effect, nested service
                    // message or bearer link from a creation confirmation.
                    if conversation.draft.is_some() || conversation.about.as_ref().is_some_and(|v|!v.is_empty())
                        || conversation.avatar_path.is_some() || conversation.peer_user_id.is_some() || conversation.parent_chat_id.is_some() || conversation.username.is_some()
                        || conversation.is_forum!=Some(false) || conversation.is_self_chat==Some(true) || conversation.member_count!=Some(2)
                        {return Err(unavailable());}
                    if ack.origin.uses_cached_choices() {
                        let evidence = conversation.ext.as_ref().and_then(|ext| ext.get("max"))
                            .and_then(|fields| fields.get("group_create_members"));
                        if evidence != Some(&serde_json::json!([ack.origin.self_id, ack.selected_user])) {
                            return Err(unavailable());
                        }
                    } else if conversation.auto_delete_seconds != Some(ack.ttl as u64) {
                        return Err(unavailable());
                    }
                    conversation.ext=None;
                    Ok(Output::Get(Box::new(NewGroupObservation {_create_wire_id:ack._wire_id,_read_wire_id:self.id,origin:ack.origin,conversation,deadline:self.deadline,actual,cancel:self.cancel.clone(),thread:ack.thread.ok_or_else(unavailable)?})))
                },
                Input::Capture {..}=>Err(unavailable()),
            }
        });
        self.connection.creations().remove(&self.id);
        self.finished.cancel();
        if let Some(reply)=reply {let _=reply.send(result);}
        // Last actual guard drops only here or travels with the sealed final
        // result to the targeted read/owned writer. Generic errors cannot mint proof.
    }
}
fn unavailable()->HostError {HostError::code(ErrorCode::Unavailable,"original group creation unavailable")}

fn request(input:&Input)->Result<(&CreationOrigin,Instant,Value),HostError> {
    match input {
        Input::Choices {origin,deadline} if !origin.uses_cached_choices()=>Ok((origin,*deadline,serde_json::json!({"account_id":origin.account_id()}))),
        Input::Preview {origin,intent,deadline}=>{
            intent.validate().map_err(|_|unavailable())?;
            if intent.account_id!=origin.account_id() || !positive(&intent.user_id) || intent.user_id==origin.self_id {return Err(unavailable());}
            Ok((origin,*deadline,serde_json::to_value(intent)?))
        },
        Input::Create(review)=>{
            if !review.native.can_create {return Err(unavailable());}
            let mut params=serde_json::json!({"account_id":review.origin.account_id(),"title":review.intent.title,"user_ids":[review.intent.user_id],"kind":"group"});
            if review.origin.uses_cached_choices() {
                params["x-max-create-review-id"] = serde_json::json!(review.read_id);
            }
            Ok((&review.origin,review.deadline,params))
        },
        Input::Get(ack)=>{
            let mut params=serde_json::json!({"account_id":ack.origin.account_id(),"chat_id":ack.chat_id});
            if ack.origin.uses_cached_choices() {
                params["x-max-created-group-member"] = serde_json::json!(ack.selected_user);
            }
            Ok((&ack.origin,ack.deadline,params))
        },
        Input::Capture {..}|Input::Choices {..}=>Err(unavailable()),
    }
}
fn positive(id:&str)->bool {id.parse::<i64>().is_ok_and(|n|n>0 && n.to_string()==id)}
fn safe_scalar(label:&str)->bool {
    label.len()<=32768 && !label.chars().any(|c|c.is_control() || matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
fn safe_label(label:&str)->bool {!label.trim().is_empty() && safe_scalar(label)}
fn choices(body:&[u8],self_id:&str)->Option<Vec<CreationCandidate>> {
    let result:ch_protocol::methods::ContactsListResult=serde_json::from_slice(body).ok()?;
    if body.len()>1024*1024 || result.contacts.len()>256 || result.next_cursor.is_some() {return None;}
    let mut seen=std::collections::BTreeSet::new();let mut out=Vec::new();
    // Validate the ENTIRE bounded list before projecting eligible contacts.
    for c in &result.contacts {
        if !positive(&c.id) || !seen.insert(&c.id) {return None;}
        for field in [&c.display_name,&c.first_name,&c.last_name,&c.username,&c.phone,&c.avatar_path,&c.bio].into_iter().flatten() {
            if !safe_scalar(field) {return None;}
        }
    }
    for c in result.contacts {
        if c.id==self_id || c.is_contact!=Some(true) || c.is_bot!=Some(false) || c.is_deleted!=Some(false) {continue;}
        let label=c.display_name.or_else(|| {
            let label=[c.first_name.unwrap_or_default(),c.last_name.unwrap_or_default()].join(" ");
            (!label.trim().is_empty()).then_some(label)
        })?;
        if !safe_label(&label) {return None;}
        if c.username.as_ref().is_some_and(|v|!safe_label(v) || v.len()>256) {return None;}
        out.push(CreationCandidate {user_id:c.id,label,username:c.username});
    }
    Some(out)
}
fn marked_chat(id:&str)->bool {id.strip_prefix('-').is_some_and(positive)}

pub(super) fn publish(supervisor:&Supervisor,conn:&Arc<Conn>,call:Call) {
    let Call {input,cancel,actual,reply}=call;
    if let Input::Capture {producer,storage}=input {
        let captured=(|| {
            let support=Support::capture(supervisor,conn).ok_or_else(unavailable)?;
            let self_id=storage.owner().me_user_id.clone().filter(|id|positive(id)).ok_or_else(unavailable)?;
            let origin=CreationOrigin {connection:Arc::downgrade(conn),producer,storage,self_id,support};
            if !origin.current(conn) {return Err(unavailable());}
            Ok(Output::Origin(Box::new(origin)))
        })();let _=reply.send(captured);return;
    }
    let prepared=(|| {
        let (origin,deadline,params)=request(&input)?;
        if actual.is_none() || cancel.is_cancelled() || Instant::now()>=deadline || !origin.current(conn)
            || Support::capture(supervisor,conn).as_ref()!=Some(&origin.support) || conn.leaves().len() + conn.own_profiles().len() + conn.pinned_orders().len() + conn.folder_rule_jobs().len() + conn.sign_out_jobs().len() + conn.profile_photos().len()+conn.creations().len()+conn.joins().len()+conn.clears().len()>=4 {return Err(unavailable());}
        let method=match &input {Input::Choices {..}=>METHODS[0],Input::Preview {..}=>METHODS[1],Input::Create(_)=>METHODS[2],Input::Get(_)=>METHODS[3],_=>return Err(unavailable())};
        let id=NEXT_REQUEST_ID.fetch_add(1,Ordering::Relaxed);
        if id<=0 {return Err(unavailable());}
        let timeout=supervisor.config.request_timeout(method).min(deadline.saturating_duration_since(Instant::now()));
        let frame=encode(&Request::new(id,method,params))?;
        Ok((id,method,deadline,timeout,frame))
    })();
    let (id,method,deadline,timeout,frame)=match prepared {Ok(v)=>v,Err(error)=>{let _=reply.send(Err(error));return;}};
    let record=Arc::new(Record {connection:conn.clone(),id,method,cancel:cancel.clone(),deadline,finished:CancellationToken::new(),published:AtomicBool::new(false),work:Mutex::new(Work {input:Some(input),actual,reply:Some(reply)})});
    let (tx,_)=oneshot::channel();
    let mut pending=conn.pending();
    conn.creations().insert(id,record.clone());
    pending.insert(id,Pending {owner:PendingOwner::default(),kind:PendingKind::Creation(record.clone()),method,deadline:Instant::now()+timeout,timeout,reply:tx,_done:None});
    if cancel.is_cancelled() || Instant::now()>=deadline || !conn.send_frame(frame) {
        pending.remove(&id);drop(pending);record.cancel();record.finish(None);return;
    }
    record.published.store(true,Ordering::Release);
    drop(pending);
    tokio::spawn(async move {
        tokio::select! {_=cancel.cancelled()=>{},_=record.finished.cancelled()=>return}
        record.cancel();record.connection.send_cancel(id);
    });
}

/// Capture capabilities from the genuine pending initialize's ORIGINAL bytes.
/// These flags are declarations; Native must bind them to its real handlers.
pub(super) fn observe_initialize(conn:&Conn,raw:&[u8]) {
    let valid=(|| {
        let fields=photo_raw::members(raw)?;
        let get=|key:&str|fields.iter().find(|(k,_)|k==key).map(|(_,v)|*v);
        let id=serde_json::from_slice::<i64>(get("id")?).ok()?;
        if !matches!(conn.pending().get(&id).map(|p|&p.kind),Some(PendingKind::Initialize)) || !photo_raw::unique(raw) || fields.len()!=3
            || serde_json::from_slice::<String>(get("jsonrpc")?).ok()?.as_str()!="2.0" {return None;}
        let result:Value=serde_json::from_slice(get("result")?).ok()?;
        let api=result.get("api_version")?.as_str()?;
        let caps:ch_protocol::Capabilities=serde_json::from_value(result.get("capabilities")?.clone()).ok()?;
        profile_supported(&conn.plugin_id,api,&caps).then_some(())
    })().is_some();
    if valid {conn.creation_support_raw.store(true,Ordering::Release);}
}

/// All tracked live AND late response IDs are resolved here before Value. A
/// malformed correlated frame permanently vetoes adoption but cannot settle work.
pub(super) fn observe_response(conn:&Arc<Conn>,raw:&[u8])->bool {
    let Some(fields)=photo_raw::members(raw) else {return false;};
    let records:Vec<_>={let work=conn.creations();let mut ids=std::collections::BTreeSet::new();
        fields.iter().filter(|(k,_)|k=="id").filter_map(|(_,v)|photo_raw::id_candidate(v))
            .filter(|id|ids.insert(*id)).filter_map(|id|work.get(&id).cloned()).collect()};
    if clear_history::independent_request(raw,&fields) {return false;}
    for record in &records {observe_record(conn,raw,&fields,record);}
    !records.is_empty()
}
fn observe_record(conn:&Arc<Conn>,raw:&[u8],fields:&[(String,&[u8])],record:&Arc<Record>) {
    let valid=(|| {
        if !photo_raw::unique(raw) || fields.len()!=3 {return None;}
        let get=|key:&str|fields.iter().find(|(k,_)|k==key).map(|(_,v)|*v);
        if serde_json::from_slice::<String>(get("jsonrpc")?).ok()?.as_str()!="2.0" || serde_json::from_slice::<i64>(get("id")?).ok()?!=record.id {return None;}
        if let Some(error)=get("error") {
            if raw.len()>group_create::MAX_REFUSAL_FRAME_BYTES || error.len()>group_create::MAX_REFUSAL_ERROR_BYTES {return None;}
            let members=photo_raw::members(error)?;
            if members.len()!=3 || members.iter().any(|(k,_)|!matches!(k.as_str(),"code"|"message"|"data")) {return None;}
            let numeric=serde_json::from_slice::<i64>(members.iter().find(|(k,_)|k=="code")?.1).ok()?;
            serde_json::from_slice::<String>(members.iter().find(|(k,_)|k=="message")?.1).ok()?;
            // Generic ErrorObject deliberately accepts absent/null data and
            // unknown-code fallback globally. Neither can settle this tracked
            // original work: require the actual structured code and exact pair.
            let data=photo_raw::members(members.iter().find(|(k,_)|k=="data")?.1)?;
            let code=serde_json::from_slice::<ErrorCode>(data.iter().find(|(k,_)|k=="code")?.1).ok()?;
            if !code.is_known() || numeric!=code.numeric() {return None;}
            serde_json::from_slice::<ErrorObject>(error).ok()?;
            let has_detail=data.iter().any(|(k,_)|k=="group_create");
            if has_detail && (record.method!="group.create" || group_create::match_refusal_response(std::str::from_utf8(raw).ok()?,MESSAGE).is_none()) {return None;}
        } else {
            let body=get("result")?;
            match record.method {
                "group.preview_create"=>{group_create::decode_preview_response(std::str::from_utf8(raw).ok()?).ok()?;},
                "group.create"=>{
                    if raw.len()>4096 || body.len()>1024 {return None;}
                    let m=photo_raw::members(body)?;
                    if m.len()!=1 || m[0].0!="chat_id" || !marked_chat(&serde_json::from_slice::<String>(m[0].1).ok()?) {return None;}
                },
                "contacts.list"=>{
                    if body.len()>1024*1024 || raw.len()>1024*1024+4096 {return None;}
                    let v:Value=serde_json::from_slice(body).ok()?;
                    let contacts=v.get("contacts")?.as_array()?;
                    if contacts.len()>256 || v.get("next_cursor").is_some_and(|v|!v.is_null()) {return None;}
                    for c in contacts {serde_json::from_value::<ch_protocol::dto::Contact>(c.clone()).ok()?;}
                    let work=record.lock();
                    let Some(Input::Choices {origin,..})=work.input.as_ref() else {return None;};
                    choices(body,&origin.self_id)?;
                },
                "chats.get"=>{
                    if body.len()>1024*1024 || raw.len()>1024*1024+4096 {return None;}
                    let m=photo_raw::members(body)?;
                    if m.len()!=1 || m[0].0!="conversation" {return None;}
                    serde_json::from_slice::<ch_protocol::dto::Conversation>(m[0].1).ok()?;
                },
                _=>return None,
            }
        }
        Some(())
    })().is_some();
    let pending=conn.pending().remove(&record.id);
    let correlated=record.published.load(Ordering::Acquire) && pending.as_ref().is_none_or(|pending|
        pending.method==record.method && matches!(&pending.kind,PendingKind::Creation(actual) if Arc::ptr_eq(actual,record)));
    if !correlated {record.cancel();return;}
    if valid {record.finish(std::str::from_utf8(raw).ok());}
    else {record.cancel();conn.send_cancel(record.id);}
}

#[cfg(test)]
#[path="creation_tests.rs"]
mod tests;
