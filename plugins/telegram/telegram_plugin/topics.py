"""Bounded ordinary-forum topic observations; no hydration, cache or writes."""
import base64
import hashlib
import hmac
import json
import secrets
import struct
from contextlib import contextmanager
from datetime import UTC, datetime

from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.wire import to_wire
from telethon import functions, types as tl, utils

from .mapping import draft, resolve_chat

MAX_AUXILIARY = 1024
MAX_TEXT_BYTES = 32768
MAX_RESULT_BYTES = 4 * 1024**2
FORMAT = struct.Struct(">B16sBiii16s")


def live(account, client, work):
    if (not account.running or account.state != "connected" or account.data.get("client") is not client
            or account.data.get("topic_pages") is not work):
        raise rpc.Unavailable("This topic read belongs to an unavailable account run.")


@contextmanager
def admission(account, client):
    work = account.data.get("topic_pages")
    if work is None or work["client"] is not client:
        work = {"client": client, "secret": secrets.token_bytes(32), "active": 0}
        account.data["topic_pages"] = work
    live(account, client, work)
    if work["active"] >= 4:
        raise rpc.Unavailable("Too many topic reads are active.")
    work["active"] += 1
    try:
        yield work
    finally:
        work["active"] -= 1


class _ScopedClient:
    def __init__(self, account, client, work):
        self.account, self.client, self.work = account, client, work

    def __getattr__(self, name):
        return getattr(self.client, name)

    async def get_input_entity(self, peer):
        live(self.account, self.client, self.work)
        value = await self.client.get_input_entity(peer)
        live(self.account, self.client, self.work)
        return value

    async def get_me(self, **kwargs):
        live(self.account, self.client, self.work)
        value = await self.client.get_me(**kwargs)
        live(self.account, self.client, self.work)
        return value


def flag(value):
    if value is None:
        return False  # An absent native flag in a FULL constructor means false.
    if type(value) is not bool:
        raise rpc.Internal("Telegram returned an invalid topic flag.")
    return value


def integer(value, *, positive=False, maximum=2**31-1):
    if type(value) is not int or not (1 if positive else 0) <= value <= maximum:
        raise rpc.Internal("Telegram returned an invalid topic integer.")
    return value


def text(value):
    try:
        valid = isinstance(value, str) and len(value) <= MAX_TEXT_BYTES and len(value.encode()) <= MAX_TEXT_BYTES
    except UnicodeError:
        valid = False
    if not valid:
        raise rpc.Internal("Telegram returned excessive or invalid topic text.")
    return value


def seconds(value):
    if not isinstance(value, datetime) or value.tzinfo is None or value.utcoffset() is None or value.microsecond:
        raise rpc.Internal("Telegram returned an unavailable topic date.")
    stamp = int(value.timestamp())
    if not -(2**31) <= stamp < 2**31:
        raise rpc.Internal("Telegram returned an invalid topic date.")
    return stamp


def cursor(p, work, mode, date, message_id, topic_id, fingerprint):
    scope = json.dumps([p.account_id, p.chat_id], separators=(",", ":")).encode()
    payload = FORMAT.pack(1, hashlib.blake2s(scope, digest_size=16).digest(), mode, date, message_id, topic_id, fingerprint)
    return base64.urlsafe_b64encode(payload + hmac.digest(work["secret"], payload, "sha256")[:16]).decode().rstrip("=")


def boundary(p, work):
    if p.cursor is None:
        return None
    try:
        if not isinstance(p.cursor, str) or len(p.cursor) != 83:
            raise ValueError()
        data = base64.b64decode(p.cursor + "=", altchars=b"-_", validate=True)
        version, _, mode, date, mid, tid, fingerprint = FORMAT.unpack(data[:-16])
        if (version != 1 or mode not in (0, 1) or not 0 < mid < 2**31 or not 0 < tid < 2**31
                or not hmac.compare_digest(cursor(p, work, mode, date, mid, tid, fingerprint), p.cursor)):
            raise ValueError()
        return mode, date, mid, tid, fingerprint
    except (ValueError, TypeError, struct.error):
        raise rpc.InvalidParams("Invalid topic cursor for this account run or chat.", field="cursor") from None


