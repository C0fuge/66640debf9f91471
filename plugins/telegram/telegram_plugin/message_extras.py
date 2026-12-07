"""Original-run observed readers and addressed translation, never read receipts."""
import asyncio
import json
import re
from datetime import UTC, datetime
from time import monotonic
from urllib.parse import urlsplit

from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.wire import to_wire
from telethon import functions, types as tl, utils

from .self_identity import fresh_self_peer

from .mapping import _ENTITY_NAMES, entities_from_tl, identifier, inline_buttons, resolve_chat
from .session import translated

TEXT_BYTES = 256 * 1024
RESULT_BYTES = 1024 * 1024
MAX_ENTITIES = 1024
MAX_READERS = 4096
CAPS = {"messages.seen_by": "seen_by", "messages.translate": "translate", "messages.transcribe": "transcribe",
        "bots.press_button": "bots.buttons"}


def invalidate(account):
    account.data.pop("message_extras_work", None)
    account.data["message_extras_ready"] = False


async def drain(account):
    pool = account.data.get("message_extras_pool")
    if pool is not None and pool["tasks"]:
        await asyncio.shield(asyncio.gather(*tuple(pool["tasks"]), return_exceptions=True))


def fail():
    return rpc.Internal("Telegram returned incomplete or contradictory message metadata.")


def number(value, bits=64):
    if type(value) is not int or not 0 < value < 2**(bits - 1):
        raise fail()
    return value


def flag(value):
    if value is not None and type(value) is not bool:
        raise fail()
    return value is True


def vector(value, limit=1024):
    if not isinstance(value, list) or len(value) > limit:
        raise fail()
    return value


def stamp(value):
    if (not isinstance(value, datetime) or value.tzinfo is None or value.utcoffset() is None
            or value.microsecond or not -(2**31) <= value.timestamp() < 2**31):
        raise fail()
    return int(value.timestamp())


def text(value, maximum=TEXT_BYTES):
    try:
        valid = isinstance(value, str) and len(value) <= maximum and len(value.encode()) <= maximum
    except UnicodeError:
        valid = False
    if not valid:
        raise fail()
    return value


def bounded(value):
    if len(json.dumps(to_wire(value), ensure_ascii=False, separators=(",", ":")).encode()) > RESULT_BYTES:
        raise fail()
    return value


class Guard:
    def __init__(self, plugin, account, client, work, state, method):
        self.plugin, self.account, self.client, self.work, self.state = plugin, account, client, work, state
        self.capability, self.me = CAPS[method], None

    def __getattr__(self, name):
        return getattr(self.client, name)

    def check(self):
        if (self.plugin.accounts.get(self.account.id) is not self.account
                or not self.account.running or self.account.state != "connected"
                or self.account.data.get("client") is not self.client
                or self.account.data.get("message_extras_work") is not self.work
                or self.account.data.get("message_extras_ready", True) is not True
                or self.plugin.capabilities is not self.work["caps"]
                or self.plugin.capabilities.get(self.capability) is not True):
            raise rpc.Unavailable("This read belongs to an unavailable account run.")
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

    async def self_identity(self):
        peer = await fresh_self_peer(self)
        if not isinstance(peer, tl.InputPeerUser):
            raise rpc.AuthRequired()
        uid = number(peer.user_id)
        if self.me is not None and self.me != uid or self.work["me"] is not None and self.work["me"] != uid:
            raise rpc.Unavailable("The original Telegram identity changed.")
        self.me = self.work["me"] = uid


def peer_key(peer):
    if isinstance(peer, (tl.PeerUser, tl.InputPeerUser)):
        return "user", number(peer.user_id)
    if isinstance(peer, (tl.PeerChat, tl.InputPeerChat)):
        return "chat", number(peer.chat_id)
    if isinstance(peer, (tl.PeerChannel, tl.InputPeerChannel)):
        return "channel", number(peer.channel_id)
    raise fail()


def auxiliary(result):
    for field in ("users", "chats", "topics"):
        vector(getattr(result, field, []))


