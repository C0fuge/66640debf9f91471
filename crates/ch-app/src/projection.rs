use crate::{
    App,
    wire::{self, Failure, Result, Span, Thread},
};
use ch_core::{
    history::{Item, Page},
    host::AccountPhase,
    outbox::{OutboxItem, OutboxKind},
    search::SearchPage,
};
use ch_db::types::{ConversationRow, MessageRow};
use ch_protocol::dto::AuthStep;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const JS_MAX: u64 = (1 << 53) - 1;

pub(crate) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| Failure::Internal)?
}

impl App {
    pub(crate) async fn read<T: Send + 'static>(
        &self,
        f: impl FnOnce(&ch_db::Db) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let db = self.db.clone();
        blocking(move || {
            let db = db.lock().unwrap_or_else(|e| e.into_inner());
            f(&db)
        })
        .await
    }
    pub(crate) async fn inventory(&self) -> Result<Value> {
        let accounts = self.core.accounts().inventory().await?;
        let stored = self.read(|db| Ok(ch_db::list_plugins(db.conn())?)).await?;
        let mut plugins = BTreeMap::new();
        for p in self.core.host().plugins() {
            let id = p.info.id;
            let m = p.info.manifest.as_ref();
            let negotiated=match &p.state {ch_core::host::PluginState::Running {api_version,..}=>{
                let mut parts=api_version.split('.');parts.next().and_then(|v|v.parse::<u32>().ok()).zip(parts.next().and_then(|v|v.parse::<u32>().ok())).map(|(major,minor)|json!({"major":major,"minor":minor}))
            },_=>None};
            plugins.insert(
                id.clone(),
                json!({
                    "pluginId":id,"name":m.map_or(id.as_str(),|m|m.name.as_str()),
                    "brandColor":m.map(|m|&m.brand_color),"phase":wire::phase(&p.state),
                    "capabilities":p.state.capabilities().map(|c|c.as_ref()),"negotiatedApi":negotiated,
                    "authMethods":m.map(|m|m.auth_methods.as_slice()).unwrap_or_default(),
                    "settingsSchema":m.and_then(|m|m.settings_schema.as_ref())
                }),
            );
        }
        let mut rows = Vec::with_capacity(accounts.len());
        #[cfg(target_os = "linux")]
        let mut schedule_file = false;
        #[cfg(target_os = "linux")]
        let mut schedule_album = false;
        for (a, info) in accounts {
            #[cfg(target_os = "linux")]
            {
                schedule_file |= a.enabled && self.core.host().supports_file_schedule(&a.plugin_id, &a.account_id);
                schedule_album |= a.enabled && self.core.host().supports_album_schedule(&a.plugin_id, &a.account_id)
                    && self.core.host().plugin_state(&a.plugin_id).as_ref()
                        .and_then(|state| ch_core::album_sends::album_limit(&a.plugin_id, state)).is_some();
            }
            plugins.entry(a.plugin_id.clone()).or_insert_with(||{
                let old=stored.iter().find(|p|p.plugin_id==a.plugin_id);
                json!({"pluginId":a.plugin_id,"name":old.map_or(&a.plugin_id,|p|&p.name),
                    "brandColor":old.and_then(|p|p.brand_color.as_ref()),"phase":"unavailable","capabilities":null,"negotiatedApi":null,
                    "authMethods":[],"settingsSchema":null})
            });
            let phase = match info.as_ref().map(|i| &i.phase) {
                Some(AccountPhase::Starting) => "starting",
                Some(AccountPhase::Running) => "running",
                Some(AccountPhase::Stopping) => "stopping",
                _ => "stopped",
            };
            rows.push(json!({
                "accountId":a.account_id,"pluginId":a.plugin_id,"label":a.label,"enabled":a.enabled,
                "phase":phase,"state":info.as_ref().map_or("disconnected",|i|i.state.as_str()),
                "reconnecting":info.is_some_and(|i|i.reconnecting)
            }));
        }
        let mut composer_access = serde_json::Map::new();
        composer_access.insert("chooseFile".into(), json!(self.ingress.available()));
        composer_access.insert("silentText".into(), json!(true));
        #[cfg(target_os = "linux")]
        composer_access.insert("scheduleText".into(), json!(true));
        #[cfg(target_os = "linux")]
        if schedule_file {
            composer_access.insert("scheduleFile".into(), json!(true));
            composer_access.insert("scheduleFileReply".into(), json!(true));
        }
        #[cfg(target_os = "linux")]
        if schedule_album { composer_access.insert("scheduleAlbum".into(), json!(true)); }
        #[cfg(target_os = "linux")]
        composer_access.insert("unreadAttention".into(), json!(true));
        #[cfg(target_os = "linux")]
        composer_access.insert("servicePin".into(), json!(true));
        #[cfg(target_os = "linux")]
        composer_access.insert("batchForward".into(), json!(true));
        #[cfg(target_os = "linux")]
        if self.ingress.import_available() {
            composer_access.insert("importFile".into(), json!(true));
            composer_access.insert("silentFile".into(), json!(true));
            composer_access.insert("silentAlbum".into(), json!(true));
            composer_access.insert("albumReply".into(), json!(true));
            composer_access.insert("voiceUpload".into(), json!(true));
            composer_access.insert("videoNoteUpload".into(), json!(true));
        }
        Ok(json!({"plugins":plugins.into_values().collect::<Vec<_>>(),"accounts":rows,"mediaAccess":{"saveCopy":self.media.save_available()},"composerAccess":composer_access}))
    }
}

