"""One original Telegram scheduled text, file, or album confirmation."""
import asyncio
import re

from contact_hub_sdk import errors as rpc, types as dto
from telethon import functions, types as tl

from . import scheduled
from .mapping import entities_to_tl, identifier, message, resolve_chat
from .round_video_transport import Writer
from .send import random_id


CAPABILITY = "send.schedule"
FILE_CAPABILITY = "send.schedule_file"
ALBUM_CAPABILITY = "send.schedule_album"
ATTACHMENT_APIS = {FILE_CAPABILITY: (1, 19, 0), ALBUM_CAPABILITY: (1, 20, 0)}
_API_VERSION = re.compile(
    r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)"
    r"(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
)


def stable_native_api_version(raw):
    match = _API_VERSION.fullmatch(raw) if type(raw) is str else None
    if match is None:
        return None
    try:
        version = tuple(int(value) for value in match.groups())
    except ValueError:
        return None
    return version


def supports_native_api(plugin, minimum):
    init, manifest = plugin.init_params, plugin.manifest
    if type(init) is not dto.InitializeParams or type(manifest) is not dto.Manifest:
        return False
    own = stable_native_api_version(plugin.api_version)
    core = stable_native_api_version(init.api_version)
    return (manifest.id == "telegram" and manifest.api_version == plugin.api_version
            and own is not None and core is not None and core == plugin.core_api_version
            and own[0] == core[0] == minimum[0] and own >= minimum and core >= minimum)


def observe_native_api(plugin, minimum):
    if not supports_native_api(plugin, minimum):
        return None
    init, manifest = plugin.init_params, plugin.manifest
    return init, init.api_version, plugin.core_api_version, manifest, plugin.api_version, plugin._conn


def same_attachment_api(plugin, capability, observed):
    if observed is None or plugin._scheduled_attachment_apis.get(capability) is not observed:
        return False
    init, raw_core, core, manifest, own, conn = observed
    return (plugin.init_params is init and init.api_version == raw_core and plugin.core_api_version == core
            and plugin.manifest is manifest and manifest.api_version == plugin.api_version == own
            and plugin._conn is conn)


def require_immediate(params):
    if params.schedule_at is not None:
        raise rpc.NotSupported("Telegram can schedule text in this client.", capability=CAPABILITY)


def observed_reply(raw, params, topic, reply):
    if raw is None:
        if reply is not None:
            raise scheduled.fail()
        return
    if (reply is None or type(raw) is not tl.MessageReplyHeader
            or raw.reply_to_scheduled or raw.reply_to_ephemeral or raw.quote
            or any(getattr(raw, field, None) is not None for field in (
                "quote_text", "quote_entities", "quote_offset", "quote_rich", "todo_item_id",
                "poll_option", "reply_from", "reply_media"))
            or raw.reply_to_peer_id is not None and not scheduled.exact_peer(raw.reply_to_peer_id, params.chat_id)):
        raise scheduled.fail()
    if params.reply_to is not None:
        if raw.reply_to_msg_id != reply:
            raise scheduled.fail()
    elif raw.reply_to_msg_id not in (None, topic):
        raise scheduled.fail()
    if raw.reply_to_top_id is not None and raw.reply_to_top_id != topic:
        raise scheduled.fail()


def creation_updates(response):
    values = scheduled.updates(response)
    if any(isinstance(row, (tl.UpdateNewMessage, tl.UpdateNewChannelMessage)) for row in values):
        raise scheduled.fail()
    messages = [row.message for row in values if type(row) is tl.UpdateNewScheduledMessage]
    mappings = [row for row in values if type(row) is tl.UpdateMessageID]
    return values, messages, mappings


def confirmed_row(raw, params, request, sent):
    if not isinstance(raw, tl.Message):
        raise scheduled.fail()
    if (raw.out is not True or not scheduled.exact_peer(raw.peer_id, params.chat_id)
            or scheduled.stamp(raw.date) != scheduled.stamp(request.schedule_date)
            or raw.message != sent.message or bool(raw.silent) != bool(request.silent)
            or raw.from_scheduled or raw.video_processing_pending
            or any(getattr(raw, field, None) is not None for field in (
                "saved_peer_id", "fwd_from", "via_bot_id", "via_business_bot_id",
                "quick_reply_shortcut_id", "reply_markup", "effect", "schedule_repeat_period",
                "suggested_post", "paid_message_stars", "guestchat_via_from", "ttl_period", "rich_message"))):
        raise scheduled.fail()
    scheduled.observed_entities(raw.entities, sent.message, sent.entities)
    header = request.reply_to
    observed_reply(raw.reply_to, params, header.top_msg_id if header else None,
                   header.reply_to_msg_id if header else None)
    result = message(raw)
    if result is None or result.topic_id != params.topic_id:
        raise scheduled.fail()
    if params.reply_to is None:
        # Telegram uses a native reply header to route an ordinary new topic
        # message. The receipt exposes a reply only for the selected target.
        result.reply_to = None
    result.is_scheduled = True
    return result


def confirmed_message(response, params, request):
    values, messages, mappings = creation_updates(response)
    if len(messages) != 1 or not isinstance(messages[0], tl.Message):
        raise scheduled.fail()
    raw = messages[0]
    mid = scheduled.number(raw.id)
    # The original RPC may return only the scheduled row. When Telegram also
    # provides a mapping, it must refer to this request and that queue ID.
    if (mappings and (len(mappings) != 1 or mappings[0].random_id != request.random_id or mappings[0].id != mid)
            or raw.grouped_id is not None or scheduled.removed(values, params.chat_id, mid)):
        raise scheduled.fail()
    return raw, confirmed_row(raw, params, request, request)


def confirmed_album(response, params, request):
    values, messages, mappings = creation_updates(response)
    inputs = request.multi_media
    if not 2 <= len(inputs) <= 10 or len(messages) != len(inputs) or len(mappings) != len(inputs):
        raise scheduled.fail()
    ids = {mapping.random_id: scheduled.number(mapping.id) for mapping in mappings}
    if set(ids) != {item.random_id for item in inputs} or len(set(ids.values())) != len(inputs):
        raise scheduled.fail()
    by_id = {}
    group = None
    for raw in messages:
        if not isinstance(raw, tl.Message):
            raise scheduled.fail()
        mid, member_group = scheduled.number(raw.id), raw.grouped_id
        if (mid in by_id or type(member_group) is not int or not member_group
                or group is not None and member_group != group or scheduled.removed(values, params.chat_id, mid)):
            raise scheduled.fail()
        group = member_group
        by_id[mid] = raw
    if set(by_id) != set(ids.values()):
        raise scheduled.fail()
    result = []
    for sent in inputs:
        raw = by_id[ids[sent.random_id]]
        result.append((raw, confirmed_row(raw, params, request, sent)))
    return result


def confirmation(response, params, request):
    raw, result = confirmed_message(response, params, request)
    if raw.media is not None and (request.no_webpage or type(raw.media) is not tl.MessageMediaWebPage):
        raise scheduled.fail()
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
        result = confirmation(response, params, request)
    except (Exception, asyncio.CancelledError):
        raise scheduled.unknown() from None
    finally:
        scheduled.changed(account)
    return result
