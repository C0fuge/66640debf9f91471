//! Bounded original-owner App jobs and guarded canonical metadata.
use crate::{DirectoryLifetime, projection, wire::{Failure,Result,Span,Thread}};
use ch_core::{runtime::{AccountStorageBinding,AccountStorageObservation,Core}};
use ch_db::{Db,ConversationRow,TopicRow};
use ch_protocol::{Capabilities,common::is_valid_id,methods::{PinsListParams,PinsListResult}};
use futures_util::FutureExt;
use serde_json::{Value,json};
use std::{collections::BTreeSet,panic::AssertUnwindSafe,sync::{Arc,Mutex}};
use tokio::{sync::{Semaphore,OwnedSemaphorePermit,oneshot},task::JoinHandle};
use tokio_util::sync::CancellationToken;

const JOBS:u32=4;
const JS_MAX:u64=(1<<53)-1;
#[cfg(test)]
type Checkpoint=dyn Fn(&str)+Send+Sync;
struct Life {_slot:OwnedSemaphorePermit,_directory:DirectoryLifetime}
#[derive(Default)]
struct State {closed:bool,tasks:Vec<JoinHandle<()>>}
pub(crate) struct Service {
    changes:tokio::sync::broadcast::Sender<crate::Invalidation>,
    viewer:Arc<crate::cached_media::Service>,
    photo_contexts:Mutex<profile_photos::Contexts>,
    sticker_packs:Mutex<sticker_packs::Contexts>,
    saved_gifs:Arc<Mutex<saved_gifs::Contexts>>,
    emoji_media:Mutex<emoji_media::Contexts>,
    sticker_history:Mutex<sticker_history::Cursors>,
    sticker_ready:bool,sticker_sends:Arc<Mutex<sticker_sends::Controls>>,
    core:Arc<Core>,db:Arc<Mutex<Db>>,directory:DirectoryLifetime,
    slots:Arc<Semaphore>,state:Mutex<State>,stop:CancellationToken,
    topic_cursors:Mutex<topic_picker::Cursors>,
    folder_contexts:Mutex<chat_folders::Contexts>,
    folder_management:Arc<Mutex<folder_management::Controls>>,
    settings:std::sync::Weak<crate::chat_flags::Service>,
    user_controls:Arc<Mutex<contacts_controls::Registry>>,
    account_sessions:Arc<Mutex<account_sessions::Controls>>,
    account_control_writes:Arc<Mutex<BTreeSet<String>>>,
    sticker_favorites:Arc<Mutex<sticker_favorites::Controls>>,
    bot_reads:Arc<Mutex<contacts_controls::bot_reads::Controls>>,
    forward_reviews:Mutex<message_forward::Reviews>,
    #[cfg(target_os = "linux")]
    attention_reviews: Mutex<unread_attention::Reviews>,
    topic_actions:Arc<Mutex<topic_management::Actions>>,
    scheduled:Arc<Mutex<scheduled::Controls>>,
    cache_sessions:Arc<Mutex<cache_search::Sessions>>,history:ch_core::history::History,replies:Arc<crate::text_admission::Service>,
    #[cfg(test)] checkpoint:Arc<Mutex<Option<Arc<Checkpoint>>>>,
}
enum Job {
    ChatAvatar(Box<chat_avatar::Job>),
    OwnProfileEdit(Box<contacts_controls::own_profile::Job>),
    ProfilePhoto(Box<profile_photos::PhotoJob>),
    FolderManagement(Box<folder_management::Job>),
    Scheduled(Box<scheduled::Job>),
    StickerPack(Box<sticker_packs::Job>),
    StickerHistory(Box<sticker_history::Job>),
    StickerClip(Box<sticker_favorites::ClipJob>),
    SavedGifs(Box<saved_gifs::Job>),
    EmojiMedia(Box<emoji_media::Job>),
    StickerThumbnail(Box<sticker_favorites::ThumbnailJob>),
    Folders(Box<chat_folders::FolderJob>),
    StickerFavorite(Box<sticker_favorites::Job>),
    MessageExtra(Box<contacts_controls::bot_reads::message_extras::Job>),
    EditHistory(Box<edit_history::Job>),
    BotRead(Box<contacts_controls::bot_reads::Job>),
    #[cfg(target_os = "linux")]
    ChannelComment(Box<contacts_controls::bot_reads::comments::Job>),
    AccountSessions(Box<account_sessions::Job>),
    AccountControl(Box<account_controls::Job>),
    ContactControl(Box<contacts_controls::contact_management::Job>),
    UserControl(Box<contacts_controls::Job>),
    OrdinaryAction(Box<ordinary_actions::Action>),
    Forward(Box<message_forward::Job>),
    PollAction(Box<metadata_actions::PollAction>),
    CreatePoll(Box<poll_creation::Job>),
    ReactionAction(Box<reaction_actions::Action>),
    TopicAction(Box<topic_management::Action>),
    CacheSearch(Box<cache_search::SearchJob>),
    GlobalSearch(Box<cache_search::GlobalJob>),
    #[cfg(target_os = "linux")]
    ExportChat(Box<chat_export::Job>),
    #[cfg(target_os = "linux")]
    MarkRead(Box<read_receipts::Job>),
    #[cfg(target_os = "linux")]
    UnreadAttention(Box<unread_attention::Job>),
    #[cfg(target_os = "linux")]
    OpenServicePin(Box<service_pin::Open>),
    HistorySample { thread: Thread, before_at: ch_protocol::Timestamp },
    OpenCached {thread:Thread,message_id:String,limit:u32,context:Option<String>},
    Topics {thread:Thread,source:TopicSource,limit:u32,cursor:Option<String>},
    GetTopic {thread:Thread},
    Pinned {thread:Thread,limit:u32,cursor:Option<String>},
    OwnProfile {account_id:String},
    Members {thread:Thread,filter:ch_protocol::methods::MemberFilter,limit:u32,cursor:Option<String>},
    Media {thread:Thread,kind:ch_protocol::methods::MediaSearchKind,query:Option<String>,limit:u32,cursor:Option<String>},
    SenderProfile {thread:Thread,selection:crate::replies::Selection,owner:Box<AccountStorageObservation>},
    MentionProfile(Box<profile_cards::MentionJob>),
}
#[derive(Clone)]
struct Target {chat:ConversationRow,topic:Option<TopicRow>,generation:ch_db::HistoryGeneration}
impl Target {
    fn capture(db:&Db,thread:&Thread)->Result<Self> {
        let chat=ch_db::get_conversation(db.conn(),&thread.account_id,&thread.chat_id)?
            .filter(|row|!row.is_gone).ok_or(Failure::Missing)?;
        let topic=thread.topic_id.as_ref().map(|id|ch_db::get_topic(db.conn(),chat.id,id)).transpose()?.flatten();
        if thread.topic_id.is_some() && topic.as_ref().is_none_or(|row|row.is_gone) {return Err(Failure::Missing);}
        let generation=ch_db::history_generation(db.conn(),chat.id)?;
        Ok(Self {chat,topic,generation})
    }
    fn check(&self,db:&Db,thread:&Thread)->Result<()> {
        let current=Self::capture(db,thread)?;
        if current.generation!=self.generation||current.chat.id!=self.chat.id || current.chat.created_at!=self.chat.created_at || current.chat.kind!=self.chat.kind
            || current.topic.as_ref().map(|row|(row.id,row.created_at))!=self.topic.as_ref().map(|row|(row.id,row.created_at)) {
            return Err(Failure::Conflict);
        }Ok(())
    }
}
// One bounded safe preview projection; these values never mint cache authority.
fn previews(scope:&Thread,messages:Vec<ch_protocol::dto::Message>)->Result<Vec<Value>> {
    let mut ids=BTreeSet::new();let mut items=Vec::with_capacity(messages.len());
    for message in messages {
        if !is_valid_id(&message.id) || message.id.starts_with("local:") || !ids.insert(message.id.clone())
            || !matches!(&message.direction,ch_protocol::dto::Direction::In|ch_protocol::dto::Direction::Out)
            || message.topic_id.as_deref().is_some_and(|id|!is_valid_id(id))
            || message.chat_id!=scope.chat_id || scope.topic_id.is_some() && message.topic_id!=scope.topic_id {return Err(Failure::Internal);}
        let attachment=message.media.as_ref().map(|media|json!({"kind":media.kind.as_str(),"name":media.filename,
            "mime":media.mime,"bytes":media.bytes.map(|value|value.to_string()),"width":media.width.filter(|value|*value<=JS_MAX),"height":media.height.filter(|value|*value<=JS_MAX),
            "durationSeconds":media.duration.filter(|value|*value<=JS_MAX),"hasSpoiler":media.has_spoiler}));
        let entities=message.entities.unwrap_or_default().into_iter().filter(|span|span.offset<=JS_MAX && span.length<=JS_MAX).map(Span::from).collect::<Vec<_>>();
        items.push(json!({"messageId":message.id,"topicId":message.topic_id,"direction":message.direction,
            "sentAt":message.sent_at.unix_millis().to_string(),"senderName":message.sender_name.or(message.sender_title),
            "text":message.text,"entities":entities,"mediaKind":message.media.map(|media|media.kind),"attachment":attachment,"cachedContext":null}));
    }
    Ok(items)
}
fn filter_cleared(db:&Db,chat:i64,messages:Vec<ch_protocol::dto::Message>)->Result<Vec<ch_protocol::dto::Message>> {
    messages.into_iter().filter_map(|m|match ch_db::history_message_suppressed(db.conn(),chat,&m.id,false) {Ok(true)=>None,Ok(false)=>Some(Ok(m)),Err(e)=>Some(Err(e.into()))}).collect()
}
impl Service {
    pub(crate) fn invalidate_history(&self,account:&str,chat:&str) {
        self.cache_sessions.lock().unwrap_or_else(|e|e.into_inner()).invalidate_history(account,chat);
        self.replies.replies.invalidate_account(account);
        #[cfg(target_os = "linux")]
        self.attention_reviews.lock().unwrap_or_else(|error| error.into_inner()).invalidate_history(account, chat);
    }
    pub(crate) fn new(core:Arc<Core>,db:Arc<Mutex<Db>>,directory:DirectoryLifetime,history:ch_core::history::History,replies:Arc<crate::text_admission::Service>,sticker_ready:bool,profile_consumer:(tokio::sync::broadcast::Sender<crate::Invalidation>,Arc<crate::cached_media::Service>,&Arc<crate::chat_flags::Service>))->Arc<Self> {
        let (changes,viewer,settings)=profile_consumer;
        Arc::new(Self {changes,viewer,settings:Arc::downgrade(settings),photo_contexts:Mutex::default(),saved_gifs:Arc::default(),emoji_media:Mutex::default(),core,db,directory,sticker_ready,sticker_packs:Mutex::default(),sticker_history:Mutex::default(),sticker_sends:Arc::default(),slots:Arc::new(Semaphore::new(JOBS as usize)),state:Mutex::default(),stop:CancellationToken::new(),topic_cursors:Mutex::default(),folder_contexts:Mutex::default(),folder_management:Arc::default(),topic_actions:Arc::default(),
            cache_sessions:Arc::default(),user_controls:Arc::default(),account_sessions:Arc::default(),account_control_writes:Arc::default(),sticker_favorites:Arc::default(),bot_reads:Arc::default(),forward_reviews:Mutex::default(),scheduled:Arc::default(),history,replies,
            #[cfg(target_os = "linux")] attention_reviews: Mutex::default(),
            #[cfg(test)] checkpoint:Arc::default()})
    }
    pub(crate) fn close(&self) {
        self.state.lock().unwrap_or_else(|e|e.into_inner()).closed=true;self.stop.cancel();
        self.photo_contexts.lock().unwrap_or_else(|e|e.into_inner()).close();
        self.saved_gifs.lock().unwrap_or_else(|e|e.into_inner()).close();
        self.emoji_media.lock().unwrap_or_else(|e|e.into_inner()).close();
        self.sticker_packs.lock().unwrap_or_else(|e|e.into_inner()).clear();
        self.sticker_history.lock().unwrap_or_else(|e|e.into_inner()).clear();
        self.folder_management.lock().unwrap_or_else(|e|e.into_inner()).close();
        self.folder_contexts.lock().unwrap_or_else(|e|e.into_inner()).clear();
        self.topic_cursors.lock().unwrap_or_else(|e|e.into_inner()).clear();
        self.topic_actions.lock().unwrap_or_else(|e|e.into_inner()).clear();
        self.cache_sessions.lock().unwrap_or_else(|e|e.into_inner()).clear();
        self.user_controls.lock().unwrap_or_else(|e|e.into_inner()).close();
        self.account_sessions.lock().unwrap_or_else(|e|e.into_inner()).close();
        self.sticker_sends.lock().unwrap_or_else(|e|e.into_inner()).close();
        self.sticker_favorites.lock().unwrap_or_else(|e|e.into_inner()).close();
        self.bot_reads.lock().unwrap_or_else(|e|e.into_inner()).close();
        self.forward_reviews.lock().unwrap_or_else(|e|e.into_inner()).clear();
        self.scheduled.lock().unwrap_or_else(|e|e.into_inner()).close();
    }
    pub(crate) async fn drain_jobs(&self) {
        self.close();let tasks=std::mem::take(&mut self.state.lock().unwrap_or_else(|e|e.into_inner()).tasks);
        for task in tasks {let _=task.await;}
    }
    pub(crate) async fn drain(&self) {
        self.drain_jobs().await;
        let _actual=self.slots.clone().acquire_many_owned(JOBS).await;
    }
    pub(crate) async fn list(self:&Arc<Self>,thread:Thread,limit:u32,cursor:Option<String>)->Result<Value> {
        if !is_valid_id(&thread.account_id) || !is_valid_id(&thread.chat_id)
            || thread.topic_id.as_deref().is_some_and(|id|!is_valid_id(id)) || !(1..=100).contains(&limit)
            || cursor.as_ref().is_some_and(|value|value.is_empty() || value.len()>4096) {return Err(Failure::Invalid);}
        self.admit(Job::Pinned {thread,limit,cursor}).await
    }
    async fn admit(self:&Arc<Self>,job:Job)->Result<Value> {
        self.admit_with(|| Ok(job)).await
    }
    async fn admit_with(self: &Arc<Self>, job: impl FnOnce() -> Result<Job>) -> Result<Value> {
        let (send,receive)=oneshot::channel();
        {
            let mut state=self.state.lock().unwrap_or_else(|e|e.into_inner());
            if state.closed {return Err(Failure::Unavailable);}
            let slot=self.slots.clone().try_acquire_owned().map_err(|_|Failure::Conflict)?;
            // Both actual admissions precede one-use proof consumption. Failed
            // global/forum admission leaves the page's proof untouched.
            let job=match job()? {
                Job::OwnProfileEdit(job)=>Job::OwnProfileEdit(Box::new(job.admit(self)?)),
                Job::FolderManagement(job)=>Job::FolderManagement(Box::new(job.admit(self)?)),
                Job::Folders(job)=>Job::Folders(Box::new(job.admit(self)?)),
                Job::Scheduled(job)=>Job::Scheduled(Box::new(job.admit(self)?)),
                Job::BotRead(job)=>Job::BotRead(Box::new(job.admit(self)?)),
                Job::AccountSessions(job)=>Job::AccountSessions(Box::new(job.admit(self)?)),
                Job::StickerFavorite(job)=>Job::StickerFavorite(Box::new(job.admit(self)?)),
                Job::SavedGifs(job)=>Job::SavedGifs(Box::new(job.admit(self)?)),
                Job::ContactControl(job)=>Job::ContactControl(Box::new(job.admit(self)?)),
                Job::UserControl(job)=>Job::UserControl(Box::new(job.admit(self)?)),
                Job::TopicAction(action)=>Job::TopicAction(Box::new(action.admit(self.topic_actions.clone())?)),
                other=>other,
            };
            let early=match &job {Job::OwnProfileEdit(job)=>job.pending(self),_=>None};
            let mut send=Some(send);
            if let Some(value)=early && send.take().unwrap().send(Ok(value)).is_err()
                && let Job::OwnProfileEdit(job)=&job {job.caller_lost();}
            let life=Arc::new(Life {_slot:slot,_directory:self.directory.clone()});let service=self.clone();
            state.tasks.retain(|task|!task.is_finished());
            let orphan=match &job {Job::ProfilePhoto(job)=>Some(job.viewer()),Job::StickerThumbnail(job)=>Some(job.viewer()),Job::StickerClip(job)=>Some(job.viewer()),Job::SavedGifs(job) if job.opens_media()=>Some(self.viewer.clone()),Job::EmojiMedia(job) if job.opens_media()=>Some(self.viewer.clone()),Job::ReactionAction(job) if job.opens_media()=>Some(self.viewer.clone()),Job::ChatAvatar(_)=>Some(self.viewer.clone()),Job::UserControl(job) if job.opens_story()=>Some(self.viewer.clone()),_=>None};
            state.tasks.push(tokio::spawn(async move {
                let work=async {match job {
                    Job::ChatAvatar(job)=>service.chat_avatar_work(*job,life).await,
                    Job::OwnProfileEdit(job)=>service.own_profile_edit_work(*job,life).await,
                    Job::ProfilePhoto(job)=>service.profile_photo_work(*job,life).await,
                    Job::FolderManagement(job)=>service.folder_management_work(*job,life).await,
                    Job::Scheduled(job)=>service.scheduled_work(*job,life).await,
                    Job::StickerPack(job)=>service.sticker_pack_work(*job,life).await,
                    Job::StickerHistory(job)=>service.sticker_history_work(*job,life).await,
                    Job::StickerThumbnail(job)=>service.sticker_thumbnail_work(*job,life).await,
                    Job::StickerClip(job)=>service.sticker_clip_work(*job,life).await,
                    Job::SavedGifs(job)=>service.saved_gifs_work(*job,life).await,
                    Job::EmojiMedia(job)=>service.emoji_media_work(*job,life).await,
                    Job::Folders(job)=>service.folders_work(*job,life).await,
                    Job::MessageExtra(job)=>service.message_extra_work(*job,life).await,
                    Job::EditHistory(job)=>service.edit_history_work(*job,life).await,
                    Job::BotRead(job)=>service.bot_read_work(*job,life).await,
                    #[cfg(target_os = "linux")]
                    Job::ChannelComment(job)=>service.channel_comment_work(*job,life).await,
                    Job::AccountSessions(job)=>service.account_sessions_work(*job,life).await,
                    Job::AccountControl(job)=>service.account_control_work(*job,life).await,
                    Job::StickerFavorite(job)=>service.sticker_favorite_work(*job,life).await,
                    Job::ContactControl(job)=>service.contact_work(*job,life).await,
                    Job::UserControl(job)=>service.user_control_work(*job,life).await,
                    Job::Forward(job)=>service.forward_work(*job,life).await,
                    Job::OrdinaryAction(action)=>service.ordinary_work(*action,life).await,
                    Job::PollAction(action)=>service.poll_work(*action,life).await,
                    Job::CreatePoll(job)=>service.create_poll_work(*job,life).await,
                    Job::ReactionAction(action)=>service.reaction_work(*action,life).await,
                    Job::TopicAction(action)=>service.topic_action_work(*action,life).await,
                    Job::CacheSearch(job)=>service.cache_search_work(*job,life).await,
                    Job::GlobalSearch(job)=>service.search_global_work(*job,life).await,
                    #[cfg(target_os = "linux")]
                    Job::ExportChat(job)=>service.export_chat_work(*job,life).await,
                    #[cfg(target_os = "linux")]
                    Job::MarkRead(job)=>service.mark_read_work(*job,life).await,
                    #[cfg(target_os = "linux")]
                    Job::UnreadAttention(job)=>service.unread_attention_work(*job,life).await,
                    #[cfg(target_os = "linux")]
                    Job::OpenServicePin(open)=>service.open_service_pin_work(*open,life).await,
                    Job::HistorySample { thread, before_at } => service.history_sample_work(thread, before_at, life).await,
                    Job::OpenCached {thread,message_id,limit,context}=>service.open_cached_work(thread,message_id,limit,context,life).await,
                    Job::Topics {thread,source,limit,cursor}=>service.topics_work(thread,source,limit,cursor,life).await,
                    Job::GetTopic {thread}=>service.get_topic_work(thread,life).await,
                    Job::Pinned {thread,limit,cursor}=>service.work(thread,limit,cursor,life).await,
                    Job::Media {thread,kind,query,limit,cursor}=>service.media_work(thread,kind,query,limit,cursor,life).await,
                    Job::OwnProfile {account_id}=>service.own_profile_work(account_id,life).await,
                    Job::Members {thread,filter,limit,cursor}=>service.members_work(thread,filter,limit,cursor,life).await,
                    Job::SenderProfile {thread,selection,owner}=>service.sender_profile_work(thread,selection,*owner,life).await,
                    Job::MentionProfile(job)=>service.mention_profile_work(*job,life).await,
                }};
                let result=AssertUnwindSafe(work).catch_unwind().await.unwrap_or(Err(Failure::Internal));
                if let Some(send)=send && let Err(Ok(value))=send.send(result)
                    && let Some(viewer)=orphan && let Some(id)=value["sessionId"].as_str().or_else(||value["descriptor"]["sessionId"].as_str()) {let _=viewer.close_session(id);}
            }));
        }
        receive.await.map_err(|_|Failure::Unavailable)?
    }
    // A snapshot can remain coherent while clear commits on the real writer.
    // Recheck its original generation on a fresh actual reader after snapshot
    // completion, before publishing any cache/navigation/preview authority.
    async fn validate_history_projection(&self,owner:&AccountStorageObservation,generations:Vec<ch_db::HistoryGeneration>,life:Arc<Life>)->Result<()> {
        let lease=self.history.projection_lease(owner).await?;let db=self.db.clone();
        #[cfg(test)] let checkpoint=self.checkpoint.clone();
        projection::blocking(move|| {
            let _life=life;
            #[cfg(test)] {let hook=checkpoint.lock().unwrap_or_else(|e|e.into_inner()).clone();if let Some(hook)=hook {hook("history_adoption");}}
            let db=db.lock().unwrap_or_else(|e|e.into_inner());
            // No old transaction snapshot may hide a committed generation here.
            for generation in &generations {lease.check_generation(db.conn(),generation)?;}Ok(())
        }).await
    }
    async fn read<T:Send+'static>(&self,_phase:&'static str,life:Arc<Life>,binding:AccountStorageBinding,
        f:impl FnOnce(&Db)->Result<T>+Send+'static)->Result<T> {
        self.read_with_enabled(_phase,life,binding,true,f).await
    }
    async fn read_with_enabled<T:Send+'static>(&self,_phase:&'static str,life:Arc<Life>,binding:AccountStorageBinding,require_enabled:bool,
        f:impl FnOnce(&Db)->Result<T>+Send+'static)->Result<T> {
        let db=self.db.clone();let stopped=self.stop.clone();
        #[cfg(test)] let checkpoint=self.checkpoint.clone();
        projection::blocking(move|| {
            let (_life,binding)=(life,binding);
            #[cfg(test)] let hook=checkpoint.lock().unwrap_or_else(|e|e.into_inner()).clone();
            #[cfg(test)] {
                if let Some(hook)=&hook {hook(_phase);}
            }
            let db=db.lock().unwrap_or_else(|e|e.into_inner());
            let tx=db.conn().unchecked_transaction().map_err(ch_db::Error::from)?;
            let check=||->Result<()> {
                let owner=binding.owner();
                if stopped.is_cancelled() || binding.is_revoked()
                    || !ch_db::get_account(db.conn(),&owner.account_id)?.is_some_and(|row|
                        (!require_enabled || row.enabled) && row.plugin_id==owner.plugin_id && row.created_at==owner.created_at) {return Err(Failure::Unavailable);}
                Ok(())
            };
            check()?;let value=f(&db)?;
            #[cfg(test)] if let Some(hook)=&hook {
                if _phase=="projection" {hook("projected");}
                if _phase=="profile_projection" {hook("profile_projected");}
                if _phase=="media_projection" {hook("media_projected");}
                if _phase=="topics_cache" {hook("topics_projected");}
                if _phase=="topic_action_projection" {hook("topic_action_projected");}
            }
            check()?;tx.commit().map_err(ch_db::Error::from)?;Ok(value)
        }).await
    }
    fn live(&self,owner:&AccountStorageObservation,run:&CancellationToken,caps:&Arc<Capabilities>,capability:&str)->Result<()> {
        if self.stop.is_cancelled() || owner.is_revoked() || run.is_cancelled()
            || !self.core.host().plugin_state(&owner.owner().plugin_id).and_then(|state|state.capabilities().cloned())
                .is_some_and(|current|Arc::ptr_eq(&current,caps) && current.has(capability)) {return Err(Failure::Unavailable);}
        Ok(())
    }
    async fn call_read(&self,plugin:&str,method:&'static str,params:Value,run:&CancellationToken)->Result<Value> {
        let cancel=run.child_token();
        let request=self.core.host().call_raw(plugin,method,params,Some(cancel.clone()));
        tokio::pin!(request);
        let raw=tokio::select! {biased;
            // Cancel is a request, not transport settlement. Keep the actual
            // Host waiter, permit and directory until its real reply/timeout.
            _=self.stop.cancelled()=>{cancel.cancel();request.as_mut().await},
            result=request.as_mut()=>result,
        }.map_err(|error|Failure::from(&error))?;
        Ok(raw)
    }
    async fn work(&self,thread:Thread,limit:u32,cursor:Option<String>,life:Arc<Life>)->Result<Value> {
        let _request_life=life.clone();
        let owner=self.core.accounts().storage_observation_for(&thread.account_id).await?;
        let plugin=owner.owner().plugin_id.clone();
        let caps=self.core.host().plugin_state(&plugin).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
        if !caps.has("pins.list") {return Err(Failure::Unsupported);}
        let run=self.core.host().running_account_token(&plugin,&thread.account_id).ok_or(Failure::Unavailable)?;
        self.live(&owner,&run,&caps,"pins.list")?;
        let binding=self.core.accounts().storage_binding_for_observation(&owner).await?;
        let scope=thread.clone();let target=self.read("capture",life.clone(),binding,move|db|Target::capture(db,&scope)).await?;
        self.live(&owner,&run,&caps,"pins.list")?;
        let params=PinsListParams {account_id:thread.account_id.clone(),chat_id:thread.chat_id.clone(),topic_id:thread.topic_id.clone(),limit,cursor};
        let raw=self.call_read(&plugin,"pins.list",serde_json::to_value(params).map_err(|_|Failure::Invalid)?,&run).await?;
        #[cfg(test)] self.at("reply");
        self.live(&owner,&run,&caps,"pins.list")?;
        let page:PinsListResult=serde_json::from_value(raw).map_err(|_|Failure::Internal)?;
        if page.messages.len()>limit as usize || page.next_cursor.as_ref().is_some_and(|value|value.is_empty() || value.len()>4096) {return Err(Failure::Internal);}
        let binding=self.core.accounts().storage_binding_for_observation(&owner).await?;let scope=thread.clone();
        let lease=self.history.projection_lease(&owner).await?;let generations=vec![target.generation.clone()];
        let (value,capture)=self.read("projection",life.clone(),binding,move|db| {
            lease.check_generation(db.conn(),&target.generation)?;target.check(db,&scope)?;
            let messages=filter_cleared(db,target.chat.id,page.messages)?;let items=previews(&scope,messages)?;
            let capture=cache_search::preview_rows(db,&scope,&items)?;
            lease.check_generation(db.conn(),&target.generation)?;
            Ok((json!({"historyGeneration":projection::generation(&target.generation),"thread":scope,"items":items,"nextCursor":page.next_cursor}),capture))
        }).await?;
        self.validate_history_projection(&owner,generations,life).await?;
        self.issue_preview_context(cache_search::PreviewOrigin {owner,run,caps,capability:"pins.list"},&thread,value,capture)
    }
    #[cfg(test)]
    fn at(&self,phase:&str) {
        let hook=self.checkpoint.lock().unwrap_or_else(|e|e.into_inner()).clone();
        if let Some(hook)=hook {hook(phase);}
    }
}

