"""Personal-client commands and exact read-only reply roots; no buttons or receipts."""
import asyncio
import json
import hmac
import re
import secrets
from datetime import UTC, datetime
from time import monotonic

from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.wire import to_wire
from telethon import functions, types as tl, utils

from .self_identity import fresh_self_peer

from .mapping import identifier, message, resolve_chat
from .session import translated

MAX_AUXILIARY = 1024
MAX_CONTEXTS = 128
TTL = 300


def invalidate(account):
    account.data.pop("bot_reply_work", None)
    account.data["bot_reply_ready"] = False


async def drain(account):
    pool = account.data.get("bot_reply_pool")
    if pool is not None and pool["tasks"]:
        await asyncio.shield(asyncio.gather(*tuple(pool["tasks"]), return_exceptions=True))


def fail():
    return rpc.Internal("Telegram returned incomplete or contradictory read metadata.")


def number(value, bits=32):
    if type(value) is not int or not 0 < value < 2**(bits-1):
        raise fail()
    return value


def flag(value):
    if value is not None and type(value) is not bool:
        raise fail()
    return value is True  # Validated whole native constructors only.


def vector(value, limit=MAX_AUXILIARY):
    if not isinstance(value, list) or len(value) > limit:
        raise fail()
    return value


def bounded(value, maximum):
    if len(json.dumps(to_wire(value), ensure_ascii=False, separators=(",", ":")).encode()) > maximum:
        raise rpc.Internal("Telegram returned excessive read metadata.")
    return value


def text(value):
    try:
        valid = isinstance(value, str) and len(value) <= 4096 and len(value.encode()) <= 4096
    except UnicodeError:
        valid = False
    if not valid:
        raise fail()
    return value


class Guard:
    def __init__(self, plugin, account, client, work, state, method):
        self.plugin, self.account, self.client, self.work, self.state = plugin, account, client, work, state
        self.method, self.me, self.expires = method, None, None

    def __getattr__(self, name):
        return getattr(self.client, name)

    def check(self):
        if (self.plugin.accounts.get(self.account.id) is not self.account
                or not self.account.running or self.account.state != "connected"
                or self.account.data.get("client") is not self.client
                or self.account.data.get("bot_reply_work") is not self.work
                or self.account.data.get("bot_reply_ready", True) is not True
                or self.plugin.capabilities is not self.work["caps"]
                or self.plugin.capabilities.get(self.method) is not True):
            raise rpc.Unavailable("This read belongs to an unavailable account run.")
        if self.state["cancelled"]:
            raise rpc.Cancelled()
        if monotonic() >= self.state["deadline"]:
            raise rpc.RpcTimeout()
        if self.expires is not None and monotonic() >= self.expires:
            raise rpc.InvalidParams("This reply cursor expired.", field="cursor")

    async def _await(self, function, *args, **kwargs):
        self.check()
        try:
            return await function(*args, **kwargs)
        finally:
            self.check()

    async def __call__(self, request):
        return await self._await(self.client, request)

    async def get_input_entity(self, peer):
        return await self._await(self.client.get_input_entity, peer)

    async def get_me(self, **kwargs):
        return await self._await(self.client.get_me, **kwargs)

    async def self_identity(self):
        current = await fresh_self_peer(self)
        if not isinstance(current, tl.InputPeerUser):
            raise rpc.AuthRequired()
        uid = number(current.user_id, 64)
        if self.me is not None and self.me != uid or self.work["me"] is not None and self.work["me"] != uid:
            raise rpc.Unavailable("The original Telegram identity changed.")
        self.me = uid
        self.work["me"] = uid


def auxiliary(result):
    for key in ("users", "chats"):
        vector(getattr(result, key, None))


