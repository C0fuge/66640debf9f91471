"""One original full-supergroup interval and one nonreplayable mutation."""
from dataclasses import dataclass
from datetime import datetime
from time import monotonic

from contact_hub_sdk import errors as rpc, types as dto
from telethon import functions, types as tl, utils

from . import group_metadata as metadata
from .mapping import peer_id, resolve_chat

METHOD = "group.set_slow_mode"
# Pinned Telegram Desktop edit_peer_permissions_box.cpp presets (ADR0059).
CHOICES = (0, 5, 10, 30, 60, 300, 900, 3600)


def choices(capability):
    if type(capability) is not dict or set(capability) != {"choices"}:
        return ()
    value = capability["choices"]
    if type(value) is not list or any(type(item) is not int for item in value) or tuple(value) != CHOICES:
        return ()
    return tuple(value)


def validate(p):
    if type(p.seconds) is not int or not 0 <= p.seconds < 2**31 or p.seconds not in CHOICES:
        raise rpc.InvalidParams(field="seconds")


@dataclass(frozen=True)
class Snapshot:
    metadata: metadata.Snapshot
    seconds: int
    can_set: bool

    @property
    def fingerprint(self):
        classification = tuple(metadata.flag(getattr(self.metadata.raw_entity, field))
                               for field in ("megagroup", "broadcast", "forum", "slowmode_enabled"))
        return self.metadata.fingerprint, self.seconds, classification


def observe(snapshot):
    # The complete FullChannel and exact matching Channel were validated by the
    # shared full read. Neither a dialog flag nor a countdown supplies interval.
    raw, full = snapshot.raw_entity, snapshot.raw_full
    if (snapshot.kind != "supergroup" or type(snapshot.peer) is not tl.InputPeerChannel
            or type(raw) is not tl.Channel or type(full) is not tl.ChannelFull):
        raise rpc.NotSupported("Only ordinary whole supergroups support slow mode.", capability="group.slow_mode")
    metadata.flag(raw.slowmode_enabled)
    value = full.slowmode_seconds
    seconds = 0 if value is None else metadata.number(value)
    rights = raw.admin_rights
    allowed = metadata.flag(raw.creator) or rights is not None and metadata.flag(rights.ban_users)
    return Snapshot(snapshot, seconds, allowed)


def rich_ack(value, original):
    # This route has no title service action: use only full target Channel or
    # UpdateChannel evidence, then require an independent interval readback.
    if type(value) not in (tl.Updates, tl.UpdatesCombined):
        raise metadata.fail()
    updates, chats, users = metadata.vector(value.updates, 512), metadata.vector(value.chats, 256), metadata.vector(value.users, 256)
    if not isinstance(value.date, datetime) or value.date.tzinfo is None or value.date.utcoffset() is None:
        raise metadata.fail()
    metadata.number(value.seq)
    if type(value) is tl.UpdatesCombined and metadata.number(value.seq_start) > value.seq:
        raise metadata.fail()
    for row in chats:
        metadata.family(row, tl.Chat)
    for row in users:
        metadata.family(row, tl.User)
    for row in updates:
        metadata.family(row, tl.UpdateChannel)
    metadata.envelope(value)
    target = original.metadata
    matches = [row for row in chats if peer_id(row) == peer_id(target.peer)]
    if len(matches) > 1:
        raise metadata.fail()
    found = False
    if matches:
        kind, _, _ = metadata.entity(matches[0], target.peer)
        metadata.flag(matches[0].slowmode_enabled)
        if kind != "supergroup" or metadata.text(matches[0].title) != target.title:
            raise metadata.fail()
        found = True
    seen = False
    for update in updates:
        if type(update) is tl.UpdateChannel:
            raw_id = metadata.number(update.channel_id, minimum=1, bits=64)
            if raw_id == target.peer.channel_id:
                if seen:
                    raise metadata.fail()
                seen, found = True, True
    if not found:
        raise metadata.fail()


async def execute(guard, p):
    view = guard.state["slow_view"]
    if (view is None or view["expires"] <= monotonic() or view["me"] != guard.work["me"]
            or view["self_key"] != guard.work["self_key"]):
        raise rpc.Unavailable("Read fresh supergroup slow mode before another action.")
    original = view["snapshot"]
    if peer_id(original.metadata.peer) != p.chat_id or not original.can_set:
        raise rpc.Forbidden("Fresh creator or ban-users administrator rights are required.")
    if p.seconds not in choices(guard.plugin.capabilities.get("group.slow_mode")):
        raise rpc.NotSupported(capability="group.slow_mode")
    peer = await resolve_chat(guard, p.chat_id)
    current = observe(await metadata.observe(guard, peer, p.chat_id))
    if current.fingerprint != original.fingerprint or not current.can_set:
        raise rpc.Unavailable("The original supergroup interval or permissions changed. Read them again.")
    if p.seconds == original.seconds:
        raise rpc.InvalidParams("Change the slow-mode interval before saving.")
    reply = await guard.mutate(functions.channels.ToggleSlowModeRequest(
        channel=utils.get_input_channel(original.metadata.peer), seconds=p.seconds))
    rich_ack(reply, original)
    guard.state["acknowledged"] = True
    await guard.identity()
    after = observe(await metadata.observe(guard, peer, p.chat_id))
    if (after.metadata.kind != original.metadata.kind or after.metadata.identity[:2] != original.metadata.identity[:2]
            or after.metadata.title != original.metadata.title or after.metadata.about != original.metadata.about
            or after.seconds != p.seconds):
        raise metadata.fail()
    guard.check()
    return dto.Empty()
