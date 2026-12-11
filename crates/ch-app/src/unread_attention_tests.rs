use crate::{App, wire::Thread};
use ch_core::{
    host::MemorySecretStore,
    runtime::{CoreConfig, NewAccount},
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio_tungstenite::tungstenite::Message;

async fn fixture(mode: &str) -> (PathBuf, Arc<App>, Thread) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().to_path_buf();
    let dir = root.join("plugins/telegram");
    std::fs::create_dir_all(&dir).unwrap();
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/unread_attention_plugin.py");
    std::fs::write(
        dir.join("plugin.json"),
        json!({
            "id":"telegram","name":"Attention fixture","version":"0.0.1","api_version":"1.0.0",
            "entry":["python3","-B","-s",script,mode],"brand_color":"#123456",
            "multi_account":true,"auth_methods":["none"]
        })
        .to_string(),
    )
    .unwrap();
    let mut config = CoreConfig::new(&root, Arc::new(MemorySecretStore::new()));
    config.host.env.insert(
        "CH_ATTENTION_FIXTURE".into(),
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
    let app = Arc::new(App::open(config, Some(temp)).await.unwrap());
    app.core
        .accounts()
        .add(NewAccount::new("telegram").id("owner").no_start())
        .await
        .unwrap();
    let thread = Thread {
        account_id: "owner".into(),
        chat_id: "-35".into(),
        topic_id: Some("42".into()),
    };
    app.read(|db| {
        let db = db.conn();
        let conversation = ch_db::insert_conversation(
            db,
            &ch_db::ConversationRow {
                account_id: "owner".into(),
                chat_id: "-35".into(),
                kind: "group".into(),
                is_forum: Some(true),
                unread_count: 8,
                unread_mentions: 9,
                unread_reactions: 5,
                created_at: 1,
                ..Default::default()
            },
        )?;
        ch_db::insert_topic(
            db,
            &ch_db::TopicRow {
                conversation_id: conversation,
                topic_id: "42".into(),
                title: "Topic".into(),
                unread_count: 6,
                unread_mentions: 2,
                unread_reactions: 2,
                created_at: 1,
                ..Default::default()
            },
        )?;
        for (mid, at) in [("1", 1_000), ("3", 3_000), ("12", 12_000)] {
            ch_db::insert_message(
                db,
                &ch_db::MessageRow {
                    conversation_id: conversation,
                    message_id: mid.into(),
                    topic_id: Some("42".into()),
                    direction: "in".into(),
                    text: Some("cached message".into()),
                    sent_at: at,
                    created_at: 1,
                    updated_at: 1,
                    ..Default::default()
                },
            )?;
        }
        ch_db::insert_history_gap(
            db,
            &ch_db::HistoryGapRow {
                conversation_id: conversation,
                topic_id: "42".into(),
                after_message_id: "1".into(),
                before_message_id: Some("12".into()),
                created_at: 1,
                updated_at: 1,
                ..Default::default()
            },
        )?;
        Ok(())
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
                .is_some_and(|row| row.me_user_id.as_deref() == Some("1"));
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
    .expect("original fixture's connected interval");
    (root, app, thread)
}

async fn call(app: &App, method: &str, params: Value) -> Value {
    app.request_raw(json!({"method":method,"params":params}).to_string())
        .await
}

async fn list(app: &App, thread: &Thread, kind: &str) -> Value {
    call(
        app,
        "listUnreadAttention",
        json!({"thread":thread,"kind":kind}),
    )
    .await
}
async fn open(app: &App, thread: &Thread, kind: &str, review: &str, id: &str) -> Value {
    call(
        app,
        "openUnreadAttention",
        json!({"thread":thread,"kind":kind,"reviewId":review,"messageId":id,"limit":20}),
    )
    .await
}
async fn mark(app: &App, thread: &Thread, kind: &str, review: &str) -> Value {
    call(
        app,
        "markUnreadAttentionRead",
        json!({"thread":thread,"kind":kind,"reviewId":review,"messageIds":["3","7"]}),
    )
    .await
}

fn trace(root: &Path) -> Vec<Value> {
    std::fs::read_to_string(root.join("trace"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

async fn counts(app: &App) -> (i64, i64, i64, i64, i64, i64) {
    app.read(|db| {
        let conversation = ch_db::get_conversation(db.conn(), "owner", "-35")?.unwrap();
        let topic = ch_db::get_topic(db.conn(), conversation.id, "42")?.unwrap();
        Ok((
            conversation.unread_count,
            conversation.unread_mentions,
            conversation.unread_reactions,
            topic.unread_count,
            topic.unread_mentions,
            topic.unread_reactions,
        ))
    })
    .await
    .unwrap()
}

fn review_id(reply: &Value, complete: bool) -> String {
    assert_eq!(reply["value"]["messageIds"], json!(["3", "7"]), "{reply}");
    assert_eq!(reply["value"]["complete"], complete, "{reply}");
    let id = reply["value"]["reviewId"]
        .as_str()
        .expect("original list reviewId");
    assert!(super::valid_review_id(id), "{id}");
    id.to_owned()
}

async fn visit(app: &App, thread: &Thread, kind: &str) -> String {
    let list_review = review_id(&list(app, thread, kind).await, true);
    for id in ["3", "7"] {
        let page = open(app, thread, kind, &list_review, id).await;
        assert_eq!(page["value"]["target"], id, "{page}");
    }
    list_review
}

#[tokio::test]
async fn exact_cached_and_sparse_targets_leave_gaps_and_other_badges_intact() {
    let (root, app, thread) = fixture("good").await;
    assert_eq!(
        app.request(json!({"method":"inventory","params":{}})).await["value"]["composerAccess"]["unreadAttention"],
        true
    );
    let review = review_id(&list(&app, &thread, "mention").await, true);
    assert_eq!(
        mark(&app, &thread, "mention", &review).await["error"]["code"],
        "conflict"
    );
    assert_eq!(
        open(&app, &thread, "mention", &review, "8").await["error"]["code"],
        "conflict"
    );
    for id in ["3", "7"] {
        let page = open(&app, &thread, "mention", &review, id).await;
        assert_eq!(page["value"]["target"], id, "{page}");
        assert_eq!(
            page["value"]["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|row| row["kind"] == "gap")
                .count(),
            1
        );
    }
    assert_eq!(counts(&app).await, (8, 9, 5, 6, 2, 2));
    assert_eq!(
        mark(&app, &thread, "mention", &review).await,
        json!({"ok":true,"value":null})
    );
    assert_eq!(counts(&app).await, (8, 9, 5, 6, 0, 2));
    assert_eq!(
        mark(&app, &thread, "mention", &review).await["error"]["code"],
        "conflict"
    );
    assert_eq!(
        trace(&root)
            .iter()
            .map(|call| call["method"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "mentions.list_unread",
            "messages.get",
            "mentions.list_unread",
            "mentions.read"
        ]
    );
    assert_eq!(
        trace(&root)[1]["params"],
        json!({"account_id":"owner","chat_id":"-35","message_id":"7"})
    );
    assert_eq!(
        trace(&root)[3]["params"],
        json!({"account_id":"owner","chat_id":"-35","topic_id":"42"})
    );
    app.read(|db| {
        let conv = ch_db::get_conversation(db.conn(), "owner", "-35")?.unwrap();
        assert_eq!(
            ch_db::get_message(db.conn(), conv.id, "7")?
                .unwrap()
                .text
                .as_deref(),
            Some("exact sparse message")
        );
        assert_eq!(ch_db::list_history_gaps(db.conn(), conv.id, "42")?.len(), 1);
        assert!(ch_db::get_history_state(db.conn(), conv.id, "42")?.is_none());
        Ok(())
    })
    .await
    .unwrap();
    app.shutdown().await;
}

#[tokio::test]
async fn incomplete_foreign_or_changed_lists_do_not_clear_native_or_local_state() {
    for mode in [
        "saturated",
        "duplicate",
        "foreign-topic",
        "nearest",
        "changed",
    ] {
        let (root, app, thread) = fixture(mode).await;
        let reply = list(&app, &thread, "reaction").await;
        let review = reply["value"]["reviewId"]
            .as_str()
            .unwrap_or("00000000000000000000000000000000");
        match mode {
            "saturated" => assert_eq!(reply["value"]["complete"], false),
            "duplicate" => assert_eq!(reply["ok"], false),
            "foreign-topic" | "nearest" => {
                assert_eq!(
                    open(&app, &thread, "reaction", review, "7").await["error"]["code"],
                    "conflict"
                );
            }
            "changed" => {
                for id in ["3", "7"] {
                    assert_eq!(
                        open(&app, &thread, "reaction", review, id).await["ok"],
                        true
                    );
                }
            }
            _ => unreachable!(),
        }
        assert_eq!(
            mark(&app, &thread, "reaction", review).await["error"]["code"],
            "conflict"
        );
        assert!(
            trace(&root)
                .iter()
                .all(|call| call["method"] != "reactions.read")
        );
        assert_eq!(counts(&app).await, (8, 9, 5, 6, 2, 2));
        app.shutdown().await;
    }
}

#[tokio::test]
async fn ghost_navigation_remains_available_and_bad_native_ack_is_unknown() {
    for mode in ["good", "malformed"] {
        let (root, app, thread) = fixture(mode).await;
        if mode == "good" {
            app.core.host().set_ghost_mode(true).await;
        }
        let review = visit(&app, &thread, "reaction").await;
        let reply = mark(&app, &thread, "reaction", &review).await;
        let expected = if mode == "good" {
            json!({"ok":false,"error":{
                "code":"unsupported","message":"This feature is unavailable for this account."
            }})
        } else {
            json!({"ok":false,"error":{
                "code":"unavailable","message":"The action may have completed. Reload before trying again.",
                "outcomeUnknown":true,"retrySafe":false
            }})
        };
        assert_eq!(reply, expected, "{mode}");
        assert_eq!(counts(&app).await, (8, 9, 5, 6, 2, 2));
        assert_eq!(
            mark(&app, &thread, "reaction", &review).await["error"]["code"],
            "conflict"
        );
        assert_eq!(
            trace(&root)
                .iter()
                .filter(|call| call["method"] == "reactions.read")
                .count(),
            if mode == "malformed" { 1 } else { 0 }
        );
        assert_eq!(counts(&app).await, (8, 9, 5, 6, 2, 2));
        app.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn actual_ack_cannot_clear_a_newer_topic_badge() {
    let (root, app, thread) = fixture("held").await;
    let review = visit(&app, &thread, "reaction").await;
    let pending = {
        let app = app.clone();
        tokio::spawn(async move { mark(&app, &thread, "reaction", &review).await })
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        while !root.join("held").exists() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("original native read published");
    app.read(|db| {
        db.conn()
            .execute(
                "UPDATE topic SET unread_reactions=3, updated_at=updated_at+1",
                [],
            )
            .map_err(ch_db::Error::from)?;
        Ok(())
    })
    .await
    .unwrap();
    std::fs::write(root.join("release"), b"").unwrap();
    assert_eq!(pending.await.unwrap()["error"]["code"], "conflict");
    assert_eq!(counts(&app).await, (8, 9, 5, 6, 2, 3));
    app.shutdown().await;
}

#[tokio::test]
async fn original_socket_rejects_duplicate_attention_before_dispatch() {
    let (root, app, thread) = fixture("good").await;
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
                move |value, _| {
                    let app = app.clone();
                    async move { app.request(value).await }
                },
            )
            .await
        })
    };
    let (mut client, _) = tokio_tungstenite::connect_async(format!("ws://{address}"))
        .await
        .unwrap();
    let valid = json!({"id":"list","request":{"method":"listUnreadAttention","params":{"thread":thread,"kind":"reaction"}}});
    client
        .send(Message::Text(valid.to_string().into()))
        .await
        .unwrap();
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(5), client.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let Message::Text(payload) = msg else {
            continue;
        };
        let reply: Value = serde_json::from_str(&payload).unwrap();
        if reply["id"] == "list" {
            assert_eq!(reply["reply"]["value"]["messageIds"], json!(["3", "7"]));
            break;
        }
    }
    let duplicate = format!(
        r#"{{"id":"ambiguous","request":{{"method":"markUnreadAttentionRead","method":"listUnreadAttention","params":{{"thread":{},"kind":"reaction"}}}}}}"#,
        valid["request"]["params"]["thread"]
    );
    client.send(Message::Text(duplicate.into())).await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(5), server)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
    assert_eq!(trace(&root).len(), 1);
    app.shutdown().await;
}

#[tokio::test]
async fn superseded_equal_list_cannot_open_or_consume_the_replacement_review() {
    for restart in [false, true] {
        let (root, app, thread) = fixture("good").await;
        let old = visit(&app, &thread, "reaction").await;
        if restart {
            let host = app.core.host();
            let original = host.connected_account_token("telegram", "owner").unwrap();
            tokio::time::timeout(Duration::from_secs(8), async {
                host.restart_plugin("telegram").await.unwrap();
                original.cancelled().await;
                while host.connected_account_token("telegram", "owner").is_none() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .expect("replacement actual connector is connected");
        }
        let current = visit(&app, &thread, "reaction").await;
        assert_ne!(old, current);
        let before = trace(&root);
        assert_eq!(
            open(&app, &thread, "reaction", &old, "7").await["error"]["code"],
            "conflict"
        );
        assert_eq!(
            mark(&app, &thread, "reaction", &old).await["error"]["code"],
            "conflict"
        );
        assert_eq!(
            mark(&app, &thread, "mention", &current).await["error"]["code"],
            "conflict"
        );
        let missing = call(
            &app,
            "markUnreadAttentionRead",
            json!({"thread":thread,"kind":"reaction","messageIds":["3","7"]}),
        )
        .await;
        assert_eq!(missing["error"]["code"], "invalid_request");
        assert_eq!(trace(&root), before);
        assert_eq!(
            mark(&app, &thread, "reaction", &current).await,
            json!({"ok":true,"value":null})
        );
        assert_eq!(
            trace(&root)
                .iter()
                .filter(|call| call["method"] == "reactions.read")
                .count(),
            1
        );
        assert_eq!(counts(&app).await, (8, 9, 5, 6, 2, 0));
        app.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn held_exact_get_cannot_cache_an_observation_after_forum_scope_changes() {
    let (root, app, thread) = fixture("held-open").await;
    let review = review_id(&list(&app, &thread, "mention").await, true);
    let pending = {
        let app = app.clone();
        let thread = thread.clone();
        let review = review.clone();
        tokio::spawn(async move { open(&app, &thread, "mention", &review, "7").await })
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        while !root.join("held").exists() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("actual original messages.get held");
    app.read(|db| {
        db.conn()
            .execute("UPDATE conversation SET is_forum=0 WHERE chat_id='-35'", [])
            .map_err(ch_db::Error::from)?;
        Ok(())
    })
    .await
    .unwrap();
    std::fs::write(root.join("release"), b"").unwrap();
    assert_eq!(pending.await.unwrap()["error"]["code"], "conflict");
    app.read(|db| {
        let chat = ch_db::get_conversation(db.conn(), "owner", "-35")?.unwrap();
        assert!(ch_db::get_message(db.conn(), chat.id, "7")?.is_none());
        assert_eq!(ch_db::list_history_gaps(db.conn(), chat.id, "42")?.len(), 1);
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(
        mark(&app, &thread, "mention", &review).await["error"]["code"],
        "conflict"
    );
    assert_eq!(
        trace(&root)
            .iter()
            .map(|call| call["method"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["mentions.list_unread", "messages.get"]
    );
    app.shutdown().await;
}

#[tokio::test]
async fn raw_duplicate_result_or_message_ids_cannot_authorize_either_attention_list() {
    for mode in ["list-duplicate-result", "relist-duplicate-ids"] {
        let (root, app, thread) = fixture(mode).await;
        if mode == "list-duplicate-result" {
            let refused = list(&app, &thread, "mention").await;
            assert_eq!(refused["ok"], false, "{refused}");
            assert!(refused.get("value").is_none());
        } else {
            let review = visit(&app, &thread, "mention").await;
            let refused = mark(&app, &thread, "mention", &review).await;
            assert_eq!(refused["ok"], false, "{refused}");
            assert_eq!(
                mark(&app, &thread, "mention", &review).await["error"]["code"],
                "conflict"
            );
        }
        assert!(
            trace(&root)
                .iter()
                .all(|call| call["method"] != "mentions.read")
        );
        assert_eq!(counts(&app).await, (8, 9, 5, 6, 2, 2));
        app.shutdown().await;
    }
}

#[tokio::test]
async fn acknowledged_equal_count_update_vetoes_only_the_original_badge() {
    for mode in ["equal-matching-count", "equal-other-count"] {
        let (root, app, thread) = fixture(mode).await;
        let review = visit(&app, &thread, "mention").await;
        let reply = mark(&app, &thread, "mention", &review).await;
        let calls = trace(&root);
        assert!(
            calls.contains(&json!({"eventAck":"count-update","result":{}})),
            "{mode}: fixture did not receive the committed original count event ACK; reply={reply}"
        );
        if mode == "equal-matching-count" {
            assert_eq!(reply, json!({"ok":false,"error":{
                "code":"conflict","message":"The item changed. Reload its current state."
            }}));
            assert_eq!(counts(&app).await, (8, 9, 5, 6, 2, 2));
        } else {
            assert_eq!(reply, json!({"ok":true,"value":null}));
            assert_eq!(counts(&app).await, (8, 9, 5, 6, 0, 2));
        }
        assert_eq!(
            calls.iter()
                .filter(|call| call["method"] == "mentions.read")
                .count(),
            1
        );
        app.shutdown().await;
    }
}
