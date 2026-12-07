//! Original account-scoped ADR0070 transport. No JSON value can construct these
//! ownership objects. Human waits retain metadata only; actual work is retained
//! by the original Conn independently of its Pending entry and outer waiter.
#![allow(missing_docs)]
use super::*;
use ch_protocol::group_join::{self, GroupPreviewJoinByLinkParams, GroupPreviewJoinByLinkResult};
use crate::runtime::AccountStorageObservation;

pub type JoinWorkOwner = Arc<dyn Send + Sync>;

const METHODS: [&str; 3] = ["group.preview_join_by_link", "group.join_by_link", "chats.get"];

pub struct JoinOrigin {
    connection: std::sync::Weak<Conn>,
    producer: super::super::NativeProducer,
    storage: AccountStorageObservation,
    self_id: String,
    support: Support,
}
impl JoinOrigin {
    pub fn account_id(&self) -> &str { self.producer.account() }
    pub fn self_id(&self) -> &str { &self.self_id }
    pub fn storage(&self) -> &AccountStorageObservation { &self.storage }
    fn max_profile(&self)->bool {self.producer.plugin()=="max"}
    fn detached(&self) -> Self {
        Self {connection:self.connection.clone(),producer:self.producer.clone(),storage:self.storage.clone(),self_id:self.self_id.clone(),support:self.support.clone()}
    }
    pub(crate) fn live(&self) -> bool {self.connection.upgrade().is_some_and(|conn|self.current(&conn))}
    fn current(&self,conn:&Conn)->bool {
        self.producer.live() && !self.storage.is_revoked() && self.producer.same_connection(&conn.producer)
            && conn.initialized.load(Ordering::Acquire)
            && conn.join_support_raw.load(Ordering::Acquire)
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
pub struct JoinReview {
    origin: JoinOrigin,
    intent: GroupPreviewJoinByLinkParams,
    native: GroupPreviewJoinByLinkResult,
    pub(crate) deadline: Instant,
}
impl JoinReview {
    pub fn preview(&self)->&GroupPreviewJoinByLinkResult {&self.native}
    pub fn expires_at(&self)->Instant {self.deadline}
    pub fn origin(&self)->&JoinOrigin {&self.origin}
}

/// Private correlated evidence, intentionally neither Clone nor Serialize nor a
/// HostError variant. Only an actual original raw error response can mint it.
pub struct SettledJoinRefusal {
    _wire_id: i64,
    _method: &'static str,
    origin: JoinOrigin,
    basis: String,
    deadline: Instant,
    _actual: JoinWorkOwner,
}
impl SettledJoinRefusal {
    pub fn basis(&self)->&str {&self.basis}
    pub fn origin(&self)->&JoinOrigin {&self.origin}
    pub fn expires_at(&self)->Instant {self.deadline}
}
pub enum JoinOutcome { Acknowledged(JoinAck), ApprovalRequested(JoinRequestAck), Refused(SettledJoinRefusal) }

/// A confirmed MAX approval request cannot authorize a joined-chat read or Open.
pub struct JoinRequestAck {
    origin: JoinOrigin,
    deadline: Instant,
    _actual: JoinWorkOwner,
}
impl JoinRequestAck {
    pub fn origin(&self)->&JoinOrigin {&self.origin}
    pub fn expires_at(&self)->Instant {self.deadline}
}

/// Genuine original Native ACK, not yet a persisted local thread.
pub struct JoinAck {
    _wire_id: i64,
    origin: JoinOrigin,
    chat_id: String,
    title: String,
    about: String,
    kind: String,
    deadline: Instant,
    pub(crate) actual: JoinWorkOwner,
    pub(crate) thread: Option<JoinWorkOwner>,
}
impl JoinAck {
    pub fn chat_id(&self)->&str {&self.chat_id}
    pub fn origin(&self)->&JoinOrigin {&self.origin}
    pub fn expires_at(&self)->Instant {self.deadline}
}

/// One genuine targeted ordinary Conversation received after the original ACK.
/// Only Core's conditional writer consumes it; no caller DTO/ID constructor.
pub struct JoinedGroupObservation {
    _join_wire_id: i64,
    _read_wire_id: i64,
    pub(crate) origin: JoinOrigin,
    pub(crate) conversation: ch_protocol::dto::Conversation,
    pub(crate) deadline: Instant,
    pub(crate) actual: JoinWorkOwner,
    pub(crate) cancel: CancellationToken,
    pub(crate) thread: JoinWorkOwner,
}
impl JoinedGroupObservation {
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
    methods: [ch_protocol::MethodInfo;3],
}
impl Support {
    fn capture(supervisor:&Supervisor,conn:&Conn)->Option<Self> {
        if !conn.initialized.load(Ordering::Acquire) || !conn.join_support_raw.load(Ordering::Acquire) {return None;}
        let manifest=supervisor.info.manifest.as_ref()?;
        let PluginState::Running {api_version,plugin_version,capabilities}=supervisor.registry.plugin_state(&conn.plugin_id)? else {return None;};
        if !group_join::declarations_supported_for(ch_protocol::API_VERSION,&manifest.api_version,&capabilities,&METHODS,&conn.plugin_id)
            || !group_join::declarations_supported_for(ch_protocol::API_VERSION,&api_version,&capabilities,&METHODS,&conn.plugin_id) {return None;}
        let methods=[*ch_protocol::method(METHODS[0])?,*ch_protocol::method(METHODS[1])?,*ch_protocol::method(METHODS[2])?];
        for (m,cap,schema) in methods.iter().zip(["group.join_by_link.preview","group.join_by_link","chat.get"]).map(|(m,c)|(m,c,if m.name=="chats.get" {"chats.json"} else {"groups.json"})) {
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

pub(crate) enum Input {
    Capture {producer:super::super::NativeProducer,storage:AccountStorageObservation},
    Preview {origin:JoinOrigin,intent:GroupPreviewJoinByLinkParams,deadline:Instant},
    Join(JoinReview),
    Get(JoinAck),
}
impl Input {
    pub(crate) fn account(&self)->&str {match self {Self::Capture {producer,..}=>producer.account(),Self::Preview {origin,..}=>origin.account_id(),Self::Join(v)=>v.origin.account_id(),Self::Get(v)=>v.origin.account_id()}}
    pub(crate) fn plugin(&self)->&str {
        match self {Self::Capture {producer,..}=>producer.plugin(),Self::Preview {origin,..}=>origin.producer.plugin(),Self::Join(v)=>v.origin.producer.plugin(),Self::Get(v)=>v.origin.producer.plugin()}
    }
    pub(crate) fn preview(origin:&JoinOrigin,intent:GroupPreviewJoinByLinkParams,deadline:Instant)->Self {Self::Preview {origin:origin.detached(),intent,deadline}}
}
pub(crate) enum Output { Origin(Box<JoinOrigin>),Preview(Box<JoinReview>),Join(Box<JoinOutcome>),Get(Box<JoinedGroupObservation>) }
pub(crate) struct Call {
    pub input: Input,
    pub cancel: CancellationToken,
    pub actual: Option<JoinWorkOwner>,
    pub reply: oneshot::Sender<Result<Output,HostError>>,
}
struct Work {
    input: Option<Input>,
    actual: Option<JoinWorkOwner>,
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
    retained: AtomicBool,
    work: Mutex<Work>,
}
impl Record {
    fn lock(&self)->std::sync::MutexGuard<'_,Work> {self.work.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
    pub(super) fn cancel(&self) {
        self.cancel.cancel();
        if let Some(reply)=self.lock().reply.take() {let _=reply.send(Err(unavailable()));}
    }
    /// Runs before EVERY actual poll that may publish byte zero, including
    /// retries after Pending. Admission alone is never publication evidence.
    fn admit_publication(&self)->bool {
        let live={let work=self.lock();
            !self.cancel.is_cancelled() && Instant::now()<self.deadline
                && work.input.as_ref().is_some_and(|input|request(input).is_ok_and(|(origin,_,_)|origin.current(&self.connection)))};
        let mut pending=self.connection.pending();
        let same=pending.get(&self.id).is_some_and(|p|p.method==self.method
            && matches!(&p.kind,PendingKind::Join(record) if std::ptr::eq(record.as_ref(),self)));
        if live && same && !self.cancel.is_cancelled() && Instant::now()<self.deadline {
            return true;
        }
        if same {pending.remove(&self.id);}
        drop(pending);self.cancel();self.finish(None);false
    }
    pub(super) fn retain(&self) {self.retained.store(true,Ordering::Release);self.cancel();}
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
                if self.method=="group.join_by_link" && !origin.max_profile() && let Some(refusal)=group_join::match_refusal_response(raw) {
                    return Ok(Output::Join(Box::new(JoinOutcome::Refused(SettledJoinRefusal {
                        _wire_id:self.id,_method:self.method,origin:origin.detached(),basis:refusal.error.data.group_join.basis,deadline:self.deadline,_actual:actual,
                    }))));
                }
                let code=serde_json::from_slice::<ErrorObject>(error).map_err(|_|unavailable())?.code();
                return Err(HostError::code(code,"original group join failed"));
            }
            let body=get("result").ok_or_else(unavailable)?;
            match input {
                Input::Preview {origin,intent,deadline}=>{
                    let native=group_join::decode_preview_result(std::str::from_utf8(body).map_err(|_|unavailable())?).map_err(|_|unavailable())?;
                    if native.kind.as_deref().is_some_and(|kind|origin.max_profile()!=(kind=="basicGroup"||kind=="broadcast")) {return Err(unavailable());}
                    Ok(Output::Preview(Box::new(JoinReview {origin,intent,native,deadline})))
                },
                Input::Join(review)=>{
                    let body=std::str::from_utf8(body).map_err(|_|unavailable())?;
                    let (chat_id,pending)=if review.origin.max_profile() {
                        let result=group_join::decode_max_result(body).map_err(|_|unavailable())?;
                        (result.chat_id,result.pending)
                    }else{
                        let result=group_join::decode_profile_result(body).map_err(|_|unavailable())?;
                        (result.chat_id,false)
                    };
                    if review.native.chat_id.as_deref()!=Some(chat_id.as_str()) {return Err(unavailable());}
                    if pending {
                        return Ok(Output::Join(Box::new(JoinOutcome::ApprovalRequested(JoinRequestAck {origin:review.origin,deadline:self.deadline,_actual:actual}))));
                    }
                    let ack=JoinAck {_wire_id:self.id,origin:review.origin,chat_id,title:review.native.title.ok_or_else(unavailable)?,about:review.native.about.ok_or_else(unavailable)?,kind:review.native.kind.ok_or_else(unavailable)?,deadline:self.deadline,actual,thread:None};
                    Ok(Output::Join(Box::new(JoinOutcome::Acknowledged(ack))))
                },
                Input::Get(ack)=>{
                    let mut conversation=canonical_conversation(body,&ack).ok_or_else(unavailable)?;
                    // Full's exported invite must never enter ordinary storage or
                    // the bus. No raw ext is projected across this sealed API.
                    conversation.ext=None;
                    Ok(Output::Get(Box::new(JoinedGroupObservation {_join_wire_id:ack._wire_id,_read_wire_id:self.id,origin:ack.origin,conversation,deadline:self.deadline,actual,cancel:self.cancel.clone(),thread:ack.thread.ok_or_else(unavailable)?})))
                },
                Input::Capture {..}=>Err(unavailable()),
            }
        });
        self.connection.joins().remove(&self.id);
        self.finished.cancel();
        if let Some(reply)=reply {let _=reply.send(result);}
        // Last actual guard drops only here or travels with the sealed final
        // result to the targeted read/owned writer. Generic errors cannot mint proof.
    }
}
impl FramePublication for Record {
    fn admit(&self)->bool {self.admit_publication()}
    fn published(&self) {self.published.store(true,Ordering::Release);}
}
fn unavailable()->HostError {HostError::code(ErrorCode::Unavailable,"original group join unavailable")}

fn request(input:&Input)->Result<(&JoinOrigin,Instant,Value),HostError> {
    match input {
        Input::Preview {origin,intent,deadline}=>{
            intent.validate().map_err(|_|unavailable())?;
            if intent.account_id!=origin.account_id() || origin.max_profile()!=group_join::max_invite_link(&intent.link) {return Err(unavailable());}
            Ok((origin,*deadline,serde_json::to_value(intent).map_err(|_|unavailable())?))
        },
        Input::Join(review)=>{
            if !review.native.can_join {return Err(unavailable());}
            Ok((&review.origin,review.deadline,serde_json::json!({"account_id":review.origin.account_id(),"link":review.intent.link})))
        },
        Input::Get(ack)=>Ok((&ack.origin,ack.deadline,serde_json::json!({"account_id":ack.origin.account_id(),"chat_id":ack.chat_id}))),
        Input::Capture {..}=>Err(unavailable()),
    }
}
fn positive(id:&str)->bool {id.parse::<i64>().is_ok_and(|n|n>0 && n.to_string()==id)}
fn safe_scalar(label:&str)->bool {
    label.len()<=32768 && !label.chars().any(|c|c.is_control() || matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
fn canonical_conversation(body:&[u8],ack:&JoinAck)->Option<ch_protocol::dto::Conversation> {
    let fields=photo_raw::members(body)?;
    if body.len()>1024*1024 || fields.len()!=1 || fields[0].0!="conversation" {return None;}
    let c:ch_protocol::dto::Conversation=serde_json::from_slice(fields[0].1).ok()?;
    let ordinary=if ack.kind=="broadcast" {"channel"} else {"group"};
    if c.id!=ack.chat_id || c.kind.as_str()!=ordinary || c.title.as_deref()!=Some(ack.title.as_str())
        || c.about.as_deref()!=Some(ack.about.as_str()) || c.is_forum==Some(true)
        || c.username.is_some() || c.parent_chat_id.is_some() || c.peer_user_id.is_some()
        || c.is_self_chat==Some(true) || c.draft.is_some() || c.avatar_path.is_some() {return None;}
    let ext=c.ext.as_ref()?;
    let source=ext.get(if ack.origin.max_profile() {"max"} else {"telegram"})?;
    let meta=source.get("group_metadata")?;
    if meta.get("kind")?.as_str()? != ack.kind
        || !meta.get("can_edit_title")?.is_boolean() || !meta.get("can_edit_about")?.is_boolean()
        || if ack.origin.max_profile() {source.get("group_join_member")?.as_str()?!=ack.origin.self_id()}
            else {c.is_forum!=Some(false) || c.is_scam!=Some(false) || c.is_restricted!=Some(false)} {return None;}
    if !safe_scalar(c.title.as_deref()?) || !safe_scalar(c.about.as_deref()?) {return None;}
    Some(c)
}

pub(super) fn publish(supervisor:&Supervisor,conn:&Arc<Conn>,call:Call) {
    let Call {input,cancel,actual,reply}=call;
    if let Input::Capture {producer,storage}=input {
        let captured=(|| {
            let support=Support::capture(supervisor,conn).ok_or_else(unavailable)?;
            let self_id=storage.owner().me_user_id.clone().filter(|id|positive(id)).ok_or_else(unavailable)?;
            let origin=JoinOrigin {connection:Arc::downgrade(conn),producer,storage,self_id,support};
            if !origin.current(conn) {return Err(unavailable());}
            Ok(Output::Origin(Box::new(origin)))
        })();let _=reply.send(captured);return;
    }
    let prepared=(|| {
        let (origin,deadline,params)=request(&input)?;
        if actual.is_none() || cancel.is_cancelled() || Instant::now()>=deadline || !origin.current(conn)
            || Support::capture(supervisor,conn).as_ref()!=Some(&origin.support) || conn.leaves().len() + conn.own_profiles().len() + conn.pinned_orders().len() + conn.folder_rule_jobs().len() + conn.sign_out_jobs().len() + conn.profile_photos().len()+conn.joins().len()+conn.creations().len()+conn.clears().len()>=4 {return Err(unavailable());}
        let method=match &input {Input::Preview {..}=>METHODS[0],Input::Join(_)=>METHODS[1],Input::Get(_)=>METHODS[2],_=>return Err(unavailable())};
        let id=NEXT_REQUEST_ID.fetch_add(1,Ordering::Relaxed);
        if id<=0 {return Err(unavailable());}
        let timeout=supervisor.config.request_timeout(method).min(deadline.saturating_duration_since(Instant::now()));
        let frame=encode(&Request::new(id,method,params)).map_err(|_|unavailable())?;
        Ok((id,method,deadline,timeout,frame))
    })();
    let (id,method,deadline,timeout,frame)=match prepared {Ok(v)=>v,Err(error)=>{let _=reply.send(Err(error));return;}};
    let Some(writer_owner)=actual.clone() else {let _=reply.send(Err(unavailable()));return;};
    let record=Arc::new(Record {connection:conn.clone(),id,method,cancel:cancel.clone(),deadline,finished:CancellationToken::new(),published:AtomicBool::new(false),retained:AtomicBool::new(false),work:Mutex::new(Work {input:Some(input),actual,reply:Some(reply)})});
    let (tx,_)=oneshot::channel();
    let mut pending=conn.pending();
    conn.joins().insert(id,record.clone());
    pending.insert(id,Pending {owner:PendingOwner::default(),kind:PendingKind::Join(record.clone()),method,deadline:Instant::now()+timeout,timeout,reply:tx,_done:None});
    if cancel.is_cancelled() || Instant::now()>=deadline || !conn.send_owned_frame(frame,writer_owner,record.clone()) {
        pending.remove(&id);drop(pending);record.cancel();record.finish(None);return;
    }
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
        group_join::declarations_supported_for(ch_protocol::API_VERSION,api,&caps,&METHODS,&conn.plugin_id).then_some(())
    })().is_some();
    if valid {conn.join_support_raw.store(true,Ordering::Release);}
}

/// Validate ALL original id candidates before any Value projection. Pure
/// opposite-direction requests are independent; mixed frames are completions.
pub(super) fn observe_response(conn:&Arc<Conn>,raw:&[u8])->bool {
    let Some(fields)=photo_raw::members(raw) else {return false;};
    let records:Vec<_>={let work=conn.joins();
        let mut ids=std::collections::BTreeSet::new();
        fields.iter().filter(|(k,_)|k=="id").filter_map(|(_,v)|photo_raw::id_candidate(v))
            .filter(|id|ids.insert(*id)).filter_map(|id|work.get(&id).cloned()).collect()};
    if clear_history::independent_request(raw,&fields) {return false;}
    for record in &records {
        let valid=valid_response(raw,&fields,record);
        let mut pending=conn.pending();
        let same=pending.get(&record.id).is_some_and(|p|p.method==record.method
            && matches!(&p.kind,PendingKind::Join(actual) if Arc::ptr_eq(actual,record)));
        let correlated=record.published.load(Ordering::Acquire)
            && (same || (!pending.contains_key(&record.id) && record.retained.load(Ordering::Acquire)));
        if same {pending.remove(&record.id);record.retained.store(true,Ordering::Release);}
        drop(pending);
        if correlated && valid {record.finish(std::str::from_utf8(raw).ok());}
        else {record.retain();conn.send_cancel(record.id);}
    }
    !records.is_empty()
}
fn valid_response(raw:&[u8],fields:&[(String,&[u8])],record:&Record)->bool {
    (|| {
        if !photo_raw::unique(raw) || fields.len()!=3 {return None;}
        let get=|key:&str|fields.iter().find(|(k,_)|k==key).map(|(_,v)|*v);
        if serde_json::from_slice::<String>(get("jsonrpc")?).ok()?.as_str()!="2.0"
            || serde_json::from_slice::<i64>(get("id")?).ok()?!=record.id {return None;}
        if let Some(error)=get("error") {
            if raw.len()>group_join::MAX_REFUSAL_FRAME_BYTES || error.len()>group_join::MAX_REFUSAL_ERROR_BYTES {return None;}
            let members=photo_raw::members(error)?;
            let field=|key:&str|members.iter().find(|(k,_)|k==key).map(|(_,v)|*v);
            let numeric=serde_json::from_slice::<i64>(field("code")?).ok()?;
            let message=serde_json::from_slice::<String>(field("message")?).ok()?;
            if !safe_scalar(&message) {return None;}
            let data=photo_raw::members(field("data")?)?;
            let code=serde_json::from_slice::<ErrorCode>(data.iter().find(|(k,_)|k=="code")?.1).ok()?;
            if !code.is_known() || numeric!=code.numeric() {return None;}
            serde_json::from_slice::<ErrorObject>(error).ok()?;
            if data.iter().any(|(k,_)|k=="group_join") && (record.connection.plugin_id=="max" || record.method!="group.join_by_link"
                || group_join::match_refusal_response(std::str::from_utf8(raw).ok()?).is_none()) {return None;}
        } else {
            let body=get("result")?;
            match record.method {
                "group.preview_join_by_link"=>{group_join::decode_preview_response(std::str::from_utf8(raw).ok()?).ok()?;},
                "group.join_by_link"=>{
                    if record.connection.plugin_id=="max" {
                        if raw.len()>group_join::MAX_PREVIEW_FRAME_BYTES {return None;}
                        group_join::decode_max_result(std::str::from_utf8(body).ok()?).ok()?;
                    }else{group_join::decode_profile_response(std::str::from_utf8(raw).ok()?).ok()?;}
                },
                "chats.get"=>{
                    if raw.len()>1024*1024+4096 {return None;}
                    let work=record.lock();
                    let Some(Input::Get(ack))=work.input.as_ref() else {return None;};
                    canonical_conversation(body,ack)?;
                },
                _=>return None,
            }
        }
        Some(())
    })().is_some()
}

#[cfg(test)]
#[path="join_tests.rs"]
mod tests;
