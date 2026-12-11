use super::*;
use ch_db::{Db, DraftRow, HandleRow, HistoryGapRow, MessageRow, PluginRow};

fn cache() -> Db {
    let db = Db::open_in_memory().unwrap();
    ch_db::upsert_plugin(
        db.conn(),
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
    )
    .unwrap();
    for account in ["a", "b"] {
        ch_db::create_account(db.conn(), account, "fixture", None, &Default::default()).unwrap();
    }
    db
}

fn insert_group(conn: &Connection, account: &str, chat_id: &str, archived: bool) -> i64 {
    ch_db::insert_conversation(
        conn,
        &ConversationRow {
            account_id: account.into(),
            chat_id: chat_id.into(),
            kind: "group".into(),
            archived,
            last_message_at: Some(20),
            last_message_kind: Some("text".into()),
            last_message_preview: Some("Exact preview".into()),
            ..Default::default()
        },
    )
    .unwrap()
}

fn incoming(id: i64, message_id: &str, at: i64) -> MessageRow {
    MessageRow {
        conversation_id: id,
        message_id: message_id.into(),
        direction: "in".into(),
        sender_id: Some("author".into()),
        sender_title: Some("Untrusted title".into()),
        text: Some("Exact preview".into()),
        sent_at: at,
        ..Default::default()
    }
}

fn row(conn: &Connection, chat: i64) -> Value {
    cached_chat(
        conn,
        ch_db::get_conversation_by_id(conn, chat).unwrap().unwrap(),
    )
    .unwrap()
}

