use super::*;
use crate::App;
use ch_core::{
    host::MemorySecretStore,
    runtime::{CoreChange, CoreConfig, NewAccount},
};
use ch_db::MessageRow;
use std::path::Path;

struct Fixture {
    app: Arc<App>,
    thread: Thread,
}

impl Fixture {
    async fn new(mode: &str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let mut config = CoreConfig::new(root, Arc::new(MemorySecretStore::new()));
        config.host.env.insert(
            "CH_FORWARD_TRACE".into(),
            root.join("forward.jsonl").to_string_lossy().into_owned(),
        );
        for key in [
            "HOME",
            "XDG_DATA_HOME",
            "XDG_CONFIG_HOME",
            "XDG_STATE_HOME",
            "XDG_CACHE_HOME",
            "XDG_RUNTIME_DIR",
        ] {
            let path = root.join(key);
            std::fs::create_dir_all(&path).unwrap();
            config
                .host
                .env
                .insert(key.into(), path.to_string_lossy().into_owned());
        }
        let plugins = root.join("plugins/max");
        std::fs::create_dir_all(&plugins).unwrap();
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/batch_forward_plugin.py");
        std::fs::write(
            plugins.join("plugin.json"),
            json!({
                "id": "max", "name": "Fixture", "version": "0.0.1", "api_version": "1.0.0",
                "entry": ["python3", "-B", "-s", script, mode],
                "brand_color": "#123456", "multi_account": true, "auth_methods": ["none"],
            })
            .to_string(),
        )
        .unwrap();

        let app = Arc::new(App::open(config, Some(temp)).await.unwrap());
        let mut changes = app.core.subscribe();
        app.core
            .accounts()
            .add(NewAccount::new("max").id("owner"))
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                if let CoreChange::Ingested { applied, .. } = changes.recv().await.unwrap()
                    && applied.account_id == "owner"
                    && applied.event == "status"
                {
                    break;
                }
            }
        })
        .await
        .expect("original fixture's committed account status");
        wait_for(|| {
            app.core
                .host()
                .connected_account_token("max", "owner")
                .is_some()
        })
        .await;
        app.read(|db| {
            for chat in ["source", "a", "b", "c", "d"] {
                let conversation_id = ch_db::insert_conversation(
                    db.conn(),
                    &ConversationRow {
                        account_id: "owner".into(),
                        chat_id: chat.into(),
                        kind: "group".into(),
                        title: Some(chat.into()),
                        ..Default::default()
                    },
                )?;
                if chat == "source" {
                    ch_db::insert_message(
                        db.conn(),
                        &MessageRow {
                            conversation_id,
                            message_id: "10".into(),
                            direction: "in".into(),
                            sent_at: 10,
                            text: Some("synthetic original".into()),
                            ..Default::default()
                        },
                    )?;
                }
            }
            Ok(())
        })
        .await
        .unwrap();
        Self {
            app,
            thread: Thread {
                account_id: "owner".into(),
                chat_id: "source".into(),
                topic_id: None,
            },
        }
    }

    async fn review(&self, query: &str) -> Value {
        let page = self.app.request(json!({
            "method": "history", "params": {"thread": &self.thread, "window": {"kind": "latest"}, "limit": 20},
        })).await;
        assert_eq!(page["ok"], true, "{page}");
        let page = &page["value"];
        let row = page["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["message"]["messageId"] == "10")
            .unwrap();
        let response = self.app.request(json!({
            "method": "reviewMessageForward",
            "params": {"thread": &self.thread, "query": query, "selection": {
                "messageId": "10", "rowKey": row["message"]["rowKey"], "ownerContext": page["ownerContext"],
            }},
        })).await;
        assert_eq!(response["ok"], true, "{response}");
        let review = response["value"].clone();
        assert_eq!(review.as_object().unwrap().len(), 5);
        assert!(review["context"].is_string(), "{review}");
        review["context"].clone()
    }

    fn trace(&self) -> Vec<Value> {
        std::fs::read_to_string(self.app.core.data_dir().join("forward.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    async fn release(&self) -> std::result::Result<(), HostError> {
        use ch_protocol::methods::{MessagesFetchRecentParams, MessagesFetchRecentResult};
        let result: MessagesFetchRecentResult = self
            .app
            .core
            .host()
            .call(
                "max",
                "messages.fetch_recent",
                &MessagesFetchRecentParams {
                    account_id: self.thread.account_id.clone(),
                    chat_id: "fixture-release".into(),
                    limit: 1,
                    ..Default::default()
                },
            )
            .await?;
        assert!(result.messages.is_empty());
        Ok(())
    }

    async fn rename(&self, chat: &'static str) {
        self.app
            .read(move |db| {
                let mut row = ch_db::get_conversation(db.conn(), "owner", chat)?.unwrap();
                row.title = Some("replacement title".into());
                ch_db::update_conversation(db.conn(), &row)?;
                Ok(())
            })
            .await
            .unwrap();
    }

    async fn has_sent(&self, chat: &'static str, id: &'static str) -> bool {
        self.app
            .read(move |db| {
                let conversation = ch_db::get_conversation(db.conn(), "owner", chat)?.unwrap();
                Ok(ch_db::get_message(db.conn(), conversation.id, id)?.is_some())
            })
            .await
            .unwrap()
    }
}

async fn wait_for(mut condition: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(8), async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("original forward fixture checkpoint");
}

fn send(thread: &Thread, context: &Value, destinations: &[&str]) -> Value {
    json!({"method":"forwardMessageToChats","params":{
        "thread":thread,"context":context,"targetChatIds":destinations,
    }})
}

fn verified_trace(f: &Fixture, destinations: &[&str]) {
    let calls = f.trace();
    assert_eq!(calls.len(), destinations.len(), "{calls:?}");
    for (call, chat) in calls.iter().zip(destinations) {
        assert_eq!(call["account_id"], "owner");
        assert_eq!(call["from_chat_id"], "source");
        assert_eq!(call["to_chat_id"], *chat);
        assert_eq!(call["message_ids"], json!(["10"]));
    }
}

#[tokio::test]
async fn reviewed_batch_sends_in_selection_order_and_keeps_single_use_across_apis() {
    let f = Fixture::new("good").await;
    let inventory = f
        .app
        .request(json!({"method": "inventory", "params": {}}))
        .await;
    assert_eq!(inventory["value"]["composerAccess"]["batchForward"], true);
    let context = f.review("").await;
    let batch = send(&f.thread, &context, &["c", "a", "b"]);
    assert_eq!(
        f.app.request(batch.clone()).await,
        json!({"ok":true,"value":{"items":[
            {"chatId":"c","status":"sent"},{"chatId":"a","status":"sent"},{"chatId":"b","status":"sent"},
        ]}})
    );
    assert!(
        f.has_sent("c", "41").await && f.has_sent("a", "42").await && f.has_sent("b", "43").await
    );
    assert_eq!(f.app.request(batch).await["error"]["code"], "conflict");
    let single = |context: &Value| {
        json!({"method":"forwardMessage","params":{
            "thread":&f.thread,"context":context,"targetChatId":"d",
        }})
    };
    assert_eq!(
        f.app.request(single(&context)).await["error"]["code"],
        "conflict"
    );
    let fresh = f.review("").await;
    assert_eq!(
        f.app.request(single(&fresh)).await,
        json!({"ok":true,"value":null})
    );
    assert_eq!(
        f.app.request(send(&f.thread, &fresh, &["d"])).await["error"]["code"],
        "conflict"
    );
    verified_trace(&f, &["c", "a", "b", "d"]);
    f.app.shutdown().await;
}

#[tokio::test]
async fn invalid_or_stale_later_target_refuses_before_any_original_forward() {
    let f = Fixture::new("good").await;
    let context = f.review("").await;
    for destinations in [&[][..], &["a", "a"], &["a", "foreign"]] {
        assert_eq!(
            f.app.request(send(&f.thread, &context, destinations)).await["error"]["code"],
            "invalid_request"
        );
    }
    let mut wrong = f.thread.clone();
    wrong.account_id = "foreign".into();
    assert_eq!(
        f.app.request(send(&wrong, &context, &["a"])).await["error"]["code"],
        "invalid_request"
    );
    let one = f.review("a").await;
    assert_eq!(
        f.app.request(send(&f.thread, &one, &["a", "b"])).await["error"]["code"],
        "invalid_request"
    );
    f.rename("b").await;
    assert_eq!(
        f.app.request(send(&f.thread, &context, &["a", "b"])).await["error"]["code"],
        "conflict"
    );
    assert_eq!(
        f.app.request(send(&f.thread, &context, &["a"])).await["error"]["code"],
        "conflict"
    );
    verified_trace(&f, &[]);
    f.app.shutdown().await;
}

#[tokio::test]
async fn actual_definitive_native_refusal_stops_before_suffix() {
    let f = Fixture::new("refused").await;
    let context = f.review("").await;
    let reply = f.app.request(send(&f.thread, &context, &["b", "a"])).await;
    assert_eq!(
        reply,
        json!({"ok":true,"value":{"items":[
            {"chatId":"b","status":"refused"},{"chatId":"a","status":"notAttempted"},
        ]}})
    );
    verified_trace(&f, &["b"]);
    f.app.shutdown().await;
}

#[tokio::test]
async fn changed_pending_suffix_refuses_after_held_original_middle() {
    let f = Fixture::new("hold").await;
    let context = f.review("").await;
    let app = f.app.clone();
    let request = send(&f.thread, &context, &["a", "b", "c", "d"]);
    let pending = tokio::spawn(async move { app.request(request).await });
    wait_for(|| f.trace().len() == 2).await;
    assert!(!pending.is_finished());
    assert!(f.has_sent("a", "41").await);
    f.rename("c").await;
    f.release().await.unwrap();
    assert_eq!(
        pending.await.unwrap(),
        json!({"ok":true,"value":{"items":[
            {"chatId":"a","status":"sent"},{"chatId":"b","status":"sent"},
            {"chatId":"c","status":"refused"},{"chatId":"d","status":"notAttempted"},
        ]}})
    );
    verified_trace(&f, &["a", "b"]);
    f.app.shutdown().await;
}

#[tokio::test]
async fn lost_or_malformed_middle_ack_is_unknown_and_never_uses_suffix_or_old_review() {
    for mode in ["lost", "malformed"] {
        let f = Fixture::new(mode).await;
        let context = f.review("").await;
        let app = f.app.clone();
        let request = send(&f.thread, &context, &["a", "b", "c"]);
        let pending = tokio::spawn(async move { app.request(request).await });
        wait_for(|| f.trace().len() == 2).await;
        let control = f.release().await;
        if mode == "malformed" {
            control.unwrap();
        }
        let reply = tokio::time::timeout(Duration::from_secs(8), pending)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            reply,
            json!({"ok":true,"value":{"items":[
                {"chatId":"a","status":"sent"},{"chatId":"b","status":"unknown"},
                {"chatId":"c","status":"notAttempted"},
            ]}}),
            "{mode}: {reply}"
        );
        assert_eq!(
            f.app.request(send(&f.thread, &context, &["a"])).await["error"]["code"],
            "conflict"
        );
        verified_trace(&f, &["a", "b"]);
        f.app.shutdown().await;
    }
}

#[tokio::test]
async fn lost_app_consumer_never_dispatches_the_held_batch_suffix() {
    let f = Fixture::new("hold").await;
    let context = f.review("").await;
    let app = f.app.clone();
    let request = send(&f.thread, &context, &["a", "b", "c"]);
    let caller = CancellationToken::new();
    let live = caller.clone();
    let pending =
        tokio::spawn(async move { app.request_with_creation_liveness(request, live).await });
    wait_for(|| f.trace().len() == 2).await;
    caller.cancel();
    f.release().await.unwrap();
    let reply = tokio::time::timeout(Duration::from_secs(8), pending)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        reply,
        json!({"ok":true,"value":{"items":[
            {"chatId":"a","status":"sent"},{"chatId":"b","status":"sent"},
            {"chatId":"c","status":"notAttempted"},
        ]}})
    );
    assert_eq!(
        f.app.request(send(&f.thread, &context, &["c"])).await["error"]["code"],
        "conflict"
    );
    verified_trace(&f, &["a", "b"]);
    f.app.shutdown().await;
}

