use super::*;
use ch_core::{host::MemorySecretStore, runtime::CoreConfig};
use ch_db::{ConversationRow, PluginRow};
use std::{sync::Arc, time::Duration};

pub(crate) async fn fixture() -> App {
    let dir = tempfile::tempdir().unwrap();
    let mut config = CoreConfig::new(dir.path(), Arc::new(MemorySecretStore::new()));
    config.autostart = false;
    let app = App::open(config, Some(dir)).await.unwrap();
    app.core
        .ingest()
        .with_ingest(|ingest| -> ch_db::Result<()> {
            let conn = ingest.db().conn();
            for (account, plugin) in [("tg", "telegram"), ("mx", "max"), ("other", "mock")] {
                ch_db::upsert_plugin(
                    conn,
                    &PluginRow {
                        plugin_id: plugin.into(),
                        name: "Synthetic".into(),
                        api_version: "1.18.0".into(),
                        version: "0.1.0".into(),
                        install_dir: None,
                        brand_color: None,
                        icon_path: None,
                        manifest_json: None,
                        enabled: false,
                        installed: false,
                        first_seen_at: 0,
                        last_seen_at: 0,
                    },
                )?;
                ch_db::create_account(conn, account, plugin, None, &Default::default())?;
            }
            Ok(())
        })
        .await
        .unwrap()
        .unwrap();
    app
}

fn conversation(account: &str, chat: &str) -> ConversationRow {
    ConversationRow {
        account_id: account.into(),
        chat_id: chat.into(),
        kind: "group".into(),
        created_at: 5,
        updated_at: 6,
        ..Default::default()
    }
}

async fn insert(app: &App, rows: Vec<ConversationRow>) {
    app.core
        .ingest()
        .with_ingest(move |ingest| -> ch_db::Result<()> {
            for row in rows {
                ch_db::insert_conversation(ingest.db().conn(), &row)?;
            }
            Ok(())
        })
        .await
        .unwrap()
        .unwrap();
}

pub(crate) async fn raw(app: &App, method: &str, params: Value) -> Value {
    app.request_raw(json!({"method":method,"params":params}).to_string())
        .await
}

