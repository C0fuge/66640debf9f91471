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

#[cfg(target_os = "linux")]
pub(crate) mod custom_sound {
    use super::*;
    use crate::{OpenFileDialog, SaveDialogCallback};
    use std::path::{Path, PathBuf};
    use tokio::{sync::mpsc, task::JoinHandle};

    struct Dialog(mpsc::UnboundedSender<SaveDialogCallback>);
    impl OpenFileDialog for Dialog {
        fn choose_open(&self, callback: SaveDialogCallback) {
            assert!(self.0.send(callback).is_ok());
        }
    }

    async fn pending_choice(
        app: &Arc<App>,
        dialogs: &mut mpsc::UnboundedReceiver<SaveDialogCallback>,
        params: Value,
    ) -> (JoinHandle<Value>, SaveDialogCallback) {
        let app = app.clone();
        let reply =
            tokio::spawn(async move { raw(&app, "chooseChatNotificationSound", params).await });
        let callback = tokio::time::timeout(Duration::from_secs(5), dialogs.recv())
            .await
            .unwrap()
            .unwrap();
        (reply, callback)
    }

    pub(crate) fn fixture_sound(dir: &Path) -> PathBuf {
        let path = dir.join("Synthetic alert.WAV");
        std::fs::write(
            &path,
            b"RIFF\x26\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x40\x1f\x00\x00\x80\x3e\x00\x00\x02\x00\x10\x00data\x02\x00\x00\x00\x00\x00",
        ).unwrap();
        path
    }

