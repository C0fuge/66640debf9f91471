"""One original static supergroup photo removal; no media/cache/update adoption.

Photo facts are the entire pinned decoded-field observation, not raw TL flag
attestation or a server version. Only received rights use receive-bound evidence.
"""
from dataclasses import dataclass, replace
import copy
from time import monotonic
import re

from contact_hub_sdk import current_request, errors as rpc
from contact_hub_sdk.registry import METHODS
from telethon import errors as tg, functions, types as tl, utils

from . import group_metadata as meta, group_member_invite as pairs, group_member_ban as ban
from . import group_member_admin as admin, join_requests as groups
from .mapping import identifier, peer_id

METHOD = "group.edit_photo"
CAPS = ("chat.get", "group.photo")
FAMILY = "photo_view"
SIZE_FIELDS = {
    tl.PhotoSizeEmpty: {"type"}, tl.PhotoSize: {"type", "w", "h", "size"},
    tl.PhotoCachedSize: {"type", "w", "h", "bytes"},
    tl.PhotoStrippedSize: {"type", "bytes"}, tl.PhotoPathSize: {"type", "bytes"},
    tl.PhotoSizeProgressive: {"type", "w", "h", "sizes"},
}


def methods(plugin):
    return tuple((name, METHODS.get(name), plugin._handlers.get(name),
                  getattr(getattr(plugin, plugin._handlers.get(name, ""), None), "__func__", None))
                 for name in ("chats.get", METHOD))


def version_supported(plugin):
    advertised = plugin.api_version
    match = re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", advertised, re.ASCII) if type(advertised) is str else None
    own = tuple(map(int, match.groups())) if match else None
    core = plugin.core_api_version
    return (pairs.version_supported(plugin) and type(core) is tuple and len(core) == 3
            and all(type(value) is int and value >= 0 for value in core) and core[1] >= 7
            and own is not None and own[0] == 1 and own[1] >= 7
            and all(info is not None and info.name == name and info.direction == "core_to_plugin"
                    and info.capability == ("chat.get" if name == "chats.get" else "group.photo")
                    and (name != METHOD or info.timeout_seconds == 600 and info.progress is True)
                    and handler is not None and implementation is not None
                    and getattr(implementation, "__ch_method__", None) == name
                    for name, info, handler, implementation in methods(plugin)))


def require(plugin):
    if not version_supported(plugin):
        raise rpc.NotSupported("Group photo removal requires API 1.7.", capability="group.photo")
    for key in CAPS:
        if plugin.capabilities.get(key) is not True:
            raise rpc.NotSupported(capability=key)


def revoke(work):
    """An observed original-owner loss cannot resurrect on a later restoration."""
    if work is not None:
        for key in pairs.FAMILIES:
            work[key] = None
        for key in ("invite_timer", "join_requests_timer", "photo_timer", "create_timer", "group_join_timer"):
            timer = work.pop(key, None)
            if timer is not None:
                timer.cancel()


def raw_params(raw):
    # Called by the plugin BEFORE the generated optional-default decoder.
    if type(raw) is not dict or set(raw) not in ({"account_id", "chat_id"}, {"account_id", "chat_id", "path"}):
        raise rpc.InvalidParams("Invalid original group photo parameters.")
    if type(raw["account_id"]) is not str or not raw["account_id"]:
        raise rpc.InvalidParams(field="account_id")
    if type(raw["chat_id"]) is not str:
        raise rpc.InvalidParams(field="chat_id")
    identifier(raw["chat_id"], "chat_id", peer=True)
    if "path" in raw:
        from contact_hub_sdk.group_photo import validate_wire
        from contact_hub_sdk.wire import DecodeError
        try:
            validate_wire("GroupPreviewPhotoParams", raw)
        except DecodeError:
            raise rpc.InvalidParams(field="path") from None


@dataclass(frozen=True)
class Params:
    account_id: str
    chat_id: str


