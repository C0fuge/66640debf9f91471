"""One-shot ordinary-forum writes, with actual held work and observed confirmation."""
import asyncio
import secrets
from datetime import UTC, datetime

from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from telethon import errors as tg, functions, types as tl, utils

from . import topics
from .mapping import identifier, resolve_chat
from .session import translated

COLORS = (0x6FB9F0, 0xFFD67E, 0xCB86DB, 0x8EEE98, 0xFF93B2, 0xFB6F5F)
UPDATES = (tl.Updates, tl.UpdatesCombined, tl.UpdatesTooLong, tl.UpdateShort,
           tl.UpdateShortMessage, tl.UpdateShortChatMessage, tl.UpdateShortSentMessage)


def invalidate(account):
    account.data.pop("topic_mutations", None)
    account.data["topic_mutation_ready"] = False
    # Actual tasks/pool slots survive run invalidation until settlement/deadline.


async def drain(account):
    pool = account.data.get("topic_mutation_pool")
    if pool is not None and pool["tasks"]:
        await asyncio.shield(asyncio.gather(*tuple(pool["tasks"]), return_exceptions=True))


def unknown(error=None):
    data = {"reason": "outcome_unknown", "outcome": "unknown", "retry_safe": False}
    message = "Topic changes may have applied. Reload topics before another action."
    if isinstance(error, rpc.FloodWait):
        return rpc.PluginError(message, code=error.code, seconds=error.seconds, **data)
    if isinstance(error, (rpc.RpcTimeout, TimeoutError)):
        return rpc.RpcTimeout(message, **data)
    return rpc.NetworkError(message, **data)


def live(account, client, work, state):
    if (not account.running or account.state != "connected" or account.data.get("client") is not client
            or account.data.get("topic_mutations") is not work
            or account.data.get("topic_mutation_ready", True) is not True):
        raise rpc.Unavailable("This topic action belongs to an unavailable account run.")
    if state["cancelled"] and not state["dispatched"]:
        raise rpc.Cancelled()


class Scoped:
    def __init__(self, account, client, work, state):
        self.account, self.client, self.work, self.state = account, client, work, state

    def __getattr__(self, name):
        return getattr(self.client, name)

    def check(self):
        live(self.account, self.client, self.work, self.state)

    async def get_input_entity(self, peer):
        self.check()
        try:
            return await self.client.get_input_entity(peer)
        finally:
            self.check()

    async def get_me(self, **kwargs):
        self.check()
        try:
            return await self.client.get_me(**kwargs)
        finally:
            self.check()

    async def call(self, request):
        self.check()
        try:
            return await self.client(request)
        finally:
            self.check()


def title(value):
    try:
        valid = isinstance(value, str) and bool(value.strip()) and len(value.encode()) <= 128
    except UnicodeError:
        valid = False
    if not valid:
        raise rpc.InvalidParams("Topic titles require between 1 and 128 UTF-8 bytes.", field="title")
    return value


def emoji(value):
    if value is None:
        return None
    if value == "0":
        raise rpc.NotSupported("Resetting topic icons needs an explicit known-clear contract.", capability="topics.manage")
    if (not isinstance(value, str) or not value.isascii() or not value.isdecimal()
            or len(value) > 19 or str(int(value)) != value or not 0 < int(value) < 2**63):
        raise rpc.InvalidParams(field="icon_custom_emoji_id")
    return int(value)


def validate(p, kind):
    icon = None
    if kind == "create":
        title(p.title)
        if p.icon_color is not None and (type(p.icon_color) is not int or p.icon_color not in COLORS):
            raise rpc.InvalidParams("Select one of Telegram's six topic colors.", field="icon_color")
        icon = emoji(p.icon_custom_emoji_id)
    elif kind == "edit":
        tid = identifier(p.topic_id, "topic_id")
        fields = {name: getattr(p, name) for name in ("title", "closed", "hidden", "icon_custom_emoji_id")
                  if getattr(p, name) is not None}
        if len(fields) != 1:
            raise rpc.InvalidParams("Change exactly one topic field at a time.")
        if p.title is not None:
            title(p.title)
        for name in ("closed", "hidden"):
            if getattr(p, name) is not None and type(getattr(p, name)) is not bool:
                raise rpc.InvalidParams(field=name)
        if p.hidden is not None and tid != 1:
            raise rpc.InvalidParams("Only General can be hidden.", field="hidden")
        icon = emoji(p.icon_custom_emoji_id)
        if tid == 1 and icon is not None:
            raise rpc.NotSupported("General has a fixed topic icon.", capability="topics.manage")
    else:
        identifier(p.topic_id, "topic_id")
        if type(p.pinned) is not bool:
            raise rpc.InvalidParams(field="pinned")
    return icon


