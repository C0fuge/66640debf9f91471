//! Synthetic schema16 regressions. No account process, network, or real data.
use ch_db::*;
use ch_protocol::dto::{Reaction, ReactionKey};

fn setup(path: &std::path::Path) -> (Db, i64) {
    let db = Db::open(path).unwrap();
    upsert_plugin(
        db.conn(),
        &PluginRow {
            plugin_id: "synthetic".into(),
            name: "Synthetic".into(),
            version: "0.0.1".into(),
            api_version: "1.11.0".into(),
            install_dir: None,
            brand_color: None,
            icon_path: None,
            manifest_json: None,
            enabled: true,
            installed: true,
            first_seen_at: 1,
            last_seen_at: 1,
        },
    )
    .unwrap();
    create_account(db.conn(), "acc", "synthetic", None, &Default::default()).unwrap();
    let conv = insert_conversation(
        db.conn(),
        &ConversationRow {
            account_id: "acc".into(),
            chat_id: "42".into(),
            kind: "dm".into(),
            created_at: 1,
            updated_at: 1,
            ..Default::default()
        },
    )
    .unwrap();
    (db, conv)
}
fn row(conv: i64, id: &str) -> MessageRow {
    MessageRow {
        conversation_id: conv,
        message_id: id.into(),
        direction: "in".into(),
        sent_at: id.parse().unwrap_or(1),
        text: Some(format!("needle{id}")),
        created_at: 1,
        updated_at: 1,
        ..Default::default()
    }
}
fn clear(db: &Db, conv: i64, boundary: i32) -> Vec<String> {
    let old = history_generation(db.conn(), conv).unwrap();
    let tx = db.transaction().unwrap();
    let removed = clear_history_in_transaction(&tx, &old, boundary).unwrap();
    tx.commit().unwrap();
    removed
}

#[test]
fn restart_watermark_suppresses_stale_ordinary_but_keeps_later_and_scheduled() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("synthetic.db");
    let (db, conv) = setup(&path);
    for id in ["1", "2", "3", "4"] {
        insert_message(db.conn(), &row(conv, id)).unwrap();
    }
    let mut scheduled = row(conv, "2");
    scheduled.message_id = "5".into();
    scheduled.is_scheduled = true;
    insert_message(db.conn(), &scheduled).unwrap();
    assert_eq!(clear(&db, conv, 3), vec!["1", "2", "3"]);
    let original = history_generation(db.conn(), conv).unwrap();
    assert_eq!(original.watermark, 3);
    assert_eq!(original.generation, 1);
    assert!(get_history_state(db.conn(), conv, "").unwrap().is_none());
    drop(db);
    let db = Db::open(&path).unwrap();
    assert_eq!(history_generation(db.conn(), conv).unwrap(), original);
    assert!(history_message_suppressed(db.conn(), conv, "3", false).unwrap());
    assert!(!history_message_suppressed(db.conn(), conv, "4", false).unwrap());
    assert!(!history_message_suppressed(db.conn(), conv, "2", true).unwrap());
    assert!(!history_message_suppressed(db.conn(), conv, "local:receipt", false).unwrap());
    assert!(insert_message(db.conn(), &row(conv, "2")).is_err());
    assert!(insert_message(db.conn(), &row(conv, "02")).is_err());
    assert!(insert_message(db.conn(), &row(conv, "2147483648")).is_err());
    assert!(get_message(db.conn(), conv, "4").unwrap().is_some());
    assert!(
        get_message(db.conn(), conv, "5")
            .unwrap()
            .unwrap()
            .is_scheduled
    );
    clear(&db, conv, 2);
    let next = history_generation(db.conn(), conv).unwrap();
    assert_eq!(next.watermark, 3);
    assert_eq!(next.generation, 2);
}

