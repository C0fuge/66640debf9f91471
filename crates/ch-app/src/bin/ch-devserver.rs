//! Browser development transport. This entry point only opens an isolated demo.
use ch_app::{App, Invalidation, valid_account_sign_out_transport_frame, valid_folder_rules_transport_frame, valid_pinned_order_transport_frame, valid_chat_leave_transport_frame, valid_own_profile_transport_frame, valid_clear_history_transport_frame, valid_group_create_transport_frame, valid_group_join_transport_frame, valid_group_photo_transport_frame};
use ch_app::{
    FileImportOrigin, valid_channel_comment_transport_frame, valid_chat_notification_sound_transport_frame, valid_chat_wallpaper_transport_frame, valid_file_import_transport_frame,
    valid_forward_batch_transport_frame,
    valid_scheduled_text_transport_frame, valid_service_pin_transport_frame, valid_unread_attention_transport_frame,
};
#[path="../development_transport.rs"]
mod development_transport;
use development_transport::{Operations,dispatch_frames_admitted_with_import_origin};
#[cfg(test)] use development_transport::dispatch_frames;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
#[cfg(test)]
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    io::{self, Write},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    task::JoinSet,
    time::timeout,
};
use tokio_tungstenite::{
    accept_hdr_async_with_config,
    tungstenite::{
        Message,
        handshake::server::{ErrorResponse, Request, Response},
        http::{HeaderValue, StatusCode},
        protocol::WebSocketConfig,
    },
};

const ORIGIN: &str = "http://127.0.0.1:5173";
const HOST: &str = "127.0.0.1:43127";
const PROTOCOL: &str = "ch-core-v1";
const MAX_FRAME: usize = 256 * 1024;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn options() -> Result<(PathBuf, PathBuf, bool)> {
    let args = std::env::args_os().skip(1).collect::<Vec<OsString>>();
    match args.as_slice() {
        [first, root, second, file] if first == "--demo" && second == "--token-file" => {
            Ok((root.into(), file.into(), false))
        }
        [first, root, second, file, fixture] if first == "--demo" && second == "--token-file" && fixture == "--file-fixture" => {
            Ok((root.into(), file.into(), true))
        }
        _ => Err(io::Error::other(
            "usage: ch-devserver --demo <rebuild-root> --token-file <new-private-file> [--file-fixture]",
        )
        .into()),
    }
}