def channel(value, peer):
    if (not isinstance(value, tl.Channel) or type(value.id) is not int or value.id != peer.channel_id
            or topics.flag(value.min)):
        raise rpc.Internal("Telegram did not return the exact full forum.")
    if (not topics.flag(value.megagroup) or not topics.flag(value.forum)
            or topics.flag(value.broadcast) or topics.flag(value.monoforum)):
        raise rpc.NotSupported("Only ordinary supergroup forums are supported.", capability="topics.manage")
    if topics.flag(value.left):
        raise rpc.Forbidden("Join the forum before managing topics.")
    return value


async def forum(scoped, peer):
    result = await scoped.call(functions.channels.GetChannelsRequest(id=[utils.get_input_channel(peer)]))
    if (not isinstance(result, (tl.messages.Chats, tl.messages.ChatsSlice))
            or not isinstance(result.chats, list) or len(result.chats) != 1):
        raise rpc.Internal("Telegram did not return one full forum.")
    return channel(result.chats[0], peer)


def manager(value):
    rights = value.admin_rights
    if rights is not None and not isinstance(rights, tl.ChatAdminRights):
        raise rpc.Internal("Telegram returned invalid forum rights.")
    return topics.flag(value.creator) or rights is not None and topics.flag(rights.manage_topics)


def banned(rights, field):
    if rights is None:
        return False
    if not isinstance(rights, tl.ChatBannedRights):
        raise rpc.Internal("Telegram returned invalid forum restrictions.")
    value = topics.flag(getattr(rights, field))
    if rights.until_date is not None:
        stamp = topics.seconds(rights.until_date)
        if stamp != 0 and stamp <= int(datetime.now(UTC).timestamp()):
            return False
    return value


async def can_create(scoped, peer, value):
    if manager(value):
        return
    if banned(value.banned_rights, "view_messages") or banned(value.banned_rights, "manage_topics"):
        raise rpc.Forbidden("Topic creation is restricted in this forum.")
    if not banned(value.default_banned_rights, "manage_topics"):
        return
    # A default restriction can be lifted by an observed per-user boost exemption.
    result = await scoped.call(functions.channels.GetFullChannelRequest(channel=utils.get_input_channel(peer)))
    if (not isinstance(result, tl.messages.ChatFull) or not isinstance(result.full_chat, tl.ChannelFull)
            or type(result.full_chat.id) is not int or result.full_chat.id != peer.channel_id
            or not isinstance(result.chats, list) or len(result.chats) > topics.MAX_AUXILIARY
            or not isinstance(result.users, list) or len(result.users) > topics.MAX_AUXILIARY):
        raise rpc.Internal("Telegram returned invalid forum boost metadata.")
    exact = [item for item in result.chats if isinstance(item, tl.Channel) and item.id == peer.channel_id]
    if len(exact) != 1:
        raise rpc.Internal("Telegram returned unavailable forum rights.")
    current = channel(exact[0], peer)
    if manager(current):
        return
    if banned(current.banned_rights, "view_messages") or banned(current.banned_rights, "manage_topics"):
        raise rpc.Forbidden()
    if not banned(current.default_banned_rights, "manage_topics"):
        return
    full = result.full_chat
    applied = topics.integer(full.boosts_applied) if full.boosts_applied is not None else 0
    required = topics.integer(full.boosts_unrestrict) if full.boosts_unrestrict is not None else 0
    if not required or applied < required:
        raise rpc.Forbidden("Topic creation is restricted in this forum.")


