//! Private one-chat cache snapshot, published only at a native-selected destination.
use super::{Life, Service, Target};
use crate::{
    media::{ExportDestination, SaveDialogError},
    projection,
    save_file::{self, SaveFileError},
    wire::{Failure, Result, Thread},
};
use ch_core::{history::HistoryReadLease, runtime::AccountStorageObservation};
use ch_db::{ChatExportMessage, Db};
use ch_protocol::common::{Timestamp, is_valid_id};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    io::{self, Write},
    sync::Arc,
};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_MESSAGES: u32 = 250_000;

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Format {
    Html,
    Json,
}

impl Format {
    fn suggested_filename(self) -> String {
        match self {
            Self::Html => "contact-hub-chat.html",
            Self::Json => "contact-hub-chat.json",
        }
        .into()
    }
}

pub(super) struct Job {
    thread: Thread,
    owner: AccountStorageObservation,
    format: Format,
    caller: CancellationToken,
    destination: Arc<ExportDestination>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Metadata<'a> {
    version: u8,
    coverage: &'static str,
    thread: &'a Thread,
    chat_title: &'a str,
    topic_title: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Message {
    id: String,
    topic_id: Option<String>,
    direction: String,
    sent_at: Timestamp,
    sender: Option<String>,
    text: Option<String>,
    media_kind: Option<String>,
}

impl TryFrom<ChatExportMessage> for Message {
    type Error = Failure;

