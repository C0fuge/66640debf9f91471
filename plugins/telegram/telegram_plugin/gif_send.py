"""Exactly one original Telegram saved/inline GIF send."""
from datetime import datetime
from time import monotonic

from contact_hub_sdk import errors as rpc, types as dto
from telethon import functions, types as tl
from telethon.tl.alltlobjects import tlobjects

from . import gif_search, raw_transport, sticker_send, topics
from .mapping import identifier, message


def supported():
    return raw_transport.pinned() and all(tlobjects.get(cls.CONSTRUCTOR_ID) is cls for cls in (
        functions.messages.SendInlineBotResultRequest, functions.messages.SendMediaRequest,
        tl.UpdateMessageID, tl.UpdateNewMessage, tl.UpdateNewChannelMessage,
    ))


def unknown():
    return rpc.NetworkError("The GIF may have been sent. Do not retry this attempt automatically.",
                            reason="outcome_unknown", outcome="unknown", retry_safe=False)


def validate(params):
    identifier(params.chat_id, "chat_id", peer=True)
    if params.topic_id is not None:
        identifier(params.topic_id, "topic_id")
    reply = params.reply_to
    if reply is not None:
        identifier(reply.message_id, "reply_to.message_id")
    if (params.schedule_at is not None or reply is not None
            and (reply.quote_text is not None or reply.quote_offset is not None)):
        raise rpc.NotSupported("Only immediate GIF sends and bare replies are supported.", capability="gifs.send")


async def send(guard, params, reference):
    from .saved_gifs import animation

    guard.self_peer = await guard.self_identity()
    peer, broadcast = await sticker_send.destination(guard, params)
    topic = int(params.topic_id) if params.topic_id is not None else None
    reply = int(params.reply_to.message_id) if params.reply_to is not None else topic
    header = tl.InputReplyToMessage(reply, top_msg_id=topic) if reply is not None else None
    inline = isinstance(reference, gif_search.Inline)
    if inline:
        if monotonic() >= reference.expires:
            raise rpc.NotFound(kind="gif")
        request = functions.messages.SendInlineBotResultRequest(
            peer, reference.query_id, reference.result_id, hide_via=True, reply_to=header, silent=params.silent,
        )
    else:
        document = tl.InputDocument(reference.id, reference.access_hash, reference.file_reference)
        request = functions.messages.SendMediaRequest(
            peer, tl.InputMediaDocument(document), "", reply_to=header, silent=params.silent,
        )
    guard.state["gif_send_owner"] = {"sender": guard.sender}
    result = await raw_transport.raw(guard, request, mutation=True)
    raw = None
    if type(result) is tl.UpdateShortSentMessage and result.out is True:
        mid = identifier(str(result.id), "result.id")
    elif type(result) in (tl.Updates, tl.UpdatesCombined):
        updates = result.updates
        if type(updates) is not list or len(updates) > 1024:
            raise unknown()
        ids = [row.id for row in updates if type(row) is tl.UpdateMessageID and row.random_id == request.random_id]
        if len(ids) != 1:
            raise unknown()
        mid = identifier(str(ids[0]), "result.id")
        rows = [row.message for row in updates if type(row) in (tl.UpdateNewMessage, tl.UpdateNewChannelMessage)
                and getattr(row.message, "id", None) == mid]
        if len(rows) > 1:
            raise unknown()
        raw = rows[0] if rows else None
    else:
        raise unknown()
    if raw is None:
        raw = await guard.awaited(guard.client.get_messages, peer, ids=mid)
    sticker_send.ordinary(raw)
    actual_reply = sticker_send.scope(raw, params)
    actual = raw.media.document if type(raw.media) is tl.MessageMediaDocument else None
    parsed = animation(actual)
    source = reference.animation if inline else reference
    expected_document = getattr(source, "id", None)
    if (raw.id != mid or raw.out is not True or topics.flag(raw.post) != broadcast
            or raw.message != "" or raw.entities not in (None, []) or raw.fwd_from is not None
            or raw.reply_markup is not None or getattr(raw, "rich_message", None) is not None
            or getattr(raw, "via_bot_id", None) not in ((None, reference.bot_id) if inline else (None,))
            or (actual_reply.reply_to_msg_id if actual_reply else None) != reply
            or parsed is None or expected_document is not None and actual.id != expected_document
            or not isinstance(raw.date, datetime) or raw.date.utcoffset() is None):
        raise unknown()
    if raw.from_id is not None:
        sender = sticker_send.peer_key(raw.from_id)
        if not (type(raw.from_id) is tl.PeerUser and sender == str(guard.me[0])
                or type(raw.from_id) is tl.PeerChannel and sender == params.chat_id):
            raise unknown()
    item = message(raw)
    if (item is None or item.id != str(mid) or item.chat_id != params.chat_id or item.topic_id != params.topic_id
            or item.media is None or item.media.kind != "gif"):
        raise unknown()
    await guard.self_identity()
    return dto.MessageResult(message=item)