def validate(p):
    context = current_request()
    # A generated DTO with path=None is ambiguous without its original wire
    # presence. Direct callers must use the exact canonical two-key form.
    raw = context.raw_params if context is not None else vars(p) if hasattr(p, "__dict__") else None
    raw_params(raw)
    if any(type(getattr(p, key, None)) is not str or getattr(p, key) != raw[key] for key in raw):
        raise rpc.InvalidParams()
    if "path" in raw:
        from .group_photo_upload import Params as UploadParams
        return UploadParams(raw["account_id"], raw["chat_id"], raw["path"])
    return Params(raw["account_id"], raw["chat_id"])


def shape(value, cls, fields):
    if type(value) is not cls or set(vars(value)) != set(fields):
        raise meta.fail()
    meta.family(value, cls)


def blob(value, bound):
    if type(value) is not bytes or len(value) > bound:
        raise meta.fail()
    return value


def vector(value, bound):
    if type(value) is not list:
        raise meta.fail()
    return meta.vector(value, bound)


def photo(compact, full):
    """Validate ORIGINAL received objects before retaining detached facts."""
    if type(compact) is tl.ChatPhotoEmpty and type(full) is tl.PhotoEmpty:
        shape(compact, tl.ChatPhotoEmpty, ())
        shape(full, tl.PhotoEmpty, ("id",))
        meta.number(full.id, minimum=-(2**63), bits=64)
        return "absent", (tl.ChatPhotoEmpty, tl.PhotoEmpty, full.id)
    shape(compact, tl.ChatPhoto, ("photo_id", "dc_id", "has_video", "stripped_thumb"))
    shape(full, tl.Photo, ("id", "access_hash", "file_reference", "date", "sizes", "dc_id", "has_stickers", "video_sizes"))
    pid = meta.number(full.id, minimum=1, bits=64)
    dc = meta.number(full.dc_id, minimum=1)
    if meta.number(compact.photo_id, minimum=1, bits=64) != pid or meta.number(compact.dc_id, minimum=1) != dc:
        raise meta.fail()
    pairs.hash_value(full.access_hash)
    reference = blob(full.file_reference, 4096)
    ban.date(full.date)
    stickers, video = pairs.strict_flag(full.has_stickers), pairs.strict_flag(compact.has_video)
    thumb = None if compact.stripped_thumb is None else blob(compact.stripped_thumb, 64 * 1024)
    sizes, ordinary = [], False
    total = len(reference) + (0 if thumb is None else len(thumb))
    for row in vector(full.sizes, 32):
        cls = type(row)
        if cls not in SIZE_FIELDS:
            raise meta.fail()
        shape(row, cls, SIZE_FIELDS[cls])
        if type(row.type) is not str:
            raise meta.fail()
        meta.text(row.type)
        total += len(row.type.encode()) + 64
        fields = [cls, row.type]
        if cls in (tl.PhotoSize, tl.PhotoCachedSize, tl.PhotoSizeProgressive):
            fields += [meta.number(row.w, minimum=1), meta.number(row.h, minimum=1)]
        if cls is tl.PhotoSize:
            fields.append(meta.number(row.size))
            ordinary = True
        elif cls is tl.PhotoSizeProgressive:
            steps = tuple(meta.number(item) for item in vector(row.sizes, 32))
            if not steps or any(a >= b for a, b in zip(steps, steps[1:])):
                raise meta.fail()
            fields.append(steps)
            total += 4 * len(steps)
            ordinary = True
        elif cls in (tl.PhotoCachedSize, tl.PhotoStrippedSize, tl.PhotoPathSize):
            fields.append(blob(row.bytes, 64 * 1024))
            total += len(row.bytes)
        sizes.append(tuple(fields))
    if total + 128 > 256 * 1024:
        raise meta.fail()
    if full.video_sizes is not None:
        vector(full.video_sizes, 32)
    if video or full.video_sizes is not None or not ordinary:
        return "unavailable", None
    return "present", (tl.ChatPhoto, pid, dc, video, thumb, tl.Photo, pid, full.access_hash,
        reference, full.date, stickers, tuple(sizes), None, dc)


