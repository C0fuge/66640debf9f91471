//! Purpose-bound bot commands and replies; remote previews grant no cache rights.
use super::*;
use ch_protocol::{dto::Contact,methods::{BotsCommandsParams,BotsCommandsResult,RepliesListParams,RepliesListResult}};
use serde::Deserialize;

#[derive(Clone,Copy,Deserialize)]
#[serde(rename_all="camelCase")]
pub(crate) enum CommandScope {Private,Conversation}
#[derive(Clone,Deserialize)]
#[serde(tag="kind",rename_all="camelCase",rename_all_fields="camelCase",deny_unknown_fields)]
pub(crate) enum CommandSource {
    Sender {thread:Thread,selection:crate::replies::Selection,scope:CommandScope},
    Lookup {account_id:String,bot_context:String},
}
#[derive(Clone,PartialEq)]
struct SourceIdentity {parent:(i64,i64,String),topic:Option<(i64,i64)>,row:i64,birth:i64,conversation:i64,message:String,message_topic:Option<String>,sent_at:i64,direction:String,sender:Option<String>}
#[derive(Clone)]
pub(in crate::pinned) struct HistorySource {
    thread:Thread,selection:crate::replies::Selection,identity:SourceIdentity,
    #[cfg(target_os = "linux")]
    generation:ch_db::HistoryGeneration,
}
impl HistorySource {
    pub(in crate::pinned) fn capture(db:&Db,thread:&Thread,selection:&crate::replies::Selection)->Result<Self> {
        let parent=Target::capture(db,thread)?;
        let row=ch_db::get_message(db.conn(),parent.chat.id,&selection.message_id)?.ok_or(Failure::Missing)?;
        if row.id.to_string()!=selection.row_key||row.is_deleted()||row.is_scheduled||row.message_id.starts_with("local:")
            ||!matches!(row.direction.as_str(),"in"|"out")||matches!(row.delivery.as_deref(),Some("sending"|"failed"))
            ||thread.topic_id.is_some()&&row.topic_id!=thread.topic_id {return Err(Failure::Conflict);}
        let topic=row.topic_id.as_deref().map(|id|ch_db::get_topic(db.conn(),parent.chat.id,id)).transpose()?.flatten();
        if row.topic_id.is_some()&&topic.as_ref().is_none_or(|row|row.is_gone) {return Err(Failure::Missing);}
        Ok(Self {thread:thread.clone(),selection:selection.clone(),
            #[cfg(target_os = "linux")] generation:parent.generation,
            identity:SourceIdentity {
            parent:(parent.chat.id,parent.chat.created_at,parent.chat.kind),topic:topic.map(|row|(row.id,row.created_at)),row:row.id,birth:row.created_at,
            conversation:row.conversation_id,message:row.message_id,message_topic:row.topic_id,sent_at:row.sent_at,direction:row.direction,sender:row.sender_id,
        }})
    }
    pub(in crate::pinned) fn check(&self,db:&Db)->Result<()> {if Self::capture(db,&self.thread,&self.selection)?.identity!=self.identity {Err(Failure::Conflict)}else{Ok(())}}
    fn sender(&self,original:&Original)->Result<String> {
        self.identity.sender.as_ref().filter(|id|valid_user(id)&&original.self_id.as_ref()!=Some(*id)).cloned().ok_or(Failure::Unsupported)
    }
}
#[derive(Clone)]
struct BotProof {original:Original,user:String,expires:Instant}
#[derive(Clone)]
struct ReplyProof {original:Original,source:HistorySource,peer:Option<String>,native:Option<String>,pages:u32,seen_ids:BTreeSet<String>,seen_cursors:BTreeSet<String>,expires:Instant,used:bool}
#[derive(Clone)]
enum Entry {
    Bot(Box<BotProof>),Replies(Box<ReplyProof>),
    #[cfg(target_os = "linux")]
    Comment(Box<comments::Proof>),
}
impl Entry {
    fn original(&self)->&Original {match self {Self::Bot(proof)=>&proof.original,Self::Replies(proof)=>&proof.original,
        #[cfg(target_os = "linux")] Self::Comment(proof)=>&proof.original}}
    fn expires(&self)->Instant {match self {Self::Bot(proof)=>proof.expires,Self::Replies(proof)=>proof.expires,
        #[cfg(target_os = "linux")] Self::Comment(proof)=>proof.expires}}
}
#[derive(Default)]
pub(in crate::pinned) struct Controls {entries:BTreeMap<String,Entry>}
impl Controls {
    pub(in crate::pinned) fn close(&mut self) {self.entries.clear();}
    fn prune(&mut self) {let now=Instant::now();self.entries.retain(|_,entry|entry.expires()>now&&!entry.original().owner.is_revoked()&&!entry.original().run.is_cancelled()&&!entry.original().scope.revoked.is_cancelled());}
    fn issue(&mut self,entry:Entry)->Option<String> {self.prune();if self.entries.len()>=CONTEXTS {return None;}let id=token()?;if self.entries.contains_key(&id) {return None;}self.entries.insert(id.clone(),entry);Some(id)}
}
pub(super) fn issue_lookup(service:&Service,original:&Original,contact:&Contact)->Option<String> {
    if contact.is_bot!=Some(true)||contact.is_deleted==Some(true)||!valid_user(&contact.id)
        ||original.self_id.as_ref().is_none_or(|id|id==&contact.id)||!original.caps.has("bots.commands")||original.current(&service.core,&service.stop).is_err() {return None;}
    lock(&service.bot_reads).issue(Entry::Bot(Box::new(BotProof {original:original.clone(),user:contact.id.clone(),expires:Instant::now()+TTL})))
}
enum Intent {Commands {source:CommandSource,owner:Option<Box<AccountStorageObservation>>},Replies {thread:Thread,selection:crate::replies::Selection,owner:Box<AccountStorageObservation>,cursor:Option<String>}}
pub(in crate::pinned) struct Job {intent:Intent,proof:Option<Entry>}
impl Job {
    pub(in crate::pinned) fn admit(mut self,service:&Service)->Result<Self> {
        let token=match &self.intent {Intent::Commands {source:CommandSource::Lookup {bot_context,..},..}=>Some(bot_context),Intent::Replies {cursor,..}=>cursor.as_ref(),_=>None};
        let Some(token)=token else {return Ok(self);};
        let mut controls=lock(&service.bot_reads);controls.prune();let entry=controls.entries.get(token).cloned().ok_or(Failure::Conflict)?;
        entry.original().current(&service.core,&service.stop)?;
        match (&self.intent,&entry) {
            (Intent::Commands {source:CommandSource::Lookup {account_id,..},..},Entry::Bot(proof)) if proof.original.owner.owner().account_id==*account_id=>{},
            (Intent::Replies {thread,selection,owner,..},Entry::Replies(proof))=> {
                if proof.original.owner!=**owner||proof.source.thread!=*thread||proof.source.selection.message_id!=selection.message_id||proof.source.selection.row_key!=selection.row_key
                    ||proof.used||proof.native.is_none()||proof.pages>=8||proof.seen_ids.len()>=256 {return Err(Failure::Conflict);}
                let Some(Entry::Replies(current))=controls.entries.get_mut(token) else {return Err(Failure::Internal);};current.used=true;
            },
            _=>return Err(Failure::Invalid),
        }
        self.proof=Some(entry);Ok(self)
    }
}
fn thread_valid(thread:&Thread)->bool {is_valid_id(&thread.account_id)&&valid_user(&thread.chat_id)&&thread.topic_id.as_deref().is_none_or(valid_user)}
fn validate_messages(messages:&[ch_protocol::dto::Message])->Result<()> {
    // Retained text alone cannot exceed the entire safe App page. Bound this
    // before allocating UTF-16 boundaries from a much larger native frame.
    let bytes=messages.iter().try_fold(0usize,|bytes,message|bytes.checked_add(message.text.as_ref().map_or(0,String::len))).ok_or(Failure::Unsupported)?;
    if bytes>BUDGET {return Err(Failure::Unsupported);}
    for message in messages {
        if message.entities.as_ref().is_none_or(Vec::is_empty) {continue;}
        let mut boundaries=BTreeSet::from([0u64]);let mut units=0;
        if let Some(text)=&message.text {for ch in text.chars() {units+=ch.len_utf16() as u64;boundaries.insert(units);}}
        for span in message.entities.as_deref().unwrap_or_default() {
            let end=span.offset.checked_add(span.length).ok_or(Failure::Internal)?;
            if span.offset>JS_MAX||span.length>JS_MAX||end>units||!boundaries.contains(&span.offset)||!boundaries.contains(&end)
                ||span.user_id.as_deref().is_some_and(|id|!valid_user(id))||span.custom_emoji_id.as_deref().is_some_and(|id|!valid_user(id)) {return Err(Failure::Internal);}
        }
    }Ok(())
}
impl Service {
    pub(crate) async fn bot_commands(self:&Arc<Self>,source:CommandSource,owner:Option<AccountStorageObservation>)->Result<Value> {
        match &source {CommandSource::Sender {thread,..} if !thread_valid(thread)||owner.is_none()=>return Err(Failure::Invalid),CommandSource::Lookup {account_id,bot_context} if !is_valid_id(account_id)||!valid_token(bot_context)=>return Err(Failure::Invalid),_=>{}}
        self.admit(super::super::Job::BotRead(Box::new(Job {intent:Intent::Commands {source,owner:owner.map(Box::new)},proof:None}))).await
    }
    pub(crate) async fn message_replies(self:&Arc<Self>,thread:Thread,selection:crate::replies::Selection,owner:AccountStorageObservation,limit:u32,cursor:Option<String>)->Result<Value> {
        if !thread_valid(&thread)||limit!=32||cursor.as_deref().is_some_and(|value|!valid_token(value)) {return Err(Failure::Invalid);}
        self.admit(super::super::Job::BotRead(Box::new(Job {intent:Intent::Replies {thread,selection,owner:Box::new(owner),cursor},proof:None}))).await
    }
    fn bot_original(&self,owner:AccountStorageObservation)->Result<Original> {
        let plugin=&owner.owner().plugin_id;let caps=self.core.host().plugin_state(plugin).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
        let run=self.core.host().running_account_token(plugin,&owner.owner().account_id).ok_or(Failure::Unavailable)?;let original=self.user_original(owner,run,caps)?;
        original.current(&self.core,&self.stop)?;if original.self_id.is_none() {return Err(Failure::Unsupported);}Ok(original)
    }
    async fn bot_check(self:&Arc<Self>,original:&Original,source:Option<&HistorySource>,life:Arc<Life>)->Result<()> {
        original.current(&self.core,&self.stop)?;let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await?;
        let original_copy=original.clone();let source=source.cloned();let service=self.clone();
        self.read("bot_read_check",life,binding,move|db| {original_copy.current(&service.core,&service.stop)?;if let Some(source)=source {source.check(db)?;}original_copy.current(&service.core,&service.stop)}).await?;
        #[cfg(test)] self.at("bot_read_checked");
        original.current(&self.core,&self.stop)
    }
    async fn bot_call<R:serde::de::DeserializeOwned>(&self,original:&Original,method:&'static str,params:Value)->Result<R> {
        original.current(&self.core,&self.stop)?;original.require(method,&params)?;
        let cancel=original.run.child_token();let call=self.core.host().call_raw(&original.owner.owner().plugin_id,method,params,Some(cancel.clone()));tokio::pin!(call);
        let settled=tokio::select! {biased;_=self.stop.cancelled()=>{cancel.cancel();call.as_mut().await},result=call.as_mut()=>result};
        #[cfg(test)] self.at("bot_read_reply");
        original.current(&self.core,&self.stop)?;
        let raw=settled.map_err(|error|Failure::from(&error))?;serde_json::from_value(raw).map_err(|_|Failure::Internal)
    }
    async fn bot_source(self:&Arc<Self>,owner:AccountStorageObservation,thread:&Thread,selection:&crate::replies::Selection,life:Arc<Life>)->Result<(Original,HistorySource)> {
        let original=self.bot_original(owner)?;let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await?;
        let known=original.clone();let service=self.clone();let thread=thread.clone();let selection=selection.clone();
        let source=self.read("bot_read_capture",life,binding,move|db| {known.current(&service.core,&service.stop)?;let source=HistorySource::capture(db,&thread,&selection)?;known.current(&service.core,&service.stop)?;Ok(source)}).await?;
        original.current(&self.core,&self.stop)?;Ok((original,source))
    }
    pub(in crate::pinned) async fn bot_read_work(self:&Arc<Self>,job:Job,life:Arc<Life>)->Result<Value> {
        let _actual_life=life.clone();
        match job.intent {
            Intent::Commands {source,owner}=> {
                let (original,source,user,chat,expires)=match source {
                    CommandSource::Lookup {..}=>{let Some(Entry::Bot(proof))=job.proof else {return Err(Failure::Internal);};(proof.original,None,proof.user,None,Some(proof.expires))},
                    CommandSource::Sender {thread,selection,scope}=> {
                        let (original,source)=self.bot_source(*owner.ok_or(Failure::Internal)?,&thread,&selection,life.clone()).await?;
                        let user=source.sender(&original)?;let chat=match scope {CommandScope::Private=>None,CommandScope::Conversation=>Some(thread.chat_id)};(original,Some(source),user,chat,None)
                    },
                };
                self.bot_check(&original,source.as_ref(),life.clone()).await?;
                if expires.is_some_and(|expires|expires<=Instant::now()) {return Err(Failure::Conflict);}
                let params=serde_json::to_value(BotsCommandsParams {account_id:original.owner.owner().account_id.clone(),bot_id:user,chat_id:chat.clone()}).map_err(|_|Failure::Invalid)?;
                let result:BotsCommandsResult=self.bot_call(&original,"bots.commands",params).await?;
                if result.commands.len()>128 {return Err(Failure::Unsupported);}let mut seen=BTreeSet::new();let mut commands=Vec::new();
                for command in result.commands {if command.command.is_empty()||command.command.len()>4096||command.description.len()>4096||!seen.insert(command.command.clone()) {return Err(Failure::Internal);}commands.push(json!({"command":command.command,"description":command.description}));}
                let value=bounded(json!({"accountId":original.owner.owner().account_id,"scope":if chat.is_some() {"conversation"}else{"private"},"sourceChatId":chat,"commands":commands}))?;
                self.bot_check(&original,source.as_ref(),life).await?;if expires.is_some_and(|expires|expires<=Instant::now()) {return Err(Failure::Conflict);}Ok(value)
            },
            Intent::Replies {thread,selection,owner,..}=> {
                let previous=if let Some(Entry::Replies(proof))=job.proof {*proof} else {
                    let (original,source)=self.bot_source(*owner,&thread,&selection,life.clone()).await?;
                    if !matches!(source.identity.parent.2.as_str(),"group"|"channel") {return Err(Failure::Unsupported);}
                    ReplyProof {original,source,peer:None,native:None,pages:0,seen_ids:BTreeSet::new(),seen_cursors:BTreeSet::new(),expires:Instant::now()+TTL,used:false}
                };
                self.replies_page(previous,life).await
            },
        }
    }
    async fn replies_page(self:&Arc<Self>,previous:ReplyProof,life:Arc<Life>)->Result<Value> {
        if previous.expires<=Instant::now() {return Err(Failure::Conflict);}
        let original=previous.original.clone();self.bot_check(&original,Some(&previous.source),life.clone()).await?;
        if previous.expires<=Instant::now() {return Err(Failure::Conflict);}
        let params=RepliesListParams {account_id:previous.source.thread.account_id.clone(),chat_id:previous.source.thread.chat_id.clone(),message_id:previous.source.selection.message_id.clone(),limit:32,cursor:previous.native.clone()};
        #[cfg(target_os = "linux")]
        let comment = if previous.pages == 0 {
            self.comment_source(&original, &previous.source, life.clone()).await?
        } else { None };
        #[cfg(target_os = "linux")]
        let page: RepliesListResult = if let Some(comment) = &comment {
            self.comment_list(comment, params).await?
        } else {
            self.bot_call(&original,"replies.list",serde_json::to_value(params).map_err(|_|Failure::Invalid)?).await?
        };
        #[cfg(not(target_os = "linux"))]
        let page: RepliesListResult = self.bot_call(&original,"replies.list",serde_json::to_value(params).map_err(|_|Failure::Invalid)?).await?;
        #[cfg(target_os = "linux")]
        let root = page.thread_root_message_id.clone();
        let peer=page.thread_chat_id.filter(|id|valid_user(id)).ok_or(Failure::Internal)?;
        if page.messages.len()>32||previous.peer.as_ref().is_some_and(|old|old!=&peer)||page.next_cursor.as_deref().is_some_and(|value|!valid_token(value)) {return Err(Failure::Internal);}
        validate_messages(&page.messages)?;let mut seen_ids=previous.seen_ids.clone();let mut seen_cursors=previous.seen_cursors.clone();
        for message in &page.messages {if !seen_ids.insert(message.id.clone()) {return Err(Failure::Internal);}}
        if let Some(next)=&page.next_cursor && (Some(next)==previous.native.as_ref()||!seen_cursors.insert(next.clone())) {return Err(Failure::Internal);}
        if previous.pages>=8||seen_ids.len()>256 {return Err(Failure::Conflict);}
        let remote=Thread {account_id:previous.source.thread.account_id.clone(),chat_id:peer.clone(),topic_id:None};
        let mut items=previews(&remote,page.messages)?;for item in &mut items {item.as_object_mut().ok_or(Failure::Internal)?.remove("cachedContext");}
        let next_native=page.next_cursor;let source=previous.source.clone();let known=original.clone();let service=self.clone();let controls=self.bot_reads.clone();
        let proof=ReplyProof {original:original.clone(),source:source.clone(),peer:Some(peer.clone()),native:next_native.clone(),pages:previous.pages+1,seen_ids,seen_cursors,expires:previous.expires,used:false};
        let shape=json!({"source":source.thread,"sourceMessageId":source.selection.message_id,"threadChatId":peer,"items":items,"nextCursor":next_native.as_ref().map(|_|"0".repeat(32))});bounded(shape)?;
        let binding=self.core.accounts().storage_binding_for_observation(&original.owner).await?;
        let value=self.read("bot_read_projection",life,binding,move|db| {
            known.current(&service.core,&service.stop)?;source.check(db)?;if proof.expires<=Instant::now() {return Err(Failure::Conflict);}
            let next=if next_native.is_some() {Some(lock(&controls).issue(Entry::Replies(Box::new(proof))).ok_or(Failure::Conflict)?)}else{None};
            let value = json!({"source":source.thread,"sourceMessageId":source.selection.message_id,"threadChatId":peer,"items":items,"nextCursor":next});
            #[cfg(target_os = "linux")]
            let value = {
                let mut value = value;
                if let Some(proof) = comment.and_then(|scope| scope.review(db, &service, peer, root)) {
                    // Inability to mint a write review leaves the normal read usable.
                    if let Some(context) = lock(&controls).issue(Entry::Comment(Box::new(proof))) {
                        value["commentContext"] = json!(context);
                    }
                }
                value
            };
            known.current(&service.core,&service.stop)?;bounded(value)
        }).await?;original.current(&self.core,&self.stop)?;Ok(value)
    }
}

#[cfg(test)]
#[path="bot_reads_tests.rs"]
mod tests;

#[path="message_extras.rs"]
pub(in crate::pinned) mod message_extras;

#[cfg(target_os = "linux")]
#[path="channel_comments.rs"]
pub(in crate::pinned) mod comments;
