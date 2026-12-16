use std::collections::BTreeSet;

use ch_db::{
    Millis, Transaction,
    types::{AccountRow, ConversationRow, MessageRow, PresenceLogRow},
};
use ch_protocol::{
    Event,
    common::is_valid_id,
    dto::{Conversation, ConversationKind, OnlineState, OnlineStatus, PresenceAction},
    events::{PresenceEvent, ReadOutboxEvent},
};
use rusqlite::Connection;
use tokio_util::sync::CancellationToken;

use super::{Applied, Change, Ingest, IngestError};

pub(crate) fn is_live(event: &Event) -> bool {
    match event {
        Event::MessagesUpsert(e) => e.live,
        Event::MessageEdited(e) => e.live,
        Event::ReadOutbox(e) => e.live && e.topic_id.is_none(),
        Event::Presence(e) => e.live,
        _ => false,
    }
}

pub(super) struct Observation {
    account: AccountRow,
    ready: Vec<PresenceLogRow>,
    status: Option<(String, OnlineStatus)>,
    reader: Option<String>,
}

pub(super) struct ReadFrontier {
    conversation_id: i64,
    user_id: String,
    max_id: i32,
    observed_advance: bool,
}

pub(super) fn prepare(
    conn: &Connection,
    event: &Event,
    receipt: Option<&ReadFrontier>,
    now: Millis,
) -> ch_db::Result<Option<Observation>> {
    if !is_live(event) {
        return Ok(None);
    }
    let Some(account) = ch_db::get_account(conn, event.account_id())?
        .filter(|account| account.me_user_id.as_deref().is_some_and(usable_id))
    else {
        return Ok(None);
    };
    let mut observation = Observation {
        account,
        ready: Vec::new(),
        status: None,
        reader: None,
    };
    match event {
        Event::Presence(e) => {
            if let Some(status) = &e.online
                && status.state.is_known()
                && observation.is_other_user(&e.user_id)
            {
                let previous =
                    ch_db::get_handle(conn, &observation.account.account_id, &e.user_id)?
                        .and_then(|handle| handle.status);
                if previous.as_ref() != Some(status) {
                    observation.status = Some((e.user_id.clone(), status.clone()));
                    if status.state == OnlineState::Online
                        && status.until.is_none_or(|until| until.unix_millis() > now)
                    {
                        observation.note(&e.user_id, None, "online", now, now);
                    }
                    if status.state == OnlineState::Offline
                        && let Some(at) = status.last_seen_at
                    {
                        observation.note(
                            &e.user_id,
                            None,
                            "offline_was_online",
                            at.unix_millis(),
                            now,
                        );
                    }
                }
            }
            if e.action
                .as_ref()
                .is_some_and(|action| action.is_known() && *action != PresenceAction::Cancel)
                && let Some(expires_at) = e.expires_at.map(|time| time.unix_millis())
                && expires_at > now
                && expires_at <= now + 6_000
                && observation.is_other_user(&e.user_id)
                && let Some(chat_id) = typing_chat(conn, e)?
            {
                observation.note(&e.user_id, Some(chat_id), "typing", expires_at - 6_000, now);
            }
        }
        Event::ReadOutbox(e) => {
            if let Some(receipt) = receipt.filter(|receipt| receipt.observed_advance)
                && ch_db::get_message(conn, receipt.conversation_id, &e.max_message_id)?
                    .is_some_and(|message| {
                        visible_message(&message)
                            && message.direction == "out"
                            && !matches!(
                                message.delivery.as_deref(),
                                Some("read" | "sending" | "failed")
                            )
                    })
            {
                observation.reader = Some(receipt.user_id.clone());
            }
        }
        _ => {}
    }
    Ok(Some(observation))
}