async def full_channel(guard, peer):
    if not isinstance(peer, tl.InputPeerChannel):
        raise rpc.NotSupported("This peer has no supported reply thread.", capability=guard.method)
    number(peer.channel_id, 64)
    result = await guard(functions.channels.GetFullChannelRequest(utils.get_input_channel(peer)))
    if not isinstance(result, tl.messages.ChatFull) or not isinstance(result.full_chat, tl.ChannelFull):
        raise fail()
    auxiliary(result)
    if number(result.full_chat.id, 64) != peer.channel_id:
        raise fail()
    matches = [row for row in result.chats if isinstance(row, tl.Channel) and row.id == peer.channel_id]
    if len(matches) != 1:
        raise fail()
    raw = matches[0]
    number(raw.id, 64)
    if flag(raw.min) or flag(raw.monoforum) or flag(raw.megagroup) == flag(raw.broadcast):
        raise rpc.NotSupported("This channel scope is unsupported.", capability=guard.method)
    return result, raw


async def commands(guard, p):
    bot_id = identifier(p.bot_id, "bot_id", peer=True)
    if bot_id <= 0:
        raise rpc.InvalidParams(field="bot_id")
    peer = await resolve_chat(guard, p.bot_id, field="bot_id")
    if not isinstance(peer, tl.InputPeerUser) or peer.user_id != bot_id:
        raise rpc.NotFound(kind="bot")
    result = await guard(functions.users.GetFullUserRequest(utils.get_input_user(peer)))
    if (not isinstance(result, tl.users.UserFull) or not isinstance(result.full_user, tl.UserFull)
            or number(result.full_user.id, 64) != bot_id):
        raise fail()
    auxiliary(result)
    users = [user for user in result.users if isinstance(user, (tl.User, tl.UserEmpty)) and user.id == bot_id]
    if len(users) != 1 or not isinstance(users[0], tl.User) or flag(users[0].min) or not flag(users[0].bot):
        raise rpc.NotFound("This full bot identity is unavailable.", kind="bot")
    number(users[0].id, 64)
    info = result.full_user.bot_info
    if p.chat_id is not None and p.chat_id != p.bot_id:
        chat = await resolve_chat(guard, p.chat_id)
        if isinstance(chat, tl.InputPeerChat):
            result = await guard(functions.messages.GetFullChatRequest(chat.chat_id))
            if (not isinstance(result, tl.messages.ChatFull) or not isinstance(result.full_chat, tl.ChatFull)
                    or number(result.full_chat.id, 64) != chat.chat_id):
                raise fail()
            auxiliary(result)
            matches = [raw for raw in result.chats if isinstance(raw, tl.Chat) and raw.id == chat.chat_id]
            if len(matches) != 1:
                raise fail()
            number(matches[0].id, 64)
        elif isinstance(chat, tl.InputPeerChannel):
            result, _ = await full_channel(guard, chat)
        else:
            raise rpc.NotSupported("A different private chat cannot provide this bot's commands.", capability="bots.commands")
        infos = vector(result.full_chat.bot_info)
        if any(not isinstance(raw, tl.BotInfo) or type(raw.user_id) is not int or not 0 < raw.user_id < 2**63 for raw in infos):
            raise fail()
        if len({raw.user_id for raw in infos}) != len(infos):
            raise fail()
        selected = [raw for raw in infos if raw.user_id == bot_id]
        if not selected:
            raise rpc.NotFound("This bot has no observed command context in that chat.", kind="bot")
        info = selected[0]
    if not isinstance(info, tl.BotInfo) or info.user_id is not None and (type(info.user_id) is not int or info.user_id != bot_id):
        raise fail()
    rows, names = [], set()
    for raw in vector(info.commands, 128):
        if not isinstance(raw, tl.BotCommand):
            raise fail()
        name, description = text(raw.command), text(raw.description)
        if re.fullmatch(r"[a-z0-9_]{1,32}", name) is None or name in names:
            raise fail()
        names.add(name); rows.append(dto.BotCommand(command=name, description=description))
    return bounded(dto.BotsCommandsResult(commands=rows), 256 * 1024)


def same_channel(peer, channel_id):
    return isinstance(peer, tl.PeerChannel) and type(peer.channel_id) is int and peer.channel_id == channel_id


