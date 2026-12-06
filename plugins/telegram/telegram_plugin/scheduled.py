"""One original chat-wide queue view; scheduled identities never enter History."""
import asyncio
import copy
import json
from datetime import UTC, datetime
from time import monotonic

from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.wire import to_wire
from telethon import errors as tg, functions, types as tl, utils

from .mapping import identifier, resolve_chat
from .self_identity import fresh_self_peer
from .session import translated

MAX_ROWS = 128
MAX_BYTES = 1024 * 1024
TTL = 300
ONLINE = 2147483646
UPDATES = (tl.Updates, tl.UpdatesCombined, tl.UpdatesTooLong, tl.UpdateShort,
           tl.UpdateShortMessage, tl.UpdateShortChatMessage, tl.UpdateShortSentMessage)


def invalidate(account):
    account.data.pop("scheduled_work", None)
    account.data["scheduled_ready"] = False


def changed(account):
    work = account.data.get("scheduled_work")
    if work is not None:
        work["view"] = None
        work["revision"] += 1


async def drain(account):
    tasks = account.data.get("scheduled_tasks", set())
    if tasks:
        await asyncio.shield(asyncio.gather(*tuple(tasks), return_exceptions=True))


def fail():
    return rpc.Internal("Telegram returned incomplete or contradictory scheduled metadata.")


def unknown(error=None):
    data = {"reason": "outcome_unknown", "outcome": "unknown", "retry_safe": False}
    message = "This scheduled action may have completed. Refresh the queue before another action."
    if isinstance(error, rpc.FloodWait):
        return rpc.PluginError(message, code=error.code, seconds=error.seconds, **data)
    if isinstance(error, (rpc.RpcTimeout, TimeoutError)):
        return rpc.RpcTimeout(message, **data)
    return rpc.NetworkError(message, **data)


def number(value, bits=32):
    if type(value) is not int or not 0 < value < 2**(bits - 1):
        raise fail()
    return value


def vector(value, maximum=MAX_ROWS):
    if not isinstance(value, list) or len(value) > maximum:
        raise fail()
    return value


def flag(value):
    if value is not None and type(value) is not bool:
        raise fail()
    return value is True


def stamp(value):
    if (not isinstance(value, datetime) or value.tzinfo is None or value.utcoffset() is None
            or value.microsecond or not 0 < value.timestamp() < 2**31):
        raise fail()
    return int(value.timestamp())


def body(value):
    if value is not None and (not isinstance(value, str) or len(value.encode()) > MAX_BYTES):
        raise fail()
    return value


def wire(value):
    try:
        result = bytes(value)
    except (TypeError, ValueError, OverflowError, AttributeError):
        raise fail() from None
    if len(result) > MAX_BYTES:
        raise fail()
    return result


def exact_peer(peer, chat_id):
    if not isinstance(peer, (tl.PeerUser, tl.PeerChat, tl.PeerChannel,
                             tl.InputPeerUser, tl.InputPeerChat, tl.InputPeerChannel)):
        raise fail()
    value = getattr(peer, "user_id", getattr(peer, "chat_id", getattr(peer, "channel_id", None)))
    number(value, 64)
    return str(utils.get_peer_id(peer)) == chat_id


def manageable(raw):
    return (isinstance(raw, tl.Message) and flag(raw.out) and isinstance(raw.message, str)
            and 1 <= len(raw.message) <= 4096 and not raw.entities
            and all(getattr(raw, field, None) is None for field in (
                "media", "grouped_id", "fwd_from", "via_bot_id", "via_business_bot_id",
                "saved_peer_id", "quick_reply_shortcut_id", "rich_message", "schedule_repeat_period",
                "reply_markup", "effect", "suggested_post", "paid_message_stars", "guestchat_via_from", "ttl_period"))
            and not flag(raw.from_scheduled) and stamp(raw.date) != ONLINE)


def unchanged(raw):
    # Full pinned TL bytes retain unknown/unsupported fields too. Only actual edit
    # fields and Telegram's edit timestamp may change across edit confirmation.
    value = copy.copy(raw)
    value.message, value.date, value.entities, value.edit_date = "", None, None, None
    return wire(value)