@dataclass(frozen=True, repr=False)
class Observation:
    base: groups.Base
    state: str
    facts: tuple | None
    usernames: tuple | None

    @property
    def counterpart(self):
        return self.base.fingerprint, self.usernames

    @property
    def fingerprint(self):
        return self.counterpart, self.state, self.facts


def capture(guard, result, snapshot):
    """Share chats.get's exact full read; never re-fetch just for projection."""
    owner, access_hash = guard.work["self_key"]
    pairs.hash_value(access_hash)
    self_facts = ban.identity(guard.state["self"], owner, access_hash)
    if guard.state["self"].bot is not False:
        raise rpc.AuthRequired()
    previous = guard.state.setdefault("photo_self_facts", self_facts)
    if previous != self_facts:
        raise meta.fail()
    facts, eligible = groups.group(snapshot)  # ADR0066 scope allows pending requests/join_request.
    raw = next(row for row in result.chats if peer_id(row) == peer_id(snapshot.peer))
    rights = None if raw.admin_rights is None else admin.rights(raw.admin_rights)
    base = groups.Base(snapshot, facts, rights, self_facts, (), eligible)
    groups.auxiliary(result, base)
    state, observed = photo(raw.photo, result.full_chat.chat_photo)
    # The proof retains photo data ONLY as immutable scalar/byte tuples. The
    # reused metadata counterpart has no need to retain mutable photo objects.
    detached_raw, detached_full = copy.copy(snapshot.raw_entity), copy.copy(snapshot.raw_full)
    detached_raw.photo, detached_full.chat_photo = None, None
    base = replace(base, metadata=replace(snapshot, raw_entity=detached_raw, raw_full=detached_full))
    usernames = None if raw.usernames is None else tuple((row.username, row.active, row.editable) for row in raw.usernames)
    return Observation(base, state, observed, usernames)


def self_role(row, base):
    owner = base.self_facts[0]
    admin.participant_shape(row, owner)
    values, mask, allowed = None, None, False
    if type(row) in (tl.ChannelParticipantCreator, tl.ChannelParticipantAdmin):
        values, mask = admin.rights(row.admin_rights)
        if type(row) is tl.ChannelParticipantCreator:
            facts = (type(row), owner, values, mask, row.rank)
            allowed = base.metadata.raw_entity.creator is True and (base.group_rights is None or base.group_rights == (values, mask))
        else:
            ban.date(row.date)
            meta.number(row.promoted_by, minimum=1, bits=64)
            facts = (type(row), owner, row.date, row.inviter_id, row.promoted_by, row.can_edit, row.is_self, values, mask, row.rank)
            allowed = (base.metadata.raw_entity.creator is False and row.is_self is True
                and base.group_rights == (values, mask) and dict(zip(admin.wire.ADMIN_FIELDS, values))["change_info"] is True)
    else:
        _, facts, _, _ = admin.participant(row, owner)
    return facts, bool(allowed and mask is not None and (base.group_rights is None or base.group_rights[1] is not None))


async def finish(guard, observed):
    base = observed.base
    owner, access_hash = guard.work["self_key"]
    row = await groups.targeted(guard, base, tl.InputPeerUser(owner, access_hash))
    role, allowed = self_role(row, base)
    guard.check()
    return replace(observed, base=replace(base, self_role=role, eligible=base.eligible and allowed))


async def fresh(guard, p):
    await guard.identity()
    marked, cls = utils.resolve_id(identifier(p.chat_id, "chat_id", peer=True))
    if cls is not tl.PeerChannel:
        raise rpc.NotSupported(capability="group.photo")
    peer = await guard.get_input_entity(tl.PeerChannel(marked))
    if type(peer) is not tl.InputPeerChannel or type(peer.channel_id) is not int or peer.channel_id != marked or peer_id(peer) != p.chat_id:
        raise meta.fail()
    pairs.hash_value(peer.access_hash)
    captured = []
    def receive(result, snapshot):
        captured.append(capture(guard, result, snapshot))
    await meta.observe(guard, peer, p.chat_id, strict_auxiliary=True, validate_auxiliary=receive)
    return await finish(guard, captured[0])


