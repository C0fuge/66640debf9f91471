use crate::{App, wire::Thread};
use ch_core::{
    host::MemorySecretStore,
    runtime::{CoreConfig, NewAccount},
};
use futures_util::SinkExt;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio_tungstenite::tungstenite::Message;

const SOURCE: &str = "-1000000000721";
const DISCUSSION: &str = "-1000000000722";

async fn fixture(mode: &str) -> (PathBuf, Arc<App>, Thread, Value) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let plugin_dir = root.join("plugins/telegram");
    std::fs::create_dir_all(&plugin_dir).unwrap();
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/channel_comment_plugin.py");
    std::fs::write(plugin_dir.join("plugin.json"), json!({
        "id":"telegram","name":"Comment fixture","version":"0.0.1","api_version":"1.0.0",
        "entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]
    }).to_string()).unwrap();
    let mut config = CoreConfig::new(&root, Arc::new(MemorySecretStore::new()));
    config.host.env.insert(
        "CH_COMMENT_FIXTURE".into(),
        root.to_string_lossy().into_owned(),
    );
    for name in [
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "XDG_RUNTIME_DIR",
    ] {
        let path = root.join(name);
        std::fs::create_dir_all(&path).unwrap();
        config
            .host
            .env
            .insert(name.into(), path.to_string_lossy().into_owned());
    }
    let app = Arc::new(App::open(config, Some(dir)).await.unwrap());
    app.core
        .accounts()
        .add(NewAccount::new("telegram").id("owner").no_start())
        .await
        .unwrap();
    let row = app
        .read(|db| {
            let conn = db.conn();
            let chat = ch_db::insert_conversation(
                conn,
                &ch_db::ConversationRow {
                    account_id: "owner".into(),
                    chat_id: SOURCE.into(),
                    kind: "channel".into(),
                    created_at: 1,
                    ..Default::default()
                },
            )?;
            Ok(ch_db::insert_message(
                conn,
                &ch_db::MessageRow {
                    conversation_id: chat,
                    message_id: "8".into(),
                    text: Some("Original channel post".into()),
                    direction: "in".into(),
                    sent_at: 8,
                    created_at: 1,
                    replies_count: Some(0),
                    replies_chat_id: Some(DISCUSSION.into()),
                    ..Default::default()
                },
            )?)
        })
        .await
        .unwrap();
    app.core.accounts().start("owner").await.unwrap();
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let committed = app
                .core
                .accounts()
                .get("owner")
                .await
                .unwrap()
                .is_some_and(|row| row.me_user_id.as_deref() == Some("41"));
            if committed
                && app
                    .core
                    .host()
                    .connected_account_token("telegram", "owner")
                    .is_some()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("original committed connected owner");
    let thread = Thread {
        account_id: "owner".into(),
        chat_id: SOURCE.into(),
        topic_id: None,
    };
    let page = app.request(json!({"method":"history","params":{"thread":thread,"window":{"kind":"latest"},"limit":32}})).await;
    assert_eq!(page["ok"], true, "{page}");
    assert_eq!(page["value"]["items"][0]["message"]["commentCount"], 0);
    let selection = json!({"messageId":"8","rowKey":row.to_string(),"ownerContext":page["value"]["ownerContext"]});
    (root, app, thread, selection)
}

