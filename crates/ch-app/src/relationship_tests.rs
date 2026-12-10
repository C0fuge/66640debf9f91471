use super::*;
use ch_core::{host::MemorySecretStore, runtime::CoreConfig};
use ch_db::types::{ConversationRow, PluginRow};
use std::sync::Arc;

async fn call(app: &App, method: &str, params: Value) -> Value {
    app.request(json!({"method":method,"params":params})).await
}

async fn value(app: &App, method: &str, params: Value) -> Value {
    let reply = call(app, method, params).await;
    assert_eq!(reply["ok"], true, "{reply}");
    reply["value"].clone()
}

#[tokio::test]
async fn migrated_labels_join_only_original_peer_handles_and_offline_edits_are_atomic() {
    let root = tempfile::tempdir().unwrap();
    let mut config = CoreConfig::new(root.path(), Arc::new(MemorySecretStore::new()));
    config.autostart = false;
    let app = App::open(config, Some(root)).await.unwrap();
    let ids = app
        .core
        .ingest()
        .with_ingest(|ingest| -> ch_db::Result<_> {
            let db = ingest.db().conn();
            let first = ch_db::create_category(db, "Friends", Some("#22c55e"), 0)?;
            let second = ch_db::create_category(db, "Work", None, 1)?;
            ch_db::upsert_plugin(
                db,
                &PluginRow {
                    plugin_id: "fixture".into(),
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
            let person = ch_db::create_person(db, Some("Synthetic contact"))?;
            for (account, peer) in [("tg", "one"), ("max", "two"), ("foreign", "one")] {
                ch_db::create_account(db, account, "fixture", None, &Default::default())?;
                let conversation = ch_db::insert_conversation(
                    db,
                    &ConversationRow {
                        account_id: account.into(),
                        chat_id: "same".into(),
                        kind: "dm".into(),
                        peer_user_id: Some(peer.into()),
                        ..Default::default()
                    },
                )?;
                ch_db::set_draft(db, &ch_db::DraftRow {
                    conversation_id: conversation, topic_id: String::new(),
                    text: format!("{account} draft"), updated_at: 1,
                    entities: None, reply_to: None, ext: None,
                })?;
                ch_db::insert_handle(
                    db,
                    &HandleRow {
                        account_id: account.into(),
                        user_id: peer.into(),
                        person_id: (account != "foreign").then_some(person),
                        ..Default::default()
                    },
                )?;
            }
            Ok([first.to_string(), second.to_string()])
        })
        .await
        .unwrap()
        .unwrap();

    let list = value(&app, "listRelationshipCategories", json!({})).await;
    assert_eq!(list["revision"], "0");
    assert_eq!(list["categories"].as_array().unwrap().len(), 2);

    let chat = json!({"accountId":"tg","chatId":"same"});
    let original = value(&app, "listPersonCategories", chat.clone()).await;
    let stale = json!({
        "accountId":"tg", "chatId":"same", "expectedCategoryIds":[],
        "expectedTargetRevision":original["targetRevision"], "categoryIds":[ids[0]]
    });
    app.core
        .ingest()
        .with_ingest(|ingest| -> ch_db::Result<()> {
            let db = ingest.db().conn();
            let mut chat = ch_db::get_conversation(db, "tg", "same")?.unwrap();
            chat.peer_user_id = Some("replacement".into());
            ch_db::update_conversation(db, &chat)?;
            Ok(())
        })
        .await
        .unwrap()
        .unwrap();
    let replacement = value(&app, "listPersonCategories", chat.clone()).await;
    assert_eq!(replacement["categoryIds"], original["categoryIds"]);
    assert_ne!(replacement["targetRevision"], original["targetRevision"]);
    assert_eq!(
        call(&app, "setPersonCategories", stale).await["error"]["code"],
        "conflict",
    );
    assert_eq!(
        value(&app, "listPersonCategories", chat.clone()).await,
        replacement
    );
    app.core
        .ingest()
        .with_ingest(|ingest| -> ch_db::Result<()> {
            let db = ingest.db().conn();
            let mut chat = ch_db::get_conversation(db, "tg", "same")?.unwrap();
            chat.peer_user_id = Some("one".into());
            ch_db::update_conversation(db, &chat)?;
            Ok(())
        })
        .await
        .unwrap()
        .unwrap();
    let original = value(&app, "listPersonCategories", chat.clone()).await;
    assert_eq!(original["categoryIds"], json!([]));

    let mut changes = app.subscribe();
    assert_eq!(
        value(
            &app,
            "setPersonCategories",
            json!({
                "accountId":"tg", "chatId":"same", "expectedCategoryIds":[],
                "expectedTargetRevision":original["targetRevision"], "categoryIds":[ids[0]]
            })
        )
        .await,
        json!({"categoryIds":[ids[0]],"targetRevision":original["targetRevision"]}),
    );
    assert_eq!(
        std::iter::from_fn(|| changes.try_recv().ok())
            .filter(|event| matches!(event, Invalidation::RelationshipCategories))
            .count(),
        1,
    );
    let sibling = value(
        &app,
        "listPersonCategories",
        json!({"accountId":"max","userId":"two"}),
    )
    .await;
    assert_eq!(sibling["categoryIds"], json!([ids[0]]));
    assert_ne!(sibling["targetRevision"], original["targetRevision"]);
    assert_eq!(
        call(
            &app,
            "setPersonCategories",
            json!({
                "accountId":"max","userId":"two","expectedCategoryIds":[],
                "expectedTargetRevision":sibling["targetRevision"],"categoryIds":[ids[1]]
            })
        )
        .await["error"]["code"],
        "conflict",
    );
    for (account, count) in [("tg", 1), ("max", 1), ("foreign", 0)] {
        let chats = value(
            &app,
            "listRelationshipChats",
            json!({
                "accountId":account,"archived":false,"categoryId":ids[0]
            }),
        )
        .await;
        assert_eq!(chats.as_array().unwrap().len(), count);
        if count == 1 {
            assert_eq!(chats[0]["thread"]["accountId"], account);
            assert_eq!(chats[0]["thread"]["chatId"], "same");
            assert_eq!(chats[0]["draftPreview"], format!("{account} draft"));
        }
    }

    let swap = json!({"revision":list["revision"],"categories":[
        {"id":ids[1],"name":"Friends","color":null,"rule":"silent","quietHours":null},
        {"id":ids[0],"name":"Work","color":"#12AB00","rule":"suppress","quietHours":{"start":"22:00","end":"08:00"}},
    ]});
    let saved = value(&app, "saveRelationshipCategories", swap.clone()).await;
    assert_eq!(saved["categories"][1]["id"], ids[0]);
    assert_eq!(saved["categories"][1]["name"], "Work");
    assert_eq!(
        call(&app, "saveRelationshipCategories", swap).await["error"]["code"],
        "conflict",
    );
    assert_eq!(
        value(
            &app,
            "listPersonCategories",
            json!({"accountId":"tg","chatId":"same"})
        )
        .await["categoryIds"],
        json!([ids[0]]),
    );
    #[cfg(target_os = "linux")]
    app.read(|db| {
        let chat = ch_db::get_conversation(db.conn(), "tg", "same")?.unwrap();
        assert_eq!(notification_rule(db.conn(), &chat, "12:00", false)?, Rule::Suppress);
        assert_eq!(notification_rule(db.conn(), &chat, "12:00", true)?, Rule::Notify);
        assert_eq!(notification_rule(db.conn(), &chat, "23:00", true)?, Rule::Silent);
        Ok(())
    })
    .await
    .unwrap();

    #[cfg(target_os = "linux")]
    {
        let current = value(&app, "listPersonCategories", chat.clone()).await;
        value(
            &app,
            "setPersonCategories",
            json!({
                "accountId":"tg", "chatId":"same", "expectedCategoryIds":current["categoryIds"],
                "expectedTargetRevision":current["targetRevision"], "categoryIds":[ids[0], ids[1]]
            }),
        )
        .await;
        app.read(|db| {
            let chat = ch_db::get_conversation(db.conn(), "tg", "same")?.unwrap();
            assert_eq!(notification_rule(db.conn(), &chat, "12:00", false)?, Rule::Suppress);
            // Bypassing the Work suppression still respects Friends' silent setting.
            assert_eq!(notification_rule(db.conn(), &chat, "12:00", true)?, Rule::Silent);
            Ok(())
        })
        .await
        .unwrap();
    }

    let replaced = value(
        &app,
        "saveRelationshipCategories",
        json!({
            "revision":saved["revision"],
            "categories":[{"id":null,"name":"Other","color":null,"rule":"notify","quietHours":null}]
        }),
    )
    .await;
    assert_eq!(replaced["categories"][0]["id"], "3");
    assert_eq!(
        value(
            &app,
            "listPersonCategories",
            json!({"accountId":"max","userId":"two"})
        )
        .await["categoryIds"],
        json!([]),
    );
    let foreign = json!({"accountId":"foreign","chatId":"same"});
    let ownerless = value(&app, "listPersonCategories", foreign.clone()).await;
    let adopted = value(
        &app,
        "setPersonCategories",
        json!({
            "accountId":"foreign", "chatId":"same", "expectedCategoryIds":[],
            "expectedTargetRevision":ownerless["targetRevision"], "categoryIds":["3"]
        }),
    )
    .await;
    assert_ne!(adopted["targetRevision"], ownerless["targetRevision"]);
    assert_eq!(adopted["categoryIds"], json!(["3"]));
    assert_eq!(value(&app, "listPersonCategories", foreign).await, adopted);
    app.shutdown().await;
}

#[test]
fn empty_user_list_stays_empty_and_default_ids_are_not_reused() {
    let db = ch_db::Db::open_in_memory().unwrap();
    let view = read_or_seed_categories(&db).unwrap();
    assert_eq!(
        view["categories"].as_array().unwrap().len(),
        DEFAULT_CATEGORIES.len()
    );
    let tx = db.transaction().unwrap();
    save_categories(&tx, 0, Vec::new()).unwrap();
    tx.commit().unwrap();
    assert_eq!(
        read_or_seed_categories(&db).unwrap()["categories"],
        json!([])
    );
    let edit: CategoryEdit = serde_json::from_value(json!({
        "id":null,"name":"New","color":null,"rule":"notify","quietHours":null
    }))
    .unwrap();
    let tx = db.transaction().unwrap();
    let saved = save_categories(&tx, 1, vec![edit]).unwrap();
    assert_eq!(saved["categories"][0]["id"], "7");
    tx.commit().unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn quiet_hours_wrap_midnight_and_leave_the_end_boundary_audible() {
    let span = QuietHours {
        start: "22:00".into(),
        end: "08:00".into(),
    };
    assert!(span.valid());
    for (minute, quiet) in [
        ("21:59", false),
        ("22:00", true),
        ("00:00", true),
        ("07:59", true),
        ("08:00", false),
    ] {
        assert_eq!(span.contains(minute), quiet);
    }
    assert!(!valid_time("24:00"));
    assert!(!valid_time("0:00"));
}