async fn original_socket_request(
    fixture: &Fixture,
    raw: String,
    rejected: bool,
) -> (usize, usize, Option<Value>) {
    use crate::development_transport::{Operations, dispatch_frames_admitted};
    use futures_util::{SinkExt, StreamExt};
    use std::sync::atomic::AtomicUsize;
    use tokio_tungstenite::tungstenite::Message;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let operations = Operations::new();
    let running = operations.clone();
    let admissions = Arc::new(AtomicUsize::new(0));
    let admitted = admissions.clone();
    let dispatches = Arc::new(AtomicUsize::new(0));
    let dispatched = dispatches.clone();
    let app = fixture.app.clone();
    let admit = app.clone();
    let changes = app.subscribe();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        dispatch_frames_admitted(
            socket,
            changes,
            running,
            move |raw, previous| {
                admitted.fetch_add(1, Ordering::SeqCst);
                admit.admit_transport_frame_reused(raw, previous)
            },
            move |value, caller, admission| {
                dispatched.fetch_add(1, Ordering::SeqCst);
                let app = app.clone();
                async move {
                    app.request_with_admitted_liveness(value, caller, admission)
                        .await
                }
            },
        )
        .await
    });
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{address}"))
        .await
        .unwrap();
    socket.send(Message::text(raw)).await.unwrap();
    let reply = if rejected {
        None
    } else {
        let response = tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let frame = socket.next().await.unwrap().unwrap();
                let value: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
                if value["id"] == "batch" {
                    break value["reply"].clone();
                }
            }
        })
        .await
        .unwrap();
        socket.close(None).await.unwrap();
        Some(response)
    };
    let outcome = tokio::time::timeout(Duration::from_secs(8), server)
        .await
        .unwrap()
        .unwrap();
    if rejected {
        assert_eq!(
            outcome.unwrap_err().to_string(),
            "Invalid batch forward request"
        );
    } else {
        outcome.unwrap();
    }
    operations.drain().await;
    (
        admissions.load(Ordering::SeqCst),
        dispatches.load(Ordering::SeqCst),
        reply,
    )
}