#[test]
fn transaction_failure_rolls_back_watermark_rows_versions_reactions_fts_and_gaps() {
    let temp = tempfile::tempdir().unwrap();
    let (db, conv) = setup(&temp.path().join("synthetic.db"));
    let message = row(conv, "1");
    let id = insert_message(db.conn(), &message).unwrap();
    insert_message_version(db.conn(), &MessageRow { id, ..message }, 2).unwrap();
    set_reactions(
        db.conn(),
        id,
        &[Reaction {
            key: ReactionKey::Emoji { emoji: "x".into() },
            count: 1,
            mine: false,
            my_count: None,
        }],
    )
    .unwrap();
    set_history_state(
        db.conn(),
        &HistoryStateRow {
            conversation_id: conv,
            older_cursor: Some("old".into()),
            reached_start: true,
            ..Default::default()
        },
    )
    .unwrap();
    insert_history_gap(
        db.conn(),
        &HistoryGapRow {
            conversation_id: conv,
            after_message_id: "1".into(),
            cursor: Some("gap".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let old = history_generation(db.conn(), conv).unwrap();
    db.conn().execute_batch("CREATE TEMP TRIGGER fail_clear BEFORE UPDATE OF watermark ON conversation_clear_state BEGIN SELECT RAISE(ABORT,'synthetic failure'); END").unwrap();
    {
        let tx = db.transaction().unwrap();
        assert!(clear_history_in_transaction(&tx, &old, 1).is_err());
    }
    assert_eq!(history_generation(db.conn(), conv).unwrap(), old);
    assert!(get_message(db.conn(), conv, "1").unwrap().is_some());
    assert_eq!(list_message_versions(db.conn(), id).unwrap().len(), 1);
    assert_eq!(list_reactions(db.conn(), id).unwrap().len(), 1);
    assert_eq!(
        db.conn()
            .query_row(
                "SELECT count(*) FROM message_fts WHERE message_fts MATCH 'needle1'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
    assert_eq!(
        get_history_state(db.conn(), conv, "")
            .unwrap()
            .unwrap()
            .older_cursor
            .as_deref(),
        Some("old")
    );
    assert_eq!(
        db.conn()
            .query_row(
                "SELECT count(*) FROM history_gap WHERE conversation_id=?1",
                [conv],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
    db.conn().execute_batch("DROP TRIGGER fail_clear").unwrap();
    clear(&db, conv, 1);
    assert!(list_message_versions(db.conn(), id).unwrap().is_empty());
    assert!(list_reactions(db.conn(), id).unwrap().is_empty());
    assert_eq!(
        db.conn()
            .query_row(
                "SELECT count(*) FROM message_fts WHERE message_fts MATCH 'needle1'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    assert_eq!(
        db.conn()
            .query_row(
                "SELECT count(*) FROM history_gap WHERE conversation_id=?1",
                [conv],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
}

#[test]
fn equal_conversation_replacement_has_new_incarnation_and_no_old_watermark_or_authority() {
    let temp = tempfile::tempdir().unwrap();
    let (db, conv) = setup(&temp.path().join("synthetic.db"));
    insert_message(db.conn(), &row(conv, "1")).unwrap();
    clear(&db, conv, 1);
    let old = history_generation(db.conn(), conv).unwrap();
    let original = get_conversation_by_id(db.conn(), conv).unwrap().unwrap();
    delete_conversation(db.conn(), conv).unwrap();
    let replacement = insert_conversation(db.conn(), &original).unwrap();
    assert_eq!(replacement, conv);
    let new = history_generation(db.conn(), conv).unwrap();
    assert_ne!(old.incarnation, new.incarnation);
    assert_eq!(new.watermark, 0);
    assert_eq!(new.generation, 0);
    assert!(check_history_generation(db.conn(), &old).is_err());
    let tx = db.transaction().unwrap();
    assert!(clear_history_in_transaction(&tx, &old, 1).is_err());
    drop(tx);
    insert_message(db.conn(), &row(conv, "1")).unwrap();
}

#[test]
fn preflight_refuses_noncanonical_topic_queued_unknown_and_sticker_work_without_mutation() {
    let temp = tempfile::tempdir().unwrap();
    let (db, conv) = setup(&temp.path().join("synthetic.db"));
    let bad = insert_message(db.conn(), &row(conv, "001")).unwrap();
    assert!(history_clear_preflight(db.conn(), conv).is_err());
    delete_message(db.conn(), bad).unwrap();
    let mut topic = row(conv, "1");
    topic.topic_id = Some("7".into());
    let id = insert_message(db.conn(), &topic).unwrap();
    assert!(history_clear_preflight(db.conn(), conv).is_err());
    delete_message(db.conn(), id).unwrap();
    let id = insert_outbox(
        db.conn(),
        &OutboxRow {
            account_id: "acc".into(),
            chat_id: "42".into(),
            client_id: "ordinary".into(),
            kind: "send_text".into(),
            method: "messages.send".into(),
            state: "queued".into(),
            params: serde_json::json!({}),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(history_clear_preflight(db.conn(), conv).is_err());
    db.conn()
        .execute(
            "UPDATE outbox SET state='failed',last_error_json=?2 WHERE id=?1",
            rusqlite::params![id, "{\"data\":{\"reason\":\"outcome_unknown\"}} "],
        )
        .unwrap();
    assert!(history_clear_preflight(db.conn(), conv).is_err());
    assert_eq!(history_generation(db.conn(), conv).unwrap().watermark, 0);
    assert!(get_outbox(db.conn(), id).unwrap().is_some());
    db.conn()
        .execute("UPDATE outbox SET state='sent' WHERE id=?1", [id])
        .unwrap();
    assert!(history_clear_preflight(db.conn(), conv).is_ok());
    insert_sticker_send(
        db.conn(),
        &StickerSendRow {
            id: "a".repeat(32),
            account_id: "acc".into(),
            request_key: "sticker".into(),
            proof_hash: vec![0; 32],
            intent_hash: vec![1; 32],
            plugin_id: "synthetic".into(),
            account_created_at: 1,
            target_json:
                r#"{"chat":{"id":1,"birth":1,"remote":"42"},"kind":"dm","topic":null,"reply":null}"#
                    .into(),
            phase: "unknown".into(),
            message_id: None,
            error_code: Some("outcomeUnknown".into()),
            created_at: 1,
            updated_at: 1,
        },
    )
    .unwrap();
    assert!(history_clear_preflight(db.conn(), conv).is_err());
    transition_sticker_send(db.conn(), &"a".repeat(32), "queued", "sending", None, None).unwrap();
    transition_sticker_send(
        db.conn(),
        &"a".repeat(32),
        "sending",
        "unknown",
        None,
        Some("outcomeUnknown"),
    )
    .unwrap();
    assert!(history_clear_preflight(db.conn(), conv).is_err());
}

#[test]
fn hard_clear_uses_reference_delete_accounting_retains_files_and_send_receipts() {
    let temp = tempfile::tempdir().unwrap();
    let (db, conv) = setup(&temp.path().join("synthetic.db"));
    let path = temp.path().join("download.bin");
    std::fs::write(&path, b"synthetic retained bytes").unwrap();
    let path = path.to_str().unwrap();
    let mut m = row(conv, "1");
    m.media = Some(
        serde_json::from_value(
            serde_json::json!({"kind":"document","path":path,"has_spoiler":false}),
        )
        .unwrap(),
    );
    let id = insert_message(db.conn(), &m).unwrap();
    insert_message_version(db.conn(), &MessageRow { id, ..m }, 2).unwrap();
    upsert_media_file(
        db.conn(),
        &MediaFileRow {
            path: path.into(),
            account_id: "acc".into(),
            kind: "full".into(),
            message_id: Some(id),
            media_kind: Some("document".into()),
            bytes: Some(24),
            created_at: 1,
            last_access_at: 1,
        },
    )
    .unwrap();
    let refs:i64=db.conn().query_row("SELECT count(*) FROM managed_ref_row WHERE consumer_kind IN ('message','message_version')",[],|r|r.get(0)).unwrap();
    assert!(refs > 0);
    let clock: i64 = db
        .conn()
        .query_row(
            "SELECT revision FROM managed_ref_clock WHERE singleton=1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let outbox = insert_outbox(
        db.conn(),
        &OutboxRow {
            account_id: "acc".into(),
            chat_id: "42".into(),
            client_id: "retained-send".into(),
            kind: "send_text".into(),
            method: "messages.send".into(),
            params: serde_json::json!({}),
            echo_message_id: Some(id),
            ..Default::default()
        },
    )
    .unwrap();
    // insert_outbox always enqueues. Retain the unresolved-work veto, then
    // record the real successful-send transition before testing receipt retention.
    assert_eq!(get_outbox(db.conn(), outbox).unwrap().unwrap().state, "queued");
    assert!(history_clear_preflight(db.conn(), conv).is_err());
    assert!(set_outbox_sent(db.conn(), outbox, &["1".into()]).unwrap());
    assert!(history_clear_preflight(db.conn(), conv).is_ok());
    clear(&db, conv, 1);
    assert!(std::path::Path::new(path).is_file());
    let receipt = get_outbox(db.conn(), outbox).unwrap().unwrap();
    assert_eq!(receipt.state, "sent");
    assert_eq!(receipt.result_message_ids, Some(vec!["1".to_owned()]));
    let reference_count:i64=db.conn().query_row("SELECT count(*) FROM managed_ref_row WHERE consumer_kind IN ('message','message_version')",[],|r|r.get(0)).unwrap();
    assert_eq!(reference_count, 0);
    let after: i64 = db
        .conn()
        .query_row(
            "SELECT revision FROM managed_ref_clock WHERE singleton=1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(after > clock);
    assert_eq!(
        db.conn()
            .query_row(
                "SELECT message_id FROM media_file WHERE path=?1",
                [path],
                |r| r.get::<_, Option<i64>>(0)
            )
            .unwrap(),
        None
    );
}

#[test]
fn deferred_commit_failure_rolls_back_advanced_generation_and_never_licenses_replay() {
    let temp = tempfile::tempdir().unwrap();
    let (db, conv) = setup(&temp.path().join("synthetic.db"));
    insert_message(db.conn(), &row(conv, "1")).unwrap();
    let original = history_generation(db.conn(), conv).unwrap();
    db.conn().execute_batch("CREATE TABLE clear_commit_fault(owner TEXT REFERENCES account(account_id) DEFERRABLE INITIALLY DEFERRED);
        CREATE TEMP TRIGGER fail_clear_commit AFTER UPDATE OF watermark ON conversation_clear_state
        BEGIN INSERT INTO clear_commit_fault VALUES('absent-owner'); END;").unwrap();
    {
        let tx = db.transaction().unwrap();
        clear_history_in_transaction(&tx, &original, 1).unwrap();
        assert_eq!(history_generation(&tx, conv).unwrap().generation, 1);
        assert!(get_message(&tx, conv, "1").unwrap().is_none());
        assert!(tx.commit().is_err());
    }
    assert_eq!(history_generation(db.conn(), conv).unwrap(), original);
    assert!(get_message(db.conn(), conv, "1").unwrap().is_some());
    assert_eq!(
        db.conn()
            .query_row("SELECT count(*) FROM clear_commit_fault", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}
