//! Draft content, freshness and identity regressions through the public ingest boundary.

mod common;

use ch_core::ingest::{Applied, Change, Ingest, IngestOptions};
use ch_db::types::DraftRow;
use common::*;
use serde_json::{Value, json};

fn add_chat(ing: &Ingest, account: &str, chat: &str) -> i64 {
    ing.apply(
        "fake",
        ev(
            "conversations.upsert",
            json!({"account_id": account, "conversations": [conv(chat, json!({}))]}),
        ),
    )
    .unwrap();
    ch_db::get_conversation(ing.db().conn(), account, chat)
        .unwrap()
        .unwrap()
        .id
}

fn change(ing: &Ingest, account: &str, chat: &str, topic: Option<&str>, draft: Value) -> Applied {
    ing.apply(
        "fake",
        ev(
            "draft.changed",
            json!({"account_id": account, "chat_id": chat, "topic_id": topic, "draft": draft}),
        ),
    )
    .unwrap()
}

fn draft(ing: &Ingest, chat: i64, topic: &str) -> DraftRow {
    ch_db::get_draft(ing.db().conn(), chat, topic)
        .unwrap()
        .unwrap()
}

fn assert_changed(applied: &Applied, topic: Option<&str>, cleared: bool) {
    assert_eq!(
        applied.changes,
        vec![Change::DraftChanged {
            chat_id: "chat".into(),
            topic_id: topic.map(str::to_owned),
            cleared,
        }],
    );
}

#[test]
fn same_text_formatting_reply_and_extension_changes_are_not_lost() {
    let ing = fake();
    let chat = add_chat(&ing, "fake", "chat");
    change(
        &ing,
        "fake",
        "chat",
        None,
        json!({
            "text": "draft",
            "entities": [{"type": "bold", "offset": 0, "length": 5}],
            "reply_to": "first",
            "ext": {"fake": {"preview": true}},
            "updated_at": "2026-01-01T10:00:00.000Z"
        }),
    );
    // Each event changes just one part of the same-text draft snapshot.
    for (second, reply, preview) in [
        (1, "first", true),
        (2, "second", true),
        (3, "second", false),
    ] {
        let updated = change(
            &ing,
            "fake",
            "chat",
            None,
            json!({
                "text": "draft",
                "entities": [],
                "reply_to": reply,
                "ext": {"fake": {"preview": preview}},
                "updated_at": format!("2026-01-01T10:00:0{second}.000Z")
            }),
        );
        assert_changed(&updated, None, false);
        let row = draft(&ing, chat, "");
        assert_eq!(row.text, "draft");
        assert_eq!(row.entities, Some(vec![]));
        assert_eq!(row.reply_to.as_deref(), Some(reply));
        assert_eq!(
            serde_json::to_value(row.ext).unwrap(),
            json!({"fake": {"preview": preview}}),
        );
    }
}

#[test]
fn newer_identical_content_advances_freshness_without_a_content_event() {
    let ing = fake();
    let chat = add_chat(&ing, "fake", "chat");
    let initial = json!({
        "text": "keep",
        "entities": [],
        "updated_at": "2026-01-01T10:00:00.000Z"
    });
    change(&ing, "fake", "chat", None, initial.clone());
    let first = draft(&ing, chat, "");
    let newer = json!({
        "text": "keep",
        "entities": [],
        "updated_at": "2026-01-01T10:00:02.000Z"
    });
    let applied = change(&ing, "fake", "chat", None, newer.clone());
    assert!(applied.changes.is_empty(), "{applied:?}");
    let fresh = draft(&ing, chat, "");
    assert!(fresh.updated_at > first.updated_at);

    let stale = change(
        &ing,
        "fake",
        "chat",
        None,
        json!({"text": "stale", "updated_at": "2026-01-01T10:00:01.000Z"}),
    );
    assert!(stale.is_noop(), "{stale:?}");
    assert_eq!(draft(&ing, chat, ""), fresh);
    let duplicate = change(&ing, "fake", "chat", None, newer);
    assert!(duplicate.changes.is_empty(), "{duplicate:?}");
    assert_eq!(draft(&ing, chat, ""), fresh);
}

