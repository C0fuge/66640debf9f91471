"""Explicit DTO projection of pinned PyMax models (no shared cross-platform IDs)."""
from datetime import UTC, datetime
from typing import Any

from contact_hub_sdk import PluginError
from contact_hub_sdk import types as T

from . import media, service_receive


def timestamp(milliseconds: int) -> datetime:
    return datetime.fromtimestamp(milliseconds / 1000, UTC)


def contact(user: Any) -> T.Contact:
    name = user.names[0] if user.names else None
    return T.Contact(id=str(user.id), display_name=name.name if name else None,
                     first_name=name.first_name if name else None,
                     last_name=name.last_name if name else None,
                     phone=str(user.phone) if user.phone is not None else None,
                     bio=user.description)


def conversation(chat: Any, me: int) -> T.Conversation:
    kind = {"DIALOG": "dm", "CHAT": "group", "CHANNEL": "channel"}.get(chat.type)
    if kind is None:
        raise PluginError("Unsupported MAX conversation type")
    peers = [uid for uid in chat.participants if uid != me]
    has_bots = getattr(chat, "has_bots", None)
    evidence = {"max": {"has_bots": has_bots}} if kind == "dm" else None
    last_time = chat.last_event_time
    last = chat.last_message
    if (last is not None and last.delayed_attributes is not None
            and last_time in (last.time, last.delayed_attributes.time_to_fire)):
        last_time = None
    return T.Conversation(id=str(chat.id), kind=kind, title=chat.title,
                          peer_user_id=str(peers[0]) if kind == "dm" and len(peers) == 1 else None,
                          unread_count=chat.new_messages,
                          last_message_at=timestamp(last_time) if last_time else None,
                          member_count=chat.participants_count if kind != "dm" else None,
                          about=chat.description, ext=evidence)


def service_attachment(raw):
    from pymax.types.domain.attachments import CallAttachment, ControlAttachment

    if len(raw.attaches) == 1 and type(raw.attaches[0]) in {CallAttachment, ControlAttachment}:
        return raw.attaches[0]
    return None


def _control_title(value):
    try:
        if type(value) is str and 0 < len(value) <= 512 and len(value.encode()) <= 512:
            return value
    except UnicodeError:
        pass
    return None


def service_action(attachment, raw, chat):
    from pymax.types.domain.attachments import ControlAttachment
    from pymax.types.domain.attachments.enums import CallType, HangupType

    actor, seconds, targets = service_receive.numbers(raw, attachment, chat)
    if type(attachment) is ControlAttachment:
        event = attachment.event
        known = {"new": "created", "chat_title_changed": "title_changed"}
        kind = known.get(event.lower(), "other") if type(event) is str and len(event) <= 64 else "other"
        title = _control_title(attachment.title) if kind != "other" else None
        return T.ServiceAction(kind=kind, actor_id=actor, title=title)

    video = attachment.call_type is CallType.VIDEO if type(attachment.call_type) is CallType else None
    hangup = attachment.hangup_type
    missed = hangup in (HangupType.MISSED, HangupType.REJECTED, HangupType.CANCELED) if type(hangup) is HangupType else None
    return T.ServiceAction(kind="call", actor_id=actor, target_ids=targets, seconds=seconds,
                           video=video, missed=missed)


def message(raw: Any, me: int, chat_id: int | None = None) -> T.Message:
    from . import message_actions

    if chat_id is not None and raw.chat_id is not None and raw.chat_id != chat_id:
        raise PluginError("MAX message conversation contradicts its parent conversation")
    chat = raw.chat_id if raw.chat_id is not None else chat_id
    if chat is None:
        raise PluginError("MAX message has no conversation identity")
    attachment = service_attachment(raw)
    if raw.sender is None and attachment is None:
        # Missing sender is not evidence of an outgoing message.
        raise PluginError("MAX message has no sender identity")
    if attachment is not None and service_receive.rejected(raw):
        raise PluginError("MAX service message scope is contradictory")
    action = service_action(attachment, raw, chat) if attachment is not None else None
    link = raw.link
    reply = (T.ReplyRef(message_id=str(link.message.id), chat_id=str(link.chat_id))
             if link is not None and link.type == "REPLY" else None)
    forward = (T.ForwardInfo(message_id=str(link.message.id), chat_id=str(link.chat_id),
                             sender_id=str(link.message.sender) if link.message.sender is not None else None,
                             at=timestamp(link.message.time))
               if link is not None and link.type == "FORWARD" else None)
    reactions = (message_actions.reaction_rows(raw.reaction_info.model_dump(by_alias=True, exclude_none=True))
                 if raw.reaction_info is not None else None)
    att = message_actions.poll_attachment(raw)
    poll = message_actions.project_poll(att) if att is not None else None
    pinned = bool(raw.options & 24) if type(raw.options) is int else None
    native = {"has_attachments": bool(raw.attaches)}
    if action is None:
        native["message_type"] = raw.type
    if len(raw.attaches) > 1:
        native["attachment_count"] = len(raw.attaches)
    album = media.project_album(raw)
    if album:
        native["attachments"] = album
    sender = action.actor_id if action is not None else str(raw.sender)
    return T.Message(id=str(raw.id), chat_id=str(chat), sender_id=sender,
                     direction="out" if sender is not None and raw.sender == me else "in", sent_at=timestamp(raw.time),
                     text=raw.text if action is None else None, edited=raw.status == "EDITED", reply_to=reply,
                     forward_from=forward, media=media.project(raw), reactions=reactions, poll=poll,
                     is_pinned=pinned, action=action, ext={"max": native})