def ack(reply, original, *, upload=False):
    if type(reply) not in (tl.Updates, tl.UpdatesCombined):
        raise meta.fail()
    shape(reply, type(reply), {"updates", "users", "chats", "date", "seq"} | ({"seq_start"} if type(reply) is tl.UpdatesCombined else set()))
    if any(type(getattr(reply, key)) is not list for key in ("updates", "users", "chats")):
        raise meta.fail()
    updates = meta.vector(reply.updates, 512)
    ban.date(reply.date); meta.number(reply.seq)
    if type(reply) is tl.UpdatesCombined and meta.number(reply.seq_start) > reply.seq:
        raise meta.fail()
    # Validate actual pinned constructors, distinct identities and optional
    # complete target rows against original counterparts, excluding only photo.
    groups.auxiliary(reply, original.base)
    evidence = []
    for row in reply.chats:
        if upload:
            from .group_photo_upload import compact_photo
            facts = compact_photo(row.photo)
            evidence.append((facts[1], facts[2], facts, None))
        else:
            shape(row.photo, tl.ChatPhotoEmpty, ())
        usernames = None if row.usernames is None else tuple((item.username, item.active, item.editable) for item in row.usernames)
        if usernames != original.usernames:
            raise meta.fail()
    meta.envelope(reply)
    target, owner = original.base.metadata.peer.channel_id, original.base.self_facts[0]
    seen, witness = set(), False
    for update in updates:
        meta.family(update, tl.UpdateChannel)
        if type(update) is tl.UpdateChannel:
            cid = meta.number(update.channel_id, minimum=1, bits=64)
            key = (tl.UpdateChannel, cid)
            if key in seen:
                raise meta.fail()
            seen.add(key)
        elif type(update) in (tl.UpdateNewMessage, tl.UpdateNewChannelMessage, tl.UpdateEditMessage, tl.UpdateEditChannelMessage):
            message = update.message
            meta.family(message, tl.Message)
            if type(message) not in (tl.Message, tl.MessageService, tl.MessageEmpty):
                raise meta.fail()
            mid = meta.number(message.id, minimum=1)
            meta.number(update.pts); meta.number(update.pts_count)
            if type(message) is not tl.MessageEmpty:
                ban.date(message.date)
            peer = getattr(message, "peer_id", None)
            if peer is not None:
                if type(peer) not in (tl.PeerUser, tl.PeerChat, tl.PeerChannel):
                    raise meta.fail()
                pid = meta.number(peer.user_id if type(peer) is tl.PeerUser else peer.chat_id if type(peer) is tl.PeerChat else peer.channel_id, minimum=1, bits=64)
                key = (type(peer), pid, mid)
                if key in seen:
                    raise meta.fail()
                seen.add(key)
            action = getattr(message, "action", None)
            if type(message) is tl.MessageService:
                if upload:
                    # The pinned registered MessageService inherits Telethon's
                    # custom Message initializer, including ordinary-message and
                    # local getter/cache fields. This neutral object supplies
                    # ONLY the exact wrapper field names, never ACK evidence.
                    shape(message, tl.MessageService,
                        vars(tl.MessageService(id=0, peer_id=None, date=None, action=None)))
                meta.family(action, tl.MessageActionChatDeletePhoto)
                for key in ("out", "mentioned", "media_unread", "reactions_are_possible", "silent", "post", "legacy"):
                    pairs.strict_flag(getattr(message, key))
                if message.ttl_period is not None:
                    meta.number(message.ttl_period)
                for native_peer in (message.from_id, message.saved_peer_id):
                    if native_peer is not None:
                        if type(native_peer) not in (tl.PeerUser, tl.PeerChat, tl.PeerChannel):
                            raise meta.fail()
                        meta.number(native_peer.user_id if type(native_peer) is tl.PeerUser else native_peer.chat_id
                            if type(native_peer) is tl.PeerChat else native_peer.channel_id, minimum=1, bits=64)
                if message.reply_to is not None:
                    meta.family(message.reply_to, tl.MessageReplyHeader)
                if message.reactions is not None:
                    meta.family(message.reactions, tl.MessageReactions)
            if type(action) in (tl.MessageActionChatDeletePhoto, tl.MessageActionChatEditPhoto):
                if (type(update) is not tl.UpdateNewChannelMessage or type(peer) is not tl.PeerChannel or peer.channel_id != target
                        or type(action) is not (tl.MessageActionChatEditPhoto if upload else tl.MessageActionChatDeletePhoto) or witness
                        or type(message.from_id) is not tl.PeerUser or type(message.from_id.user_id) is not int
                        or message.from_id.user_id != owner):
                    raise meta.fail()
                if upload:
                    from .group_photo_upload import full_photo
                    shape(action, tl.MessageActionChatEditPhoto, ("photo",))
                    facts = full_photo(action.photo)
                    evidence.append((facts[1], facts[-1], None, facts))
                else:
                    shape(action, tl.MessageActionChatDeletePhoto, ())
                witness = True
        elif (type(update) in (tl.UpdatePeerHistoryTTL, tl.UpdatePeerSettings, tl.UpdateChatDefaultBannedRights)
                and peer_id(update.peer) == peer_id(original.base.metadata.peer)):
            raise meta.fail()
        elif (type(update) is tl.UpdateNotifySettings and type(update.peer) is tl.NotifyPeer
                and peer_id(update.peer.peer) == peer_id(original.base.metadata.peer)):
            raise meta.fail()
        elif type(update) is tl.UpdateChannelParticipant:
            for key in ("channel_id", "user_id", "actor_id"):
                meta.number(getattr(update, key), minimum=1, bits=64)
            ban.date(update.date); meta.number(update.qts)
            if update.channel_id == target and update.user_id == owner:
                raise meta.fail()  # Optional self-role transition contradicts preservation.
    if upload:
        if (not evidence or len({(row[0], row[1]) for row in evidence}) != 1
                or original.state == "present" and evidence[0][0] == original.facts[1]):
            raise meta.fail()
        return tuple(evidence)
    # Empty rich vectors are a valid ACK; a target event is neither mandatory
    # nor a causal receipt. ALWAYS obtain the next genuinely new full read.