#[test]
fn draft_changes_and_clears_are_scoped_to_account_chat_and_topic() {
    let ing = ingest_with_accounts(
        &[("first", "fake"), ("second", "fake")],
        IngestOptions::default(),
    );
    let first = add_chat(&ing, "first", "chat");
    let second = add_chat(&ing, "second", "chat");
    let other = add_chat(&ing, "first", "other");
    for (account, chat, topic, text) in [
        ("first", "chat", None, "main"),
        ("first", "chat", Some("topic"), "topic"),
        ("second", "chat", None, "second account"),
        ("first", "other", None, "other chat"),
    ] {
        change(&ing, account, chat, topic, json!({"text": text}));
    }
    let second_before = draft(&ing, second, "");
    let other_before = draft(&ing, other, "");
    let main_before = draft(&ing, first, "");
    let cleared = change(&ing, "first", "chat", Some("topic"), json!({"text": ""}));
    assert_changed(&cleared, Some("topic"), true);
    assert!(
        ch_db::get_draft(ing.db().conn(), first, "topic")
            .unwrap()
            .is_none()
    );
    assert_eq!(draft(&ing, first, ""), main_before);
    assert_eq!(draft(&ing, second, ""), second_before);
    assert_eq!(draft(&ing, other, ""), other_before);
    let duplicate = change(&ing, "first", "chat", Some("topic"), json!({"text": ""}));
    assert!(duplicate.changes.is_empty(), "{duplicate:?}");
}

#[test]
fn closed_draft_keeps_a_watermark_for_late_remote_echoes() {
    let ing = fake();
    let chat = add_chat(&ing, "fake", "chat");
    let first = json!({"text":"first", "updated_at":"2026-01-01T10:00:00.000Z"});
    change(&ing, "fake", "chat", None, first.clone());
    let cleared = change(
        &ing,
        "fake",
        "chat",
        None,
        json!({"text":"", "updated_at":"2026-01-01T10:00:02.000Z"}),
    );
    assert_changed(&cleared, None, true);
    assert!(change(&ing, "fake", "chat", None, first).is_noop());
    assert!(
        ch_db::get_draft(ing.db().conn(), chat, "")
            .unwrap()
            .is_none()
    );
    assert!(
        ch_db::list_drafts(ing.db().conn(), chat)
            .unwrap()
            .is_empty()
    );
    assert_changed(
        &change(
            &ing,
            "fake",
            "chat",
            None,
            json!({"text":"new", "updated_at":"2026-01-01T10:00:03.000Z"}),
        ),
        None,
        false,
    );
    assert_eq!(draft(&ing, chat, "").text, "new");
}

