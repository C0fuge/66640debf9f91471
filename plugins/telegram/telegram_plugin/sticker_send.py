"""One original-issued ordinary sticker attempt; never replay or refresh a Doc."""
import asyncio
from dataclasses import replace
from datetime import datetime
from time import monotonic

from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from telethon import errors as tg, functions, types as tl, utils

from . import stickers, topics, topic_manage, sticker_writes
from .bot_replies import bounded
from .mapping import identifier, message, resolve_chat
from .session import translated
from .user_lists import unknown_marker


def invalidate(account):
    work = account.data.pop("sticker_send_work", None)
    if work is not None and "state" in work:
        work["state"]["cancelled"] = True
    account.data["sticker_send_ready"] = False


async def drain(account):
    tasks = account.data.get("sticker_send_tasks")
    if tasks:
        await asyncio.shield(asyncio.gather(*tuple(tasks), return_exceptions=True))


def unknown(error=None):
    data = {"reason": "outcome_unknown", "outcome": "unknown", "retry_safe": False}
    text = "The sticker may have been sent. Do not resend this attempt automatically."
    if isinstance(error, rpc.FloodWait):
        return rpc.PluginError(text, code=error.code, seconds=error.seconds, **data)
    if isinstance(error, (rpc.RpcTimeout, TimeoutError)):
        return rpc.RpcTimeout(text, **data)
    return rpc.NetworkError(text, **data)


def fail():
    return rpc.Internal("Telegram returned an unconfirmed sticker result.")


def peer_key(peer):
    for cls, field in ((tl.PeerUser, "user_id"), (tl.PeerChat, "chat_id"), (tl.PeerChannel, "channel_id"),
                       (tl.InputPeerUser, "user_id"), (tl.InputPeerChat, "chat_id"), (tl.InputPeerChannel, "channel_id")):
        if isinstance(peer, cls):
            value = getattr(peer, field)
            if type(value) is int and 0 < value < 2**63:
                return str(utils.get_peer_id(peer))
    raise fail()


class Guard:
    def __init__(self, plugin, account, client, work, state):
        self.plugin, self.account, self.client, self.work, self.state = plugin, account, client, work, state
        self.account_id, self.catalog, self.me = account.id, work["catalog"], work["me"]
        self.self_peer = None

    def __getattr__(self, name):
        return getattr(self.client, name)

    def check(self):
        if (self.account.id != self.account_id or self.plugin.accounts.get(self.account_id) is not self.account
                or not self.account.running or self.account.state != "connected"
                or self.account.data.get("client") is not self.client
                or self.account.data.get("sticker_send_work") is not self.work
                or self.account.data.get("sticker_send_ready", True) is not True
                or self.account.data.get("sticker_catalog") is not self.catalog or self.catalog.me != self.me
                or self.plugin.capabilities is not self.work["caps"] or self.work["caps"].get("stickers.send") is not True):
            raise rpc.Unavailable("This sticker attempt belongs to an unavailable account run.")
        self.catalog.check_public(self.state["epoch"])
        if self.state.get("writer") is not None:
            self.state["writer"].check()
        if monotonic() >= self.state["deadline"]:
            raise rpc.RpcTimeout()
        if self.state["cancelled"]:
            raise rpc.Cancelled()

    async def awaited(self, function, *args, **kwargs):
        self.check()
        try:
            return await function(*args, **kwargs)
        finally:
            self.check()

    async def call(self, request):
        return await self.awaited(self.client, request)

    async def get_input_entity(self, peer):
        value = await self.awaited(self.client.get_input_entity, peer)
        # InputPeerSelf has no numeric peer identity/access hash. Use only the
        # actual preflight GetMe observation, never utils.get_peer_id(Self).
        return self.self_peer if isinstance(value, tl.InputPeerSelf) else value

    async def self_identity(self):
        value = await self.awaited(self.client.get_me)
        if (not isinstance(value, tl.User) or value.is_self is not True or value.min is not None and value.min is not False
                or type(value.id) is not int or value.id != self.me):
            raise rpc.Unavailable("The original Telegram sticker identity changed.")
        self.self_peer = utils.get_input_peer(value, allow_self=False)
        if not isinstance(self.self_peer, tl.InputPeerUser) or self.self_peer.user_id != self.me:
            raise rpc.Unavailable("The original Telegram sticker identity changed.")