def identity(raw, *, translated_text=False):
    sender = None if raw.from_id is None else peer_key(raw.from_id)
    topic = None
    if raw.reply_to is not None:
        header = raw.reply_to
        if not isinstance(header, tl.MessageReplyHeader) or flag(header.reply_to_scheduled):
            raise fail()
        if header.reply_to_peer_id is not None and peer_key(header.reply_to_peer_id) != peer_key(raw.peer_id):
            raise fail()
        for mid in (header.reply_to_msg_id, header.reply_to_top_id):
            if mid is not None:
                number(mid, 32)
        if flag(header.forum_topic):
            topic = header.reply_to_top_id if header.reply_to_top_id is not None else header.reply_to_msg_id
            if topic is None:
                raise fail()  # No invented General=1 or parent-chain walking.
    value = (number(raw.id, 32), peer_key(raw.peer_id), stamp(raw.date), flag(raw.out), sender, topic)
    if translated_text:
        body = text(raw.message)
        if not body:
            raise rpc.InvalidParams("This message has no text to translate.", field="message_id")
        spans = vector(raw.entities or [], MAX_ENTITIES)
        translated_entities(body, spans)
        # A finite exact negative content fence, not a second request's text.
        encoded, size = [], 0
        for entity in spans:
            wire = bytes(entity)
            size += len(wire)
            if size > RESULT_BYTES:
                raise fail()
            encoded.append(wire)
        value += (body, tuple(encoded))
    return value


async def addressed(guard, peer, p):
    mid = identifier(p.message_id, "message_id")
    request = (functions.channels.GetMessagesRequest(utils.get_input_channel(peer), [tl.InputMessageID(mid)])
               if isinstance(peer, tl.InputPeerChannel) else functions.messages.GetMessagesRequest([tl.InputMessageID(mid)]))
    result = await guard(request)
    if not isinstance(result, (tl.messages.Messages, tl.messages.MessagesSlice, tl.messages.ChannelMessages)):
        raise fail()
    auxiliary(result)
    rows = vector(result.messages, 1)
    if not rows or isinstance(rows[0], tl.MessageEmpty):
        raise rpc.NotFound(kind="message")
    raw = rows[0]
    if not isinstance(raw, tl.Message):
        raise rpc.NotSupported("Service messages are not supported by this read.", capability=guard.capability)
    if (number(raw.id, 32) != mid or peer_key(raw.peer_id) != peer_key(peer)
            or str(utils.get_peer_id(raw.peer_id)) != p.chat_id):
        raise rpc.NotFound(kind="message")
    if (raw.saved_peer_id is not None or raw.quick_reply_shortcut_id is not None
            or getattr(raw, "scheduled", False) is not False or raw.rich_message is not None):
        raise rpc.NotSupported("This message scope is unsupported.", capability=guard.capability)
    identity(raw)
    return raw


async def seen_peer(guard, peer):
    if isinstance(peer, tl.InputPeerUser):
        result = await guard(functions.users.GetFullUserRequest(utils.get_input_user(peer)))
        if not isinstance(result, tl.users.UserFull) or not isinstance(result.full_user, tl.UserFull):
            raise fail()
        auxiliary(result)
        users = [row for row in result.users if isinstance(row, (tl.User, tl.UserEmpty)) and row.id == peer.user_id]
        if number(result.full_user.id) != peer.user_id or len(users) != 1 or not isinstance(users[0], tl.User):
            raise fail()
        user = users[0]
        if (number(user.id) == guard.me or flag(user.min) or flag(user.deleted) or flag(user.bot) or flag(user.support)):
            raise rpc.NotSupported("This private read-date scope is unsupported.", capability="seen_by")
        if flag(result.full_user.read_dates_private):
            raise rpc.Forbidden()
        return
    if isinstance(peer, tl.InputPeerChat):
        result = await guard(functions.messages.GetFullChatRequest(peer.chat_id))
        if not isinstance(result, tl.messages.ChatFull) or not isinstance(result.full_chat, tl.ChatFull):
            raise fail()
        expected, cls = peer.chat_id, tl.Chat
    elif isinstance(peer, tl.InputPeerChannel):
        result = await guard(functions.channels.GetFullChannelRequest(utils.get_input_channel(peer)))
        if not isinstance(result, tl.messages.ChatFull) or not isinstance(result.full_chat, tl.ChannelFull):
            raise fail()
        expected, cls = peer.channel_id, tl.Channel
        if flag(result.full_chat.participants_hidden):
            raise rpc.NotSupported("Participant read metadata is hidden.", capability="seen_by")
    else:
        raise rpc.NotSupported(capability="seen_by")
    auxiliary(result)
    rows = [row for row in result.chats if isinstance(row, cls) and row.id == expected]
    if number(result.full_chat.id) != expected or len(rows) != 1:
        raise fail()
    raw = rows[0]
    if isinstance(raw, tl.Chat):
        if raw.migrated_to is not None or flag(raw.deactivated):
            raise rpc.NotSupported(capability="seen_by")
    elif flag(raw.min) or flag(raw.monoforum) or flag(raw.broadcast) or not flag(raw.megagroup):
        raise rpc.NotSupported("This peer is not an ordinary group.", capability="seen_by")