#[path = "chat_rows.rs"]
mod chat_rows;
pub(crate) use chat_rows::{cached_chat, cached_chats};
pub(crate) use chat_rows::ChatThumbnail;
pub(crate) use chat_rows::chat_thumbnail_paths;

pub(crate) fn chat(c: ConversationRow) -> Value {
    let service_kind = c.last_message_kind.as_deref().and_then(service_preview_kind);
    let preview = if service_kind.is_some() { None } else { c.last_message_preview };
    let kind = service_kind.or(c.last_message_kind);
    let mut row = json!({"thread":Thread{account_id:c.account_id,chat_id:c.chat_id,topic_id:None},
        "title":c.title,"kind":c.kind,"archived":c.archived,"pinned":c.pinned,
        "muted":c.muted,"canPost":c.can_post,"isForum":c.is_forum,"unreadCount":c.unread_count.clamp(0,JS_MAX as i64),
        "markedUnread":c.marked_unread,"lastMessageAt":c.last_message_at.map(|t|t.to_string()),
        "lastMessagePreview":preview,"lastMessageKind":kind});
    for (field, count) in [("unreadMentions", c.unread_mentions), ("unreadReactions", c.unread_reactions)] {
        if count > 0 {
            row[field] = json!(count.min(JS_MAX as i64));
        }
    }
    row
}

fn service_preview_kind(kind: &str) -> Option<String> {
    use ch_protocol::dto::ServiceActionKind;
    let kind = if kind == "service" { "other" } else { kind.strip_prefix("action:")? };
    let kind = ServiceActionKind::from(kind);
    Some(format!("action:{}", crate::service_timeline::label_kind(&kind)))
}

pub(crate) fn generation(value:&ch_db::HistoryGeneration)->String {format!("{}:{}",value.incarnation,value.generation)}

pub(crate) fn callback_revision(button:&ch_protocol::dto::InlineButton)->Option<String> {
    use sha2::{Digest,Sha256};
    if button.kind.as_str()!="callback" || button.text.is_empty() || button.text.len()>256
        || button.url.is_some() || !button.data.as_ref().is_some_and(|data|!data.is_empty()&&data.len()<=88) {
        return None;
    }
    Some(format!("{:x}",Sha256::digest(serde_json::to_vec(button).ok()?)))
}

fn inline_buttons(message:&MessageRow)->Vec<Value> {
    let Some(rows)=message.buttons.as_ref().filter(|rows|rows.len()<=16) else {return Vec::new();};
    if message.is_deleted() || message.is_scheduled || rows.iter().any(|row|row.len()>8) {
        return Vec::new();
    }
    rows.iter().enumerate().flat_map(|(row,buttons)|buttons.iter().enumerate().filter_map(move |(column,button)| {
        Some(json!({"row":row,"column":column,"label":button.text,"revision":callback_revision(button)?}))
    })).collect()
}

