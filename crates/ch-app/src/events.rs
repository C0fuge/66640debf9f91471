use ch_core::{
    host::{AccountPhase, StateChange},
    ingest::{Applied, Change},
    outbox::OutboxChange,
    runtime::{AccountChange, CoreChange},
};
use ch_protocol::dto::AuthStep;
use serde::Serialize;
use std::collections::BTreeMap;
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
    RelationshipCategories,
    GhostMode,
    PinnedOrderInvalidated {account_id:String},
    FolderRulesInvalidated {account_id:String},
    AccountSignOutInvalidated {account_id:String},
    ProfileInvalidated {account_id:String,user_id:String},
    ChatInvalidated {account_id:String,chat_id:String},
    Folders {account_id:String},
    Account { account_id: String },
    Topics { account_id:String,chat_id:String },
    HistoryClear {account_id:String,chat_id:String},
    ComposerDraft {account_id:String,chat_id:String,topic_id:Option<String>},
}
pub(crate) type Steps = Arc<Mutex<BTreeMap<String, (String, AuthStep)>>>;

pub(crate) fn notify(tx: &broadcast::Sender<Invalidation>, id: &str) {
    let _ = tx.send(Invalidation::Account {
        account_id: id.into(),
    });
}

fn notify_applied(tx:&broadcast::Sender<Invalidation>,a:&Applied,notify_empty:bool) {
    if a.event=="local.history_clear" {
        let chats:std::collections::BTreeSet<_>=a.changes.iter().filter_map(|change|match change {Change::ConversationUpserted {chat_id,..}=>Some(chat_id.clone()),_=>None}).collect();
        for chat_id in chats {let _=tx.send(Invalidation::HistoryClear {account_id:a.account_id.clone(),chat_id});}
    }
    let mut topics=std::collections::BTreeSet::new();let mut folders=false;let mut account=notify_empty && a.changes.is_empty();
    for change in &a.changes {
        match change {
            Change::FoldersSynced {..}=>{folders=true;},
            Change::TopicsUpserted {chat_id,..}=>{topics.insert(chat_id.clone());},
            Change::TransferProgress(_)=>{if notify_empty {account=true;}},
            Change::DraftChanged {chat_id,topic_id,..}=>{
                let _ = tx.send(Invalidation::ComposerDraft {account_id:a.account_id.clone(), chat_id:chat_id.clone(), topic_id:topic_id.clone()});
            },
            _=>account=true,
        }
    }
    for chat_id in topics {let _=tx.send(Invalidation::Topics {account_id:a.account_id.clone(),chat_id});}
    if folders {let _=tx.send(Invalidation::Folders {account_id:a.account_id.clone()});}
    if account {notify(tx,&a.account_id);}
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
    let mut media_tick=tokio::time::interval(std::time::Duration::from_millis(250));
    media_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _=stop.cancelled()=>break,
            _=media_tick.tick()=>{media.flush_progress();ingress.flush();},
            event=core.recv()=>match event {
                #[cfg(target_os="linux")]
                Ok(CoreChange::DesktopIncoming(_))=>{},
                Ok(CoreChange::StorageUnavailable)=>{
                    ingress.close();media.close();reactions.close();
                    let _=tx.send(Invalidation::StorageUnavailable);
                }
                Ok(CoreChange::Ingested{plugin_id,applied:a})=>{
                    media.applied(&plugin_id,&a);applied(&steps,&plugin_id,&a);
                    notify_applied(&tx,&a,false);
                }
                Ok(CoreChange::Local{service:"history_older_sample",..})=>{
                    // This scroll read returns the saved extension directly.
                    // Reloading the newest window here would discard the older
                    // page as soon as the mounted timeline extends beyond 200.
                },
                Ok(CoreChange::Local{applied,..})=>{
                    if applied.event=="local.history_clear" {for change in &applied.changes {if let Change::ConversationUpserted {chat_id,..}=change {pinned.invalidate_history(&applied.account_id,chat_id);reactions.invalidate_account(&applied.account_id);}}}
                    notify_applied(&tx,&applied,!matches!(applied.event.as_str(),"local.topics_page"|"local.folders_snapshot"));
                },
                Ok(CoreChange::Host(StateChange::Account(a)))=>{
                    ingress.inventory_changed();
                    if matches!(a.phase,AccountPhase::Stopped|AccountPhase::Stopping) {
                        steps.lock().unwrap_or_else(|e|e.into_inner()).remove(&a.account_id);
                    }
                    notify(&tx,&a.account_id);
                }
                Ok(CoreChange::Host(StateChange::Plugin{plugin_id,state}))=>{
                    if !state.is_running() {
                        reactions.invalidate_plugin(&plugin_id);
                        steps.lock().unwrap_or_else(|e|e.into_inner()).retain(|_,(owner,_)|owner!=&plugin_id);
                        let _=tx.send(Invalidation::Reset);
                    } else {let _=tx.send(Invalidation::Inventory);}
                }
                Ok(CoreChange::Account(change))=>{
                    ingress.inventory_changed();
                    let id=match change {
                        AccountChange::Added{account_id,..}|AccountChange::SettingsChanged{account_id}=>account_id,
                        AccountChange::Enabled{account_id,enabled}=>{if !enabled {media.cancel_account(&account_id);reactions.invalidate_account(&account_id);}account_id},
                        AccountChange::Removed{account_id,..}=>{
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
                    steps.lock().unwrap_or_else(|e|e.into_inner()).clear();
                    let _=tx.send(Invalidation::Reset);
                }
                Err(RecvError::Closed)=>break,
            },
            event=outbox.recv()=>match event{
                Ok(OutboxChange::Item(item))=>{if !ingress.progress_only(&item){notify(&tx,&item.account_id);}},
                Ok(OutboxChange::Removed{account_id,client_id,..})=>{ingress.forget_progress(&client_id);notify(&tx,&account_id);},
                Ok(OutboxChange::Ingested(a))=>notify(&tx,&a.account_id),
                Err(RecvError::Lagged(_))=>{ingress.reset_progress();let _=tx.send(Invalidation::Reset);}
                Err(RecvError::Closed)=>break,
            }
        }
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
        notify_applied(&send,&value,false);
        assert!(matches!(receive.try_recv().unwrap(),Invalidation::Topics {account_id,chat_id} if account_id=="owner" && chat_id=="forum"));
        assert!(receive.try_recv().is_err());
        value.changes.push(Change::AccountStatus {state:"connected".into(),detail:None,reconnecting:false,me:None});
        notify_applied(&send,&value,false);
        assert!(matches!(receive.try_recv().unwrap(),Invalidation::Topics {..}));
        assert!(matches!(receive.try_recv().unwrap(),Invalidation::Account {account_id} if account_id=="owner"));
        value.changes.clear();notify_applied(&send,&value,false);assert!(receive.try_recv().is_err());
    }
}

