//! Global, bounded and actually owned application preferences. No account authority.
use crate::{DirectoryLifetime,events::Invalidation,wire::{Failure,Result}};
use ch_core::runtime::Core;
use ch_db::Db;
use futures_util::FutureExt;
use ch_db::rusqlite::{Connection,OptionalExtension};
use serde::{Deserialize,Serialize};
use serde_json::{Value,json};
use std::{panic::AssertUnwindSafe,sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}}};
use tokio::{sync::{Semaphore,OwnedSemaphorePermit,broadcast,oneshot},task::JoinHandle};
use tokio_util::sync::CancellationToken;

const KEY:&str="app.preferences.v1";
const MAX_DOCUMENT:usize=8192;
const READS:u32=4;
#[cfg(target_os = "linux")]
const DEFAULT_MEDIA_CACHE_MIB: u32 = 512;
const MAX_MEDIA_CACHE_MIB: u32 = 100_000;
#[derive(Debug,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="snake_case")]
pub(crate) enum Theme {Dark,Light,Day,DayBlue,Sakura,Sunrise,Lavender,Night,NightGreen,MidnightViolet,DeepForest,Ocean,RoseNight,Amoled,System}
#[derive(Deserialize)]
#[serde(rename_all="lowercase")]
enum LegacyTheme {Dark,Light}
#[derive(Debug,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="lowercase")]
pub(crate) enum Locale {En,Ru}
/// Global desktop notification choices. Account IDs only exclude delivery; they grant no authority.
#[derive(Debug,Clone,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct NotificationPreferences {
    pub enabled:bool,pub reactions:bool,pub sound:bool,pub excluded_accounts:Vec<String>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(crate) quiet_hours: Option<NotificationQuietHours>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(crate) mention_muted: Option<bool>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(crate) chat_kinds: Option<NotificationChatKinds>,
}
impl Default for NotificationPreferences {
    fn default()->Self {Self {enabled:true,reactions:true,sound:true,excluded_accounts:Vec::new(),quiet_hours:None,mention_muted:None,chat_kinds:None}}
}
impl NotificationPreferences {
    pub(crate) fn allows_kind(&self, kind: &str) -> bool {
        self.chat_kinds.as_ref().is_none_or(|kinds| match kind {
            "dm" => kinds.private_chats,
            "group" => kinds.groups,
            "channel" => kinds.channels,
            _ => true,
        })
    }