pub(crate) fn history(page: Page) -> Value {
    let history_generation=page.history_generation().map(generation);
    let timestamp_history=page.timestamp_history;
    let telegram = page.owner_observation().is_some_and(|owner| owner.owner().plugin_id == "telegram");
    let items=page.items.into_iter().map(|i|match i{
        Item::Gap(g)=>json!({"kind":"gap","gapId":g.gap_id.to_string()}),
        Item::Message(m)=>{
            if let Some(action) = &m.action {
                return crate::service_timeline::history_item(&m, action);
            }
            let media=m.media_kind();
            let buttons=inline_buttons(&m);
            let attachment=attachment(&m);
            let album=crate::album::members(&m);
            let attachment_count=crate::album::count(&m);
            let poll=poll(&m);
            let reply=m.reply_to.as_ref().filter(|reply|ch_protocol::common::is_valid_id(&reply.message_id)
                && reply.chat_id.as_deref().is_none_or(ch_protocol::common::is_valid_id))
                .map(|reply|json!({"messageId":reply.message_id,"chatId":reply.chat_id}));
            let entities:Vec<_>=m.entities.unwrap_or_default().into_iter()
                .filter(|e|e.offset<=JS_MAX && e.length<=JS_MAX).map(Span::from).collect();
            let grouped_id = m.grouped_id.filter(|id| telegram && attachment.is_some()
                && !m.is_scheduled && matches!(media.as_deref(), Some("photo" | "video"))
                && id.parse::<i64>().is_ok_and(|value| value != 0 && value.to_string() == *id));
            let mut item=json!({"kind":"message","message":{"rowKey":m.id.to_string(),"messageId":m.message_id,
                "topicId":m.topic_id,"direction":m.direction,"sentAt":m.sent_at.to_string(),
                "senderName":m.sender_name.or(m.sender_title),"text":m.text,"entities":entities,
                "mediaKind":media,"attachment":attachment,"poll":poll,"reactions":null,"replyTo":reply,"edited":m.edited,"deleted":m.deleted_at.is_some(),"delivery":m.delivery,"isPinned":m.is_pinned.unwrap_or(false)}});
            if let Some(grouped_id) = grouped_id {
                item["message"]["groupedId"] = json!(grouped_id);
            }
            if !buttons.is_empty() {item["message"]["inlineButtons"]=json!(buttons);}
            if let Some(members) = album {
                item["message"]["attachments"] = json!(members.into_iter().map(|member| {
                    let mut view = attachment_view(&member.media);
                    view["attachmentId"] = json!(member.id);
                    view
                }).collect::<Vec<_>>());
            } else if let Some(count) = attachment_count {
                item["message"]["attachmentCount"] = json!(count);
            }
            item
        }
    }).collect::<Vec<_>>();
    let mut result=json!({"historyGeneration":history_generation,"items":items,"moreOlder":page.more_older,"moreNewer":page.more_newer,"target":page.target});
    if let Some(coverage)=timestamp_history { result["timestampHistory"]=json!(coverage); }
    result
}

pub(crate) fn poll(message: &MessageRow) -> Option<Value> {
    if message.deleted_at.is_some() || message.message_id.starts_with("local:")
        || matches!(message.delivery.as_deref(), Some("sending" | "failed")) { return None; }
    let poll = message.poll.as_ref()?;
    let reveal = poll.quiz && (poll.closed || poll.options.iter().any(|o| o.chosen == Some(true)));
    let options: Vec<_> = poll.options.iter().map(|o| json!({
        "id":o.id,"text":o.text,"votes":o.votes.map(|v|v.to_string()),"chosen":o.chosen,
        "correct":if reveal { o.correct } else { None },
    })).collect();
    let entities: Vec<_> = if reveal { poll.solution_entities.clone().unwrap_or_default().into_iter()
        .filter(|e| e.offset <= JS_MAX && e.length <= JS_MAX).map(Span::from).collect() } else { vec![] };
    Some(json!({"id":poll.id,"question":poll.question,"options":options,
        "totalVoters":poll.total_voters.map(|v|v.to_string()),"closed":poll.closed,
        "multiple":poll.multiple,"quiz":poll.quiz,"anonymous":poll.anonymous,
        "closeAt":poll.close_at.map(|t|t.unix_millis().to_string()),
        "solution":if reveal { poll.solution.as_deref() } else { None },"solutionEntities":entities}))
}

