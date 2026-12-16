//! Same production socket dispatch source used by the dev binary and isolated
//! App regression tests. Cancellation vetoes creation/join adoption, never actual work.
use super::{valid_file_import_transport_frame, valid_account_sign_out_transport_frame, valid_folder_rules_transport_frame, valid_pinned_order_transport_frame, valid_chat_leave_transport_frame, valid_own_profile_transport_frame, Invalidation, valid_clear_history_transport_frame, valid_group_create_transport_frame, valid_group_join_transport_frame, valid_group_photo_transport_frame};
use super::{
    FileImportOrigin, valid_channel_comment_transport_frame, valid_chat_notification_sound_transport_frame, valid_chat_wallpaper_transport_frame, valid_forward_batch_transport_frame,
    valid_scheduled_text_transport_frame, valid_service_pin_transport_frame, valid_unread_attention_transport_frame,
};
use futures_util::{SinkExt, StreamExt, stream::FuturesUnordered};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{future::Future, io, sync::Arc, time::Duration};
use tokio::{
    net::TcpStream,
    sync::{Semaphore, broadcast::error::RecvError},
    time::timeout,
};
use tokio_tungstenite::{WebSocketStream, tungstenite::Message};
use tokio_util::sync::CancellationToken;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    id: String,
    request: Value,
}

// The server owns accepted operations across peer disconnects. A permit stays with
// each task through completion, including unwinding. Core service calls retain their
// bounded host/SQLite timeouts. Draining after peer shutdown cannot admit new work.
#[derive(Clone)]
pub(crate) struct Operations(pub(crate) Arc<Semaphore>);
impl Operations {
    pub(crate) const LIMIT: u32 = 64;

    pub(crate) fn new() -> Self {
        Self(Arc::new(Semaphore::new(Self::LIMIT as usize)))
    }

    pub(crate) fn start(
        &self,
        request: impl Future<Output = Value> + Send + 'static,
    ) -> Option<tokio::task::JoinHandle<Value>> {
        let permit = self.0.clone().try_acquire_owned().ok()?;
        Some(tokio::spawn(async move {
            let _permit = permit;
            request.await
        }))
    }
    pub(crate) async fn drain(&self) {
        let _all = self
            .0
            .acquire_many(Self::LIMIT)
            .await
            .expect("operation semaphore stays open");
    }
}