#[test]
fn service_previews_project_only_unique_scoped_metadata_and_scrub_raw_fallback() {
    let db = cache();
    let conn = db.conn();
    let alice = ch_db::insert_conversation(
        conn,
        &ConversationRow {
            account_id: "a".into(),
            chat_id: "same-call".into(),
            kind: "dm".into(),
            last_message_at: Some(20),
            last_message_kind: Some("service".into()),
            last_message_preview: Some("wire body".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let other = ch_db::insert_conversation(
        conn,
        &ConversationRow {
            account_id: "b".into(),
            chat_id: "same-call".into(),
            kind: "dm".into(),
            last_message_at: Some(20),
            last_message_kind: Some("action:call".into()),
            last_message_preview: Some("unproved actor".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let call: ServiceAction =
        serde_json::from_value(json!({"kind":"call","actor_id":"82","video":true,
        "missed":true,"seconds":19,"title":"does not belong to call","text":"raw-native-class"}))
        .unwrap();
    let original = MessageRow {
        conversation_id: alice,
        message_id: "20".into(),
        direction: "in".into(),
        sent_at: 20,
        sender_id: Some("82".into()),
        sender_name: Some("  Alice\n Example ".into()),
        text: Some("wire body".into()),
        action: Some(call),
        ..Default::default()
    };
    ch_db::insert_message(conn, &original).unwrap();
    ch_db::insert_message(
        conn,
        &MessageRow {
            conversation_id: other,
            sender_name: Some("Other owner".into()),
            ..original.clone()
        },
    )
    .unwrap();
    let loaded = row(conn, alice);
    assert_eq!(
        loaded["lastMessageServiceAction"],
        json!({"kind":"call","actorName":"Alice Example",
        "durationSeconds":19,"video":true,"missed":true})
    );
    assert_eq!(loaded["lastMessageKind"], "action:call");
    assert!(loaded["lastMessagePreview"].is_null());
    assert!(row(conn, other).get("lastMessageServiceAction").is_none());
    assert!(row(conn, other)["lastMessagePreview"].is_null());
    ch_db::insert_message(
        conn,
        &MessageRow {
            message_id: "21".into(),
            ..original
        },
    )
    .unwrap();
    assert!(row(conn, alice).get("lastMessageServiceAction").is_none());
    assert!(row(conn, alice)["lastMessagePreview"].is_null());
}

#[test]
fn shared_native_chat_id_and_author_do_not_cross_accounts_or_topics() {
    let db = cache();
    let conn = db.conn();
    let a = insert_group(conn, "a", "same", false);
    let b = insert_group(conn, "b", "same", true);
    ch_db::insert_message(conn, &incoming(a, "20", 20)).unwrap();
    ch_db::insert_message(
        conn,
        &MessageRow {
            topic_id: Some("topic".into()),
            ..incoming(b, "20", 20)
        },
    )
    .unwrap();
    ch_db::insert_handle(
        conn,
        &HandleRow {
            account_id: "b".into(),
            user_id: "author".into(),
            display_name: Some(" \t Bob  Smith \n".into()),
            username: Some("must_not_be_exposed".into()),
            phone: Some("private-fixture-phone".into()),
            ..Default::default()
        },
    )
    .unwrap();
    ch_db::insert_handle(
        conn,
        &HandleRow {
            account_id: "a".into(),
            user_id: "author".into(),
            username: Some("not a display name".into()),
            ..Default::default()
        },
    )
    .unwrap();
    for (chat, topic, text) in [
        (a, "", " \n Root\u{85}  draft \u{feff} "),
        (b, "topic", "Private topic draft"),
    ] {
        ch_db::set_draft(
            conn,
            &DraftRow {
                conversation_id: chat,
                topic_id: topic.into(),
                text: text.into(),
                updated_at: 1,
                entities: None,
                reply_to: None,
                ext: None,
            },
        )
        .unwrap();
    }
    let a_row = row(conn, a);
    let b_row = row(conn, b);
    assert_eq!(a_row["draftPreview"], "Root draft");
    assert!(a_row.get("lastMessageSender").is_none());
    assert_eq!(b_row["lastMessageSender"], "Bob Smith");
    assert!(b_row.get("draftPreview").is_none());
    assert!(b_row.get("lastMessageFromSelf").is_none());
    assert!(!b_row.to_string().contains("private-fixture-phone"));
    assert!(!b_row.to_string().contains("must_not_be_exposed"));
}

#[test]
fn only_original_latest_live_ordinary_group_preview_can_claim_a_sender() {
    let db = cache();
    let conn = db.conn();
    let id = insert_group(conn, "a", "group", false);
    let first = MessageRow {
        sender_name: Some("Original".into()),
        ..incoming(id, "19", 19)
    };
    let anchor = MessageRow {
        sender_name: Some("Exact sender".into()),
        ..incoming(id, "20", 20)
    };
    ch_db::insert_message(conn, &first).unwrap();
    ch_db::insert_message(conn, &anchor).unwrap();
    let older = ch_db::insert_history_gap(
        conn,
        &HistoryGapRow {
            conversation_id: id,
            after_message_id: "19".into(),
            before_message_id: Some("20".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(row(conn, id)["lastMessageSender"], "Exact sender");
    let later = ch_db::insert_history_gap(
        conn,
        &HistoryGapRow {
            conversation_id: id,
            after_message_id: "20".into(),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(row(conn, id).get("lastMessageSender").is_none());
    ch_db::delete_history_gap(conn, later).unwrap();
    ch_db::delete_history_gap(conn, older).unwrap();

    let mut chat = ch_db::get_conversation_by_id(conn, id).unwrap().unwrap();
    for (at, kind, preview) in [
        (21, "text", "Exact preview"),
        (20, "service", "Exact preview"),
        (20, "text", "Another preview"),
    ] {
        chat.last_message_at = Some(at);
        chat.last_message_kind = Some(kind.into());
        chat.last_message_preview = Some(preview.into());
        ch_db::update_conversation(conn, &chat).unwrap();
        assert_eq!(row(conn, id), super::super::chat(chat.clone()));
    }
    chat.last_message_at = Some(20);
    chat.last_message_kind = Some("text".into());
    chat.last_message_preview = Some("Exact preview".into());
    ch_db::update_conversation(conn, &chat).unwrap();
    let tie = ch_db::insert_message(conn, &incoming(id, "21", 20)).unwrap();
    assert!(row(conn, id).get("lastMessageSender").is_none());
    conn.execute("DELETE FROM message WHERE id=?1", [tie])
        .unwrap();

    ch_db::insert_message(
        conn,
        &MessageRow {
            direction: "out".into(),
            delivery: Some("sending".into()),
            ..incoming(id, "local:22", 22)
        },
    )
    .unwrap();
    chat.last_message_at = Some(22);
    ch_db::update_conversation(conn, &chat).unwrap();
    assert_eq!(row(conn, id), super::super::chat(chat.clone()));
    ch_db::insert_message(
        conn,
        &MessageRow {
            direction: "out".into(),
            ..incoming(id, "23", 23)
        },
    )
    .unwrap();
    chat.last_message_at = Some(23);
    ch_db::update_conversation(conn, &chat).unwrap();
    let own = row(conn, id);
    assert_eq!(own["lastMessageFromSelf"], true);
    assert!(own.get("lastMessageSender").is_none());
    for (kind, self_chat) in [("dm", false), ("channel", false), ("group", true)] {
        chat.kind = kind.into();
        chat.is_self_chat = self_chat;
        ch_db::update_conversation(conn, &chat).unwrap();
        assert_eq!(row(conn, id), super::super::chat(chat.clone()));
    }
}

#[test]
fn batches_preserve_caller_order_and_omit_empty_or_cleared_drafts() {
    let db = cache();
    let conn = db.conn();
    let mut chats: Vec<_> = (0..259)
        .map(|n| {
            let id = insert_group(conn, "a", &format!("room-{n}"), false);
            ch_db::get_conversation_by_id(conn, id).unwrap().unwrap()
        })
        .collect();
    chats.reverse();
    let long = format!("\n{}\t tail ", "🧩".repeat(255));
    for (chat, text) in [
        (&chats[0], long),
        (&chats[1], "\u{feff}\u{85}\n".into()),
        (&chats[258], "Last".into()),
    ] {
        ch_db::set_draft(
            conn,
            &DraftRow {
                conversation_id: chat.id,
                topic_id: String::new(),
                text,
                updated_at: 1,
                entities: None,
                reply_to: None,
                ext: None,
            },
        )
        .unwrap();
    }
    let rows = cached_chats(conn, chats.clone()).unwrap();
    assert!(
        rows.iter()
            .zip(&chats)
            .all(|(value, chat)| value["thread"]["chatId"] == chat.chat_id)
    );
    assert_eq!(rows[0]["draftPreview"], "🧩".repeat(255));
    assert!(rows[1].get("draftPreview").is_none());
    assert_eq!(rows[258]["draftPreview"], "Last");
    let untouched = super::super::chat(chats[2].clone());
    assert_eq!(
        serde_json::to_vec(&rows[2]).unwrap(),
        serde_json::to_vec(&untouched).unwrap()
    );
    assert_eq!(one_line(&"😀".repeat(300)).unwrap().chars().count(), 256);
}