    fn validate(&self)->Result<()> {
        if self.excluded_accounts.len()>64 || self.excluded_accounts.iter().any(|id|!ch_protocol::common::is_valid_id(id))
            || self.excluded_accounts.iter().enumerate().any(|(i,id)|self.excluded_accounts[..i].contains(id))
            || self.quiet_hours.as_ref().is_some_and(|hours| !crate::relationship::valid_time(&hours.start)
                || !crate::relationship::valid_time(&hours.end)) {return Err(Failure::Invalid);}
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NotificationChatKinds {
    pub(crate) private_chats: bool,
    pub(crate) groups: bool,
    pub(crate) channels: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NotificationQuietHours {
    pub(crate) enabled: bool,
    pub(crate) start: String,
    pub(crate) end: String,
}

// Old documents omit new controls. An explicit choice must be a complete value.
fn present<'de, D, T>(input: D) -> std::result::Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(input).map(Some)
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum AvatarShape { Classic, Circle, Rounded, Square }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ChatBackground { Plain, Dots, Grid }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChatAppearance {
    avatar_shape: AvatarShape,
    bubble_radius: u8,
    message_text_size: u8,
    bubble_width: u8,
    animation_duration: u16,
    compact_chat_list: bool,
    chat_background: ChatBackground,
}

impl ChatAppearance {
    fn validate(self) -> Result<()> {
        if self.bubble_radius > 28 || !(12..=24).contains(&self.message_text_size)
            || !(55..=100).contains(&self.bubble_width) || self.animation_duration > 400
        {
            return Err(Failure::Invalid);
        }
        Ok(())
    }
}

// Omission is the legacy wire shape. An explicit value must be a complete object.
fn chat_appearance<'de, D: serde::Deserializer<'de>>(input: D) -> std::result::Result<Option<ChatAppearance>, D::Error> {
    ChatAppearance::deserialize(input).map(Some)
}

fn explicit_bool<'de, D: serde::Deserializer<'de>>(input: D) -> std::result::Result<Option<bool>, D::Error> {
    bool::deserialize(input).map(Some)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrayPreferences {
    pub close_to_tray: bool,
    pub start_hidden: bool,
    pub escape_to_tray: bool,
    pub unread_badge: bool,
    pub count_muted: bool,
}

impl Default for TrayPreferences {
    fn default() -> Self {
        Self {
            close_to_tray: true,
            start_hidden: false,
            escape_to_tray: false,
            unread_badge: true,
            count_muted: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AutoDownload {
    private_chats: MediaLimits,
    groups: MediaLimits,
    channels: MediaLimits,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MediaLimits {
    photos: u16,
    videos: u16,
    files: u16,
    audio: u16,
}

impl AutoDownload {
    fn validate(self) -> Result<()> {
        for limits in [self.private_chats, self.groups, self.channels] {
            if [limits.photos, limits.videos, limits.files, limits.audio].into_iter().any(|limit| limit > 4000) {
                return Err(Failure::Invalid);
            }
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn limit_bytes(self, chat: &str, media: &ch_protocol::dto::MediaKind) -> u64 {
        use ch_protocol::dto::MediaKind::*;
        let limits = match chat {
            "dm" => self.private_chats,
            "group" => self.groups,
            "channel" => self.channels,
            _ => return 0,
        };
        let limit = match media {
            Photo => limits.photos,
            Video | Gif | VideoNote => limits.videos,
            Document => limits.files,
            Voice | Music => limits.audio,
            _ => 0,
        };
        (u64::from(limit) * 1024 * 1024).min(crate::cache_file::MAX_CACHE_FILE_BYTES)
    }
}

#[derive(Debug,Clone,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub(crate) struct Preferences {
    theme:Theme,accent:String,
    #[serde(deserialize_with="Option::deserialize")]
    incoming_bubble:Option<String>,
    #[serde(deserialize_with="Option::deserialize")]
    outgoing_bubble:Option<String>,
    locale:Locale,
    notifications:NotificationPreferences,
    #[serde(default, deserialize_with = "chat_appearance", skip_serializing_if = "Option::is_none")]
    appearance:Option<ChatAppearance>,
    #[serde(default, deserialize_with = "explicit_bool", skip_serializing_if = "Option::is_none")]
    streamer_mode:Option<bool>,
    #[serde(default, deserialize_with = "explicit_bool", skip_serializing_if = "Option::is_none")]
    send_with_ctrl_enter:Option<bool>,
    #[serde(default, deserialize_with = "explicit_bool", skip_serializing_if = "Option::is_none")]
    mark_read_on_open:Option<bool>,
    #[serde(default, deserialize_with = "explicit_bool", skip_serializing_if = "Option::is_none")]
    track_last_seen:Option<bool>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    tray: Option<TrayPreferences>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    auto_download: Option<AutoDownload>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none", rename = "mediaCacheMiB")]
    media_cache_mib: Option<u32>,
}
impl Default for Preferences {
    fn default()->Self {Self {theme:Theme::Dark,accent:"#9dd6c4".into(),incoming_bubble:None,outgoing_bubble:None,locale:Locale::En,notifications:NotificationPreferences::default(),appearance:None,streamer_mode:None,send_with_ctrl_enter:None,mark_read_on_open:None,track_last_seen:None,tray:None,auto_download:None,media_cache_mib:None}}
}
impl Preferences {
    fn validate(&mut self)->Result<()> {
        fn color(value:&mut String)->Result<()> {
            if value.len()!=7 || !value.starts_with('#') || !value.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit) {return Err(Failure::Invalid);}
            value.make_ascii_lowercase();Ok(())
        }
        color(&mut self.accent)?;
        for value in [&mut self.incoming_bubble,&mut self.outgoing_bubble].into_iter().flatten() {color(value)?;}
        if let Some(appearance) = self.appearance { appearance.validate()?; }
        if let Some(auto_download) = self.auto_download { auto_download.validate()?; }
        if self.media_cache_mib.is_some_and(|limit| limit > MAX_MEDIA_CACHE_MIB) { return Err(Failure::Invalid); }
        self.notifications.validate()
    }
}
#[derive(Serialize,Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
struct Stored {
    version:u32,revision:u64,theme:Theme,accent:String,
    #[serde(deserialize_with="Option::deserialize")]
    incoming_bubble:Option<String>,
    #[serde(deserialize_with="Option::deserialize")]
    outgoing_bubble:Option<String>,locale:Locale,
    #[serde(default)]
    notifications:NotificationPreferences,
    #[serde(default, deserialize_with = "chat_appearance", skip_serializing_if = "Option::is_none")]
    appearance:Option<ChatAppearance>,
    #[serde(default, deserialize_with = "explicit_bool", skip_serializing_if = "Option::is_none")]
    streamer_mode:Option<bool>,
    #[serde(default, deserialize_with = "explicit_bool", skip_serializing_if = "Option::is_none")]
    send_with_ctrl_enter:Option<bool>,
    #[serde(default, deserialize_with = "explicit_bool", skip_serializing_if = "Option::is_none")]
    mark_read_on_open:Option<bool>,
    #[serde(default, deserialize_with = "explicit_bool", skip_serializing_if = "Option::is_none")]
    track_last_seen:Option<bool>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    tray: Option<TrayPreferences>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    auto_download: Option<AutoDownload>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none", rename = "mediaCacheMiB")]
    media_cache_mib: Option<u32>,
}
impl Stored {
    fn from_parts(revision:u64,p:Preferences)->Self {Self {version:2,revision,theme:p.theme,accent:p.accent,
        incoming_bubble:p.incoming_bubble,outgoing_bubble:p.outgoing_bubble,locale:p.locale,notifications:p.notifications,appearance:p.appearance,streamer_mode:p.streamer_mode,send_with_ctrl_enter:p.send_with_ctrl_enter,mark_read_on_open:p.mark_read_on_open,track_last_seen:p.track_last_seen,tray:p.tray,auto_download:p.auto_download,media_cache_mib:p.media_cache_mib}}
    fn into_parts(self)->(u64,Preferences) {(self.revision,Preferences {theme:self.theme,accent:self.accent,
        incoming_bubble:self.incoming_bubble,outgoing_bubble:self.outgoing_bubble,locale:self.locale,notifications:self.notifications,appearance:self.appearance,streamer_mode:self.streamer_mode,send_with_ctrl_enter:self.send_with_ctrl_enter,mark_read_on_open:self.mark_read_on_open,track_last_seen:self.track_last_seen,tray:self.tray,auto_download:self.auto_download,media_cache_mib:self.media_cache_mib})}
}
// Probe only the bounded discriminator, then deserialize the ORIGINAL JSON.
// Both full structs reject duplicate/unknown fields and require nullable values.
#[derive(Deserialize)]
struct StoredVersion {version:u32}
#[derive(Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
struct StoredV1 {
    version:u32,revision:u64,theme:LegacyTheme,accent:String,
    #[serde(deserialize_with="Option::deserialize")]
    incoming_bubble:Option<String>,
    #[serde(deserialize_with="Option::deserialize")]
    outgoing_bubble:Option<String>,locale:Locale,
}
impl From<StoredV1> for Stored {
    fn from(p:StoredV1)->Self {Self {version:p.version,revision:p.revision,
        theme:match p.theme {LegacyTheme::Dark=>Theme::Dark,LegacyTheme::Light=>Theme::Light},accent:p.accent,
        incoming_bubble:p.incoming_bubble,outgoing_bubble:p.outgoing_bubble,locale:p.locale,notifications:NotificationPreferences::default(),appearance:None,streamer_mode:None,send_with_ctrl_enter:None,mark_read_on_open:None,track_last_seen:None,tray:None,auto_download:None,media_cache_mib:None}}
}
fn revision(value:&str)->Result<u64> {
    if value.is_empty() || value.len()>20 || !value.bytes().all(|byte|byte.is_ascii_digit()) {return Err(Failure::Invalid);}
    let number=value.parse::<u64>().map_err(|_|Failure::Invalid)?;
    if number.to_string()!=value {return Err(Failure::Invalid);}Ok(number)
}
fn read(conn:&Connection)->Result<(u64,Preferences)> {
    let row:Option<(i64,Option<String>)>=conn.query_row(
        "SELECT length(CAST(value_json AS BLOB)),CASE WHEN length(CAST(value_json AS BLOB)) < 8192 THEN value_json END FROM settings WHERE key=?1",
        [KEY],|row|Ok((row.get(0)?,row.get(1)?))).optional().map_err(ch_db::Error::from)?;
    let Some((length,raw))=row else {return Ok((0,Preferences::default()));};
    let raw=raw.ok_or(Failure::Internal)?;
    if length<0 || length as usize>=MAX_DOCUMENT {return Err(Failure::Internal);}
    let version:StoredVersion=serde_json::from_str(&raw).map_err(|_|Failure::Internal)?;
    let record=match version.version {
        1=>Stored::from(serde_json::from_str::<StoredV1>(&raw).map_err(|_|Failure::Internal)?),
        2=>serde_json::from_str::<Stored>(&raw).map_err(|_|Failure::Internal)?,
        _=>return Err(Failure::Internal),
    };
    let (revision,mut preferences)=record.into_parts();preferences.validate().map_err(|_|Failure::Internal)?;
    Ok((revision,preferences))
}
pub(crate) fn notification_preferences(conn:&Connection)->Result<NotificationPreferences> {Ok(read(conn)?.1.notifications)}
pub(crate) fn track_last_seen(conn: &Connection) -> bool {
    read(conn).is_ok_and(|(_, preferences)| preferences.track_last_seen == Some(true))
}
#[cfg(target_os = "linux")]
pub(crate) fn auto_download(conn: &Connection) -> Result<AutoDownload> {
    Ok(read(conn)?.1.auto_download.unwrap_or_default())
}
#[cfg(target_os = "linux")]
pub(crate) fn media_cache_mib(conn: &Connection) -> Result<u32> {
    Ok(read(conn)?.1.media_cache_mib.unwrap_or(DEFAULT_MEDIA_CACHE_MIB))
}
fn snapshot(revision:u64,preferences:&Preferences)->Value {json!({"revision":revision.to_string(),"preferences":preferences})}

/// App-owned title locale, captured by a native dialog when it opens.
#[derive(Clone,Default)]
pub struct NativeDialogLocale(Arc<AtomicBool>);
impl NativeDialogLocale {
    pub fn save_title(&self)->&'static str {if self.0.load(Ordering::Acquire) {"Сохранить новую копию"} else {"Save a new copy"}}
    pub fn open_title(&self)->&'static str {if self.0.load(Ordering::Acquire) {"Выбрать файл"} else {"Choose a file"}}
    pub fn folder_title(&self)->&'static str {if self.0.load(Ordering::Acquire) {"Выбрать папку"} else {"Choose a folder"}}
    fn set(&self,locale:Locale) {self.0.store(locale==Locale::Ru,Ordering::Release);}
}
struct Lifetime {_slot:OwnedSemaphorePermit,_directory:DirectoryLifetime}
#[derive(Default)]
struct State {closed:bool,jobs:Vec<JoinHandle<()>>}
#[cfg(test)]
type Checkpoint=dyn Fn(&str)+Send+Sync;
pub(crate) struct Service {
    core:Arc<Core>,db:Arc<Mutex<Db>>,directory:DirectoryLifetime,changes:broadcast::Sender<Invalidation>,
    state:Mutex<State>,reads:Arc<Semaphore>,save:Arc<Semaphore>,stop:CancellationToken,
    locale:NativeDialogLocale,
    #[cfg(target_os = "linux")]
    native_tray: Mutex<TrayPreferences>,
    #[cfg(target_os = "linux")]
    automatic: Mutex<Option<(std::time::Instant, AutoDownload)>>,
    #[cfg(test)] checkpoint:Mutex<Option<Arc<Checkpoint>>>,
}
enum Operation {Read,Save(u64,Box<Preferences>)}
impl Service {
    pub(crate) fn new(core:Arc<Core>,db:Arc<Mutex<Db>>,directory:DirectoryLifetime,changes:broadcast::Sender<Invalidation>)->Arc<Self> {
        Arc::new(Self {core,db,directory,changes,state:Mutex::default(),reads:Arc::new(Semaphore::new(READS as usize)),
            save:Arc::new(Semaphore::new(1)),stop:CancellationToken::new(),locale:NativeDialogLocale::default(),
            #[cfg(target_os = "linux")]
            native_tray: Mutex::default(),
            #[cfg(target_os = "linux")]
            automatic: Mutex::default(),
            #[cfg(test)] checkpoint:Mutex::default()})
    }
    pub(crate) fn locale(&self)->NativeDialogLocale {self.locale.clone()}
    #[cfg(target_os = "linux")]
    pub(crate) fn automatic_rules(&self, accepted_at: std::time::Instant) -> Option<AutoDownload> {
        self.automatic.lock().unwrap_or_else(|error| error.into_inner())
            .filter(|(changed_at, rules)| *changed_at <= accepted_at && *rules != AutoDownload::default())
            .map(|(_, rules)| rules)
    }
    pub(crate) fn close(&self) {self.state.lock().unwrap_or_else(|e|e.into_inner()).closed=true;self.stop.cancel();}
    pub(crate) async fn drain(&self) {
        self.close();let jobs=std::mem::take(&mut self.state.lock().unwrap_or_else(|e|e.into_inner()).jobs);
        for job in jobs {let _=job.await;}
        let _read=self.reads.clone().acquire_many_owned(READS).await;
        let _save=self.save.clone().acquire_owned().await;
    }
    pub(crate) async fn get(self:&Arc<Self>)->Result<Value> {self.admit(Operation::Read).await}
    pub(crate) async fn save(self:&Arc<Self>,expected:String,mut preferences:Preferences)->Result<Value> {
        let expected=revision(&expected)?;preferences.validate()?;self.admit(Operation::Save(expected,Box::new(preferences))).await
    }
    async fn admit(self:&Arc<Self>,operation:Operation)->Result<Value> {
        let (send,receive)=oneshot::channel();
        {
            let mut state=self.state.lock().unwrap_or_else(|e|e.into_inner());
            if state.closed {return Err(Failure::Unavailable);}
            let slots=if matches!(&operation,Operation::Save(..)) {&self.save} else {&self.reads};
            let slot=slots.clone().try_acquire_owned().map_err(|_|Failure::Conflict)?;
            let life=Lifetime {_slot:slot,_directory:self.directory.clone()};let service=self.clone();
            state.jobs.retain(|job|!job.is_finished());
            state.jobs.push(tokio::spawn(async move {
                let work=async {
                    tokio::task::spawn_blocking(move|| {let _life=life;service.work(operation)}).await.map_err(|_|Failure::Internal)?
                };
                let result=AssertUnwindSafe(work).catch_unwind().await.unwrap_or(Err(Failure::Internal));let _=send.send(result);
            }));
        }
        receive.await.map_err(|_|Failure::Unavailable)?
    }
    fn check(&self)->Result<()> {
        if self.core.storage_failed() {return Err(Failure::StorageUnavailable);}
        if self.stop.is_cancelled() {return Err(Failure::Unavailable);}Ok(())
    }
    fn work(&self,operation:Operation)->Result<Value> {
        self.check()?;
        #[cfg(test)] self.at("before_lock");
        let db=self.db.lock().unwrap_or_else(|e|e.into_inner());self.check()?;
        let tx = match &operation {
            Operation::Read => db.conn().unchecked_transaction().map_err(ch_db::Error::from)?,
            Operation::Save(..) => db.transaction()?,
        };
        let (current,preferences)=read(&tx)?;
        let result=match operation {
            Operation::Read=>{self.check()?;tx.commit().map_err(ch_db::Error::from)?;self.apply_native(&preferences);snapshot(current,&preferences)}
            Operation::Save(expected,next_preferences)=>{
                let mut next_preferences = *next_preferences;
                if current!=expected {return Err(Failure::Conflict);}
                let next=current.checked_add(1).ok_or(Failure::Conflict)?;
                next_preferences.appearance = next_preferences.appearance.or(preferences.appearance);
                next_preferences.streamer_mode = next_preferences.streamer_mode.or(preferences.streamer_mode);
                next_preferences.send_with_ctrl_enter =
                    next_preferences.send_with_ctrl_enter.or(preferences.send_with_ctrl_enter);
                next_preferences.mark_read_on_open =
                    next_preferences.mark_read_on_open.or(preferences.mark_read_on_open);
                next_preferences.track_last_seen = next_preferences.track_last_seen.or(preferences.track_last_seen);
                next_preferences.tray = next_preferences.tray.or(preferences.tray);
                next_preferences.auto_download = next_preferences.auto_download.or(preferences.auto_download);
                next_preferences.media_cache_mib = next_preferences.media_cache_mib.or(preferences.media_cache_mib);
                next_preferences.notifications.quiet_hours = next_preferences.notifications.quiet_hours.or(preferences.notifications.quiet_hours);
                next_preferences.notifications.mention_muted = next_preferences.notifications.mention_muted.or(preferences.notifications.mention_muted);
                next_preferences.notifications.chat_kinds = next_preferences.notifications.chat_kinds.or(preferences.notifications.chat_kinds);
                let record=Stored::from_parts(next,next_preferences.clone());
                if serde_json::to_vec(&record).map_err(|_|Failure::Internal)?.len()>=MAX_DOCUMENT {return Err(Failure::Invalid);}
                self.check()?;ch_db::set_setting(&tx,KEY,&record)?;
                #[cfg(test)] self.at("before_commit");
                self.check()?;tx.commit().map_err(ch_db::Error::from)?;
                // Physical commit is authoritative even when the IPC waiter disappeared.
                self.apply_native(&next_preferences);let _=self.changes.send(Invalidation::Preferences);
                #[cfg(test)] self.at("committed");
                snapshot(next,&next_preferences)
            }
        };Ok(result)
    }
    fn apply_native(&self, preferences: &Preferences) {
        self.locale.set(preferences.locale);
        #[cfg(target_os = "linux")]
        {
            *self.native_tray.lock().unwrap_or_else(|error| error.into_inner()) =
                preferences.tray.unwrap_or_default();
            let rules = preferences.auto_download.unwrap_or_default();
            let mut automatic = self.automatic.lock().unwrap_or_else(|error| error.into_inner());
            if automatic.as_ref().is_none_or(|(_, current)| *current != rules) {
                *automatic = Some((std::time::Instant::now(), rules));
            }
        }
    }

    #[cfg(test)]
    fn at(&self,phase:&str) {let hook=self.checkpoint.lock().unwrap_or_else(|e|e.into_inner()).clone();if let Some(hook)=hook {hook(phase);}}
    #[cfg(test)]
    pub(crate) fn set_test_checkpoint(&self, checkpoint: impl Fn(&str) + Send + Sync + 'static) {
        *self.checkpoint.lock().unwrap_or_else(|error| error.into_inner()) = Some(Arc::new(checkpoint));
    }
}
impl crate::App {pub fn dialog_locale(&self)->NativeDialogLocale {self.preferences.locale()}}

#[cfg(target_os = "linux")]
impl crate::App {
    pub fn tray_preferences(&self) -> TrayPreferences {
        *self.preferences.native_tray.lock().unwrap_or_else(|error| error.into_inner())
    }
}

#[cfg(test)]
#[path="preferences_tests.rs"]
mod tests;
