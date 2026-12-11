use crate::{App, wire::Thread};
use ch_core::{
    host::MemorySecretStore,
    runtime::{CoreConfig, NewAccount},
};
use ch_db::{ConversationRow, MessageRow, OutboxRow, TopicRow};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const CHAT: &str = "-42";

async fn fixture(mode: &str) -> (PathBuf, Arc<App>, Thread) {
    let root_only = matches!(mode, "not-found-then-valid" | "wrong-then-valid");
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().to_owned();
    let folder = root.join("plugins/telegram");
    std::fs::create_dir_all(&folder).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/service_pin_plugin.py");
    std::fs::write(folder.join("plugin.json"), json!({
        "id":"telegram","name":"Synthetic Telegram","version":"0.0.1","api_version":"1.0.0",
        "entry":["python3","-B","-s",script,mode],"brand_color":"#123456","multi_account":true,"auth_methods":["none"]
    }).to_string()).unwrap();
    let mut config = CoreConfig::new(&root, Arc::new(MemorySecretStore::new()));
    config.autostart = false;
    config.host.env.insert(
        "CH_SERVICE_TEST".into(),
        root.to_string_lossy().into_owned(),
    );
    for key in [
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "XDG_RUNTIME_DIR",
    ] {
        let isolated = root.join(key);
        std::fs::create_dir_all(&isolated).unwrap();
        config
            .host
            .env
            .insert(key.into(), isolated.to_string_lossy().into_owned());
    }
    let app = Arc::new(App::open(config, Some(temp)).await.unwrap());
    app.core
        .accounts()
        .add(NewAccount::new("telegram").id("owner").no_start())
        .await
        .unwrap();
    if mode != "offline" {
        app.core.accounts().start("owner").await.unwrap();
        tokio::time::timeout(Duration::from_secs(8), async {
            while app
                .core
                .host()
                .connected_account_token("telegram", "owner")
                .is_none()
                || !app
                    .core
                    .accounts()
                    .get("owner")
                    .await
                    .unwrap()
                    .is_some_and(|row| row.me_user_id.as_deref() == Some("41"))
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("original account connected");
    }
    app.read(move |db| {
        let chat = ch_db::insert_conversation(db.conn(), &ConversationRow {
            account_id: "owner".into(), chat_id: CHAT.into(), kind: "group".into(), is_forum: Some(!root_only),
            last_message_at: Some(20_000), last_message_kind: Some("service".into()),
            last_message_preview: Some("opaque native service payload".into()), ..Default::default()
        })?;
        if !root_only {
            for id in ["2", "3"] {
                ch_db::insert_topic(db.conn(), &TopicRow {conversation_id:chat,topic_id:id.into(),created_at:7,..Default::default()})?;
            }
        }
        ch_db::insert_message(db.conn(), &MessageRow {
            conversation_id:chat, message_id:"20".into(), topic_id:(!root_only).then(|| "2".into()),
            direction:"in".into(), sent_at:20_000, sender_id:Some("42".into()), sender_name:Some("  Alice\n Example ".into()),
            text:Some("opaque native service payload".into()), created_at:20,
            action:Some(serde_json::from_value(json!({"kind":"pinned","actor_id":"42","message_id":"10","text":"raw-native-class"})).unwrap()),
            reply_to:Some(serde_json::from_value(json!({"chat_id":CHAT,"message_id":"10"})).unwrap()),
            ..Default::default()
        })?;
        Ok(())
    }).await.unwrap();
    let thread = Thread {
        account_id: "owner".into(),
        chat_id: CHAT.into(),
        topic_id: (!root_only).then(|| "2".into()),
    };
    (root, app, thread)
}

#[tokio::test]
async fn refused_original_service_pin_releases_clear_and_fresh_reads() {
    for mode in ["not-found-then-valid", "wrong-then-valid"] {
        let (root, app, thread) = fixture(mode).await;
        let (_, request) = displayed(&app, &thread).await;
        let rejected = app.request_raw(request.to_string()).await;
        let code = if mode == "not-found-then-valid" {
            "not_found"
        } else {
            "internal"
        };
        assert_eq!(rejected["error"]["code"], code, "{rejected}");
        app.read(|db| {
            let chat = ch_db::get_conversation(db.conn(), "owner", CHAT)?.unwrap();
            assert!(ch_db::get_message(db.conn(), chat.id, "10")?.is_none());
            assert!(ch_db::get_message(db.conn(), chat.id, "99")?.is_none());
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
        let guard = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(target) = app
                    .core
                    .capture_clear_history_conversation(&storage, CHAT)
                    .await
                    && let Ok(guard) = app.core.admit_clear_history(&target).await
                {
                    break guard;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("terminal read refusal releases the original clear coordination");
        drop(guard);
        let (_, fresh) = displayed(&app, &thread).await;
        let opened = app.request_raw(fresh.to_string()).await;
        assert_eq!(opened["ok"], true, "{opened}");
        assert_eq!(opened["value"]["target"], "10");
        assert!(root.join("second-get").is_file());
        app.shutdown().await;
    }
}

async fn displayed(app: &App, thread: &Thread) -> (Value, Value) {
    let page = app.request(json!({"method":"openCachedMessage","params":{"thread":thread,"messageId":"20","limit":16}})).await;
    assert_eq!(page["ok"], true, "{page}");
    let value = &page["value"];
    let source = value["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["message"]["messageId"] == "20")
        .unwrap()["message"]
        .clone();
    let selection =
        json!({"messageId":"20","rowKey":source["rowKey"],"ownerContext":value["ownerContext"]});
    let request = json!({"method":"openServicePin","params":{"thread":thread,"selection":selection,
        "historyGeneration":value["historyGeneration"],"targetMessageId":"10","limit":16}});
    (source, request)
}

async fn seed_cached_target(app: &App, topic: &'static str) {
    app.read(move |db| {
        let chat = ch_db::get_conversation(db.conn(), "owner", CHAT)?.unwrap();
        ch_db::insert_message(
            db.conn(),
            &MessageRow {
                conversation_id: chat.id,
                message_id: "10".into(),
                topic_id: Some(topic.into()),
                direction: "in".into(),
                sent_at: 10_000,
                text: Some("ordinary target".into()),
                ..Default::default()
            },
        )?;
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn projected_pin_is_closed_and_offline_navigation_resolves_only_original_topic() {
    let (root, app, thread) = fixture("offline").await;
    seed_cached_target(&app, "2").await;
    let (row, request) = displayed(&app, &thread).await;
    assert_eq!(
        row["serviceAction"],
        json!({"kind":"pinned","actorName":"Alice Example","pinTargetMessageId":"10"})
    );
    assert_eq!(row["sentAt"], "20000");
    assert!(row["text"].is_null() && row["replyTo"].is_null());
    let list = app
        .request(json!({"method":"listChats","params":{"accountId":"owner","archived":null}}))
        .await;
    assert_eq!(list["ok"], true, "{list}");
    let chat = &list["value"][0];
    assert_eq!(chat["lastMessageKind"], "action:pinned");
    assert!(chat["lastMessagePreview"].is_null());
    assert_eq!(
        chat["lastMessageServiceAction"],
        json!({"kind":"pinned","actorName":"Alice Example"})
    );
    let valid = app.request_raw(request.to_string()).await;
    assert_eq!(valid["ok"], true, "{valid}");
    assert_eq!(valid["value"]["target"], "10");
    assert_eq!(
        valid["value"]["historyGeneration"],
        request["params"]["historyGeneration"]
    );
    let mut wrong = request.clone();
    wrong["params"]["thread"]["topicId"] = json!("3");
    assert_eq!(app.request(wrong).await["error"]["code"], "conflict");
    let mut wrong = request.clone();
    wrong["params"]["targetMessageId"] = json!("11");
    assert_eq!(app.request(wrong).await["error"]["code"], "conflict");
    assert!(!root.join("get").exists());

    app.read(|db| {
        db.conn()
            .execute("UPDATE message SET deleted_at=21 WHERE message_id='20'", [])
            .map_err(ch_db::Error::from)?;
        Ok(())
    })
    .await
    .unwrap();
    let (deleted, _) = displayed(&app, &thread).await;
    assert_eq!(deleted["deleted"], true);
    assert!(deleted.get("serviceAction").is_none() && deleted["text"].is_null());
    assert_eq!(app.request(request).await["ok"], false);
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn uncached_pin_get_accepts_exact_original_topic_and_drops_other_or_stale_response() {
    for mode in [
        "native",
        "foreign",
        "held",
        "duplicate-result",
        "duplicate-chat",
        "duplicate-topic",
        "duplicate-id",
    ] {
        let (root, app, thread) = fixture(mode).await;
        let (row, request) = displayed(&app, &thread).await;
        assert_eq!(row["serviceAction"]["pinTargetMessageId"], "10");
        let pending = {
            let app = app.clone();
            tokio::spawn(async move { app.request_raw(request.to_string()).await })
        };
        if mode == "held" {
            tokio::time::timeout(Duration::from_secs(5), async {
                while !root.join("get").exists() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .expect("native messages.get is held");
            app.read(|db| {
                db.conn()
                    .execute("UPDATE topic SET hidden=1 WHERE topic_id='2'", [])
                    .map_err(ch_db::Error::from)?;
                Ok(())
            })
            .await
            .unwrap();
            std::fs::write(root.join("release"), b"").unwrap();
        }
        let result = tokio::time::timeout(Duration::from_secs(8), pending)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result["ok"], mode == "native", "{mode}: {result}");
        if mode == "native" {
            assert_eq!(result["value"]["target"], "10");
        }
        let requests = std::fs::read_to_string(root.join("get")).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&requests).unwrap(),
            json!({"account_id":"owner","chat_id":CHAT,"message_id":"10"})
        );
        let found = app
            .read(|db| {
                let chat = ch_db::get_conversation(db.conn(), "owner", CHAT)?.unwrap();
                Ok(ch_db::get_message(db.conn(), chat.id, "10")?)
            })
            .await
            .unwrap();
        assert_eq!(found.is_some(), mode == "native");
        if let Some(target) = found {
            assert_eq!(target.topic_id.as_deref(), Some("2"));
        }
        app.shutdown().await;
    }
}

#[tokio::test]
async fn same_second_sparse_pin_read_preserves_preview_and_cannot_confirm_actual_outbox() {
    let (_, app, thread) = fixture("outbox-echo").await;
    let client = "fixture-pin-attempt";
    let local = format!("local:{client}");
    let echo = app.read(move |db| {
        let chat = ch_db::get_conversation(db.conn(), "owner", CHAT)?.unwrap();
        let echo = ch_db::insert_message(db.conn(), &MessageRow {
            conversation_id:chat.id, message_id:local, topic_id:Some("2".into()), direction:"out".into(),
            sent_at:19_000, text:Some("Requested outgoing draft".into()), delivery:Some("sending".into()), ..Default::default()
        })?;
        ch_db::insert_outbox(db.conn(), &OutboxRow {
            account_id:"owner".into(), chat_id:CHAT.into(), topic_id:Some("2".into()), client_id:client.into(),
            kind:"text".into(), method:"messages.send".into(),
            params:json!({"account_id":"owner","chat_id":CHAT,"topic_id":"2","client_id":client,"text":"Requested outgoing draft"}),
            echo_message_id:Some(echo), next_attempt_at:Some(ch_db::now_millis()+60_000), ..Default::default()
        })?;
        Ok(echo)
    }).await.unwrap();
    let list_request = json!({"method":"listChats","params":{"accountId":"owner","archived":null}});
    let before = app.request(list_request.clone()).await;
    assert_eq!(
        before["value"][0]["lastMessageServiceAction"],
        json!({"kind":"pinned","actorName":"Alice Example"})
    );
    let (_, click) = displayed(&app, &thread).await;
    let opened = app.request_raw(click.to_string()).await;
    assert_eq!(opened["ok"], true, "{opened}");
    assert_eq!(opened["value"]["target"], "10");
    let after = app.request(list_request).await;
    assert_eq!(before["value"], after["value"]);
    app.read(move |db| {
        let chat = ch_db::get_conversation(db.conn(), "owner", CHAT)?.unwrap();
        assert_eq!(chat.last_message_at, Some(20_000));
        assert_eq!(chat.last_message_kind.as_deref(), Some("service"));
        assert_eq!(
            chat.last_message_preview.as_deref(),
            Some("opaque native service payload")
        );
        let target = ch_db::get_message(db.conn(), chat.id, "10")?.unwrap();
        assert_eq!(target.sent_at, 20_000);
        assert_eq!(target.text.as_deref(), Some("Original target"));
        assert_eq!(target.ext.unwrap()["telegram"], json!({"kept":"metadata"}));
        let item = ch_db::get_outbox_by_client_id(db.conn(), client)?.unwrap();
        assert_eq!(item.state, "queued");
        assert_eq!(item.echo_message_id, Some(echo));
        assert!(item.result_message_ids.is_none());
        assert_eq!(
            ch_db::get_message_by_id(db.conn(), echo)?
                .unwrap()
                .message_id,
            format!("local:{client}")
        );
        Ok(())
    })
    .await
    .unwrap();
    app.shutdown().await;
}
