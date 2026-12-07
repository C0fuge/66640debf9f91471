//! Two explicit original-History reads; results grant no cache or action authority.
use super::*;
use ch_protocol::{dto::{Entity,EntityType,InlineButton,Media},methods::{BotsPressButtonParams,BotsPressButtonResult,MessagesSeenByParams,MessagesSeenByResult,MessagesTranscribeParams,MessagesTranscribeResult,MessagesTranslateParams,MessagesTranslateResult}};

const TEXT_BYTES:usize=256*1024;
const RESULT_BYTES:usize=1024*1024;
const ENTITIES:usize=1024;
const READERS:usize=4096;
const DEADLINE:Duration=Duration::from_secs(60);
type Deadline=tokio::time::Instant;

pub(in crate::pinned) struct Job {
    original:Original,thread:Thread,selection:crate::replies::Selection,operation:Operation,deadline:Deadline,
}
#[derive(Clone)]
enum Operation { Readers, Translate(String), Transcribe, Callback(ButtonSelection) }
#[derive(Clone,PartialEq,serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ButtonSelection { row:u32,column:u32,revision:String }
#[derive(Clone,PartialEq)]
enum SourceContent { Text(Body), Voice(Box<Media>), Callback(ButtonSelection,InlineButton) }
impl SourceContent {
    fn voice(db:&Db,source:&HistorySource)->Result<Self> {
        let row=ch_db::get_message(db.conn(),source.identity.conversation,&source.identity.message)?.ok_or(Failure::Missing)?;
        let mut media=row.media.filter(|media|media.kind.as_str()=="voice").ok_or(Failure::Unsupported)?;
        // A concurrently installed local download is not a new voice message.
        media.path=None;
        media.thumb_path=None;
        Ok(Self::Voice(Box::new(media)))
    }
    fn callback(db:&Db,source:&HistorySource,selection:&ButtonSelection)->Result<Self> {
        let row=ch_db::get_message(db.conn(),source.identity.conversation,&source.identity.message)?.ok_or(Failure::Missing)?;
        let button=row.buttons.as_ref().and_then(|rows|rows.get(selection.row as usize))
            .and_then(|buttons|buttons.get(selection.column as usize)).ok_or(Failure::Conflict)?;
        if crate::projection::callback_revision(button).as_deref()!=Some(selection.revision.as_str()) {return Err(Failure::Conflict);}
        Ok(Self::Callback(selection.clone(),button.clone()))
    }
    fn check(&self,db:&Db,source:&HistorySource)->Result<()> {
        match self {
            Self::Text(body)=>body.check(db,source),
            Self::Voice(_)=>{
                if Self::voice(db,source)?!=*self {return Err(Failure::Conflict);}
                Ok(())
            }
            Self::Callback(selection,_)=>{
                if Self::callback(db,source,selection)?!=*self {return Err(Failure::Conflict);}
                Ok(())
            }
        }
    }
}
#[derive(Clone,PartialEq)]
struct Body {text:String,entities:Option<Vec<Entity>>}
impl Body {
    fn capture(db:&Db,source:&HistorySource)->Result<Self> {
        let row=ch_db::get_message(db.conn(),source.identity.conversation,&source.identity.message)?.ok_or(Failure::Missing)?;
        let text=row.text.ok_or(Failure::Unsupported)?;
        if text.is_empty() {return Err(Failure::Unsupported);}
        validate_text(&text,row.entities.as_deref().unwrap_or_default())?;
        Ok(Self {text,entities:row.entities})
    }
    fn check(&self,db:&Db,source:&HistorySource)->Result<()> {
        if *self!=Self::capture(db,source)? {return Err(Failure::Conflict);}Ok(())
    }
}
fn timely(deadline:Deadline)->Result<()> {if Deadline::now()>=deadline {Err(Failure::Unavailable)}else{Ok(())}}
fn current(service:&Service,original:&Original,deadline:Deadline)->Result<()> {original.current(&service.core,&service.stop)?;timely(deadline)}
fn result_bound(value:Value)->Result<Value> {
    if serde_json::to_vec(&value).map_err(|_|Failure::Internal)?.len()>RESULT_BYTES {return Err(Failure::Unsupported);}Ok(value)
}
fn canonical_user(id:&str)->bool {id.parse::<i64>().ok().is_some_and(|value|value>0&&value.to_string()==id)}
fn language_tag(value:&str)->bool {
    !value.is_empty()&&value.len()<=128&&value.split('-').all(|part|!part.is_empty()&&part.bytes().all(|byte|byte.is_ascii_alphanumeric()))
}
fn validate_text(text:&str,entities:&[Entity])->Result<()> {
    // Reject the retained payload before building a UTF-16 index from a native
    // frame which can be much larger than the accepted App result.
    if text.len()>TEXT_BYTES||entities.len()>ENTITIES {return Err(Failure::Unsupported);}
    let bytes=entities.iter().try_fold(text.len(),|bytes,entity| {
        [entity.url.as_deref(),entity.language.as_deref(),entity.user_id.as_deref(),entity.custom_emoji_id.as_deref()].into_iter().flatten().try_fold(bytes,|bytes,value|bytes.checked_add(value.len()))
    }).ok_or(Failure::Unsupported)?;
    if bytes>RESULT_BYTES {return Err(Failure::Unsupported);}
    if entities.is_empty() {return Ok(());}
    let mut units=0u64;let mut boundaries=BTreeSet::from([0u64]);
    for ch in text.chars() {units+=ch.len_utf16() as u64;boundaries.insert(units);}
    for entity in entities {
        let end=entity.offset.checked_add(entity.length).ok_or(Failure::Internal)?;
        if matches!(&entity.kind,EntityType::Unknown(_))||entity.offset>JS_MAX||entity.length>JS_MAX||end>units
            ||!boundaries.contains(&entity.offset)||!boundaries.contains(&end)
            ||entity.url.as_ref().is_some_and(|value|value.len()>4096)
            ||entity.language.as_ref().is_some_and(|value|value.len()>4096)
            ||entity.user_id.as_deref().is_some_and(|id|!valid_user(id))
            ||entity.custom_emoji_id.as_deref().is_some_and(|id|!valid_user(id)) {return Err(Failure::Internal);}
    }Ok(())
}
fn readers(source:&HistorySource,result:MessagesSeenByResult)->Result<Value> {
    if result.users.len()>READERS {return Err(Failure::Unsupported);}
    let mut seen=BTreeSet::new();let mut bytes=0usize;let mut users=Vec::with_capacity(result.users.len());
    for user in result.users {
        if !canonical_user(&user.user_id)||!seen.insert(user.user_id.clone()) {return Err(Failure::Internal);}
        bytes=bytes.checked_add(user.name.as_ref().map_or(0,String::len)).ok_or(Failure::Unsupported)?;
        if bytes>RESULT_BYTES {return Err(Failure::Unsupported);}
        users.push(json!({"userId":user.user_id,"name":user.name,"at":user.at.filter(|at|at.unix_millis()!=0).map(|at|at.unix_millis().to_string())}));
    }
    result_bound(json!({"source":source.thread,"sourceMessageId":source.selection.message_id,"users":users}))
}
fn translation(source:&HistorySource,language:&str,result:MessagesTranslateResult)->Result<Value> {
    validate_text(&result.text,result.entities.as_deref().unwrap_or_default())?;
    if result.from_language.as_deref().is_some_and(|language|!language_tag(language)) {return Err(Failure::Internal);}
    let entities=result.entities.unwrap_or_default().into_iter().map(Span::from).collect::<Vec<_>>();
    result_bound(json!({"source":source.thread,"sourceMessageId":source.selection.message_id,"toLanguage":language,"text":result.text,"entities":entities,"fromLanguage":result.from_language}))
}
impl Service {
    pub(crate) async fn message_readers(self:&Arc<Self>,thread:Thread,selection:crate::replies::Selection,owner:AccountStorageObservation)->Result<Value> {
        self.message_extra(thread,selection,owner,Operation::Readers).await
    }
    pub(crate) async fn translate_message(self:&Arc<Self>,thread:Thread,selection:crate::replies::Selection,owner:AccountStorageObservation,language:String)->Result<Value> {
        if language.len()!=2||!language.bytes().all(|byte|byte.is_ascii_lowercase()) {return Err(Failure::Unsupported);}
        self.message_extra(thread,selection,owner,Operation::Translate(language)).await
    }
    pub(crate) async fn transcribe_message(self:&Arc<Self>,thread:Thread,selection:crate::replies::Selection,owner:AccountStorageObservation)->Result<Value> {
        self.message_extra(thread,selection,owner,Operation::Transcribe).await
    }
    pub(crate) async fn press_bot_button(self:&Arc<Self>,thread:Thread,selection:crate::replies::Selection,owner:AccountStorageObservation,button:ButtonSelection)->Result<Value> {
        if button.row>=16 || button.column>=8 || button.revision.len()!=64
            || !button.revision.bytes().all(|byte| matches!(byte,b'0'..=b'9'|b'a'..=b'f')) {
            return Err(Failure::Invalid);
        }
        self.message_extra(thread,selection,owner,Operation::Callback(button)).await
    }
    async fn message_extra(self:&Arc<Self>,thread:Thread,selection:crate::replies::Selection,owner:AccountStorageObservation,operation:Operation)->Result<Value> {
        if !thread_valid(&thread) {return Err(Failure::Invalid);}
        // Capture the actual run/caps/self before the first await, not when a
        // spawned task might find a replacement run with the same account ID.
        let original=self.bot_original(owner)?;
        self.admit(crate::pinned::Job::MessageExtra(Box::new(Job {original,thread,selection,operation,deadline:Deadline::now()+DEADLINE}))).await
    }
    async fn extra_source(self:&Arc<Self>,job:&Job,life:Arc<Life>)->Result<(HistorySource,Option<SourceContent>)> {
        current(self,&job.original,job.deadline)?;
        let binding=self.core.accounts().storage_binding_for_observation(&job.original.owner).await?;
        current(self,&job.original,job.deadline)?;
        let original=job.original.clone();let deadline=job.deadline;let thread=job.thread.clone();let selection=job.selection.clone();let operation=job.operation.clone();let service=self.clone();
        let result=self.read("message_extra_capture",life,binding,move|db| {
            current(&service,&original,deadline)?;let source=HistorySource::capture(db,&thread,&selection)?;
            let body=match operation {
                Operation::Readers=>None,
                Operation::Translate(_)=>Some(SourceContent::Text(Body::capture(db,&source)?)),
                Operation::Transcribe=>Some(SourceContent::voice(db,&source)?),
                Operation::Callback(selection)=>Some(SourceContent::callback(db,&source,&selection)?),
            };current(&service,&original,deadline)?;Ok((source,body))
        }).await?;
        current(self,&job.original,job.deadline)?;Ok(result)
    }
    async fn extra_check(self:&Arc<Self>,job:&Job,source:HistorySource,body:Option<SourceContent>,life:Arc<Life>,value:Value)->Result<Value> {
        current(self,&job.original,job.deadline)?;
        let binding=self.core.accounts().storage_binding_for_observation(&job.original.owner).await?;
        current(self,&job.original,job.deadline)?;
        let original=job.original.clone();let deadline=job.deadline;let service=self.clone();
        let result=self.read("message_extra_projection",life,binding,move|db| {
            current(&service,&original,deadline)?;source.check(db)?;if let Some(body)=body {body.check(db,&source)?;}
            current(&service,&original,deadline)?;Ok(value)
        }).await?;
        #[cfg(test)] self.at("message_extra_projected");
        current(self,&job.original,job.deadline)?;Ok(result)
    }
    async fn extra_call<R:serde::de::DeserializeOwned>(&self,job:&Job,method:&'static str,params:Value)->Result<R> {
        current(self,&job.original,job.deadline)?;job.original.require(method,&params)?;
        let cancel=job.original.run.child_token();let call=self.core.host().call_raw(&job.original.owner.owner().plugin_id,method,params,Some(cancel.clone()));tokio::pin!(call);
        let settled=tokio::select! {biased;
            _=self.stop.cancelled()=>{cancel.cancel();call.as_mut().await},
            _=tokio::time::sleep_until(job.deadline)=>{cancel.cancel();call.as_mut().await},
            result=call.as_mut()=>result,
        };
        #[cfg(test)] self.at("message_extra_reply");
        let classify=|error|if matches!(&job.operation,Operation::Callback(_)) {Failure::OutcomeUnknown}else{error};
        current(self,&job.original,job.deadline).map_err(classify)?;
        let raw=settled.map_err(|error|classify(Failure::from(&error)))?;
        serde_json::from_value(raw).map_err(|_|classify(Failure::Internal))
    }
    pub(in crate::pinned) async fn message_extra_work(self:&Arc<Self>,job:Job,life:Arc<Life>)->Result<Value> {
        let _actual_life=life.clone();let (source,body)=self.extra_source(&job,life.clone()).await?;
        // A fresh bound DB check immediately precedes the native call as well as
        // its final result. Both callbacks retain this same actual job lifetime.
        self.extra_check(&job,source.clone(),body.clone(),life.clone(),Value::Null).await?;
        let value=match &job.operation {
        Operation::Translate(language)=>{
            let params=serde_json::to_value(MessagesTranslateParams {account_id:job.thread.account_id.clone(),chat_id:job.thread.chat_id.clone(),message_id:job.selection.message_id.clone(),to_language:language.clone()}).map_err(|_|Failure::Internal)?;
            translation(&source,language,self.extra_call(&job,"messages.translate",params).await?)?
        }
        Operation::Readers=>{
            let params=serde_json::to_value(MessagesSeenByParams {account_id:job.thread.account_id.clone(),chat_id:job.thread.chat_id.clone(),message_id:job.selection.message_id.clone()}).map_err(|_|Failure::Internal)?;
            readers(&source,self.extra_call(&job,"messages.seen_by",params).await?)?
        }
        Operation::Transcribe=>{
            let params=serde_json::to_value(MessagesTranscribeParams {account_id:job.thread.account_id.clone(),chat_id:job.thread.chat_id.clone(),message_id:job.selection.message_id.clone()}).map_err(|_|Failure::Internal)?;
            let result:MessagesTranscribeResult=self.extra_call(&job,"messages.transcribe",params).await?;
            validate_text(&result.text,&[])?;
            result_bound(json!({"source":source.thread,"sourceMessageId":source.selection.message_id,"text":result.text,"pending":result.pending}))?
        }
        Operation::Callback(button)=>{
            let Some(SourceContent::Callback(_,original))=&body else {return Err(Failure::Internal);};
            let params=serde_json::to_value(BotsPressButtonParams {account_id:job.thread.account_id.clone(),chat_id:job.thread.chat_id.clone(),message_id:job.selection.message_id.clone(),button:original.clone(),row:u64::from(button.row),column:u64::from(button.column)}).map_err(|_|Failure::Internal)?;
            let result:BotsPressButtonResult=self.extra_call(&job,"bots.press_button",params).await?;
            if result.message.is_some() || result.text.as_ref().is_some_and(|text|text.len()>4096)
                || result.url.as_ref().is_some_and(|url|url.len()>4096) {return Err(Failure::OutcomeUnknown);}
            json!({"source":source.thread,"sourceMessageId":source.selection.message_id,"text":result.text,"url":result.url})
        }
        };
        let projected=self.extra_check(&job,source,body,life,value).await;
        if matches!(job.operation,Operation::Callback(_)) {projected.map_err(|_|Failure::OutcomeUnknown)} else {projected}
    }
}
#[cfg(test)]
#[path="message_extras_tests.rs"]
mod tests;
