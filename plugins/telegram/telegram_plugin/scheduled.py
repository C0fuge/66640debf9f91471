"""One original chat-wide queue view; scheduled identities never enter History."""
import asyncio
import copy
import json
from collections import Counter
from dataclasses import dataclass
from datetime import UTC, datetime
from time import monotonic

from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.wire import to_wire
from telethon import errors as tg, functions, types as tl, utils

from . import round_video_transport
from .mapping import identifier, resolve_chat
from .self_identity import fresh_self_peer
from .session import translated

MAX_ROWS = 128
MAX_BYTES = 1024 * 1024
TTL = 300
# Telegram reserves this queue date for delivery when a direct recipient is online.
ONLINE = 2147483646
UPDATES = (tl.Updates, tl.UpdatesCombined, tl.UpdatesTooLong, tl.UpdateShort,
           tl.UpdateShortMessage, tl.UpdateShortChatMessage, tl.UpdateShortSentMessage)
# Telegram can detect these spans without adding formatting or a hidden link destination.
DETECTED_ENTITIES = (tl.MessageEntityUrl, tl.MessageEntityMention, tl.MessageEntityHashtag,
                     tl.MessageEntityCashtag, tl.MessageEntityBotCommand, tl.MessageEntityEmail,
                     tl.MessageEntityPhone, tl.MessageEntityBankCard)


@dataclass(frozen=True)
class Snapshot:
    raw: bytes
    manageable: bool
    editable: bool
    grouped_id: int | None
    when_online: bool


def grouped_api(plugin):
    # scheduled_create also uses the queue module to invalidate its views.
    from . import scheduled_create
    capability = scheduled_create.ALBUM_CAPABILITY
    observed = plugin._scheduled_attachment_apis.get(capability)
    if scheduled_create.same_attachment_api(plugin, capability, observed) and round_video_transport.supported():
        return observed
    return None


def member_session(writer):
    identities = (writer.sender, writer.packer, writer.connection, writer.writer, writer.codec, writer.queue,
                  writer.state, writer.auth_key, writer.pending, *writer.tasks)
    return (writer.auth_key_id, writer.state.id), identities


def check_member_session(writer, original):
    session_ids, identities = member_session(writer)
    if (original is None or session_ids != original[0]
            or any(current is not initial for current, initial in zip(identities, original[1], strict=True))):
        raise rpc.Unavailable("The original scheduled sender changed. Refresh the queue.")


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


def observed_entities(value, text, requested):
    rows = vector(value, 1024) if value is not None else []
    # Telegram replaces the input mention with the received constructor.
    remaining = Counter(
        wire(tl.MessageEntityMentionName(entity.offset, entity.length, entity.user_id.user_id))
        if type(entity) is tl.InputMessageEntityMentionName else wire(entity)
        for entity in requested
    )
    detected, links = set(), set()
    boundaries = {0: 0}
    end = 0
    for index, char in enumerate(text, start=1):
        end += 2 if ord(char) > 0xffff else 1
        boundaries[end] = index
    for row in rows:
        key = wire(row)
        if remaining[key]:
            remaining[key] -= 1
            continue
        if key in remaining or key in detected or type(row) not in DETECTED_ENTITIES:
            raise fail()
        end = row.offset + row.length
        if row.offset not in boundaries or row.length <= 0 or end not in boundaries:
            raise fail()
        detected.add(key)
        if type(row) is tl.MessageEntityUrl:
            links.add(text[boundaries[row.offset]:boundaries[end]])
    if any(remaining.values()):
        raise fail()
    return links


def empty_media(media):
    # Telethon normally decodes MessageMediaEmpty to None. It is also a native
    # representation of text without an attachment when present on a TL object.
    return media is None or type(media) is tl.MessageMediaEmpty


def ordinary_media(media):
    if empty_media(media):
        return True
    if type(media) is tl.MessageMediaWebPage:
        return (type(media.webpage) in (tl.WebPage, tl.WebPageEmpty, tl.WebPagePending)
                and not (media.force_large_media and media.force_small_media))
    if type(media) is tl.MessageMediaPhoto:
        return type(media.photo) is tl.Photo and media.ttl_seconds is None
    if type(media) is tl.MessageMediaDocument:
        return type(media.document) is tl.Document and media.ttl_seconds is None
    if type(media) is tl.MessageMediaPoll:
        return media.attached_media is None or (type(media.attached_media) in (
            tl.MessageMediaPhoto, tl.MessageMediaDocument) and ordinary_media(media.attached_media))
    if type(media) is tl.MessageMediaDice:
        return media.game_outcome is None
    return type(media) in (tl.MessageMediaContact, tl.MessageMediaGeo, tl.MessageMediaVenue)


def group_id(value):
    return value if type(value) is int and value != 0 and -(2**63) <= value < 2**63 else None