async def forum(account, client, work, p):
    peer = await resolve_chat(_ScopedClient(account, client, work), p.chat_id)
    live(account, client, work)
    if not isinstance(peer, tl.InputPeerChannel):
        raise rpc.NotSupported("Only ordinary supergroup forums are supported.", capability="topics")
    result = await client(functions.channels.GetChannelsRequest(id=[utils.get_input_channel(peer)]))
    live(account, client, work)
    if (not isinstance(result, (tl.messages.Chats, tl.messages.ChatsSlice)) or not isinstance(result.chats, list)
            or len(result.chats) != 1 or not isinstance(result.chats[0], tl.Channel)
            or type(result.chats[0].id) is not int or result.chats[0].id != peer.channel_id or flag(result.chats[0].min)):
        raise rpc.Internal("Telegram did not return the exact full forum peer.")
    value = result.chats[0]
    if not flag(value.megagroup) or not flag(value.forum) or flag(value.monoforum) or flag(value.broadcast):
        raise rpc.NotSupported("Only ordinary supergroup forums are supported.", capability="topics")
    return peer


def exact_peer(value, chat_id):
    return (isinstance(value, tl.PeerChannel) and type(value.channel_id) is int
            and 0 < value.channel_id < 2**63 and str(utils.get_peer_id(value)) == chat_id)


def observed_draft(raw, chat_id, topic_id):
    if raw is None:
        return None
    if not isinstance(raw, (tl.DraftMessage, tl.DraftMessageEmpty)):
        raise rpc.Internal("Telegram returned an invalid topic draft.")
    if raw.date is not None:
        seconds(raw.date)
    if isinstance(raw, tl.DraftMessageEmpty):
        return draft(raw, snapshot=True)
    text(raw.message)
    if any(getattr(raw, field, None) is not None for field in ("media", "effect", "suggested_post", "rich_message")):
        return None  # No full text-only representation for this native draft.
    if raw.entities is not None:
        if not isinstance(raw.entities, list) or len(raw.entities) > MAX_AUXILIARY:
            raise rpc.Internal("Telegram returned excessive topic draft entities.")
        for entity in raw.entities:
            integer(getattr(entity, "offset", None)); integer(getattr(entity, "length", None))
            for field in ("url", "language"):
                value = getattr(entity, field, None)
                if value is not None:
                    text(value)
    reply = raw.reply_to
    if reply is not None:
        if not isinstance(reply, tl.InputReplyToMessage) or any(getattr(reply, field, None) is not None for field in
                ("monoforum_peer_id", "quote_text", "quote_entities", "quote_offset", "todo_item_id", "poll_option", "quote_rich")):
            return None
        target = reply.reply_to_peer_id
        if target is not None and (not isinstance(target, tl.InputPeerChannel) or type(target.channel_id) is not int
                or str(utils.get_peer_id(target)) != chat_id):
            return None
        if reply.top_msg_id is not None and integer(reply.top_msg_id, positive=True) != topic_id:
            return None
        integer(reply.reply_to_msg_id, positive=True)
    return draft(raw, str(topic_id))


def top_message(messages, chat_id, topic_id, mid):
    matches = [raw for raw in messages if getattr(raw, "id", None) == mid]
    if not matches:
        return None, None
    if len(matches) != 1:
        raise rpc.Internal("Telegram returned an ambiguous topic top message.")
    raw = matches[0]
    if isinstance(raw, tl.MessageEmpty):
        return None, None
    if not isinstance(raw, (tl.Message, tl.MessageService)) or not exact_peer(raw.peer_id, chat_id):
        raise rpc.Internal("Telegram returned a foreign topic top message.")
    header = raw.reply_to
    actual = 1
    if header is not None and flag(getattr(header, "forum_topic", None)):
        actual = header.reply_to_top_id or header.reply_to_msg_id or 1
    if isinstance(getattr(raw, "action", None), tl.MessageActionTopicCreate):
        actual = raw.id
    if type(actual) is not int or actual != topic_id:
        raise rpc.Internal("Telegram returned a top message for a different topic.")
    if raw.date is None:
        return None, None
    seconds(raw.date)
    preview = getattr(raw, "message", None)
    if preview is not None:
        text(preview)
    return raw.date, preview


