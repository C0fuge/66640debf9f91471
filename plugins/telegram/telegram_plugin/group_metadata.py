"""Original full-peer title/about observations and one exact metadata mutation."""
import copy
from dataclasses import dataclass
from datetime import datetime
from time import monotonic

from contact_hub_sdk import errors as rpc, types as dto
from telethon import functions, types as tl, utils
from telethon.tl.alltlobjects import tlobjects

from .mapping import peer_id, resolve_chat
from . import permissions_wire

METHODS = ("group.edit_title", "group.edit_about")
MAX_BYTES = 1024 * 1024


def fail():
    return rpc.Internal("Telegram returned incomplete or contradictory group metadata.")


def number(value, *, minimum=0, bits=32):
    if type(value) is not int or not minimum <= value < 2**(bits - 1):
        raise fail()
    return value


def flag(value):
    if value is not None and type(value) is not bool:
        raise fail()
    return value is True


def text(value):
    try:
        valid = isinstance(value, str) and len(value.encode()) <= 32 * 1024
    except UnicodeError:
        valid = False
    if not valid:
        raise fail()
    return value


def validate(p, method):
    field, limit = ("title", 128) if method == "group.edit_title" else ("about", 255)
    value = getattr(p, field)
    try:
        valid = (isinstance(value, str) and "\0" not in value and len(value.encode("utf-16-le")) // 2 <= limit
                 and len(value.encode()) <= limit * 4 and (field == "about" or bool(value.strip())))
    except UnicodeError:
        valid = False
    if not valid:
        raise rpc.InvalidParams(field=field)


def vector(value, bound):
    if not isinstance(value, list) or len(value) > bound:
        raise fail()
    return value


def family(value, prototype):
    cls = type(value)
    if tlobjects.get(getattr(cls, "CONSTRUCTOR_ID", None)) is not cls or cls.SUBCLASS_OF_ID != prototype.SUBCLASS_OF_ID:
        raise fail()


def envelope(value, reserve=0):
    try:
        size = len(bytes(value))
    except (TypeError, ValueError, UnicodeError, OverflowError, AttributeError):
        raise fail() from None
    if size + reserve > MAX_BYTES:
        raise fail()


def entity(raw, peer):
    cls = tl.Chat if type(peer) is tl.InputPeerChat else tl.Channel
    expected = peer.chat_id if cls is tl.Chat else peer.channel_id
    if type(raw) is not cls or number(raw.id, minimum=1, bits=64) != expected or peer_id(raw) != peer_id(peer):
        raise fail()
    state = tuple(flag(getattr(raw, field, None)) for field in ("creator", "left", "deactivated", "min", "monoforum", "gigagroup"))
    if any(state[1:]) or getattr(raw, "migrated_to", None) is not None:
        raise rpc.NotSupported("This group peer is unsupported for metadata editing.", capability="group.edit")
    if cls is tl.Channel:
        number(raw.access_hash, minimum=-(2**63), bits=64)
        if raw.access_hash != peer.access_hash:
            raise fail()
        mega, broadcast = flag(raw.megagroup), flag(raw.broadcast)
        if mega == broadcast or flag(raw.forum) and not mega:
            raise rpc.NotSupported("This channel classification is unsupported.", capability="group.edit")
        kind = "supergroup" if mega else "broadcast"
    else:
        kind = "basicGroup"
    rights = raw.admin_rights
    if rights is not None:
        if type(rights) is not tl.ChatAdminRights:
            raise fail()
        for key, value in rights.to_dict().items():
            if key != "_":
                flag(value)
    can_edit = state[0] or rights is not None and flag(rights.change_info)
    restrictions = []
    for field in ("banned_rights", "default_banned_rights"):
        value = getattr(raw, field, None)
        if value is not None and type(value) is not tl.ChatBannedRights:
            raise fail()
        if value is not None:
            for key, bit in value.to_dict().items():
                if key not in ("_", "until_date"):
                    flag(bit)
            if not isinstance(value.until_date, datetime) or value.until_date.tzinfo is None or value.until_date.utcoffset() is None:
                raise fail()
        restrictions.append(None if value is None else bytes(value))
    # Relevant permission/identity fields only: counters, participant rosters,
    # online state and unrelated full-peer presentation are not CAS predicates.
    identity = (type(peer), bytes(peer), kind, state, None if rights is None else bytes(rights), *restrictions)
    return kind, can_edit, identity