async def seen(guard, p):
    peer = await resolve_chat(guard, p.chat_id)
    raw = await addressed(guard, peer, p)
    original = identity(raw)
    if not flag(raw.out) or raw.from_id is not None and peer_key(raw.from_id) != ("user", guard.me):
        raise rpc.NotSupported("Read participants are available only for own outgoing messages.", capability="seen_by")
    await seen_peer(guard, peer)
    if isinstance(peer, tl.InputPeerUser):
        result = await guard(functions.messages.GetOutboxReadDateRequest(peer=peer, msg_id=raw.id))
        if not isinstance(result, tl.OutboxReadDate):
            raise fail()
        rows = [tl.ReadParticipantDate(peer.user_id, result.date)]
    else:
        rows = await guard(functions.messages.GetMessageReadParticipantsRequest(peer=peer, msg_id=raw.id))
    users, ids = [], set()
    for row in vector(rows, MAX_READERS):
        if not isinstance(row, tl.ReadParticipantDate):
            raise fail()
        uid, at = number(row.user_id), stamp(row.date)
        if uid in ids:
            raise fail()
        ids.add(uid)
        users.append(dto.SeenByEntry(user_id=str(uid), at=row.date.astimezone(UTC) if at else None))
    value = bounded(dto.MessagesSeenByResult(users=users))
    if identity(await addressed(guard, peer, p)) != original:
        raise rpc.Unavailable("The original message changed. Request its current state.")
    return value


def translated_entities(body, rows):
    rows = vector(rows, MAX_ENTITIES)
    if not rows:
        return []
    boundary, units = {0}, 0
    for char in body:
        units += 2 if ord(char) > 0xffff else 1
        boundary.add(units)
    for raw in rows:
        if type(raw) not in _ENTITY_NAMES:
            raise rpc.NotSupported("This translation contains unsupported formatting.", capability="translate")
        if (type(raw.offset) is not int or type(raw.length) is not int or raw.offset < 0 or raw.length < 0
                or raw.offset not in boundary or raw.offset + raw.length not in boundary):
            raise fail()
        for field in ("url", "language"):
            value = getattr(raw, field, None)
            if value is not None:
                text(value, 4096)
        if getattr(raw, "user_id", None) is not None:
            number(raw.user_id)
        if getattr(raw, "document_id", None) is not None:
            number(raw.document_id)
        flag(getattr(raw, "collapsed", None))
    return entities_from_tl(rows)


async def translate(guard, p):
    peer = await resolve_chat(guard, p.chat_id)
    raw = await addressed(guard, peer, p)
    original = identity(raw, translated_text=True)
    result = await guard(functions.messages.TranslateTextRequest(to_lang=p.to_language, peer=peer, id=[raw.id], text=None, tone=None))
    if not isinstance(result, tl.messages.TranslateResult) or len(vector(result.result, 1)) != 1 or not isinstance(result.result[0], tl.TextWithEntities):
        raise fail()
    actual = result.result[0]
    body = text(actual.text)
    value = bounded(dto.MessagesTranslateResult(text=body, entities=translated_entities(body, actual.entities)))
    if identity(await addressed(guard, peer, p), translated_text=True) != original:
        raise rpc.Unavailable("The original message text changed. Request its current state.")
    return value


def voice_identity(raw):
    media = raw.media
    document = media.document if isinstance(media, tl.MessageMediaDocument) else None
    if not isinstance(document, tl.Document) or media.ttl_seconds is not None or not any(
        isinstance(attribute, tl.DocumentAttributeAudio) and attribute.voice is True
        for attribute in document.attributes
    ):
        raise rpc.NotSupported("This message has no voice attachment.", capability="transcribe")
    return identity(raw), number(document.id)


def transcription_value(result):
    return number(result.transcription_id), dto.MessagesTranscribeResult(
        text=text(result.text), pending=flag(result.pending),
    )


