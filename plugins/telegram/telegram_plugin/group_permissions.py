"""Original whole-group defaults: negotiated inverse patches, one exact attempt."""
import copy
from dataclasses import dataclass
from datetime import UTC, datetime
from time import monotonic

from contact_hub_sdk import current_request, errors as rpc, types as dto
from telethon import functions, types as tl

from . import group_metadata as metadata, group_invite_link as invite, permissions_wire as wire
from .mapping import peer_id, resolve_chat

METHOD = "group.set_permissions"
KEYS = ("invite_users", "pin_messages", "change_info")
KEYS14 = (*KEYS, "send_plain", "send_photos", "send_videos", "send_roundvideos",
          "send_audios", "send_voices", "send_docs", "send_sticker_group",
          "embed_links", "send_polls", "send_reactions")
STICKERS = ("send_stickers", "send_gifs", "send_games", "send_inline")
MAPPING = {key: STICKERS if key == "send_sticker_group" else (key,) for key in KEYS14}
EPOCH = datetime(1970, 1, 1, tzinfo=UTC)


def keys(capability):
    if (type(capability) is not dict or set(capability) != {"keys"}
            or type(capability["keys"]) is not list or len(capability["keys"]) not in (3, 14)
            or any(type(key) is not str for key in capability["keys"])
            or set(capability["keys"]) != set(KEYS if len(capability["keys"]) == 3 else KEYS14)):
        return ()
    return tuple(capability["keys"])


def validate(p):
    # The frozen SDK decoder discards extra object properties and null map
    # values. Validate the original inbound object before that lossy view can
    # authorize even one supported constituent of a malformed patch.
    context = current_request()
    if context is not None:
        raw = context.raw_params
        if (type(raw) is not dict or set(raw) != {"account_id", "chat_id", "permissions"}
                or type(raw["permissions"]) is not dict
                or not 1 <= len(raw["permissions"]) <= 14
                or any(type(key) is not str or key not in KEYS14 or type(allowed) is not bool
                       for key, allowed in raw["permissions"].items())):
            raise rpc.InvalidParams(field="permissions")
    if type(p) is not dto.GroupSetPermissionsParams and (not hasattr(p, "__dict__")
            or set(vars(p)) != {"account_id", "chat_id", "permissions"}):
        raise rpc.InvalidParams("Only a whole-group permission patch is supported.")
    value = p.permissions
    if (type(value) is not dict or not 1 <= len(value) <= 14
            or any(type(key) is not str or key not in KEYS14 or type(allowed) is not bool for key, allowed in value.items())):
        raise rpc.InvalidParams(field="permissions")


def rights(value):
    if type(value) is not tl.ChatBannedRights or type(value.until_date) is not datetime or value.until_date != EPOCH:
        raise metadata.fail()
    if any(type(getattr(value, field)) is not bool for field in wire.FIELDS):
        raise metadata.fail()
    return tuple(getattr(value, field) for field in wire.FIELDS)


def modern(value):
    # Called only after strict decoding of every pinned boolean. Unsupported
    # forms retain K3 editing; never normalize them to create sending authority.
    return (not value.send_messages and not value.send_media
            and len({getattr(value, field) for field in STICKERS}) == 1
            and (not value.send_plain or value.embed_links))


def classification(snapshot):
    raw, full = snapshot.raw_entity, snapshot.raw_full
    if snapshot.kind not in ("basicGroup", "supergroup"):
        raise metadata.fail()
    if snapshot.kind == "basicGroup":
        return (), True
    if raw.linked_monoforum_id is not None or raw.linked_community_id is not None:
        raise metadata.fail()
    state = tuple(metadata.flag(getattr(raw, field)) for field in
                  ("megagroup", "broadcast", "forum", "has_link", "gigagroup", "monoforum"))
    if raw.username is not None:
        metadata.text(raw.username)
        if not raw.username:
            raise metadata.fail()
    usernames = raw.usernames
    names = []
    if usernames is not None:
        for name in metadata.vector(usernames, 256):
            if type(name) is not tl.Username:
                raise metadata.fail()
            names.append((metadata.text(name.username), metadata.flag(name.active), metadata.flag(name.editable)))
            if not names[-1][0]:
                raise metadata.fail()
    linked = full.linked_chat_id
    if linked is not None:
        metadata.number(linked, minimum=1, bits=64)
    private = (type(raw.has_link) is bool and not raw.has_link and linked is None
               and raw.username is None and not any(active for _, active, _ in names))
    return (state, raw.username, tuple(names), linked), private


@dataclass(frozen=True)
class Snapshot:
    metadata: metadata.Snapshot
    values: tuple
    wire: tuple | None
    settings: tuple
    classification: tuple
    profile: tuple
    projected_keys: tuple
    writable_keys: tuple

    @property
    def can_set(self):
        return bool(self.writable_keys)

    @property
    def counterpart(self):
        # metadata's final identity element is the entire default-rights value.
        # Only it may change; self restrictions and every unedited setting stay.
        return (self.metadata.identity[:-1], self.metadata.title, self.metadata.about,
                self.settings, self.classification)

    @property
    def fingerprint(self):
        return (self.counterpart, self.values, self.wire, self.profile,
                tuple(self.permissions.items()), self.writable_keys)

    @property
    def permissions(self):
        raw = self.metadata.raw_entity.default_banned_rights
        return {key: not getattr(raw, MAPPING[key][0]) for key in self.projected_keys}

    @property
    def namespace(self):
        value = {"kind": self.metadata.kind, "can_set": self.can_set}
        if len(self.profile) == 14:
            value["writable_keys"] = list(self.writable_keys)
        return value