fn list(thread: &Thread, selection: &Value) -> Value {
    json!({"method":"listMessageReplies","params":{"thread":thread,"selection":selection,"limit":32,"cursor":null}})
}
fn send(thread: &Thread, selection: &Value, context: &Value) -> Value {
    json!({"method":"sendChannelComment","params":{"thread":thread,"selection":selection,"context":context,
        "text":"  exact 😀 comment  ","entities":[{"type":"bold","offset":2,"length":5}]}})
}
fn trace(root: &Path) -> Vec<Value> {
    std::fs::read_to_string(root.join("trace"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}
fn count_calls(root: &Path, method: &str) -> usize {
    trace(root)
        .iter()
        .filter(|call| call["method"] == method)
        .count()
}
async fn no_echo_or_discussion(app: &App) {
    app.read(|db| {
        let conn = db.conn();
        assert_eq!(ch_db::list_outbox(conn, "owner", None)?.len(), 0);
        assert!(ch_db::get_conversation(conn, "owner", DISCUSSION)?.is_none());
        let source = ch_db::get_conversation(conn, "owner", SOURCE)?.unwrap();
        assert!(ch_db::get_message(conn, source.id, "302")?.is_none());
        assert_eq!(
            ch_db::get_message(conn, source.id, "8")?
                .unwrap()
                .replies_count,
            Some(0)
        );
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn empty_channel_list_mints_one_original_direct_comment_and_no_cache_authority() {
    let (root, app, thread, selection) = fixture("good").await;
    let review = app.request(list(&thread, &selection)).await;
    assert_eq!(review["ok"], true, "{review}");
    assert_eq!(review["value"]["threadChatId"], DISCUSSION);
    assert_eq!(review["value"]["items"], json!([]));
    let context = &review["value"]["commentContext"];
    assert_eq!(context.as_str().unwrap().len(), 32);
    let request = send(&thread, &selection, context);
    let receipt = app.request_raw(request.to_string()).await;
    assert_eq!(receipt["ok"], true, "{receipt}");
    assert_eq!(receipt["value"]["source"], json!(thread));
    assert_eq!(receipt["value"]["sourceMessageId"], "8");
    assert_eq!(receipt["value"]["threadChatId"], DISCUSSION);
    let item = &receipt["value"]["item"];
    assert_eq!(item["messageId"], "302");
    assert_eq!(item["direction"], "out");
    assert_eq!(item["text"], "  exact 😀 comment  ");
    assert_eq!(item["entities"], request["params"]["entities"]);
    assert!(item.get("cachedContext").is_none());
    assert!(item["mediaKind"].is_null() && item["attachment"].is_null());
    assert_eq!(app.request(request).await["error"]["code"], "conflict");
    assert_eq!(
        trace(&root).as_slice(),
        [
            json!({"method":"replies.list","params":{"account_id":"owner","chat_id":SOURCE,"message_id":"8","limit":32}}),
            json!({"method":"messages.send","params":{"account_id":"owner","chat_id":SOURCE,"comment_to":"8",
            "comment_review":{"thread_chat_id":DISCUSSION,"root_message_id":"301"},
            "text":"  exact 😀 comment  ","entities":[{"type":"bold","offset":2,"length":5}]}})
        ]
    );
    no_echo_or_discussion(&app).await;
    app.shutdown().await;
}

#[tokio::test]
async fn incomplete_or_ambiguous_original_lists_cannot_mint_a_comment() {
    for mode in ["legacy", "nonliteral", "duplicate-root"] {
        let (root, app, thread, selection) = fixture(mode).await;
        let review = app.request(list(&thread, &selection)).await;
        assert!(
            review["value"].get("commentContext").is_none(),
            "{mode}: {review}"
        );
        assert_eq!(review["ok"], mode != "duplicate-root", "{mode}: {review}");
        assert_eq!(count_calls(&root, "replies.list"), 1);
        assert_eq!(count_calls(&root, "messages.send"), 0);
        app.shutdown().await;
    }
}

#[tokio::test]
async fn stale_source_and_wrong_native_ack_never_gain_a_second_attempt() {
    for mode in [
        "good",
        "wrong-root",
        "wrong-discussion",
        "wrong-text",
        "lost",
    ] {
        let (root, app, thread, selection) = fixture(mode).await;
        let review = app.request(list(&thread, &selection)).await;
        let request = send(&thread, &selection, &review["value"]["commentContext"]);
        if mode == "good" {
            app.read(|db| {
                db.conn()
                    .execute(
                        "UPDATE conversation_clear_state SET generation=generation+1",
                        [],
                    )
                    .map_err(ch_db::Error::from)?;
                Ok(())
            })
            .await
            .unwrap();
        }
        let rejected = app.request(request.clone()).await;
        assert_eq!(rejected["ok"], false, "{mode}: {rejected}");
        if mode != "good" {
            assert_comment_outcome_unknown(&rejected, mode);
        }
        assert_eq!(app.request(request).await["error"]["code"], "conflict");
        assert_eq!(
            count_calls(&root, "messages.send"),
            if mode == "good" { 0 } else { 1 }
        );
        no_echo_or_discussion(&app).await;
        app.shutdown().await;
    }
}

#[tokio::test]
async fn original_comment_ack_requires_exact_formatting_and_only_plain_detected_spans() {
    for mode in [
        "detected-url",
        "duplicate-url",
        "split-surrogate",
        "extra-formatting",
        "duplicate-formatting",
        "missing-formatting",
        "silent-receipt",
        "effect-receipt",
        "button-receipt",
        "bot-receipt",
    ] {
        let (root, app, thread, selection) = fixture(mode).await;
        let review = app.request(list(&thread, &selection)).await;
        let mut request = send(&thread, &selection, &review["value"]["commentContext"]);
        request["params"]["text"] = json!("  exact 😀 comment https://example.test");
        let result = app.request_raw(request.to_string()).await;
        if mode == "detected-url" {
            assert_eq!(result["ok"], true, "{result}");
            assert_eq!(
                result["value"]["item"]["entities"],
                json!([
                    {"type":"bold","offset":2,"length":5},
                    {"type":"url","offset":19,"length":20}
                ])
            );
        } else {
            assert_comment_outcome_unknown(&result, mode);
        }
        assert_eq!(app.request(request).await["error"]["code"], "conflict");
        assert_eq!(count_calls(&root, "messages.send"), 1);
        no_echo_or_discussion(&app).await;
        app.shutdown().await;
    }
}

fn assert_comment_outcome_unknown(reply: &Value, mode: &str) {
    assert_eq!(reply["ok"], false, "{mode}: {reply}");
    assert_eq!(reply["error"]["code"], "unavailable", "{mode}: {reply}");
    assert_eq!(reply["error"]["outcomeUnknown"], true, "{mode}: {reply}");
    assert_eq!(reply["error"]["retrySafe"], false, "{mode}: {reply}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn held_original_comment_and_discussion_clear_exclude_each_other() {
    let (root, app, thread, selection) = fixture("held").await;
    app.read(|db| {
        ch_db::insert_conversation(
            db.conn(),
            &ch_db::ConversationRow {
                account_id: "owner".into(),
                chat_id: DISCUSSION.into(),
                kind: "group".into(),
                created_at: 2,
                ..Default::default()
            },
        )?;
        Ok(())
    })
    .await
    .unwrap();
    let storage = app
        .core
        .accounts()
        .storage_observation_for("owner")
        .await
        .unwrap();
    let discussion = app
        .core
        .capture_clear_history_conversation(&storage, DISCUSSION)
        .await
        .unwrap();
    let review = app.request(list(&thread, &selection)).await;
    let request = send(&thread, &selection, &review["value"]["commentContext"]);
    let task = {
        let app = app.clone();
        tokio::spawn(async move { app.request_raw(request.to_string()).await })
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        while !root.join("held").exists() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("original final is held after native publication");
    assert!(!app.core.clear_history_is_ready(&discussion).await.unwrap());
    assert!(app.core.admit_clear_history(&discussion).await.is_err());

    std::fs::write(root.join("release"), b"").unwrap();
    let result = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result["ok"], true, "{result}");
    let guard = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(guard) = app.core.admit_clear_history(&discussion).await {
                break guard;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("original discussion lease is released after settlement and flush");

    let next = app.request(list(&thread, &selection)).await;
    assert!(next["value"]["commentContext"].is_string(), "{next}");
    let blocked = app
        .request(send(&thread, &selection, &next["value"]["commentContext"]))
        .await;
    assert_eq!(blocked["error"]["code"], "unavailable", "{blocked}");
    assert_eq!(count_calls(&root, "messages.send"), 1);
    drop(guard);
    app.shutdown().await;
}

type TestSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn socket(app: &Arc<App>) -> (TestSocket, tokio::task::JoinHandle<bool>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = {
        let app = app.clone();
        tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let socket = tokio_tungstenite::accept_async(socket).await.unwrap();
            crate::development_transport::dispatch_frames(
                socket,
                app.subscribe(),
                crate::development_transport::Operations::new(),
                move |value, caller| {
                    let app = app.clone();
                    async move {
                        app.request_raw_with_liveness(value.to_string(), caller)
                            .await
                    }
                },
            )
            .await
            .is_err()
        })
    };
    let (client, _) = tokio_tungstenite::connect_async(format!("ws://{address}"))
        .await
        .unwrap();
    (client, server)
}

#[tokio::test]
async fn original_socket_rejects_duplicate_final_before_it_reaches_the_review() {
    let (root, app, thread, selection) = fixture("good").await;
    let review = app.request(list(&thread, &selection)).await;
    let request = send(&thread, &selection, &review["value"]["commentContext"]);
    let (mut client, server) = socket(&app).await;
    let ambiguous = format!(
        r#"{{"id":"comment","request":{},"requ\u0065st":{{"method":"getAppPreferences","params":{{}}}}}}"#,
        request
    );
    client.send(Message::Text(ambiguous.into())).await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(5), server)
            .await
            .unwrap()
            .unwrap()
    );
    assert_eq!(count_calls(&root, "messages.send"), 0);
    assert_eq!(app.request(request).await["ok"], true);
    assert_eq!(count_calls(&root, "messages.send"), 1);
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lost_original_socket_does_not_release_or_replay_a_held_native_comment() {
    let (root, app, thread, selection) = fixture("held").await;
    let review = app.request(list(&thread, &selection)).await;
    let request = send(&thread, &selection, &review["value"]["commentContext"]);
    let (mut client, server) = socket(&app).await;
    client
        .send(Message::Text(
            json!({"id":"comment","request":request}).to_string().into(),
        ))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !root.join("held").exists() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("original comment first reached native");
    client.close(None).await.unwrap();
    drop(client);
    let _ = tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
    // The original socket has left, but its actual job still owns its slot.
    assert!(app.pinned.slots.available_permits() < crate::pinned::JOBS as usize);
    assert_eq!(
        app.request(request.clone()).await["error"]["code"],
        "conflict"
    );
    std::fs::write(root.join("release"), b"").unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while app.pinned.slots.available_permits() != crate::pinned::JOBS as usize {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("native comment actually settled");
    assert_eq!(app.request(request).await["error"]["code"], "conflict");
    assert_eq!(count_calls(&root, "messages.send"), 1);
    no_echo_or_discussion(&app).await;
    app.shutdown().await;
}