def transcription_update(account, client, update):
    work = account.data.get("message_extras_work")
    if work is None or work["client"] is not client or account.state != "connected":
        return
    try:
        key = str(utils.get_peer_id(update.peer)), str(number(update.msg_id, 32))
        transcription_id, value = transcription_value(update)
    except (rpc.PluginError, TypeError, ValueError):
        return
    known = work["transcriptions"].get(key)
    if known is not None and known[1] == transcription_id and known[2].pending:
        work["transcriptions"][key] = known[0], transcription_id, value
    elif key in work["transcribing"]:
        work["transcribing"][key] = transcription_id, value


async def transcribe(guard, p):
    peer = await resolve_chat(guard, p.chat_id)
    raw = await addressed(guard, peer, p)
    original = voice_identity(raw)
    key = p.chat_id, p.message_id
    results = guard.work["transcriptions"]
    pending = guard.work["transcribing"]
    cached = results.get(key)
    if cached is not None and cached[0] == original:
        return cached[2]
    if key in pending:
        raise rpc.Unavailable("This voice message already has an active transcription request.")
    pending[key] = None
    try:
        result = await guard(functions.messages.TranscribeAudioRequest(peer=peer, msg_id=raw.id))
        if not isinstance(result, tl.messages.TranscribedAudio):
            raise fail()
        transcription_id, value = transcription_value(result)
        if voice_identity(await addressed(guard, peer, p)) != original:
            raise rpc.Unavailable("The original voice attachment changed.")
        update = pending[key]
        if value.pending and update is not None and update[0] == transcription_id:
            value = update[1]
        if len(results) >= 128 and key not in results:
            results.pop(next(iter(results)))
        results[key] = original, transcription_id, value
        return value
    finally:
        pending.pop(key, None)


async def press_button(guard, p):
    peer = await resolve_chat(guard, p.chat_id)
    raw = await addressed(guard, peer, p)
    buttons = inline_buttons(raw)
    if (type(p.row) is not int or type(p.column) is not int or buttons is None
            or not 0 <= p.row < len(buttons) or not 0 <= p.column < len(buttons[p.row])):
        raise rpc.InvalidParams("The original button is unavailable.", field="button")
    button = buttons[p.row][p.column]
    if button.kind != "callback" or button != p.button:
        raise rpc.InvalidParams("The original button changed.", field="button")
    original = raw.reply_markup.rows[p.row].buttons[p.column]
    result = await guard(functions.messages.GetBotCallbackAnswerRequest(peer=peer, msg_id=raw.id, data=original.type.data))
    if not isinstance(result, tl.messages.BotCallbackAnswer):
        raise fail()
    body = None if result.message is None else text(result.message, 4096)
    link = None
    if result.url is not None:
        url = text(result.url, 4096)
        try:
            target = urlsplit(url)
            if target.scheme in ("http", "https") and target.hostname and target.username is None and not any(ord(ch) < 33 for ch in url):
                link = url
        except ValueError:
            pass
    return dto.BotsPressButtonResult(text=body, url=link)


OPERATIONS = {"messages.seen_by": seen, "messages.translate": translate, "messages.transcribe": transcribe,
              "bots.press_button": press_button}


async def perform(plugin, account, client, work, pool, state, p, method):
    guard = Guard(plugin, account, client, work, state, method)
    try:
        async with asyncio.timeout(max(0, state["deadline"] - monotonic())):
            guard.check()
            await guard.self_identity()
            result = await OPERATIONS[method](guard, p)
            await guard.self_identity()
            guard.check()
            return result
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
    identifier(p.chat_id, "chat_id", peer=True)
    identifier(p.message_id, "message_id")
    if method == "messages.translate" and (not isinstance(p.to_language, str) or re.fullmatch("[a-z]{2}", p.to_language) is None):
        raise rpc.NotSupported("Only exact lowercase two-letter translation languages are supported.", capability="translate")
    pool = account.data.setdefault("message_extras_pool", {"active": 0, "tasks": set()})
    work = account.data.get("message_extras_work")
    if work is None or work["client"] is not client or work["caps"] is not plugin.capabilities:
        work = {"client": client, "caps": plugin.capabilities, "me": None,
                "transcriptions": {}, "transcribing": {}}
        account.data["message_extras_work"] = work
    state = {"cancelled": False, "deadline": monotonic() + METHODS[method].timeout_seconds}
    Guard(plugin, account, client, work, state, method).check()
    if pool["active"] >= 4:
        raise rpc.Unavailable("Too many message-metadata reads are active.")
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