def scope(raw, p):
    if (not isinstance(raw, (tl.Message, tl.MessageService)) or type(raw.id) is not int or not 0 < raw.id < 2**31
            or peer_key(raw.peer_id) != p.chat_id or getattr(raw, "saved_peer_id", None) is not None
            or getattr(raw, "scheduled", False) is not False or topics.flag(getattr(raw, "from_scheduled", None))):
        raise fail()
    header, actual = raw.reply_to, None
    if header is not None:
        if not isinstance(header, tl.MessageReplyHeader) or any(getattr(header, name, None) is not None for name in
                ("quote_text", "quote_entities", "quote_offset", "monoforum_peer_id", "todo_item_id", "poll_option", "quote_rich")):
            raise fail()
        if topics.flag(header.reply_to_scheduled) or topics.flag(header.reply_to_ephemeral):
            raise fail()
        identifier(str(header.reply_to_msg_id), "reply")
        if header.reply_to_peer_id is not None and peer_key(header.reply_to_peer_id) != p.chat_id:
            raise fail()
        if topics.flag(header.forum_topic):
            actual = header.reply_to_top_id if header.reply_to_top_id is not None else header.reply_to_msg_id
            identifier(str(actual), "topic")
        elif header.reply_to_top_id is not None:
            raise fail()
    if (str(actual) if actual is not None else None) != p.topic_id:
        raise fail()
    return header


def ordinary(raw):
    if not isinstance(raw, tl.Message):
        raise fail()
    for value in (getattr(raw, "ttl_period", None), getattr(raw.media, "ttl_seconds", None)):
        if value is not None and (type(value) is not int or value != 0):
            raise rpc.NotSupported("Ephemeral sticker messages are unsupported.", capability="stickers.send")
    if topics.flag(getattr(raw.media, "view_once", None)):
        raise rpc.NotSupported("Ephemeral sticker messages are unsupported.", capability="stickers.send")


async def destination(guard, p):
    peer = await resolve_chat(guard, p.chat_id)
    guard.check()
    if peer_key(peer) != p.chat_id:
        raise fail()
    broadcast = False
    if isinstance(peer, tl.InputPeerChannel):
        result = await guard.call(functions.channels.GetChannelsRequest(id=[utils.get_input_channel(peer)]))
        if (not isinstance(result, (tl.messages.Chats, tl.messages.ChatsSlice)) or not isinstance(result.chats, list)
                or len(result.chats) != 1 or not isinstance(result.chats[0], tl.Channel)):
            raise fail()
        channel = result.chats[0]
        if type(channel.id) is not int or channel.id != peer.channel_id or topics.flag(channel.min) or topics.flag(channel.monoforum):
            raise rpc.NotSupported("Only an exact ordinary channel or group is supported.", capability="stickers.send")
        broadcast, group, forum = topics.flag(channel.broadcast), topics.flag(channel.megagroup), topics.flag(channel.forum)
        if broadcast:
            if group or forum or p.topic_id is not None:
                raise rpc.NotSupported("Broadcast topic routing is unsupported.", capability="stickers.send")
            rights = channel.admin_rights
            if not topics.flag(channel.creator) and not (isinstance(rights, tl.ChatAdminRights) and topics.flag(rights.post_messages)):
                raise rpc.Forbidden("The original account has no observed channel posting right.")
        elif not group or forum != (p.topic_id is not None):
            raise rpc.NotSupported("Select an explicit ordinary forum topic.", capability="stickers.send")
        if p.topic_id is not None:
            _, observed = await topic_manage.observe(guard, peer, p.chat_id, identifier(p.topic_id, "topic_id"))
            if observed.closed or observed.hidden:
                raise rpc.Forbidden("This topic is closed or hidden.")
    elif not isinstance(peer, (tl.InputPeerUser, tl.InputPeerChat)) or p.topic_id is not None:
        raise rpc.NotSupported("This sticker destination is unsupported.", capability="stickers.send")
    if p.reply_to is not None:
        mid = identifier(p.reply_to.message_id, "reply_to.message_id")
        raw = await guard.awaited(guard.client.get_messages, peer, ids=mid)
        ordinary(raw)
        scope(raw, p)
        if raw.id != mid:
            raise rpc.NotFound(kind="message")
    return peer, broadcast


