use super::*;
use ch_db::{ConversationRow, Db, PluginRow};

fn cache() -> Db {
    let db = Db::open_in_memory().unwrap();
    for (account, plugin) in [("a", "telegram"), ("b", "max")] {
        ch_db::upsert_plugin(
            db.conn(),
            &PluginRow {
                plugin_id: plugin.into(),
                name: plugin.into(),
                version: "0.1.0".into(),
                api_version: "1.18.0".into(),
                install_dir: None,
                brand_color: None,
                icon_path: None,
                manifest_json: None,
                enabled: false,
                installed: false,
                first_seen_at: 0,
                last_seen_at: 0,
            },
        )
        .unwrap();
        ch_db::create_account(db.conn(), account, plugin, None, &Default::default()).unwrap();
    }
    for (owner, id) in [("", "saved"), ("", "later"), ("a", "saved")] {
        ch_db::upsert_folder(
            db.conn(),
            &FolderRow {
                account_id: owner.into(),
                folder_id: id.into(),
                title: id.into(),
                ..Default::default()
            },
        )
        .unwrap();
    }
    db
}

fn add_chat(conn: &Connection, account: &str, chat: &str, gone: bool) {
    ch_db::insert_conversation(
        conn,
        &ConversationRow {
            account_id: account.into(),
            chat_id: chat.into(),
            kind: "dm".into(),
            archived: account == "b",
            is_gone: gone,
            last_message_at: Some(50),
            title: Some(format!("Room {chat}")),
            ..Default::default()
        },
    )
    .unwrap();
    ch_db::set_folder_chat(conn, "", "saved", account, chat, true).unwrap();
}

fn edit(id: Option<&str>, title: &str) -> Edit {
    Edit {
        id: id.map(str::to_owned),
        title: title.into(),
    }
}

#[test]
fn local_membership_frames_preserve_remote_review_authority() {
    let request = json!({"method":"setLocalFolderMembership","params":{
        "thread":{"accountId":"a","chatId":"same","topicId":null},
        "folderId":"saved","revision":"a".repeat(64),"member":true,
    }});
    let socket = json!({"id":"local","request":request}).to_string();
    assert!(crate::wire::local_folders_raw(&socket));
    for raw in [socket, request.to_string()] {
        assert_eq!(crate::wire::account_sign_out_raw_scope(&raw), None);
        assert_eq!(crate::wire::pinned_order_raw_scope(&raw), None);
    }
    let duplicate = r#"{"id":"local","request":{"method":"signOutAccount","method":"listLocalFolders","params":{}}}"#;
    assert!(!crate::wire::local_folders_raw(duplicate));
}

#[test]
fn definitions_compare_and_swap_preserves_membership_and_other_account_folders() {
    let db = cache();
    let conn = db.conn();
    add_chat(conn, "a", "same", false);
    add_chat(conn, "b", "same", false);
    ch_db::set_folder_chat(conn, "a", "saved", "a", "same", true).unwrap();
    let before = Definitions::read(conn).unwrap();
    let tx = conn.unchecked_transaction().unwrap();
    let invalid = vec![edit(Some("saved"), "first"), edit(Some("saved"), "second")];
    assert!(matches!(
        save_definitions(&tx, &before.revision, invalid),
        Err(Failure::Invalid)
    ));
    assert_eq!(Definitions::read(&tx).unwrap().view(), before.view());
    let (saved, changed) = save_definitions(
        &tx,
        &before.revision,
        vec![
            edit(Some("later"), "First"),
            edit(Some("saved"), "Renamed"),
            edit(None, "New"),
        ],
    )
    .unwrap();
    tx.commit().unwrap();
    assert!(changed);
    assert_eq!(saved["folders"][0]["id"], "later");
    assert_eq!(saved["folders"][1], json!({"id":"saved","title":"Renamed"}));
    assert!(
        saved["folders"][2]["id"]
            .as_str()
            .is_some_and(|id| id.len() == 32)
    );
    assert_eq!(ch_db::folder_members(conn, "", "saved").unwrap().len(), 2);
    assert!(matches!(
        save_definitions(conn, &before.revision, vec![]),
        Err(Failure::Conflict)
    ));
    let tx = conn.unchecked_transaction().unwrap();
    save_definitions(
        &tx,
        saved["revision"].as_str().unwrap(),
        vec![edit(Some("later"), "First")],
    )
    .unwrap();
    tx.commit().unwrap();
    assert!(ch_db::folder_members(conn, "", "saved").unwrap().is_empty());
    assert_eq!(
        ch_db::folder_members(conn, "a", "saved").unwrap(),
        [("a".to_owned(), "same".to_owned())]
    );
}

#[test]
fn folder_pages_keep_both_original_threads_and_bind_cursor_to_membership_and_query() {
    let db = cache();
    let conn = db.conn();
    add_chat(conn, "a", "same", false);
    add_chat(conn, "b", "same", false);
    add_chat(conn, "b", "gone", true);
    let same = folder_chats(conn, "saved", "ROOM SAME", None).unwrap();
    let rows = same["items"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0]["thread"],
        json!({"accountId":"b","chatId":"same","topicId":null})
    );
    assert_eq!(
        rows[1]["thread"],
        json!({"accountId":"a","chatId":"same","topicId":null})
    );
    assert_eq!(
        folder_chats(conn, "saved", "gone", None).unwrap()["items"],
        json!([])
    );

    for n in 0..PAGE {
        add_chat(conn, "a", &format!("extra-{n}"), false);
    }
    let first = folder_chats(conn, "saved", "", None).unwrap();
    let cursor = first["nextCursor"].as_str().unwrap();
    assert_eq!(first["items"].as_array().unwrap().len(), PAGE);
    let next = folder_chats(conn, "saved", "", Some(Cursor::parse(cursor).unwrap())).unwrap();
    assert_eq!(next["items"], same["items"]);
    assert_eq!(next["nextCursor"], Value::Null);
    assert!(matches!(
        folder_chats(conn, "saved", "room", Some(Cursor::parse(cursor).unwrap())),
        Err(Failure::Conflict)
    ));

    let thread = Thread {
        account_id: "a".into(),
        chat_id: "same".into(),
        topic_id: None,
    };
    let definitions = Definitions::read(conn).unwrap();
    let before = membership(conn, &thread, &definitions).unwrap();
    let tx = conn.unchecked_transaction().unwrap();
    ch_db::set_folder_chat(&tx, "", "saved", "a", "same", false).unwrap();
    changed_epoch(&tx, MEMBERSHIP_EPOCH).unwrap();
    tx.commit().unwrap();
    let after = membership(conn, &thread, &definitions).unwrap();
    assert_ne!(before.0, after.0);
    assert!(after.1.is_empty());
    assert!(matches!(
        folder_chats(conn, "saved", "", Some(Cursor::parse(cursor).unwrap())),
        Err(Failure::Conflict)
    ));
}