@dataclass(frozen=True)
class Snapshot:
    peer: object
    raw_entity: object
    raw_full: object
    title: str
    about: str
    kind: str
    can_edit: bool
    identity: tuple
    default_rights_wire: tuple | None = None

    @property
    def fingerprint(self):
        return self.identity, self.title, self.about


async def observe(guard, peer, chat_id, *, include_invite=False, strict_auxiliary=False, validate_auxiliary=None, validate_scope=None):
    if type(peer) is tl.InputPeerChat:
        number(peer.chat_id, minimum=1, bits=64)
        request = functions.messages.GetFullChatRequest(chat_id=peer.chat_id)
        expected, full_cls = peer.chat_id, tl.ChatFull
    elif type(peer) is tl.InputPeerChannel:
        number(peer.channel_id, minimum=1, bits=64)
        number(peer.access_hash, minimum=-(2**63), bits=64)
        request = functions.channels.GetFullChannelRequest(channel=utils.get_input_channel(peer))
        expected, full_cls = peer.channel_id, tl.ChannelFull
    else:
        raise rpc.NotSupported("Only whole groups and channels have this metadata.", capability="group.edit")
    if peer_id(peer) != chat_id:
        raise fail()
    result = await guard(request)
    if type(result) is not tl.messages.ChatFull or type(result.full_chat) is not full_cls:
        raise fail()
    if number(result.full_chat.id, minimum=1, bits=64) != expected:
        raise fail()
    chats, users = vector(result.chats, 256), vector(result.users, 256)
    for row in chats:
        family(row, tl.Chat)
    for row in users:
        family(row, tl.User)
    if strict_auxiliary:
        chat_ids, user_ids = set(), set()
        for rows, seen, key in ((chats, chat_ids, peer_id), (users, user_ids, lambda row: row.id)):
            for row in rows:
                number(row.id, minimum=1, bits=64)
                value = key(row)
                if value in seen:
                    raise fail()
                seen.add(value)
    matches = [row for row in chats if peer_id(row) == chat_id]
    if len(matches) != 1:
        raise fail()
    raw = matches[0]
    if validate_scope is not None:
        validate_scope(raw)
    kind, can_edit, identity = entity(raw, peer)
    title, about = text(raw.title), text(result.full_chat.about)
    # Bearer links are never retained by metadata/slow-mode proofs. Their
    # independent sub-observation may fail without erasing valid title/about.
    raw_invite = result.full_chat.exported_invite
    bounded = copy.deepcopy(result)
    bounded.full_chat.exported_invite = None
    invite_complete = True
    invite_size = 0
    if raw_invite is not None:
        # Do not let malformed primitives allocate via bytes(int), or an
        # over-limit bearer/title expand serialization of this independent read.
        invite_complete = type(raw_invite) in (tl.ChatInviteExported, tl.ChatInvitePublicJoinRequests)
        if type(raw_invite) is tl.ChatInviteExported:
            invite_complete = (type(raw_invite.link) is str and len(raw_invite.link) <= 2048
                and (raw_invite.title is None or type(raw_invite.title) is str and len(raw_invite.title) <= 32 * 1024)
                and (raw_invite.subscription_pricing is None or type(raw_invite.subscription_pricing) is tl.StarsSubscriptionPricing))
        if invite_complete:
            try:
                invite_size = len(bytes(raw_invite))
            except Exception:
                # Struct/codec failures belong only to the invite subread; no
                # exception payload or malformed bearer is adopted or logged.
                invite_complete = False
    reserve = 0
    if type(result.full_chat) is tl.ChannelFull:
        interval = result.full_chat.slowmode_seconds
        if interval is not None and (type(interval) is not int or not 0 <= interval < 2**31):
            # Slow-mode field failure is isolated from valid title/about. Reserve
            # its maximum encoded width while checking the remaining envelope.
            bounded.full_chat.slowmode_seconds = None
            reserve = 4
    envelope(bounded, reserve)
    invite_complete = invite_complete and len(bytes(bounded)) + reserve + invite_size <= MAX_BYTES
    guard.check()
    detached = copy.deepcopy(result.full_chat)
    detached.exported_invite = None
    snapshot = Snapshot(copy.deepcopy(peer), copy.deepcopy(raw), detached, title, about, kind, can_edit, identity,
                        permissions_wire.evidence(raw.default_banned_rights))
    if validate_auxiliary is not None:
        validate_auxiliary(result, snapshot)
    return (snapshot, raw_invite, invite_complete) if include_invite else snapshot