def project(raw, chat_id):
    if (not isinstance(raw, (tl.Message, tl.MessageService))
            or not exact_peer(raw.peer_id, chat_id)):
        raise fail()
    mid, at = number(raw.id), stamp(raw.date)
    text = body(getattr(raw, "message", None))
    if isinstance(raw, tl.Message) and raw.entities is not None:
        vector(raw.entities, 1024)
    out = flag(raw.out)
    allowed = manageable(raw)
    # This display-only projection intentionally carries no reply/native media
    # handles, poll state or History authority. Unknown media remains visible.
    media = getattr(raw, "media", None)
    kind = "photo" if isinstance(media, tl.MessageMediaPhoto) else "document" if isinstance(media, tl.MessageMediaDocument) else "other"
    item = dto.Message(id=str(mid), chat_id=chat_id, sent_at=raw.date.astimezone(UTC),
        direction="out" if out else "in", text=text, is_scheduled=True,
        media=dto.Media(kind=kind) if media is not None else None,
        ext={"telegram": {"scheduled_manageable": allowed}})
    return item, (wire(raw), unchanged(raw) if allowed else None, text, at, allowed)


def rows(result, chat_id, maximum=MAX_ROWS, missing_id=None):
    if not isinstance(result, (tl.messages.Messages, tl.messages.MessagesSlice, tl.messages.ChannelMessages)):
        raise fail()
    values = vector(result.messages, maximum)
    for field in ("topics", "users", "chats"):
        vector(getattr(result, field, []), 1024)
    if isinstance(result, (tl.messages.MessagesSlice, tl.messages.ChannelMessages)):
        if type(result.count) is not int or result.count != len(values) or flag(result.inexact):
            raise fail()  # No prefix, inexact total or hash-only success.
    wire(result)
    items, snapshots = [], {}
    for raw in values:
        if isinstance(raw, tl.MessageEmpty) and missing_id is not None:
            if number(raw.id) != missing_id or raw.peer_id is not None and not exact_peer(raw.peer_id, chat_id):
                raise fail()
            continue
        item, snapshot = project(raw, chat_id)
        if item.id in snapshots:
            raise fail()
        items.append(item)
        snapshots[item.id] = snapshot
    value = dto.MessagesResult(messages=items)
    if len(json.dumps(to_wire(value), ensure_ascii=False, separators=(",", ":")).encode()) > MAX_BYTES:
        raise fail()
    return value, snapshots


class Guard:
    def __init__(self, plugin, account, client, work, state, method):
        self.plugin, self.account, self.client, self.work, self.state = plugin, account, client, work, state
        self.method = method
        self.capability = "scheduled.edit" if method == "scheduled.edit" else "scheduled"

    def check(self):
        if (self.plugin.accounts.get(self.account.id) is not self.account
                or not self.account.running or self.account.state != "connected"
                or self.account.data.get("client") is not self.client
                or self.account.data.get("scheduled_work") is not self.work
                or self.account.data.get("scheduled_ready", True) is not True
                or self.plugin.capabilities is not self.work["caps"]
                or tuple(self.plugin.capabilities.get(key) for key in ("scheduled", "scheduled.edit")) != self.work["cap_values"]
                or self.plugin.capabilities.get(self.capability) is not True
                or not self.state["dispatched"] and self.work["revision"] != self.state["revision"]):
            raise rpc.Unavailable("This scheduled observation belongs to an unavailable account run.")
        if (not self.state["dispatched"] and self.state["view"] is not None
                and self.state["view"]["expires"] <= monotonic()):
            raise rpc.Unavailable("The original scheduled observation expired. Refresh the queue.")
        if self.state["cancelled"]:
            raise rpc.Cancelled()
        if monotonic() >= self.state["deadline"]:
            raise rpc.RpcTimeout()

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

    async def identity(self):
        peer = await fresh_self_peer(self)
        uid = number(peer.user_id, 64)
        if self.work["me"] is not None and self.work["me"] != uid:
            raise rpc.Unavailable("The original Telegram identity changed.")
        self.work["me"] = uid
        if self.state["view"] is not None and self.state["view"]["me"] != uid:
            raise rpc.Unavailable("The original scheduled identity changed.")