async def observe(scoped, peer, chat_id, tid):
    result = await scoped.call(functions.messages.GetForumTopicsByIDRequest(peer=peer, topics=[tid]))
    if not isinstance(result, tl.messages.ForumTopics):
        raise rpc.Internal("Telegram did not return the addressed topic.")
    for field in ("topics", "messages", "users", "chats"):
        values = getattr(result, field, None)
        if not isinstance(values, list) or len(values) > topics.MAX_AUXILIARY:
            raise rpc.Internal("Telegram returned excessive topic metadata.")
    if len(result.topics) != 1 or topics.integer(result.count) < 1:
        raise rpc.NotFound(kind="topic")
    raw = result.topics[0]
    if isinstance(raw, tl.ForumTopicDeleted) and type(raw.id) is int and raw.id == tid:
        raise rpc.NotFound(kind="topic")
    if (not isinstance(raw, tl.ForumTopic) or topics.integer(raw.id, positive=True) != tid
            or topics.flag(raw.short) or topics.flag(raw.title_missing) or not topics.exact_peer(raw.peer, chat_id)):
        raise rpc.Internal("Telegram returned a foreign or incomplete topic.")
    for message in result.messages:
        if not isinstance(message, (tl.Message, tl.MessageService, tl.MessageEmpty)):
            raise rpc.Internal("Telegram returned invalid topic messages.")
        topics.integer(message.id, positive=True)
    topics.seconds(raw.date)
    mid = topics.integer(raw.top_message)
    at, preview = topics.top_message(result.messages, chat_id, tid, mid) if mid else (None, None)
    read = topics.integer(raw.read_inbox_max_id)
    topics.integer(raw.read_outbox_max_id); topics.integer(raw.unread_poll_votes_count)
    hidden = topics.flag(raw.hidden)
    if tid != 1 and hidden:
        raise rpc.Internal("Telegram returned a hidden non-General topic.")
    observed = dto.Topic(id=str(tid), chat_id=chat_id, title=topics.text(raw.title),
        icon_color=topics.integer(raw.icon_color, maximum=0xffffff),
        icon_custom_emoji_id=str(topics.integer(raw.icon_emoji_id, positive=True, maximum=2**63-1)) if raw.icon_emoji_id is not None else None,
        is_general=tid == 1, pinned=topics.flag(raw.pinned), closed=topics.flag(raw.closed), hidden=hidden,
        unread_count=topics.integer(raw.unread_count), unread_mentions=topics.integer(raw.unread_mentions_count),
        unread_reactions=topics.integer(raw.unread_reactions_count), read_inbox_max_id=str(read) if read else None,
        last_message_at=at, last_message_preview=preview)
    return raw, observed


def created(result, request, chat_id):
    if not isinstance(result, (tl.Updates, tl.UpdatesCombined)) or not isinstance(result.updates, list) or len(result.updates) > topics.MAX_AUXILIARY:
        raise rpc.Internal("Telegram did not return a correlated topic creation.")
    for field in ("users", "chats"):
        if not isinstance(getattr(result, field, None), list) or len(getattr(result, field)) > topics.MAX_AUXILIARY:
            raise rpc.Internal("Telegram returned excessive creation metadata.")
    ids = [item.id for item in result.updates if isinstance(item, tl.UpdateMessageID)
           and type(item.random_id) is int and item.random_id == request.random_id]
    if len(ids) != 1 or topics.integer(ids[0], positive=True) == 1:
        raise rpc.Internal("Telegram did not uniquely identify the created topic.")
    matches = [item.message for item in result.updates if isinstance(item, tl.UpdateNewChannelMessage)
               and getattr(item.message, "id", None) == ids[0]]
    if (len(matches) != 1 or not isinstance(matches[0], tl.MessageService) or type(matches[0].id) is not int
            or not topics.exact_peer(matches[0].peer_id, chat_id)
            or not isinstance(matches[0].action, tl.MessageActionTopicCreate)
            or topics.flag(matches[0].action.title_missing)):
        raise rpc.Internal("Telegram returned an unavailable topic creation service message.")
    action = matches[0].action
    if (topics.text(action.title) != request.title
            or request.icon_color is not None and action.icon_color != request.icon_color
            or action.icon_emoji_id != request.icon_emoji_id):
        raise rpc.Internal("Telegram returned different topic creation metadata.")
    return ids[0]


async def write(scoped, state, request, *, allow_not_modified=False):
    scoped.check()
    state["dispatched"] = True
    try:
        result = await scoped.call(request)
    except Exception as error:
        # The locked library has no TopicNotModifiedError class.
        if allow_not_modified and isinstance(error, tg.BadRequestError) and getattr(error, "message", None) == "TOPIC_NOT_MODIFIED":
            return None
        failure = translated(error)
        if isinstance(error, tg.RPCError) and isinstance(failure, (rpc.Forbidden, rpc.InvalidParams, rpc.NotFound, rpc.AuthRequired, rpc.FloodWait)):
            state["rejected"] = True
        raise
    if not isinstance(result, UPDATES):
        raise rpc.Internal("Telegram returned an invalid topic acknowledgement.")
    if isinstance(result, (tl.Updates, tl.UpdatesCombined)):
        for field in ("updates", "users", "chats"):
            values = getattr(result, field, None)
            if not isinstance(values, list) or len(values) > topics.MAX_AUXILIARY:
                raise rpc.Internal("Telegram returned excessive topic acknowledgement metadata.")
    return result


