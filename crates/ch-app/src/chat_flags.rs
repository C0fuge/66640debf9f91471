//! One-use proof of an exact dialog observation, scoped to the active account run.
use crate::{
    App, events,
    wire::{Failure, Result, Thread},
};
use ch_core::runtime::{Core, AccountStorageObservation, AccountStorageBinding};
use ch_db::{
    Db,
    types::{AccountRow, ConversationRow},
};
use ch_protocol::{
    capabilities::Capabilities,
    methods::{ChatsGetResult, ChatsSetFlagsParams, ChatsSetAutoDeleteParams},
    dto::Conversation, Timestamp,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap,BTreeSet},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::{
    sync::{Semaphore, oneshot},
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;

const LIMIT: usize = 64;
const TTL: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Flag {
    Pinned,
    MarkedUnread,
    Archived,
    Muted,
}

/// Distinguish an omitted end from an explicitly supplied null on old flags.
#[derive(Default)]
pub(crate) enum End { #[default] Absent, Supplied(Option<String>) }
impl<'de> Deserialize<'de> for End {
    fn deserialize<D: serde::Deserializer<'de>>(d:D)->std::result::Result<Self,D::Error> {
        Option::<String>::deserialize(d).map(Self::Supplied)
    }
}
pub(crate) enum Change {
    Flag {flag:Flag,value:bool,end:End},
    AutoDelete {seconds:u64},
}
pub(crate) struct Set {pub session:String,pub token:String,pub change:Change}
impl Change {
    fn end(&self)->Result<Option<Timestamp>> {
        match self {
            Self::Flag {flag:Flag::Muted,value:true,end:End::Supplied(Some(end))}=> {
                let ms=end.parse::<i64>().map_err(|_|Failure::Invalid)?;
                if ms.to_string()!=*end || ms<=Timestamp::now().unix_millis() || ms>i64::from(i32::MAX)*1000 || ms%1000!=0 {return Err(Failure::Invalid);}
                Timestamp::from_unix_millis(ms).map(Some).ok_or(Failure::Invalid)
            },
            Self::Flag {flag:Flag::Muted,value:false,end:End::Absent|End::Supplied(None)}=>Ok(None),
            Self::Flag {flag:Flag::Muted,..}=>Err(Failure::Invalid),
            Self::Flag {end:End::Absent,..}=>Ok(None),
            Self::Flag {..}=>Err(Failure::Invalid),
            Self::AutoDelete {seconds} if *seconds<=i32::MAX as u64=>Ok(None),
            Self::AutoDelete {..}=>Err(Failure::Invalid),
        }
    }
}
#[derive(Clone,Copy,Default,PartialEq,serde::Serialize,Deserialize)]
#[serde(rename_all="lowercase")]
enum MuteState {#[default] Unknown,Inherited,Explicit}
#[derive(Clone,Default)]
struct Settings {muted:Option<bool>,end:Option<Timestamp>,state:MuteState,seconds:Option<u64>,can_mute:bool,can_auto_delete:bool}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {mute_state:MuteState,can_set_mute:bool,can_set_auto_delete:bool}
impl Settings {
    fn observed(obs:&Conversation,caps:&Capabilities,plugin:&str)->Self {
        let namespace=if plugin=="max" {"max"}else{"telegram"};
        let metadata=obs.ext.as_ref().and_then(|ext|ext.get(namespace)).and_then(|value|value.get("chat_settings"))
            .and_then(|value|serde_json::from_value::<Metadata>(value.clone()).ok());
        let Some(meta)=metadata else {return Self::default();};
        let (state,muted,end)=match meta.mute_state {
            MuteState::Explicit if obs.muted.is_some() && obs.mute_until.is_some()=> (MuteState::Explicit,obs.muted,obs.mute_until),
            MuteState::Explicit if plugin=="max" && obs.muted==Some(true)=> (MuteState::Explicit,Some(true),None),
            MuteState::Inherited if obs.muted.is_none() && obs.mute_until.is_none()=> (MuteState::Inherited,None,None),
            _=>(MuteState::Unknown,None,None),
        };
        let seconds=obs.auto_delete_seconds.filter(|seconds|*seconds<=i32::MAX as u64);
        Self {muted,end,state,seconds,
            can_mute:state!=MuteState::Unknown && meta.can_set_mute && caps.has("chat.get") && caps.has("chat.flags") && caps.has("chat.mute"),
            can_auto_delete:seconds.is_some() && meta.can_set_auto_delete && caps.has("chat.get") && caps.has("auto_delete")}
    }
}

pub(crate) struct Target {
    pub(crate) thread: Thread,
    pub(crate) owner: AccountRow,
    pub(crate) original: AccountStorageObservation,
    pub(crate) self_id: Option<String>,
    pub(crate) row: ConversationRow,
    pub(crate) caps: Arc<Capabilities>,
    pub(crate) run: CancellationToken,
}

impl Target {
    pub(crate) fn live(&self, core: &Core) -> Result<()> {
        if core.storage_failed() || self.original.is_revoked() || self.run.is_cancelled()
            || !core
                .host()
                .plugin_state(&self.owner.plugin_id)
                .and_then(|s| s.capabilities().cloned())
                .is_some_and(|c| Arc::ptr_eq(&self.caps, &c))
        {
            return Err(Failure::Unavailable);
        }
        let current=core.host().account(&self.owner.plugin_id,&self.owner.account_id).ok_or(Failure::Unavailable)?;
        if current.me.map(|me|me.id)!=self.self_id {return Err(Failure::Conflict);}
        Ok(())
    }

    pub(crate) fn exists(&self, db: &Db) -> Result<()> {
        if self.original.is_revoked() {return Err(Failure::Unavailable);}
        if !ch_db::get_account(db.conn(), &self.owner.account_id)?.is_some_and(|a| {
            a.enabled
                && a.plugin_id == self.owner.plugin_id
                && a.created_at == self.owner.created_at
        }) {
            return Err(Failure::Unavailable);
        }
        if !ch_db::get_conversation(db.conn(), &self.thread.account_id, &self.thread.chat_id)?
            .is_some_and(|c| {
                !c.is_gone
                    && c.id == self.row.id
                    && c.created_at == self.row.created_at
                    && c.kind == self.row.kind
            })
        {
            return Err(Failure::Missing);
        }
        Ok(())
    }
}

struct Proof {
    target: Arc<Target>,
    expires: Instant,
    pinned: Option<bool>,
    marked_unread: Option<bool>,
    archived: Option<bool>,
    settings: Settings,
}

struct Actual { _account:Arc<AccountGuard>, _guard:Option<tokio::sync::OwnedMutexGuard<()>>, _permit:tokio::sync::OwnedSemaphorePermit, _binding:AccountStorageBinding }

struct Task {
    cancel: CancellationToken,
    handle: JoinHandle<()>,
}

#[derive(Default)]
struct State {
    closed: bool,
    proofs: BTreeMap<String, Proof>,
    metadata:BTreeMap<String,group_metadata::Proof>,
    photo:BTreeMap<String,group_photo::Proof>,
    #[cfg(target_os="linux")]
    photo_upload:BTreeMap<String,group_photo_upload::Proof>,
    #[cfg(target_os="linux")]
    photo_receipts:BTreeMap<String,group_photo_upload::Receipt>,
    slow_mode:BTreeMap<String,group_slow_mode::Proof>,
    invite:BTreeMap<String,group_invite_link::Proof>,
    permissions:BTreeMap<String,group_permissions::Proof>,
    member_choices:BTreeMap<String,group_member_invite::Choice>,
    member_invites:BTreeMap<String,group_member_invite::Proof>,
    member_bans:BTreeMap<String,group_member_ban::Proof>,
    member_admins:BTreeMap<String,group_member_admin::Proof>,
    join_requests:BTreeMap<String,group_join_requests::Context>,
    creation_choices:BTreeMap<String,group_create::Choice>,
    creation_reviews:BTreeMap<String,group_create::Proof>,
    creation_receipts:BTreeMap<String,group_create::Receipt>,
    join_reviews:BTreeMap<String,group_join::Proof>,
    join_receipts:BTreeMap<String,group_join::Receipt>,
    #[cfg(target_os="linux")]
    clear_reviews:BTreeMap<String,clear_history::Proof>,
    #[cfg(target_os="linux")]
    clear_admission_reserved:Option<String>,
    #[cfg(target_os="linux")]
    clear_receipts:BTreeMap<String,clear_history::Receipt>,
    #[cfg(target_os="linux")]
    clear_watches:BTreeMap<String,clear_history::Watch>,
    #[cfg(target_os="linux")] leave_reviews:BTreeMap<String,chat_leave::Proof>,
    #[cfg(target_os="linux")] leave_receipts:BTreeMap<String,chat_leave::Receipt>,
    #[cfg(target_os="linux")] leave_watches:BTreeMap<String,chat_leave::Watch>,
    #[cfg(target_os="linux")] leave_admission_reserved:Option<String>,
    pinned_reviews:BTreeMap<String,pinned_order::Proof>,
    pinned_receipts:BTreeMap<String,pinned_order::Receipt>,
    pinned_watches:BTreeMap<String,pinned_order::Watch>,
    pinned_reserved:Option<String>,
    folder_rules_reviews:BTreeMap<String,folder_rules::Proof>,
    folder_rules_receipts:BTreeMap<String,folder_rules::Receipt>,
    folder_rules_watches:BTreeMap<String,folder_rules::Watch>,
    folder_rules_reserved:Option<String>,
    #[cfg(target_os="linux")] account_sign_out_reviews:BTreeMap<String,account_sign_out::Proof>,
    #[cfg(target_os="linux")] account_sign_out_receipts:BTreeMap<String,account_sign_out::Receipt>,
    #[cfg(target_os="linux")] account_sign_out_watches:BTreeMap<String,account_sign_out::Watch>,
    #[cfg(target_os="linux")] account_sign_out_reserved:Option<String>,
    invite_cleaner:bool,
    accounts:BTreeSet<String>,
    tasks: Vec<Task>,
}

impl State {
    fn photo_extra_count(&self)->usize {
        #[cfg(target_os="linux")] {self.photo_upload.len()+self.photo_receipts.len()}
        #[cfg(not(target_os="linux"))] {0}
    }
    fn photo_extra_token(&self,id:&str)->bool {
        #[cfg(target_os="linux")] {self.photo_upload.contains_key(id)||self.photo_receipts.contains_key(id)}
        #[cfg(not(target_os="linux"))] {let _=id;false}
    }

    fn group_proof_count(&self)->usize {self.proofs.len()+self.account_sign_out_count()+self.folder_rules_count()+self.pinned_count()+self.leave_count()+self.clear_count()+self.join_reviews.len()+self.join_receipts.len()+self.creation_choices.len()+self.creation_reviews.len()+self.creation_receipts.len()+self.photo_extra_count()+self.metadata.len()+self.photo.len()+self.slow_mode.len()+self.invite.len()+self.permissions.len()+self.member_choices.len()+self.member_invites.len()+self.member_bans.len()+self.member_admins.len()+self.join_requests.len()}
    fn group_token_exists(&self,id:&str)->bool {self.account_sign_out_token(id)||self.folder_rules_token(id)||self.pinned_token(id)||self.leave_token(id)||self.clear_token(id)||self.join_reviews.contains_key(id)||self.join_receipts.contains_key(id)||self.join_receipts.values().any(|r|r.open_context==id)||self.creation_choices.contains_key(id)||self.creation_reviews.contains_key(id)||self.creation_receipts.contains_key(id)||self.creation_receipts.values().any(|r|r.open_context==id)||self.photo_extra_token(id)||self.metadata.contains_key(id)||self.photo.contains_key(id)||self.slow_mode.contains_key(id)||self.invite.contains_key(id)||self.permissions.contains_key(id)||self.member_choices.contains_key(id)||self.member_invites.contains_key(id)||self.member_bans.contains_key(id)||self.member_admins.contains_key(id)||self.join_requests.contains_key(id)}
    fn prune_group_proofs(&mut self) {
        self.prune_account_sign_out();
        self.prune_folder_rules();
        self.prune_pinned();
        let now=Instant::now();self.proofs.retain(|_,p|p.expires>now&&!p.target.original.is_revoked()&&!p.target.run.is_cancelled());
        #[cfg(target_os="linux")] {self.prune_clear();self.prune_leave();}
        self.join_reviews.retain(|_,p|p.retained());
        self.join_receipts.retain(|_,r|r.retained());
        self.creation_choices.retain(|_,p|p.retained());
        self.creation_reviews.retain(|_,p|p.retained());
        self.creation_receipts.retain(|_,r|r.retained());
        self.metadata.retain(|_,proof|proof.retained());
        self.photo.retain(|_,proof|proof.retained());
        #[cfg(target_os="linux")] {
            self.photo_upload.retain(|_,proof|proof.retained());
            self.photo_receipts.retain(|_,receipt|matches!(receipt.status,"pending"|"unknown"));
        }
        self.slow_mode.retain(|_,proof|proof.retained());
        self.invite.retain(|_,proof|proof.retained());
        self.permissions.retain(|_,proof|proof.retained());
        self.member_choices.retain(|_,proof|proof.retained());
        self.member_invites.retain(|_,proof|proof.retained());
        self.member_bans.retain(|_,proof|proof.retained());
        self.member_admins.retain(|_,proof|proof.retained());
        self.join_requests.retain(|_,proof|proof.retained());
    }
}

pub(crate) struct Service {
    session: String,
    pinned_sequence:std::sync::atomic::AtomicU64,
    changes:tokio::sync::broadcast::Sender<crate::Invalidation>,
    state: Mutex<State>,
    slots: Arc<Semaphore>,
    invite_wake:Arc<tokio::sync::Notify>,
    #[cfg(test)]
    after_reply: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    #[cfg(test)]
    creation_adopt: Mutex<Option<Arc<dyn Fn()->bool+Send+Sync>>>,
    #[cfg(test)]
    join_adopt: Mutex<Option<Arc<dyn Fn()->bool+Send+Sync>>>,
    #[cfg(test)]
    clear_adopt: Mutex<Option<Arc<dyn Fn()->bool+Send+Sync>>>,
    #[cfg(test)] leave_adopt: Mutex<Option<Arc<dyn Fn()->bool+Send+Sync>>>,
}

struct AccountGuard {service:Arc<Service>,account:String}
impl Drop for AccountGuard {fn drop(&mut self) {self.service.state().accounts.remove(&self.account);}}

fn token() -> std::io::Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|_| std::io::Error::other("Cannot initialize chat preference context"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

impl Service {
    pub(crate) fn new(changes:tokio::sync::broadcast::Sender<crate::Invalidation>) -> std::io::Result<Self> {
        Ok(Self {
            session: token()?,
            pinned_sequence:std::sync::atomic::AtomicU64::new(1),
            changes,
            state: Mutex::default(),
            slots: Arc::new(Semaphore::new(4)),
            invite_wake:Arc::new(tokio::sync::Notify::new()),
            #[cfg(test)]
            after_reply: Mutex::default(),
            #[cfg(test)]
            creation_adopt: Mutex::default(),
            #[cfg(test)]
            join_adopt: Mutex::default(),
            #[cfg(test)]
            clear_adopt: Mutex::default(),
            #[cfg(test)] leave_adopt: Mutex::default(),
        })
    }
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub(crate) fn close(&self) {
        let mut s = self.state();
        s.closed = true;
        s.invalidate_account_sign_out(None,None);
        s.invalidate_folder_rules(None,None);
        s.invalidate_pinned(None,None);
        s.invalidate_clear(None);
        s.invalidate_leave(None,None);
        s.proofs.clear();
        s.metadata.clear();
        s.join_reviews.clear();
        for r in s.join_receipts.values_mut() {r.revoke();}
        s.creation_choices.clear();
        s.creation_reviews.clear();
        for r in s.creation_receipts.values_mut() {r.revoke();}
        s.photo.clear();
        #[cfg(target_os="linux")] s.photo_upload.clear();
        s.slow_mode.clear();
        s.invite.clear();
        s.permissions.clear();
        s.member_choices.clear();
        s.member_invites.clear();
        s.member_bans.clear();
        s.member_admins.clear();
        s.join_requests.clear();
        for task in &s.tasks {
            task.cancel.cancel();
        }
    }
    pub(crate) async fn drain(&self) {
        let tasks = std::mem::take(&mut self.state().tasks);
        for task in tasks {
            let _ = task.handle.await;
        }
    }
    // All chats.get and chat-setting/metadata writes share actual account admission.
    fn admit_account<T>(self:&Arc<Self>,account:&str,admit:impl FnOnce(&mut State)->Result<T>)->Result<(Arc<AccountGuard>,T)> {
        let mut state=self.state();
        if state.closed {return Err(Failure::Unavailable);}
        if state.accounts.contains(account) {let sign_out_keep=state.account_sign_out_reserved();state.invalidate_account_sign_out(Some(account),sign_out_keep.as_deref());let rules_keep=state.folder_rules_reserved.clone();state.invalidate_folder_rules(Some(account),rules_keep.as_deref());let pinned_keep=state.pinned_reserved.clone();state.invalidate_pinned(Some(account),pinned_keep.as_deref());state.invalidate_clear(Some(account));let keep=state.leave_reserved();state.invalidate_leave(Some(account),keep.as_deref());return Err(Failure::Conflict);}
        let value=match admit(&mut state) {Ok(value)=>value,Err(error)=> {
            let sign_out_keep=state.account_sign_out_reserved();state.invalidate_account_sign_out(Some(account),sign_out_keep.as_deref());let rules_keep=state.folder_rules_reserved.clone();state.invalidate_folder_rules(Some(account),rules_keep.as_deref());let pinned_keep=state.pinned_reserved.clone();state.invalidate_pinned(Some(account),pinned_keep.as_deref());state.invalidate_clear(Some(account));let keep=state.leave_reserved();state.invalidate_leave(Some(account),keep.as_deref());
            state.join_reviews.retain(|_,p|p.account()!=account);
            state.creation_choices.retain(|_,p|p.account()!=account);
            state.creation_reviews.retain(|_,p|p.account()!=account);
            return Err(error);
        }};
        let sign_out_keep=state.account_sign_out_reserved();state.invalidate_account_sign_out(Some(account),sign_out_keep.as_deref());let rules_keep=state.folder_rules_reserved.clone();state.invalidate_folder_rules(Some(account),rules_keep.as_deref());let pinned_keep=state.pinned_reserved.clone();state.invalidate_pinned(Some(account),pinned_keep.as_deref());state.invalidate_clear(Some(account));let keep=state.leave_reserved();state.invalidate_leave(Some(account),keep.as_deref());
        state.pinned_reserved=None;
        state.folder_rules_reserved=None;
        #[cfg(target_os="linux")] {state.account_sign_out_reserved=None;}
        #[cfg(target_os="linux")] {state.clear_admission_reserved=None;state.leave_admission_reserved=None;}
        state.join_reviews.retain(|_,p|p.account()!=account);
        state.creation_choices.retain(|_,p|p.account()!=account);
        state.creation_reviews.retain(|_,p|p.account()!=account);
        state.metadata.retain(|_,proof|proof.account()!=account);
        state.photo.retain(|_,proof|proof.account()!=account);
        #[cfg(target_os="linux")] state.photo_upload.retain(|_,proof|proof.account()!=account);
        state.slow_mode.retain(|_,proof|proof.account()!=account);
        state.invite.retain(|_,proof|proof.account()!=account);
        state.permissions.retain(|_,proof|proof.account()!=account);
        state.member_choices.retain(|_,proof|proof.account()!=account);
        state.member_invites.retain(|_,proof|proof.account()!=account);
        state.member_bans.retain(|_,proof|proof.account()!=account);
        state.member_admins.retain(|_,proof|proof.account()!=account);
        state.join_requests.retain(|_,proof|proof.account()!=account);
        self.invite_wake.notify_one();
        state.accounts.insert(account.into());
        Ok((Arc::new(AccountGuard {service:self.clone(),account:account.into()}),value))
    }
    pub(crate) fn invalidate_creation_account(&self,account:&str) {
        let mut state=self.state();
        let sign_out_keep=state.account_sign_out_reserved();state.invalidate_account_sign_out(Some(account),sign_out_keep.as_deref());let rules_keep=state.folder_rules_reserved.clone();state.invalidate_folder_rules(Some(account),rules_keep.as_deref());let pinned_keep=state.pinned_reserved.clone();state.invalidate_pinned(Some(account),pinned_keep.as_deref());state.invalidate_clear(Some(account));let keep=state.leave_reserved();state.invalidate_leave(Some(account),keep.as_deref());
        state.join_reviews.retain(|_,p|p.account()!=account);
        state.creation_choices.retain(|_,p|p.account()!=account);
        state.creation_reviews.retain(|_,p|p.account()!=account);
    }
    pub(crate) fn invalidate_group_account(&self,account:&str) {
        let mut state=self.state();
        let sign_out_keep=state.account_sign_out_reserved();state.invalidate_account_sign_out(Some(account),sign_out_keep.as_deref());let rules_keep=state.folder_rules_reserved.clone();state.invalidate_folder_rules(Some(account),rules_keep.as_deref());let pinned_keep=state.pinned_reserved.clone();state.invalidate_pinned(Some(account),pinned_keep.as_deref());state.invalidate_clear(Some(account));let keep=state.leave_reserved();state.invalidate_leave(Some(account),keep.as_deref());
        state.join_reviews.retain(|_,p|p.account()!=account);
        state.creation_choices.retain(|_,p|p.account()!=account);state.creation_reviews.retain(|_,p|p.account()!=account);
        state.proofs.retain(|_,p|p.target.thread.account_id!=account);
        state.metadata.retain(|_,p|p.account()!=account);state.photo.retain(|_,p|p.account()!=account);
        #[cfg(target_os="linux")] state.photo_upload.retain(|_,p|p.account()!=account);
        state.slow_mode.retain(|_,p|p.account()!=account);state.invite.retain(|_,p|p.account()!=account);state.permissions.retain(|_,p|p.account()!=account);
        state.member_choices.retain(|_,p|p.account()!=account);state.member_invites.retain(|_,p|p.account()!=account);state.member_bans.retain(|_,p|p.account()!=account);state.member_admins.retain(|_,p|p.account()!=account);state.join_requests.retain(|_,p|p.account()!=account);
        self.invite_wake.notify_one();
    }
    fn review(
        &self,
        target: Arc<Target>,
        pinned: Option<bool>,
        marked_unread: Option<bool>,
        archived: Option<bool>,
        settings: Settings,
    ) -> Result<Value> {
        let mut s = self.state();
        if s.closed || target.run.is_cancelled() {
            return Err(Failure::Unavailable);
        }
        s.prune_group_proofs();
        let now = Instant::now();
        s.proofs.retain(|_, p| {
            p.expires > now && !p.target.original.is_revoked() && !p.target.run.is_cancelled() && p.target.thread != target.thread
        });
        let token = if pinned.is_some() || marked_unread.is_some() || archived.is_some() || settings.can_mute || settings.can_auto_delete {
            if s.group_proof_count() >= LIMIT {
                return Err(Failure::Conflict);
            }
            let id = token().map_err(|_| Failure::Internal)?;
            if s.proofs.contains_key(&id) {
                return Err(Failure::Internal);
            }
            s.proofs.insert(
                id.clone(),
                Proof {
                    target: target.clone(),
                    expires: now + TTL,
                    pinned,
                    marked_unread,
                    archived,
                    settings:settings.clone(),
                },
            );
            Some(id)
        } else {
            None
        };
        Ok(
            json!({"thread":target.thread,"sessionId":self.session,"contextToken":token,"pinned":pinned,"markedUnread":marked_unread,"archived":archived,
                "muted":settings.muted,"muteUntil":settings.end.map(|time|time.unix_millis().to_string()),"muteState":settings.state,
                "autoDeleteSeconds":settings.seconds,"canSetMute":settings.can_mute,"canSetAutoDelete":settings.can_auto_delete}),
        )
    }
    fn consume(&self, thread: &Thread, write: &Set) -> Result<Arc<Target>> {
        if write.session != self.session {
            return Err(Failure::Conflict);
        }
        let mut s = self.state();
        let proof = s
            .proofs
            .get(&write.token)
            .filter(|p| &p.target.thread == thread)
            .ok_or(Failure::Conflict)?;
        let known = match &write.change {
            Change::Flag {flag:Flag::Pinned,..} => proof.pinned.is_some(),
            Change::Flag {flag:Flag::MarkedUnread,..} => proof.marked_unread.is_some(),
            Change::Flag {flag:Flag::Archived,..} => proof.archived.is_some(),
            Change::Flag {flag:Flag::Muted,..} => proof.settings.can_mute,
            Change::AutoDelete {..} => proof.settings.can_auto_delete,
        };
        let proof = s.proofs.remove(&write.token).ok_or(Failure::Conflict)?;
        if !known || proof.expires <= Instant::now() {
            return Err(Failure::Conflict);
        }
        Ok(proof.target)
    }
}

impl App {
    async fn chat_settings_target(&self,thread:Thread)->Result<Arc<Target>> {
        let original=self.core.accounts().storage_observation_for(&thread.account_id).await?;
        let owner=original.owner().clone();
        let self_id=self.core.host().account(&owner.plugin_id,&owner.account_id).and_then(|info|info.me).map(|me|me.id);
        if !owner.enabled {return Err(Failure::Unavailable);}
        let run=self.core.host().running_account_token(&owner.plugin_id,&owner.account_id).ok_or(Failure::Unavailable)?;
        let caps=self.core.host().plugin_state(&owner.plugin_id).and_then(|state|state.capabilities().cloned()).ok_or(Failure::Unavailable)?;
        let (row,_)=self.thread(&thread).await?;
        Ok(Arc::new(Target {thread,owner,original,self_id,row,caps,run}))
    }
    pub(crate) async fn chat_flags(&self, thread: Thread, write: Option<Set>) -> Result<Value> {
        self.admit_sign_out_sibling(&thread.account_id);
        if thread.topic_id.is_some() || thread.chat_id.starts_with("local:") {
            return Err(Failure::Invalid);
        }
        if let Some(write)=&write {write.change.end()?;}
        let svc = self.chat_flags.clone();
        let permit = svc
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| Failure::Conflict)?;
        let guard = self.action_lock(&thread).await?;
        let (account_guard,())=svc.admit_account(&thread.account_id,|_|Ok(()))?;
        let target = if let Some(params) = &write {
            svc.consume(&thread, params)?
        } else {
            self.chat_settings_target(thread).await?
        };
        target.live(&self.core)?;
        let t = target.clone();
        self.read(move |db| t.exists(db)).await?;
        let cancel = target.run.child_token();
        let worker_cancel = cancel.clone();
        let core = self.core.clone();
        let service = svc.clone();
        let changes = self.changes.clone();
        let wire_id = Arc::new(OnceLock::new());
        let tracked = wire_id.clone();
        let is_write = write.is_some();
        let (tx, rx) = oneshot::channel();
        {
            let mut state = svc.state();
            if state.closed {
                return Err(Failure::Unavailable);
            }
            state.tasks.retain(|t| !t.handle.is_finished());
            let handle = tokio::spawn(async move {
                let result=match core.accounts().storage_binding_for_observation(&target.original).await {
                    Ok(binding)=> {
                        let actual=Arc::new(Actual {_account:account_guard,_guard:Some(guard),_permit:permit,_binding:binding});
                        operate(&core, &service, &target, write, worker_cancel, tracked,actual).await
                    },
                    Err(error)=>{drop((account_guard,guard,permit));Err(error.into())},
                };
                if is_write && (result.is_ok() || matches!(result, Err(Failure::OutcomeUnknown))) {
                    events::notify(&changes, &target.thread.account_id);
                }
                // A completed request must release its thread/slot before waking
                // a caller which may immediately request a fresh observation.
                let _ = tx.send(result);
                #[cfg(test)]
                if is_write {
                    let hook = service.after_reply.lock().unwrap_or_else(|e| e.into_inner()).take();
                    if let Some(hook) = hook { hook(); }
                }
            });
            state.tasks.push(Task { cancel, handle });
        }
        rx.await.map_err(|_| {
            if is_write && wire_id.get().is_some() {
                Failure::OutcomeUnknown
            } else {
                Failure::Unavailable
            }
        })?
    }
}

async fn operate(
    core: &Arc<Core>,
    svc: &Service,
    target: &Arc<Target>,
    write: Option<Set>,
    cancel: CancellationToken,
    id: Arc<OnceLock<i64>>,
    actual: Arc<Actual>,
) -> Result<Value> {
    target.live(core)?;
    let t = target.clone();
    let lifetime=actual.clone();let current=core.clone();
    core.ingest()
        .with_ingest(move |ing| {let _lifetime=lifetime;t.live(&current)?;t.exists(ing.db())})
        .await??;
    target.live(core)?;
    if cancel.is_cancelled() {
        return Err(Failure::Unavailable);
    }
    if !target.caps.has("chat.get") {
        return Err(Failure::Unsupported);
    }
    if let Some(write) = write {
        let end=write.change.end()?;
        let (method,params)=match write.change {
            Change::Flag {flag,value,..}=> {
                let (cap,pinned,marked_unread,archived,muted)=match flag {
                    Flag::Pinned=>("chat.pin",Some(value),None,None,None),
                    Flag::MarkedUnread=>("chat.mark_unread",None,Some(value),None,None),
                    Flag::Archived=>("chat.archive",None,None,Some(value),None),
                    Flag::Muted=>("chat.mute",None,None,None,Some(value)),
                };
                if !target.caps.has("chat.flags") || !target.caps.has(cap) {return Err(Failure::Unsupported);}
                let params=ChatsSetFlagsParams {account_id:target.thread.account_id.clone(),chat_id:target.thread.chat_id.clone(),pinned,marked_unread,archived,muted,mute_until:end};
                ("chats.set_flags",serde_json::to_value(params).map_err(|_|Failure::Invalid)?)
            },
            Change::AutoDelete {seconds}=> {
                if !target.caps.has("auto_delete") {return Err(Failure::Unsupported);}
                ("chats.set_auto_delete",serde_json::to_value(ChatsSetAutoDeleteParams {account_id:target.thread.account_id.clone(),chat_id:target.thread.chat_id.clone(),seconds}).map_err(|_|Failure::Invalid)?)
            },
        };
        target.live(core)?;
        let raw = core
            .host()
            .call_raw_tracked(
                &target.owner.plugin_id,
                method,
                params,
                Some(cancel.clone()),
                Some(id.clone()),
            )
            .await
            .map_err(|err| {
                if id.get().is_some() {
                    Failure::OutcomeUnknown
                } else {
                    Failure::from(&err)
                }
            })?;
        if raw.as_object().is_none_or(|value|!value.is_empty()) || cancel.is_cancelled() {
            return Err(Failure::OutcomeUnknown);
        }
        let t = target.clone();
        let lifetime=actual.clone();let current=core.clone();
        core.ingest()
            .with_ingest(move |ing| {let _lifetime=lifetime;t.live(&current)?;t.exists(ing.db())})
            .await
            .map_err(|_| Failure::OutcomeUnknown)?
            .map_err(|_| Failure::OutcomeUnknown)?;
        target.live(core).map_err(|_| Failure::OutcomeUnknown)?;
        return Ok(Value::Null);
    }
    let raw = core
        .host()
        .call_raw(
            &target.owner.plugin_id,
            "chats.get",
            json!({"account_id":target.thread.account_id,"chat_id":target.thread.chat_id}),
            Some(cancel.clone()),
        )
        .await
        .map_err(|err| Failure::from(&err))?;
    group_metadata::bounded(&raw,1024*1024)?;
    let mut raw=raw;group_invite_link::strip_namespace(&mut raw);
    let obs = serde_json::from_value::<ChatsGetResult>(raw)
        .map_err(|_| Failure::Internal)?
        .conversation;
    if obs.id != target.thread.chat_id || obs.kind.as_str() != target.row.kind {
        return Err(Failure::Conflict);
    }
    target.live(core)?;
    let (pinned, marked_unread, archived) = (obs.pinned, obs.marked_unread, obs.archived);
    let settings=Settings::observed(&obs,&target.caps,&target.owner.plugin_id);
    let observed=settings.clone();
    let lifetime=actual.clone();let current=core.clone();
    let t = target.clone();
    let applied = core
        .ingest()
        .with_ingest(move |ing| {
            let _lifetime=lifetime;
            t.live(&current)?;
            if cancel.is_cancelled() {
                return Err(Failure::Unavailable);
            }
            ing.apply_observed_chat_settings(&t.owner, &t.row, &ch_core::ingest::ChatFlags {pinned,marked_unread,archived,muted:observed.muted,mute_until:observed.end.map(Some)}, observed.seconds, || {
                !cancel.is_cancelled() && t.live(&current).is_ok()
            })
            .map_err(|_| Failure::Internal)?
            .ok_or(Failure::Conflict)
        })
        .await??;
    core.bus().publish_local("chat-flags", applied);
    target.live(core)?;
    svc.review(target.clone(), pinned, marked_unread, archived,settings)
}

#[cfg(test)]
#[path = "chat_flags_tests.rs"]
mod tests;

#[path="group_metadata.rs"]
pub(crate) mod group_metadata;
pub(crate) use group_metadata::Change as GroupMetadataChange;

#[path="group_photo.rs"]
mod group_photo;
#[cfg(target_os="linux")]
#[path="group_photo_upload.rs"]
pub(crate) mod group_photo_upload;

#[path="group_slow_mode.rs"]
mod group_slow_mode;

#[path="group_invite_link.rs"]
mod group_invite_link;

#[path="group_permissions.rs"]
mod group_permissions;

#[path="group_member_invite.rs"]
mod group_member_invite;
pub(crate) use group_member_invite::Operation as GroupMemberInviteOperation;

#[path="group_member_ban.rs"]
mod group_member_ban;

#[path="group_member_admin.rs"]
mod group_member_admin;
pub(crate) use group_member_admin::AdminRights;

#[path="group_join_requests.rs"]
mod group_join_requests;
pub(crate) use group_join_requests::Operation as GroupJoinRequestOperation;

#[path="group_create.rs"]
pub(crate) mod group_create;

#[path="group_join.rs"]
pub(crate) mod group_join;

#[cfg(target_os="linux")]
#[path="clear_history.rs"]
pub(crate) mod clear_history;

#[cfg(target_os="linux")]
#[path="chat_leave.rs"]
pub(crate) mod chat_leave;

#[path="pinned_order.rs"]
pub(crate) mod pinned_order;

impl State {
    fn clear_count(&self)->usize {
        #[cfg(target_os="linux")] {self.clear_reviews.len()+self.clear_receipts.len()+self.clear_watches.len()}
        #[cfg(not(target_os="linux"))] {0}
    }
    fn clear_token(&self,id:&str)->bool {
        #[cfg(target_os="linux")] {self.clear_reviews.contains_key(id)||self.clear_receipts.contains_key(id)||self.clear_watches.contains_key(id)}
        #[cfg(not(target_os="linux"))] {let _=id;false}
    }
    #[cfg(not(target_os="linux"))] fn invalidate_clear(&mut self,_account:Option<&str>) {}
}
impl Service {
    pub(crate) fn invalidate_clear_account(&self,account:Option<&str>) {
        self.state().invalidate_clear(account);self.invite_wake.notify_one();
    }
}

impl State {
    fn leave_count(&self)->usize {
        #[cfg(target_os="linux")] {self.leave_reviews.len()+self.leave_receipts.len()+self.leave_watches.len()}
        #[cfg(not(target_os="linux"))] {0}
    }
    fn leave_token(&self,id:&str)->bool {
        #[cfg(target_os="linux")] {self.leave_reviews.contains_key(id)||self.leave_receipts.contains_key(id)||self.leave_watches.contains_key(id)}
        #[cfg(not(target_os="linux"))] {let _=id;false}
    }
    fn leave_reserved(&self)->Option<String> {
        #[cfg(target_os="linux")] {self.leave_admission_reserved.clone()}
        #[cfg(not(target_os="linux"))] {None}
    }
    #[cfg(not(target_os="linux"))] fn invalidate_leave(&mut self,_account:Option<&str>,_keep:Option<&str>) {}
}
impl Service {
    pub(crate) fn invalidate_leave_account(&self,account:Option<&str>,keep:Option<&str>,admission:&crate::RequestAdmission,extra:Option<&Thread>) {
        let mut state=self.state();
        #[cfg(target_os="linux")] {
            for thread in state.leave_scopes(account,extra.is_some()) {admission.notify(&self.changes,&thread);}
        }
        if let Some(thread)=extra {admission.notify(&self.changes,thread);}
        #[cfg(target_os="linux")] let keep=state.leave_keep(keep,extra);
        #[cfg(not(target_os="linux"))] let keep=keep.map(str::to_owned);
        state.invalidate_leave(account,keep.as_deref());
        self.invite_wake.notify_one();
    }
}