    fn try_from(row: ChatExportMessage) -> Result<Self> {
        Ok(Self {
            id: row.message_id,
            topic_id: row.topic_id,
            direction: row.direction,
            sent_at: Timestamp::from_unix_millis(row.sent_at).ok_or(Failure::Unsupported)?,
            sender: row.sender,
            text: row.text,
            media_kind: row.media_kind,
        })
    }
}

struct Buffer(Vec<u8>);

impl Write for Buffer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() > MAX_BYTES.saturating_sub(self.0.len()) {
            return Err(io::Error::other("chat export exceeds its byte limit"));
        }
        self.0.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn literal(writer: &mut Buffer, text: &str) -> io::Result<()> {
    let mut start = 0;
    for (offset, character) in text.char_indices() {
        let escaped: &[u8] = match character {
            '&' => b"&amp;",
            '<' => b"&lt;",
            '>' => b"&gt;",
            '"' => b"&quot;",
            '\'' => b"&#39;",
            '\0' => b"&#xfffd;",
            _ => continue,
        };
        writer.write_all(&text.as_bytes()[start..offset])?;
        writer.write_all(escaped)?;
        start = offset + character.len_utf8();
    }
    writer.write_all(&text.as_bytes()[start..])
}

fn html_header(out: &mut Buffer, header: &Metadata<'_>) -> io::Result<()> {
    out.write_all(br#"<!doctype html>
<html lang="en"><head><meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<title>"#)?;
    literal(out, header.chat_title)?;
    out.write_all(
        br#"</title><style>
body{max-width:48rem;margin:2rem auto;padding:0 1rem;font:1rem/1.5 system-ui,sans-serif}
article{border-top:1px solid #888;padding:1rem 0}
p{white-space:pre-wrap;overflow-wrap:anywhere}
</style></head><body><main><h1 dir="auto">"#,
    )?;
    literal(out, header.chat_title)?;
    out.write_all(b"</h1>\n")?;
    if let Some(topic) = header.topic_title {
        out.write_all(b"<h2 dir=\"auto\">")?;
        literal(out, topic)?;
        out.write_all(b"</h2>\n")?;
    }
    out.write_all(b"<p>Locally cached chat history</p>\n")
}

fn html_message(out: &mut Buffer, item: &Message) -> io::Result<()> {
    out.write_all(b"<article><header><strong dir=\"auto\">")?;
    literal(
        out,
        item.sender
            .as_deref()
            .unwrap_or(if item.direction == "out" {
                "Outgoing"
            } else {
                "Incoming"
            }),
    )?;
    write!(out, "</strong> <time>{}</time>", item.sent_at)?;
    if let Some(topic) = &item.topic_id {
        out.write_all(b" <span>Topic ")?;
        literal(out, topic)?;
        out.write_all(b"</span>")?;
    }
    out.write_all(b"</header>")?;
    if let Some(text) = &item.text {
        out.write_all(b"<p dir=\"auto\">")?;
        literal(out, text)?;
        out.write_all(b"</p>")?;
    }
    if let Some(media) = &item.media_kind {
        out.write_all(b"<p>Attachment: ")?;
        literal(out, media)?;
        out.write_all(b"</p>")?;
    }
    out.write_all(b"</article>\n")
}

fn render(
    db: &Db,
    thread: &Thread,
    target: &Target,
    format: Format,
    active: impl Fn() -> bool,
) -> Result<(Vec<u8>, u32)> {
    let header = Metadata {
        version: 1,
        coverage: "localCache",
        thread,
        chat_title: target.chat.title.as_deref().unwrap_or("Chat"),
        topic_title: target.topic.as_ref().map(|topic| topic.title.as_str()),
    };
    let mut out = Buffer(Vec::new());
    match format {
        Format::Html => html_header(&mut out, &header).map_err(|_| Failure::Unsupported)?,
        Format::Json => {
            out.write_all(b"{\"chat\":")
                .map_err(|_| Failure::Unsupported)?;
            serde_json::to_writer(&mut out, &header).map_err(|_| Failure::Unsupported)?;
            out.write_all(b",\"messages\":[\n")
                .map_err(|_| Failure::Unsupported)?;
        }
    }
    let mut count = 0;
    ch_db::visit_chat_export(
        db.conn(),
        target.chat.id,
        thread.topic_id.as_deref(),
        |row| {
            if !active() {
                return Err(Failure::Conflict);
            }
            if count >= MAX_MESSAGES {
                return Err(Failure::Unsupported);
            }
            let item = Message::try_from(row)?;
            match format {
                Format::Html => html_message(&mut out, &item).map_err(|_| Failure::Unsupported)?,
                Format::Json => {
                    if count > 0 {
                        out.write_all(b",\n").map_err(|_| Failure::Unsupported)?;
                    }
                    serde_json::to_writer(&mut out, &item).map_err(|_| Failure::Unsupported)?;
                }
            }
            count += 1;
            Ok(())
        },
    )?;
    let close = match format {
        Format::Html => b"</main></body></html>\n".as_slice(),
        Format::Json => b"\n]}\n".as_slice(),
    };
    out.write_all(close).map_err(|_| Failure::Unsupported)?;
    Ok((out.0, count))
}

fn active(
    service: &Service,
    owner: &AccountStorageObservation,
    caller: &CancellationToken,
) -> bool {
    !service.stop.is_cancelled()
        && !service.core.storage_failed()
        && !owner.is_revoked()
        && !caller.is_cancelled()
}

fn check(db: &Db, lease: &HistoryReadLease, target: &Target, thread: &Thread) -> Result<()> {
    target.check(db, thread)?;
    lease.check_generation(db.conn(), &target.generation)?;
    Ok(())
}

fn file_failure(error: SaveFileError) -> Failure {
    match error {
        SaveFileError::Conflict | SaveFileError::Cancelled | SaveFileError::SourceChanged => {
            Failure::Conflict
        }
        SaveFileError::TooLarge => Failure::Unsupported,
        SaveFileError::Io | SaveFileError::Unavailable | SaveFileError::DefaultUnavailable => Failure::Unavailable,
        SaveFileError::OutcomeUnknown => Failure::OutcomeUnknown,
    }
}

impl Service {
    pub(crate) async fn export_chat(
        self: &Arc<Self>,
        thread: Thread,
        format: Format,
        caller: CancellationToken,
        media: &Arc<crate::media::MediaJobs>,
    ) -> Result<Value> {
        if !is_valid_id(&thread.account_id)
            || !is_valid_id(&thread.chat_id)
            || thread.chat_id.starts_with("local:")
            || thread
                .topic_id
                .as_deref()
                .is_some_and(|id| !is_valid_id(id))
        {
            return Err(Failure::Invalid);
        }
        let owner = self
            .core
            .accounts()
            .storage_observation_for(&thread.account_id)
            .await?;
        if !active(self, &owner, &caller) {
            return Err(Failure::Unavailable);
        }
        let destination = media.reserve_export_destination()?;
        self.admit(super::Job::ExportChat(Box::new(Job {
            thread,
            owner,
            format,
            caller,
            destination,
        })))
        .await
    }

    pub(super) async fn export_chat_work(
        self: &Arc<Self>,
        job: Job,
        life: Arc<Life>,
    ) -> Result<Value> {
        let Job {
            thread,
            owner,
            format,
            caller,
            destination,
        } = job;
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&owner)
            .await?;
        let source = thread.clone();
        let target = self
            .read_with_enabled(
                "export_chat_target",
                life.clone(),
                binding,
                false,
                move |db| Target::capture(db, &source),
            )
            .await?;
        if !active(self, &owner, &caller) {
            return Err(Failure::Conflict);
        }

        let (send, mut receive) = oneshot::channel();
        destination.clone().choose(
            format.suggested_filename(),
            Box::new(move |answer| {
                let _ = send.send(answer);
            }),
        );
        let owner_revocation = owner.revocation();
        let selected = tokio::select! {
            biased;
            _ = self.stop.cancelled() => return Err(Failure::Conflict),
            _ = caller.cancelled() => return Err(Failure::Conflict),
            _ = owner_revocation.cancelled() => return Err(Failure::Conflict),
            answer = &mut receive => answer,
        };
        let path = match selected {
            Ok(Ok(Some(path))) => path,
            Ok(Ok(None)) => return Ok(json!({"status":"cancelled","messageCount":null})),
            Ok(Err(SaveDialogError::Uncertain)) | Err(_) => return Err(Failure::Unavailable),
            Ok(Err(_)) => return Err(Failure::Unavailable),
        };
        if !active(self, &owner, &caller) {
            return Err(Failure::Conflict);
        }

        let lease = Arc::new(self.history.projection_lease(&owner).await?);
        let binding = self
            .core
            .accounts()
            .storage_binding_for_observation(&owner)
            .await?;
        let (service, original, source, copy, read_lease, veto) = (
            self.clone(),
            owner.clone(),
            thread.clone(),
            target.clone(),
            lease.clone(),
            caller.clone(),
        );
        let (bytes, count) = self
            .read_with_enabled(
                "export_chat_snapshot",
                life.clone(),
                binding,
                false,
                move |db| {
                    check(db, &read_lease, &copy, &source)?;
                    render(db, &source, &copy, format, || {
                        active(&service, &original, &veto)
                    })
                },
            )
            .await?;

        let service = self.clone();
        projection::blocking(move || {
            let (_life, _reservation) = (life, destination);
            let current = || active(&service, &owner, &caller);
            if !current() {
                return Err(Failure::Conflict);
            }
            // The chosen path may be within the managed data directory. Keep
            // the standard native writer invalidation through actual FD closure.
            let _mutation = service
                .core
                .stage_mutations()
                .begin()
                .map_err(|_| Failure::Conflict)?;
            save_file::publish_bytes(
                &bytes,
                &path,
                || !current(),
                || {
                    let db = service
                        .db
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    current() && check(&db, &lease, &target, &thread).is_ok()
                },
            )
            .map_err(file_failure)?;
            Ok(json!({"status":"saved","messageCount":count}))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ch_db::{ConversationRow, MessageRow, PluginRow, TopicRow};

    fn fixture() -> (Db, Thread) {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        ch_db::upsert_plugin(
            conn,
            &PluginRow {
                plugin_id: "fixture".into(),
                name: "Fixture".into(),
                version: "0.1.0".into(),
                api_version: "1.0.0".into(),
                install_dir: None,
                brand_color: None,
                icon_path: None,
                manifest_json: None,
                enabled: true,
                installed: true,
                first_seen_at: 0,
                last_seen_at: 0,
            },
        )
        .unwrap();
        for account in ["original", "foreign"] {
            ch_db::create_account(conn, account, "fixture", None, &Default::default()).unwrap();
        }
        let chat = |account: &str, id: &str| {
            ch_db::insert_conversation(
                conn,
                &ConversationRow {
                    account_id: account.into(),
                    chat_id: id.into(),
                    kind: "group".into(),
                    title: Some("<title> & chat".into()),
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let original = chat("original", "shared");
        let other_chat = chat("original", "other");
        let other_account = chat("foreign", "shared");
        ch_db::insert_topic(
            conn,
            &TopicRow {
                conversation_id: original,
                topic_id: "topic".into(),
                title: "<topic>".into(),
                ..Default::default()
            },
        )
        .unwrap();
        for (conversation_id, id, topic, text, sent, delivery, scheduled, deleted) in [
            (
                original,
                "20",
                Some("topic"),
                "<script> & \"data\" 'literal' 🚀\nnext",
                2,
                None,
                false,
                None,
            ),
            (original, "19", Some("topic"), "first", 1, None, false, None),
            (original, "21", None, "outside topic", 3, None, false, None),
            (
                original,
                "local:pending",
                Some("topic"),
                "pending local",
                4,
                None,
                false,
                None,
            ),
            (
                original,
                "23",
                Some("topic"),
                "failed delivery",
                5,
                Some("failed"),
                false,
                None,
            ),
            (
                original,
                "24",
                Some("topic"),
                "scheduled payload",
                6,
                None,
                true,
                None,
            ),
            (
                original,
                "25",
                Some("topic"),
                "deleted payload",
                7,
                None,
                false,
                Some(8),
            ),
            (other_chat, "26", None, "foreign chat", 2, None, false, None),
            (
                other_account,
                "27",
                None,
                "foreign account",
                2,
                None,
                false,
                None,
            ),
        ] {
            ch_db::insert_message(
                conn,
                &MessageRow {
                    conversation_id,
                    message_id: id.into(),
                    topic_id: topic.map(str::to_owned),
                    text: Some(text.into()),
                    direction: "in".into(),
                    sent_at: sent,
                    sender_name: Some("<b>Sender</b>".into()),
                    delivery: delivery.map(str::to_owned),
                    is_scheduled: scheduled,
                    deleted_at: deleted,
                    ..Default::default()
                },
            )
            .unwrap();
        }
        (
            db,
            Thread {
                account_id: "original".into(),
                chat_id: "shared".into(),
                topic_id: Some("topic".into()),
            },
        )
    }

    #[test]
    fn exact_topic_and_account_scope_preserves_literal_message_text() {
        let (db, topic) = fixture();
        let target = Target::capture(&db, &topic).unwrap();
        let (bytes, count) = render(&db, &topic, &target, Format::Html, || true).unwrap();
        assert_eq!(count, 2);
        let html = String::from_utf8(bytes).unwrap();
        assert!(html.contains("&lt;script&gt; &amp; &quot;data&quot; &#39;literal&#39; 🚀\nnext"));
        assert!(html.contains("&lt;b&gt;Sender&lt;/b&gt;"));
        assert!(html.contains("&lt;topic&gt;"));
        assert!(!html.contains("<script>"));
        assert!(html.find("first").unwrap() < html.find("&lt;script").unwrap());

        let whole = Thread {
            topic_id: None,
            ..topic
        };
        let target = Target::capture(&db, &whole).unwrap();
        let (bytes, count) = render(&db, &whole, &target, Format::Json, || true).unwrap();
        assert_eq!(count, 3);
        let data: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(data["chat"]["thread"]["accountId"], "original");
        assert_eq!(data["chat"]["coverage"], "localCache");
        let rows = data["messages"].as_array().unwrap();
        assert_eq!(
            rows.iter()
                .map(|message| message["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["19", "20", "21"]
        );
        assert_eq!(rows[1]["text"], "<script> & \"data\" 'literal' 🚀\nnext");
    }
}
