//! Bounded, ephemeral attachment jobs. Paths never cross the application wire.
use crate::{App, album, cache_file::{CacheFileError, MAX_CACHE_FILE_BYTES}, cache_read::CacheRead, events,
    save_file::{self, SaveFileError}, wire::{Failure, Result, Thread}};
use ch_core::{host::{AccountPhase, HostError}, ingest::{Applied, Change}, runtime::Core};
use ch_db::{Db, types::{AccountRow, MediaFileRow, MessageRow}};
use ch_protocol::{ErrorCode, common::is_valid_id, dto::Media, events::{MediaReadyEvent, TransferDirection, TransferProgressEvent},
    jsonrpc::RequestId, methods::{MediaDownloadParams, MediaDownloadResult, MediaWhat}};
use serde::Serialize;
use serde_json::{Value, json};
use std::{collections::{BTreeMap, BTreeSet}, path::PathBuf, sync::{Arc, Mutex, OnceLock, Weak, atomic::{AtomicBool, AtomicU8, Ordering}}, time::{Duration, Instant}};
use tokio::{sync::{Semaphore, broadcast, oneshot}, task::JoinHandle};
use tokio_util::sync::CancellationToken;

#[cfg(target_os = "linux")]
mod automatic;

/// A native chooser failure, without an OS error or filesystem location.
#[derive(Clone, Copy, Debug)]
pub enum SaveDialogError { Unavailable, Internal, Uncertain }
pub type SaveDialogCallback = Box<dyn FnOnce(std::result::Result<Option<PathBuf>, SaveDialogError>) + Send>;
/// Native shell injection only. Callback occurs when the chooser has actually exited.
/// Implementations must return promptly; a dropped/panicking callback fails closed.
pub trait SaveDialog: Send + Sync { fn choose(&self, suggested_name: String, callback: SaveDialogCallback); }

const MAX_KEYS: usize = 4096;
const MAX_ACTIVE: usize = 8;
const PAGE: usize = 16;
const CANCEL_AFTER: Duration = Duration::from_secs(20 * 60);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all="camelCase")]
pub(crate) enum Kind { Download, Save }

pub(crate) enum StartKind {
    Download,
    Save { choose_destination: bool },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all="camelCase")]
enum State { Queued, Running, Choosing, Committing, Cancelling, Succeeded, Failed, Cancelled, Unknown }
impl State { fn terminal(self) -> bool { matches!(self,Self::Succeeded|Self::Failed|Self::Cancelled|Self::Unknown) } }
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all="camelCase")]
struct JobError { code: &'static str, reason: &'static str, outcome_unknown: bool }
impl JobError {
    fn new(code: &'static str, reason: &'static str) -> Self { Self { code, reason, outcome_unknown:false } }
    fn unknown() -> Self { Self { code:"unavailable", reason:"unavailable", outcome_unknown:true } }
}
#[derive(Clone, Serialize)]
#[serde(rename_all="camelCase")]
struct Snapshot {
    id:String, session_id:String, request_key:String, thread:Thread, message_id:String, kind:Kind,
    #[serde(skip_serializing_if="Option::is_none")]
    attachment_id:Option<String>,
    state:State, cancel_requested:bool, done_bytes:Option<String>, total_bytes:Option<String>, error:Option<JobError>,
}
struct Ledger {
    entries:BTreeMap<u64,Arc<Job>>, keys:BTreeMap<String,u64>, active:BTreeSet<u64>, native_busy:bool,
    progress_dirty:BTreeSet<String>, progress_last:BTreeMap<String,Instant>,
    #[cfg(target_os = "linux")]
    automatic: BTreeMap<i64, automatic::Admission>,
}
struct Target { owner:AccountRow, row:MessageRow, media:Media, attachment_kind:Option<String> }
struct Job {
    seq:u64, plugin:String, conversation:i64, row:i64, fingerprint:Mutex<Option<Media>>,
    snapshot:Mutex<Snapshot>, cancel:CancellationToken, wire:Arc<OnceLock<i64>>,
    choose_destination: bool,
    // 0=precommit, 1=cancel won, 2=commit won. No lock is held over filesystem IO.
    phase:AtomicU8, manager:Weak<MediaJobs>,
}
pub(crate) struct MediaJobs {
    session:String, core:Arc<Core>, db:Arc<Mutex<Db>>, changes:broadcast::Sender<events::Invalidation>,
    ledger:Mutex<Ledger>, pub(crate) downloads:Arc<Semaphore>, provider:Mutex<Option<Arc<dyn SaveDialog>>>,
    closed:Arc<AtomicBool>, stop:CancellationToken, tasks:Mutex<Vec<JoinHandle<()>>>,
    directory:crate::DirectoryLifetime,
    #[cfg(target_os = "linux")]
    automatic: automatic::Downloads,
    #[cfg(target_os = "linux")]
    pub(crate) cache_dirty: Arc<tokio::sync::Notify>,
    #[cfg(target_os = "linux")]
    preferences: Arc<crate::preferences::Service>,
    // Serializes persisted destination edits with the exact default-file link.
    #[cfg(target_os = "linux")]
    pub(crate) destination_policy: Arc<Mutex<()>>,
    #[cfg(all(test, target_os = "linux"))]
    before_default_claim: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}
#[cfg(target_os = "linux")]
pub(crate) struct ExportDestination {
    manager: Arc<MediaJobs>,
    provider: Arc<dyn SaveDialog>,
    settled: AtomicBool,
}