async def perform(account, client, work, pool, state, p, kind, icon):
    scoped = Scoped(account, client, work, state)
    key = None
    try:
        async with asyncio.timeout(METHODS[f"topics.{kind}"].timeout_seconds):
            peer = await resolve_chat(scoped, p.chat_id)
            scoped.check()
            if not isinstance(peer, tl.InputPeerChannel):
                raise rpc.NotSupported("Only ordinary supergroup forums are supported.", capability="topics.manage")
            if type(peer.channel_id) is not int or not 0 < peer.channel_id < 2**63:
                raise rpc.InvalidParams(field="chat_id")
            key = str(utils.get_peer_id(peer))
            if key in pool["forums"]:
                key = None
                raise rpc.Unavailable("Another topic action is active in this forum.")
            pool["forums"].add(key)
            value = await forum(scoped, peer)  # Fresh preflight INSIDE the held forum slot.
            if kind == "create":
                await can_create(scoped, peer, value)
                scoped.check()
                request = functions.messages.CreateForumTopicRequest(peer=peer, title=p.title, icon_color=p.icon_color,
                    icon_emoji_id=icon, random_id=secrets.randbits(64)-(1 << 63))
                result = await write(scoped, state, request)
                tid = created(result, request, p.chat_id)
                _, observed = await observe(scoped, peer, p.chat_id, tid)
                if (observed.title != p.title or p.icon_color is not None and observed.icon_color != p.icon_color
                        or observed.icon_custom_emoji_id != p.icon_custom_emoji_id):
                    raise rpc.Internal("Telegram did not confirm the requested created topic.")
                return dto.TopicsCreateResult(topic=observed)
            tid = identifier(p.topic_id, "topic_id")
            raw, observed = await observe(scoped, peer, p.chat_id, tid)
            allowed = manager(value) or kind == "edit" and tid != 1 and topics.flag(raw.my) and p.hidden is None
            if not allowed:
                raise rpc.Forbidden("This account cannot manage the selected topic.")
            desired = {"pinned": p.pinned} if kind == "pin" else {
                name: getattr(p, name) for name in ("title", "closed", "hidden", "icon_custom_emoji_id") if getattr(p, name) is not None}
            if any(getattr(observed, name) != target for name, target in desired.items()):
                request = (functions.messages.UpdatePinnedForumTopicRequest(peer=peer, topic_id=tid, pinned=p.pinned) if kind == "pin" else
                    functions.messages.EditForumTopicRequest(peer=peer, topic_id=tid, title=p.title, closed=p.closed, hidden=p.hidden, icon_emoji_id=icon))
                await write(scoped, state, request, allow_not_modified=True)
                _, observed = await observe(scoped, peer, p.chat_id, tid)
                if any(getattr(observed, name) != target for name, target in desired.items()):
                    raise rpc.Internal("Telegram did not confirm the requested topic state.")
            scoped.check()
            state["confirmation"] = True
            await account.topics_upsert(p.chat_id, [observed], complete=False, ack=True)
            scoped.check()
            return None
    except (Exception, asyncio.CancelledError) as error:
        failure = translated(error) if isinstance(error, Exception) else rpc.Cancelled()
        if state["dispatched"] or state["confirmation"]:
            # A server rejection of the one mutation proves no application; any
            # later read/metadata error does not. Recorded separately below.
            if state.get("rejected"):
                raise failure from None
            raise unknown(failure) from None
        if isinstance(error, TimeoutError):
            raise rpc.RpcTimeout() from None
        raise failure from None
    finally:
        if key is not None:
            pool["forums"].discard(key)
        pool["active"] -= 1


async def invoke(account, client, p, kind):
    icon = validate(p, kind)
    if p.account_id != account.id:
        raise rpc.InvalidParams(field="account_id")
    pool = account.data.setdefault("topic_mutation_pool", {"active": 0, "forums": set(), "tasks": set()})
    work = account.data.get("topic_mutations")
    if work is None or work["client"] is not client:
        work = {"client": client}
        account.data["topic_mutations"] = work
    state = {"cancelled": False, "dispatched": False, "confirmation": False}
    live(account, client, work, state)
    if pool["active"] >= 4:
        raise rpc.Unavailable("Too many topic actions are active.")
    pool["active"] += 1
    task = asyncio.create_task(perform(account, client, work, pool, state, p, kind, icon))
    pool["tasks"].add(task)
    def completed(task):
        pool["tasks"].discard(task)
        if not task.cancelled():
            task.exception()  # Caller loss still observes/sanitizes worker failure.
    task.add_done_callback(completed)
    try:
        return await asyncio.shield(task)
    except asyncio.CancelledError:
        state["cancelled"] = True
        if state["dispatched"] or state["confirmation"]:
            raise unknown() from None
        raise rpc.Cancelled() from None