async def addressed(guard, peer, chat_id, mid):
    result = await guard(functions.messages.GetScheduledMessagesRequest(peer=peer, id=[mid]))
    value, snapshots = rows(result, chat_id, 1, missing_id=mid)
    if value.messages and value.messages[0].id != str(mid):
        raise fail()
    return value.messages[0] if value.messages else None, snapshots.get(str(mid))


def updates(result):
    if not isinstance(result, UPDATES):
        raise fail()
    wire(result)
    if isinstance(result, (tl.Updates, tl.UpdatesCombined)):
        for field in ("users", "chats"):
            vector(getattr(result, field), 1024)
        return vector(result.updates, 1024)
    return [result.update] if isinstance(result, tl.UpdateShort) else []


def removed(values, chat_id, mid):
    matches = []
    for update in values:
        if not isinstance(update, tl.UpdateDeleteScheduledMessages) or not exact_peer(update.peer, chat_id):
            continue
        ids = [number(value) for value in vector(update.messages)]
        if len(set(ids)) != len(ids):
            raise fail()
        sent = update.sent_messages
        if sent is not None:
            sent = [number(value) for value in vector(sent)]
            if len(sent) != len(ids) or len(set(sent)) != len(sent):
                raise fail()
        if mid in ids:
            matches.append(None if sent is None else sent[ids.index(mid)])
    if len(matches) > 1:
        raise fail()
    return matches


async def write(guard, request):
    guard.check()
    guard.state["dispatched"] = True
    try:
        result = await guard(request)
    except tg.RPCError as error:
        # Server errors/timeouts do not prove refusal. Preserve only a definite
        # bad-request/auth/forbidden/flood refusal from this single mutation.
        if not isinstance(error, (tg.ServerError, tg.TimedOutError)) and isinstance(
                translated(error), (rpc.InvalidParams, rpc.NotFound, rpc.Forbidden, rpc.AuthRequired, rpc.FloodWait)):
            guard.state["rejected"] = True
        raise
    return updates(result)


def date_for_write(value):
    try:
        valid = stamp(value) != ONLINE and value.timestamp() >= datetime.now(UTC).timestamp() + 60
    except rpc.PluginError:
        valid = False
    if not valid:
        raise rpc.InvalidParams("Use a concrete whole-second future scheduled time.", field="schedule_at")
    return value.astimezone(UTC)


async def execute(guard, p):
    await guard.identity()
    peer = await resolve_chat(guard, p.chat_id)
    if not exact_peer(peer, p.chat_id):
        raise fail()
    if guard.method == "scheduled.list":
        result = await guard(functions.messages.GetScheduledHistoryRequest(peer=peer, hash=0))
        value, snapshots = rows(result, p.chat_id)
        await guard.identity()
        guard.check()
        guard.work["view"] = {"chat": p.chat_id, "rows": snapshots, "me": guard.work["me"],
                              "expires": guard.state["started"] + TTL}
        return value
    view, mid = guard.state["view"], guard.state["mid"]
    if view is None or view["chat"] != p.chat_id or view["expires"] <= monotonic():
        raise rpc.Unavailable("Refresh the scheduled queue before another action.")
    original = view["rows"].get(str(mid))
    if original is None or not original[4]:
        raise rpc.NotSupported("This scheduled message cannot be managed.", capability=guard.capability)
    observed, current = await addressed(guard, peer, p.chat_id, mid)
    if current != original:
        raise rpc.Unavailable("The original scheduled message changed. Refresh the queue.")
    await guard.identity()
    if guard.method == "scheduled.edit":
        text = p.text if p.text is not None else original[2]
        date = date_for_write(p.schedule_at if p.schedule_at is not None else observed.sent_at)
        if text == original[2] and stamp(date) == original[3]:
            raise rpc.InvalidParams("Change the scheduled text or time.")
        request = functions.messages.EditMessageRequest(peer=peer, id=mid, message=p.text,
                    entities=[] if p.text is not None else None, schedule_date=date)
        await write(guard, request)
        item, after = await addressed(guard, peer, p.chat_id, mid)
        if after is None or not after[4] or after[1] != original[1] or after[2:4] != (text, stamp(date)):
            raise fail()
        await guard.identity()
        return dto.OptionalMessageResult(message=item)
    request = (functions.messages.DeleteScheduledMessagesRequest(peer=peer, id=[mid])
               if guard.method == "scheduled.delete" else functions.messages.SendScheduledMessagesRequest(peer=peer, id=[mid]))
    match = removed(await write(guard, request), p.chat_id, mid)
    if guard.method == "scheduled.send_now":
        if len(match) != 1 or match[0] is None:
            raise fail()  # Queue disappearance alone cannot prove send vs deletion.
    elif match != [None]:
        if match:  # An explicit sent mapping is not a deletion confirmation.
            raise fail()
        item, _ = await addressed(guard, peer, p.chat_id, mid)
        if item is not None:
            raise fail()
    await guard.identity()
    return dto.Empty()