impl Observation {
    pub(super) fn record(
        mut self,
        ingest: &Ingest,
        tx: &mut Transaction<'_>,
        run: &CancellationToken,
        now: Millis,
        applied: &mut Applied,
    ) -> Result<(), IngestError> {
        if run.is_cancelled() {
            return Ok(());
        }
        let reader = self.reader.take();
        for change in &applied.changes {
            match change {
                Change::MessagesUpserted {
                    chat_id, created, ..
                } if applied.event == "messages.upsert" => {
                    if let Some(chat) = ch_db::get_conversation(tx, &applied.account_id, chat_id)?
                        .filter(|chat| !chat.is_gone && !chat.is_self_chat)
                    {
                        for id in created {
                            if let Some(message) = ch_db::get_message(tx, chat.id, id)?
                                .filter(|message| inbound(message) && !message.edited)
                                && let Some(sender) = message.sender_id.as_deref()
                                && chat_actor(tx, &chat, sender)?
                            {
                                self.note(sender, Some(chat_id), "message", message.sent_at, now);
                            }
                        }
                    }
                }
                Change::MessageEdited {
                    chat_id,
                    message_id,
                    ..
                } if applied.event == "message.edited" => {
                    if let Some((chat, peer)) = dm(tx, &applied.account_id, chat_id)?
                        && let Some(message) = ch_db::get_message(tx, chat.id, message_id)?
                        && inbound(&message)
                        && message.sender_id.as_deref() == Some(&peer)
                    {
                        self.note(
                            &peer,
                            Some(chat_id),
                            "edit",
                            message.edited_at.unwrap_or(now),
                            now,
                        );
                    }
                }
                Change::ReadOutbox {
                    chat_id,
                    topic_id: None,
                    marked_read,
                    ..
                } if applied.event == "read.outbox" && *marked_read > 0 => {
                    if let Some(reader) = reader.as_deref() {
                        self.note(reader, Some(chat_id), "read", now, now);
                    }
                }
                _ => {}
            }
        }
        if (self.ready.is_empty() && self.status.is_none()) || run.is_cancelled() {
            return Ok(());
        }
        let savepoint = tx.savepoint()?;
        let mut changed = BTreeSet::new();
        if let Some((user_id, status)) = &self.status {
            let handle =
                ingest.handle_or_stub(&savepoint, &self.account.account_id, user_id, now)?;
            ch_db::set_handle_status(&savepoint, handle.id, status, now)?;
        }
        for sighting in self.ready {
            if ch_db::record_local_activity(&savepoint, &sighting)? {
                changed.insert(sighting.user_id);
            }
        }
        if !run.is_cancelled() {
            savepoint.commit()?;
            if let Some((user_id, status)) = self.status {
                applied.changes.push(Change::Presence {
                    user_id,
                    chat_id: None,
                    topic_id: None,
                    online: Some(status),
                    action: None,
                    expires_at: None,
                    actor: None,
                });
            }
            applied.changes.extend(
                changed
                    .into_iter()
                    .map(|user_id| Change::LocalActivity { user_id }),
            );
        }
        Ok(())
    }

    fn is_other_user(&self, user: &str) -> bool {
        usable_id(user) && self.account.me_user_id.as_deref() != Some(user)
    }

    fn note(&mut self, user: &str, chat: Option<&str>, kind: &str, at: Millis, now: Millis) {
        if self.is_other_user(user) && (1..=now).contains(&at) {
            self.ready.push(PresenceLogRow {
                account_id: self.account.account_id.clone(),
                user_id: user.into(),
                chat_id: chat.map(str::to_owned),
                at,
                kind: kind.into(),
                ..Default::default()
            });
        }
    }
}

fn typing_chat<'a>(conn: &Connection, event: &'a PresenceEvent) -> ch_db::Result<Option<&'a str>> {
    let Some(chat_id) = event.chat_id.as_deref().filter(|id| usable_id(id)) else {
        return Ok(None);
    };
    let Some(chat) = ch_db::get_conversation(conn, &event.account_id, chat_id)?
        .filter(|chat| !chat.is_gone && !chat.is_self_chat)
    else {
        return Ok(None);
    };
    if let Some(topic_id) = event.topic_id.as_deref()
        && (chat.kind != "group"
            || chat.is_forum != Some(true)
            || !usable_id(topic_id)
            || ch_db::get_topic(conn, chat.id, topic_id)?
                .is_none_or(|topic| topic.is_gone || topic.hidden))
    {
        return Ok(None);
    }
    Ok(chat_actor(conn, &chat, &event.user_id)?.then_some(chat_id))
}