def ordinary_member_body(raw, author):
    if (author is None
            or raw.from_id is not None and (type(raw.from_id) is not tl.PeerUser or raw.from_id.user_id != author)
            or raw.post_author is not None or raw.from_rank is not None or raw.invert_media):
        return False
    if raw.reply_to is not None:
        reply = raw.reply_to
        if (type(reply) is not tl.MessageReplyHeader or reply.reply_to_scheduled or reply.reply_to_ephemeral
                or reply.quote or any(getattr(reply, field) is not None for field in (
                    "quote_text", "quote_entities", "quote_offset", "quote_rich", "todo_item_id", "poll_option",
                    "reply_from", "reply_media"))
                or reply.reply_to_peer_id is not None
                and not exact_peer(reply.reply_to_peer_id, str(utils.get_peer_id(raw.peer_id)))):
            return False
    return True


def ordinary_member_attachment(media):
    if type(media) is tl.MessageMediaPhoto:
        return not media.live_photo and media.video is None
    if type(media) is not tl.MessageMediaDocument or media.round or media.voice:
        return False
    return not any(isinstance(attribute, (tl.DocumentAttributeAnimated, tl.DocumentAttributeSticker,
                                           tl.DocumentAttributeCustomEmoji))
                   or isinstance(attribute, tl.DocumentAttributeAudio) and attribute.voice
                   or isinstance(attribute, tl.DocumentAttributeVideo) and attribute.round_message
                   for attribute in media.document.attributes)


def ordinary_grouped_member(raw, author):
    return (group_id(raw.grouped_id) is not None and ordinary_member_body(raw, author)
            and ordinary_member_attachment(raw.media))


def ordinary_online_member(raw, author, recipient):
    return (recipient is not None and recipient != author and type(raw.peer_id) is tl.PeerUser
            and raw.peer_id.user_id == recipient and raw.grouped_id is None and not raw.post
            and ordinary_member_body(raw, author)
            and (raw.reply_to is None or not raw.reply_to.forum_topic and raw.reply_to.reply_to_top_id is None)
            and (empty_media(raw.media) or type(raw.media) is tl.MessageMediaWebPage and bool(raw.message)
                 or ordinary_member_attachment(raw.media)))


def manageable(raw, at, member_author=None, online_recipient=None):
    return (isinstance(raw, tl.Message) and flag(raw.out) and isinstance(raw.message, str)
            and (bool(raw.message) or not empty_media(raw.media)) and ordinary_media(raw.media)
            and (ordinary_online_member(raw, member_author, online_recipient) if at == ONLINE
                 else raw.grouped_id is None or ordinary_grouped_member(raw, member_author))
            and not any(flag(getattr(raw, field)) for field in (
                "from_scheduled", "legacy", "offline", "video_processing_pending",
                "paid_suggested_post_stars", "paid_suggested_post_ton"))
            and all(getattr(raw, field) is None for field in (
                "fwd_from", "via_bot_id", "via_business_bot_id", "saved_peer_id",
                "quick_reply_shortcut_id", "rich_message", "schedule_repeat_period", "reply_markup",
                "effect", "suggested_post", "paid_message_stars", "guestchat_via_from", "ttl_period",
                "report_delivery_until_date", "restriction_reason")))


def unchanged(raw, replacing_text):
    # Full pinned TL bytes retain unknown/unsupported fields too. Only actual edit
    # fields and Telegram's edit timestamp may change across edit confirmation.
    value = copy.copy(raw)
    value.date, value.edit_date = None, None
    if replacing_text:
        value.message, value.entities, value.media, value.invert_media = "", None, None, None
    return wire(value)


def confirm_replacement(raw, request):
    links = observed_entities(raw.entities, request.message, request.entities)
    if raw.invert_media:
        raise fail()
    if not empty_media(raw.media):
        # A default preview is optional. When returned, the native URL must be
        # traceable to a detected URL span in the replacement, with no overrides.
        media = raw.media
        if (type(media) is not tl.MessageMediaWebPage or media.manual
                or media.force_large_media or media.force_small_media
                or getattr(media.webpage, "url", None) not in links):
            raise fail()