DENIALS = tuple(getattr(tg, name) for name in ("ChatAdminRequiredError", "ChatWriteForbiddenError", "ChannelPrivateError",
    "ChannelInvalidError", "ChatIdInvalidError", "PeerIdInvalidError", "ChatNotModifiedError") if hasattr(tg, name))


async def execute(guard, p):
    saved = guard.state.get(FAMILY)
    if saved is None or saved.get("upload") is True or saved["expires"] <= monotonic():
        raise rpc.Unavailable("Check the current group photo before removal.")
    original = saved["snapshot"]
    if (original.state != "present" or not original.base.eligible or peer_id(original.base.metadata.peer) != p.chat_id
            or saved["me"] != guard.work["me"] or saved["self_key"] != guard.work["self_key"]):
        raise rpc.Unavailable("The original photo removal observation is unavailable.")
    guard.state["photo_self_facts"] = original.base.self_facts
    current = await fresh(guard, p)
    if current.fingerprint != original.fingerprint:
        raise rpc.Unavailable("The original group photo or its counterparts changed. Check again.")
    request = functions.channels.EditPhotoRequest(channel=utils.get_input_channel(original.base.metadata.peer), photo=tl.InputChatPhotoEmpty())
    await guard.identity()
    guard.check()
    guard.state["dispatched"] = True
    try:
        reply = await guard(request)
    except tg.RPCError as exc:
        if exc.request is request and type(exc) in DENIALS:
            guard.state["rejected"] = True
            raise rpc.Forbidden("Telegram refused this group photo removal.") from None
        raise
    ack(reply, original)
    guard.state["acknowledged"] = True
    after = await fresh(guard, p)
    if after.state != "absent" or after.counterpart != original.counterpart:
        raise meta.fail()
    guard.check()
    return {}