#[cfg(target_os = "linux")]
impl ExportDestination {
    pub(crate) fn choose(self: Arc<Self>, name: String, callback: SaveDialogCallback) {
        self.settled.store(false, Ordering::Release);
        let owner = self.clone();
        self.provider.choose(name, Box::new(move |result| {
            if !matches!(result, Err(SaveDialogError::Uncertain)) {
                owner.settled.store(true, Ordering::Release);
            }
            callback(result);
        }));
    }
}

#[cfg(target_os = "linux")]
impl Drop for ExportDestination {
    fn drop(&mut self) {
        if self.settled.load(Ordering::Acquire) {
            lock(&self.manager.ledger).native_busy = false;
        }
    }
}

fn fingerprint(mut media:Media)->Media { media.path=None; media.thumb_path=None; media }
fn valid_thread(thread:&Thread)->bool { is_valid_id(&thread.account_id) && is_valid_id(&thread.chat_id) && thread.topic_id.as_deref().is_none_or(is_valid_id) }
fn valid_key(key:&str)->bool { !key.is_empty() && key.len()<=64 && key.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_'||b==b'-') }
fn lock<T>(value:&Mutex<T>)->std::sync::MutexGuard<'_,T> { value.lock().unwrap_or_else(|e|e.into_inner()) }

impl Job {
    fn snapshot(&self)->Snapshot { lock(&self.snapshot).clone() }
    fn notify(&self) { if let Some(manager)=self.manager.upgrade() { events::notify(&manager.changes,&self.snapshot().thread.account_id); } }
    fn cancel(&self) {
        { let mut s=lock(&self.snapshot); if s.state.terminal() { return; }
          s.cancel_requested=true; self.cancel.cancel();
          if self.phase.compare_exchange(0,1,Ordering::AcqRel,Ordering::Acquire).is_ok() { s.state=State::Cancelling; }
        }
        self.notify();
    }
    fn set_state(&self,state:State)->bool { let mut s=lock(&self.snapshot); if s.cancel_requested || s.state.terminal() {return false;} s.state=state; true }
    fn finish(&self,state:State,error:Option<JobError>,release:bool) {
        // Receipts retain only bounded wire metadata, never a full waveform or
        // remote filename. Revoke any late precommit worker before publishing.
        self.phase.compare_exchange(0,1,Ordering::AcqRel,Ordering::Acquire).ok();
        lock(&self.fingerprint).take();
        if let Some(manager)=self.manager.upgrade() {
            let account={
                let mut l=lock(&manager.ledger);
                let mut s=lock(&self.snapshot);
                if s.state.terminal() { return; }
                s.state=state; s.error=error;
                if release { l.active.remove(&self.seq); if s.kind==Kind::Save { l.native_busy=false; } }
                s.thread.account_id.clone()
            };
            events::notify(&manager.changes,&account);
        } else {
            let mut s=lock(&self.snapshot);
            if !s.state.terminal() {s.state=state;s.error=error;}
        }
    }
    fn downloaded(&self, bytes: u64) {
        let mut snapshot = lock(&self.snapshot);
        snapshot.done_bytes = Some(bytes.to_string());
        snapshot.total_bytes = Some(bytes.to_string());
        drop(snapshot);
        self.finish(State::Succeeded, None, true);
        #[cfg(target_os = "linux")]
        if let Some(manager) = self.manager.upgrade() {
            manager.cache_changed();
        }
    }
    fn begin_commit(&self,manager:&MediaJobs)->bool {
        if self.cancel.is_cancelled() || manager.recheck(self).is_err() { return false; }
        // Admission/close and this gate share the ledger lock; shutdown either
        // revokes permission first or observes a commit which already won.
        { let l=lock(&manager.ledger);
          if manager.closed.load(Ordering::Acquire) || self.cancel.is_cancelled() || !l.active.contains(&self.seq) { return false; }
          if self.phase.compare_exchange(0,2,Ordering::AcqRel,Ordering::Acquire).is_err() { return false; }
        }
        lock(&self.snapshot).state=State::Committing; self.notify(); true
    }
}

impl MediaJobs {
    pub(crate) fn new(core:Arc<Core>,db:Arc<Mutex<Db>>,changes:broadcast::Sender<events::Invalidation>,directory:crate::DirectoryLifetime,
        #[cfg(target_os = "linux")] preferences: Arc<crate::preferences::Service>) ->std::io::Result<Arc<Self>> {
        let mut random=[0u8;16]; getrandom::fill(&mut random).map_err(|_|std::io::Error::other("Could not initialize media jobs."))?;
        Ok(Arc::new(Self { session:random.iter().map(|b|format!("{b:02x}")).collect(),core,db,changes,
            ledger:Mutex::new(Ledger { entries:BTreeMap::new(), keys:BTreeMap::new(), active:BTreeSet::new(), native_busy:false,progress_dirty:BTreeSet::new(),progress_last:BTreeMap::new(),
                #[cfg(target_os = "linux")] automatic: BTreeMap::new() }),
            downloads:Arc::new(Semaphore::new(2)),provider:Mutex::new(None),closed:Arc::new(AtomicBool::new(false)),stop:CancellationToken::new(),tasks:Mutex::new(Vec::new()),directory,
            #[cfg(target_os = "linux")] automatic: automatic::Downloads::default(),
            #[cfg(target_os = "linux")]
            cache_dirty: Arc::new(tokio::sync::Notify::new()),
            #[cfg(target_os = "linux")] preferences,
            #[cfg(target_os = "linux")] destination_policy: Arc::default(),
            #[cfg(all(test, target_os = "linux"))] before_default_claim: Mutex::default() }))
    }
    pub(crate) fn save_available(&self)->bool { lock(&self.provider).is_some() && !self.closed.load(Ordering::Acquire) }
    #[cfg(target_os = "linux")]
    pub(crate) fn reserve_export_destination(self: &Arc<Self>) -> Result<Arc<ExportDestination>> {
        let provider = lock(&self.provider).clone().ok_or(Failure::Unsupported)?;
        let mut ledger = lock(&self.ledger);
        if self.closed.load(Ordering::Acquire) { return Err(Failure::Unavailable); }
        if ledger.native_busy { return Err(Failure::Conflict); }
        ledger.native_busy = true;
        Ok(Arc::new(ExportDestination {
            manager: self.clone(), provider, settled: AtomicBool::new(true),
        }))
    }
    pub(crate) fn install(&self,provider:Arc<dyn SaveDialog>) { *lock(&self.provider)=Some(provider); }
    #[cfg(target_os = "linux")]
    pub(crate) fn save_dialog(&self) -> Option<Arc<dyn SaveDialog>> {
        lock(&self.provider).clone()
    }
    fn target(db:&Db,thread:&Thread,id:&str,attachment_id:Option<&str>)->Result<Target> {
        let owner=ch_db::get_account(db.conn(),&thread.account_id)?.ok_or(Failure::Missing)?;
        if !owner.enabled { return Err(Failure::Unavailable); }
        let conv=ch_db::get_conversation(db.conn(),&thread.account_id,&thread.chat_id)?.filter(|c|!c.is_gone).ok_or(Failure::Missing)?;
        if let Some(topic)=&thread.topic_id { ch_db::get_topic(db.conn(),conv.id,topic)?.filter(|t|!t.is_gone).ok_or(Failure::Missing)?; }
        let row=ch_db::get_message(db.conn(),conv.id,id)?.ok_or(Failure::Missing)?;
        if row.topic_id!=thread.topic_id { return Err(Failure::Missing); }
        if row.deleted_at.is_some() || row.is_scheduled || id.starts_with("local:") || matches!(row.delivery.as_deref(),Some("sending"|"failed")) { return Err(Failure::Conflict); }
        let (media, attachment_kind) = if let Some(attachment_id) = attachment_id {
            if owner.plugin_id != "max" { return Err(Failure::Unsupported); }
            let (media, kind) = album::selected(db, &thread.account_id, &row, attachment_id)?;
            (media, Some(kind))
        } else {
            (row.media.clone().ok_or(Failure::Conflict)?, None)
        };
        if media.bytes.is_some_and(|b|b>MAX_CACHE_FILE_BYTES) { return Err(Failure::Conflict); }
        Ok(Target {owner,row,media,attachment_kind})
    }
    fn checked(db:&Db,job:&Job)->Result<Target> {
        let s=job.snapshot(); let target=Self::target(db,&s.thread,&s.message_id,s.attachment_id.as_deref())?;
        if target.owner.plugin_id!=job.plugin || target.row.id!=job.row || target.row.conversation_id!=job.conversation || lock(&job.fingerprint).as_ref()!=Some(&fingerprint(target.media.clone())) { return Err(Failure::Conflict); }
        Ok(target)
    }
    fn recheck(&self,job:&Job)->Result<Target> { Self::checked(&lock(&self.db),job) }
    fn live(&self,target:&Target)->Result<()> {
        if !self.core.host().account(&target.owner.plugin_id,&target.owner.account_id).is_some_and(|a|matches!(a.phase,AccountPhase::Running)) { return Err(Failure::Unavailable); }
        if !self.core.host().plugin_state(&target.owner.plugin_id).and_then(|p|p.capabilities().cloned())
            .is_some_and(|c|c.has("media.download") && (target.attachment_kind.is_none() || c.has("media.attachments"))) {
            return Err(Failure::Unsupported);
        }
        Ok(())
    }
    pub(crate) fn close(&self) {
        let jobs={let l=lock(&self.ledger);self.closed.store(true,Ordering::Release);self.stop.cancel();l.active.iter().filter_map(|id|l.entries.get(id).cloned()).collect::<Vec<_>>()};
        for job in jobs { job.cancel(); }
        for task in lock(&self.tasks).drain(..) { task.abort(); }
    }
    fn active_jobs(&self)->Vec<Arc<Job>> { let l=lock(&self.ledger); l.active.iter().filter_map(|id|l.entries.get(id).cloned()).collect() }
    pub(crate) fn cancel_account(&self,id:&str) { for job in self.active_jobs() { if job.snapshot().thread.account_id==id { job.cancel(); } } }
    #[cfg(target_os = "linux")]
    fn cache_changed(&self) {
        self.cache_dirty.notify_one();
        let _ = self.changes.send(events::Invalidation::CacheStorage);
    }
    pub(crate) fn applied(&self,plugin:&str,applied:&Applied) {
        #[cfg(target_os = "linux")]
        if applied.changes.iter().any(|change| matches!(change, Change::MediaReady { .. } | Change::AvatarReady { .. })) {
            self.cache_changed();
        }
        for change in &applied.changes { if let Change::TransferProgress(p)=change { self.progress(plugin,p); } }
    }
    fn progress(&self,plugin:&str,p:&TransferProgressEvent) {
        let Some(RequestId::Number(wire))=&p.request_id else { return; };
        if p.direction!=TransferDirection::Download { return; }
        #[cfg(target_os = "linux")]
        self.automatic.progress(plugin, *wire, p);
        for job in self.active_jobs() {
            if job.plugin!=plugin || job.wire.get()!=Some(wire) { continue; }
            let mut s=lock(&job.snapshot);
            if s.state.terminal() || s.kind!=Kind::Download || s.thread.account_id!=p.account_id || p.chat_id.as_ref().is_some_and(|id|id!=&s.thread.chat_id) || p.message_id.as_ref().is_some_and(|id|id!=&s.message_id) { continue; }
            let previous=s.done_bytes.as_deref().and_then(|n|n.parse::<u64>().ok());
            if previous.is_some_and(|old|p.done_bytes<old) { continue; }
            s.done_bytes=Some(p.done_bytes.to_string()); s.total_bytes=p.total_bytes.filter(|t|*t>=p.done_bytes).map(|v|v.to_string());
            let account=s.thread.account_id.clone(); drop(s);
            if p.done_bytes>MAX_CACHE_FILE_BYTES { job.cancel(); }
            lock(&self.ledger).progress_dirty.insert(account);
        }
    }
    pub(crate) fn flush_progress(&self) {
        let now=Instant::now(); let mut l=lock(&self.ledger);
        let ready:Vec<_>=l.progress_dirty.iter().filter(|a|l.progress_last.get(*a).is_none_or(|last|now.duration_since(*last)>=PROGRESS_INTERVAL)).cloned().collect();
        for account in ready { l.progress_dirty.remove(&account); l.progress_last.insert(account.clone(),now); events::notify(&self.changes,&account); }
    }
}

impl App {
    /// Setup-only native injection. Never exposed as an application operation.
    pub fn set_save_dialog(&mut self,provider:Arc<dyn SaveDialog>) { self.media.install(provider); }
    pub(crate) async fn start_media(&self,thread:Thread,message_id:String,attachment_id:Option<String>,session_id:String,request_key:String,start:StartKind)->Result<Value> {
        let (kind, choose_destination) = match start {
            StartKind::Download => (Kind::Download, false),
            StartKind::Save { choose_destination } => (Kind::Save, choose_destination),
        };
        if !valid_thread(&thread)||!is_valid_id(&message_id)||!valid_key(&request_key)||session_id!=self.media.session
            || attachment_id.as_deref().is_some_and(|id| !album::valid_id(id)) { return Err(Failure::Invalid); }
        let owner=self.account(&thread.account_id).await?;
        { let l=lock(&self.media.ledger); if let Some(seq)=l.keys.get(&request_key) {
            let job=l.entries.get(seq).ok_or(Failure::Internal)?; let s=job.snapshot();
            if s.thread!=thread||s.message_id!=message_id||s.attachment_id!=attachment_id||s.kind!=kind||job.choose_destination!=choose_destination||job.plugin!=owner.plugin_id { return Err(Failure::Invalid); }
            return Ok(json!(s));
        } }
        let t=thread.clone(); let id=message_id.clone(); let selected=attachment_id.clone();
        let target=self.read(move|db|MediaJobs::target(db,&t,&id,selected.as_deref())).await;
        let provider=lock(&self.media.provider).clone();
        let target=target.and_then(|target|{
            if kind==Kind::Download {self.media.live(&target)?;}else if provider.is_none(){return Err(Failure::Unsupported);}
            Ok(target)
        });
        #[cfg(target_os = "linux")]
        let (automatic_handoff, handoff_run, initially_uncached);
        let job={ let mut l=lock(&self.media.ledger);
            // A duplicate may have arrived during the asynchronous DB read.
            if let Some(seq)=l.keys.get(&request_key) { let j=l.entries.get(seq).ok_or(Failure::Internal)?; let s=j.snapshot(); if s.thread!=thread||s.message_id!=message_id||s.attachment_id!=attachment_id||s.kind!=kind||j.choose_destination!=choose_destination||j.plugin!=owner.plugin_id { return Err(Failure::Invalid); } return Ok(json!(s)); }
            let target=target?;
            if self.media.closed.load(Ordering::Acquire) { return Err(Failure::Unavailable); }
            if l.keys.len()>=MAX_KEYS || l.active.len()>=MAX_ACTIVE || kind==Kind::Save&&l.native_busy { return Err(Failure::Conflict); }
            if l.active.iter().filter_map(|id|l.entries.get(id)).any(|j|{let s=j.snapshot();s.thread==thread&&s.message_id==message_id&&s.attachment_id==attachment_id&&s.kind==kind}) { return Err(Failure::Conflict); }
            #[cfg(target_os = "linux")]
            {
                automatic_handoff = l.automatic.values().find_map(|admission| match admission {
                    automatic::Admission::Downloading { attachment, handoff } if kind == Kind::Download
                        && attachment == &attachment_id
                        && handoff.matches(&target.owner.plugin_id, &thread, &message_id) => Some(handoff.clone()),
                    _ => None,
                });
                handoff_run = automatic_handoff.as_ref().and_then(|_| {
                    self.core.host().running_account_token(&target.owner.plugin_id, &thread.account_id)
                });
                initially_uncached = target.media.path.is_none();
            }
            let seq=l.entries.len() as u64+1; let snapshot=Snapshot {id:format!("{}-{seq}",self.media.session),session_id:session_id.clone(),request_key:request_key.clone(),thread,message_id,attachment_id,kind,state:State::Queued,cancel_requested:false,done_bytes:None,total_bytes:None,error:None};
            let job=Arc::new(Job {seq,plugin:target.owner.plugin_id,conversation:target.row.conversation_id,row:target.row.id,fingerprint:Mutex::new(Some(fingerprint(target.media))),snapshot:Mutex::new(snapshot),choose_destination,cancel:self.media.stop.child_token(),wire:Arc::new(OnceLock::new()),phase:AtomicU8::new(0),manager:Arc::downgrade(&self.media)});
            l.keys.insert(request_key,seq); l.entries.insert(seq,job.clone()); l.active.insert(seq); if kind==Kind::Save { l.native_busy=true; } job
        };
        let answer=json!(job.snapshot()); job.notify();
        let context=Worker { core:self.core.clone(),db:self.db.clone(),closed:self.media.closed.clone(),downloads:self.media.downloads.clone(),provider,directory:self.media.directory.clone(),
            #[cfg(target_os = "linux")] automatic_handoff,
            #[cfg(target_os = "linux")] handoff_run,
            #[cfg(target_os = "linux")] initially_uncached };
        let worker_job=job.clone();
        let task=tokio::spawn(async move {
            use futures_util::FutureExt;
            let result=std::panic::AssertUnwindSafe(context.run(worker_job.clone())).catch_unwind().await;
            if result.is_err() { worker_job.finish(State::Unknown,Some(JobError::unknown()),false); }
        });
        let mut tasks=lock(&self.media.tasks); tasks.retain(|t|!t.is_finished()); tasks.push(task);
        Ok(answer)
    }
    pub(crate) async fn list_media(&self,thread:Thread,cursor:Option<String>,request_key:Option<String>)->Result<Value> {
        if !valid_thread(&thread)||cursor.is_some()&&request_key.is_some()||request_key.as_deref().is_some_and(|k|!valid_key(k)) { return Err(Failure::Invalid); }
        let owner=self.account(&thread.account_id).await?; let l=lock(&self.media.ledger);
        let mut bound=u64::MAX;
        if let Some(cursor)=cursor { if !is_valid_id(&cursor) {return Err(Failure::Invalid);} let seq=cursor.strip_prefix(&format!("{}-",self.media.session)).and_then(|v|v.parse::<u64>().ok()).ok_or(Failure::Invalid)?; let job=l.entries.get(&seq).ok_or(Failure::Invalid)?;
            if job.snapshot().thread!=thread||job.snapshot().id!=cursor||job.plugin!=owner.plugin_id { return Err(Failure::Invalid); } bound=seq;
        }
        let jobs:Vec<_>=if let Some(key)=request_key {
            match l.keys.get(&key).and_then(|seq|l.entries.get(seq)) { Some(j)=>{ let s=j.snapshot(); if s.thread!=thread||j.plugin!=owner.plugin_id { return Err(Failure::Missing); } vec![s] },None=>vec![] }
        } else { l.entries.range(..bound).rev().filter(|(_,j)|j.plugin==owner.plugin_id).map(|(_,j)|j.snapshot()).filter(|s|s.thread==thread).take(PAGE+1).collect() };
        let next=if jobs.len()>PAGE {Some(jobs[PAGE-1].id.clone())}else{None};
        Ok(json!({"sessionId":self.media.session,"jobs":jobs.into_iter().take(PAGE).collect::<Vec<_>>(),"nextCursor":next,"remainingRequestKeys":MAX_KEYS-l.keys.len()}))
    }
    pub(crate) async fn cancel_media(&self,thread:Thread,session:String,id:String)->Result<Value> {
        if !valid_thread(&thread)||!is_valid_id(&id)||session!=self.media.session { return Err(Failure::Invalid); }
        let owner=self.account(&thread.account_id).await?;
        let job={let l=lock(&self.media.ledger);l.entries.values().find(|j|j.snapshot().id==id).cloned().ok_or(Failure::Missing)?};
        if job.snapshot().thread!=thread||job.plugin!=owner.plugin_id { return Err(Failure::Missing); } job.cancel(); Ok(json!(job.snapshot()))
    }
}

struct Worker { core:Arc<Core>, db:Arc<Mutex<Db>>, closed:Arc<AtomicBool>,downloads:Arc<Semaphore>,provider:Option<Arc<dyn SaveDialog>>,directory:crate::DirectoryLifetime,
    #[cfg(target_os = "linux")] automatic_handoff: Option<automatic::Handoff>,
    #[cfg(target_os = "linux")] handoff_run: Option<CancellationToken>,
    #[cfg(target_os = "linux")] initially_uncached: bool,
}

impl Worker {
    async fn check(&self,job:&Arc<Job>)->Result<Target> { let db=self.db.clone();let j=job.clone();let closed=self.closed.clone();crate::projection::blocking(move||{if closed.load(Ordering::Acquire){return Err(Failure::Unavailable);}MediaJobs::checked(&lock(&db),&j)}).await }
    async fn run(self,job:Arc<Job>) {
        let kind=job.snapshot().kind;
        match kind {Kind::Download=>self.download(job).await,Kind::Save=>self.save(job).await}
    }
    async fn download(self,job:Arc<Job>) {
        #[cfg(target_os = "linux")]
        let (awaited_automatic, confirmation) = if let Some(mut handoff) = self.automatic_handoff.clone() {
            let outcome = tokio::select! {
                biased;
                _ = job.cancel.cancelled() => { job.finish(State::Cancelled, None, true); return; },
                outcome = handoff.wait() => outcome,
                _ = tokio::time::sleep(CANCEL_AFTER) => automatic::HandoffOutcome::Unknown,
            };
            let automatic::HandoffOutcome::Settled(confirmation) = outcome else {
                job.finish(State::Unknown, Some(JobError::unknown()), true);
                return;
            };
            (true, confirmation.filter(|_| handoff.source.same_run()))
        } else { (false, None) };
        let permit=tokio::select!{_ = job.cancel.cancelled()=>{job.finish(State::Cancelled,None,true);return;},p=self.downloads.clone().acquire_owned()=>p};
        let Ok(_permit)=permit else { job.finish(State::Failed,Some(JobError::new("unavailable","unavailable")),true);return; };
        if job.cancel.is_cancelled() {job.finish(State::Cancelled,None,true);return;}
        let target=match self.check(&job).await {Ok(t)=>t,Err(_)=>{job.finish(State::Failed,Some(JobError::new("conflict","changed")),true);return;}};
        #[cfg(target_os = "linux")]
        {
            let run_revoked = || awaited_automatic
                && self.handoff_run.as_ref().is_none_or(CancellationToken::is_cancelled);
            if run_revoked() {
                job.finish(State::Failed, Some(JobError::new("unavailable", "unavailable")), true);
                return;
            }
            if let Some(path) = target.media.path.as_ref()
                && (self.initially_uncached || confirmation.is_some())
                && confirmation.as_ref().is_none_or(|confirmation| &confirmation.path == path)
                && let Some(bytes) = self.verify_download_cache(&target, path).await
                && confirmation.is_none_or(|confirmation| confirmation.bytes == bytes)
                && self.check(&job).await.is_ok_and(|current| current.media.path.as_ref() == Some(path))
            {
                if job.cancel.is_cancelled() {
                    job.finish(State::Cancelled, None, true);
                } else if run_revoked() {
                    job.finish(State::Failed, Some(JobError::new("unavailable", "unavailable")), true);
                } else {
                    job.downloaded(bytes);
                }
                return;
            }
        }
        if let Some(manager)=job.manager.upgrade() { if manager.live(&target).is_err(){job.finish(State::Failed,Some(JobError::new("unavailable","unavailable")),true);return;} }
        else { return; }
        let s=job.snapshot();let params=MediaDownloadParams{account_id:s.thread.account_id.clone(),chat_id:s.thread.chat_id.clone(),message_id:s.message_id.clone(),attachment_id:s.attachment_id.clone(),what:MediaWhat::Full,priority:None,max_bytes:None};
        let Ok(params)=serde_json::to_value(params) else {job.finish(State::Failed,Some(JobError::new("internal","internal")),true);return;};
        if !job.set_state(State::Running){job.finish(State::Cancelled,None,true);return;}job.notify();
        #[cfg(target_os = "linux")]
        let bundle_host = self.core.host().clone();
        #[cfg(target_os = "linux")]
        let bundled = bundle_host.bundled_cache_run(&job.plugin, &s.thread.account_id);
        let call=self.core.host().call_raw_tracked(&job.plugin,"media.download",params,Some(job.cancel.clone()),Some(job.wire.clone()));
        tokio::pin!(call);
        let raw=tokio::select!{result=&mut call=>result,_=tokio::time::sleep(CANCEL_AFTER)=>{job.cancel();(&mut call).await}};
        let raw=match raw {Ok(v)=>v,Err(error)=>{let cancelled=matches!(&error,HostError::Rpc(e) if e.code()==ErrorCode::Cancelled);let definite=matches!(&error,HostError::Rpc(e) if matches!(e.code(),ErrorCode::NotFound|ErrorCode::NotSupported|ErrorCode::Forbidden|ErrorCode::AuthRequired|ErrorCode::InvalidParams));
            job.finish(if cancelled{State::Cancelled}else if definite{State::Failed}else{State::Unknown},if cancelled{None}else if definite{Some(JobError::new("unavailable","unavailable"))}else{Some(JobError::unknown())},true);return;}};
        let result=match serde_json::from_value::<MediaDownloadResult>(raw){Ok(r)=>r,Err(_)=>{job.finish(State::Unknown,Some(JobError::unknown()),true);return;}};
        if result.attachment_id != s.attachment_id {
            job.finish(State::Unknown, Some(JobError::unknown()), true);
            return;
        }
        let root=self.core.host().config().cache_dir(&s.thread.account_id);let path=PathBuf::from(&result.path);
        #[cfg(target_os = "linux")]
        let bundled_root = root.clone();
        let core=self.core.clone();
        let directory=self.directory.clone();
        let checked=tokio::task::spawn_blocking(move||CacheRead::open(&core,directory,&root,&path)).await;
        let file=match checked {Ok(Ok(f))=>f,Ok(Err(e))=>{job.finish(State::Failed,Some(cache_error(e)),true);return;},Err(_)=>{job.finish(State::Unknown,Some(JobError::unknown()),true);return;}};
        let bytes=file.file.metadata().byte_len;
        if job.snapshot().done_bytes.as_deref().and_then(|v|v.parse::<u64>().ok()).is_some_and(|done|done>bytes) {
            job.finish(State::Failed,Some(JobError::new("conflict","changed")),true);return;
        }
        if s.attachment_id.is_some() && result.bytes.is_some_and(|expected| expected != bytes) {
            job.finish(State::Unknown, Some(JobError::unknown()), true);
            return;
        }
        let j=job.clone();
        let applied=self.core.ingest().with_ingest(move|ing|->Result<Option<Applied>> {
            #[cfg(target_os = "linux")]
            let bundled = bundled.as_ref()
                .filter(|_| bundle_host.bundled_cache_writer(&j.plugin))
                .map(|run| (run, bundled_root.as_path()));
            let tx = ing.db().transaction()?;
            let original = MediaJobs::checked(ing.db(),&j)?;
            if original.attachment_kind.is_some() && j.cancel.is_cancelled() { return Err(Failure::Conflict); }
            let applied = adopt_download(ing, &tx, original, &s.thread, result.path, &file,
                #[cfg(target_os = "linux")] bundled)?;
            tx.commit().map_err(ch_db::Error::from)?;
            drop(file);
            Ok(applied)
        }).await;
        match applied {Ok(Ok(applied))=>{if let Some(applied)=applied {self.core.bus().publish_local("media-jobs",applied);}job.downloaded(bytes);},_=>job.finish(State::Unknown,Some(JobError::unknown()),true)}
    }
    #[cfg(target_os = "linux")]
    async fn verify_download_cache(&self, target: &Target, path: &str) -> Option<u64> {
        let core = self.core.clone();
        let directory = self.directory.clone();
        let root = core.host().config().cache_dir(&target.owner.account_id);
        let path = PathBuf::from(path);
        tokio::task::spawn_blocking(move || {
            let file = CacheRead::open(&core, directory, &root, &path).ok()?;
            file.file.check_unchanged().ok()?;
            Some(file.file.metadata().byte_len)
        }).await.ok().flatten()
    }
    async fn save(self,job:Arc<Job>) {
        if job.cancel.is_cancelled(){job.finish(State::Cancelled,None,true);return;}
        let target=match self.check(&job).await {Ok(t)=>t,Err(_)=>{job.finish(State::Failed,Some(JobError::new("conflict","changed")),true);return;}};
        let Some(path)=target.media.path else {job.finish(State::Failed,Some(JobError::new("not_found","notCached")),true);return;};
        let name=suggested_name(target.media.filename.as_deref());
        let root=self.core.host().config().cache_dir(&target.owner.account_id);
        let core=self.core.clone();
        let directory=self.directory.clone();
        let opened=tokio::task::spawn_blocking(move||CacheRead::open(&core,directory,&root,&PathBuf::from(path))).await;
        let source=match opened {Ok(Ok(f))=>f,Ok(Err(e))=>{job.finish(State::Failed,Some(cache_error(e)),true);return;},Err(_)=>{job.finish(State::Failed,Some(JobError::new("internal","internal")),true);return;}};
        if job.cancel.is_cancelled() {job.finish(State::Cancelled,None,true);return;}
        #[cfg(target_os="linux")]
        let source = if let Some(folder) = self.default_folder(&job).await {
            if !job.set_state(State::Running) { job.finish(State::Cancelled, None, true); return; }
            job.notify();
            match self.copy_to(&job, source, SaveDestination::Default(folder, name.clone())).await {
                Ok((source, Err(SaveFileError::DefaultUnavailable))) => source,
                result => { finish_save(&job, result); return; }
            }
        } else {
            source
        };
        let Some(provider)=self.provider.as_ref() else {job.finish(State::Failed,Some(JobError::new("unsupported","unavailable")),true);return;};
        if !job.set_state(State::Choosing){job.finish(State::Cancelled,None,true);return;}job.notify();
        let (tx,mut rx)=oneshot::channel();
        provider.choose(name,Box::new(move|result|{let _=tx.send(result);}));
        // Cancellation cannot dismiss the OS chooser. Keep its reservation until
        // the actual callback; release the held source immediately on cancellation.
        let answer=tokio::select!{result=&mut rx=>result,_=job.cancel.cancelled()=>{drop(source);let result=rx.await;match result {Err(_)|Ok(Err(SaveDialogError::Uncertain))=>job.finish(State::Unknown,Some(JobError::unknown()),false),_=>job.finish(State::Cancelled,None,true)};return;}};
        let answer=match answer {
            Err(_)|Ok(Err(SaveDialogError::Uncertain))=>{job.finish(State::Unknown,Some(JobError::unknown()),false);return;},
            Ok(answer)=>answer,
        };
        if job.cancel.is_cancelled()||self.closed.load(Ordering::Acquire){job.finish(State::Cancelled,None,true);return;}
        let destination=match answer {Ok(Some(p))=>p,Ok(None)=>{job.finish(State::Cancelled,None,true);return;},Err(_)=>{job.finish(State::Failed,Some(JobError::new("unavailable","unavailable")),true);return;}};
        if !job.set_state(State::Running){job.finish(State::Cancelled,None,true);return;}job.notify();
        let result = self.copy_to(&job, source, SaveDestination::Native(destination)).await;
        finish_save(&job, result);
    }

    #[cfg(target_os = "linux")]
    async fn default_folder(&self, job: &Job) -> Option<crate::download_destination::DefaultFolder> {
        if job.choose_destination { return None; }
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            crate::download_destination::Stored::read(lock(&db).conn()).ok()?.default_folder()
        }).await.ok().flatten()
    }

    async fn copy_to(
        &self, job: &Arc<Job>, source: CacheRead, destination: SaveDestination,
    ) -> CopyResult {
        let job = job.clone();
        let closed = self.closed.clone();
        #[cfg(target_os = "linux")]
        let (mutations, private) = (self.core.stage_mutations(), crate::download_destination::private_roots(&self.core));
        #[cfg(target_os = "linux")]
        let (policy, db) = (job.manager.upgrade().map(|manager| manager.destination_policy.clone()), self.db.clone());
        tokio::task::spawn_blocking(move || {
            // The held cache scope and directory remain on the actual worker.
            let mut source = source;
            let directory = source._directory.clone();
            let result = (|| {
                #[cfg(target_os = "linux")]
                directory.0.check_for(&source.owner_root).map_err(|_| SaveFileError::SourceChanged)?;
                #[cfg(target_os = "linux")]
                let owner_root = source.owner_root.clone();
                // One-off native destinations can be in the accounts tree.
                // Keep the existing mutation fence through destination close.
                #[cfg(target_os = "linux")]
                let _mutation = mutations.begin().map_err(|_| SaveFileError::Unavailable)?;
                let cancelled = || job.cancel.is_cancelled() || closed.load(Ordering::Acquire);
                let progress = |done: u64, total: u64| {
                    let mut snapshot = lock(&job.snapshot);
                    snapshot.done_bytes = Some(done.to_string());
                    snapshot.total_bytes = Some(total.to_string());
                    let account = snapshot.thread.account_id.clone();
                    drop(snapshot);
                    if let Some(manager) = job.manager.upgrade() {
                        lock(&manager.ledger).progress_dirty.insert(account);
                    }
                };
                let begin_commit = || {
                    #[cfg(target_os = "linux")]
                    if directory.0.check_for(&owner_root).is_err() { return false; }
                    #[cfg(not(target_os = "linux"))]
                    let _directory = directory;
                    let Some(manager) = job.manager.upgrade() else { return false; };
                    job.begin_commit(&manager)
                };
                match destination {
                    SaveDestination::Native(path) => save_file::publish(
                        &mut source.file, &path, MAX_CACHE_FILE_BYTES, cancelled, progress, begin_commit,
                    ),
                    #[cfg(target_os = "linux")]
                    SaveDestination::Default(folder, name) => save_file::publish_in_folder(
                        &mut source.file, &folder.selection, &name, &private, cancelled, progress, || {
                            #[cfg(test)]
                            if let Some(manager) = job.manager.upgrade() {
                                let checkpoint = lock(&manager.before_default_claim).take();
                                if let Some(checkpoint) = checkpoint { checkpoint(); }
                            }
                            let policy = policy.as_ref().ok_or(SaveFileError::Cancelled)?;
                            let claim = lock(policy);
                            if cancelled() { return Err(SaveFileError::Cancelled); }
                            if !folder.is_current(lock(&db).conn()).map_err(|_| SaveFileError::Unavailable)? {
                                return Err(SaveFileError::DefaultUnavailable);
                            }
                            begin_commit().then_some(claim).ok_or(SaveFileError::Cancelled)
                        },
                    ),
                }
            })();
            (source, result)
        }).await
    }
}

enum SaveDestination {
    Native(PathBuf),
    #[cfg(target_os = "linux")]
    Default(crate::download_destination::DefaultFolder, String),
}

type CopyResult = std::result::Result<(CacheRead, std::result::Result<u64, SaveFileError>), tokio::task::JoinError>;

fn finish_save(job: &Job, copied: CopyResult) {
    match copied.map(|(_, result)| result) {
        Ok(Ok(_)) => job.finish(State::Succeeded, None, true),
        Ok(Err(SaveFileError::Cancelled)) => {
            if job.cancel.is_cancelled() { job.finish(State::Cancelled, None, true); }
            else { job.finish(State::Failed, Some(JobError::new("conflict", "changed")), true); }
        }
        Ok(Err(SaveFileError::OutcomeUnknown)) | Err(_) => job.finish(State::Unknown, Some(JobError::unknown()), true),
        Ok(Err(error)) => job.finish(State::Failed, Some(match error {
            SaveFileError::Conflict => JobError::new("conflict", "destinationExists"),
            SaveFileError::SourceChanged => JobError::new("conflict", "changed"),
            SaveFileError::TooLarge => JobError::new("conflict", "tooLarge"),
            SaveFileError::Unavailable => JobError::new("unsupported", "unsupportedDestination"),
            _ => JobError::new("internal", "internal"),
        }), true),
    }
}

fn cache_error(error:CacheFileError)->JobError { match error {CacheFileError::TooLarge=>JobError::new("conflict","tooLarge"),CacheFileError::Changed=>JobError::new("conflict","changed"),CacheFileError::Unsupported=>JobError::new("unsupported","unsafeCache"),CacheFileError::Cancelled=>JobError::new("unavailable","unavailable"),_=>JobError::new("not_found","unsafeCache")} }
fn suggested_name(name:Option<&str>)->String {
    let clean:String=name.unwrap_or("").chars().filter(|c|!c.is_control()&&!matches!(*c,'/'|'\\'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')).take(100).collect();
    let clean = clean.trim_matches(|c: char| c == '.' || c.is_whitespace());
    let end = clean.floor_char_boundary(240.min(clean.len()));
    if clean.is_empty() { "attachment".into() } else { clean[..end].into() }
}

fn adopt_download(
    ingest: &ch_core::ingest::Ingest, tx: &ch_db::Transaction<'_>, target: Target, thread: &Thread,
    path: String, file: &CacheRead,
    #[cfg(target_os = "linux")] bundled: Option<(&CancellationToken, &std::path::Path)>,
) -> Result<Option<Applied>> {
    #[cfg(target_os = "linux")]
    let proof = bundled.and_then(|(run, cache_root)| {
        crate::cache_storage::BundledDownload::capture(
            cache_root, run, &target.owner, target.attachment_kind.as_deref().unwrap_or("full"),
            target.row.id, &path, &file.file,
        ).map(|proof| (proof, run))
    });
    let applied = if let Some(kind) = target.attachment_kind {
        file.file.check_unchanged().map_err(|_| Failure::Conflict)?;
        let now = ch_db::now_millis();
        album::save_cache_index(tx, &MediaFileRow {
            path, account_id: thread.account_id.clone(), kind, message_id: Some(target.row.id),
            media_kind: Some(target.media.kind.as_str().to_owned()),
            bytes: i64::try_from(file.file.metadata().byte_len).ok(), created_at: now, last_access_at: now,
        })?;
        None
    } else {
        let event = MediaReadyEvent {
            account_id: thread.account_id.clone(), chat_id: thread.chat_id.clone(),
            message_id: target.row.message_id, path: Some(path), thumb_path: None,
        };
        Some(ingest.apply_media_ready_in_transaction(tx, &target.owner.plugin_id, &event)
            .map_err(|_| Failure::Internal)?)
    };
    #[cfg(target_os = "linux")]
    if let Some((proof, run)) = proof {
        proof.record(tx, run, &file.file)?;
    }
    Ok(applied)
}

#[cfg(test)]
#[path="media_tests.rs"]
mod tests;