fn chat_actor(conn: &Connection, chat: &ConversationRow, user_id: &str) -> ch_db::Result<bool> {
    match chat.kind.as_str() {
        "dm" => Ok(chat.peer_user_id.as_deref() == Some(user_id)),
        "group"
            if user_id
                .parse::<i64>()
                .is_ok_and(|id| id > 0 && id.to_string() == user_id) =>
        {
            // Presence can create bare handles. A recognized contact comes from independent identity ingest.
            Ok(
                ch_db::get_handle(conn, &chat.account_id, user_id)?.is_some_and(|handle| {
                    handle.person_id.is_some() && handle.is_deleted != Some(true)
                }),
            )
        }
        _ => Ok(false),
    }
}

pub(super) fn read_frontier(
    conn: &Connection,
    plugin_id: &str,
    event: &ReadOutboxEvent,
) -> ch_db::Result<Option<ReadFrontier>> {
    // Ordering is only established for Telegram's canonical native DM message IDs.
    if plugin_id != "telegram" || event.topic_id.is_some() {
        return Ok(None);
    }
    let Some(next) = ch_db::canonical_history_id(&event.max_message_id) else {
        return Ok(None);
    };
    let Some((chat, user_id)) = dm(conn, &event.account_id, &event.chat_id)? else {
        return Ok(None);
    };
    if !native_dm_peer(conn, &chat, &user_id)? {
        return Ok(None);
    }
    let prior = chat
        .read_outbox_max_id
        .as_deref()
        .and_then(native_read_marker)
        .max(ch_db::local_activity_read_frontier(
            conn, chat.id, &user_id,
        )?);
    Ok(Some(ReadFrontier {
        conversation_id: chat.id,
        user_id,
        max_id: next.max(prior.unwrap_or(0)),
        observed_advance: prior.is_some_and(|prior| next > prior),
    }))
}

impl ReadFrontier {
    // Ordinary receipt metadata survives opt-out and Clear. A sighting needs separate live evidence.
    pub(super) fn remember(&self, conn: &Connection) -> ch_db::Result<()> {
        ch_db::advance_local_activity_read_frontier(
            conn,
            self.conversation_id,
            &self.user_id,
            self.max_id,
        )
    }
}

pub(super) fn remember_dialog_receipt(
    conn: &Connection,
    account_id: &str,
    dialog: &Conversation,
    previous_max: Option<i32>,
) -> ch_db::Result<()> {
    if dialog.kind == ConversationKind::Dm
        && let Some(max_id) = dialog
            .read_outbox_max_id
            .as_deref()
            .and_then(native_read_marker)
            .map(|id| id.max(previous_max.unwrap_or(0)))
            .filter(|id| *id > 0)
        && let Some((chat, peer)) = dm(conn, account_id, &dialog.id)?
        && native_dm_peer(conn, &chat, &peer)?
    {
        ch_db::advance_local_activity_read_frontier(conn, chat.id, &peer, max_id)?;
    }
    Ok(())
}

fn native_read_marker(id: &str) -> Option<i32> {
    if id == "0" {
        Some(0)
    } else {
        ch_db::canonical_history_id(id)
    }
}

fn native_dm_peer(conn: &Connection, chat: &ConversationRow, peer: &str) -> ch_db::Result<bool> {
    if chat.chat_id != peer
        || !peer
            .parse::<i64>()
            .is_ok_and(|id| id > 0 && id.to_string() == peer)
    {
        return Ok(false);
    }
    Ok(
        ch_db::get_account(conn, &chat.account_id)?.is_some_and(|account| {
            account.plugin_id == "telegram"
                && account
                    .me_user_id
                    .as_deref()
                    .is_some_and(|own| usable_id(own) && own != peer)
        }),
    )
}