def confirmed(raw, p, mid, document, me, broadcast):
    ordinary(raw)
    header = scope(raw, p)
    if (not isinstance(raw, tl.Message) or raw.id != mid or raw.out is not True or topics.flag(raw.post) != broadcast
            or raw.fwd_from is not None or raw.message != "" or raw.entities not in (None, [])
            or not isinstance(raw.date, datetime) or raw.date.tzinfo is None or raw.date.utcoffset() is None
            or getattr(raw, "rich_message", None) is not None or getattr(raw, "via_bot_id", None) is not None):
        raise fail()
    if raw.from_id is not None:
        if isinstance(raw.from_id, tl.PeerUser):
            if type(raw.from_id.user_id) is not int or raw.from_id.user_id != me:
                raise fail()
        elif not isinstance(raw.from_id, tl.PeerChannel) or peer_key(raw.from_id) != p.chat_id:
            raise fail()
    expected = p.reply_to.message_id if p.reply_to is not None else p.topic_id
    if (str(header.reply_to_msg_id) if header is not None else None) != expected:
        raise fail()
    if not isinstance(raw.media, tl.MessageMediaDocument) or not isinstance(raw.media.document, tl.Document):
        raise fail()
    actual = raw.media.document
    if type(actual.id) is not int or actual.id != document.id or actual.mime_type != document.mime_type:
        raise fail()
    # Whole bounded document validation without issuing new public receipts.
    stickers.sticker_info(actual, stickers.Batch(stickers.Catalog()))
    for container, names in ((raw, ("restriction_reason",)), (raw.reactions, ("results", "recent_reactions", "top_reactors")),
                             (raw.replies, ("recent_repliers",)), (raw.media, ("alt_documents",))):
        for name in names:
            rows = getattr(container, name, None)
            if rows is not None and (not isinstance(rows, list) or len(rows) > 128):
                raise fail()
    for value in (raw.post_author,):
        if value is not None:
            stickers.text(value, 4096)
    if len(bytes(raw)) > stickers.MAX_RESULT_BYTES:
        raise fail()
    item = message(raw)
    if item is None or item.id != str(mid) or item.chat_id != p.chat_id or item.topic_id != p.topic_id:
        raise fail()
    return bounded(dto.MessageResult(message=item), stickers.MAX_RESULT_BYTES)


async def execute(guard, p, document):
    await guard.self_identity()
    peer, broadcast = await destination(guard, p)
    topic = identifier(p.topic_id, "topic_id") if p.topic_id is not None else None
    reply = identifier(p.reply_to.message_id, "reply_to.message_id") if p.reply_to is not None else topic
    header = tl.InputReplyToMessage(reply, top_msg_id=topic) if reply is not None else None
    request = functions.messages.SendMediaRequest(peer, tl.InputMediaDocument(utils.get_input_document(document)), "", reply_to=header)
    guard.check()
    guard.state["dispatched"] = True
    try:
        result = await guard.call(request)
    except Exception as error:
        failure = translated(error)
        if (isinstance(error, tg.RPCError) and not unknown_marker(error) and not unknown_marker(failure)
                and isinstance(failure, (rpc.Forbidden, rpc.InvalidParams, rpc.NotFound, rpc.AuthRequired, rpc.FloodWait))):
            guard.state["rejected"] = True
        raise failure from None
    raw = None
    if isinstance(result, tl.UpdateShortSentMessage) and result.out is True:
        mid = identifier(str(result.id), "result.id")
    elif isinstance(result, (tl.Updates, tl.UpdatesCombined)):
        updates = result.updates
        if (not isinstance(updates, list) or len(updates) > 1024 or not isinstance(result.users, list)
                or len(result.users) > 1024 or not isinstance(result.chats, list) or len(result.chats) > 1024):
            raise fail()
        ids = [update.id for update in updates if isinstance(update, tl.UpdateMessageID) and update.random_id == request.random_id]
        if len(ids) != 1 or type(ids[0]) is not int:
            raise fail()
        mid = identifier(str(ids[0]), "result.id")
        matching = [update.message for update in updates if isinstance(update, (tl.UpdateNewMessage, tl.UpdateNewChannelMessage))
                    and getattr(update.message, "id", None) == mid]
        if len(matching) > 1:
            raise fail()
        raw = matching[0] if matching else None
    else:
        raise fail()
    if raw is None:
        raw = await guard.awaited(guard.client.get_messages, peer, ids=mid)
    value = confirmed(raw, p, mid, document, guard.me, broadcast)
    await guard.self_identity()
    guard.check()
    return value