#[path="folder_rules.rs"]
pub(crate) mod folder_rules;

#[cfg(target_os="linux")]
#[path="account_sign_out.rs"]
pub(crate) mod account_sign_out;
impl State {
    fn account_sign_out_reserved(&self)->Option<String> {
        #[cfg(target_os="linux")] {self.account_sign_out_reserved.clone()}
        #[cfg(not(target_os="linux"))] {None}
    }
    #[cfg(not(target_os="linux"))] fn account_sign_out_count(&self)->usize {0}
    #[cfg(not(target_os="linux"))] fn account_sign_out_token(&self,_id:&str)->bool {false}
    #[cfg(not(target_os="linux"))] fn invalidate_account_sign_out(&mut self,_account:Option<&str>,_keep:Option<&str>) {}
    #[cfg(not(target_os="linux"))] fn prune_account_sign_out(&mut self) {}
    #[cfg(not(target_os="linux"))] fn account_sign_out_cleanup(&mut self)->Vec<(Instant,Vec<CancellationToken>)> {Vec::new()}
}
#[cfg(not(target_os="linux"))]
impl Service {
    pub(crate) fn invalidate_account_sign_out_account(&self,_core:&Core,_account:Option<&str>,_keep:Option<&str>,_admission:&crate::RequestAdmission) {}
}