fn dm(
    conn: &Connection,
    account_id: &str,
    chat_id: &str,
) -> ch_db::Result<Option<(ConversationRow, String)>> {
    Ok(ch_db::get_conversation(conn, account_id, chat_id)?
        .filter(|chat| chat.kind == "dm" && !chat.is_gone && !chat.is_self_chat)
        .and_then(|chat| chat.peer_user_id.clone().map(|peer| (chat, peer))))
}

fn inbound(message: &MessageRow) -> bool {
    visible_message(message) && message.direction == "in" && message.action.is_none()
}

fn visible_message(message: &MessageRow) -> bool {
    usable_id(&message.message_id) && !message.is_scheduled && !message.is_deleted()
}

fn usable_id(id: &str) -> bool {
    is_valid_id(id) && !id.starts_with("local:")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest::{Ingest, IngestOptions};
    use ch_db::{Db, PluginRow, now_millis};
    use ch_protocol::Timestamp;
    use serde_json::{Value, json};

    fn setup() -> Ingest {
        let db = Db::open_in_memory().unwrap();
        let now = now_millis();
        ch_db::upsert_plugin(
            db.conn(),
            &PluginRow {
                plugin_id: "telegram".into(),
                name: "Synthetic fixture".into(),
                version: "0.0.1".into(),
                api_version: "1.0.0".into(),
                install_dir: None,
                brand_color: None,
                icon_path: None,
                manifest_json: None,
                enabled: true,
                installed: true,
                first_seen_at: now,
                last_seen_at: now,
            },
        )
        .unwrap();
        for account in ["first", "second"] {
            ch_db::create_account(db.conn(), account, "telegram", None, &Default::default())
                .unwrap();
            ch_db::set_account_me(db.conn(), account, "self").unwrap();
        }
        Ingest::new(
            db,
            IngestOptions {
                local_activity_enabled: Some(|conn| {
                    matches!(
                        ch_db::get_setting::<bool>(conn, "synthetic.track.activity"),
                        Ok(Some(true))
                    )
                }),
                ..IngestOptions::default()
            },
        )
    }

    fn event(name: &str, body: Value) -> Event {
        Event::from_params(name, body).unwrap().unwrap()
    }

    fn apply(ingest: &Ingest, event: Event, run: &CancellationToken) -> Applied {
        ingest
            .apply_with_owner("telegram", event, None, None, Some(run), |_, _| ())
            .unwrap()
            .0
    }

    #[test]
    fn activity_requires_opt_in_live_source_and_current_run() {
        let ingest = setup();
        let db = ingest.db().conn();
        let run = CancellationToken::new();
        let online = |user, live| {
            event(
                "presence",
                json!({
                    "account_id":"first","user_id":user,"online":{"state":"online"},"live":live
                }),
            )
        };
        apply(&ingest, online("disabled", true), &run);
        assert!(
            ch_db::list_presence_log(db, "first", "disabled", 10)
                .unwrap()
                .is_empty()
        );
        ch_db::set_setting(db, "synthetic.track.activity", &true).unwrap();
        apply(&ingest, online("history", false), &run);
        apply(&ingest, online("self", true), &run);
        let stale = CancellationToken::new();
        stale.cancel();
        apply(&ingest, online("stale", true), &stale);
        ingest.apply("telegram", online("unowned", true)).unwrap();
        for ignored in ["history", "self", "stale", "unowned"] {
            assert!(
                ch_db::list_presence_log(db, "first", ignored, 10)
                    .unwrap()
                    .is_empty(),
                "{ignored}"
            );
        }
        let applied = apply(&ingest, online("peer", true), &run);
        assert!(applied.changes.contains(&Change::LocalActivity {
            user_id: "peer".into()
        }));
        assert_eq!(
            ch_db::list_presence_log(db, "first", "peer", 10).unwrap()[0].kind,
            "online"
        );
        assert!(
            ch_db::list_presence_log(db, "second", "peer", 10)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn only_a_current_exact_actor_records_message_edit_and_read() {
        let ingest = setup();
        let db = ingest.db().conn();
        let run = CancellationToken::new();
        let now = now_millis();
        let stamp = Timestamp::from_unix_millis(now).unwrap();
        ch_db::set_setting(db, "synthetic.track.activity", &true).unwrap();
        ingest
            .apply(
                "telegram",
                event(
                    "conversations.upsert",
                    json!({"account_id":"first","conversations":[
                        {"id":"101","kind":"dm","peer_user_id":"101","read_outbox_max_id":"0"}
                    ]}),
                ),
            )
            .unwrap();
        let upsert = |id, chat, user, direction, live| {
            event(
                "messages.upsert",
                json!({
                    "account_id":"first","live":live,"messages":[
                        {"id":id,"chat_id":chat,"sender_id":user,"direction":direction,"sent_at":stamp,"text":"original"}
                    ]
                }),
            )
        };
        apply(&ingest, upsert("1", "101", "101", "in", false), &run);
        apply(&ingest, upsert("1", "101", "101", "in", true), &run);
        apply(&ingest, upsert("2", "101", "918", "in", true), &run);
        assert!(
            ch_db::list_presence_log(db, "first", "101", 10)
                .unwrap()
                .is_empty()
        );
        assert!(
            ch_db::list_presence_log(db, "first", "918", 10)
                .unwrap()
                .is_empty()
        );
        apply(&ingest, upsert("3", "101", "101", "in", true), &run);
        apply(&ingest, upsert("4", "101", "self", "out", true), &run);
        let edit = event(
            "message.edited",
            json!({"account_id":"first","live":true,"message":{
                "id":"3","chat_id":"101","sender_id":"101","direction":"in","sent_at":stamp,
                "edited_at":stamp,"text":"edited"
            }}),
        );
        apply(&ingest, edit.clone(), &run);
        apply(&ingest, edit, &run);
        apply(
            &ingest,
            event(
                "read.outbox",
                json!({"account_id":"first","live":true,"chat_id":"101","max_message_id":"4"}),
            ),
            &run,
        );
        let actual: BTreeSet<_> = ch_db::list_local_activity(db, "first", "101", now_millis())
            .unwrap()
            .into_iter()
            .map(|(_, kind)| kind)
            .collect();
        assert_eq!(
            actual,
            ["edit", "message", "read"]
                .map(str::to_owned)
                .into_iter()
                .collect::<BTreeSet<_>>()
        );
        assert!(
            ch_db::list_presence_log(db, "first", "self", 10)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn typing_requires_a_current_exact_conversation_and_known_group_user() {
        let ingest = setup();
        let db = ingest.db().conn();
        let run = CancellationToken::new();
        ch_db::set_setting(db, "synthetic.track.activity", &true).unwrap();
        ingest.apply("telegram", event("conversations.upsert", json!({
            "account_id":"first","conversations":[
                {"id":"dm","kind":"dm","peer_user_id":"peer"},
                {"id":"self-chat","kind":"dm","peer_user_id":"self","is_self_chat":true},
                {"id":"gone","kind":"dm","peer_user_id":"old-peer"},
                {"id":"group","kind":"group"}
            ]
        }))).unwrap();
        ingest
            .apply(
                "telegram",
                event(
                    "conversations.synced",
                    json!({
                        "account_id":"first","chat_ids":["dm","self-chat","group"]
                    }),
                ),
            )
            .unwrap();
        ingest.apply("telegram", event("conversations.upsert", json!({
            "account_id":"second","conversations":[{"id":"other-dm","kind":"dm","peer_user_id":"foreign"}]
        }))).unwrap();
        ingest.apply("telegram", event("contacts.upsert", json!({
            "account_id":"first","contacts":[{"id":"42","display_name":"Known person"},{"id":"-42","display_name":"Not a user"}]
        }))).unwrap();
        let typing = |user, chat: Option<&str>, topic: Option<&str>| {
            event(
                "presence",
                json!({
                    "account_id":"first","user_id":user,"chat_id":chat,"topic_id":topic,"action":"typing","live":true,
                    "expires_at":Timestamp::from_unix_millis(now_millis()+5000).unwrap()
                }),
            )
        };
        for (actor, chat, topic) in [
            ("orphan", None, None),
            ("orphan", Some("missing"), None),
            ("foreign", Some("other-dm"), None),
            ("old-peer", Some("gone"), None),
            ("other", Some("dm"), None),
            ("peer", Some("dm"), Some("topic")),
            ("self", Some("dm"), None),
            ("self", Some("self-chat"), None),
            ("73", Some("group"), None),
            ("73", Some("group"), None),
            ("-42", Some("group"), None),
            ("42", Some("group"), Some("unknown-topic")),
        ] {
            let result = apply(&ingest, typing(actor, chat, topic), &run);
            assert!(
                !result
                    .changes
                    .iter()
                    .any(|change| matches!(change, Change::LocalActivity { .. }))
            );
            assert!(
                ch_db::list_presence_log(db, "first", actor, 10)
                    .unwrap()
                    .is_empty(),
                "{actor}"
            );
        }
        for (actor, chat) in [("peer", "dm"), ("42", "group")] {
            apply(&ingest, typing(actor, Some(chat), None), &run);
            assert_eq!(
                ch_db::list_presence_log(db, "first", actor, 10).unwrap()[0].kind,
                "typing"
            );
        }
    }

    #[test]
    fn unavailable_native_status_is_owned_and_does_not_create_a_sighting() {
        let ingest = setup();
        let db = ingest.db().conn();
        let status = |state, live, last_seen_at| {
            event(
                "presence",
                json!({
                    "account_id":"first","user_id":"peer","online":{"state":state,"last_seen_at":last_seen_at},"live":live
                }),
            )
        };
        let stamp = Timestamp::from_unix_millis(now_millis() - 3_000).unwrap();
        ingest
            .apply("telegram", status("offline", false, Some(stamp)))
            .unwrap();
        let native = || {
            ch_db::get_handle(db, "first", "peer")
                .unwrap()
                .unwrap()
                .status
                .unwrap()
        };
        apply(
            &ingest,
            status("hidden", true, None),
            &CancellationToken::new(),
        );
        assert_eq!(native().last_seen_at, Some(stamp));
        ch_db::set_setting(db, "synthetic.track.activity", &true).unwrap();
        let stale = CancellationToken::new();
        ingest
            .apply_with_owner(
                "telegram",
                status("hidden", true, None),
                None,
                None,
                Some(&stale),
                |_, _| stale.cancel(),
            )
            .unwrap();
        assert_eq!(native().last_seen_at, Some(stamp));
        apply(
            &ingest,
            status("hidden", true, None),
            &CancellationToken::new(),
        );
        assert_eq!(native().state, OnlineState::Hidden);
        assert_eq!(native().last_seen_at, None);
        assert!(
            ch_db::list_presence_log(db, "first", "peer", 10)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn recent_reactor_snapshots_and_hydrated_actors_cannot_refill_activity() {
        let ingest = setup();
        let db = ingest.db().conn();
        let run = CancellationToken::new();
        let old = Timestamp::from_unix_millis(now_millis() - 3_600_000).unwrap();
        ingest.apply("telegram", event("messages.upsert", json!({
            "account_id":"first","messages":[{"id":"1","chat_id":"dm","direction":"out","sent_at":old}]
        }))).unwrap();
        ch_db::set_setting(db, "synthetic.track.activity", &true).unwrap();
        let snapshot = |user| {
            event(
                "reaction.changed",
                json!({
                    "account_id":"first","live":true,"chat_id":"dm","message_id":"1",
                    "reactions":[{"key":{"emoji":"👍"},"count":1,"mine":false}],
                    "reactors":[{"user_id":user,"key":{"emoji":"👍"},"at":old}]
                }),
            )
        };
        let applied = apply(&ingest, snapshot("prior"), &run);
        assert!(
            applied
                .changes
                .iter()
                .any(|change| matches!(change, Change::ReactionsChanged { .. }))
        );
        assert!(
            ch_db::list_presence_log(db, "first", "prior", 10)
                .unwrap()
                .is_empty()
        );
        ch_db::insert_presence_log(
            db,
            &PresenceLogRow {
                account_id: "first".into(),
                user_id: "hydrated".into(),
                at: old.unix_millis(),
                kind: "reaction".into(),
                ..Default::default()
            },
        )
        .unwrap();
        ch_db::clear_local_activity(db, "first", "hydrated").unwrap();
        apply(&ingest, snapshot("hydrated"), &run);
        assert!(
            ch_db::list_presence_log(db, "first", "hydrated", 10)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn repeated_and_regressed_receipts_still_mark_late_rows_without_recording_activity() {
        let ingest = setup();
        let db = ingest.db().conn();
        let run = CancellationToken::new();
        ch_db::set_setting(db, "synthetic.track.activity", &true).unwrap();
        ingest.apply("telegram", event("conversations.upsert", json!({
            "account_id":"first","conversations":[{"id":"101","kind":"dm","peer_user_id":"101"}]
        }))).unwrap();
        let chat = ch_db::get_conversation(db, "first", "101")
            .unwrap()
            .unwrap();
        let receipt = |id| {
            event(
                "read.outbox",
                json!({
                    "account_id":"first","chat_id":"101","max_message_id":id,"live":true
                }),
            )
        };
        let late_outgoing = |id| {
            event(
                "messages.upsert",
                json!({
                    "account_id":"first","messages":[{"id":id,"chat_id":"101","sender_id":"self","direction":"out",
                        "sent_at":Timestamp::from_unix_millis(now_millis()).unwrap()}]
                }),
            )
        };
        apply(&ingest, receipt("11"), &run);
        for id in ["9", "11"] {
            ingest.apply("telegram", late_outgoing(id)).unwrap();
            apply(&ingest, receipt(id), &run);
            let row = ch_db::get_message(db, chat.id, id).unwrap().unwrap();
            assert_eq!(row.delivery.as_deref(), Some("read"));
            assert!(
                ch_db::list_presence_log(db, "first", "101", 10)
                    .unwrap()
                    .is_empty()
            );
        }
        ingest.apply("telegram", late_outgoing("12")).unwrap();
        apply(&ingest, receipt("12"), &run);
        assert_eq!(
            ch_db::list_presence_log(db, "first", "101", 10).unwrap()[0].kind,
            "read"
        );
        ch_db::clear_local_activity(db, "first", "101").unwrap();
        assert_eq!(
            ch_db::local_activity_read_frontier(db, chat.id, "101").unwrap(),
            Some(12)
        );
        ingest.apply("telegram", late_outgoing("10")).unwrap();
        apply(&ingest, receipt("12"), &run);
        assert!(
            ch_db::list_presence_log(db, "first", "101", 10)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn opting_in_does_not_turn_replayed_receipts_into_activity() {
        let ingest = setup();
        let db = ingest.db().conn();
        let run = CancellationToken::new();
        ingest.apply("telegram", event("conversations.upsert", json!({
            "account_id":"first","conversations":[{"id":"101","kind":"dm","peer_user_id":"101"}]
        }))).unwrap();
        let chat = ch_db::get_conversation(db, "first", "101")
            .unwrap()
            .unwrap();
        let receipt = |id, live| {
            event(
                "read.outbox",
                json!({
                    "account_id":"first","chat_id":"101","max_message_id":id,"live":live
                }),
            )
        };
        apply(&ingest, receipt("20", true), &run);
        ingest.apply("telegram", receipt("10", false)).unwrap();
        assert_eq!(
            ch_db::local_activity_read_frontier(db, chat.id, "101").unwrap(),
            Some(20)
        );
        assert_eq!(
            ch_db::get_conversation(db, "first", "101")
                .unwrap()
                .unwrap()
                .read_outbox_max_id
                .as_deref(),
            Some("10")
        );
        assert!(
            ch_db::list_presence_log(db, "first", "101", 10)
                .unwrap()
                .is_empty()
        );

        let outgoing = |id| {
            event(
                "messages.upsert",
                json!({
                    "account_id":"first","messages":[{"id":id,"chat_id":"101","sender_id":"self","direction":"out",
                        "sent_at":Timestamp::from_unix_millis(now_millis()).unwrap()}]
                }),
            )
        };
        ch_db::set_setting(db, "synthetic.track.activity", &true).unwrap();
        ingest.apply("telegram", outgoing("20")).unwrap();
        apply(&ingest, receipt("20", true), &run);
        let late = ch_db::get_message(db, chat.id, "20").unwrap().unwrap();
        assert_eq!(late.delivery.as_deref(), Some("read"));
        assert!(
            ch_db::list_presence_log(db, "first", "101", 10)
                .unwrap()
                .is_empty()
        );

        ingest.apply("telegram", outgoing("21")).unwrap();
        apply(&ingest, receipt("21", true), &run);
        let activity = ch_db::list_presence_log(db, "first", "101", 10).unwrap();
        assert_eq!(activity.len(), 1);
        assert_eq!(activity[0].kind, "read");
    }

    #[test]
    fn dialog_snapshots_retain_the_highest_read_frontier_without_sightings() {
        let ingest = setup();
        let db = ingest.db().conn();
        for id in ["20", "10"] {
            ingest
                .apply(
                    "telegram",
                    event(
                        "conversations.upsert",
                        json!({
                            "account_id":"first","conversations":[{"id":"101","kind":"dm",
                                "peer_user_id":"101","read_outbox_max_id":id}]
                        }),
                    ),
                )
                .unwrap();
        }
        let chat = ch_db::get_conversation(db, "first", "101")
            .unwrap()
            .unwrap();
        assert_eq!(chat.read_outbox_max_id.as_deref(), Some("10"));
        assert_eq!(
            ch_db::local_activity_read_frontier(db, chat.id, "101").unwrap(),
            Some(20)
        );
        assert!(
            ch_db::list_presence_log(db, "first", "101", 10)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn retained_rows_coalesce_cap_and_clear_per_account_and_user() {
        let ingest = setup();
        let tx = ingest.db().transaction().unwrap();
        let sighting = |account: &str, user: &str, at, kind: &str| PresenceLogRow {
            account_id: account.into(),
            user_id: user.into(),
            at,
            kind: kind.into(),
            ..Default::default()
        };
        ch_db::insert_presence_log(&tx, &sighting("first", "peer", 100_000, "typing")).unwrap();
        ch_db::record_local_activity(&tx, &sighting("first", "peer", 150_000, "typing")).unwrap();
        ch_db::record_local_activity(&tx, &sighting("first", "peer", 120_000, "typing")).unwrap();
        assert_eq!(
            ch_db::list_local_activity(&tx, "first", "peer", 200_000).unwrap(),
            [(150_000, "typing".into())]
        );
        for n in 0..205 {
            ch_db::record_local_activity(
                &tx,
                &sighting("first", "peer", 300_000 + 60_000 * n, "message"),
            )
            .unwrap();
        }
        for (account, user) in [("second", "peer"), ("first", "other")] {
            ch_db::insert_presence_log(&tx, &sighting(account, user, 200_000, "message")).unwrap();
        }
        assert_eq!(
            ch_db::list_presence_log(&tx, "first", "peer", 250)
                .unwrap()
                .len(),
            200
        );
        assert_eq!(
            ch_db::list_local_activity(&tx, "first", "peer", i64::MAX)
                .unwrap()
                .len(),
            10
        );
        assert!(ch_db::clear_local_activity(&tx, "first", "peer").unwrap());
        for (account, user) in [("second", "peer"), ("first", "other")] {
            assert_eq!(
                ch_db::list_presence_log(&tx, account, user, 10)
                    .unwrap()
                    .len(),
                1
            );
        }
    }
}
