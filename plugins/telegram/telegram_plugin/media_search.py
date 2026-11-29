"""Bounded read-only native media searches, with original-run opaque cursors."""
import base64
import hashlib
import hmac
import json
import secrets
import struct
from contextlib import contextmanager
from dataclasses import replace

from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.wire import to_wire
from telethon import functions, types as tl

from .mapping import message
from .unread_reactions import scope

FILTERS = {
    "photo": tl.InputMessagesFilterPhotos,
    "video": tl.InputMessagesFilterVideo,
    "music": tl.InputMessagesFilterMusic,
    "voice": tl.InputMessagesFilterVoice,
    "document": tl.InputMessagesFilterDocument,
    "link": tl.InputMessagesFilterUrl,
    "gif": tl.InputMessagesFilterGif,
    "round": tl.InputMessagesFilterRoundVideo,
}
MAX_QUERY_BYTES = 8192
MAX_RESULT_BYTES = 4 * 1024**2
MAX_AUXILIARY = 1024


def live(account, client, work):
    if (not account.running or account.state != "connected" or account.data.get("client") is not client
            or account.data.get("media_pages") is not work):
        raise rpc.Unavailable("This media search belongs to an unavailable account run.")


@contextmanager
def admission(account, client):
    work = account.data.get("media_pages")
    if work is None or work["client"] is not client:
        work = {"client": client, "secret": secrets.token_bytes(32), "active": 0}
        account.data["media_pages"] = work
    live(account, client, work)
    if work["active"] >= 4:
        raise rpc.Unavailable("Too many media searches are active.")
    work["active"] += 1
    try:
        yield work
    finally:
        work["active"] -= 1


class _ScopedClient:
    """Keep the shared peer/topic resolver read-only and check each actual await."""
    def __init__(self, account, client, work):
        self.account, self.client, self.work = account, client, work

    def __getattr__(self, name):
        return getattr(self.client, name)

    async def _read(self, operation, *args, **kwargs):
        live(self.account, self.client, self.work)
        result = await operation(*args, **kwargs)
        live(self.account, self.client, self.work)
        return result

    async def __call__(self, request):
        return await self._read(self.client, request)

    async def get_input_entity(self, peer):
        return await self._read(self.client.get_input_entity, peer)

    async def get_me(self, **kwargs):
        return await self._read(self.client.get_me, **kwargs)


def cursor(p, work, offset):
    key = json.dumps([p.account_id, p.chat_id, p.topic_id, p.kind, p.query], separators=(",", ":")).encode()
    payload = struct.pack(">B16sI", 1, hashlib.blake2s(key, digest_size=16).digest(), offset)
    signature = hmac.digest(work["secret"], payload, "sha256")[:16]
    return base64.urlsafe_b64encode(payload + signature).decode().rstrip("=")


def boundary(p, work):
    if p.cursor is None:
        return 0
    try:
        if not isinstance(p.cursor, str) or len(p.cursor) != 50:
            raise ValueError()
        data = base64.b64decode(p.cursor + "==", altchars=b"-_", validate=True)
        version, _, offset, _ = struct.unpack(">B16sI16s", data)
        if version != 1 or not 0 < offset < 2**31 or not hmac.compare_digest(cursor(p, work, offset), p.cursor):
            raise ValueError()
        return offset
    except (ValueError, TypeError, struct.error):
        raise rpc.InvalidParams("Invalid media-search cursor for this account run, thread, kind or query.", field="cursor") from None


def parameters(p):
    if type(p.limit) is not int or not 1 <= p.limit <= 200:
        raise rpc.InvalidParams(field="limit")
    if not isinstance(p.kind, str) or p.kind not in FILTERS:
        raise rpc.NotSupported("Unsupported Telegram media-search kind.", capability="media.search")
    if p.query is not None:
        try:
            valid = isinstance(p.query, str) and len(p.query) <= MAX_QUERY_BYTES and len(p.query.encode()) <= MAX_QUERY_BYTES
        except UnicodeError:
            valid = False
        if not valid:
            raise rpc.InvalidParams("Invalid or excessive media-search query.", field="query")


def available(raw, kind):
    if not isinstance(raw, tl.Message):
        return False
    if kind == "link":
        # Native Url search is authoritative. A link hit is a message, not a
        # fabricated attachment; links need not have a downloaded web preview.
        return True
    media = raw.media
    if kind == "photo":
        return isinstance(media, tl.MessageMediaPhoto) and isinstance(media.photo, tl.Photo)
    # Document-family native filters may overlap; do not silently refilter hits
    # using the DTO's presentation kind and thereby lose native continuation.
    return isinstance(media, tl.MessageMediaDocument) and isinstance(media.document, tl.Document)


async def search(account, client, p):
    parameters(p)
    with admission(account, client) as work:
        offset = boundary(p, work)
        peer, topic = await scope(_ScopedClient(account, client, work), p, capability="media.search")
        live(account, client, work)
        limit = min(p.limit, 100)
        result = await client(functions.messages.SearchRequest(peer=peer, q=p.query if p.query is not None else "",
            filter=FILTERS[p.kind](), min_date=None, max_date=None, offset_id=offset, add_offset=0,
            limit=limit, max_id=0, min_id=0, hash=0, top_msg_id=topic))
        live(account, client, work)
        if not isinstance(result, (tl.messages.Messages, tl.messages.MessagesSlice, tl.messages.ChannelMessages)):
            raise rpc.Internal("Telegram did not return a media-search page.")
        if not isinstance(result.messages, list) or len(result.messages) > limit:
            raise rpc.Internal("Telegram returned an invalid media-search page.")
        if not isinstance(result, tl.messages.Messages) and (type(result.count) is not int or result.count < 0):
            raise rpc.Internal("Telegram returned an invalid media-search count.")
        if any(not isinstance(getattr(result, field, None), list) or len(getattr(result, field)) > MAX_AUXILIARY
               for field in ("users", "chats", "topics")):
            raise rpc.Internal("Telegram returned excessive or invalid media-search peer metadata.")
        previous = offset or 2**31
        rows = []
        for raw in result.messages:
            if type(getattr(raw, "id", None)) is not int or not 0 < raw.id < previous:
                raise rpc.Internal("Telegram returned unordered or nonprogressing media-search messages.")
            item = message(raw) if available(raw, p.kind) else None
            if item is None or item.chat_id != p.chat_id:
                raise rpc.Internal("Telegram returned unavailable or foreign media-search messages.")
            if topic is not None:
                if (item.topic_id or "1") != str(topic):
                    raise rpc.Internal("Telegram returned media from a different topic.")
                if item.topic_id is None:
                    item = replace(item, topic_id=str(topic))
            rows.append(item)
            previous = raw.id
        # Count/inexact and a short slice are not exhaustion evidence. Every
        # nonempty slice can advance by its last exclusive message ID.
        terminal = isinstance(result, tl.messages.Messages) or not rows or previous == 1
        body = dto.PagedMessagesResult(messages=rows, next_cursor=None if terminal else cursor(p, work, previous))
        if len(json.dumps(to_wire(body), ensure_ascii=False, separators=(",", ":")).encode()) > MAX_RESULT_BYTES:
            raise rpc.Internal("Telegram returned excessive media-search metadata.")
        live(account, client, work)
        return body