fn attachment(message: &MessageRow) -> Option<Value> {
    if message.deleted_at.is_some()
        || message.message_id.starts_with("local:")
        || matches!(message.delivery.as_deref(), Some("sending" | "failed"))
    {
        return None;
    }
    message.media.as_ref().map(attachment_view)
}

pub(crate) fn attachment_view(media: &ch_protocol::dto::Media) -> Value {
    json!({
        "kind": media.kind.as_str(),
        "name": media.filename.as_deref(),
        "mime": media.mime.as_deref(),
        "bytes": media.bytes.map(|n| n.to_string()),
        "width": media.width.filter(|n| *n <= JS_MAX),
        "height": media.height.filter(|n| *n <= JS_MAX),
        "durationSeconds": media.duration.filter(|n| *n <= JS_MAX),
        "hasSpoiler": media.has_spoiler,
    })
}

pub(crate) fn outbox(i: OutboxItem) -> Value {
    let unknown = i
        .last_error
        .as_ref()
        .and_then(|e| e.data.as_ref())
        .and_then(|d| d.reason.as_deref())
        == Some("outcome_unknown");
    let file = i.kind == OutboxKind::SendFile;
    let done = i.done_bytes.filter(|n| file && *n >= 0);
    let total = i.total_bytes.filter(|n| file && *n >= 0 && done.is_none_or(|d| d <= *n));
    let mut result = json!({"kind":if file {"sendFile"} else {"sendText"},"doneBytes":done.map(|n|n.to_string()),"totalBytes":total.map(|n|n.to_string()),"id":i.client_id,"thread":Thread{account_id:i.account_id,chat_id:i.chat_id,topic_id:i.topic_id},
        "echoRowKey":i.echo_message_id.map(|id|id.to_string()),"state":i.state.as_str(),
        "nextAttemptAt":i.next_attempt_at.map(|t|t.to_string()),"outcomeUnknown":unknown});
    if i.retry_blocked {
        result["retryAllowed"] = Value::Bool(false);
    }
    if let Some(date) = i.schedule_at {
        result["scheduleAt"] = json!(date.to_string());
        if let Some([id]) = i.result_message_ids.as_deref()
            && i.state == ch_core::outbox::OutboxState::Sent
        {
            result["scheduledMessageId"] = json!(id);
        }
    }
    result
}

pub(crate) fn search(p: SearchPage) -> Value {
    let mut invalid=p.parsed.invalid;
    invalid.extend(p.parsed.chats.into_iter().map(|value|format!("in:{value}")));
    let hits=p.hits.into_iter().map(|h|{
        let spans=h.snippet.highlights.into_iter().map(|s|json!({"offset":s.offset,"length":s.length})).collect::<Vec<_>>();
        json!({"thread":Thread{account_id:h.account_id,chat_id:h.chat_id,topic_id:h.topic_id},
            "messageId":h.message_id,"sentAt":h.sent_at.to_string(),"snippet":h.snippet.text,"snippetHighlights":spans})
    }).collect::<Vec<_>>();
    json!({"hits":hits,"nextOffset":p.next_offset,"context":null,"invalidFilters":invalid})
}

