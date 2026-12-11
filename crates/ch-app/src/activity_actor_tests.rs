use crate::{App, Invalidation};
use ch_core::{
    host::{EventSink, MemorySecretStore},
    ingest::{Applied, Change},
    runtime::{CoreChange, CoreConfig, NewAccount},
};
use ch_protocol::{Timestamp, events::Event};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc, time::Duration};

#[tokio::test]
async fn original_telegram_group_activity_names_only_its_current_cached_actor() {
    let dir = tempfile::tempdir().unwrap();
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/chat_activity_actor_plugin.py");
    for id in ["telegram", "max"] {
        let plugin_dir = dir.path().join("plugins").join(id);
        std::fs::create_dir_all(&plugin_dir).unwrap();
        std::fs::write(
            plugin_dir.join("plugin.json"),
            json!({
                "id":id, "name":"Native fixture", "version":"0.0.1", "api_version":"1.0.0",
                "entry":["python3","-B","-s",source], "brand_color":"#123456",
                "multi_account":true, "auth_methods":["none"]
            })
            .to_string(),
        )
        .unwrap();
    }
    let mut config = CoreConfig::new(dir.path(), Arc::new(MemorySecretStore::new()));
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
    let app = App::open(config, Some(dir)).await.unwrap();
    for (plugin, id) in [
        ("telegram", "owner"),
        ("telegram", "foreign"),
        ("max", "max-owner"),
    ] {
        app.core
            .accounts()
            .add(NewAccount::new(plugin).id(id).no_start())
            .await
            .unwrap();
    }
    app.read(|db| {
        let conn = db.conn();
        for (account, id, label, username) in [
            ("owner", "42", Some("  Анна Marie "), Some("anna")),
            ("owner", "44", Some("\u{202e}Unsafe"), None),
            ("owner", "45", None, Some("forum_peer")),
            ("foreign", "43", Some("Other account"), None),
            ("max-owner", "42", Some("MAX actor"), None),
        ] {
            ch_db::insert_handle(
                conn,
                &ch_db::HandleRow {
                    account_id: account.into(),
                    user_id: id.into(),
                    display_name: label.map(str::to_owned),
                    username: username.map(str::to_owned),
                    ..Default::default()
                },
            )?;
        }
        for (account, chat, kind, forum) in [
            ("owner", "-35", "group", false),
            ("owner", "-36", "channel", false),
            ("owner", "-1000000000043", "group", true),
            ("max-owner", "-35", "group", false),
        ] {
            let conversation = ch_db::insert_conversation(
                conn,
                &ch_db::ConversationRow {
                    account_id: account.into(),
                    chat_id: chat.into(),
                    kind: kind.into(),
                    is_forum: Some(forum),
                    ..Default::default()
                },
            )?;
            for (topic, hidden) in match chat {
                "-35" if account == "owner" => &[("50", false)][..],
                "-1000000000043" => &[("50", false), ("52", true)],
                _ => &[],
            } {
                ch_db::insert_topic(
                    conn,
                    &ch_db::TopicRow {
                        conversation_id: conversation,
                        topic_id: (*topic).into(),
                        title: "Fixture topic".into(),
                        hidden: *hidden,
                        created_at: 10,
                        updated_at: 10,
                        ..Default::default()
                    },
                )?;
            }
        }
        Ok(())
    })
    .await
    .unwrap();
    for (plugin, account) in [("telegram", "owner"), ("max", "max-owner")] {
        app.core.accounts().start(account).await.unwrap();
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let row = app.core.accounts().get(account).await.unwrap().unwrap();
                if row.state == "connected"
                    && row.me_user_id.as_deref() == Some("41")
                    && app
                        .core
                        .host()
                        .connected_account_token(plugin, account)
                        .is_some()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("original committed and connected fixture account");
    }
    let mut events = app.subscribe_renderer();
    let mut original_bus = app.core.subscribe();
    for (plugin, account) in [("telegram", "owner"), ("max", "max-owner")] {
        let result = tokio::time::timeout(
            Duration::from_secs(7),
            app.core.host().call_raw(
                plugin,
                "messages.get",
                json!({"account_id":account,"chat_id":"-35","message_id":"6"}),
                None,
            ),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(result, json!({"message":null}));
    }

    let unbound = Event::from_params(
        "presence",
        json!({
            "account_id":"owner", "chat_id":"-35", "user_id":"42", "action":"typing",
            "expires_at": Timestamp::from_unix_millis(ch_db::now_millis() + 60_000).unwrap(),
        }),
    )
    .unwrap()
    .unwrap();
    app.core
        .ingest()
        .deliver("telegram", unbound)
        .await
        .unwrap();
    app.core.bus().publish(CoreChange::Local {
        service: "fixture_barrier",
        applied: Arc::new(Applied {
            account_id: "fixture-barrier".into(),
            ..Default::default()
        }),
    });

    let mut activities = Vec::new();
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            match events.recv().await.unwrap() {
                Invalidation::Account { account_id } if account_id == "fixture-barrier" => break,
                event @ Invalidation::ChatActivity { .. } => {
                    let mut value = serde_json::to_value(event).unwrap();
                    let deadline = value.as_object_mut().unwrap().remove("expiresAt").unwrap();
                    assert_eq!(deadline.is_null(), value["action"] == "cancel");
                    activities.push(value);
                }
                // The independent Host lifecycle stream may finish reporting fixture startup.
                Invalidation::Account { .. } | Invalidation::Inventory => {}
                other => panic!("unexpected non-activity notice: {other:?}"),
            }
        }
    })
    .await
    .expect("all original fixture events projected");

    fn activity(
        account: &str,
        user: &str,
        chat: &str,
        topic: Option<&str>,
        action: &str,
        name: Option<&str>,
    ) -> Value {
        let mut result = json!({
            "kind":"chatActivity", "accountId":account, "userId":user, "chatId":chat,
            "topicId":topic, "action":action
        });
        if let Some(name) = name {
            result["actorName"] = name.into();
        }
        result
    }
    assert_eq!(
        activities,
        [
            activity("owner", "42", "-35", None, "typing", Some("Анна")),
            activity(
                "owner",
                "45",
                "-1000000000043",
                Some("50"),
                "typing",
                Some("forum_peer")
            ),
            activity("owner", "43", "-35", None, "typing", None),
            activity("owner", "41", "-35", None, "typing", None),
            activity("owner", "44", "-35", None, "typing", None),
            activity("owner", "42", "-1000000000043", Some("51"), "typing", None),
            activity("owner", "42", "-36", None, "typing", None),
            activity("owner", "42", "-35", None, "cancel", None),
            activity("owner", "45", "-35", Some("50"), "typing", None),
            activity("owner", "45", "-1000000000043", Some("52"), "typing", None),
            activity("max-owner", "42", "-35", None, "typing", None),
            activity("owner", "42", "-35", None, "typing", None),
        ]
    );

    let original = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let event = original_bus.recv().await.unwrap();
            if let CoreChange::Ingested { applied, .. } = &event
                && applied.changes.iter().any(|change| matches!(
                    change, Change::Presence { topic_id: Some(topic), actor: Some(_), .. } if topic == "50"
                ))
            {
                break event;
            }
        }
    })
    .await
    .expect("capture the exact live Host observation");

    async fn next_forum_event(
        events: &mut tokio::sync::broadcast::Receiver<Invalidation>,
    ) -> Invalidation {
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let event = events.recv().await.unwrap();
                if matches!(&event, Invalidation::ChatActivity { chat_id, topic_id: Some(topic), .. }
                    if chat_id == "-1000000000043" && topic == "50") {
                    break event;
                }
            }
        }).await.expect("original generic-or-named forum activity")
    }
    let assert_generic = |event: Invalidation| {
        let wire = serde_json::to_value(event).unwrap();
        assert_eq!(wire["action"], "typing");
        assert_eq!(wire["userId"], "45");
        assert_eq!(wire["topicId"], "50");
        assert!(wire.get("actorName").is_none(), "{wire}");
    };

    // Commit a retirement after original ingestion, then deliver that held exact CoreChange.
    app.read(|db| {
        let conn = db.conn();
        let forum = ch_db::get_conversation(conn, "owner", "-1000000000043")?.unwrap();
        assert_eq!(
            ch_db::mark_topics_synced(conn, forum.id, &["52".into()], 11)?,
            ["50"]
        );
        Ok(())
    })
    .await
    .unwrap();
    app.core.bus().publish(original.clone());
    assert_generic(next_forum_event(&mut events).await);

    app.read(|db| {
        let conn = db.conn();
        let forum = ch_db::get_conversation(conn, "owner", "-1000000000043")?.unwrap();
        let original = ch_db::get_topic(conn, forum.id, "50")?.unwrap();
        conn.execute("DELETE FROM topic WHERE id=?1", [original.id])
            .map_err(ch_db::Error::from)?;
        // Force rowid reuse and preserve native ID and ordinary visible metadata.
        conn.execute(
            "INSERT INTO topic (id, conversation_id, topic_id, title, created_at, updated_at)
             VALUES (?1, ?2, '50', 'Fixture topic', 12, 12)",
            [original.id, forum.id],
        )
        .map_err(ch_db::Error::from)?;
        Ok(())
    })
    .await
    .unwrap();
    app.core.bus().publish(original);
    assert_generic(next_forum_event(&mut events).await);

    let result = tokio::time::timeout(
        Duration::from_secs(7),
        app.core.host().call_raw(
            "telegram",
            "messages.get",
            json!({"account_id":"owner", "chat_id":"-35", "message_id":"9"}),
            None,
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(result, json!({"message":null}));
    let mut held_renderer = next_forum_event(&mut events).await;
    assert_eq!(
        serde_json::to_value(&held_renderer).unwrap()["actorName"],
        "forum_peer"
    );

    // An event already queued for Tauri or socket serialization loses only its name.
    app.core
        .accounts()
        .set_enabled("owner", false)
        .await
        .unwrap();
    held_renderer.redact_stale_activity_actor();
    assert_generic(held_renderer);
}
