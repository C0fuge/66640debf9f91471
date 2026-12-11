//! Closed renderer projections of the typed cached service row.
use ch_db::{ConversationRow, MessageRow, rusqlite::Connection};
use ch_protocol::{
    common::is_valid_id,
    dto::{ServiceAction, ServiceActionKind},
};
use serde_json::{Value, json};

const MAX_DISPLAY_SCALARS: usize = 256;
const MAX_CALL_SECONDS: u64 = 86_400;

pub(crate) fn display_line(value: &str) -> Option<String> {
    let mut line: String = value
        .split(|c: char| c.is_whitespace() || c.is_control() || c == '\u{feff}')
        .filter(|word| !word.is_empty())
        .flat_map(|word| std::iter::once(' ').chain(word.chars()))
        .skip(1)
        .take(MAX_DISPLAY_SCALARS)
        .collect();
    if line.ends_with(' ') {
        line.pop();
    }
    (!line.is_empty()).then_some(line)
}

pub(crate) fn label_kind(kind: &ServiceActionKind) -> &str {
    if kind.is_known() {
        kind.as_str()
    } else {
        "other"
    }
}

fn member_change(action: &ServiceAction, sender_id: Option<&str>) -> Option<&'static str> {
    let actor = action
        .actor_id
        .as_deref()
        .filter(|id| Some(*id) == sender_id && is_valid_id(id) && !id.starts_with("local:"))?;
    let targets = action
        .target_ids
        .as_deref()
        .filter(|targets| (1..=100).contains(&targets.len()))?;
    if targets
        .iter()
        .any(|id| !is_valid_id(id) || id.starts_with("local:"))
        || !targets.iter().any(|id| id != actor)
    {
        return None;
    }
    match action.kind {
        ServiceActionKind::Joined => Some("added"),
        ServiceActionKind::Left => Some("removed"),
        _ => None,
    }
}

pub(crate) fn action_view(
    action: &ServiceAction,
    direction: &str,
    sender_id: Option<&str>,
    sender_name: Option<&str>,
) -> Value {
    let mut view = json!({"kind":label_kind(&action.kind)});
    if direction == "out" {
        view["fromSelf"] = json!(true);
    } else if direction == "in"
        && action
            .actor_id
            .as_deref()
            .zip(sender_id)
            .is_none_or(|(actor, sender)| actor == sender)
        && let Some(name) = sender_name.and_then(display_line)
    {
        view["actorName"] = json!(name);
    }
    if matches!(
        action.kind,
        ServiceActionKind::Created
            | ServiceActionKind::TitleChanged
            | ServiceActionKind::TopicCreated
            | ServiceActionKind::TopicEdited
    ) && let Some(title) = action.title.as_deref().and_then(display_line)
    {
        view["title"] = json!(title);
    }
    if let Some(change) = member_change(action, sender_id) {
        view["memberChange"] = json!(change);
    }
    if action.kind == ServiceActionKind::Call {
        if let Some(seconds) = action
            .seconds
            .filter(|value| (1..=MAX_CALL_SECONDS).contains(value))
        {
            view["durationSeconds"] = json!(seconds);
        }
        if action.video == Some(true) {
            view["video"] = json!(true);
        }
        if action.missed == Some(true) {
            view["missed"] = json!(true);
        }
    }
    view
}

pub(crate) fn history_item(message: &MessageRow, action: &ServiceAction) -> Value {
    let mut item = json!({"kind":"message","message":{
        "rowKey":message.id.to_string(),"messageId":message.message_id,"topicId":message.topic_id,
        "direction":message.direction,"sentAt":message.sent_at.to_string(),"senderName":null,
        "text":null,"entities":[],"mediaKind":null,"attachment":null,"poll":null,"reactions":null,
        "replyTo":null,"edited":false,"deleted":message.is_deleted(),"delivery":message.delivery,"isPinned":false
    }});
    if eligible(message) {
        let view = action_view(
            action,
            &message.direction,
            message.sender_id.as_deref(),
            message
                .sender_name
                .as_deref()
                .or(message.sender_title.as_deref()),
        );
        item["message"]["senderName"] = view["actorName"].clone();
        item["message"]["serviceAction"] = view;
    }
    item
}

pub(crate) fn eligible(message: &MessageRow) -> bool {
    !message.is_deleted()
        && !message.is_scheduled
        && is_valid_id(&message.message_id)
        && !message.message_id.starts_with("local:")
        && matches!(message.direction.as_str(), "out" | "in")
        && !matches!(message.delivery.as_deref(), Some("sending" | "failed"))
}

pub(crate) fn original_pin_id<'a>(
    chat: &ConversationRow,
    source: &'a MessageRow,
) -> Option<&'a str> {
    let action = source
        .action
        .as_ref()
        .filter(|action| action.kind == ServiceActionKind::Pinned)?;
    let id = action.message_id.as_deref()?;
    let reply = source.reply_to.as_ref()?;
    (eligible(source)
        && source.conversation_id == chat.id
        && source.message_id != id
        && is_valid_id(id)
        && !id.starts_with("local:")
        && reply.message_id == id
        && reply
            .chat_id
            .as_deref()
            .is_none_or(|peer| peer == chat.chat_id)
        && reply.quote_offset.is_none()
        && reply.quote_text.is_none()
        && reply.quote_entities.is_none())
    .then_some(id)
}

pub(crate) fn matches_pin_target(source: &MessageRow, target: &MessageRow) -> bool {
    eligible(target)
        && target.conversation_id == source.conversation_id
        && target.topic_id == source.topic_id
        && target.sent_at <= source.sent_at
        && target.action.is_none()
}

pub(crate) fn pin_target(
    conn: &Connection,
    chat: &ConversationRow,
    source: &MessageRow,
    allow_uncached: bool,
) -> ch_db::Result<Option<String>> {
    let Some(id) = original_pin_id(chat, source) else {
        return Ok(None);
    };
    if let Some(topic_id) = &source.topic_id
        && (chat.is_forum != Some(true)
            || !ch_db::get_topic(conn, chat.id, topic_id)?
                .is_some_and(|topic| !topic.is_gone && !topic.hidden))
    {
        return Ok(None);
    }
    if ch_db::history_message_suppressed(conn, chat.id, id, false)? {
        return Ok(None);
    }
    let usable = match ch_db::get_message(conn, chat.id, id)? {
        Some(target) => matches_pin_target(source, &target),
        None => {
            allow_uncached
                && ch_db::canonical_history_id(id).is_some()
                && ch_db::canonical_history_id(&source.message_id).is_some()
        }
    };
    Ok(usable.then(|| id.to_owned()))
}
