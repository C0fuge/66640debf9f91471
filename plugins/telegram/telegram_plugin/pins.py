"""One bounded, read-only pinned-message search page from the locked TL layer."""
import base64
import hashlib
import json
import secrets
import struct
from contextlib import contextmanager
from dataclasses import replace

from contact_hub_sdk import errors as rpc, types as dto
from telethon import functions, types as tl

from .mapping import message
from .unread_reactions import scope


def live(account, client, work):
    if (not account.running or account.state != "connected"
            or account.data.get("client") is not client or account.data.get("pin_pages") is not work):
        raise rpc.Unavailable("This pinned-message request belongs to an unavailable account run.")


@contextmanager
def admission(account, client):
    work = account.data.get("pin_pages")
    if work is None or work["client"] is not client:
        work = {"client": client, "nonce": secrets.token_bytes(16), "active": 0}
        account.data["pin_pages"] = work
    live(account, client, work)
    if work["active"] >= 4:
        raise rpc.Unavailable("Too many pinned-message reads are active.")
    work["active"] += 1
    try:
        yield work
    finally:
        work["active"] -= 1


def cursor(p, work, offset):
    key = json.dumps([p.account_id, p.chat_id, p.topic_id], separators=(",", ":")).encode()
    tag = hashlib.blake2s(key, digest_size=16).digest()
    payload = struct.pack(">B16s16sI", 1, tag, work["nonce"], offset)
    return base64.urlsafe_b64encode(payload).decode().rstrip("=")


def boundary(p, work):
    if p.cursor is None:
        return 0
    try:
        if len(p.cursor) != 50:
            raise ValueError()
        data = base64.b64decode(p.cursor + "==", altchars=b"-_", validate=True)
        version, _, _, offset = struct.unpack(">B16s16sI", data)
        if version != 1 or not 0 < offset < 2**31 or cursor(p, work, offset) != p.cursor:
            raise ValueError()
        return offset
    except (ValueError, struct.error):
        raise rpc.InvalidParams("Invalid pinned-message cursor for this account run or thread.", field="cursor") from None


async def list_pinned(account, client, p):
    if type(p.limit) is not int or not 1 <= p.limit <= 200:
        raise rpc.InvalidParams(field="limit")
    with admission(account, client) as work:
        offset = boundary(p, work)
        peer, topic = await scope(client, p, capability="pins.list")
        live(account, client, work)
        limit = min(p.limit, 100)
        result = await client(functions.messages.SearchRequest(peer=peer, q="", filter=tl.InputMessagesFilterPinned(),
            min_date=None, max_date=None, offset_id=offset, add_offset=0, limit=limit,
            max_id=0, min_id=0, hash=0, top_msg_id=topic))
        live(account, client, work)
        if not isinstance(result, (tl.messages.Messages, tl.messages.MessagesSlice, tl.messages.ChannelMessages)):
            raise rpc.Internal("Telegram did not return a pinned-message page.")
        if not isinstance(result.messages, list) or len(result.messages) > limit:
            raise rpc.Internal("Telegram returned an invalid pinned-message page.")
        previous = offset or 2**31
        rows = []
        for raw in result.messages:
            if type(getattr(raw, "id", None)) is not int or not 0 < raw.id < previous:
                raise rpc.Internal("Telegram returned unordered or nonprogressing pinned messages.")
            item = message(raw)
            if item is None or item.chat_id != p.chat_id:
                raise rpc.Internal("Telegram returned an unavailable or foreign pinned message.")
            if topic is not None:
                if (item.topic_id or "1") != str(topic):
                    raise rpc.Internal("Telegram returned a pinned message from a different topic.")
                if item.topic_id is None:
                    item = replace(item, topic_id=str(topic))
            rows.append(item)
            previous = raw.id
        terminal = isinstance(result, tl.messages.Messages) or not rows or previous == 1
        return dto.PagedMessagesResult(messages=rows, next_cursor=None if terminal else cursor(p, work, previous))