def observe(snapshot, profile):
    if not profile:
        raise metadata.fail()
    values = rights(snapshot.raw_entity.default_banned_rights)
    state, private = classification(snapshot)
    # Full settings and mutable counters are validated by the existing narrow
    # settings decoder; counters intentionally do not become drift predicates.
    settings = invite.settings(snapshot)
    raw = snapshot.raw_entity
    admin = raw.admin_rights
    authority = metadata.flag(raw.creator) or admin is not None and all(
        metadata.flag(getattr(admin, key)) for key in ("ban_users", *KEYS))
    evidence = snapshot.default_rights_wire
    writable = (authority and private and evidence is not None and evidence[1] == 0
                and raw.default_banned_rights.view_messages is False)
    projected = KEYS14 if len(profile) == 14 and modern(raw.default_banned_rights) else KEYS
    eligible = tuple(key for key in profile if key in projected) if writable else ()
    return Snapshot(snapshot, values, evidence, settings, state, profile, projected, eligible)


def rich_ack(value, original, expected):
    if type(value) not in (tl.Updates, tl.UpdatesCombined):
        raise metadata.fail()
    updates, chats, users = (metadata.vector(getattr(value, field), bound)
                              for field, bound in (("updates", 512), ("chats", 256), ("users", 256)))
    invite.date(value.date)
    metadata.number(value.seq)
    if type(value) is tl.UpdatesCombined and metadata.number(value.seq_start) > value.seq:
        raise metadata.fail()
    for row in chats:
        metadata.family(row, tl.Chat)
    for row in users:
        metadata.family(row, tl.User)
    for row in updates:
        metadata.family(row, tl.UpdateChatDefaultBannedRights)
    metadata.envelope(value)
    target = original.metadata
    matches = [row for row in chats if peer_id(row) == peer_id(target.peer)]
    if len(matches) > 1:
        raise metadata.fail()
    if matches:
        row = matches[0]
        kind, _, _ = metadata.entity(row, target.peer)
        if (kind != target.kind or metadata.text(row.title) != target.title
                or rights(row.default_banned_rights) != rights(expected)
                or wire.evidence(row.default_banned_rights) != _expected_wire(expected)):
            raise metadata.fail()
    found = False
    expected_cls = tl.PeerChat if type(target.peer) is tl.InputPeerChat else tl.PeerChannel
    for update in updates:
        if type(update) is not tl.UpdateChatDefaultBannedRights:
            continue
        # Foreign default-rights events cannot be confused with confirmation.
        if type(update.peer) is not expected_cls or peer_id(update.peer) != peer_id(target.peer) or found:
            raise metadata.fail()
        metadata.number(update.peer.chat_id if expected_cls is tl.PeerChat else update.peer.channel_id, minimum=1, bits=64)
        metadata.number(update.version)
        if (rights(update.default_banned_rights) != rights(expected)
                or wire.evidence(update.default_banned_rights) != _expected_wire(expected)):
            raise metadata.fail()
        found = True
    if not found:
        raise metadata.fail()


def _expected_wire(expected):
    return sum(1 << bit for field, bit in wire.FIELDS.items() if getattr(expected, field)), 0


async def execute(guard, p):
    view = guard.state["permissions_view"]
    if (view is None or view["expires"] <= monotonic() or view["me"] != guard.work["me"]
            or view["self_key"] != guard.work["self_key"]):
        raise rpc.Unavailable("Read fresh group permissions before another action.")
    original = view["snapshot"]
    if peer_id(original.metadata.peer) != p.chat_id or not original.can_set:
        raise rpc.Forbidden("Fresh whole-group creator or complete administrator rights are required.")
    profile = keys(guard.plugin.capabilities.get("group.permissions"))
    if not profile:
        raise rpc.NotSupported(capability="group.permissions")
    if profile != original.profile or any(key not in original.writable_keys for key in p.permissions):
        raise rpc.InvalidParams(field="permissions")
    peer = await resolve_chat(guard, p.chat_id)
    current = observe(await metadata.observe(guard, peer, p.chat_id), profile)
    if current.fingerprint != original.fingerprint or not current.can_set:
        raise rpc.Unavailable("The original group permissions or settings changed. Read them again.")
    expected = copy.deepcopy(original.metadata.raw_entity.default_banned_rights)
    for key, allowed in p.permissions.items():
        for field in MAPPING[key]:
            setattr(expected, field, not allowed)
    if len(original.projected_keys) == 14 and not modern(expected):
        raise rpc.InvalidParams("Allowed link previews require allowed text; submit both choices explicitly.", field="permissions")
    # Equality still requires one native attempt and an independent Full read.
    reply = await guard.mutate(functions.messages.EditChatDefaultBannedRightsRequest(
        peer=original.metadata.peer, banned_rights=expected))
    rich_ack(reply, original, expected)
    guard.state["acknowledged"] = True
    await guard.identity()
    after = observe(await metadata.observe(guard, peer, p.chat_id), profile)
    if (not after.can_set or after.counterpart != original.counterpart
            or after.values != rights(expected) or after.wire != _expected_wire(expected)):
        raise metadata.fail()
    guard.check()
    return dto.Empty()