pub(crate) fn auth(step: &AuthStep) -> Value {
    json!({"flow":step.flow,"stepId":step.step_id,"kind":step.kind,"title":step.title,"hint":step.hint,
        "placeholder":step.placeholder,"data":step.data,"expiresAt":step.expires_at.map(|t|t.unix_millis().to_string()),
        "error":step.error,"minLength":step.min_length.map(|n|n.min(JS_MAX)),"maxLength":step.max_length.map(|n|n.min(JS_MAX)),"canResend":step.can_resend})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(media: Value) -> MessageRow {
        MessageRow {
            id: 1,
            message_id: "confirmed".into(),
            direction: "in".into(),
            text: Some("Preserved caption".into()),
            media: Some(serde_json::from_value(media).unwrap()),
            ..Default::default()
        }
    }

    fn projected(row: MessageRow) -> Value {
        let mut snapshot = Page::default();
        snapshot.items = vec![Item::Message(Box::new(row))];
        let page = history(snapshot);
        page["items"][0]["message"].clone()
    }

    #[test]
    fn chat_projects_independent_unread_activity_counters() {
        let row = chat(ConversationRow {
            unread_count: 7,
            unread_mentions: 2,
            unread_reactions: i64::MAX,
            ..Default::default()
        });
        assert_eq!(row["unreadCount"], 7);
        assert_eq!(row["unreadMentions"], 2);
        assert_eq!(row["unreadReactions"], JS_MAX);
        let empty = chat(ConversationRow::default());
        assert!(empty.get("unreadMentions").is_none());
        assert!(empty.get("unreadReactions").is_none());
    }

    #[test]
    fn attachment_metadata_is_allowlisted_and_byte_counts_stay_exact() {
        let row = message(json!({
            "kind":"document", "filename":"<script>fixture</script>", "mime":"text/plain",
            "bytes":u64::MAX, "width":JS_MAX + 1, "height":JS_MAX, "duration":0,
            "has_spoiler":true, "path":"/private/fixture-upload", "thumb_path":"/private/fixture-thumb",
            "waveform":[1,2,3], "title":"not in accepted view", "performer":"not in accepted view"
        }));
        let view = projected(row);
        assert_eq!(view["text"], "Preserved caption");
        assert_eq!(view["attachment"], json!({
            "kind":"document", "name":"<script>fixture</script>", "mime":"text/plain",
            "bytes":"18446744073709551615", "width":null, "height":JS_MAX,
            "durationSeconds":0, "hasSpoiler":true
        }));
        let serialized = view.to_string();
        assert!(!serialized.contains("/private/"));
        assert!(!serialized.contains("waveform"));
        assert!(!serialized.contains("not in accepted view"));
    }

    #[test]
    fn photo_voice_unknown_and_missing_metadata_keep_their_reported_values() {
        let photo = projected(message(json!({"kind":"photo","bytes":2048,"width":640,"height":480})));
        assert_eq!(photo["attachment"]["bytes"], "2048");
        assert_eq!(photo["attachment"]["width"], 640);
        assert_eq!(photo["attachment"]["height"], 480);
        assert_eq!(photo["attachment"]["name"], Value::Null);
        let voice = projected(message(json!({"kind":"voice","mime":"audio/ogg","duration":65})));
        assert_eq!(voice["attachment"]["durationSeconds"], 65);
        assert_eq!(voice["attachment"]["bytes"], Value::Null);
        let unknown = projected(message(json!({"kind":"future-kind","duration":u64::MAX})));
        assert_eq!(unknown["attachment"], json!({
            "kind":"future-kind","name":null,"mime":null,"bytes":null,"width":null,"height":null,
            "durationSeconds":null,"hasSpoiler":false
        }));
        let mut absent = message(json!({"kind":"document"}));
        absent.media = None;
        assert_eq!(projected(absent)["attachment"], Value::Null);
    }

    #[test]
    fn deleted_and_provisional_messages_never_project_attachment_details() {
        let base = message(json!({"kind":"document","filename":"private source name","path":"/private/source"}));
        let mut deleted = base.clone();
        deleted.deleted_at = Some(1);
        let mut local = base.clone();
        local.message_id = "local:fixture".into();
        let mut sending = base.clone();
        sending.delivery = Some("sending".into());
        let mut failed = base;
        failed.delivery = Some("failed".into());
        for row in [deleted, local, sending, failed] {
            let view = projected(row);
            assert_eq!(view["attachment"], Value::Null);
            assert_eq!(view["mediaKind"], "document"); // Legacy category remains compatible.
            assert!(!view.to_string().contains("private"));
        }
    }
}
