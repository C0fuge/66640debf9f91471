//! Original-owned, bounded cached media sessions. No native RPC, write or path wire.
use crate::{App,DirectoryLifetime,cache_read::CacheRead,replies::Selection,wire::{Failure,Result,Thread}};
use ch_core::runtime::{AccountStorageBinding,AccountStorageObservation,Core,CoreChange};
use ch_db::{Db,types::MessageRow};
use ch_protocol::{common::is_valid_id,dto::Media};
use futures_util::FutureExt;
use serde_json::{Value,json};
use std::{collections::BTreeMap,panic::AssertUnwindSafe,path::PathBuf,sync::{Arc,Mutex},time::Duration};
use tokio::{sync::{Notify,OwnedSemaphorePermit,Semaphore,oneshot},task::JoinHandle,time::Instant};
use tokio_util::sync::CancellationToken;

mod format;
pub(crate) use format::matches_audio_extension;
mod static_image;

pub(crate) const STATIC_IMAGE_MAX_BYTES: usize = static_image::LIMIT;

pub(crate) fn static_image_mime(bytes: &[u8]) -> Result<&'static str> {
    Ok(static_image::recognize(bytes)?.mime)
}
mod sticker_webm;
mod emoji_animation;
mod ranges;
mod reaction_effect;
#[cfg(all(target_os="linux",any(test,feature="native-media-smoke")))]
mod fixtures;
#[cfg(all(target_os="linux",feature="native-media-smoke"))]
mod smoke;
#[cfg(all(target_os="linux",feature="native-media-smoke"))]
mod thumbnail_smoke;
#[cfg(all(target_os="linux",feature="native-media-smoke"))]
mod profile_photo_smoke;
#[cfg(all(target_os="linux",feature="native-media-smoke"))]
mod clip_smoke;
#[cfg(all(target_os="linux",feature="native-media-smoke"))]
pub use smoke::CachedMediaSmokeAsset;
const FILE_LIMIT:u64=64*1024*1024;
const JOBS:u32=4;
const SESSIONS:usize=2;
const CHAT_THUMBNAIL_JOBS:u32=8;
const CHAT_THUMBNAIL_SESSIONS:usize=24;
const IDLE:Duration=Duration::from_secs(60);
const HARD:Duration=Duration::from_secs(30*60);

/// Internal native transport input. It grants no path or arbitrary URL access.
pub struct CachedMediaRequest {
    /// Opaque token issued by this application's actual cached-media open.
    pub session_id:String,
    /// One bounded HTTP bytes range; HEAD ignores its value.
    pub range:Option<String>,
    /// Validate metadata and send no bytes when true.
    pub head:bool,
}
/// Finite response for the trusted native adapter; no filesystem detail escapes.
pub struct CachedMediaResponse {
    /// HTTP status from a fixed response vocabulary.
    pub status:u16,
    /// Safe content type proved from actual bounded file headers, or static text.
    pub content_type:&'static str,
    /// Exact response length; HEAD reports the corresponding GET length.
    pub content_length:u64,
    /// Truthful single-range bounds, or an unsatisfied range's full length.
    pub content_range:Option<String>,
    /// Complete bounded response buffer, empty for HEAD. Not a streaming body.
    pub body:Vec<u8>,
}
fn lock<T>(value:&Mutex<T>)->std::sync::MutexGuard<'_,T> {value.lock().unwrap_or_else(std::sync::PoisonError::into_inner)}
pub(crate) fn valid_token(token:&str)->bool {token.len()==32&&token.bytes().all(|byte|byte.is_ascii_digit()||(b'a'..=b'f').contains(&byte))}
fn random_token()->Result<String> {let mut bytes=[0u8;16];getrandom::fill(&mut bytes).map_err(|_|Failure::Internal)?;Ok(bytes.iter().map(|byte|format!("{byte:02x}")).collect())}
fn cache_error(error:crate::cache_file::CacheFileError)->Failure {match error {
    crate::cache_file::CacheFileError::TooLarge|crate::cache_file::CacheFileError::Unsupported=>Failure::Unsupported,
    _=>Failure::Conflict,
}}
impl CachedMediaResponse {
    fn error(status:u16,head:bool)->Self {
        let text=b"Cached media is unavailable.";
        Self {status,content_type:"text/plain; charset=utf-8",content_length:text.len() as u64,content_range:None,body:if head {Vec::new()} else {text.to_vec()}}
    }
}
fn status(error:Failure)->u16 {match error {Failure::Invalid=>400,Failure::Missing=>404,Failure::Unsupported=>415,Failure::Conflict=>409,Failure::Internal=>500,_=>503}}

#[derive(Clone,PartialEq)]
struct Identity {
    parent:(i64,i64,String),topic:Option<(i64,i64)>,row:i64,birth:i64,conversation:i64,
    message:String,message_topic:Option<String>,sent:i64,direction:String,sender:Option<String>,
}
struct HistoryTarget {generation:ch_db::HistoryGeneration,lease:Arc<ch_core::history::HistoryReadLease>,thread:Thread,id:String,row_key:i64,attachment_id:Option<String>,identity:Identity,media:Media,path:PathBuf}
fn owner_check(db:&Db,binding:&AccountStorageBinding)->Result<()> {
    let owner=binding.owner();
    if binding.is_revoked() || !ch_db::get_account(db.conn(),&owner.account_id)?.is_some_and(|current|current.plugin_id==owner.plugin_id&&current.created_at==owner.created_at) {return Err(Failure::Conflict);}Ok(())
}
// Optional additional proof for gallery navigation. Original History owner,
// exact row/member, source identity and generation checks remain mandatory.
#[cfg(target_os="linux")]
struct MediaRequest {
    selection: Selection,
    attachment_id: Option<String>,
    gallery_fingerprint: Option<Value>,
}

#[cfg(target_os="linux")]
fn parse_gallery_fingerprint(raw: &str) -> Result<Value> {
    if raw.len() > 32768 {
        return Err(Failure::Invalid);
    }
    let value: Value = serde_json::from_str(raw).map_err(|_| Failure::Invalid)?;
    let fields = value.as_array().ok_or(Failure::Invalid)?;
    if !(8..=9).contains(&fields.len()) {
        return Err(Failure::Invalid);
    }
    Ok(value)
}