async def perform(guard, pool, p):
    try:
        async with asyncio.timeout(max(0, guard.state["deadline"] - monotonic())):
            return await execute(guard, p)
    except (Exception, asyncio.CancelledError) as error:
        failure = translated(error) if isinstance(error, Exception) else rpc.Cancelled()
        if guard.state["dispatched"] and not guard.state.get("rejected"):
            raise unknown(failure) from None
        if isinstance(error, TimeoutError):
            raise rpc.RpcTimeout() from None
        raise failure from None
    finally:
        pool["accounts"].discard(guard.account.id)


async def invoke(plugin, account, client, p, method):
    from . import sign_out
    sign_out.handler_admission(plugin,account,method if "method" in locals() else "native.direct")
    if p.account_id != account.id:
        raise rpc.InvalidParams(field="account_id")
    identifier(p.chat_id, "chat_id", peer=True)
    mid = None
    if method != "scheduled.list":
        if method == "scheduled.edit":
            mid = identifier(p.message_id, "message_id")
            if p.entities or p.entities is not None and p.text is None:
                raise rpc.NotSupported("Only plain scheduled text is supported.", capability="scheduled.edit")
            if p.text is not None and (not isinstance(p.text, str) or not 1 <= len(p.text) <= 4096):
                raise rpc.InvalidParams(field="text")
            if p.text is None and p.schedule_at is None:
                raise rpc.InvalidParams("Change the scheduled text or time.")
            if p.schedule_at is not None:
                date_for_write(p.schedule_at)
        else:
            if not isinstance(p.message_ids, list) or len(p.message_ids) != 1:
                raise rpc.InvalidParams("Select exactly one scheduled message.", field="message_ids")
            mid = identifier(p.message_ids[0], "message_ids")
    pool = getattr(plugin, "_scheduled_pool", None)
    if pool is None:
        pool = {"accounts": set(), "tasks": set()}
        plugin._scheduled_pool = pool
    if account.id in pool["accounts"] or len(pool["accounts"]) >= 4:
        raise rpc.Unavailable("Too many scheduled queue operations are active.")
    work = account.data.get("scheduled_work")
    caps = tuple(plugin.capabilities.get(key) for key in ("scheduled", "scheduled.edit"))
    if work is None or work["client"] is not client or work["caps"] is not plugin.capabilities or work["cap_values"] != caps:
        work = {"client": client, "caps": plugin.capabilities, "cap_values": caps, "me": None, "view": None, "revision": 0}
        account.data["scheduled_work"] = work
    started = monotonic()
    state = {"cancelled": False, "dispatched": False, "started": started, "mid": mid,
             "deadline": started + METHODS[method].timeout_seconds, "revision": work["revision"], "view": None}
    guard = Guard(plugin, account, client, work, state, method)
    guard.check()
    state["view"], work["view"] = work["view"], None  # Revoke even failed replacement/read/write.
    if method == "scheduled.list":
        state["view"] = None
    pool["accounts"].add(account.id)
    owned = account.data.setdefault("scheduled_tasks", set())
    try:
        task = asyncio.create_task(perform(guard, pool, p))
    except BaseException:
        pool["accounts"].discard(account.id)
        raise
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
