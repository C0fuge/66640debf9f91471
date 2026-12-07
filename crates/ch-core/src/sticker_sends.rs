//! One durable local sticker intent, with a live one-use dispatch grant and no replay path.
use crate::{runtime::{Core,AccountStorageBinding,AccountStorageObservation},host::HostError,ingest::{Applied,Ingest}};
use ch_db::StickerSendRow;
use rusqlite::Connection;
use ch_protocol::{methods::{StickersSendParams,MessageResult},dto::{Message,Direction,MediaKind},ErrorCode};
use serde::{Serialize,Deserialize};
use serde_json::Value;
use std::{sync::{Arc,atomic::{AtomicBool,Ordering}},time::Instant};
use tokio_util::sync::CancellationToken;

/// Failure before a durable success receipt was established.
#[derive(Debug,thiserror::Error)]
pub enum Error {
    /// The original immutable intent or destination changed.
    #[error("sticker intent changed")] Conflict,
    /// Original authority or durable storage is unavailable.
    #[error("sticker admission unavailable")] Unavailable,
    /// A commit or dispatched operation may have completed.
    #[error("sticker outcome unknown")] Unknown,
    /// Typed storage failure; never interpreted as absence.
    #[error(transparent)] Db(#[from] ch_db::Error),
}
type Result<T> = std::result::Result<T,Error>;
fn conflict()->Error {Error::Conflict}
/// Exact safe five-field evidence. This is never a native permission or navigation handle.
#[derive(Clone,Serialize)]
#[serde(rename_all="camelCase")]
pub struct Receipt {
    /// Caller-local idempotence key.
    pub request_key:String,
    /// pending, queued, sending, sent, refused or unknown.
    pub status:String,
    /// Durable local32hex identity when actually known.
    pub send_id:Option<String>,
    /// Actual native ID only after a known committed sent result.
    pub message_id:Option<String>,
    /// Static safe failure classification only.
    pub error_code:Option<String>,
}
impl Receipt {
    /// Missing evidence, not proof that a send did not happen.
    pub fn unknown(key:&str)->Self {Self {request_key:key.into(),status:"unknown".into(),send_id:None,message_id:None,error_code:Some("outcomeUnknown".into())}}
    /// An actual reserved worker owns unresolved local admission.
    pub fn pending(key:&str)->Self {Self {request_key:key.into(),status:"pending".into(),send_id:None,message_id:None,error_code:None}}
    fn row(row:&StickerSendRow)->Self {Self {request_key:row.request_key.clone(),status:row.phase.clone(),send_id:Some(row.id.clone()),message_id:row.message_id.clone(),error_code:row.error_code.clone()}}
}
/// Complete caller-local identity; hashes are descriptive, never native grants.
#[derive(Clone)]
pub struct Identity {
    /// Exact account namespace.
    pub account:String,
    /// Local request key,1..64 ASCII alnum/_/-.
    pub key:String,
    /// Original opaque purpose context hash.
    pub proof:[u8;32],
    /// Complete immutable App intent hash.
    pub intent:[u8;32],
}
#[derive(Clone,Serialize,Deserialize,PartialEq)]
#[serde(deny_unknown_fields)]
struct Node {id:i64,birth:i64,remote:String}
#[derive(Clone,Serialize,Deserialize,PartialEq)]
#[serde(deny_unknown_fields)]
struct Reply {node:Node,sent:i64,sender:Option<String>,direction:String,topic:Option<String>}
/// Original existing destination incarnation, captured inside an original-owner SQL snapshot.
#[derive(Clone,Serialize,Deserialize,PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Target {chat:Node,kind:String,topic:Option<Node>,reply:Option<Reply>}
impl Target {
    /// Capture a genuine existing chat/topic and optional selected confirmed reply row.
    pub fn capture(conn:&Connection,owner:&AccountStorageObservation,chat:&str,topic:Option<&str>,reply:Option<(&str,i64)>)->Result<Self> {
        owner.check(conn).map_err(|_|conflict())?;
        let c=ch_db::get_conversation(conn,&owner.owner().account_id,chat)?.filter(|r|!r.is_gone&&r.can_post!=Some(false)).ok_or_else(conflict)?;
        let t=topic.map(|id|ch_db::get_topic(conn,c.id,id)).transpose()?.flatten();
        if topic.is_some()&&t.as_ref().is_none_or(|r|r.is_gone||r.closed) {return Err(conflict());}
        let reply=reply.map(|(id,row)|->Result<Reply>{let m=ch_db::get_message(conn,c.id,id)?.filter(|m|m.id==row&&m.topic_id.as_deref()==topic&&m.deleted_at.is_none()&&!m.is_scheduled&&!m.message_id.starts_with("local:")&&!matches!(m.delivery.as_deref(),Some("sending"|"failed"))).ok_or_else(conflict)?;
            Ok(Reply {node:Node{id:m.id,birth:m.created_at,remote:m.message_id},sent:m.sent_at,sender:m.sender_id,direction:m.direction,topic:m.topic_id})}).transpose()?;
        Ok(Self {chat:Node{id:c.id,birth:c.created_at,remote:c.chat_id},kind:c.kind.as_str().into(),topic:t.map(|t|Node{id:t.id,birth:t.created_at,remote:t.topic_id}),reply})
    }
    /// Revalidate the original captured destination at an immediate send boundary.
    pub fn check_destination(&self, conn: &Connection, account: &str) -> Result<()> {
        self.check(conn, account, true)
    }
    fn check(&self,conn:&Connection,account:&str,posting:bool)->Result<()> {
        let c=ch_db::get_conversation(conn,account,&self.chat.remote)?.ok_or_else(conflict)?;
        if c.id!=self.chat.id||c.created_at!=self.chat.birth||c.kind.as_str()!=self.kind||c.is_gone||(posting&&c.can_post==Some(false)) {return Err(conflict());}
        if let Some(t)=&self.topic {let r=ch_db::get_topic(conn,c.id,&t.remote)?.ok_or_else(conflict)?;
        if r.id!=t.id||r.created_at!=t.birth||r.is_gone||(posting&&r.closed){return Err(conflict());}}
        if let Some(r)=&self.reply {let m=ch_db::get_message(conn,c.id,&r.node.remote)?.ok_or_else(conflict)?;
            if m.id!=r.node.id||m.created_at!=r.node.birth||m.sent_at!=r.sent||m.direction!=r.direction||m.topic_id!=r.topic||r.sender.as_ref().is_some_and(|s|m.sender_id.as_ref()!=Some(s))||m.deleted_at.is_some()||m.is_scheduled||matches!(m.delivery.as_deref(),Some("sending"|"failed")){return Err(conflict());}}
        Ok(())
    }
    fn params(&self,account:&str,sticker:&str)->StickersSendParams {StickersSendParams {account_id:account.into(),chat_id:self.chat.remote.clone(),topic_id:self.topic.as_ref().map(|t|t.remote.clone()),reply_to:self.reply.as_ref().map(|r|ch_protocol::methods::ReplyTarget {message_id:r.node.remote.clone(),..Default::default()}),sticker_id:sticker.into(),..Default::default()}}
}
/// Original live authority. Only the actual App proof issuer supplies the captured predicate.
pub struct Authority {
    owner:AccountStorageObservation,target:Target,run:CancellationToken,
    stop:CancellationToken,expires:Instant,live:Arc<dyn Fn()->bool+Send+Sync>,params:StickersSendParams,
}
impl Authority {
    /// Bind an issued target/receipt to its original observation and live controls.
    /// Actual SQL/frame workers reacquire only this original owner binding, never a fresh owner.
    pub fn new(owner:AccountStorageObservation,target:Target,sticker:&str,stop:CancellationToken,expires:Instant,live:Arc<dyn Fn()->bool+Send+Sync>,run:CancellationToken)->Result<Arc<Self>> {
        if !ch_protocol::common::is_valid_id(sticker){return Err(conflict());}
        let params=target.params(&owner.owner().account_id,sticker);Ok(Arc::new(Self {owner,target,run,stop,expires,live,params}))
    }
    fn check(&self,conn:&Connection,fresh:bool)->Result<()> {
        if self.stop.is_cancelled()||self.run.is_cancelled()||!(self.live)()||(fresh&&Instant::now()>=self.expires){return Err(Error::Unavailable);}
        self.base(conn)?;
        if !ch_db::get_account(conn,&self.owner.owner().account_id)?.is_some_and(|r|r.enabled){return Err(conflict());}
        self.target.check(conn,&self.owner.owner().account_id,true)
    }
    fn base(&self,conn:&Connection)->Result<()> {self.owner.check(conn).map_err(|_|conflict())?;self.target.check(conn,&self.owner.owner().account_id,false)}
}
/// One new known committed admission; duplicate/cold receipts never contain this type.
pub struct Grant {authority:Arc<Authority>,row:StickerSendRow}
/// Known local admission and its optional one-use live grant.
pub struct Admission {
    /// Durable local evidence.
    pub receipt:Receipt,
    /// Present only for the actual fresh queued commit.
    pub grant:Option<Grant>,
}
fn exact(row:&StickerSendRow,id:&Identity)->Result<()> {if row.proof_hash!=id.proof||row.intent_hash!=id.intent {return Err(conflict());}Ok(())}
fn retained(conn:&Connection,id:&Identity)->Result<Option<StickerSendRow>> {
    let Some(row)=ch_db::get_sticker_send(conn,&id.account,&id.key)? else{return Ok(None);};exact(&row,id)?;
    let account=ch_db::get_account(conn,&id.account)?.ok_or_else(conflict)?;
        if account.plugin_id!=row.plugin_id||account.created_at!=row.account_created_at{return Err(conflict());}
    let target:Target=serde_json::from_str(&row.target_json).map_err(|_|conflict())?;target.check(conn,&id.account,false)?;Ok(Some(row))
}
/// Cold recovery uses FULL durability and never creates a dispatch grant.
pub async fn recover(core:&Core)->bool {matches!(core.managed_proofs().with_transaction(|full|ch_db::recover_sticker_sends(full.transaction())).await,Ok(Ok(())))}
/// Exact descriptive lookup, without fresh owner/run/receipt capture or any new dispatch.
pub async fn lookup(core:&Core,id:Identity)->Result<Receipt> {
    core.managed_proofs().with_transaction(move|full|retained(full.transaction(),&id).map(|row|row.as_ref().map_or_else(||Receipt::unknown(&id.key),Receipt::row))).await.map_err(|_|Error::Unknown)?
}
/// Commit one queued journal intent before minting an actual one-use live grant.
pub async fn admit(core:&Core,id:Identity,authority:Arc<Authority>)->Result<Admission> {
    let binding=core.accounts().storage_binding_for_observation(&authority.owner).await.map_err(|_|Error::Unavailable)?;
    let kept=authority.clone();let result=core.managed_proofs().with_transaction(move|full|->Result<(StickerSendRow,bool)> {
        let _binding=binding;let tx=full.transaction();
        let _send=full.ingest().ordinary_send_fence().send(&authority.owner.owner().account_id,&authority.params.chat_id)?;
        if let Some(row)=retained(tx,&id)? {return Ok((row,false));}
        if authority.owner.owner().account_id!=id.account {return Err(conflict());}authority.check(tx,true)?;
        let local:String=tx.query_row("SELECT lower(hex(randomblob(16)))",[],|r|r.get(0)).map_err(ch_db::Error::from)?;
        let now=ch_db::now_millis();let target_json=serde_json::to_string(&authority.target).map_err(|_|conflict())?;
        let row=StickerSendRow {id:local,account_id:id.account,request_key:id.key,proof_hash:id.proof.to_vec(),intent_hash:id.intent.to_vec(),plugin_id:authority.owner.owner().plugin_id.clone(),account_created_at:authority.owner.owner().created_at,target_json,phase:"queued".into(),message_id:None,error_code:None,created_at:now,updated_at:now};
        ch_db::insert_sticker_send(tx,&row)?;authority.check(tx,true)?;Ok((row,true))
    }).await.map_err(|_|Error::Unknown)??;
    Ok(Admission {receipt:Receipt::row(&result.0),grant:result.1.then(||Grant {authority:kept,row:result.0})})
}
/// Core-private one-use permission checked at the actual Host frame queue, never serialized.
pub(crate) struct StickerFramePermit {core:Arc<Core>,authority:Arc<Authority>,row:StickerSendRow,published:Arc<AtomicBool>,_binding:AccountStorageBinding,_send:Arc<crate::clear_history::SendLease>}
impl StickerFramePermit {
    pub(crate) fn params(&self)->&StickersSendParams {&self.authority.params}
    pub(crate) fn plugin(&self)->&str {&self.authority.owner.owner().plugin_id}
    pub(crate) fn publish(self,enqueue:impl FnOnce()->bool)->std::result::Result<bool,HostError> {
        let ing=self.core.ingest().shared_ingest();let ing=ing.lock().unwrap_or_else(|e|e.into_inner());
        let tx=ing.db().conn().unchecked_transaction().map_err(|_|HostError::ShuttingDown)?;
        let check=||->Result<()> {self.authority.check(&tx,true)?;let current=ch_db::get_sticker_send(&tx,&self.row.account_id,&self.row.request_key)?.ok_or_else(conflict)?;
            if current.id!=self.row.id||current.phase!="sending"||current.intent_hash!=self.row.intent_hash{return Err(conflict());}Ok(())};
        check().map_err(|_|HostError::code(ErrorCode::Cancelled,"original sticker authority changed before dispatch"))?;
        let queued=enqueue();
        if queued{self.published.store(true,Ordering::SeqCst);}Ok(queued)
    }
}
fn native_unknown(error:&HostError)->bool {
    let HostError::Rpc(e)=error else{return false;};
    e.data.as_ref().is_some_and(|d|d.reason.as_deref()==Some("outcome_unknown")||d.extra.get("outcome").and_then(Value::as_str)==Some("unknown")||d.extra.get("outcome_unknown").and_then(Value::as_bool)==Some(true)||d.extra.get("outcomeUnknown").and_then(Value::as_bool)==Some(true))
}
fn definite(error:&HostError)->bool {
    if native_unknown(error){return false;}
    let HostError::Rpc(e)=error else{return false;};
    matches!(e.code(),ErrorCode::InvalidParams|ErrorCode::InvalidRequest|ErrorCode::NotFound|ErrorCode::UnknownAccount|ErrorCode::MethodNotFound|ErrorCode::NotSupported|ErrorCode::AuthRequired|ErrorCode::Forbidden)
}
fn message(authority:&Authority,value:Value)->Result<Message> {
    if serde_json::to_vec(&value).map_err(|_|Error::Unknown)?.len()>128*1024{return Err(Error::Unknown);}
    let message=serde_json::from_value::<MessageResult>(value).map_err(|_|Error::Unknown)?.message;
    if message.id.parse::<i32>().ok().filter(|id|*id>0).is_none_or(|id|id.to_string()!=message.id)||message.direction!=Direction::Out||message.chat_id!=authority.params.chat_id||message.topic_id!=authority.params.topic_id||message.is_scheduled==Some(true)||message.media.as_ref().is_none_or(|m|m.kind!=MediaKind::Sticker)||message.reply_to.as_ref().map(|r|r.message_id.as_str())!=authority.params.reply_to.as_ref().map(|r|r.message_id.as_str()).or(authority.params.topic_id.as_deref())||message.reply_to.as_ref().is_some_and(|r|r.chat_id.as_ref().is_some_and(|c|c!=&authority.params.chat_id)){return Err(Error::Unknown);}Ok(message)
}
/// Continue the exact fresh admission once, retaining actual native settlement through cancellation.
pub async fn execute(core:Arc<Core>,grant:Grant,deadline:tokio::time::Instant)->Receipt {
    let row=grant.row;let authority=grant.authority;let unknown=||{let mut r=Receipt::unknown(&row.request_key);r.send_id=Some(row.id.clone());r};
    let fenced=authority.clone();
    let send=match core.ingest().with_ingest(move|ingest|ingest.ordinary_send_fence().send(&fenced.owner.owner().account_id,&fenced.params.chat_id)).await {
        Ok(Ok(lease))=>Arc::new(lease),_=>return unknown(),
    };
    let _send=send.clone();
    let a=authority.clone();let old=row.clone();
    let binding=match core.accounts().storage_binding_for_observation(&authority.owner).await {Ok(b)=>b,Err(_)=>return unknown()};
    let start=core.managed_proofs().with_transaction(move|full|->Result<()> {let _binding=binding;a.check(full.transaction(),true)?;
        if !ch_db::transition_sticker_send(full.transaction(),&old.id,"queued","sending",None,None)?{return Err(conflict());}a.check(full.transaction(),true)
    }).await;
    if !matches!(&start,Ok(Ok(()))) {return settle(&core,&row,&authority,"refused",Some("unavailable"),None,false).await.unwrap_or_else(|_|unknown());}
    let binding=match core.accounts().storage_binding_for_observation(&authority.owner).await {Ok(b)=>b,Err(_)=>return unknown()};
    let published=Arc::new(AtomicBool::new(false));let permit=StickerFramePermit {core:core.clone(),authority:authority.clone(),row:row.clone(),published:published.clone(),_binding:binding,_send:send};
    let cancel=CancellationToken::new();let call=core.host().call_sticker_once(permit,cancel.clone());tokio::pin!(call);
    let response=tokio::select! {biased;_=authority.run.cancelled()=>{cancel.cancel();call.as_mut().await},_=authority.stop.cancelled()=>{cancel.cancel();call.as_mut().await},_=tokio::time::sleep_until(deadline)=>{cancel.cancel();call.as_mut().await},result=call.as_mut()=>result};
    let (phase,error,observed)=match response {
        Ok(value)=>match message(&authority,value){Ok(message)=>("sent",None,Some(message)),Err(_)=>("unknown",Some("outcomeUnknown"),None)},
        Err(error) if !native_unknown(&error)&&(!published.load(Ordering::SeqCst)||definite(&error))=>("refused",Some("unavailable"),None),
        Err(_)=>("unknown",Some("outcomeUnknown"),None),
    };
    let controls=!(authority.live)()||authority.run.is_cancelled()||authority.stop.is_cancelled();
    let (phase,error,observed)=if phase=="sent"&&controls {("unknown",Some("outcomeUnknown"),None)}else{(phase,error,observed)};
    match settle(&core,&row,&authority,phase,error,observed.as_ref(),true).await {
        Ok(receipt)=>receipt,
        Err(_) if phase=="sent"=>settle(&core,&row,&authority,"unknown",Some("outcomeUnknown"),None,true).await.unwrap_or_else(|_|unknown()),
        Err(_)=>unknown(),
    }
}
async fn settle(core:&Core,row:&StickerSendRow,authority:&Arc<Authority>,phase:&str,error:Option<&str>,message:Option<&Message>,started:bool)->Result<Receipt> {
    let binding=core.accounts().storage_binding_for_observation(&authority.owner).await.map_err(|_|Error::Unknown)?;
    let row=row.clone();let authority=authority.clone();let phase=phase.to_owned();let error=error.map(str::to_owned);let message=message.cloned();
    let (receipt,applied)=core.managed_proofs().with_transaction(move|full|->Result<(Receipt,Option<Applied>)> {
        let tx=full.transaction();
        if phase=="sent"{authority.check(tx,false)?;}else{authority.base(tx)?;}let _binding=binding;let current=ch_db::get_sticker_send(tx,&row.account_id,&row.request_key)?.ok_or_else(conflict)?;
        if current.id!=row.id||!matches!(current.phase.as_str(),"queued"|"sending"){return Err(conflict());}
        let applied=message.as_ref().map(|m|full.ingest().apply_sticker_sent_in(tx,&authority.owner,&_binding,&authority.target,m)).transpose().map_err(|_|Error::Unknown)?;
        if !ch_db::transition_sticker_send(tx,&row.id,&current.phase,&phase,message.as_ref().map(|m|m.id.as_str()),error.as_deref())?{return Err(conflict());}
        if phase=="sent"{authority.check(tx,false)?;}else{authority.base(tx)?;}
        if started&&current.phase!="sending" {return Err(conflict());}
        let saved=ch_db::get_sticker_send(tx,&row.account_id,&row.request_key)?.ok_or_else(conflict)?;Ok((Receipt::row(&saved),applied))
    }).await.map_err(|_|Error::Unknown)??;
    if let Some(applied)=applied {core.bus().publish_local("sticker_send",applied);}Ok(receipt)
}
impl Ingest {
    pub(crate) fn apply_sticker_sent_in(&self,conn:&Connection,owner:&AccountStorageObservation,binding:&AccountStorageBinding,target:&Target,message:&Message)->crate::ingest::Result<Applied> {
        self.apply_catalog_media_sent_in(conn, (owner, binding), target, message, &MediaKind::Sticker, "local.sticker_sent")
    }
    pub(crate) fn apply_catalog_media_sent_in(&self,conn:&Connection,authority:(&AccountStorageObservation,&AccountStorageBinding),
        target:&Target,message:&Message,kind:&MediaKind,event:&str)->crate::ingest::Result<Applied> {
        if message.media.as_ref().is_none_or(|media| &media.kind != kind) {
            return Err(ch_db::Error::Invalid("confirmed media kind changed".into()).into());
        }
        self.apply_confirmed_send_in(conn, authority, target, message, event, |existing| {
            existing.media.as_ref().is_some_and(|media| &media.kind == kind)
        })
    }
    pub(crate) fn apply_confirmed_send_in(&self,conn:&Connection,authority:(&AccountStorageObservation,&AccountStorageBinding),
        target:&Target,message:&Message,event:&str,same_content:impl FnOnce(&ch_db::MessageRow)->bool)->crate::ingest::Result<Applied> {
        let (owner,binding)=authority;
        let fail=||ch_db::Error::Invalid("original send destination changed".into());
        if message.chat_id != target.chat.remote || message.topic_id.as_deref() != target.topic.as_ref().map(|node| node.remote.as_str())
            || message.direction != Direction::Out {
            return Err(fail().into());
        }
        if binding.is_revoked()||binding.observation()!=*owner{return Err(fail().into());}owner.check(conn).map_err(|_|fail())?;target.check(conn,&owner.owner().account_id,true).map_err(|_|fail())?;
        let mut applied=Applied {account_id:owner.owner().account_id.clone(),event:event.into(),..Default::default()};
        // Existing parent and topic are fenced before merge, so canonical native-ID merge cannot create a replacement destination.
        if let Some(existing)=ch_db::get_message(conn,target.chat.id,&message.id)? {
            if existing.direction!="out"||existing.topic_id!=message.topic_id||existing.sent_at!=message.sent_at.unix_millis()
                ||existing.deleted_at.is_some()||!same_content(&existing)
                ||existing.sender_id.as_ref().zip(message.sender_id.as_ref()).is_some_and(|(a,b)|a!=b) {return Err(fail().into());}
            return Ok(applied);
        }
        self.upsert_messages(conn,&owner.owner().plugin_id,&owner.owner().account_id,std::slice::from_ref(message),ch_db::now_millis(),&mut applied)?;
        target.check(conn,&owner.owner().account_id,true).map_err(|_|fail())?;owner.check(conn).map_err(|_|fail())?;Ok(applied)
    }
}