async def perform(guard, pool, p, document):
    try:
        async with asyncio.timeout(METHODS["stickers.send"].timeout_seconds):
            return await execute(guard, p, document)
    except (Exception, asyncio.CancelledError) as error:
        failure = translated(error) if isinstance(error, Exception) else rpc.Cancelled()
        if guard.state["dispatched"] and not guard.state.get("rejected"):
            raise unknown(failure) from None
        if isinstance(error, TimeoutError):
            raise rpc.RpcTimeout() from None
        raise failure from None
    finally:
        pool["accounts"].discard(guard.account_id)
        guard.state["writer"].release()


async def invoke(plugin, account, client, p):
    from . import sign_out
    sign_out.handler_admission(plugin,account,method if "method" in locals() else "native.direct")
    if p.account_id != account.id:
        raise rpc.InvalidParams(field="account_id")
    identifier(p.chat_id, "chat_id", peer=True)
    if p.topic_id is not None:
        identifier(p.topic_id, "topic_id")
    if p.silent is not None or p.schedule_at is not None or p.reply_to is not None and (p.reply_to.quote_text is not None or p.reply_to.quote_offset is not None):
        raise rpc.NotSupported("Only immediate ordinary sticker sends and bare replies are supported.", capability="stickers.send")
    if not isinstance(p.sticker_id, str) or not 1 <= len(p.sticker_id) <= 256:
        raise rpc.InvalidParams(field="sticker_id")
    catalog = account.data.get("sticker_catalog")
    if catalog is None or type(catalog.me) is not int or not 0 < catalog.me < 2**63:
        raise rpc.Unavailable("The original sticker identity is unknown.")
    pool = getattr(plugin, "_sticker_send_pool", None)
    if pool is None:
        pool = {"accounts": set(), "tasks": set()}
        plugin._sticker_send_pool = pool
    if account.id in pool["accounts"] or len(pool["accounts"]) >= 4:
        raise rpc.Unavailable("Too many sticker send attempts are active.")
    sticker_writes.available(plugin, account)
    document = catalog.resolve(p.sticker_id, "d")
    if not isinstance(document, tl.Document):
        raise fail()
    p = replace(p, reply_to=replace(p.reply_to) if p.reply_to is not None else None)
    work = account.data.get("sticker_send_work")
    if (work is None or work["client"] is not client or work["catalog"] is not catalog
            or work["caps"] is not plugin.capabilities or work["me"] != catalog.me):
        work = {"client": client, "catalog": catalog, "caps": plugin.capabilities, "me": catalog.me}
        account.data["sticker_send_work"] = work
    state = {"epoch": catalog.public_epoch(), "cancelled": False, "dispatched": False, "deadline": monotonic() + METHODS["stickers.send"].timeout_seconds}
    work["state"] = state
    guard = Guard(plugin, account, client, work, state)
    guard.check()
    owned = account.data.setdefault("sticker_send_tasks", set())
    record = sticker_writes.Record(plugin, account, client, catalog, plugin.capabilities, "stickers.send", state)
    record.reserve()
    state["writer"] = record
    pool["accounts"].add(account.id)
    try:
        task = asyncio.create_task(perform(guard, pool, p, document))
    except BaseException:
        pool["accounts"].discard(account.id)
        record.release()
        raise
    record.task = task
    pool["tasks"].add(task)
    owned.add(task)
    def completed(task):
        pool["tasks"].discard(task)
        owned.discard(task)
        if not task.cancelled():
            task.exception()
    task.add_done_callback(completed)
    try:
        return await asyncio.shield(task)
    except asyncio.CancelledError:
        state["cancelled"] = True
        if state["dispatched"]:
            raise unknown() from None
        raise rpc.Cancelled() from None