// Installed exclusively by the explicit file-fixture launch option. No path comes from a request.
struct SyntheticOpen { dir: tempfile::TempDir }
impl SyntheticOpen {
    fn new() -> io::Result<Self> {
        let dir = tempfile::Builder::new().prefix("ch-demo-file-").tempdir()?;
        std::fs::write(dir.path().join("fixture-report.txt"), b"Synthetic composer fixture.\n")?;
        Ok(Self { dir })
    }
}
impl ch_app::OpenFileDialog for SyntheticOpen {
    fn choose_open(&self, callback: ch_app::SaveDialogCallback) {
        callback(Ok(Some(self.dir.path().join("fixture-report.txt"))));
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let (repo, path, file_fixture) = options()?;
    let mut key = [0u8; 32];
    getrandom::fill(&mut key)
        .map_err(|_| io::Error::other("cannot initialize the development token"))?;
    let token: Arc<str> = key
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        .into();
    let listener = TcpListener::bind(HOST).await?;
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(token.as_bytes())?;
    let mut app = App::demo(&repo).await?;
    if file_fixture {
        app.set_open_file_dialog(Arc::new(SyntheticOpen::new()?));
    }
    let app = Arc::new(app);
    if let Err(error) = tmp.persist_noclobber(&path) {
        app.shutdown().await;
        return Err(error.into());
    }
    eprintln!("Demo ready at ws://{HOST}/core (origin {ORIGIN}).");
    let slots = Arc::new(Semaphore::new(8));
    let operations = Operations::new();
    let mut peers = JoinSet::new();
    let ctrl_c = tokio::signal::ctrl_c();
    tokio::pin!(ctrl_c);
    let result = loop {
        tokio::select! {
            _=&mut ctrl_c=>break Ok(()),
            Some(_)=peers.join_next(),if !peers.is_empty()=>{},
            next=listener.accept()=>{
                let (socket,peer)=match next{Ok(pair)=>pair,Err(e)=>break Err(e)};
                if !peer.ip().is_loopback(){continue;}
                let Ok(permit)=slots.clone().try_acquire_owned() else{continue;};
                let app=app.clone();let token=token.clone();let operations=operations.clone();
                peers.spawn(async move {let _permit=permit;let _=serve(socket,app,token,operations).await;});
            }
        }
    };
    peers.shutdown().await;
    operations.drain().await;
    app.shutdown().await;
    result?;
    Ok(())
}

#[allow(clippy::result_large_err)]
fn headers(req: &Request, mut res: Response) -> std::result::Result<Response, ErrorResponse> {
    let single = |name: &str, value: &str| {
        let mut all = req.headers().get_all(name).iter();
        all.next().is_some_and(|v| v.as_bytes() == value.as_bytes()) && all.next().is_none()
    };
    if req.uri() != "/core"
        || !single("Host", HOST)
        || !single("Origin", ORIGIN)
        || !single("Sec-WebSocket-Protocol", PROTOCOL)
    {
        return Err(Response::builder()
            .status(StatusCode::FORBIDDEN)
            .body(None)
            .expect("valid response"));
    }
    res.headers_mut()
        .insert("sec-websocket-protocol", HeaderValue::from_static(PROTOCOL));
    Ok(res)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Auth {
    token: String,
}

fn verify(s: &str, token: &str) -> bool {
    s.len() == token.len()
        && s.as_bytes()
            .iter()
            .zip(token.as_bytes())
            .fold(0u8, |n, (a, b)| n | (a ^ b))
            == 0
}

async fn serve(
    socket: TcpStream,
    app: Arc<App>,
    token: Arc<str>,
    operations: Operations,
) -> Result<()> {
    let cfg = WebSocketConfig::default()
        .max_frame_size(Some(MAX_FRAME))
        .max_message_size(Some(MAX_FRAME));
    let mut ws = timeout(
        Duration::from_secs(5),
        accept_hdr_async_with_config(socket, headers, Some(cfg)),
    )
    .await??;
    let Some(Ok(Message::Text(msg))) = timeout(Duration::from_secs(5), ws.next()).await? else {
        return Ok(());
    };
    if !serde_json::from_str::<Auth>(&msg).is_ok_and(|auth| verify(&auth.token, &token)) {
        return Ok(());
    }
    let events = app.subscribe_renderer();
    ws.send(Message::text(r#"{"ready":true}"#)).await?;
    let admission=app.clone();
    dispatch_frames_admitted_with_import_origin(ws, events, operations, move|raw,previous|admission.admit_transport_frame_reused(raw,previous),move |request, caller, admission, origin| {
        let app = app.clone();
        async move { app.request_with_admitted_liveness(request,caller,admission.with_import_origin(origin)).await }
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    fn upgrade(host: &str, origin: &str, path: &str) -> Request {
        Request::builder()
            .uri(path)
            .header("host", host)
            .header("origin", origin)
            .header("sec-websocket-protocol", PROTOCOL)
            .body(())
            .unwrap()
    }
    #[test]
    fn upgrade_is_scoped_to_loopback_origin_and_exact_path() {
        let response = || Response::builder().body(()).unwrap();
        assert!(headers(&upgrade(HOST, ORIGIN, "/core"), response()).is_ok());
        assert!(headers(&upgrade("example.invalid", ORIGIN, "/core"), response()).is_err());
        assert!(headers(&upgrade(HOST, "null", "/core"), response()).is_err());
        assert!(headers(&upgrade(HOST, ORIGIN, "/core?token=x"), response()).is_err());
    }

    #[tokio::test]
    async fn accepted_mutation_finishes_after_socket_disconnect() {
        for method in ["enqueueText", "editText", "deleteMessages", "pinMessage", "unpinMessage", "votePoll", "closePoll", "setChatFlag", "setChatAutoDelete", "setMessageReactions", "startMediaDownload", "startMediaSave", "cancelMediaJob", "startFileSelection", "cancelFileSelection", "enqueueFile", "setGroupMemberAdmin", "answerGroupJoinRequest", "removeGroupPhoto"] {
            disconnected_mutation(method).await;
        }
    }

    async fn disconnected_mutation(method: &'static str) {
        use std::sync::atomic::{AtomicU8, Ordering};
        use tokio::sync::Notify;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let operations = Operations::new();
        let stage = Arc::new(AtomicU8::new(0));
        let started = Arc::new(Notify::new());
        let resume = Arc::new(Notify::new());
        let (events, rx) = tokio::sync::broadcast::channel(1);
        let peer = tokio::spawn({
            let operations = operations.clone();
            let stage = stage.clone();
            let started = started.clone();
            let resume = resume.clone();
            async move {
                let (socket, _) = listener.accept().await.unwrap();
                let ws = tokio_tungstenite::accept_async(socket).await.unwrap();
                dispatch_frames(ws, rx, operations, move |request,_caller| {
                    assert_eq!(request["method"], method);
                    let (stage, started, resume) = (stage.clone(), started.clone(), resume.clone());
                    async move {
                        stage.store(1, Ordering::SeqCst);
                        started.notify_one();
                        resume.notified().await;
                        stage.store(2, Ordering::SeqCst);
                        Value::Null
                    }
                })
                .await
                .unwrap();
            }
        });
        let (mut client, _) = tokio_tungstenite::connect_async(format!("ws://{addr}"))
            .await
            .unwrap();
        client
            .send(Message::text(json!({"id":"a","request":{"method":method,"params":{}}}).to_string()))
            .await
            .unwrap();
        timeout(Duration::from_secs(2), started.notified())
            .await
            .unwrap();
        client.close(None).await.unwrap();
        timeout(Duration::from_secs(2), peer)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stage.load(Ordering::SeqCst), 1);
        assert!(operations.0.available_permits() < Operations::LIMIT as usize);
        resume.notify_one();
        timeout(Duration::from_secs(2), operations.drain())
            .await
            .unwrap();
        assert_eq!(stage.load(Ordering::SeqCst), 2);
        drop(events);
    }

    #[tokio::test]
    async fn failed_action_worker_is_unknown_but_read_failure_is_not() {
        async fn fail(_: Value,_:tokio_util::sync::CancellationToken) -> Value {
            panic!("synthetic worker failure")
        }
        for method in ["enqueueText", "editText", "deleteMessages", "pinMessage", "unpinMessage", "votePoll", "closePoll", "setChatFlag", "setChatAutoDelete", "setMessageReactions", "startMediaDownload", "startMediaSave", "cancelMediaJob", "startFileSelection", "cancelFileSelection", "enqueueFile", "listMediaJobs", "listFileStages", "refreshChatFlags", "refreshMessageReactions", "listMessageReactors", "refreshPoll", "inventory", "setGroupMemberAdmin", "answerGroupJoinRequest", "readGroupMemberAdmin", "readGroupJoinRequests", "checkGroupJoinRequest", "readGroupPhoto", "removeGroupPhoto"] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let (events, rx) = tokio::sync::broadcast::channel(1);
            let peer = tokio::spawn(async move {
                let (socket, _) = listener.accept().await.unwrap();
                let ws = tokio_tungstenite::accept_async(socket).await.unwrap();
                dispatch_frames(ws, rx, Operations::new(), fail).await.unwrap();
            });
            let (mut client, _) = tokio_tungstenite::connect_async(format!("ws://{addr}")).await.unwrap();
            client.send(Message::text(json!({"id":"a","request":{"method":method,"params":{}}}).to_string())).await.unwrap();
            let frame = timeout(Duration::from_secs(2), client.next()).await.unwrap().unwrap().unwrap();
            let reply: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
            assert_eq!(reply["reply"]["error"]["code"], "internal");
            assert_eq!(reply["reply"]["error"]["outcomeUnknown"] == true, !matches!(method, "inventory" | "refreshPoll" | "listMediaJobs" | "listFileStages" | "refreshChatFlags" | "refreshMessageReactions" | "listMessageReactors" | "readGroupMemberAdmin" | "readGroupJoinRequests" | "checkGroupJoinRequest" | "readGroupPhoto"));
            if matches!(method, "setGroupMemberAdmin" | "answerGroupJoinRequest" | "removeGroupPhoto" | "uploadGroupPhoto") { assert_eq!(reply["reply"]["error"]["retrySafe"], false); }
            client.close(None).await.unwrap();
            timeout(Duration::from_secs(2), peer).await.unwrap().unwrap();
            drop(events);
        }
    }

    #[tokio::test]
    async fn saturated_socket_rejects_upload_without_polling_or_consuming_its_proof() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let operations = Operations::new();
        let held = operations
            .0
            .clone()
            .try_acquire_many_owned(Operations::LIMIT)
            .unwrap();
        assert_eq!(operations.0.available_permits(), 0);
        let constructed = Arc::new(AtomicUsize::new(0));
        let polled = Arc::new(AtomicUsize::new(0));
        let proof_consumed = Arc::new(AtomicBool::new(false));
        let (events, rx) = tokio::sync::broadcast::channel(1);
        let peer = tokio::spawn({
            let operations = operations.clone();
            let constructed = constructed.clone();
            let polled = polled.clone();
            let proof_consumed = proof_consumed.clone();
            async move {
                let (socket, _) = listener.accept().await.unwrap();
                let ws = tokio_tungstenite::accept_async(socket).await.unwrap();
                dispatch_frames(ws, rx, operations, move |request,_caller| {
                    // Construction precedes admission; App/Core work starts only on poll.
                    constructed.fetch_add(1, Ordering::SeqCst);
                    let polled = polled.clone();
                    let proof_consumed = proof_consumed.clone();
                    async move {
                        polled.fetch_add(1, Ordering::SeqCst);
                        if request["method"] == "uploadGroupPhoto" {
                            // Sentinel for the Core proof consumption inside dispatched work.
                            proof_consumed.store(true, Ordering::SeqCst);
                        }
                        panic!("a capacity-rejected operation must never be polled")
                    }
                })
                .await
                .unwrap();
            }
        });
        let (mut client, _) = tokio_tungstenite::connect_async(format!("ws://{addr}"))
            .await
            .unwrap();
        let upload = json!({"id":"upload","request":{"method":"uploadGroupPhoto","params":{
            "thread":{"accountId":"synthetic","chatId":"group","topicId":null},
            "selection":"11111111111111111111111111111111",
            "context":"22222222222222222222222222222222"
        }}});
        assert!(ch_app::valid_group_photo_transport_frame(&upload.to_string()));
        for (frame, retry_safe) in [
            (upload, Some(false)),
            (
                json!({"id":"read","request":{"method":"inventory","params":{}}}),
                None,
            ),
        ] {
            let mut error = json!({"code":"unavailable","message":"The service is busy."});
            if let Some(value) = retry_safe {
                error["retrySafe"] = json!(value);
            }
            client.send(Message::text(frame.to_string())).await.unwrap();
            let response = timeout(Duration::from_secs(2), client.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            let reply: Value = serde_json::from_str(response.to_text().unwrap()).unwrap();
            assert_eq!(reply, json!({"id":frame["id"],"reply":{"ok":false,"error":error}}));
        }
        client.close(None).await.unwrap();
        timeout(Duration::from_secs(2), peer)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(constructed.load(Ordering::SeqCst), 2);
        assert_eq!(polled.load(Ordering::SeqCst), 0);
        assert!(!proof_consumed.load(Ordering::SeqCst));
        assert_eq!(operations.0.available_permits(), 0);
        drop(held);
        assert_eq!(operations.0.available_permits(), Operations::LIMIT as usize);
        drop(events);
    }

    #[tokio::test]
    async fn photo_transport_preserves_every_explicit_null_and_literal_null_acknowledgement() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (events, rx) = tokio::sync::broadcast::channel(1);
        let thread = json!({"accountId":"fixture","chatId":"group","topicId":null});
        let view = json!({"thread":thread,"context":null,"title":null,"kind":null,
            "state":"unavailable","canRemove":false});
        let peer = tokio::spawn({
            let view = view.clone();
            async move {
                let (socket, _) = listener.accept().await.unwrap();
                let ws = tokio_tungstenite::accept_async(socket).await.unwrap();
                dispatch_frames(ws, rx, Operations::new(), move |request,_caller| {
                    let value = match request["method"].as_str().unwrap() {
                        "readGroupPhoto" => view.clone(),
                        "removeGroupPhoto" => Value::Null,
                        _ => panic!("unexpected fixture method"),
                    };
                    async move {json!({"ok":true,"value":value})}
                }).await.unwrap();
            }
        });
        let (mut client, _) = tokio_tungstenite::connect_async(format!("ws://{addr}")).await.unwrap();
        for (id, method, params, expected) in [
            ("read", "readGroupPhoto", json!({"thread":thread}), view),
            ("remove", "removeGroupPhoto", json!({"thread":thread,"context":"fixture-context"}), Value::Null),
        ] {
            client.send(Message::text(json!({"id":id,"request":{"method":method,"params":params}}).to_string())).await.unwrap();
            let frame = timeout(Duration::from_secs(2),client.next()).await.unwrap().unwrap().unwrap();
            let reply:Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
            assert_eq!(reply,json!({"id":id,"reply":{"ok":true,"value":expected}}));
        }
        client.close(None).await.unwrap();
        timeout(Duration::from_secs(2),peer).await.unwrap().unwrap();
        drop(events);
    }
    #[tokio::test]
    async fn exact_seven_photo_upload_methods_preserve_required_nulls_and_literal_null_on_socket() {
        let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address=listener.local_addr().unwrap();
        let (_events_tx,events)=tokio::sync::broadcast::channel(16);
        let server=tokio::spawn(async move {
            let (socket,_)=listener.accept().await.unwrap();
            let ws=tokio_tungstenite::accept_async(socket).await.unwrap();
            dispatch_frames(ws,events,Operations::new(),|request,_caller| async move {
                let thread=request["params"]["thread"].clone();
                assert_eq!(thread["topicId"],Value::Null);
                assert!(request["params"].get("path").is_none());
                let result=match request["method"].as_str().unwrap() {
                    "uploadGroupPhoto"|"getGroupPhotoSelection"=>Value::Null,
                    "readGroupPhotoSelection"=>json!({"selection":"11111111111111111111111111111111","offset":0,"total":8,"bytesBase64":"iVBORw0KGgo=","eof":true}),
                    "previewGroupPhotoUpload"=>json!({"thread":thread,"selection":"11111111111111111111111111111111","context":"22222222222222222222222222222222","title":"Synthetic group","kind":"supergroup","current":"absent","operation":"set","name":"Synthetic.png","size":8,"width":160,"height":160}),
                    _=>json!({"selection":"11111111111111111111111111111111","thread":thread,"state":"choosing","name":null,"size":null,"width":null,"height":null,"error":null}),
                };
                json!({"ok":true,"value":result})
            }).await.unwrap();
        });
        let (mut socket,_)=tokio_tungstenite::connect_async(format!("ws://{address}")).await.unwrap();
        let thread=json!({"accountId":"synthetic","chatId":"group","topicId":null});
        for (i,method) in ["startGroupPhotoSelection","getGroupPhotoSelection","cancelGroupPhotoSelection","discardGroupPhotoSelection","readGroupPhotoSelection","previewGroupPhotoUpload","uploadGroupPhoto"].into_iter().enumerate() {
            let mut params=json!({"thread":thread});
            if matches!(method,"startGroupPhotoSelection"|"getGroupPhotoSelection") {params["requestKey"]=json!("synthetic");}else {params["selection"]=json!("11111111111111111111111111111111");}
            if method=="readGroupPhotoSelection" {params["offset"]=json!(0);params["length"]=json!(8);}
            if method=="uploadGroupPhoto" {params["context"]=json!("22222222222222222222222222222222");}
            let frame=json!({"id":format!("photo-{i}"),"request":{"method":method,"params":params}});
            socket.send(Message::text(frame.to_string())).await.unwrap();
            let reply:Value=serde_json::from_str(socket.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();assert_eq!(reply["id"],format!("photo-{i}"));assert_eq!(reply["reply"]["ok"],true);
            if method=="uploadGroupPhoto"||method=="getGroupPhotoSelection" {assert_eq!(reply["reply"]["value"],Value::Null);}else if method=="readGroupPhotoSelection" {assert_eq!(reply["reply"]["value"]["bytesBase64"],"iVBORw0KGgo=");}else if method=="previewGroupPhotoUpload" {assert_eq!(reply["reply"]["value"]["operation"],"set");}else {for k in ["name","size","width","height","error"] {assert!(reply["reply"]["value"].as_object().unwrap().contains_key(k));assert_eq!(reply["reply"]["value"][k],Value::Null);}}
        }
        socket.close(None).await.unwrap();server.await.unwrap();
    }

    #[tokio::test]
    async fn creation_four_closed_frames_and_required_nulls_cross_socket() {
        let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();let address=listener.local_addr().unwrap();
        let (_events,rx)=tokio::sync::broadcast::channel(16);
        let server=tokio::spawn(async move {
            let (socket,_)=listener.accept().await.unwrap();let ws=tokio_tungstenite::accept_async(socket).await.unwrap();
            dispatch_frames(ws,rx,Operations::new(),|request,_caller| async move {
                let thread=json!({"accountId":"owner","chatId":"-42","topicId":null});
                let value=match request["method"].as_str().unwrap() {
                    "readGroupCreateChoices"=>json!({"accountId":"owner","choiceContext":null,"items":[{"userId":"2","label":"Synthetic Person","username":null}]}),
                    "reviewGroupCreate"=>json!({"accountId":"owner","context":null,"title":"Synthetic","userId":"2","userLabel":null,"kind":null,"autoDeleteSeconds":null,"canCreate":false}),
                    "createGroup"=>json!({"thread":thread,"openContext":"opaque-original-row"}),
                    "openCreatedGroup"=>json!({"thread":thread}),_=>unreachable!(),
                };json!({"ok":true,"value":value})
            }).await.unwrap();
        });
        let (mut client,_)=tokio_tungstenite::connect_async(format!("ws://{address}")).await.unwrap();
        for (method,params) in [
            ("readGroupCreateChoices",json!({"accountId":"owner"})),
            ("reviewGroupCreate",json!({"accountId":"owner","choiceContext":"a","userId":"2","title":"Synthetic"})),
            ("createGroup",json!({"accountId":"owner","context":"b"})),
            ("openCreatedGroup",json!({"accountId":"owner","openContext":"c"})),
        ] {
            client.send(Message::text(json!({"id":method,"request":{"method":method,"params":params}}).to_string())).await.unwrap();
            let frame=timeout(Duration::from_secs(2),client.next()).await.unwrap().unwrap().unwrap();let reply:Value=serde_json::from_str(frame.to_text().unwrap()).unwrap();assert_eq!(reply["reply"]["ok"],true);
            let value=&reply["reply"]["value"];
            if method=="readGroupCreateChoices" {assert!(value.as_object().unwrap().contains_key("choiceContext"));assert_eq!(value["choiceContext"],Value::Null);assert_eq!(value["items"][0]["username"],Value::Null);}
            if method=="reviewGroupCreate" {for key in ["context","userLabel","kind","autoDeleteSeconds"] {assert!(value.as_object().unwrap().contains_key(key));assert_eq!(value[key],Value::Null);}}
            if matches!(method,"createGroup"|"openCreatedGroup") {assert!(value["thread"].as_object().unwrap().contains_key("topicId"));assert_eq!(value["thread"]["topicId"],Value::Null);}
        }
        client.close(None).await.unwrap();server.await.unwrap();
    }

    #[tokio::test]
    async fn duplicate_creation_original_json_is_rejected_before_generic_value_or_dispatch() {
        use std::sync::atomic::{AtomicUsize,Ordering};
        for raw in [
            r#"{"id":"a","request":{"method":"createGroup","params":{"accountId":"owner","accountId":"foreign","context":"x"}}}"#,
            r#"{"id":"a","request":{"method":"createGroup","method":"inventory","params":{"accountId":"owner","context":"x"}}}"#,
            r#"{"id":"a","request":{"method":"createGroup","params":{"accountId":"owner","context":"x","extra":null}}}"#,
            r#"{"id":"a","request":{"method":"createGroup","params":{"accountId":"owner","context":"x"}},"request":{"method":"inventory","params":{}}}"#,
        ] {
            let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();let address=listener.local_addr().unwrap();let (_events,rx)=tokio::sync::broadcast::channel(1);let calls=Arc::new(AtomicUsize::new(0));let count=calls.clone();
            let server=tokio::spawn(async move {let (socket,_)=listener.accept().await.unwrap();let ws=tokio_tungstenite::accept_async(socket).await.unwrap();dispatch_frames(ws,rx,Operations::new(),move|_,_caller| {count.fetch_add(1,Ordering::SeqCst);async {Value::Null}}).await});
            let (mut client,_)=tokio_tungstenite::connect_async(format!("ws://{address}")).await.unwrap();client.send(Message::text(raw)).await.unwrap();
            assert!(timeout(Duration::from_secs(2),server).await.unwrap().unwrap().is_err());assert_eq!(calls.load(Ordering::SeqCst),0);
        }
    }

    #[tokio::test]
    async fn creation_worker_loss_is_exact_unknown_and_busy_is_nonretryable_before_poll() {
        for busy in [false,true] {
            let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();let address=listener.local_addr().unwrap();let (_events,rx)=tokio::sync::broadcast::channel(1);let operations=Operations::new();
            let held=if busy {Some(operations.0.clone().try_acquire_many_owned(Operations::LIMIT).unwrap())}else{None};
            let server=tokio::spawn(async move {let (socket,_)=listener.accept().await.unwrap();let ws=tokio_tungstenite::accept_async(socket).await.unwrap();dispatch_frames(ws,rx,operations,|_,_caller|async {panic!("synthetic failure")}).await.unwrap();});
            let (mut client,_)=tokio_tungstenite::connect_async(format!("ws://{address}")).await.unwrap();client.send(Message::text(json!({"id":"a","request":{"method":"createGroup","params":{"accountId":"owner","context":"x"}}}).to_string())).await.unwrap();
            let frame=timeout(Duration::from_secs(2),client.next()).await.unwrap().unwrap().unwrap();let reply:Value=serde_json::from_str(frame.to_text().unwrap()).unwrap();
            let error=if busy {json!({"code":"unavailable","message":"The service is busy.","retrySafe":false})}else{json!({"code":"unavailable","message":"A group may have been created. This action is not retried.","outcomeUnknown":true,"retrySafe":false})};
            assert_eq!(reply,json!({"id":"a","reply":{"ok":false,"error":error}}));client.close(None).await.unwrap();server.await.unwrap();drop(held);
        }
    }

}