def project(raw, chat_id, member_author=None, online_recipient=None):
    if (not isinstance(raw, (tl.Message, tl.MessageService))
            or not exact_peer(raw.peer_id, chat_id)):
        raise fail()
    mid, at = number(raw.id), stamp(raw.date)
    text = body(getattr(raw, "message", None))
    if isinstance(raw, tl.Message) and raw.entities is not None:
        vector(raw.entities, 1024)
    out = flag(raw.out)
    when_online = at == ONLINE
    allowed = manageable(raw, at, member_author, online_recipient)
    grouped = group_id(getattr(raw, "grouped_id", None))
    # This display-only projection intentionally carries no reply/native media
    # handles, poll state or History authority. Unknown media remains visible.
    media = getattr(raw, "media", None)
    if empty_media(media) or type(media) is tl.MessageMediaWebPage and text:
        # A link preview belongs to the text. An attachment has its own row kind.
        media = None
    editable = allowed and not when_online and grouped is None and media is None and 1 <= len(text) <= 4096
    kind = "photo" if isinstance(media, tl.MessageMediaPhoto) else "document" if isinstance(media, tl.MessageMediaDocument) else "other"
    item = dto.Message(id=str(mid), chat_id=chat_id, sent_at=raw.date.astimezone(UTC),
        direction="out" if out else "in", text=text, is_scheduled=True, grouped_id=str(grouped) if grouped is not None else None,
        media=dto.Media(kind=kind) if media is not None else None,
        ext={"telegram": {"scheduled_manageable": allowed, "scheduled_editable": editable}})
    return item, Snapshot(wire(raw), allowed, editable, grouped, when_online)