async def list_topics(account, client, p):
    limit = 32 if p.limit is None else p.limit
    if type(limit) is not int or not 1 <= limit <= 200:
        raise rpc.InvalidParams(field="limit")
    with admission(account, client) as work:
        prior = boundary(p, work)
        peer = await forum(account, client, work, p)
        result = await client(functions.messages.GetForumTopicsRequest(peer=peer,
            offset_date=datetime.fromtimestamp(prior[1], UTC) if prior else None,
            offset_id=prior[2] if prior else 0, offset_topic=prior[3] if prior else 0, limit=min(limit, 100)))
        live(account, client, work)
        if not isinstance(result, tl.messages.ForumTopics):
            raise rpc.Internal("Telegram did not return a topic page.")
        count = integer(result.count)
        mode = int(flag(result.order_by_create_date))
        if prior and mode != prior[0]:
            raise rpc.Internal("Telegram changed topic ordering during pagination.")
        if not isinstance(result.topics, list) or len(result.topics) > min(limit, 100) or len(result.topics) > count:
            raise rpc.Internal("Telegram returned an invalid topic page.")
        for field in ("messages", "users", "chats"):
            if not isinstance(getattr(result, field, None), list) or len(getattr(result, field)) > MAX_AUXILIARY:
                raise rpc.Internal("Telegram returned excessive topic metadata.")
        for raw in result.messages:
            if not isinstance(raw, (tl.Message, tl.MessageService, tl.MessageEmpty)):
                raise rpc.Internal("Telegram returned invalid topic message metadata.")
            integer(raw.id, positive=True)
        rows, seen, keys, dates = [], set(), [], []
        for raw in result.topics:
            if not isinstance(raw, tl.ForumTopic) or flag(raw.short) or flag(raw.title_missing):
                raise rpc.Internal("Telegram returned incomplete or deleted topic information.")
            tid = integer(raw.id, positive=True)
            if tid in seen or not exact_peer(raw.peer, p.chat_id):
                raise rpc.Internal("Telegram returned duplicate or foreign topics.")
            seen.add(tid)
            if tid != 1 and flag(raw.hidden):
                raise rpc.Internal("Telegram returned a hidden non-General topic.")
            created = seconds(raw.date)
            mid = integer(raw.top_message)
            color = integer(raw.icon_color, maximum=0xffffff)
            icon = str(integer(raw.icon_emoji_id, positive=True, maximum=2**63-1)) if raw.icon_emoji_id is not None else None
            read = integer(raw.read_inbox_max_id)
            integer(raw.read_outbox_max_id); integer(raw.unread_poll_votes_count)
            at, preview = top_message(result.messages, p.chat_id, tid, mid) if mid else (None, None)
            rows.append(dto.Topic(id=str(tid), chat_id=p.chat_id, title=text(raw.title), icon_color=color,
                icon_custom_emoji_id=icon, is_general=tid == 1, unread_count=integer(raw.unread_count),
                unread_mentions=integer(raw.unread_mentions_count), unread_reactions=integer(raw.unread_reactions_count),
                pinned=flag(raw.pinned), closed=flag(raw.closed), hidden=flag(raw.hidden),
                read_inbox_max_id=str(read) if read else None, last_message_at=at, last_message_preview=preview,
                draft=observed_draft(raw.draft, p.chat_id, tid)))
            keys.append((tid, mid, created)); dates.append(created if mode else seconds(at) if at is not None else None)
        fingerprint = hashlib.blake2s(json.dumps(keys, separators=(",", ":")).encode(), digest_size=16).digest()
        terminal = not rows or prior is None and len(rows) == count
        next_cursor = None
        if not terminal:
            if any(not mid for _, mid, _ in keys):
                raise rpc.Internal("Telegram returned an unavailable nonterminal topic top message.")
            tid, mid, _ = keys[-1]
            date = dates[-1]
            if not mid or date is None or prior and ((date, mid, tid) == prior[1:4] or fingerprint == prior[4]):
                raise rpc.Internal("Telegram returned an unavailable or nonprogressing topic boundary.")
            next_cursor = cursor(p, work, mode, date, mid, tid, fingerprint)
        body = dto.TopicsListResult(topics=rows, next_cursor=next_cursor)
        if len(json.dumps(to_wire(body), ensure_ascii=False, separators=(",", ":")).encode()) > MAX_RESULT_BYTES:
            raise rpc.Internal("Telegram returned excessive topic metadata.")
        live(account, client, work)
        return body