def raw_message(raw, peer_id):
    if not isinstance(raw, (tl.Message, tl.MessageService)) or not same_channel(raw.peer_id, peer_id):
        raise fail()
    number(raw.id); flag(raw.out)
    if (not isinstance(raw.date, datetime) or raw.date.tzinfo is None or raw.date.utcoffset() is None
            or raw.date.microsecond or not -(2**31) <= int(raw.date.timestamp()) < 2**31
            or getattr(raw, "saved_peer_id", None) is not None or getattr(raw, "quick_reply_shortcut_id", None) is not None
            or getattr(raw, "scheduled", False) is not False):
        raise fail()
    header = raw.reply_to
    if header is not None:
        if not isinstance(header, tl.MessageReplyHeader) or flag(header.reply_to_scheduled):
            raise fail()
        if header.reply_to_peer_id is not None and not same_channel(header.reply_to_peer_id, peer_id):
            raise fail()
        for value in (header.reply_to_msg_id, header.reply_to_top_id):
            if value is not None:
                number(value)
        flag(header.forum_topic)
    return raw


async def addressed(guard, peer, mid):
    result = await guard(functions.channels.GetMessagesRequest(utils.get_input_channel(peer), [tl.InputMessageID(mid)]))
    if not isinstance(result, (tl.messages.Messages, tl.messages.ChannelMessages)):
        raise fail()
    auxiliary(result); vector(result.topics)
    rows = vector(result.messages, 1)
    if not rows or isinstance(rows[0], tl.MessageEmpty):
        raise rpc.NotFound(kind="message")
    raw = raw_message(rows[0], peer.channel_id)
    if raw.id != mid:
        raise fail()
    return raw


def root_only(raw):
    header = raw.reply_to
    if header is not None:
        top = header.reply_to_top_id if header.reply_to_top_id is not None else header.reply_to_msg_id
        if top is not None and top != raw.id:
            raise rpc.InvalidParams("Select the actual thread root, not a reply within another thread.", field="message_id")


async def reply_scope(guard, p, *, broadcast_required=False):
    peer = await resolve_chat(guard, p.chat_id)
    result, entity = await full_channel(guard, peer)
    if broadcast_required and not flag(entity.broadcast):
        raise rpc.NotSupported("Direct comments require a broadcast channel post.", capability=guard.method)
    source = await addressed(guard, peer, identifier(p.message_id, "message_id"))
    root_only(source)
    if flag(entity.megagroup):
        if flag(entity.forum) and not isinstance(getattr(source, "action", None), tl.MessageActionTopicCreate):
            header = source.reply_to
            if header is None or not flag(header.forum_topic) or header.reply_to_top_id != source.id:
                raise rpc.NotSupported("This forum root is not explicitly observable.", capability="replies.list")
        return peer, source, str(utils.get_peer_id(peer)), source, source.id if flag(entity.forum) else None
    # A source broadcast ID is never used as a discussion-group message ID.
    replies = source.replies if isinstance(source, tl.Message) else None
    if (not isinstance(replies, tl.MessageReplies) or not flag(source.post) or not flag(replies.comments)
            or type(replies.channel_id) is not int or not 0 < replies.channel_id < 2**63):
        raise rpc.NotFound("This channel post has no observed discussion.", kind="thread")
    if result.full_chat.linked_chat_id is not None and number(result.full_chat.linked_chat_id, 64) != replies.channel_id:
        raise fail()
    discussion = await guard(functions.messages.GetDiscussionMessageRequest(peer=peer, msg_id=source.id))
    if not isinstance(discussion, tl.messages.DiscussionMessage):
        raise fail()
    auxiliary(discussion); rows = vector(discussion.messages, 200)
    if not rows:
        raise rpc.NotFound(kind="thread")
    previous = 2**31
    for raw in rows:
        raw_message(raw, replies.channel_id)
        if raw.id >= previous:
            raise fail()
        previous = raw.id
    root = rows[-1]  # Native same-peer order + documented discussion-root position.
    forwarded = getattr(root, "fwd_from", None)
    if (not isinstance(forwarded, tl.MessageFwdHeader) or not same_channel(forwarded.from_id, peer.channel_id)
            or number(forwarded.channel_post) != source.id or not same_channel(root.from_id, peer.channel_id)):
        raise fail()
    target_id = str(utils.get_peer_id(tl.PeerChannel(replies.channel_id)))
    target = await resolve_chat(guard, target_id)
    _, group = await full_channel(guard, target)
    if not flag(group.megagroup) or flag(group.forum):
        raise rpc.NotSupported("This discussion group scope is unsupported.", capability=guard.method)
    fresh = await addressed(guard, target, root.id)
    observed = getattr(fresh, "fwd_from", None)
    if (fresh.date != root.date or not same_channel(fresh.from_id, peer.channel_id) or not isinstance(observed, tl.MessageFwdHeader)
            or not same_channel(observed.from_id, peer.channel_id) or number(observed.channel_post) != source.id):
        raise rpc.Unavailable("The discussion root changed. Read the source post again.")
    root_only(fresh)
    return target, fresh, target_id, source, None