#[cfg(test)]
#[path="sticker_sends_tests.rs"]
mod tests;

/// Historical destination labels only; this is never a navigation or send permission.
pub struct HistoricalDestination {
    /// Original recorded chat ID for display only.
    pub chat_id:String,
    /// Original recorded topic ID for display only.
    pub topic_id:Option<String>,
    /// Current literal cached chat title only when its original incarnation still matches.
    pub title:Option<String>,
}
/// Decode one bounded journal target and conditionally attach a current cache label.
/// A gone/replaced destination loses its label, not the historical receipt.
pub fn historical_destination(conn:&Connection,account:&str,raw:&str)->Result<HistoricalDestination> {
    if raw.len()>4096{return Err(conflict());}
    let target:Target=serde_json::from_str(raw).map_err(|_|conflict())?;
    let node=|n:&Node|n.id>0&&ch_protocol::common::is_valid_id(&n.remote);
    if !node(&target.chat)||target.kind.is_empty()||target.kind.len()>256||target.topic.as_ref().is_some_and(|t|!node(t))
        ||target.reply.as_ref().is_some_and(|r|!node(&r.node)||!matches!(r.direction.as_str(),"in"|"out")||r.sender.as_deref().is_some_and(|s|!ch_protocol::common::is_valid_id(s))||r.topic!=target.topic.as_ref().map(|t|t.remote.clone())) {return Err(conflict());}
    let mut title=None;
    let mut statement=conn.prepare("SELECT id,created_at,is_gone,kind=?3,length(CAST(title AS BLOB)),CASE WHEN length(CAST(title AS BLOB))<=4096 THEN title ELSE NULL END FROM conversation WHERE account_id=?1 AND chat_id=?2").map_err(ch_db::Error::from)?;
    let mut rows=statement.query(rusqlite::params![account,target.chat.remote,target.kind]).map_err(ch_db::Error::from)?;
    if let Some(row)=rows.next().map_err(ch_db::Error::from)? {
        let matches=row.get::<_,i64>(0).map_err(ch_db::Error::from)?==target.chat.id
            &&row.get::<_,i64>(1).map_err(ch_db::Error::from)?==target.chat.birth
            &&!row.get::<_,bool>(2).map_err(ch_db::Error::from)?&&row.get::<_,bool>(3).map_err(ch_db::Error::from)?;
        let topic_matches=if matches {if let Some(t)=&target.topic {
            use rusqlite::OptionalExtension;
            conn.query_row("SELECT id,created_at,is_gone FROM topic WHERE conversation_id=?1 AND topic_id=?2",rusqlite::params![target.chat.id,t.remote],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,bool>(2)?))).optional().map_err(ch_db::Error::from)?.is_some_and(|(id,birth,gone)|id==t.id&&birth==t.birth&&!gone)
        }else{true}}else{false};
        if matches&&topic_matches {
            if row.get::<_,Option<i64>>(4).map_err(ch_db::Error::from)?.is_some_and(|bytes|!(0..=4096).contains(&bytes)){return Err(conflict());}
            title=row.get(5).map_err(ch_db::Error::from)?;
        }
    }
    Ok(HistoricalDestination {chat_id:target.chat.remote,topic_id:target.topic.map(|t|t.remote),title})
}