#[tokio::test]
async fn actual_app_mode_is_local_atomic_and_invalidates_only_the_changed_chat() {
    let app = fixture().await;
    insert(
        &app,
        vec![
            ConversationRow {
                notify_sound: Some("/isolated/not-a-real-notification-file.wav".into()),
                muted: Some(true),
                mute_until: Some(10),
                ..conversation("tg", "same")
            },
            ConversationRow {
                notify_override: Some("off".into()),
                ..conversation("mx", "same")
            },
            ConversationRow {
                is_gone: true,
                ..conversation("tg", "gone")
            },
            conversation("other", "same"),
        ],
    )
    .await;
    let mut events = app.subscribe();
    let thread = json!({"accountId":"tg","chatId":"same","topicId":null});
    let read = raw(&app, "getChatNotificationMode", json!({"thread":thread})).await;
    assert_eq!(read["ok"], true, "{read}");
    let revision = read["value"]["revision"].clone();
    assert!(valid_revision(revision.as_str().unwrap()));
    assert_eq!(
        read["value"],
        json!({"thread":thread,"mode":"default","revision":revision})
    );
    assert_eq!(
        raw(
            &app,
            "getChatNotificationMode",
            json!({"thread":{"accountId":"mx","chatId":"same","topicId":null}})
        )
        .await["value"]["mode"],
        "never"
    );
    for invalid in [
        json!({"accountId":"tg","chatId":"same","topicId":"topic"}),
        json!({"accountId":"tg","chatId":"same"}),
        json!({"accountId":"tg","chatId":"local:synthetic","topicId":null}),
    ] {
        assert_eq!(
            raw(&app, "getChatNotificationMode", json!({"thread":invalid})).await["error"]["code"],
            "invalid_request"
        );
    }
    assert_eq!(raw(&app,"setChatNotificationMode",json!({
        "thread":{"accountId":"tg","chatId":"gone","topicId":null},"mode":"always","expectedMode":"default","expectedRevision":revision,
    })).await["error"]["code"],"conflict");
    assert_eq!(raw(&app,"setChatNotificationMode",json!({
        "thread":{"accountId":"other","chatId":"same","topicId":null},"mode":"always","expectedMode":"default","expectedRevision":revision,
    })).await["error"]["code"],"unsupported");
    let foreign = raw(
        &app,
        "setChatNotificationMode",
        json!({
            "thread":{"accountId":"mx","chatId":"same","topicId":null},"mode":"always",
            "expectedMode":"never","expectedRevision":revision,
        }),
    )
    .await;
    assert_eq!(foreign["error"]["code"], "conflict");
    for invalid in [json!("on"), Value::Null, json!(true)] {
        assert_eq!(
            raw(
                &app,
                "setChatNotificationMode",
                json!({
                    "thread":thread,"mode":invalid,"expectedMode":"default","expectedRevision":revision,
                })
            )
            .await["error"]["code"],
            "invalid_request"
        );
    }
    let missing = raw(
        &app,
        "setChatNotificationMode",
        json!({"thread":thread,"mode":"always","expectedMode":"default"}),
    )
    .await;
    assert_eq!(missing["error"]["code"], "invalid_request");
    let changed = json!({"thread":thread,"mode":"always","expectedMode":"default","expectedRevision":revision});
    assert_eq!(
        raw(&app, "setChatNotificationMode", changed.clone()).await,
        json!({"ok":true,"value":{"thread":thread,"mode":"always","revision":revision}})
    );
    assert_eq!(
        raw(&app, "setChatNotificationMode", changed).await["error"]["code"],
        "conflict"
    );
    let notice = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let item = events.recv().await.unwrap();
            assert!(!matches!(item, Invalidation::ChatInvalidated { .. }));
            if matches!(item, Invalidation::ChatNotificationModeChanged { .. }) {
                break serde_json::to_value(item).unwrap();
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(
        notice,
        json!({"kind":"chatNotificationModeChanged","accountId":"tg","chatId":"same"})
    );
    assert_eq!(
        raw(
            &app,
            "setChatNotificationMode",
            json!({
                "thread":thread,"mode":"always","expectedMode":"always","expectedRevision":revision,
            })
        )
        .await["value"]["mode"],
        "always"
    );
    while let Ok(item) = events.try_recv() {
        assert!(!matches!(
            item,
            Invalidation::ChatInvalidated { .. } | Invalidation::ChatNotificationModeChanged { .. }
        ));
    }
    app.read(|db| {
        let original = ch_db::get_conversation(db.conn(), "tg", "same")?.unwrap();
        assert_eq!(original.notify_override.as_deref(), Some("on"));
        assert_eq!(
            original.notify_sound.as_deref(),
            Some("/isolated/not-a-real-notification-file.wav")
        );
        assert_eq!(
            (original.muted, original.mute_until, original.updated_at),
            (Some(true), Some(10), 6)
        );
        assert_eq!(
            ch_db::get_conversation(db.conn(), "mx", "same")?
                .unwrap()
                .notify_override
                .as_deref(),
            Some("off")
        );
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(
        raw(
            &app,
            "setChatNotificationMode",
            json!({
                "thread":thread,"mode":"default","expectedMode":"always","expectedRevision":revision,
            })
        )
        .await["value"]["mode"],
        "default"
    );
    assert!(app.outbox.list("tg").unwrap().is_empty());
    assert!(app.core.host().account("telegram", "tg").is_none());
    app.shutdown().await;
}

#[tokio::test]
async fn actual_raw_read_revision_cannot_adopt_an_equal_recreated_chat() {
    let app = fixture().await;
    insert(&app, vec![conversation("tg", "reuse")]).await;
    let thread = json!({"accountId":"tg","chatId":"reuse","topicId":null});
    let before = raw(&app, "getChatNotificationMode", json!({"thread":thread})).await;
    assert_eq!(before["value"]["mode"], "default");
    let revision = &before["value"]["revision"];
    app.core
        .ingest()
        .with_ingest(move |ingest| -> ch_db::Result<()> {
            let conn = ingest.db().conn();
            let original = ch_db::get_conversation(conn, "tg", "reuse")?.unwrap();
            let birth = ch_db::history_generation(conn, original.id)?;
            conn.execute("DELETE FROM conversation WHERE id=?1", [original.id])?;
            conn.execute(
                "INSERT INTO conversation(id,account_id,chat_id,kind,created_at,updated_at)
                      VALUES(?1,'tg','reuse','group',?2,6)",
                params![original.id, original.created_at],
            )?;
            let current = ch_db::get_conversation(conn, "tg", "reuse")?.unwrap();
            assert_eq!(
                (current.id, current.created_at),
                (original.id, original.created_at)
            );
            assert_ne!(
                ch_db::history_generation(conn, current.id)?.incarnation,
                birth.incarnation
            );
            Ok(())
        })
        .await
        .unwrap()
        .unwrap();
    let stale = raw(
        &app,
        "setChatNotificationMode",
        json!({
            "thread":thread,"mode":"never","expectedMode":"default","expectedRevision":revision,
        }),
    )
    .await;
    assert_eq!(stale["error"]["code"], "conflict", "{stale}");
    let replacement = raw(&app, "getChatNotificationMode", json!({"thread":thread})).await;
    assert_eq!(replacement["value"]["mode"], "default");
    let fresh = &replacement["value"]["revision"];
    assert_ne!(fresh, revision);
    let accepted = raw(
        &app,
        "setChatNotificationMode",
        json!({
            "thread":thread,"mode":"never","expectedMode":"default","expectedRevision":fresh,
        }),
    )
    .await;
    assert_eq!(
        accepted["value"],
        json!({"thread":thread,"mode":"never","revision":fresh})
    );
    app.shutdown().await;
}

#[tokio::test]
async fn exception_page_filters_effective_mutes_projects_booleans_and_keeps_stable_order() {
    let app = fixture().await;
    let now = ch_db::now_millis();
    insert(
        &app,
        vec![
            ConversationRow {
                muted: Some(true),
                mute_until: Some(now - 100),
                last_message_at: Some(900),
                ..conversation("tg", "expired")
            },
            ConversationRow {
                muted: Some(false),
                mute_until: Some(now + 600_000),
                last_message_at: Some(200),
                ..conversation("tg", "timed")
            },
            ConversationRow {
                muted: Some(true),
                last_message_at: Some(100),
                ..conversation("mx", "mute")
            },
            ConversationRow {
                notify_sound: Some("/isolated/private-sound.wav".into()),
                title: Some("Custom".into()),
                ..conversation("mx", "sound")
            },
            ConversationRow {
                notify_override: Some("off".into()),
                muted: Some(true),
                mute_until: Some(now - 100),
                last_message_at: Some(250),
                ..conversation("mx", "never")
            },
            ConversationRow {
                notify_override: Some(String::new()),
                notify_sound: Some(" \t\u{3000}".into()),
                ..conversation("tg", "blank")
            },
            ConversationRow {
                notify_override: Some("on".into()),
                is_gone: true,
                ..conversation("tg", "gone")
            },
            ConversationRow {
                notify_override: Some("on".into()),
                ..conversation("other", "other")
            },
        ],
    )
    .await;
    let first = raw(&app, "listChatNotificationExceptions", json!({})).await;
    assert_eq!(
        first,
        json!({"ok":true,"value":{"items":[
            {"thread":{"accountId":"mx","chatId":"never","topicId":null},"title":"never","mode":"never","muted":false,"customSound":false},
            {"thread":{"accountId":"tg","chatId":"timed","topicId":null},"title":"timed","mode":"default","muted":true,"customSound":false},
            {"thread":{"accountId":"mx","chatId":"mute","topicId":null},"title":"mute","mode":"default","muted":true,"customSound":false},
            {"thread":{"accountId":"mx","chatId":"sound","topicId":null},"title":"Custom","mode":"default","muted":false,"customSound":true}
        ]}})
    );
    assert!(!first.to_string().contains("private-sound"));
    insert(
        &app,
        (0..101)
            .map(|id| ConversationRow {
                notify_override: Some("on".into()),
                last_message_at: Some(500),
                ..conversation("tg", &format!("new-{id}"))
            })
            .collect(),
    )
    .await;
    let page = raw(
        &app,
        "listChatNotificationExceptions",
        json!({"cursor":null}),
    )
    .await;
    assert_eq!(page["value"]["items"].as_array().unwrap().len(), PAGE);
    assert_eq!(page["value"]["items"][0]["thread"]["chatId"], "new-100");
    assert_eq!(page["value"]["items"][99]["thread"]["chatId"], "new-1");
    assert!(page["value"]["nextCursor"].is_string());
    let last = raw(
        &app,
        "listChatNotificationExceptions",
        json!({"cursor":page["value"]["nextCursor"]}),
    )
    .await;
    assert_eq!(last["value"]["items"].as_array().unwrap().len(), 5);
    assert_eq!(last["value"]["items"][0]["thread"]["chatId"], "new-0");
    assert!(last["value"].get("nextCursor").is_none());
    assert_eq!(
        raw(
            &app,
            "listChatNotificationExceptions",
            json!({"cursor":"123:01"})
        )
        .await["error"]["code"],
        "invalid_request"
    );
    app.shutdown().await;
}
