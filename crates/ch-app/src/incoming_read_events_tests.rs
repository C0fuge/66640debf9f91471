use crate::{App, Invalidation};
use ch_core::{
    host::MemorySecretStore,
    runtime::{CoreConfig, NewAccount},
};
use ch_protocol::events::Event;
use serde_json::json;
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

#[tokio::test]
async fn true_live_commit_emits_exact_scoped_hints_with_no_content_or_replay() {
    let dir = tempfile::tempdir().unwrap();
    let plugin_dir = dir.path().join("plugins/telegram");
    std::fs::create_dir_all(&plugin_dir).unwrap();
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/incoming_read_target_plugin.py");
    std::fs::write(
        plugin_dir.join("plugin.json"),
        json!({
            "id":"telegram", "name":"Native fixture", "version":"0.0.1", "api_version":"1.0.0",
            "entry":["python3","-B","-s",source], "brand_color":"#123456",
            "multi_account":true, "auth_methods":["none"]
        })
        .to_string(),
    )
    .unwrap();
    let mut config = CoreConfig::new(dir.path(), Arc::new(MemorySecretStore::new()));
    config.host.env.insert(
        "CH_INCOMING_READ_FIXTURE".into(),
        dir.path().to_string_lossy().into_owned(),
    );
    config.autostart = false;
    for key in [
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_CACHE_HOME",
        "XDG_DATA_HOME",
        "XDG_RUNTIME_DIR",
        "XDG_STATE_HOME",
    ] {
        let path = dir.path().join(key);
        std::fs::create_dir_all(&path).unwrap();
        config
            .host
            .env
            .insert(key.into(), path.to_string_lossy().into_owned());
    }
    let app = Arc::new(App::open(config, Some(dir)).await.unwrap());
    let mut events = app.subscribe_renderer();
    app.core
        .accounts()
        .add(NewAccount::new("telegram").id("owner").no_start())
        .await
        .unwrap();
    app.read(|db| {
        let conn = db.conn();
        for (chat_id, forum) in [("-35", false), ("-1000000000043", true)] {
            let conversation = ch_db::insert_conversation(
                conn,
                &ch_db::ConversationRow {
                    account_id: "owner".into(),
                    chat_id: chat_id.into(),
                    kind: "group".into(),
                    muted: Some(true),
                    notify_override: Some("off".into()),
                    is_forum: Some(forum),
                    created_at: 1,
                    ..Default::default()
                },
            )?;
            if forum {
                ch_db::insert_topic(
                    conn,
                    &ch_db::TopicRow {
                        conversation_id: conversation,
                        topic_id: "42".into(),
                        title: "Forum".into(),
                        created_at: 1,
                        ..Default::default()
                    },
                )?;
            }
        }
        Ok(())
    })
    .await
    .unwrap();
    app.core.accounts().start("owner").await.unwrap();
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let owner = app.core.accounts().get("owner").await.unwrap().unwrap();
            if owner.state == "connected"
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
    .expect("connected original account and cached status");

    let trigger = app.core.host().call_raw(
        "telegram",
        "messages.get",
        json!({"account_id":"owner","chat_id":"-35","message_id":"6"}),
        None,
    );
    tokio::time::timeout(Duration::from_secs(7), trigger)
        .await
        .unwrap()
        .unwrap();

    // A caller claiming 'live' through the unbound sink has no Host observation.
    use ch_core::host::EventSink;
    let event = Event::from_params("messages.upsert", json!({
        "account_id":"owner", "live":true,
        "messages":[{"id":"8","chat_id":"-37","direction":"in","sent_at":ch_protocol::Timestamp::now()}]
    })).unwrap().unwrap();
    app.core.ingest().deliver("telegram", event).await.unwrap();
    app.core.bus().publish(ch_core::runtime::CoreChange::Local {
        service: "fixture_barrier",
        applied: Arc::new(ch_core::ingest::Applied {
            account_id: "fixture-barrier".into(),
            ..Default::default()
        }),
    });

    let mut account_notice = false;
    let mut targets = Vec::new();
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            match events.recv().await.unwrap() {
                Invalidation::Account { account_id } if account_id == "fixture-barrier" => break,
                Invalidation::Account { account_id } if account_id == "owner" => {
                    account_notice = true
                }
                event @ Invalidation::IncomingReadTarget { .. } => {
                    assert!(account_notice);
                    targets.push(event);
                }
                _ => {}
            }
        }
    })
    .await
    .expect("all committed origin events processed by renderer pump");
    assert_eq!(targets.len(), 2, "{targets:?}");
    let keys = app
        .read(|db| {
            let mut keys = Vec::new();
            for (chat, id) in [("-35", "6"), ("-1000000000043", "7")] {
                let row = ch_db::get_conversation(db.conn(), "owner", chat)?.unwrap();
                keys.push(
                    ch_db::get_message(db.conn(), row.id, id)?
                        .unwrap()
                        .id
                        .to_string(),
                );
            }
            Ok(keys)
        })
        .await
        .unwrap();
    let projected = targets
        .iter()
        .map(|target| serde_json::to_value(target).unwrap())
        .collect::<Vec<_>>();
    let whole = json!({"accountId":"owner","chatId":"-35","topicId":null});
    let topic = json!({"accountId":"owner","chatId":"-1000000000043","topicId":"42"});
    let latest = |thread| {
        app.request(json!({
            "method":"history","params":{"thread":thread,"window":{"kind":"latest"},"limit":32}
        }))
    };
    let original_whole = latest(whole.clone()).await;
    let original_topic = latest(topic.clone()).await;
    let first_revision = original_whole["value"]["readScopeRevision"]
        .as_str()
        .unwrap();
    let topic_revision = original_topic["value"]["readScopeRevision"]
        .as_str()
        .unwrap();
    assert_eq!(first_revision.len(), 64);
    assert_eq!(topic_revision.len(), 64);
    let original_identities = [&original_whole, &original_topic].map(|page| {
        let identity = page["value"]["readScopeIdentity"].as_str().unwrap();
        assert_eq!(identity.len(), 64);
        identity.to_owned()
    });
    assert_eq!(
        projected,
        [
            json!({"kind":"incomingReadTarget","thread":whole,"messageId":"6","rowKey":keys[0],"readScopeRevision":first_revision}),
            json!({"kind":"incomingReadTarget","thread":topic,"messageId":"7","rowKey":keys[1],"readScopeRevision":topic_revision}),
        ]
    );

    // Park the two already-published hints while their original scope changes.
    // The local History mutation proves that identical ID/rowKey is insufficient.
    app.read(|db| {
        let conn = db.conn();
        let whole = ch_db::get_conversation(conn, "owner", "-35")?.unwrap();
        conn.execute(
            "UPDATE conversation_clear_state SET generation=generation+1 WHERE conversation_id=?1",
            [whole.id],
        )
        .map_err(ch_db::Error::from)?;
        conn.execute(
            "UPDATE conversation SET is_forum=0 WHERE chat_id='-1000000000043'",
            [],
        )
        .map_err(ch_db::Error::from)?;
        Ok(())
    })
    .await
    .unwrap();
    for (index, thread) in [whole, topic.clone()].into_iter().enumerate() {
        let replacement = latest(thread).await;
        assert_eq!(
            replacement["value"]["readSelection"]["messageId"], projected[index]["messageId"],
            "{replacement}"
        );
        assert_eq!(
            replacement["value"]["readSelection"]["rowKey"], projected[index]["rowKey"],
            "{replacement}"
        );
        assert!(
            replacement["value"]["readScopeRevision"].is_string(),
            "{replacement}"
        );
        assert_ne!(
            replacement["value"]["readScopeRevision"],
            projected[index]["readScopeRevision"]
        );
        assert_ne!(
            replacement["value"]["readScopeIdentity"],
            original_identities[index]
        );
    }
    let Invalidation::IncomingReadTarget { original, .. } = &targets[1] else {
        panic!("original topic hint");
    };
    let original = original.clone();
    app.read(move |db| {
        assert!(!original.current_in(db.conn()));
        Ok(())
    })
    .await
    .unwrap();
    // The old action must also lose authority after its displayed selection
    // was checked and its exact native request was already published.
    for (attempt, hide_topic) in [(1, false), (2, true)] {
        app.read(|db| {
            let conn = db.conn();
            conn.execute("UPDATE conversation SET is_forum=1 WHERE chat_id='-1000000000043'", [])
                .map_err(ch_db::Error::from)?;
            conn.execute("UPDATE topic SET hidden=0, unread_count=2, read_inbox_max_id=NULL WHERE topic_id='42'", [])
                .map_err(ch_db::Error::from)?;
            Ok(())
        }).await.unwrap();
        let displayed = latest(topic.clone()).await;
        let selection = displayed["value"]["readSelection"].clone();
        assert_eq!(selection["rowKey"], keys[1]);
        let original_revision = displayed["value"]["readScopeRevision"].clone();
        let original_identity = displayed["value"]["readScopeIdentity"].clone();
        let pending = {
            let app = app.clone();
            let thread = topic.clone();
            tokio::spawn(async move {
                app.request(json!({"method":"markConversationRead","params":{"thread":thread,"selection":selection}})).await
            })
        };
        let held = app.core.data_dir().join(format!("held-{attempt}"));
        tokio::time::timeout(Duration::from_secs(5), async {
            while !held.exists() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("exact original read reached native");
        app.read(move |db| {
            let conn = db.conn();
            if hide_topic {
                conn.execute("UPDATE topic SET hidden=1 WHERE topic_id='42'", [])
                    .map_err(ch_db::Error::from)?;
            } else {
                conn.execute(
                    "UPDATE conversation SET is_forum=0 WHERE chat_id='-1000000000043'",
                    [],
                )
                .map_err(ch_db::Error::from)?;
            }
            // Matching an independently persisted read.inbox projection is
            // allowed for a stable scope. That special branch must still
            // refuse an ACK grounded in the old topic visibility/forum.
            conn.execute(
                "UPDATE topic SET unread_count=0, read_inbox_max_id='7' WHERE topic_id='42'",
                [],
            )
            .map_err(ch_db::Error::from)?;
            Ok(())
        })
        .await
        .unwrap();
        std::fs::write(app.core.data_dir().join(format!("release-{attempt}")), b"").unwrap();
        let refused = pending.await.unwrap();
        assert_eq!(refused["error"]["code"], "conflict", "{refused}");
        let updated = latest(topic.clone()).await;
        assert_eq!(updated["value"]["readSelection"]["rowKey"], keys[1]);
        assert_ne!(updated["value"]["readScopeRevision"], original_revision);
        assert_ne!(updated["value"]["readScopeIdentity"], original_identity);
    }
    app.read(|db| {
        db.conn()
            .execute("UPDATE topic SET hidden=0 WHERE topic_id='42'", [])
            .map_err(ch_db::Error::from)?;
        Ok(())
    })
    .await
    .unwrap();
    let before = latest(topic.clone()).await;
    assert_eq!(before["value"]["readSelection"]["messageId"], "7");
    let later = app.core.host().call_raw(
        "telegram",
        "messages.get",
        json!({"account_id":"owner","chat_id":"-1000000000043","message_id":"9"}),
        None,
    );
    tokio::time::timeout(Duration::from_secs(5), later)
        .await
        .unwrap()
        .unwrap();
    let after = latest(topic).await;
    assert_eq!(after["value"]["readSelection"]["messageId"], "9", "{after}");
    assert_ne!(
        after["value"]["readScopeRevision"],
        before["value"]["readScopeRevision"]
    );
    assert_eq!(
        after["value"]["readScopeIdentity"],
        before["value"]["readScopeIdentity"]
    );
    assert!(!targets[0].fresh_incoming(Some(Instant::now())));
    app.core
        .host()
        .stop_account("telegram", "owner")
        .await
        .unwrap();
    assert!(targets.iter().all(|target| !target.fresh_incoming(None)));
    app.shutdown().await;
}