#[tokio::test]
async fn original_socket_rejects_batch_ambiguity_before_app_admission_or_dispatch() {
    let f = Fixture::new("good").await;
    let context = f.review("").await;
    let thread = serde_json::to_string(&f.thread).unwrap();
    let params = format!(r#""thread":{thread},"context":{context},"targetChatIds":["a"]"#);
    let request = format!(r#"{{"method":"forwardMessageToChats","params":{{{params}}}}}"#);
    let duplicate_targets = format!(
        r#"{{"method":"forwardMessageToChats","params":{{{params},"targetChatIds":["a"]}}}}"#
    );
    let escaped_targets = format!(
        r#"{{"method":"forwardMessageToChats","params":{{{params},"targetChat\u0049ds":["b"]}}}}"#
    );
    let duplicate_thread = format!(
        r#"{{"method":"forwardMessageToChats","params":{{{params},"thr\u0065ad":{thread}}}}}"#
    );
    let duplicate_params = format!(
        r#"{{"method":"forwardMessageToChats","params":{{{params}}},"par\u0061ms":{{{params}}}}}"#
    );
    let hidden_batch =
        r#"{"method":"forwardMessageToCh\u0061ts","meth\u006fd":"inventory","params":{}}"#
            .to_owned();
    for malformed in [
        duplicate_targets,
        escaped_targets,
        duplicate_thread,
        duplicate_params,
        hidden_batch,
        request.replace(r#""accountId":"owner""#, r#""accountId":"""#),
    ] {
        let frame = format!(r#"{{"id":"batch","request":{malformed}}}"#);
        assert_eq!(original_socket_request(&f, frame, true).await, (0, 0, None));
        let reply = f.app.request_raw(malformed).await;
        assert_eq!(reply["error"]["code"], "invalid_request", "{reply}");
    }
    let hidden_request = format!(
        r#"{{"id":"batch","request":{request},"reque\u0073t":{{"method":"inventory","params":{{}}}}}}"#
    );
    assert_eq!(
        original_socket_request(&f, hidden_request, true).await,
        (0, 0, None)
    );
    verified_trace(&f, &[]);

    let valid = format!(r#"{{"id":"batch","request":{request}}}"#);
    let (admissions, dispatches, reply) = original_socket_request(&f, valid, false).await;
    assert_eq!((admissions, dispatches), (1, 1));
    assert_eq!(
        reply.unwrap(),
        json!({"ok":true,"value":{"items":[{"chatId":"a","status":"sent"}]}})
    );
    verified_trace(&f, &["a"]);
    f.app.shutdown().await;
}