impl HistoryTarget {
    fn capture(db:&Db,binding:&AccountStorageBinding,thread:Thread,id:String,row_key:i64,lease:Arc<ch_core::history::HistoryReadLease>,attachment_id:Option<&str>)->Result<Self> {
        owner_check(db,binding)?;
        let chat=ch_db::get_conversation(db.conn(),&thread.account_id,&thread.chat_id)?.filter(|row|!row.is_gone).ok_or(Failure::Missing)?;
        let row=ch_db::get_message(db.conn(),chat.id,&id)?.ok_or(Failure::Missing)?;
        let topic=row.topic_id.as_ref().map(|id|ch_db::get_topic(db.conn(),chat.id,id)).transpose()?.flatten();
        if row.topic_id.is_some()&&topic.as_ref().is_none_or(|row|row.is_gone) {return Err(Failure::Missing);}
        if row.id!=row_key || thread.topic_id.is_some()&&row.topic_id!=thread.topic_id || row.is_deleted() || row.is_scheduled || id.starts_with("local:")
            || !matches!(row.direction.as_str(),"in"|"out") || matches!(row.delivery.as_deref(),Some("sending"|"failed")) {return Err(Failure::Conflict);}
        let mut media=match attachment_id {
            Some(id) if binding.owner().plugin_id=="max" => crate::album::selected(db,&thread.account_id,&row,id)?.0,
            Some(_) => return Err(Failure::Unsupported),
            None => row.media.clone().ok_or(Failure::Missing)?,
        };
        if serde_json::to_vec(&media).map_err(|_|Failure::Internal)?.len()>16384 {return Err(Failure::Unsupported);}
        let path=media.path.take().filter(|path|!path.is_empty()&&path.len()<=8192).ok_or(Failure::Missing)?;
        media.thumb_path=None;
        let identity=Self::identity((chat.id,chat.created_at,chat.kind),topic.map(|row|(row.id,row.created_at)),&row);
        let generation=ch_db::history_generation(db.conn(),chat.id)?;lease.check_generation(db.conn(),&generation)?;
        Ok(Self {generation,lease,thread,id,row_key,attachment_id:attachment_id.map(str::to_owned),identity,media,path:PathBuf::from(path)})
    }
    #[cfg(target_os="linux")]
    fn check_gallery_fingerprint(&self, expected: &Value) -> Result<()> {
        if !matches!(self.media.kind.as_str(), "photo" | "video" | "voice" | "music") {
            return Err(Failure::Conflict);
        }
        // Match the exact redacted History fields. Paths and file identities
        // remain internal and are verified by the ordinary cache-file checks.
        let attachment = crate::projection::attachment_view(&self.media);
        let media_kind = self.attachment_id.is_none().then_some(self.media.kind.as_str());
        let mut current = vec![
            json!(self.identity.row.to_string()),
            json!(self.identity.message),
            json!(self.identity.message_topic),
            json!(self.identity.direction),
            json!(self.identity.sent.to_string()),
            json!(false),
            json!(media_kind),
            json!([attachment["kind"], attachment["name"], attachment["mime"], attachment["bytes"],
                attachment["width"], attachment["height"], attachment["durationSeconds"], attachment["hasSpoiler"]]),
        ];
        if let Some(id) = &self.attachment_id {
            current.push(json!(id));
        }
        if expected != &Value::Array(current) {
            return Err(Failure::Conflict);
        }
        Ok(())
    }