def rich_ack(value, original, desired):
    if type(value) not in (tl.Updates, tl.UpdatesCombined):
        raise fail()
    updates, chats, users = vector(value.updates, 512), vector(value.chats, 256), vector(value.users, 256)
    if not isinstance(value.date, datetime) or value.date.tzinfo is None or value.date.utcoffset() is None:
        raise fail()
    number(value.seq)
    if type(value) is tl.UpdatesCombined and number(value.seq_start) > value.seq:
        raise fail()
    for row in chats:
        family(row, tl.Chat)
    for row in users:
        family(row, tl.User)
    for row in updates:
        family(row, tl.UpdateChat)
    envelope(value)
    target = peer_id(original.peer)
    matches = [row for row in chats if peer_id(row) == target]
    if len(matches) > 1:
        raise fail()
    found = False
    if matches:
        kind, _, _ = entity(matches[0], original.peer)
        if kind != original.kind or text(matches[0].title) != desired:
            raise fail()
        found = True
    seen = set()
    for update in updates:
        if type(update) in (tl.UpdateChat, tl.UpdateChannel):
            field = "chat_id" if type(update) is tl.UpdateChat else "channel_id"
            mid = number(getattr(update, field), minimum=1, bits=64)
            expected_cls = tl.UpdateChat if type(original.peer) is tl.InputPeerChat else tl.UpdateChannel
            expected_id = original.peer.chat_id if expected_cls is tl.UpdateChat else original.peer.channel_id
            if type(update) is expected_cls and mid == expected_id:
                key = (type(update), mid)
                if key in seen:
                    raise fail()
                seen.add(key)
                found = True
        elif type(update) in (tl.UpdateNewMessage, tl.UpdateNewChannelMessage):
            message = update.message
            if type(message) is not tl.MessageService or type(message.action) is not tl.MessageActionChatEditTitle:
                continue
            if type(message.peer_id) not in (tl.PeerChat, tl.PeerChannel):
                raise fail()
            number(message.peer_id.chat_id if type(message.peer_id) is tl.PeerChat else message.peer_id.channel_id, minimum=1, bits=64)
            if peer_id(message.peer_id) != target:
                continue
            expected_update = tl.UpdateNewMessage if type(original.peer) is tl.InputPeerChat else tl.UpdateNewChannelMessage
            if type(update) is not expected_update or not isinstance(message.date, datetime) or message.date.tzinfo is None or message.date.utcoffset() is None:
                raise fail()
            number(update.pts)
            number(update.pts_count)
            mid = number(message.id, minimum=1)
            key = ("service", mid)
            if key in seen or text(message.action.title) != desired:
                raise fail()
            seen.add(key)
            found = True
    if not found:
        raise fail()


async def execute(guard, p, method):
    view = guard.state["group_view"]
    if (view is None or view["expires"] <= monotonic() or view["me"] != guard.work["me"]
            or view["self_key"] != guard.work["self_key"]):
        raise rpc.Unavailable("Read fresh group metadata before another action.")
    original = view["snapshot"]
    if peer_id(original.peer) != p.chat_id or not original.can_edit:
        raise rpc.Forbidden("Fresh creator or change-info administrator rights are required.")
    peer = await resolve_chat(guard, p.chat_id)
    current = await observe(guard, peer, p.chat_id)
    if current.fingerprint != original.fingerprint or not current.can_edit:
        raise rpc.Unavailable("The original group metadata or permissions changed. Read them again.")
    title = method == "group.edit_title"
    desired = p.title if title else p.about
    if desired == (original.title if title else original.about):
        raise rpc.InvalidParams("Change the group metadata before saving.")
    if title:
        request = (functions.messages.EditChatTitleRequest(chat_id=peer.chat_id, title=desired) if type(peer) is tl.InputPeerChat
                   else functions.channels.EditTitleRequest(channel=utils.get_input_channel(peer), title=desired))
    else:
        request = functions.messages.EditChatAboutRequest(peer=peer, about=desired)
    reply = await guard.mutate(request)  # Existing dispatch/rejection/unknown fence, exactly once.
    if title:
        rich_ack(reply, original, desired)
    elif reply is not True:
        raise fail()
    guard.state["acknowledged"] = True
    await guard.identity()
    after = await observe(guard, peer, p.chat_id)
    if after.kind != original.kind or after.identity[:2] != original.identity[:2]:
        raise fail()
    if after.title != (desired if title else original.title) or after.about != (original.about if title else desired):
        raise fail()
    guard.check()
    return dto.Empty()