    #[tokio::test]
    async fn sound_chooser_cancels_privately_and_uses_exact_account_and_current_sound() {
        let mut app = fixture().await;
        insert(
            &app,
            vec![
                ConversationRow {
                    notify_override: Some("off".into()),
                    notify_sound: Some("/isolated/imported-sound.oga".into()),
                    ..conversation("tg", "same")
                },
                conversation("mx", "same"),
            ],
        )
        .await;
        let thread = json!({"accountId":"tg","chatId":"same","topicId":null});
        let other = json!({"accountId":"mx","chatId":"same","topicId":null});
        assert_eq!(
            raw(&app, "getChatNotificationSound", json!({"thread":thread})).await["error"]["code"],
            "unsupported",
        );
        let (send, mut dialogs) = mpsc::unbounded_channel();
        app.set_open_file_dialog(Arc::new(Dialog(send)));
        let app = Arc::new(app);
        let source = tempfile::tempdir().unwrap();
        let selected = fixture_sound(source.path());
        let before = raw(&app, "getChatNotificationSound", json!({"thread":thread})).await;
        let revision = &before["value"]["revision"];
        assert!(valid_revision(revision.as_str().unwrap()));
        assert_eq!(
            before,
            json!({"ok":true,"value":{"thread":thread,"customSound":true,"revision":revision}})
        );
        let params = json!({"thread":thread,"expectedRevision":revision});
        let mut changes = app.subscribe();
        let (reply, callback) = pending_choice(&app, &mut dialogs, params.clone()).await;
        callback(Ok(None));
        assert_eq!(reply.await.unwrap(), json!({"ok":true,"value":null}));
        assert_eq!(
            raw(&app, "getChatNotificationSound", json!({"thread":thread})).await,
            before
        );
        while let Ok(event) = changes.try_recv() {
            assert!(!matches!(
                event,
                Invalidation::ChatNotificationModeChanged { .. }
            ));
        }

        let injected_path = json!({"thread":thread,"expectedRevision":revision,"path":selected});
        assert_eq!(
            raw(&app, "chooseChatNotificationSound", injected_path).await["error"]["code"],
            "invalid_request"
        );
        assert_eq!(
            raw(
                &app,
                "chooseChatNotificationSound",
                json!({"thread":other,"expectedRevision":revision})
            )
            .await["error"]["code"],
            "conflict"
        );
        assert!(dialogs.try_recv().is_err());

        let fake = source.path().join("not audio.wav");
        std::fs::write(&fake, b"wrong content").unwrap();
        let (reply, callback) = pending_choice(&app, &mut dialogs, params.clone()).await;
        callback(Ok(Some(fake)));
        assert_eq!(reply.await.unwrap()["error"]["code"], "invalid_request");

        let (reply, callback) = pending_choice(&app, &mut dialogs, params.clone()).await;
        callback(Ok(Some(selected.clone())));
        let chosen = reply.await.unwrap();
        let chosen_revision = &chosen["value"]["revision"];
        assert_eq!(
            chosen,
            json!({"ok":true,"value":{"thread":thread,"customSound":true,"revision":chosen_revision}})
        );
        assert_ne!(chosen_revision, revision);
        let notice = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let item = changes.recv().await.unwrap();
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
        let stored_path = selected.to_str().unwrap().to_owned();
        app.read(move |db| {
            let original = ch_db::get_conversation(db.conn(), "tg", "same")?.unwrap();
            assert_eq!(original.notify_override.as_deref(), Some("off"));
            assert_eq!(original.notify_sound.as_deref(), Some(stored_path.as_str()));
            assert!(
                ch_db::get_conversation(db.conn(), "mx", "same")?
                    .unwrap()
                    .notify_sound
                    .is_none()
            );
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(
            raw(&app, "resetChatNotificationSound", params).await["error"]["code"],
            "conflict"
        );
        // A reset on the exact revision wins over a chooser opened with that revision.
        let reset_params = json!({"thread":thread,"expectedRevision":chosen_revision});
        let (reply, callback) = pending_choice(&app, &mut dialogs, reset_params.clone()).await;
        let reset = raw(&app, "resetChatNotificationSound", reset_params).await;
        let reset_revision = &reset["value"]["revision"];
        assert_eq!(
            reset,
            json!({"ok":true,"value":{"thread":thread,"customSound":false,"revision":reset_revision}})
        );
        callback(Ok(Some(selected)));
        assert_eq!(reply.await.unwrap()["error"]["code"], "conflict");
        assert_eq!(
            raw(&app, "getChatNotificationSound", json!({"thread":thread})).await,
            reset
        );
        app.shutdown().await;
    }

    #[tokio::test]
    async fn navigation_revokes_the_original_documents_choice_and_reset() {
        let mut app = fixture().await;
        insert(
            &app,
            vec![ConversationRow {
                notify_sound: Some("/isolated/imported-sound.oga".into()),
                ..conversation("tg", "navigate")
            }],
        )
        .await;
        let (send, mut dialogs) = mpsc::unbounded_channel();
        app.set_open_file_dialog(Arc::new(Dialog(send)));
        let app = Arc::new(app);
        let thread = json!({"accountId":"tg","chatId":"navigate","topicId":null});
        let before = raw(&app, "getChatNotificationSound", json!({"thread":thread})).await;
        let revision = &before["value"]["revision"];
        let document = crate::FileImportOrigin::default();
        let reply = tokio::spawn({
            let app = app.clone();
            let document = document.clone();
            let request = json!({"method":"chooseChatNotificationSound","params":{"thread":thread,"expectedRevision":revision}});
            async move {
                app.request_raw_with_import_origin(
                    request.to_string(),
                    Default::default(),
                    document,
                )
                .await
            }
        });
        let callback = tokio::time::timeout(Duration::from_secs(5), dialogs.recv())
            .await
            .unwrap()
            .unwrap();
        let file = tempfile::tempdir().unwrap();
        document.close();
        callback(Ok(Some(fixture_sound(file.path()))));
        assert_eq!(reply.await.unwrap()["error"]["code"], "unavailable");
        assert_eq!(
            raw(&app, "getChatNotificationSound", json!({"thread":thread})).await,
            before
        );

        let reset = json!({"method":"resetChatNotificationSound","params":{"thread":thread,"expectedRevision":revision}});
        let stale = app
            .request_raw_with_import_origin(reset.to_string(), Default::default(), document)
            .await;
        assert_eq!(stale["error"]["code"], "unavailable");
        let current = app
            .request_raw_with_import_origin(
                reset.to_string(),
                Default::default(),
                Default::default(),
            )
            .await;
        assert_eq!(current["value"]["customSound"], false);
        app.shutdown().await;
    }

    #[tokio::test]
    async fn late_selection_cannot_attach_to_a_recreated_chat_with_the_same_row_id() {
        let mut app = fixture().await;
        insert(&app, vec![conversation("tg", "reuse")]).await;
        let (send, mut dialogs) = mpsc::unbounded_channel();
        app.set_open_file_dialog(Arc::new(Dialog(send)));
        let app = Arc::new(app);
        let thread = json!({"accountId":"tg","chatId":"reuse","topicId":null});
        let before = raw(&app, "getChatNotificationSound", json!({"thread":thread})).await;
        let revision = &before["value"]["revision"];
        assert!(valid_revision(revision.as_str().unwrap()));
        let (reply, callback) = pending_choice(
            &app,
            &mut dialogs,
            json!({"thread":thread,"expectedRevision":revision}),
        )
        .await;
        app.core
            .ingest()
            .with_ingest(|ingest| -> ch_db::Result<()> {
                let conn = ingest.db().conn();
                let original = ch_db::get_conversation(conn, "tg", "reuse")?.unwrap();
                conn.execute("DELETE FROM conversation WHERE id=?1", [original.id])?;
                conn.execute(
                    "INSERT INTO conversation(id,account_id,chat_id,kind,created_at,updated_at)
                 VALUES(?1,'tg','reuse','group',?2,6)",
                    params![original.id, original.created_at],
                )?;
                Ok(())
            })
            .await
            .unwrap()
            .unwrap();
        let file = tempfile::tempdir().unwrap();
        callback(Ok(Some(fixture_sound(file.path()))));
        assert_eq!(reply.await.unwrap()["error"]["code"], "conflict");
        let replacement = raw(&app, "getChatNotificationSound", json!({"thread":thread})).await;
        assert_eq!(replacement["value"]["customSound"], false);
        assert_ne!(&replacement["value"]["revision"], revision);
        app.shutdown().await;
    }
}