#[cfg(test)]
#[path="pinned_tests.rs"]
mod tests;

#[path="profile_photos.rs"]
mod profile_photos;

#[path="profile_cards.rs"]
mod profile_cards;
pub(crate) use profile_cards::MentionSelection;
#[path="chat_avatar.rs"]
mod chat_avatar;

#[path="shared_media.rs"]
mod shared_media;

#[path="members.rs"]
mod members;

#[path="chat_folders.rs"]
mod chat_folders;

#[path="topic_picker.rs"]
mod topic_picker;
pub(crate) use topic_picker::Source as TopicSource;

#[path="cache_search.rs"]
mod cache_search;
#[cfg(target_os = "linux")]
#[path = "service_pin.rs"]
mod service_pin;

#[path = "read_receipts.rs"]
pub(crate) mod read_receipts;
#[cfg(target_os = "linux")]
#[path = "unread_attention.rs"]
pub(crate) mod unread_attention;
#[path = "history_sample.rs"]
mod history_sample;
#[path = "edit_history.rs"]
mod edit_history;
pub(crate) use cache_search::SearchContext;

#[path="topic_management.rs"]
mod topic_management;
pub(crate) use topic_management::Patch as TopicPatch;

#[path="scheduled.rs"]
mod scheduled;
pub(crate) use scheduled::Selection as ScheduledSelection;