def rows(result, chat_id, maximum=MAX_ROWS, missing_id=None, *, member_author=None, online_recipient=None):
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
        item, snapshot = project(raw, chat_id, member_author, online_recipient)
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
        self.data = account.data
        self.method = method
        self.capability = "scheduled.edit" if method == "scheduled.edit" else "scheduled"

    def check(self):
        if (self.plugin.accounts.get(self.account.id) is not self.account
                or self.account.data is not self.data
                or not self.account.running or self.account.state != "connected"
                or self.account.data.get("client") is not self.client
                or self.account.data.get("scheduled_work") is not self.work
                or self.account.data.get("scheduled_ready", True) is not True
                or self.plugin.capabilities is not self.work["caps"]
                or tuple(self.plugin.capabilities.get(key) for key in ("scheduled", "scheduled.edit")) != self.work["cap_values"]
                or self.plugin.capabilities.get(self.capability) is not True
                or self.work["grouped_api"] is not None and grouped_api(self.plugin) is not self.work["grouped_api"]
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

    def member_author(self):
        return self.work["me"] if self.work["grouped_api"] is not None else None

    def check_selection(self):
        self.check()
        if self.work["revision"] != self.state["revision"] or self.state["view"]["expires"] <= monotonic():
            raise rpc.Unavailable("The original scheduled observation changed. Refresh the queue.")


def online_recipient(peer):
    return peer.user_id if type(peer) is tl.InputPeerUser else None


async def addressed(guard, peer, chat_id, mid, *, pinned=False):
    result = await guard(functions.messages.GetScheduledMessagesRequest(peer=peer, id=[mid]))
    value, snapshots = rows(result, chat_id, 1, missing_id=mid, member_author=guard.member_author(),
                            online_recipient=online_recipient(peer) if pinned else None)
    if value.messages and value.messages[0].id != str(mid):
        raise fail()
    if not value.messages:
        return None, None, None
    return value.messages[0], snapshots[str(mid)], result.messages[0]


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


def confirm_member_removal(values, chat_id, original, sending, *, when_online, author):
    from .uploads import native_media_id
    removals = [item for item in values if type(item) is tl.UpdateDeleteScheduledMessages]
    if (len(removals) != 1 or removals[0].messages != [original.id]
            or not exact_peer(removals[0].peer, chat_id)
            or when_online and type(removals[0].peer) is not tl.PeerUser):
        raise fail()
    sent = removals[0].sent_messages
    if sending:
        if type(sent) is not list or len(sent) != 1:
            raise fail()
        sent_id = number(sent[0])
    else:
        if sent is not None:
            raise fail()
        sent_id = None

    delivered = False
    for update in values:
        if isinstance(update, (tl.UpdateNewScheduledMessage, tl.UpdateNewMessage, tl.UpdateNewChannelMessage,
                               tl.UpdateEditMessage, tl.UpdateEditChannelMessage)):
            raw = update.message
            same_peer = exact_peer(raw.peer_id, chat_id)
            if not same_peer and raw.id != sent_id:
                continue
            if (not sending or delivered or not same_peer
                    or type(update) not in (tl.UpdateNewMessage, tl.UpdateNewChannelMessage)
                    or not isinstance(raw, tl.Message) or raw.id != sent_id or raw.from_scheduled is not True
                    or raw.out is not True or raw.grouped_id not in (None, original.grouped_id)
                    or raw.message != original.message or native_media_id(raw.media) != native_media_id(original.media)
                    or when_online and (type(update) is not tl.UpdateNewMessage or not ordinary_media(raw.media)
                                        or not ordinary_online_member(raw, author, original.peer_id.user_id))):
                raise fail()
            delivered = True
        elif isinstance(update, (tl.UpdateDeleteMessages, tl.UpdateDeleteChannelMessages)) and sent_id in update.messages:
            raise fail()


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
        writer = None
        if guard.member_author() is not None:
            try:
                writer = round_video_transport.Writer(guard.client, guard.check)
            except rpc.Unavailable:
                pass  # Older or unavailable senders can still display queue rows.
        result = await guard(functions.messages.GetScheduledHistoryRequest(peer=peer, hash=0))
        await guard.identity()
        guard.check()
        if writer is not None:
            writer.check()
        owner = member_session(writer) if writer is not None else None
        value, snapshots = rows(result, p.chat_id, member_author=guard.member_author() if owner is not None else None,
                                online_recipient=online_recipient(peer) if owner is not None else None)
        guard.work["view"] = {"chat": p.chat_id, "rows": snapshots, "me": guard.work["me"],
                              "expires": guard.state["started"] + TTL, "member_session": owner}
        return value
    view, mid = guard.state["view"], guard.state["mid"]
    if view is None or view["chat"] != p.chat_id or view["expires"] <= monotonic():
        raise rpc.Unavailable("Refresh the scheduled queue before another action.")
    original = view["rows"].get(str(mid))
    if original is None or not original.manageable:
        raise rpc.NotSupported("This scheduled message cannot be managed.", capability=guard.capability)
    if guard.method == "scheduled.edit" and not original.editable:
        raise rpc.NotSupported("This scheduled message cannot be edited.", capability=guard.capability)
    writer = None
    if original.grouped_id is not None or original.when_online:
        writer = round_video_transport.Writer(guard.client, guard.check)
        check_member_session(writer, view["member_session"])
    observed, current, raw = await addressed(guard, peer, p.chat_id, mid, pinned=writer is not None)
    if current != original:
        raise rpc.Unavailable("The original scheduled message changed. Refresh the queue.")
    await guard.identity()
    if guard.method == "scheduled.edit":
        replacing_text = p.text is not None and p.text != raw.message
        text = p.text if replacing_text else raw.message
        date = date_for_write(p.schedule_at if p.schedule_at is not None else observed.sent_at)
        if not replacing_text and date == observed.sent_at:
            raise rpc.InvalidParams("Change the scheduled text or time.")
        expected_unchanged = unchanged(raw, replacing_text)
        # Like TDLib, keep an observed link without a preview suppressed when
        # rescheduling. A replacement gets Telegram's default preview policy.
        no_webpage = not replacing_text and empty_media(raw.media) and any(
            type(entity) in (tl.MessageEntityUrl, tl.MessageEntityTextUrl) for entity in raw.entities or ())
        request = functions.messages.EditMessageRequest(peer=peer, id=mid,
            message=text if replacing_text else None, entities=[] if replacing_text else None,
            no_webpage=no_webpage, invert_media=not replacing_text and flag(raw.invert_media), schedule_date=date)
        await write(guard, request)
        item, after, readback = await addressed(guard, peer, p.chat_id, mid)
        if (after is None or not after.editable or item.text != text or item.sent_at != date
                or unchanged(readback, replacing_text) != expected_unchanged):
            raise fail()
        if replacing_text:
            confirm_replacement(readback, request)
        await guard.identity()
        return dto.OptionalMessageResult(message=item)
    request = (functions.messages.DeleteScheduledMessagesRequest(peer=peer, id=[mid])
               if guard.method == "scheduled.delete" else functions.messages.SendScheduledMessagesRequest(peer=peer, id=[mid]))
    if writer is not None:
        # Use the original physical writer and require its exact selected-ID
        # receipt for grouped members and when-online rows.
        def check_selection():
            guard.check_selection()
            check_member_session(writer, view["member_session"])

        writer.check()
        check_selection()
        guard.state["dispatched"] = True
        response = await writer.manage_scheduled_member(request, check_selection)
        confirm_member_removal(updates(response), p.chat_id, raw, guard.method == "scheduled.send_now",
                               when_online=original.when_online, author=guard.work["me"])
        await guard.identity()
        writer.check()
        check_member_session(writer, view["member_session"])
        return dto.Empty()
    match = removed(await write(guard, request), p.chat_id, mid)
    if guard.method == "scheduled.send_now":
        if len(match) != 1 or match[0] is None:
            raise fail()  # Queue disappearance alone cannot prove send vs deletion.
    elif match != [None]:
        if match:  # An explicit sent mapping is not a deletion confirmation.
            raise fail()
        item, _, _ = await addressed(guard, peer, p.chat_id, mid)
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
                raise rpc.NotSupported("Scheduled text replacement does not accept formatting entities.",
                                       capability="scheduled.edit")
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
    album_api = grouped_api(plugin)
    if (work is None or work["client"] is not client or work["caps"] is not plugin.capabilities
            or work["cap_values"] != caps or work["grouped_api"] is not album_api):
        work = {"client": client, "caps": plugin.capabilities, "cap_values": caps, "grouped_api": album_api,
                "me": None, "view": None, "revision": 0}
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