#[cfg(test)]
mod folder_events_tests {
    use super::*;
    #[test]
    fn committed_folder_cache_events_are_narrow_and_lifecycle_is_still_hard() {
        let (send,mut receive)=broadcast::channel(8);
        let mut applied=Applied {account_id:"owner".into(),event:"local.folders_snapshot".into(),changes:vec![Change::FoldersSynced {folder_ids:vec!["folder".into()],removed:0}],..Default::default()};
        notify_applied(&send,&applied,false);
        let event=receive.try_recv().unwrap();assert_eq!(serde_json::to_value(event).unwrap(),serde_json::json!({"kind":"folders","accountId":"owner"}));assert!(receive.try_recv().is_err());
        applied.changes.push(Change::AccountStatus {state:"connected".into(),detail:None,reconnecting:false,me:None});notify_applied(&send,&applied,false);
        assert!(matches!(receive.try_recv().unwrap(),Invalidation::Folders {..}));assert!(matches!(receive.try_recv().unwrap(),Invalidation::Account {account_id} if account_id=="owner"));
        applied.changes.clear();notify_applied(&send,&applied,false);assert!(receive.try_recv().is_err());
    }
}
#[cfg(test)]
mod clear_history_events_tests {
    use super::*;
    #[test]
    fn only_committed_clear_publishes_narrow_discard_and_reload_event() {
        let (send,mut receive)=broadcast::channel(8);
        let mut applied=Applied {account_id:"owner".into(),event:"local.history_clear".into(),changes:vec![Change::MessagesDeleted {chat_id:"42".into(),message_ids:vec!["1".into()],tombstoned:false},Change::ConversationUpserted {chat_id:"42".into(),created:false}],..Default::default()};
        notify_applied(&send,&applied,true);assert_eq!(serde_json::to_value(receive.try_recv().unwrap()).unwrap(),serde_json::json!({"kind":"historyClear","accountId":"owner","chatId":"42"}));assert!(matches!(receive.try_recv().unwrap(),Invalidation::Account {..}));assert!(receive.try_recv().is_err());
        applied.event="local.other".into();notify_applied(&send,&applied,true);assert!(matches!(receive.try_recv().unwrap(),Invalidation::Account {..}));assert!(receive.try_recv().is_err());
    }
}
