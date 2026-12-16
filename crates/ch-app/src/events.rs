use ch_core::{
    host::{AccountInfo, AccountPhase, HostHandle, PluginState, StateChange},
    ingest::{Applied, Change},
    outbox::OutboxChange,
    runtime::{AccountChange, CoreChange},
};
use ch_protocol::{
    common::is_valid_id,
    dto::{AuthStep, PresenceAction},
    events::AccountState,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast::{self, error::RecvError};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Invalidation {
    AppLockChanged,
    StorageUnavailable,
    Reset,
    Inventory,
    Preferences,
    #[cfg(target_os = "linux")]
    CacheStorage,
    RelationshipCategories,
    LocalFolders,
    LocalActivityChanged { account_id: String, user_id: String },
    GhostMode,
    PinnedOrderInvalidated {account_id:String},
    FolderRulesInvalidated {account_id:String},
    AccountSignOutInvalidated {account_id:String},
    AccountSignOutStarted { account_id: String },
    ProfileInvalidated {account_id:String,user_id:String},
    ChatInvalidated {account_id:String,chat_id:String},
    ChatNotificationModeChanged {account_id:String,chat_id:String},
    ChatWallpaperChanged {account_id:String,chat_id:String},
    Folders {account_id:String},
    Account { account_id: String },
    Topics { account_id:String,chat_id:String },
    HistoryClear {account_id:String,chat_id:String},
    ComposerDraft {account_id:String,chat_id:String,topic_id:Option<String>},
    ChatActivity {
        account_id: String,
        chat_id: String,
        topic_id: Option<String>,
        user_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        actor_name: Option<String>,
        #[serde(skip)]
        original_actor: Option<ch_core::ingest::ChatActivityActor>,
        action: PresenceAction,
        expires_at: Option<String>,
    },
    #[cfg(target_os = "linux")]
    IncomingReadTarget {
        thread: crate::NotificationThread,
        message_id: String,
        row_key: String,
        read_scope_revision: String,
        #[serde(skip)]
        original: Arc<ch_core::runtime::IncomingReadTarget>,
    },
    AccountActivityReset { account_id: String },
    AccountVoiceCaptureReset { account_id: String },
}
impl Invalidation {
    pub(crate) fn fresh_incoming(&self, reset_through: Option<std::time::Instant>) -> bool {
        #[cfg(target_os = "linux")]
        if let Self::IncomingReadTarget { original, .. } = self {
            return original.is_current() && reset_through.is_none_or(|reset| original.accepted_at() > reset);
        }
        let _ = reset_through;
        true
    }

    /// Recheck the original connected epoch at the renderer transport.
    #[doc(hidden)]
    pub fn redact_stale_activity_actor(&mut self) {
        if let Self::ChatActivity { actor_name, original_actor: Some(actor), expires_at, .. } = self
            && (!actor.is_current() || expires_at.as_deref().and_then(|expiry| expiry.parse::<i64>().ok())
                .is_none_or(|expiry| expiry <= ch_db::now_millis()))
        {
            *actor_name = None;
        }
    }
}

pub(crate) type Steps = Arc<Mutex<BTreeMap<String, (String, AuthStep)>>>;

pub(crate) fn notify(tx: &broadcast::Sender<Invalidation>, id: &str) {
    let _ = tx.send(Invalidation::Account {
        account_id: id.into(),
    });
}

const ACTIVITY_TTL_MS: i64 = 6_000;

#[derive(Default)]
struct ActivityWindow {
    visible_until: i64,
    reject_expiry_through: i64,
}

fn reset_activity(tx: &broadcast::Sender<Invalidation>, active: &mut BTreeMap<String, ActivityWindow>, account_id: &str, now: i64) {
    let window = active.entry(account_id.into()).or_default();
    // Both bundled connectors stamp the source receive time plus the TTL.
    // A prior frame can still be queued when its account status reaches App.
    window.reject_expiry_through = now + ACTIVITY_TTL_MS;
    if std::mem::take(&mut window.visible_until) > now {
        let _ = tx.send(Invalidation::AccountActivityReset { account_id: account_id.into() });
    }
}

#[derive(Default)]
struct RecordingAccounts {
    plugins: BTreeSet<String>,
    connected: BTreeMap<String, String>,
}

impl RecordingAccounts {
    fn snapshot(host: &HostHandle) -> Self {
        let mut recording = Self::default();
        for plugin in host.plugins() {
            if !Self::supported(&plugin.state) {
                continue;
            }
            recording.plugins.insert(plugin.info.id);
            for account in plugin.accounts.into_iter().filter(Self::live) {
                recording.connected.insert(account.account_id, account.plugin_id);
            }
        }
        recording
    }

    fn supported(state: &PluginState) -> bool {
        state.capabilities().is_some_and(|caps| {
            ["send.voice", "send.video_note"].into_iter().any(|name| {
                matches!(caps.get(name), Some(ch_protocol::Flag::Bool(true)))
            })
        })
    }

    fn live(account: &AccountInfo) -> bool {
        account.phase == AccountPhase::Running && account.state == AccountState::Connected && !account.reconnecting
    }

    fn observe(&mut self, tx: &broadcast::Sender<Invalidation>, account: &AccountInfo) {
        if Self::live(account) && self.plugins.contains(&account.plugin_id) {
            self.connected.insert(account.account_id.clone(), account.plugin_id.clone());
        } else {
            self.remove(tx, &account.account_id);
        }
    }

    fn remove(&mut self, tx: &broadcast::Sender<Invalidation>, account_id: &str) {
        if self.connected.remove(account_id).is_some() {
            Self::notify(tx, account_id);
        }
    }

    fn notify(tx: &broadcast::Sender<Invalidation>, account_id: &str) {
        let _ = tx.send(Invalidation::AccountVoiceCaptureReset { account_id: account_id.into() });
    }

    fn plugin(&mut self, tx: &broadcast::Sender<Invalidation>, plugin_id: String, state: &PluginState) {
        if Self::supported(state) {
            self.plugins.insert(plugin_id);
            return;
        }
        self.plugins.remove(&plugin_id);
        self.connected.retain(|account_id, plugin| {
            if plugin.as_str() != plugin_id {
                return true;
            }
            if state.is_running() {
                Self::notify(tx, account_id);
            }
            false
        });
    }
}

fn notify_applied(tx:&broadcast::Sender<Invalidation>,a:&Applied,notify_empty:bool,reject_expiry_through:i64) -> i64 {
    notify_applied_in(tx, a, notify_empty, reject_expiry_through, None)
}

fn notify_applied_in(
    tx: &broadcast::Sender<Invalidation>, a: &Applied, notify_empty: bool, reject_expiry_through: i64,
    db: Option<&ch_db::Db>,
) -> i64 {
    if a.event=="local.history_clear" {
        let chats:std::collections::BTreeSet<_>=a.changes.iter().filter_map(|change|match change {Change::ConversationUpserted {chat_id,..}=>Some(chat_id.clone()),_=>None}).collect();
        for chat_id in chats {let _=tx.send(Invalidation::HistoryClear {account_id:a.account_id.clone(),chat_id});}
    }
    let mut topics=std::collections::BTreeSet::new();let mut folders=false;let mut account=notify_empty && a.changes.is_empty();
    let mut last_activity_expiry = 0;
    for change in &a.changes {
        match change {
            Change::FoldersSynced {..}=>{folders=true;},
            Change::TopicsUpserted {chat_id,..}=>{topics.insert(chat_id.clone());},
            Change::TransferProgress(_)=>{if notify_empty {account=true;}},
            Change::LocalActivity {user_id}=>{
                let _ = tx.send(Invalidation::LocalActivityChanged {account_id:a.account_id.clone(),user_id:user_id.clone()});
            }
            Change::DraftChanged {chat_id,topic_id,..}=>{
                let _ = tx.send(Invalidation::ComposerDraft {account_id:a.account_id.clone(), chat_id:chat_id.clone(), topic_id:topic_id.clone()});
            },
            Change::Presence {user_id,chat_id,topic_id,online,action,expires_at,actor} => {
                account |= online.is_some();
                if let (Some(chat_id), Some(action), Some(expires_at)) = (chat_id,action,expires_at) {
                    let now = ch_db::now_millis();
                    let deadline = expires_at.unix_millis();
                    if deadline > now.max(reject_expiry_through) && action.is_known()
                        && [Some(a.account_id.as_str()),Some(chat_id),topic_id.as_deref(),Some(user_id)]
                            .into_iter().flatten().all(|id| is_valid_id(id) && !id.starts_with("local:"))
                    {
                        let deadline = (action != &PresenceAction::Cancel).then_some(deadline.min(now + ACTIVITY_TTL_MS));
                        last_activity_expiry = last_activity_expiry.max(deadline.unwrap_or_default());
                        let original_actor = deadline.and(actor.as_ref());
                        let actor_name = db.zip(original_actor).and_then(|(db, actor)| actor.current_name_in(db));
                        let _ = tx.send(Invalidation::ChatActivity {
                            account_id: a.account_id.clone(),
                            chat_id: chat_id.clone(),
                            topic_id: topic_id.clone(),
                            user_id: user_id.clone(),
                            actor_name: actor_name.map(str::to_owned),
                            original_actor: original_actor.cloned(),
                            action: action.clone(),
                            expires_at: deadline.map(|value| value.to_string()),
                        });
                    }
                }
            },
            _=>account=true,
        }
    }
    for chat_id in topics {let _=tx.send(Invalidation::Topics {account_id:a.account_id.clone(),chat_id});}
    if folders {let _=tx.send(Invalidation::Folders {account_id:a.account_id.clone()});}
    if account {notify(tx,&a.account_id);}
    last_activity_expiry
}

async fn notify_ingested(
    runtime: &ch_core::runtime::Core, tx: &broadcast::Sender<Invalidation>, applied: &Arc<Applied>,
    reject_expiry_through: i64,
) -> i64 {
    if applied.changes.iter().any(|change| matches!(
        change, Change::Presence { actor: Some(actor), .. } if actor.is_current()
    )) {
        let scoped = applied.clone();
        let scoped_tx = tx.clone();
        // Keep the committed scope check and initial publication on the same worker.
        // Renderer transports independently check the live epoch after their queues.
        if let Ok(deadline) = runtime.ingest().with_ingest(move |ingest| {
            notify_applied_in(&scoped_tx, &scoped, false, reject_expiry_through, Some(ingest.db()))
        }).await {
            return deadline;
        }
    }
    notify_applied(tx, applied, false, reject_expiry_through)
}

fn applied(steps: &Steps, plugin: &str, a: &Applied) {
    let mut cache = steps.lock().unwrap_or_else(|e| e.into_inner());
    for change in &a.changes {
        match change {
            Change::AuthStep(s) if s.kind.as_str() != "done" => {
                cache.insert(a.account_id.clone(), (plugin.into(), s.clone()));
            }
            Change::AuthStep(s) => {
                if cache.get(&a.account_id).is_some_and(|(_, current)| current.flow == s.flow) {
                    cache.remove(&a.account_id);
                }
            }
            Change::AccountStatus { state, .. }
                if matches!(
                    state.as_str(),
                    "connected" | "disconnected" | "unavailable" | "error"
                ) =>
            {
                cache.remove(&a.account_id);
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)] // The two event streams fan out to independent scoped app services.
pub(crate) async fn pump(
    runtime: Arc<ch_core::runtime::Core>,
    mut core: broadcast::Receiver<CoreChange>,
    mut outbox: broadcast::Receiver<OutboxChange>,
    steps: Steps,
    media: Arc<crate::media::MediaJobs>,
    reactions: Arc<crate::reactions::Service>,
    ingress: Arc<crate::ingress::Service>,
    pinned: Arc<crate::pinned::Service>,
    tx: broadcast::Sender<Invalidation>,
    stop: CancellationToken,
) {
    let host = runtime.host();
    let mut media_tick=tokio::time::interval(std::time::Duration::from_millis(250));
    media_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut activity = BTreeMap::<String, ActivityWindow>::new();
    let mut recording = RecordingAccounts::snapshot(host);
    let mut reset_expiry_through = 0;
    #[cfg(target_os = "linux")]
    let mut reset_live_through = None;
    loop {
        tokio::select! {
            _=stop.cancelled()=>break,
            _=media_tick.tick()=>{
                media.flush_progress();ingress.flush();
                let now=ch_db::now_millis();
                activity.retain(|_,window|window.visible_until.max(window.reject_expiry_through)>now);
            },
            event=core.recv()=>match event {
                #[cfg(target_os="linux")]
                Ok(CoreChange::DesktopIncoming(source))=>{
                    if !runtime.storage_failed() && !stop.is_cancelled() {
                        for target in source.media_targets().iter().filter(|target| {
                            reset_live_through.is_none_or(|reset| target.accepted_at() > reset)
                        }) {
                            media.offer_automatic(target.clone());
                        }
                    }
                    if source.read_targets().is_empty() || runtime.storage_failed() { continue; }
                    let targets = source.read_targets().iter().filter(|target| {
                        target.is_current() && reset_live_through.is_none_or(|reset| target.accepted_at() > reset)
                    }).cloned().collect::<Vec<_>>();
                    if targets.is_empty() { continue; }
                    let current = runtime.ingest().with_ingest(move |ingest| {
                        let Ok(snapshot) = ingest.db().conn().unchecked_transaction() else { return Vec::new(); };
                        targets.into_iter().filter(|target| target.current_in(&snapshot)).collect::<Vec<_>>()
                    }).await.unwrap_or_default();
                    for original in current {
                        if !original.is_current() || runtime.storage_failed() || stop.is_cancelled() { continue; }
                        let thread = original.thread();
                        let _ = tx.send(Invalidation::IncomingReadTarget {
                            thread: crate::NotificationThread { account_id:thread.account_id.clone(),
                                chat_id:thread.chat_id.clone(), topic_id:thread.topic_id.clone() },
                            message_id: original.message_id().into(), row_key: original.row_key().to_string(),
                            read_scope_revision: original.scope_revision().into(), original: Arc::new(original),
                        });
                    }
                },
                Ok(CoreChange::StorageUnavailable)=>{
                    ingress.close();media.close();reactions.close();
                    activity.clear();
                    recording = RecordingAccounts::default();
                    reset_expiry_through = ch_db::now_millis() + ACTIVITY_TTL_MS;
                    #[cfg(target_os = "linux")]
                    { reset_live_through = Some(std::time::Instant::now()); }
                    let _=tx.send(Invalidation::StorageUnavailable);
                }
                Ok(CoreChange::Ingested{plugin_id,applied:a})=>{
                    media.applied(&plugin_id,&a);applied(&steps,&plugin_id,&a);
                    let reject_expiry_through = activity.get(&a.account_id).map_or(reset_expiry_through, |window| {
                        window.reject_expiry_through.max(reset_expiry_through)
                    });
                    let deadline = notify_ingested(&runtime, &tx, &a, reject_expiry_through).await;
                    if deadline > 0 {
                        let window = activity.entry(a.account_id.clone()).or_default();
                        window.visible_until = window.visible_until.max(deadline);
                    }
                }
                Ok(CoreChange::Local{service:"history_older_sample",..})=>{
                    // This scroll read returns the saved extension directly.
                    // Reloading the newest window here would discard the older
                    // page as soon as the mounted timeline extends beyond 200.
                },
                Ok(CoreChange::Local{applied,..})=>{
                    if applied.event=="local.history_clear" {for change in &applied.changes {if let Change::ConversationUpserted {chat_id,..}=change {pinned.invalidate_history(&applied.account_id,chat_id);reactions.invalidate_account(&applied.account_id);}}}
                    notify_applied(&tx,&applied,!matches!(applied.event.as_str(),"local.topics_page"|"local.folders_snapshot"),i64::MAX);
                },
                Ok(CoreChange::Host(StateChange::Account(a)))=>{
                    ingress.inventory_changed();
                    if matches!(a.phase,AccountPhase::Stopped|AccountPhase::Stopping) {
                        steps.lock().unwrap_or_else(|e|e.into_inner()).remove(&a.account_id);
                    }
                    if !RecordingAccounts::live(&a) {
                        reset_activity(&tx, &mut activity, &a.account_id, ch_db::now_millis());
                    }
                    recording.observe(&tx, &a);
                    notify(&tx,&a.account_id);
                }
                Ok(CoreChange::Host(StateChange::Plugin{plugin_id,state}))=>{
                    recording.plugin(&tx, plugin_id.clone(), &state);
                    if !state.is_running() {
                        activity.clear();
                        reset_expiry_through = ch_db::now_millis() + ACTIVITY_TTL_MS;
                        #[cfg(target_os = "linux")]
                        { reset_live_through = Some(std::time::Instant::now()); }
                        reactions.invalidate_plugin(&plugin_id);
                        steps.lock().unwrap_or_else(|e|e.into_inner()).retain(|_,(owner,_)|owner!=&plugin_id);
                        let _=tx.send(Invalidation::Reset);
                    } else {let _=tx.send(Invalidation::Inventory);}
                }
                Ok(CoreChange::Account(change))=>{
                    ingress.inventory_changed();
                    let id=match change {
                        AccountChange::Added{account_id,..}=>account_id,
                        AccountChange::SettingsChanged{account_id}=>{
                            reset_activity(&tx, &mut activity, &account_id, ch_db::now_millis());
                            if recording.connected.contains_key(&account_id) {
                                RecordingAccounts::notify(&tx, &account_id);
                            }
                            account_id
                        },
                        AccountChange::Enabled{account_id,enabled}=>{
                            if !enabled {
                                reset_activity(&tx, &mut activity, &account_id, ch_db::now_millis());
                                recording.remove(&tx, &account_id);
                                media.cancel_account(&account_id);reactions.invalidate_account(&account_id);
                            }
                            account_id
                        },
                        AccountChange::Removed{account_id,..}=>{
                            reset_activity(&tx, &mut activity, &account_id, ch_db::now_millis());
                            recording.remove(&tx, &account_id);
                            pinned.sticker_account_removed(&account_id);
                            media.cancel_account(&account_id);
                            reactions.invalidate_account(&account_id);
                            steps.lock().unwrap_or_else(|e|e.into_inner()).remove(&account_id);
                            account_id
                        }
                    };
                    notify(&tx,&id);
                }
                Ok(CoreChange::Host(StateChange::PluginsRescanned))=>{let _=tx.send(Invalidation::Inventory);}
                Ok(_) | Err(RecvError::Lagged(_))=>{
                    ingress.inventory_changed();
                    ingress.reset_progress();
                    reactions.invalidate_all();
                    activity.clear();
                    recording = RecordingAccounts::snapshot(host);
                    reset_expiry_through = ch_db::now_millis() + ACTIVITY_TTL_MS;
                    #[cfg(target_os = "linux")]
                    { reset_live_through = Some(std::time::Instant::now()); }
                    steps.lock().unwrap_or_else(|e|e.into_inner()).clear();
                    let _=tx.send(Invalidation::Reset);
                }
                Err(RecvError::Closed)=>break,
            },
            event=outbox.recv()=>match event{
                Ok(OutboxChange::Item(item))=>{if !ingress.progress_only(&item){notify(&tx,&item.account_id);}},
                Ok(OutboxChange::Removed{account_id,client_id,..})=>{ingress.forget_progress(&client_id);notify(&tx,&account_id);},
                Ok(OutboxChange::Ingested(a))=>notify(&tx,&a.account_id),
                Err(RecvError::Lagged(_))=>{
                    ingress.reset_progress();
                    activity.clear();
                    reset_expiry_through = ch_db::now_millis() + ACTIVITY_TTL_MS;
                    #[cfg(target_os = "linux")]
                    { reset_live_through = Some(std::time::Instant::now()); }
                    let _=tx.send(Invalidation::Reset);
                }
                Err(RecvError::Closed)=>break,
            }
        }
    }
}

#[cfg(test)]
mod activity_tests {
    use super::*;
    use ch_protocol::Timestamp;

    #[test]
    fn account_lifecycle_stops_only_a_previously_available_recording() {
        let (send, mut receive) = broadcast::channel(8);
        let mut recording = RecordingAccounts::default();
        recording.plugins.insert("recorder".into());
        let mut account = AccountInfo {
            plugin_id: "recorder".into(), account_id: "owner".into(), wanted: true,
            phase: AccountPhase::Starting, state: AccountState::Connected,
            detail: None, reconnecting: false, me: None,
        };
        recording.observe(&send, &account);
        let mut unrelated = account.clone();
        unrelated.account_id = "other".into();
        unrelated.plugin_id = "plain".into();
        unrelated.phase = AccountPhase::Running;
        recording.observe(&send, &unrelated);
        unrelated.reconnecting = true;
        recording.observe(&send, &unrelated);
        assert!(receive.try_recv().is_err());

        account.phase = AccountPhase::Running;
        recording.observe(&send, &account);
        assert!(receive.try_recv().is_err());
        account.reconnecting = true;
        recording.observe(&send, &account);
        recording.observe(&send, &account);
        assert_eq!(
            serde_json::to_value(receive.try_recv().unwrap()).unwrap(),
            serde_json::json!({"kind":"accountVoiceCaptureReset","accountId":"owner"})
        );
        assert!(receive.try_recv().is_err());
    }

    #[test]
    fn incoming_composing_changes_are_temporary_and_scoped() {
        let (send, mut receive) = broadcast::channel(8);
        let start = ch_db::now_millis();
        let observation = |chat: Option<&str>, action: PresenceAction, deadline: Option<i64>| Change::Presence {
            user_id: "peer".into(),
            chat_id: chat.map(str::to_owned),
            topic_id: Some("topic-1".into()),
            online: None,
            action: Some(action),
            expires_at: deadline.and_then(Timestamp::from_unix_millis),
            actor: None,
        };
        let far = Some(start + 60_000);
        let applied = Applied {
            account_id: "owner".into(),
            event: "presence".into(),
            changes: vec![
                observation(None, PresenceAction::Typing, far),
                observation(Some("local:chat"), PresenceAction::Typing, far),
                observation(Some("room"), PresenceAction::Typing, None),
                observation(Some("room"), PresenceAction::Typing, Some(start - 1)),
                observation(Some("room"), PresenceAction::from("unknown"), far),
                observation(Some("room"), PresenceAction::RecordingVoice, far),
                observation(Some("room"), PresenceAction::Cancel, far),
            ],
            ..Default::default()
        };
        let expiry = notify_applied(&send, &applied, false,0);
        let event = serde_json::to_value(receive.try_recv().unwrap()).unwrap();
        let expires_at = event["expiresAt"].as_str().unwrap().parse::<i64>().unwrap();
        assert_eq!(expiry, expires_at);
        assert!((start + 6000..=ch_db::now_millis() + 6000).contains(&expires_at));
        assert_eq!(event, serde_json::json!({
            "kind":"chatActivity", "accountId":"owner", "chatId":"room", "topicId":"topic-1",
            "userId":"peer", "action":"recording_voice", "expiresAt":expires_at.to_string(),
        }));
        assert_eq!(serde_json::to_value(receive.try_recv().unwrap()).unwrap(), serde_json::json!({
            "kind":"chatActivity", "accountId":"owner", "chatId":"room", "topicId":"topic-1",
            "userId":"peer", "action":"cancel", "expiresAt":null,
        }));
        assert!(receive.try_recv().is_err());

        let reset_deadline = start + 60_000;
        let visible = |visible_until| ActivityWindow { visible_until, ..Default::default() };
        let mut active = BTreeMap::from([
            ("owner".into(), visible(reset_deadline)),
            ("older".into(), visible(start - 1)),
            ("other".into(), visible(reset_deadline)),
        ]);
        reset_activity(&send, &mut active, "older", start);
        reset_activity(&send, &mut active, "owner", start);
        reset_activity(&send, &mut active, "owner", start);
        assert_eq!(serde_json::to_value(receive.try_recv().unwrap()).unwrap(), serde_json::json!({
            "kind":"accountActivityReset", "accountId":"owner",
        }));
        assert_eq!(active["other"].visible_until, reset_deadline);
        assert_eq!(active["owner"].visible_until, 0);
        assert_eq!(active["owner"].reject_expiry_through, start + ACTIVITY_TTL_MS);
        assert!(receive.try_recv().is_err());

        // A genuine observation was queued before a disconnect. JSON-RPC status
        // reached App first, so neither the delayed typed action nor its cancel can return.
        let still_fresh_before_reset = Some(start + ACTIVITY_TTL_MS - 1);
        let late = Applied {
            changes: vec![
                observation(Some("room"), PresenceAction::Typing, still_fresh_before_reset),
                observation(Some("room"), PresenceAction::Cancel, still_fresh_before_reset),
            ],
            ..applied
        };
        assert_eq!(notify_applied(&send, &late, false, active["owner"].reject_expiry_through), 0);
        assert!(receive.try_recv().is_err());
        assert!(notify_applied(&send, &late, false, active["other"].reject_expiry_through) > 0);
        assert!(matches!(receive.try_recv(), Ok(Invalidation::ChatActivity { .. })));
    }
}

#[cfg(test)]
mod topic_events_tests {
    use super::*;
    #[test]
    fn topic_cache_changes_do_not_replace_true_account_lifecycle_invalidations() {
        let (send,mut receive)=broadcast::channel(8);
        let mut value=Applied {account_id:"owner".into(),event:"local.topics_page".into(),changes:vec![Change::TopicsUpserted {
            chat_id:"forum".into(),created:vec!["topic".into()],updated:vec![],gone:vec![]}],..Default::default()};
        notify_applied(&send,&value,false,0);
        assert!(matches!(receive.try_recv().unwrap(),Invalidation::Topics {account_id,chat_id} if account_id=="owner" && chat_id=="forum"));
        assert!(receive.try_recv().is_err());
        value.changes.push(Change::AccountStatus {state:"connected".into(),detail:None,reconnecting:false,me:None});
        notify_applied(&send,&value,false,0);
        assert!(matches!(receive.try_recv().unwrap(),Invalidation::Topics {..}));
        assert!(matches!(receive.try_recv().unwrap(),Invalidation::Account {account_id} if account_id=="owner"));
        value.changes.clear();notify_applied(&send,&value,false,0);assert!(receive.try_recv().is_err());
    }
}

#[cfg(test)]
mod folder_events_tests {
    use super::*;
    #[test]
    fn committed_folder_cache_events_are_narrow_and_lifecycle_is_still_hard() {
        let (send,mut receive)=broadcast::channel(8);
        let mut applied=Applied {account_id:"owner".into(),event:"local.folders_snapshot".into(),changes:vec![Change::FoldersSynced {folder_ids:vec!["folder".into()],removed:0}],..Default::default()};
        notify_applied(&send,&applied,false,0);
        let event=receive.try_recv().unwrap();assert_eq!(serde_json::to_value(event).unwrap(),serde_json::json!({"kind":"folders","accountId":"owner"}));assert!(receive.try_recv().is_err());
        applied.changes.push(Change::AccountStatus {state:"connected".into(),detail:None,reconnecting:false,me:None});notify_applied(&send,&applied,false,0);
        assert!(matches!(receive.try_recv().unwrap(),Invalidation::Folders {..}));assert!(matches!(receive.try_recv().unwrap(),Invalidation::Account {account_id} if account_id=="owner"));
        applied.changes.clear();notify_applied(&send,&applied,false,0);assert!(receive.try_recv().is_err());
    }
}
#[cfg(test)]
mod clear_history_events_tests {
    use super::*;
    #[test]
    fn only_committed_clear_publishes_narrow_discard_and_reload_event() {
        let (send,mut receive)=broadcast::channel(8);
        let mut applied=Applied {account_id:"owner".into(),event:"local.history_clear".into(),changes:vec![Change::MessagesDeleted {chat_id:"42".into(),message_ids:vec!["1".into()],tombstoned:false},Change::ConversationUpserted {chat_id:"42".into(),created:false}],..Default::default()};
        notify_applied(&send,&applied,true,0);assert_eq!(serde_json::to_value(receive.try_recv().unwrap()).unwrap(),serde_json::json!({"kind":"historyClear","accountId":"owner","chatId":"42"}));assert!(matches!(receive.try_recv().unwrap(),Invalidation::Account {..}));assert!(receive.try_recv().is_err());
        applied.event="local.other".into();notify_applied(&send,&applied,true,0);assert!(matches!(receive.try_recv().unwrap(),Invalidation::Account {..}));assert!(receive.try_recv().is_err());
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "incoming_read_events_tests.rs"]
mod incoming_read_tests;

#[cfg(all(test, target_os = "linux"))]
#[path = "activity_actor_tests.rs"]
mod activity_actor_tests;
