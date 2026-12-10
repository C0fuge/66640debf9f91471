use super::*;
use ch_core::{
    host::MemorySecretStore,
    runtime::{CoreConfig, NewAccount},
};
use ch_db::{ConversationRow, MessageRow};
use serde_json::json;
use std::{path::Path, time::Duration};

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
            "CH_READ_TRACE".into(),
            root.join("read.jsonl").to_string_lossy().into_owned(),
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
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/read_receipt_plugin.py");
        std::fs::write(
            plugins.join("plugin.json"),
            json!({
                "id": "max", "name": "Fixture", "version": "0.0.1",
                "api_version": "1.0.0", "entry": ["python3", "-B", "-s", script, mode],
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
        wait_for(|| {
            app.core
                .host()
                .connected_account_token("max", "owner")
                .is_some()
        })
        .await;
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                use ch_core::runtime::CoreChange;
                if let CoreChange::Ingested { applied, .. } = changes.recv().await.unwrap()
                    && applied.account_id == "owner"
                    && applied.event == "status"
                {
                    break;
                }
            }
        })
        .await
        .expect("isolated committed account status");
        app.read(|db| {
            let conv = ch_db::insert_conversation(
                db.conn(),
                &ConversationRow {
                    account_id: "owner".into(),
                    chat_id: "chat".into(),
                    kind: "group".into(),
                    last_message_at: Some(11),
                    unread_count: 2,
                    unread_mentions: 1,
                    marked_unread: Some(true),
                    ..Default::default()
                },
            )?;
            let other = ch_db::insert_conversation(
                db.conn(),
                &ConversationRow {
                    account_id: "owner".into(),
                    chat_id: "other".into(),
                    kind: "group".into(),
                    last_message_at: Some(10),
                    unread_count: 1,
                    ..Default::default()
                },
            )?;
            for (conversation_id, id, direction) in [
                (conv, 9, "in"),
                (conv, 10, "in"),
                (conv, 11, "out"),
                (other, 10, "in"),
            ] {
                ch_db::insert_message(
                    db.conn(),
                    &MessageRow {
                        conversation_id,
                        message_id: id.to_string(),
                        sent_at: id,
                        direction: direction.into(),
                        ..Default::default()
                    },
                )?;
            }
            Ok(())
        })
        .await
        .unwrap();
        Self {
            app,
            thread: Thread {
                account_id: "owner".into(),
                chat_id: "chat".into(),
                topic_id: None,
            },
        }
    }

    async fn page(&self, thread: &Thread) -> Value {
        let response = self.app.request(json!({
            "method": "history", "params": {"thread": thread, "window": {"kind": "latest"}, "limit": 20},
        })).await;
        assert_eq!(response["ok"], true, "{response}");
        let page = response["value"].clone();
        assert_eq!(page["timestampHistory"], "partial", "{page}");
        assert!(page["ownerContext"].is_object(), "{page}");
        assert!(page["readSelection"].is_object(), "{page}");
        assert_ne!(page["readSelection"]["ownerContext"], page["ownerContext"]);
        page
    }

    fn trace(&self) -> Vec<Value> {
        std::fs::read_to_string(self.app.core.data_dir().join("read.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    async fn control(&self, chat_id: &str) {
        use ch_protocol::methods::{MessagesFetchRecentParams, MessagesFetchRecentResult};
        let reply: MessagesFetchRecentResult = self
            .app
            .core
            .host()
            .call(
                "max",
                "messages.fetch_recent",
                &MessagesFetchRecentParams {
                    account_id: self.thread.account_id.clone(),
                    chat_id: chat_id.into(),
                    limit: 1,
                    ..Default::default()
                },
            )
            .await
            .expect("isolated receipt peer control");
        assert!(reply.messages.is_empty() && reply.next_cursor.is_none());
    }

    async fn conversation(&self) -> ConversationRow {
        self.app
            .read(|db| Ok(ch_db::get_conversation(db.conn(), "owner", "chat")?.unwrap()))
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
    .expect("isolated receipt checkpoint");
}

fn selection(page: &Value, message: &str) -> Value {
    let row = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["message"]["messageId"] == message)
        .unwrap();
    json!({"messageId": message, "rowKey": row["message"]["rowKey"], "ownerContext": page["readSelection"]["ownerContext"]})
}

async fn mark(app: &App, thread: &Thread, selected: Value) -> Value {
    app.request(
        json!({"method":"markConversationRead","params":{"thread":thread,"selection":selected}}),
    )
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn current_max_cache_anchor_is_the_only_native_receipt_and_ghost_is_local_only() {
    let fixture = Fixture::new("good").await;
    let page = fixture.page(&fixture.thread).await;
    let exact = selection(&page, "10");
    let other = Thread {
        chat_id: "other".into(),
        ..fixture.thread.clone()
    };
    let other_page = fixture.page(&other).await;
    for invalid in [
        selection(&page, "9"),
        selection(&page, "11"),
        selection(&other_page, "10"),
    ] {
        assert_eq!(
            mark(&fixture.app, &fixture.thread, invalid).await["error"]["code"],
            "conflict"
        );
    }
    assert!(fixture.trace().is_empty());
    assert_eq!(fixture.conversation().await.unread_count, 2);

    assert_eq!(
        mark(&fixture.app, &fixture.thread, exact.clone()).await,
        json!({"ok":true,"value":null})
    );
    assert_eq!(
        fixture.trace(),
        vec![json!({"account_id":"owner","chat_id":"chat","max_message_id":"10"})]
    );
    let chat = fixture.conversation().await;
    assert_eq!(
        (chat.unread_count, chat.marked_unread, chat.unread_mentions),
        (0, Some(false), 1)
    );

    fixture.app.core.host().set_ghost_mode(true).await;
    fixture
        .app
        .read(|db| {
            let mut chat = ch_db::get_conversation(db.conn(), "owner", "chat")?.unwrap();
            chat.unread_count = 2;
            chat.marked_unread = Some(true);
            ch_db::update_conversation(db.conn(), &chat)?;
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(
        mark(&fixture.app, &fixture.thread, exact.clone()).await["error"]["code"],
        "conflict",
    );
    let fresh = selection(&fixture.page(&fixture.thread).await, "10");
    assert_ne!(fresh["ownerContext"], exact["ownerContext"]);
    assert_eq!(
        mark(&fixture.app, &fixture.thread, exact).await["error"]["code"],
        "conflict",
    );
    let exact = fresh;
    assert_eq!(
        mark(&fixture.app, &fixture.thread, exact).await,
        json!({"ok":true,"value":null})
    );
    assert_eq!(fixture.trace().len(), 1);
    assert_eq!(fixture.conversation().await.unread_count, 0);
    fixture.app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn original_native_ack_and_its_stale_inbox_event_cannot_clear_a_newer_unread_frontier() {
    let fixture = Fixture::new("hold").await;
    let exact = selection(&fixture.page(&fixture.thread).await, "10");
    let app = fixture.app.clone();
    let thread = fixture.thread.clone();
    let request = tokio::spawn(async move { mark(&app, &thread, exact).await });
    wait_for(|| fixture.trace().len() == 1 || request.is_finished()).await;
    assert_eq!(
        fixture.trace().len(),
        1,
        "original receipt was not published"
    );
    fixture
        .app
        .core
        .ingest()
        .with_ingest(|ingest| {
            let tx = ingest.db().transaction().unwrap();
            let mut chat = ch_db::get_conversation(&tx, "owner", "chat")
                .unwrap()
                .unwrap();
            ch_db::insert_message(
                &tx,
                &MessageRow {
                    conversation_id: chat.id,
                    message_id: "12".into(),
                    direction: "in".into(),
                    sent_at: 12,
                    ..Default::default()
                },
            )
            .unwrap();
            chat.last_message_at = Some(12);
            chat.unread_count = 3;
            ch_db::update_conversation(&tx, &chat).unwrap();
            tx.commit().unwrap();
        })
        .await
        .unwrap();
    fixture.control("fixture-release").await;
    let reply = tokio::time::timeout(Duration::from_secs(8), request)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reply["error"]["code"], "conflict", "{reply}");
    assert!(reply["error"].get("outcomeUnknown").is_none());
    assert_eq!(fixture.conversation().await.unread_count, 3);
    fixture.app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn extended_result_is_not_an_original_empty_acknowledgement() {
    let fixture = Fixture::new("malformed").await;
    let exact = selection(&fixture.page(&fixture.thread).await, "10");
    let reply = mark(&fixture.app, &fixture.thread, exact.clone()).await;
    assert_eq!(reply["error"]["outcomeUnknown"], true, "{reply}");
    assert_eq!(reply["error"]["retrySafe"], false, "{reply}");
    assert_eq!(fixture.trace().len(), 1);
    assert_eq!(fixture.conversation().await.unread_count, 2);
    for ghost in [false, true] {
        fixture.app.core.host().set_ghost_mode(ghost).await;
        assert_eq!(
            mark(&fixture.app, &fixture.thread, exact.clone()).await["error"]["code"],
            "conflict",
        );
        assert_eq!(fixture.trace().len(), 1);
        assert_eq!(fixture.conversation().await.unread_count, 2);
    }
    assert!(
        tokio::time::timeout(
            Duration::from_secs(8),
            fixture.app.core.accounts().remove("owner")
        )
        .await
        .expect("retained read must refuse removal without waiting for writer drain")
        .is_err(),
    );
    assert_eq!(fixture.conversation().await.unread_count, 2);
    fixture.app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn unaccompanied_max_ack_cannot_clear_cache_or_manual_unread() {
    let fixture = Fixture::new("no-event").await;
    let exact = selection(&fixture.page(&fixture.thread).await, "10");
    let reply = mark(&fixture.app, &fixture.thread, exact).await;
    assert_eq!(reply["error"]["code"], "conflict", "{reply}");
    let chat = fixture.conversation().await;
    assert_eq!(
        (chat.unread_count, chat.marked_unread, chat.local_read_at),
        (2, Some(true), None)
    );
    assert_eq!(fixture.trace().len(), 1);
    fixture.app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn delayed_positive_max_delivery_stays_authoritative_without_local_zero() {
    let fixture = Fixture::new("hold-positive").await;
    let exact = selection(&fixture.page(&fixture.thread).await, "10");
    let app = fixture.app.clone();
    let thread = fixture.thread.clone();
    let request = tokio::spawn(async move { mark(&app, &thread, exact).await });
    wait_for(|| fixture.trace().len() == 1 || request.is_finished()).await;
    assert_eq!(fixture.trace().len(), 1);

    // Checkpoint holds actual ingest after positive wire publication. The peer
    // sends read.inbox, then answers release, but waits for the event ACK before
    // its original receipt may complete.
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let core = fixture.app.core.clone();
    let held = tokio::spawn(async move {
        core.ingest()
            .with_ingest(move |_| {
                entered_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(8)).unwrap();
            })
            .await
            .unwrap();
    });
    tokio::time::timeout(Duration::from_secs(8), entered_rx)
        .await
        .unwrap()
        .unwrap();
    fixture.control("fixture-release").await;
    assert!(!request.is_finished());
    let chat = fixture.conversation().await;
    assert_eq!(
        (chat.unread_count, chat.marked_unread, chat.local_read_at),
        (2, Some(true), None)
    );

    release_tx.send(()).unwrap();
    held.await.unwrap();
    let reply = tokio::time::timeout(Duration::from_secs(8), request)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reply["error"]["code"], "conflict", "{reply}");
    let chat = fixture.conversation().await;
    assert_eq!(
        (chat.unread_count, chat.marked_unread, chat.local_read_at),
        (3, Some(true), None)
    );
    fixture.app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn later_positive_max_event_revokes_the_first_zero_as_final_read_evidence() {
    let fixture = Fixture::new("zero-then-positive").await;
    let exact = selection(&fixture.page(&fixture.thread).await, "10");
    let reply = mark(&fixture.app, &fixture.thread, exact).await;
    assert_eq!(reply["error"]["code"], "conflict", "{reply}");
    let chat = fixture.conversation().await;
    assert_eq!(
        (chat.unread_count, chat.marked_unread, chat.local_read_at),
        (3, Some(true), None)
    );
    assert_eq!(fixture.trace().len(), 1);
    fixture.app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn staged_max_zero_keeps_original_cache_until_the_exact_empty_final() {
    let fixture = Fixture::new("hold-zero-final").await;
    let exact = selection(&fixture.page(&fixture.thread).await, "10");
    let app = fixture.app.clone();
    let thread = fixture.thread.clone();
    let request = tokio::spawn(async move { mark(&app, &thread, exact).await });
    wait_for(|| fixture.trace().len() == 1 || request.is_finished()).await;
    assert_eq!(fixture.trace().len(), 1);
    fixture.control("fixture-release").await;
    let marker = fixture.app.core.data_dir().join("read.jsonl.staged");
    wait_for(|| marker.is_file() || request.is_finished()).await;
    assert!(
        !request.is_finished(),
        "zero receipt awaits its genuine final"
    );
    let before = fixture.conversation().await;
    assert_eq!(
        (
            before.unread_count,
            before.marked_unread,
            before.read_inbox_max_id,
            before.local_read_at
        ),
        (2, Some(true), None, None),
    );
    fixture.control("fixture-final").await;
    let reply = tokio::time::timeout(Duration::from_secs(8), request)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reply, json!({"ok":true,"value":null}));
    let after = fixture.conversation().await;
    assert_eq!(
        (
            after.unread_count,
            after.marked_unread,
            after.read_inbox_max_id.as_deref()
        ),
        (0, Some(false), Some("10"))
    );
    assert!(after.local_read_at.is_some());
    fixture.app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn staged_zero_with_null_duplicate_lost_or_malformed_final_never_clears_the_cache() {
    for mode in [
        "zero-then-null",
        "zero-then-duplicate",
        "zero-then-lost",
        "zero-then-malformed",
    ] {
        let fixture = Fixture::new(mode).await;
        let exact = selection(&fixture.page(&fixture.thread).await, "10");
        let reply = mark(&fixture.app, &fixture.thread, exact).await;
        if matches!(mode, "zero-then-null" | "zero-then-duplicate") {
            assert_eq!(reply["error"]["code"], "conflict", "{mode}: {reply}");
        } else {
            assert_eq!(reply["error"]["outcomeUnknown"], true, "{mode}: {reply}");
            assert_eq!(reply["error"]["retrySafe"], false, "{mode}: {reply}");
        }
        let chat = fixture.conversation().await;
        assert_eq!(
            (
                chat.unread_count,
                chat.marked_unread,
                chat.read_inbox_max_id,
                chat.local_read_at
            ),
            (2, Some(true), None, None),
            "{mode}",
        );
        assert_eq!(fixture.trace().len(), 1, "{mode}");
        fixture.app.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn retained_same_scope_record_cannot_pass_an_ambiguous_callback_to_cache_ingest() {
    let fixture = Fixture::new("overlap").await;
    for _ in 0..2 {
        let exact = selection(&fixture.page(&fixture.thread).await, "10");
        let reply = mark(&fixture.app, &fixture.thread, exact).await;
        assert_eq!(reply["error"]["outcomeUnknown"], true, "{reply}");
        let chat = fixture.conversation().await;
        assert_eq!(
            (
                chat.unread_count,
                chat.marked_unread,
                chat.read_inbox_max_id,
                chat.local_read_at
            ),
            (2, Some(true), None, None),
        );
    }
    assert_eq!(fixture.trace().len(), 2);
    fixture.app.shutdown().await;
}