#[test]
fn omitted_list_draft_cannot_clear_a_local_chat_or_topic_draft() {
    let ing = fake();
    let chat = add_chat(&ing, "fake", "chat");
    for (topic, key) in [(None, ""), (Some("topic"), "topic")] {
        ing.apply_draft(
            "fake",
            "chat",
            topic,
            &ch_protocol::dto::Draft {
                text: "local unsent".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let current = draft(&ing, chat, key);
        let listed = |value| {
            let (method, mut item) = if let Some(id) = topic {
                ("topics.upsert", json!({"id":id,"chat_id":"chat","title":"fixture"}))
            } else {
                ("conversations.upsert", conv("chat", json!({})))
            };
            // Telegram's adapter omits an undated DraftMessageEmpty in list
            // snapshots. Other producers can explicitly send an empty draft.
            if let Some(draft) = value {
                item["draft"] = draft;
            }
            let params = if topic.is_some() {
                json!({"account_id":"fake","chat_id":"chat","complete":false,"topics":[item]})
            } else {
                json!({"account_id":"fake","conversations":[item]})
            };
            ing.apply("fake", ev(method, params)).unwrap()
        };
        let before = ch_db::millis_to_ts(current.updated_at - 1).unwrap();
        let after = ch_db::millis_to_ts(current.updated_at + 1).unwrap();
        for value in [None, Some(json!({"text":"","updated_at":before}))] {
            let applied = listed(value);
            assert!(
                !applied
                    .changes
                    .iter()
                    .any(|change| matches!(change, Change::DraftChanged { .. }))
            );
            assert_eq!(draft(&ing, chat, key), current);
        }
        let applied = listed(Some(json!({"text":"","updated_at":after})));
        assert!(applied.changes.contains(&Change::DraftChanged {
            chat_id: "chat".into(),
            topic_id: topic.map(str::to_owned),
            cleared: true,
        }));
        let cleared = ch_db::get_draft_snapshot(ing.db().conn(), chat, key)
            .unwrap()
            .unwrap();
        assert_eq!(cleared.updated_at, current.updated_at + 1);
        listed(None);
        assert_eq!(
            ch_db::get_draft_snapshot(ing.db().conn(), chat, key).unwrap(),
            Some(cleared)
        );
    }
}

#[test]
fn nested_draft_is_a_whole_snapshot_but_missing_parent_draft_is_preserved() {
    let ing = fake();
    let chat = add_chat(&ing, "fake", "chat");
    change(
        &ing,
        "fake",
        "chat",
        None,
        json!({
            "text": "draft",
            "entities": [{"type": "italic", "offset": 0, "length": 5}],
            "reply_to": "reply",
            "ext": {"fake": {"preview": true}},
            "updated_at": "2026-01-01T10:00:00.000Z"
        }),
    );
    let original = draft(&ing, chat, "");
    for snapshot in [
        conv("chat", json!({"title": "updated title"})),
        conv("chat", json!({"draft": null})),
    ] {
        ing.apply(
            "fake",
            ev(
                "conversations.upsert",
                json!({"account_id": "fake", "conversations": [snapshot]}),
            ),
        )
        .unwrap();
        assert_eq!(draft(&ing, chat, ""), original);
    }

    let replaced = change(
        &ing,
        "fake",
        "chat",
        None,
        json!({"text": "draft", "reply_to": null, "updated_at": "2026-01-01T10:00:01.000Z"}),
    );
    assert_changed(&replaced, None, false);
    let unknown = draft(&ing, chat, "");
    assert_eq!(unknown.entities, None, "omitted nested metadata is unknown");
    assert_eq!(
        unknown.reply_to, None,
        "null and omitted optional metadata agree",
    );
    assert_eq!(
        unknown.ext, None,
        "extension snapshot is replaced, not merged"
    );

    let duplicate = change(
        &ing,
        "fake",
        "chat",
        None,
        json!({"text": "draft", "updated_at": "2026-01-01T10:00:01.000Z"}),
    );
    assert!(duplicate.changes.is_empty(), "{duplicate:?}");
    assert_eq!(draft(&ing, chat, ""), unknown);
}

#[test]
fn undated_duplicate_preserves_timestamp_and_older_clear_is_ignored() {
    let ing = fake();
    let chat = add_chat(&ing, "fake", "chat");
    change(&ing, "fake", "chat", None, json!({"text": "keep"}));
    let before = draft(&ing, chat, "");
    let duplicate = change(&ing, "fake", "chat", None, json!({"text": "keep"}));
    assert!(duplicate.changes.is_empty(), "{duplicate:?}");
    assert_eq!(draft(&ing, chat, ""), before);

    let stale_clear = change(
        &ing,
        "fake",
        "chat",
        None,
        json!({"text": "", "updated_at": "2020-01-01T00:00:00.000Z"}),
    );
    assert!(stale_clear.is_noop(), "{stale_clear:?}");
    assert_eq!(draft(&ing, chat, ""), before);
}