def scope_key(p):
    return p.account_id, p.chat_id, p.message_id


def signed_cursor(work, nonce, context):
    payload = json.dumps([nonce, context["scope"], context["target"], context["offset"], context["expires"], work["me"]], separators=(",", ":")).encode()
    return nonce + hmac.digest(work["secret"], payload, "sha256")[:16].hex()


def cursor_input(guard, p):
    work = guard.work
    now = monotonic()
    for key in [key for key, item in work["contexts"].items() if item["expires"] <= now]:
        del work["contexts"][key]
    if p.cursor is None:
        return None
    if not isinstance(p.cursor, str) or re.fullmatch(r"[a-f0-9]{64}", p.cursor) is None:
        raise rpc.InvalidParams(field="cursor")
    context = work["contexts"].get(p.cursor)
    if (context is None or context["scope"] != scope_key(p)
            or not hmac.compare_digest(p.cursor, signed_cursor(work, p.cursor[:32], context))):
        raise rpc.InvalidParams("This cursor does not belong to the original reply thread run.", field="cursor")
    guard.expires = context["expires"]
    return context


def cursor_output(guard, p, target, last, expires):
    guard.check()
    values = guard.work["contexts"]
    for key, item in values.items():
        if item["scope"] == scope_key(p) and item["target"] == target and item["offset"] == last and item["expires"] == expires:
            return key
    if len(values) >= MAX_CONTEXTS:
        raise rpc.Unavailable("Too many live reply cursors. Wait for them to expire.")
    context = {"scope": scope_key(p), "target": target, "offset": last, "expires": expires}
    key = signed_cursor(guard.work, secrets.token_hex(16), context)
    values[key] = context
    return key


async def replies(guard, p):
    context = cursor_input(guard, p)
    expires = context["expires"] if context is not None else monotonic() + TTL
    guard.expires = expires
    peer, root, chat_id, source, topic = await reply_scope(guard, p)
    target = (chat_id, root.id, int(root.date.astimezone(UTC).timestamp()), int(source.date.astimezone(UTC).timestamp()), topic)
    if context is not None and context["target"] != target:
        raise rpc.Unavailable("The reply root changed. Start a new read.")
    offset = context["offset"] if context is not None else 0
    limit = min(p.limit, 100)
    result = await guard(functions.messages.GetRepliesRequest(peer=peer, msg_id=root.id, offset_id=offset,
        offset_date=None, add_offset=0, limit=limit, max_id=0, min_id=0, hash=0))
    if not isinstance(result, (tl.messages.Messages, tl.messages.MessagesSlice, tl.messages.ChannelMessages)):
        raise fail()
    auxiliary(result); vector(result.topics)
    raw_rows = vector(result.messages, limit)
    if not isinstance(result, tl.messages.Messages) and (type(result.count) is not int or not 0 <= result.count < 2**31):
        raise fail()
    previous, values = offset or 2**31, []
    for raw in raw_rows:
        raw_message(raw, peer.channel_id)
        if raw.id >= previous:
            raise fail()
        previous = raw.id
        header = raw.reply_to
        if raw.id == root.id:
            root_only(raw)
            if raw.date != root.date or isinstance(raw, tl.MessageService) != isinstance(root, tl.MessageService):
                raise fail()
            if isinstance(getattr(root, "action", None), tl.MessageActionTopicCreate) and not isinstance(getattr(raw, "action", None), tl.MessageActionTopicCreate):
                raise fail()
            if source.peer_id != root.peer_id:
                origin = getattr(raw, "fwd_from", None)
                if (not same_channel(raw.from_id, source.peer_id.channel_id) or not isinstance(origin, tl.MessageFwdHeader)
                        or not same_channel(origin.from_id, source.peer_id.channel_id) or number(origin.channel_post) != source.id):
                    raise fail()
        else:
            if header is None or (header.reply_to_top_id if header.reply_to_top_id is not None else header.reply_to_msg_id) != root.id:
                raise fail()
        if flag(getattr(header, "forum_topic", None)):
            if header.reply_to_top_id is None and header.reply_to_msg_id is None:
                raise fail()  # Do not let the common mapper invent General=1.
        item = message(raw)
        if item is None or item.chat_id != chat_id or item.topic_id != (str(topic) if topic is not None else None):
            raise fail()
        values.append(item)
    terminal = isinstance(result, tl.messages.Messages) or not raw_rows
    # Validate the complete page before issuing any cursor. Reserve bounded JSON
    # space for the fixed64-character token; never consume live capacity on an
    # oversized/malformed projected result.
    value = dto.RepliesListResult(messages=values, thread_chat_id=chat_id, next_cursor=None,
                                  thread_root_message_id=str(root.id) if source.peer_id != root.peer_id else None)
    bounded(value, 2 * 1024**2 - (128 if not terminal else 0))
    value.next_cursor = None if terminal else cursor_output(guard, p, target, previous, expires)
    return bounded(value, 2 * 1024**2)