pub(crate) async fn dispatch_frames_admitted_with_import_origin<A: Clone, F: Future<Output = Value> + Send + 'static>(
    mut ws: WebSocketStream<TcpStream>,
    mut events: tokio::sync::broadcast::Receiver<Invalidation>,
    operations: Operations,
    admit:impl Fn(&str,Option<&A>)->A,
    dispatch: impl Fn(Value, CancellationToken, A, Option<FileImportOrigin>) -> F,
) -> Result<()> {
    // Every return, ? error, malformed frame, send failure and dropped dispatcher
    // loses adoption authority. This never aborts an Operations/Host/DB task.
    struct Connection {
        caller: CancellationToken,
        import: FileImportOrigin,
    }
    impl Drop for Connection {
        fn drop(&mut self) {
            self.import.close();
            self.caller.cancel();
        }
    }
    let mut pending = FuturesUnordered::new();
    let mut active = std::collections::BTreeSet::new();
    // Declared last so cancellation precedes dropping detached reply waiters.
    let connection = Connection {
        caller: CancellationToken::new(),
        import: FileImportOrigin::default(),
    };
    loop {
        let frame = tokio::select! {
            Some((id,reply))=pending.next(),if !pending.is_empty()=>{
                active.remove(&id);
                json!({"id":id,"reply":reply})
            }
            next=ws.next()=>{
                match next {
                    Some(Ok(Message::Text(data)))=>{
                        if !valid_file_import_transport_frame(&data) {
                            return Err(io::Error::other("Invalid file import request").into());
                        }
                        if !valid_forward_batch_transport_frame(&data) {
                            return Err(io::Error::other("Invalid batch forward request").into());
                        }
                        if !valid_scheduled_text_transport_frame(&data) {
                            return Err(io::Error::other("Invalid scheduled send request").into());
                        }
                        if !valid_unread_attention_transport_frame(&data) {
                            return Err(io::Error::other("Invalid unread attention request").into());
                        }
                        if !valid_channel_comment_transport_frame(&data) {
                            return Err(io::Error::other("Invalid channel comment request").into());
                        }
                        if !valid_service_pin_transport_frame(&data) {
                            return Err(io::Error::other("Invalid service pin request").into());
                        }
                        let admission=admit(&data,None);
                        if !valid_account_sign_out_transport_frame(&data) {return Err(io::Error::other("Invalid account sign-out request").into());}
                        if !valid_folder_rules_transport_frame(&data) {return Err(io::Error::other("Invalid folder rules request").into());}
                        if !valid_pinned_order_transport_frame(&data) {return Err(io::Error::other("Invalid pinned order request").into());}
                        if !valid_chat_leave_transport_frame(&data) {return Err(io::Error::other("Invalid chat leave request").into());}
                        if !valid_clear_history_transport_frame(&data) {return Err(io::Error::other("Invalid history clear request").into());}
                        if !valid_group_create_transport_frame(&data) {return Err(io::Error::other("Invalid group creation request").into());}
                        if !valid_group_join_transport_frame(&data) {return Err(io::Error::other("Invalid group join request").into());}
                        if !valid_own_profile_transport_frame(&data) {return Err(io::Error::other("Invalid own profile request").into());}
                        let frame:Envelope=serde_json::from_str(&data)?;
                        if !frame.request.is_object() {admit("",Some(&admission));return Err(io::Error::other("Invalid request object").into());}
                        if matches!(frame.request["method"].as_str(),Some("startGroupPhotoSelection"|"getGroupPhotoSelection"|"cancelGroupPhotoSelection"|"discardGroupPhotoSelection"|"readGroupPhotoSelection"|"previewGroupPhotoUpload"|"uploadGroupPhoto")) && !valid_group_photo_transport_frame(&data) {return Err(io::Error::other("Invalid group photo request").into());}
                        let sound_mutation = matches!(frame.request["method"].as_str(), Some("chooseChatNotificationSound" | "resetChatNotificationSound"));
                        if (sound_mutation || frame.request["method"] == "getChatNotificationSound")
                            && !valid_chat_notification_sound_transport_frame(&data)
                        {
                            return Err(io::Error::other("Invalid chat notification sound request").into());
                        }
                        let wallpaper_mutation = matches!(frame.request["method"].as_str(), Some("setChatWallpaper" | "chooseChatWallpaper"));
                        let wallpaper = wallpaper_mutation || frame.request["method"] == "getChatWallpaper";
                        if wallpaper && !valid_chat_wallpaper_transport_frame(&data) {
                            return Err(io::Error::other("Invalid chat wallpaper request").into());
                        }
                        if frame.id.is_empty() || frame.id.len()>128 || active.len()>=16 || !active.insert(frame.id.clone()){admit("",Some(&admission));break;}
                        let destination_mutation = matches!(frame.request["method"].as_str(),
                            Some("chooseDownloadFolder" | "clearDownloadFolder" | "setAskDownloadPath"));
                        let mutation = sound_mutation || wallpaper_mutation || destination_mutation || matches!(frame.request["method"].as_str(), Some("sendChannelComment" | "markUnreadAttentionRead" | "forwardMessage" | "forwardMessageToChats" | "setGhostMode" | "setAccountPrivacy" | "setAccountTwoFactor" | "signOutAccount" | "setChatFolderRules" | "reorderPinnedChats" | "leaveChat" | "updateOwnProfile" | "enqueueText" | "editText" | "deleteMessages" | "pinMessage" | "unpinMessage" | "votePoll" | "closePoll" | "setChatFlag" | "setChatAutoDelete" | "setMessageReactions" | "startMediaDownload" | "startMediaSave" | "cancelMediaJob" | "startFileSelection" | "startGroupPhotoSelection" | "cancelGroupPhotoSelection" | "discardGroupPhotoSelection" | "cancelFileSelection" | "enqueueFile" | "sendStagedAlbum" | "enqueueVoice" | "enqueueVideoNote" | "setGroupMemberAdmin" | "answerGroupJoinRequest" | "removeGroupPhoto" | "uploadGroupPhoto" | "createGroup" | "joinGroupByLink"));
                        let nonretryable = sound_mutation || wallpaper_mutation || destination_mutation || matches!(frame.request["method"].as_str(), Some("sendChannelComment" | "markUnreadAttentionRead" | "forwardMessage" | "forwardMessageToChats" | "sendStagedAlbum" | "enqueueVoice" | "enqueueVideoNote" | "setAccountPrivacy" | "setAccountTwoFactor" | "signOutAccount" | "setChatFolderRules" | "reorderPinnedChats" | "leaveChat" | "updateOwnProfile" | "setGroupMemberAdmin" | "answerGroupJoinRequest" | "removeGroupPhoto" | "uploadGroupPhoto" | "createGroup" | "joinGroupByLink"))
                            || matches!(frame.request["method"].as_str(), Some("enqueueText" | "enqueueFile"))
                                && frame.request["params"].get("scheduleAt").is_some();
                        let joining=frame.request["method"]=="joinGroupByLink";
                        let creation=frame.request["method"]=="createGroup";
                        let import = (sound_mutation || wallpaper || destination_mutation || matches!(frame.request["method"].as_str(),
                            Some("beginFileImport"|"appendFileImport"|"finishFileImport"|"cancelFileImport")))
                            .then(|| connection.import.clone());
                        let account_family=matches!(frame.request["method"].as_str(),Some("sendChannelComment"|"forwardMessageToChats"|"setAccountTwoFactor"|"reviewAccountSignOut"|"signOutAccount"|"reviewFolderRules"|"setChatFolderRules"|"reviewPinnedOrder"|"reorderPinnedChats"|"reviewChatLeave"|"leaveChat"|"readOwnProfileEdit"|"reviewOwnProfileUpdate"|"updateOwnProfile"|"openProfilePhoto"|"reviewClearHistory"|"clearHistory"|"clearHistoryStatus"|"readGroupCreateChoices"|"reviewGroupCreate"|"createGroup"|"openCreatedGroup"|"reviewGroupJoin"|"joinGroupByLink"|"openJoinedGroup"));
                        let caller=if sound_mutation || wallpaper || destination_mutation || account_family || frame.request["method"]=="openChatThumbnail" {connection.caller.child_token()}else{CancellationToken::new()};
                        // Destructive requests retain a raw-string seam; the generic
                        // Value App entry explicitly refuses these operations.
                        let request=if matches!(frame.request["method"].as_str(),Some("reviewAccountSignOut"|"discardAccountSignOut"|"signOutAccount"|"accountSignOutStatus"|"reviewFolderRules"|"discardFolderRules"|"setChatFolderRules"|"folderRulesStatus"|"reviewPinnedOrder"|"discardPinnedOrder"|"reorderPinnedChats"|"pinnedOrderStatus"|"reviewChatLeave"|"discardChatLeave"|"leaveChat"|"chatLeaveStatus"|"readOwnProfileEdit"|"reviewOwnProfileUpdate"|"updateOwnProfile"|"ownProfileUpdateStatus"|"discardOwnProfileUpdate"|"reviewClearHistory"|"clearHistory"|"clearHistoryStatus")) {Value::String(serde_json::to_string(&frame.request)?)}else{frame.request};
                        let rejected=admission.clone();
                        if let Some(task)=operations.start(dispatch(request,caller,admission,import)){
                            pending.push(async move {
                                let reply=task.await.unwrap_or_else(|_| {
                                    if joining {return json!({"ok":false,"error":{"code":"unavailable","message":"Joining may have occurred or a request may have been sent. This action is not retried.","outcomeUnknown":true,"retrySafe":false}});}
                                    if creation {return json!({"ok":false,"error":{"code":"unavailable","message":"A group may have been created. This action is not retried.","outcomeUnknown":true,"retrySafe":false}});}
                                    let mut reply = json!({"ok":false,"error":{"code":"internal","message":"The operation could not be completed."}});
                                    if mutation { reply["error"]["outcomeUnknown"] = json!(true); }
                                    if nonretryable { reply["error"]["retrySafe"] = json!(false); }
                                    reply
                                });
                                (frame.id,reply)
                            });
                            continue;
                        }
                        active.remove(&frame.id);
                        admit("",Some(&rejected));
                        let mut reply = json!({"ok":false,"error":{"code":"unavailable","message":"The service is busy."}});
                        if nonretryable { reply["error"]["retrySafe"] = json!(false); }
                        json!({"id":frame.id,"reply":reply})
                    }
                    Some(Ok(Message::Ping(data)))=>{ws.send(Message::Pong(data)).await?;continue;}
                    Some(Ok(Message::Pong(_)))=>continue,
                    _=>break,
                }
            }
            event=events.recv()=>{
                let mut change=match event{Ok(e)=>e,Err(RecvError::Lagged(_))=>Invalidation::Reset,Err(RecvError::Closed)=>break};
                change.redact_stale_activity_actor();
                json!({"change":change})
            }
        };
        timeout(
            Duration::from_secs(5),
            ws.send(Message::text(frame.to_string())),
        )
        .await??;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) async fn dispatch_frames_admitted<A: Clone, F: Future<Output = Value> + Send + 'static>(
    ws:WebSocketStream<TcpStream>,events:tokio::sync::broadcast::Receiver<Invalidation>,operations:Operations,
    admit:impl Fn(&str,Option<&A>)->A,dispatch:impl Fn(Value,CancellationToken,A)->F,
)->Result<()> {
    dispatch_frames_admitted_with_import_origin(ws,events,operations,admit,move |value,caller,admission,_origin|
        dispatch(value,caller,admission)).await
}

#[cfg(test)]
pub(crate) async fn dispatch_frames<F:Future<Output=Value>+Send+'static>(
    ws:WebSocketStream<TcpStream>,events:tokio::sync::broadcast::Receiver<Invalidation>,operations:Operations,
    dispatch:impl Fn(Value,CancellationToken)->F,
)->Result<()> {dispatch_frames_admitted(ws,events,operations,|_,_|{},move |value,caller,()|dispatch(value,caller)).await}