    fn identity(parent:(i64,i64,String),topic:Option<(i64,i64)>,row:&MessageRow)->Identity {
        Identity {parent,topic,row:row.id,birth:row.created_at,conversation:row.conversation_id,message:row.message_id.clone(),
            message_topic:row.topic_id.clone(),sent:row.sent_at,direction:row.direction.clone(),sender:row.sender_id.clone()}
    }
    fn check(&self,db:&Db,binding:&AccountStorageBinding)->Result<()> {
        self.lease.check_generation(db.conn(),&self.generation)?;
        let current=Self::capture(db,binding,self.thread.clone(),self.id.clone(),self.row_key,self.lease.clone(),self.attachment_id.as_deref())?;
        if current.generation!=self.generation||current.identity!=self.identity || current.media!=self.media || current.path!=self.path {return Err(Failure::Conflict);}Ok(())
    }
}
/// Internal purpose target minted only by the original sticker-read proof.
/// It carries no renderer-selected file or fabricated History/message identity.
pub(crate) struct StickerThumbnailTarget {
    pub(crate) owner:AccountStorageObservation,
    pub(crate) run:CancellationToken,
    pub(crate) scope:CancellationToken,
    pub(crate) check:Arc<dyn Fn()->Result<()>+Send+Sync>,
    pub(crate) admission:Arc<dyn Fn()->Result<()>+Send+Sync>,
}
/// Independent full-video purpose, minted only by a Video row clip proof.
pub(crate) struct StickerClipTarget {
    pub(crate) owner:AccountStorageObservation,
    pub(crate) run:CancellationToken,
    pub(crate) scope:CancellationToken,
    pub(crate) check:Arc<dyn Fn()->Result<()>+Send+Sync>,
    pub(crate) admission:Arc<dyn Fn()->Result<()>+Send+Sync>,
}
/// Purpose-issued GIF file authority backed by the original saved catalog.
pub(crate) struct SavedGifTarget {
    pub(crate) owner: AccountStorageObservation,
    pub(crate) run: CancellationToken,
    pub(crate) scope: CancellationToken,
    pub(crate) mode: crate::pinned::SavedGifMode,
    pub(crate) check: Arc<dyn Fn() -> Result<()> + Send + Sync>,
    pub(crate) admission: Arc<dyn Fn() -> Result<()> + Send + Sync>,
}
/// Explicit original emoji selection. Custom message selections additionally bind the real row.
pub(crate) struct EmojiTarget {
    pub(crate) owner: AccountStorageObservation,
    pub(crate) run: CancellationToken,
    pub(crate) scope: CancellationToken,
    pub(crate) animated_only: bool,
    pub(crate) db_check: Option<Arc<ProfilePhotoDbCheck>>,
    pub(crate) check: Arc<dyn Fn() -> Result<()> + Send + Sync>,
    pub(crate) admission: Arc<dyn Fn() -> Result<()> + Send + Sync>,
}
pub(crate) type ProfilePhotoDbCheck = dyn Fn(&Db)->Result<()>+Send+Sync;
/// Genuine original profile read purpose; metadata only after installation.
pub(crate) struct ProfilePhotoTarget {
    pub(crate) user_id:String,
    pub(crate) owner:AccountStorageObservation,
    pub(crate) run:CancellationToken,
    pub(crate) scope:CancellationToken,
    pub(crate) check:Arc<dyn Fn()->Result<()>+Send+Sync>,
    pub(crate) db_check:Arc<ProfilePhotoDbCheck>,
    pub(crate) admission:Arc<dyn Fn()->Result<()>+Send+Sync>,
}
/// Original reaction document authority, anchored to its message and context.
/// The plugin supplies bounded decompressed TGS JSON; no wire path is accepted.
pub(crate) struct ReactionEffectTarget {
    pub(crate) owner:AccountStorageObservation,
    pub(crate) run:CancellationToken,
    pub(crate) scope:CancellationToken,
    pub(crate) check:Arc<dyn Fn()->Result<()>+Send+Sync>,
    pub(crate) db_check:Arc<ProfilePhotoDbCheck>,
    pub(crate) admission:Arc<dyn Fn()->Result<()>+Send+Sync>,
}
pub(crate) struct ScopedPreviewTarget {
    pub(crate) owner:AccountStorageObservation,
    pub(crate) run:CancellationToken,
    pub(crate) scope:CancellationToken,
    pub(crate) video:bool,
    pub(crate) check:Arc<dyn Fn()->Result<()>+Send+Sync>,
    pub(crate) db_check:Arc<ProfilePhotoDbCheck>,
}
struct ChatThumbnailTarget {
    owner: AccountStorageObservation,
    thread: Thread,
    thumbnail: crate::projection::ChatThumbnail,
    privacy: CancellationToken,
    caller: CancellationToken,
}
enum Target {ReactionEffect(Box<ReactionEffectTarget>),History(Box<HistoryTarget>),StickerThumbnail(Box<StickerThumbnailTarget>),StickerClip(Box<StickerClipTarget>),ProfilePhoto(Box<ProfilePhotoTarget>),SavedGif(Box<SavedGifTarget>),Emoji(Box<EmojiTarget>),ScopedPreview(Box<ScopedPreviewTarget>),ChatThumbnail(Box<ChatThumbnailTarget>)}
impl Target {
    fn is_chat_thumbnail(&self) -> bool { matches!(self, Self::ChatThumbnail(_)) }
    fn clear_thread(&self) -> Option<&Thread> {
        match self { Self::History(target) => Some(&target.thread), Self::ChatThumbnail(target) => Some(&target.thread), _ => None }
    }
    fn uses_scoped_snapshot(&self)->bool {matches!(self,Self::ProfilePhoto(_)|Self::Emoji(_)|Self::ScopedPreview(_)|Self::ReactionEffect(_)|Self::ChatThumbnail(_))}
    fn purpose_owner(&self)->Result<&AccountStorageObservation> {match self {Self::ReactionEffect(t)=>Ok(&t.owner),Self::StickerThumbnail(t)=>Ok(&t.owner),Self::StickerClip(t)=>Ok(&t.owner),Self::ProfilePhoto(t)=>Ok(&t.owner),Self::SavedGif(t)=>Ok(&t.owner),Self::Emoji(t)=>Ok(&t.owner),Self::ScopedPreview(t)=>Ok(&t.owner),Self::ChatThumbnail(t)=>Ok(&t.owner),_=>Err(Failure::Internal)}}
    fn admission(&self)->Result<()> {match self {Self::ReactionEffect(target)=>(target.admission)(),Self::History(_)=>Ok(()),Self::StickerThumbnail(target)=>(target.admission)(),Self::StickerClip(target)=>(target.admission)(),Self::ProfilePhoto(target)=>(target.admission)(),Self::SavedGif(target)=>(target.admission)(),Self::Emoji(target)=>(target.admission)(),Self::ScopedPreview(_)|Self::ChatThumbnail(_)=>Ok(())}}
    fn control(&self)->Result<()> {match self {Self::ReactionEffect(target)=>(target.check)(),Self::History(_)=>Ok(()),Self::StickerThumbnail(target)=>(target.check)(),Self::StickerClip(target)=>(target.check)(),Self::ProfilePhoto(target)=>(target.check)(),Self::SavedGif(target)=>(target.check)(),Self::Emoji(target)=>(target.check)(),Self::ScopedPreview(target)=>(target.check)(),Self::ChatThumbnail(target)=>if target.owner.is_revoked()||target.privacy.is_cancelled()||target.caller.is_cancelled(){Err(Failure::Conflict)}else{Ok(())}}}
    fn revocations(&self)->(CancellationToken,CancellationToken) {match self {
        Self::History(_)=>(CancellationToken::new(),CancellationToken::new()),
        Self::ReactionEffect(target)=>(target.run.clone(),target.scope.clone()),
        Self::StickerThumbnail(target)=>(target.run.clone(),target.scope.clone()),
        Self::StickerClip(target)=>(target.run.clone(),target.scope.clone()),
        Self::ProfilePhoto(target)=>(target.run.clone(),target.scope.clone()),
        Self::SavedGif(target)=>(target.run.clone(),target.scope.clone()),
        Self::Emoji(target)=>(target.run.clone(),target.scope.clone()),
        Self::ScopedPreview(target)=>(target.run.clone(),target.scope.clone()),
        Self::ChatThumbnail(target)=>(target.caller.clone(),target.privacy.clone()),
    }}
    fn check(&self,db:&Db,binding:&AccountStorageBinding)->Result<()> {match self {
        Self::History(target)=>target.check(db,binding),
        Self::ReactionEffect(target)=>{
            owner_check(db,binding)?;
            if target.owner.is_revoked()||target.owner!=binding.observation() {return Err(Failure::Conflict);}
            (target.check)()?;(target.db_check)(db)
        },
        Self::ProfilePhoto(target)=>{
            owner_check(db,binding)?;
            if target.owner.is_revoked()||target.owner!=binding.observation() {return Err(Failure::Conflict);}
            (target.check)()?;(target.db_check)(db)
        },
        Self::StickerThumbnail(target)=>{
            owner_check(db,binding)?;
            if target.owner.is_revoked()||target.owner!=binding.observation() {return Err(Failure::Conflict);}
            (target.check)()
        },
        Self::StickerClip(target)=>{
            owner_check(db,binding)?;
            if target.owner.is_revoked()||target.owner!=binding.observation() {return Err(Failure::Conflict);}
            (target.check)()
        },
        Self::Emoji(target)=>{
            owner_check(db,binding)?;
            if target.owner.is_revoked()||target.owner!=binding.observation() {return Err(Failure::Conflict);}
            (target.check)()?;
            if let Some(check)=&target.db_check {check(db)?;}Ok(())
        },
        Self::ScopedPreview(target)=>{
            owner_check(db,binding)?;
            if target.owner.is_revoked()||target.owner!=binding.observation() {return Err(Failure::Conflict);}
            (target.check)()?;(target.db_check)(db)
        },
        Self::ChatThumbnail(target)=>{
            owner_check(db,binding)?;
            if target.owner.is_revoked()||target.owner!=binding.observation() {return Err(Failure::Conflict);}
            self.control()?;
            crate::projection::chat_thumbnail_paths(db.conn(), &target.thread, &target.thumbnail).map(|_| ())
        },
        Self::SavedGif(target)=>{
            owner_check(db,binding)?;
            if target.owner.is_revoked()||target.owner!=binding.observation() {return Err(Failure::Conflict);}
            (target.check)()
        },
    }}
}
struct Session {
    // Close real descriptors before account lease/actual directory ownership.
    source:CacheRead,
    binding:Arc<AccountStorageBinding>,
    _capacity:OwnedSemaphorePermit,
    target:Target,format:format::Format,length:u64,cancel:CancellationToken,
    born:Instant,last:Mutex<Instant>,wake:Arc<Notify>,_directory:DirectoryLifetime,
}
impl Session {
    fn control(&self,service:&Service)->Result<()> {
        service.control()?;self.target.control()?;
        if self.cancel.is_cancelled()||self.binding.is_revoked()||Instant::now()>=self.born+HARD||Instant::now()>=*lock(&self.last)+IDLE {return Err(Failure::Conflict);}Ok(())
    }
    fn io_control(&self,service:&Service)->Result<()> {
        self.control(service)?;
        #[cfg(target_os="linux")]
        {
            service.core.stage_mutations().check_binding(&self.binding).map_err(|_|Failure::Conflict)?;
            self.source._directory.0.check_for(&self.source.owner_root).map_err(|_|Failure::Conflict)?;
        }
        Ok(())
    }
    fn descriptor(&self,id:&str)->Value {
        let mut value=json!({"sessionId":id,"kind":self.format.kind,"mime":self.format.mime,"byteLength":self.length.to_string()});
        if let Target::History(target)=&self.target {value["historyGeneration"]=json!(crate::projection::generation(&target.generation));}value
    }
}
struct Life {_job:OwnedSemaphorePermit,_directory:DirectoryLifetime}
#[cfg(test)]
type MediaCheckpoint=Arc<dyn Fn(&'static str)+Send+Sync>;
#[derive(Default)]
struct State {closed:bool,entries:BTreeMap<String,Arc<Session>>,tasks:Vec<JoinHandle<()>>,thumbnail_privacy:CancellationToken}
pub(crate) struct Service {
    core:Arc<Core>,db:Arc<Mutex<Db>>,directory:DirectoryLifetime,history:ch_core::history::History,stop:CancellationToken,
    jobs:Arc<Semaphore>,capacity:Arc<Semaphore>,state:Mutex<State>,
    #[cfg(target_os = "linux")]
    pub(crate) avatar_producers: Arc<tokio::sync::RwLock<()>>,
    thumbnail_jobs:Arc<Semaphore>,thumbnail_capacity:Arc<Semaphore>,
    #[cfg(test)] checkpoint:Mutex<Option<MediaCheckpoint>>,
}
impl Service {
    pub(crate) fn new(core:Arc<Core>,db:Arc<Mutex<Db>>,directory:DirectoryLifetime,history:ch_core::history::History)->Arc<Self> {
        let mut changes=core.subscribe();
        let service=Arc::new(Self {core,db,directory,history,stop:CancellationToken::new(),jobs:Arc::new(Semaphore::new(JOBS as usize)),capacity:Arc::new(Semaphore::new(SESSIONS)),state:Mutex::default(),
            #[cfg(target_os = "linux")]
            avatar_producers: Arc::new(tokio::sync::RwLock::new(())),
            thumbnail_jobs:Arc::new(Semaphore::new(CHAT_THUMBNAIL_JOBS as usize)),thumbnail_capacity:Arc::new(Semaphore::new(CHAT_THUMBNAIL_SESSIONS)),#[cfg(test)] checkpoint:Mutex::default()});
        let weak=Arc::downgrade(&service);let stop=service.stop.clone();
        lock(&service.state).tasks.push(tokio::spawn(async move {
            loop {tokio::select! {
                _=stop.cancelled()=>break,
                event=changes.recv()=>match event {
                    Ok(CoreChange::StorageUnavailable)=>{if let Some(service)=weak.upgrade() {service.close();}break;},
                    Ok(CoreChange::Local {applied,..}) if applied.event=="local.history_clear"=>{if let Some(service)=weak.upgrade() {
                        let mut state=lock(&service.state);state.entries.retain(|_,session| {
                            if session.target.clear_thread().is_some_and(|thread| thread.account_id==applied.account_id&&applied.changes.iter().any(|change|matches!(change,ch_core::ingest::Change::ConversationUpserted {chat_id,..} if chat_id==&thread.chat_id))) {session.cancel.cancel();false}else{true}
                        });
                    }},
                    Err(tokio::sync::broadcast::error::RecvError::Closed)=>break,
                    _=>{if let Some(service)=weak.upgrade() {
                        if service.core.storage_failed() {service.close();break;}
                        #[cfg(test)] service.at("control_sweep");
                        let mut state=lock(&service.state);state.entries.retain(|_,session| {
                            if matches!(session.target,Target::ReactionEffect(_)|Target::StickerThumbnail(_)|Target::StickerClip(_)|Target::ProfilePhoto(_)|Target::SavedGif(_)|Target::Emoji(_)|Target::ScopedPreview(_))&&session.target.control().is_err() {session.cancel.cancel();false}else{true}
                        });
                    }},
                },
            }}
        }));service
    }
    fn control(&self)->Result<()> {
        if self.core.storage_failed() {return Err(Failure::StorageUnavailable);}
        if self.stop.is_cancelled() {return Err(Failure::Unavailable);}Ok(())
    }
    #[cfg(test)] pub(crate) fn test_checkpoint(&self,hook:Option<MediaCheckpoint>) {*lock(&self.checkpoint)=hook;}
    #[cfg(test)] fn at(&self,phase:&'static str) {let hook=lock(&self.checkpoint).clone();if let Some(hook)=hook {hook(phase);}}
    fn life(&self,state:&State,thumbnail:bool)->Result<Arc<Life>> {
        self.control()?;if state.closed {return Err(Failure::Unavailable);}
        let jobs=if thumbnail {&self.thumbnail_jobs}else{&self.jobs};
        let job=jobs.clone().try_acquire_owned().map_err(|_|Failure::Conflict)?;
        Ok(Arc::new(Life {_job:job,_directory:self.directory.clone()}))
    }
    pub(crate) fn invalidate_all(&self) {
        let mut state=lock(&self.state);
        state.thumbnail_privacy.cancel();
        state.thumbnail_privacy=CancellationToken::new();
        for session in state.entries.values() {session.cancel.cancel();}
        state.entries.clear();
    }
    pub(crate) fn close(&self) {
        let mut state=lock(&self.state);state.closed=true;self.stop.cancel();
        state.thumbnail_privacy.cancel();
        for session in state.entries.values() {session.cancel.cancel();}state.entries.clear();
    }
    pub(crate) async fn drain(&self) {
        self.close();let tasks=std::mem::take(&mut lock(&self.state).tasks);for task in tasks {let _=task.await;}
        let _settled=self.jobs.clone().acquire_many_owned(JOBS).await;
        let _thumbnails=self.thumbnail_jobs.clone().acquire_many_owned(CHAT_THUMBNAIL_JOBS).await;
    }
    pub(crate) fn invalidate_profile_photo(&self,account:&str,user:&str) {
        lock(&self.state).entries.retain(|_,session| {
            if matches!(&session.target,Target::ProfilePhoto(target) if target.owner.owner().account_id==account&&target.user_id==user) {session.cancel.cancel();false} else {true}
        });
    }
    pub(crate) fn close_session(&self,id:&str)->Result<Value> {
        if !valid_token(id) {return Err(Failure::Invalid);}
        if let Some(session)=lock(&self.state).entries.remove(id) {session.cancel.cancel();}Ok(Value::Null)
    }
    pub(crate) async fn open(self:&Arc<Self>,thread:Thread,selection:Selection,attachment_id:Option<String>,
        gallery_fingerprint:Option<String>,owner:AccountStorageObservation)->Result<Value> {
        if !is_valid_id(&thread.account_id)||!is_valid_id(&thread.chat_id)||thread.topic_id.as_deref().is_some_and(|id|!is_valid_id(id))||owner.owner().account_id!=thread.account_id {return Err(Failure::Invalid);}
        if attachment_id.as_deref().is_some_and(|id|!crate::album::valid_id(id)) {return Err(Failure::Invalid);}
        #[cfg(not(target_os="linux"))] {let _=(selection,owner,attachment_id,gallery_fingerprint);return Err(Failure::Unsupported);}
        #[cfg(target_os="linux")]
        {
            let request = MediaRequest {
                selection,
                attachment_id,
                gallery_fingerprint: gallery_fingerprint.as_deref().map(parse_gallery_fingerprint).transpose()?,
            };
            let (send,receive)=oneshot::channel();
            {
                let mut state=lock(&self.state);let life=self.life(&state,false)?;
                let capacity=self.capacity.clone().try_acquire_owned().map_err(|_|Failure::Conflict)?;let service=self.clone();
                state.tasks.retain(|task|!task.is_finished());
                state.tasks.push(tokio::spawn(async move {
                    let result=AssertUnwindSafe(service.open_work(thread,request,owner,capacity,life)).catch_unwind().await.unwrap_or(Err(Failure::Internal));let _=send.send(result);
                }));
            }
            receive.await.map_err(|_|Failure::Unavailable)?
        }
    }
    #[cfg(target_os="linux")]
    async fn open_work(self:&Arc<Self>,thread:Thread,request:MediaRequest,owner:AccountStorageObservation,capacity:OwnedSemaphorePermit,life:Arc<Life>)->Result<Value> {
        self.control()?;
        let binding=Arc::new(self.core.accounts().storage_binding_for_observation(&owner).await?);
        self.control()?;if owner.is_revoked() {return Err(Failure::Conflict);}
        let lease=Arc::new(self.history.projection_lease(&owner).await?);
        let row_key=request.selection.row_key.parse::<i64>().map_err(|_|Failure::Invalid)?;
        let service=self.clone();let actual=life.clone();let _life=life;let session=tokio::task::spawn_blocking(move|| {
            let _actual=actual;service.control()?;
            service.core.stage_mutations().check_binding(&binding).map_err(|_|Failure::Conflict)?;
            let target=service.snapshot(&binding,|db| {
                let target = HistoryTarget::capture(db,&binding,thread,request.selection.message_id,row_key,lease,request.attachment_id.as_deref())?;
                if let Some(expected) = &request.gallery_fingerprint {
                    target.check_gallery_fingerprint(expected)?;
                }
                Ok(target)
            })?;
            let root=service.core.host().config().cache_dir(&binding.owner().account_id);
            #[cfg(test)] service.at("history_file_open");
            let source=CacheRead::open(&service.core,service.directory.clone(),&root,&target.path).map_err(cache_error)?;
            let length=source.file.metadata().byte_len;
            if length==0||length>FILE_LIMIT {return Err(Failure::Unsupported);}
            let header=source.file.read_range(0,length.min(65536) as u32,||service.control().is_ok()&&!binding.is_revoked()).map_err(cache_error)?;
            let format=format::recognize(&header,length,&target.media)?;
            let now=Instant::now();let session=Arc::new(Session {source,binding,_capacity:capacity,target:Target::History(Box::new(target)),format,length,cancel:CancellationToken::new(),born:now,last:Mutex::new(now),wake:Arc::new(Notify::new()),_directory:service.directory.clone()});
            service.check_target(&session.binding,&session.target)?;
            session.source.file.check_unchanged().map_err(cache_error)?;session.io_control(&service)?;
            #[cfg(test)] service.at("opened");
            Ok::<_,Failure>(session)
        }).await.map_err(|_|Failure::Internal)??;
        self.control()?;session.control(self)?;self.install(session)
    }
    pub(crate) async fn open_reaction_effect(self:&Arc<Self>,target:ReactionEffectTarget,path:PathBuf,actual:Arc<dyn Send+Sync>)->Result<Value> {
        self.open_purpose(Target::ReactionEffect(Box::new(target)),Some(path),Some(actual)).await
    }
    pub(crate) async fn open_sticker_thumbnail(self:&Arc<Self>,target:StickerThumbnailTarget,path:PathBuf)->Result<Value> {
        self.open_purpose(Target::StickerThumbnail(Box::new(target)),Some(path),None).await
    }
    pub(crate) async fn open_sticker_clip(self:&Arc<Self>,target:StickerClipTarget,path:PathBuf)->Result<Value> {
        self.open_purpose(Target::StickerClip(Box::new(target)),Some(path),None).await
    }
    pub(crate) async fn open_saved_gif_media(self: &Arc<Self>, target: SavedGifTarget, path: PathBuf, actual: Arc<dyn Send + Sync>) -> Result<Value> {
        self.open_purpose(Target::SavedGif(Box::new(target)), Some(path), Some(actual)).await
    }
    pub(crate) async fn open_emoji_media(self: &Arc<Self>, target: EmojiTarget, path: PathBuf, actual: Arc<dyn Send + Sync>) -> Result<Value> {
        self.open_purpose(Target::Emoji(Box::new(target)), Some(path), Some(actual)).await
    }
    pub(crate) async fn open_profile_photo(self:&Arc<Self>,target:ProfilePhotoTarget,path:PathBuf,actual:Arc<dyn Send+Sync>)->Result<Value> {
        self.open_purpose(Target::ProfilePhoto(Box::new(target)),Some(path),Some(actual)).await
    }
    pub(crate) async fn open_scoped_preview(self:&Arc<Self>,target:ScopedPreviewTarget,path:PathBuf,actual:Arc<dyn Send+Sync>)->Result<Value> {
        self.open_purpose(Target::ScopedPreview(Box::new(target)),Some(path),Some(actual)).await
    }

    pub(crate) async fn open_chat_thumbnail(self: &Arc<Self>, thread: Thread, thumbnail: crate::projection::ChatThumbnail, caller: CancellationToken) -> Result<Value> {
        if !is_valid_id(&thread.account_id) || !is_valid_id(&thread.chat_id) || thread.topic_id.is_some() || !thumbnail.valid() {
            return Err(Failure::Invalid);
        }
        if !cfg!(target_os = "linux") || caller.is_cancelled() { return Ok(Value::Null); }
        let privacy = lock(&self.state).thumbnail_privacy.child_token();
        let owner = match self.core.accounts().storage_observation_for(&thread.account_id).await {
            Ok(owner) => owner,
            Err(error) => return match Failure::from(error) {
                Failure::Missing | Failure::Conflict => Ok(Value::Null),
                error => Err(error),
            },
        };
        let target = Target::ChatThumbnail(Box::new(ChatThumbnailTarget { owner, thread, thumbnail, privacy, caller }));
        match self.open_purpose(target, None, None).await {
            Err(Failure::Missing | Failure::Conflict | Failure::Unsupported) => Ok(Value::Null),
            result => result,
        }
    }

    async fn open_purpose(self:&Arc<Self>,target:Target,path:Option<PathBuf>,actual:Option<Arc<dyn Send+Sync>>)->Result<Value> {
        #[cfg(not(target_os="linux"))] {let _=(target,path,actual);return Err(Failure::Unsupported);}
        #[cfg(target_os="linux")]
        {
            target.control()?;target.admission()?;
            let (send,receive)=oneshot::channel();
            {
                let is_thumbnail = target.is_chat_thumbnail();
                let mut state=lock(&self.state);let life=self.life(&state,is_thumbnail)?;
                let slots=if is_thumbnail {&self.thumbnail_capacity}else{&self.capacity};
                let capacity=slots.clone().try_acquire_owned().map_err(|_|Failure::Conflict)?;let service=self.clone();
                state.tasks.retain(|task|!task.is_finished());
                state.tasks.push(tokio::spawn(async move {
                    let result=AssertUnwindSafe(service.open_purpose_work(target,path,capacity,life,actual)).catch_unwind().await.unwrap_or(Err(Failure::Internal));
                    if let Err(Ok(value))=send.send(result)&&let Some(id)=value["sessionId"].as_str() {let _=service.close_session(id);}
                }));
            }
            receive.await.map_err(|_|Failure::Unavailable)?
        }
    }
    #[cfg(target_os="linux")]
    async fn open_purpose_work(self:&Arc<Self>,target:Target,path:Option<PathBuf>,capacity:OwnedSemaphorePermit,life:Arc<Life>,external:Option<Arc<dyn Send+Sync>>)->Result<Value> {
        self.control()?;target.control()?;target.admission()?;
        let binding=Arc::new(self.core.accounts().storage_binding_for_observation(target.purpose_owner()?).await?);
        self.control()?;target.control()?;target.admission()?;
        let service=self.clone();let actual=life.clone();let _life=life;let external_worker=external.clone();let _external=external;
        let session=tokio::task::spawn_blocking(move||->Result<Arc<Session>> {
            let (_actual,_external)=(actual,external_worker);service.control()?;target.control()?;target.admission()?;
            service.core.stage_mutations().check_binding(&binding).map_err(|_|Failure::Conflict)?;
            let paths = match &target {
                Target::ChatThumbnail(target) => service.snapshot(&binding, |db| {
                    crate::projection::chat_thumbnail_paths(db.conn(), &target.thread, &target.thumbnail)
                })?,
                _ => vec![path.ok_or(Failure::Internal)?],
            };
            let mut paths = paths.into_iter();
            let first = paths.next().ok_or(Failure::Missing)?;
            let mut opened = service.open_purpose_source(&binding, &target, &first);
            if opened.is_err() && let Some(fallback) = paths.next() {
                opened = service.open_purpose_source(&binding, &target, &fallback);
            }
            let (source,length,format) = opened?;
            let now=Instant::now();let session=Arc::new(Session {source,binding,_capacity:capacity,target,format,length,cancel:CancellationToken::new(),born:now,last:Mutex::new(now),wake:Arc::new(Notify::new()),_directory:service.directory.clone()});
            #[cfg(test)] if session.target.is_chat_thumbnail() { service.at("chat_thumbnail_opened"); }
            service.check_target(&session.binding,&session.target)?;
            session.source.file.check_unchanged().map_err(cache_error)?;session.io_control(&service)?;
            #[cfg(test)] service.at(if matches!(session.target,Target::StickerClip(_)) {"clip_opened"}else{"thumbnail_opened"});
            Ok(session)
        }).await.map_err(|_|Failure::Internal)??;
        self.control()?;session.control(self)?;session.target.admission()?;
        if session.target.is_chat_thumbnail() {
            let service = self.clone();
            return self.core.ingest().with_ingest(move |ingest| {
                let db = ingest.db();
                let _snapshot = db.conn().unchecked_transaction().map_err(ch_db::Error::from)?;
                service.check_thumbnail_publication(db, &session)?;
                service.install(session)
            }).await?;
        }
        self.install(session)
    }
    #[cfg(target_os="linux")]
    fn open_purpose_source(&self,binding:&AccountStorageBinding,target:&Target,path:&std::path::Path)->Result<(CacheRead,u64,format::Format)> {
        self.check_target(binding,target)?;
        let root=self.core.host().config().cache_dir(&binding.owner().account_id);
        let source=CacheRead::open(&self.core,self.directory.clone(),&root,path).map_err(cache_error)?;
        let length=source.file.metadata().byte_len;
        let clip=matches!(target,Target::StickerClip(_));
        let gif_clip=matches!(target,Target::SavedGif(t) if matches!(t.mode,crate::pinned::SavedGifMode::Clip));
        let video_preview=matches!(target,Target::ScopedPreview(t) if t.video);
        let limit=if gif_clip||video_preview {16*1024*1024}else if clip {8*1024*1024}else{2*1024*1024};
        if length==0||length>limit {return Err(Failure::Unsupported);}
        let bytes=source.file.read_range(0,length as u32,|| {
            #[cfg(test)] self.at(if clip {"clip_chunk"}else{"thumbnail_chunk"});
            self.control().is_ok()&&!binding.is_revoked()&&target.control().is_ok()&&target.admission().is_ok()
                &&(!target.uses_scoped_snapshot()||self.check_target(binding,target).is_ok())
        }).map_err(cache_error)?;
        let format=if matches!(target,Target::ReactionEffect(_)) {reaction_effect::recognize(&bytes)?}else if gif_clip||video_preview {format::saved_gif_mp4(&bytes)?}else if clip {sticker_webm::recognize(&bytes)?}
            else if let Target::Emoji(emoji)=target {
                if bytes.starts_with(b"\x1a\x45\xdf\xa3") {sticker_webm::recognize_emoji(&bytes)?}
                else if let Ok(format)=emoji_animation::recognize(&bytes) {format}
                else if !emoji.animated_only {static_image::recognize(&bytes)?}
                else {return Err(Failure::Unsupported);}
            }else{static_image::recognize(&bytes)?};
        Ok((source,length,format))
    }
    fn check_target(&self,binding:&AccountStorageBinding,target:&Target)->Result<()> {
        if target.uses_scoped_snapshot() {
            // Every scoped byte checkpoint sees one bound original-row snapshot;
            // the next checkpoint opens a fresh snapshot after concurrent clear.
            return self.snapshot(binding,|db|target.check(db,binding));
        }
        self.control()?;let db=lock(&self.db);owner_check(&db,binding)?;
        // Fresh actual reads after the projection snapshot/file work, so a held
        // old SQLite snapshot cannot conceal the committed clear generation.
        target.check(&db,binding)?;owner_check(&db,binding)?;self.control()
    }
    fn snapshot<T>(&self,binding:&AccountStorageBinding,read:impl FnOnce(&Db)->Result<T>)->Result<T> {
        self.control()?;let db=lock(&self.db);let tx=db.conn().unchecked_transaction().map_err(ch_db::Error::from)?;
        owner_check(&db,binding)?;let value=read(&db)?;owner_check(&db,binding)?;self.control()?;
        tx.commit().map_err(ch_db::Error::from)?;Ok(value)
    }
    fn check_thumbnail_publication(&self, db: &Db, session: &Session) -> Result<()> {
        session.io_control(self)?;
        session.target.check(db, &session.binding)?;
        session.source.file.check_unchanged().map_err(cache_error)?;
        session.io_control(self)
    }
    fn install(self:&Arc<Self>,session:Arc<Session>)->Result<Value> {
        let id=random_token()?;let answer=session.descriptor(&id);let mut state=lock(&self.state);
        if state.closed||state.entries.contains_key(&id) {return Err(Failure::Conflict);}session.control(self)?;session.target.admission()?;
        let weak=Arc::downgrade(self);let stop=self.stop.clone();let revoke=session.binding.revocation();let cancel=session.cancel.clone();let wake=session.wake.clone();let key=id.clone();let (target_run,target_scope)=session.target.revocations();
        state.entries.insert(id,session);state.tasks.retain(|task|!task.is_finished());
        state.tasks.push(tokio::spawn(async move {
            loop {
                let Some(service)=weak.upgrade() else {break;};
                let deadline={let state=lock(&service.state);let Some(session)=state.entries.get(&key) else {break;};let last=*lock(&session.last);(session.born+HARD).min(last+IDLE)};
                drop(service);
                tokio::select! {
                    biased;
                    _=stop.cancelled()=>break,
                    _=revoke.cancelled()=>break,
                    _=target_run.cancelled()=>break,
                    _=target_scope.cancelled()=>break,
                    _=cancel.cancelled()=>break,
                    _=tokio::time::sleep_until(deadline)=>{let Some(service)=weak.upgrade() else {break;};let expired={let state=lock(&service.state);state.entries.get(&key).is_none_or(|session|session.control(&service).is_err())};if expired {break;}},
                    _=wake.notified()=>{},
                }
            }
            if let Some(service)=weak.upgrade() {let _=service.close_session(&key);}
        }));Ok(answer)
    }
    pub(crate) async fn response(self:&Arc<Self>,request:CachedMediaRequest)->CachedMediaResponse {
        if !valid_token(&request.session_id) {return CachedMediaResponse::error(404,request.head);}
        let head=request.head;let (send,receive)=oneshot::channel();
        {
            let mut state=lock(&self.state);
            if let Err(error)=self.control() {return CachedMediaResponse::error(status(error),head);}
            if state.closed {return CachedMediaResponse::error(status(Failure::Unavailable),head);}
            let Some(session)=state.entries.get(&request.session_id).cloned() else {return CachedMediaResponse::error(404,head);};
            let life=match self.life(&state,session.target.is_chat_thumbnail()) {Ok(life)=>life,Err(error)=>return CachedMediaResponse::error(status(error),head)};
            let service=self.clone();state.tasks.retain(|task|!task.is_finished());
            state.tasks.push(tokio::spawn(async move {
                let result=AssertUnwindSafe(service.response_work(session.clone(),request,life.clone())).catch_unwind().await.unwrap_or(Err(Failure::Internal));
                let answer=match result {Ok(answer)=>answer,Err(error)=>{session.cancel.cancel();CachedMediaResponse::error(status(error),head)}};
                if session.target.is_chat_thumbnail() && matches!(answer.status, 200 | 206) {
                    // Publish browser bytes inside the original serialized
                    // writer snapshot, after the actual blocking range worker.
                    let publisher = service.clone();
                    let _ = service.core.ingest().with_ingest(move |ingest| {
                        let _life = life;
                        let db = ingest.db();
                        let snapshot = db.conn().unchecked_transaction();
                        let valid = match &snapshot {
                            Ok(_) => publisher.check_thumbnail_publication(db, &session),
                            Err(_) => Err(Failure::Internal),
                        };
                        let answer = match valid {
                            Ok(()) => answer,
                            Err(error) => {
                                session.cancel.cancel();
                                CachedMediaResponse::error(status(error), head)
                            }
                        };
                        let _ = send.send(answer);
                    }).await;
                } else {
                    let _=send.send(answer);
                }
            }));
        }
        receive.await.unwrap_or_else(|_|CachedMediaResponse::error(503,head))
    }
    async fn response_work(self:&Arc<Self>,session:Arc<Session>,request:CachedMediaRequest,life:Arc<Life>)->Result<CachedMediaResponse> {
        session.control(self)?;let head=request.head;let service=self.clone();let held=session.clone();let actual=life.clone();let _life=life;
        let response=tokio::task::spawn_blocking(move|| -> Result<CachedMediaResponse> {
            let _actual=actual;held.io_control(&service)?;
            service.check_target(&held.binding,&held.target)?;
            let (code,offset,length,content_range)=if request.head {(200,0,held.length,None)} else {
                match ranges::parse(request.range.as_deref(),held.length) {
                    Some(value)=>value,None=>{let mut response=CachedMediaResponse::error(416,false);response.content_range=Some(format!("bytes */{}",held.length));return Ok(response);},
                }
            };
            let body=if request.head {Vec::new()} else {
                held.source.file.read_range(offset,length as u32,|| {
                    #[cfg(test)] service.at("range_chunk");
                    held.io_control(&service).is_ok()&&(!held.target.uses_scoped_snapshot()||service.check_target(&held.binding,&held.target).is_ok())
                }).map_err(cache_error)?
            };
            service.check_target(&held.binding,&held.target)?;
            held.source.file.check_unchanged().map_err(cache_error)?;held.io_control(&service)?;
            #[cfg(test)] service.at("range_final");
            Ok(CachedMediaResponse {status:code,content_type:held.format.mime,content_length:length,content_range,body})
        }).await.map_err(|_|Failure::Internal)??;
        session.control(self)?;
        if !head&&response.status!=416&&!response.body.is_empty() {*lock(&session.last)=Instant::now();session.wake.notify_one();}Ok(response)
    }
}
impl Drop for Service {fn drop(&mut self) {self.stop.cancel();}}
impl App {
    /// Only a live history-view photo can be published to the native clipboard.
    #[cfg(target_os = "linux")]
    pub fn can_copy_cached_image(&self, id: &str) -> bool {
        if self.app_lock.is_locked() || !valid_token(id) {
            return false;
        }
        let service = &self.cached_media;
        let session = lock(&service.state).entries.get(id).cloned();
        session.is_some_and(|session| {
            matches!(&session.target, Target::History(target) if target.media.kind.as_str() == "photo")
                && session.format.kind == "image"
                && session.io_control(service).is_ok()
                && session.source.file.check_unchanged().is_ok()
        })
    }

    /// Publish on the caller's native thread while the original history
    /// session and its current writer snapshot still authorize the image.
    #[cfg(target_os = "linux")]
    pub fn publish_cached_image(&self, id: &str, publish: impl FnOnce()) -> bool {
        self.with_current_history_file(id, |target, session| {
            if target.media.kind.as_str() != "photo" || session.format.kind != "image" {
                return false;
            }
            publish();
            true
        })
    }

    /// Hand off the original validated attachment's parent to a native file manager.
    #[cfg(target_os = "linux")]
    pub fn show_cached_media_folder(&self, id: &str, show: impl FnOnce(&std::path::Path) -> bool) -> bool {
        self.with_current_history_file(id, |target, _| target.path.parent().is_some_and(show))
    }

    #[cfg(target_os = "linux")]
    fn with_current_history_file(&self, id: &str, publish: impl FnOnce(&HistoryTarget, &Session) -> bool) -> bool {
        if !valid_token(id) { return false; }
        let service = &self.cached_media;
        let state = lock(&service.state);
        let Some(session) = state.entries.get(id) else { return false; };
        let Target::History(target) = &session.target else { return false; };
        self.core.ingest().try_read_db(|db| {
            if self.app_lock.is_locked() || session.io_control(service).is_err()
                || session.target.check(db, &session.binding).is_err()
                || session.source.file.check_unchanged().is_err()
            {
                return false;
            }
            publish(target, session)
        }).unwrap_or(false)
    }

    /// Read only bytes from a genuine opened cached-media session. The actual
    /// finite read survives loss of this caller; shutdown drains it before Core.
    pub async fn cached_media_response(&self,request:CachedMediaRequest)->CachedMediaResponse {
        let _privacy=match self.app_lock.access().await {Ok(lease)=>lease,Err(_)=>return CachedMediaResponse::error(423,request.head)};
        self.cached_media.response(request).await
    }
}

#[cfg(all(test,target_os="linux"))]
mod tests;

#[cfg(all(test,target_os="linux"))]
pub(crate) fn sticker_clip_test_bytes()->Vec<u8> {sticker_webm::tests::fixture()}