async def perform(plugin, account, client, work, pool, state, p, method):
    guard = Guard(plugin, account, client, work, state, method)
    try:
        async with asyncio.timeout(max(0, state["deadline"] - monotonic())):
            guard.check(); await guard.self_identity()
            value = await (commands(guard, p) if method == "bots.commands" else replies(guard, p))
            await guard.self_identity(); guard.check()
            return value
    except (Exception, asyncio.CancelledError) as error:
        if isinstance(error, TimeoutError):
            raise rpc.RpcTimeout() from None
        raise (translated(error) if isinstance(error, Exception) else rpc.Cancelled()) from None
    finally:
        pool["active"] -= 1


async def invoke(plugin, account, client, p, method):
    from . import sign_out
    sign_out.handler_admission(plugin,account,method if "method" in locals() else "native.direct")
    if p.account_id != account.id:
        raise rpc.InvalidParams(field="account_id")
    if method == "bots.commands":
        if identifier(p.bot_id, "bot_id", peer=True) <= 0:
            raise rpc.InvalidParams(field="bot_id")
        if p.chat_id is not None:
            identifier(p.chat_id, "chat_id", peer=True)
    else:
        identifier(p.chat_id, "chat_id", peer=True); identifier(p.message_id, "message_id")
        if type(p.limit) is not int or not 1 <= p.limit <= 200:
            raise rpc.InvalidParams(field="limit")
    pool = account.data.setdefault("bot_reply_pool", {"active": 0, "tasks": set()})
    work = account.data.get("bot_reply_work")
    if work is None or work["client"] is not client or work["caps"] is not plugin.capabilities:
        work = {"client": client, "caps": plugin.capabilities, "contexts": {}, "me": None, "secret": secrets.token_bytes(32)}
        account.data["bot_reply_work"] = work
    state = {"cancelled": False, "deadline": monotonic() + METHODS[method].timeout_seconds}
    Guard(plugin, account, client, work, state, method).check()
    if pool["active"] >= 4:
        raise rpc.Unavailable("Too many bot-command/reply reads are active.")
    pool["active"] += 1
    task = asyncio.create_task(perform(plugin, account, client, work, pool, state, p, method))
    pool["tasks"].add(task)
    def completed(task):
        pool["tasks"].discard(task)
        if not task.cancelled():
            task.exception()
    task.add_done_callback(completed)
    try:
        return await asyncio.shield(task)
    except asyncio.CancelledError:
        state["cancelled"] = True
        raise rpc.Cancelled() from None
