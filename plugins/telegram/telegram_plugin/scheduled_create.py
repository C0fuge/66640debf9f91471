"""Creation of one original Telegram scheduled text message."""
import asyncio
from collections import Counter

from contact_hub_sdk import errors as rpc, types as dto
from telethon import functions, types as tl

from . import scheduled
from .mapping import entities_to_tl, identifier, message, resolve_chat
from .round_video_transport import Writer
from .send import random_id


CAPABILITY = "send.schedule"
# Telegram may add these plain text entities without a corresponding input
# entity. A detected span cannot replace a requested formatting/link entity.
DETECTED_ENTITIES = (tl.MessageEntityUrl, tl.MessageEntityMention, tl.MessageEntityHashtag,
                     tl.MessageEntityCashtag, tl.MessageEntityBotCommand, tl.MessageEntityEmail,
                     tl.MessageEntityPhone, tl.MessageEntityBankCard)


def require_immediate(params):
    if params.schedule_at is not None:
        raise rpc.NotSupported("Telegram can schedule text in this client.", capability=CAPABILITY)


def observed_entities(value, request):
    rows = scheduled.vector(value, 1024) if value is not None else []
    # Telegram replaces the input mention with the received constructor.
    # Check that the receipt preserves the exact span and selected user.
    remaining = Counter(
        scheduled.wire(tl.MessageEntityMentionName(entity.offset, entity.length, entity.user_id.user_id))
        if type(entity) is tl.InputMessageEntityMentionName else scheduled.wire(entity)
        for entity in request.entities
    )
    detected = set()
    boundary = {0}
    end = 0
    for char in request.message:
        end += 2 if ord(char) > 0xffff else 1
        boundary.add(end)
    for row in rows:
        key = scheduled.wire(row)
        if remaining[key]:
            remaining[key] -= 1
            continue
        if (key in remaining or key in detected or type(row) not in DETECTED_ENTITIES
                or row.offset not in boundary or row.length <= 0 or row.offset + row.length not in boundary):
            raise scheduled.fail()
        detected.add(key)
    if any(remaining.values()):
        raise scheduled.fail()


def observed_reply(raw, params, topic, reply):
    if raw is None:
        if reply is not None:
            raise scheduled.fail()
        return
    if (reply is None or type(raw) is not tl.MessageReplyHeader
            or raw.reply_to_scheduled or raw.reply_to_ephemeral or raw.quote
            or raw.quote_text is not None or raw.quote_entities is not None or raw.quote_offset is not None
            or raw.reply_to_peer_id is not None and not scheduled.exact_peer(raw.reply_to_peer_id, params.chat_id)):
        raise scheduled.fail()
    if params.reply_to is not None:
        if raw.reply_to_msg_id != reply:
            raise scheduled.fail()
    elif raw.reply_to_msg_id not in (None, topic):
        raise scheduled.fail()
    if raw.reply_to_top_id is not None and raw.reply_to_top_id != topic:
        raise scheduled.fail()


def confirmation(response, params, request, topic, reply):
    values = scheduled.updates(response)
    if any(isinstance(row, (tl.UpdateNewMessage, tl.UpdateNewChannelMessage)) for row in values):
        raise scheduled.fail()
    messages = [row.message for row in values if type(row) is tl.UpdateNewScheduledMessage]
    mappings = [row for row in values if type(row) is tl.UpdateMessageID]
    if len(messages) != 1:
        raise scheduled.fail()
    raw = messages[0]
    if not isinstance(raw, tl.Message):
        raise scheduled.fail()
    mid = scheduled.number(raw.id)
    # The original RPC may return only the scheduled row. When Telegram also
    # provides a mapping, it must refer to this request and that queue ID.
    if mappings and (len(mappings) != 1 or mappings[0].random_id != request.random_id or mappings[0].id != mid):
        raise scheduled.fail()
    if (raw.out is not True or not scheduled.exact_peer(raw.peer_id, params.chat_id)
            or scheduled.stamp(raw.date) != scheduled.stamp(request.schedule_date)
            or raw.message != request.message or bool(raw.silent) != bool(request.silent)
            or raw.from_scheduled or raw.video_processing_pending
            or any(getattr(raw, field, None) is not None for field in (
                "grouped_id", "saved_peer_id", "fwd_from", "via_bot_id", "via_business_bot_id",
                "quick_reply_shortcut_id", "reply_markup", "effect", "schedule_repeat_period",
                "suggested_post", "paid_message_stars", "guestchat_via_from", "ttl_period"))
            or raw.media is not None and (request.no_webpage or type(raw.media) is not tl.MessageMediaWebPage)):
        raise scheduled.fail()
    observed_entities(raw.entities, request)
    observed_reply(raw.reply_to, params, topic, reply)
    result = message(raw)
    if result is None or result.topic_id != params.topic_id:
        raise scheduled.fail()
    if params.reply_to is None:
        # Telegram uses a native reply header to route an ordinary new topic
        # message. The receipt exposes a reply only for the selected target.
        result.reply_to = None
    result.is_scheduled = True
    return dto.MessageResult(message=result)


async def create(account, client, params, current):
    when = scheduled.date_for_write(params.schedule_at)
    if not isinstance(params.text, str) or not 1 <= len(params.text) <= 4096:
        raise rpc.InvalidParams("Telegram text must contain 1 to 4096 characters.", field="text")
    if params.comment_to is not None or params.effect_id is not None or (
            params.reply_to is not None
            and (params.reply_to.quote_text is not None or params.reply_to.quote_offset is not None)):
        raise rpc.NotSupported("Scheduled Telegram text supports ordinary messages and bare replies.",
                               capability=CAPABILITY)
    topic = identifier(params.topic_id, "topic_id") if params.topic_id is not None else None
    reply = identifier(params.reply_to.message_id, "reply_to.message_id") if params.reply_to else topic
    header = tl.InputReplyToMessage(reply_to_msg_id=reply, top_msg_id=topic) if reply is not None else None
    entities = await entities_to_tl(client, params.text, params.entities)
    writer = Writer(client, current)
    peer = await resolve_chat(client, params.chat_id)
    writer.check()
    if not scheduled.exact_peer(peer, params.chat_id):
        raise scheduled.fail()

    def check_date():
        scheduled.date_for_write(when)

    check_date()
    request = functions.messages.SendMessageRequest(peer=peer, message=params.text, entities=entities,
        reply_to=header, random_id=random_id(params), silent=params.silent, no_webpage=params.no_webpage,
        schedule_date=when)
    # The next mutation of this chat-wide queue must use a fresh list.
    scheduled.changed(account)
    try:
        response = await writer.send_scheduled_text(request, check_date)
        result = confirmation(response, params, request, topic, reply)
    except (Exception, asyncio.CancelledError):
        raise scheduled.unknown() from None
    finally:
        scheduled.changed(account)
    return result