#[path="ordinary_actions.rs"]
mod ordinary_actions;
pub(crate) use ordinary_actions::Intent as OrdinaryIntent;

#[path="metadata_actions.rs"]
mod metadata_actions;
#[path="poll_creation.rs"]
mod poll_creation;
#[path="reaction_actions.rs"]
pub(crate) mod reaction_actions;

#[path="contacts_controls.rs"]
mod contacts_controls;

pub(crate) use contacts_controls::contact_management::Change as ContactChange;
pub(crate) use contacts_controls::own_profile::Change as OwnProfileChange;

#[path="account_sessions.rs"]
mod account_sessions;
#[path="account_controls.rs"]
pub(crate) mod account_controls;

pub(crate) use contacts_controls::bot_reads::CommandSource as BotCommandSource;
pub(crate) use contacts_controls::bot_reads::message_extras::ButtonSelection as BotButtonSelection;

#[path="sticker_favorites.rs"]
mod sticker_favorites;
pub(crate) use sticker_favorites::Source as StickerSource;

#[path="sticker_sends.rs"]
mod sticker_sends;
pub(crate) use sticker_sends::{SendTarget as StickerSendTarget,SendIntent as StickerSendIntent};

#[path="saved_gifs.rs"]
mod saved_gifs;
#[path="emoji_media.rs"]
mod emoji_media;
pub(crate) use emoji_media::Source as EmojiMediaSource;
pub(crate) use saved_gifs::Mode as SavedGifMode;

#[path="sticker_history.rs"]
mod sticker_history;

#[path="sticker_packs.rs"]
mod sticker_packs;

#[path="folder_management.rs"]
mod folder_management;
pub(crate) use folder_management::Mutation as FolderMutation;

#[cfg(target_os = "linux")]
#[path = "chat_export.rs"]
mod chat_export;
#[cfg(target_os = "linux")]
pub(crate) use chat_export::Format as ChatExportFormat;

#[path="message_forward.rs"]
mod message_forward;
