"""One original self-owned permanent invite; pure reuse or one typed rotation."""
import re
from dataclasses import dataclass
from datetime import datetime
from time import monotonic

from contact_hub_sdk import errors as rpc, types as dto
from telethon import functions, types as tl

from . import group_metadata as metadata
from .mapping import peer_id, resolve_chat

METHOD = "group.invite_link"
_LINK = re.compile(r"https://t\.me/(?:\+|joinchat/)[A-Za-z0-9_-]+", re.ASCII)


def fail():
    # Never format a native object, URL, exception argument or request here.
    return rpc.Internal("Telegram returned an unsupported group invite observation.")


def link(value):
    if type(value) is not str or len(value) > 2048 or not _LINK.fullmatch(value):
        raise fail()
    return value  # The accepted subset is ASCII; preserve the exact bytes.


def validate(p):
    value = getattr(p, "revoke", None)
    if value is not None and type(value) is not bool:
        raise rpc.InvalidParams(field="revoke")


def date(value):
    if (type(value) is not datetime or value.tzinfo is None or value.utcoffset() is None
            or value.microsecond or not 0 <= value.timestamp() < 2**31):
        raise fail()
    return value


@dataclass(frozen=True, repr=False)
class Invite:
    link: str
    admin: int
    date: datetime
    permanent: bool
    revoked: bool
    request_needed: bool
    title: str | None

    @property
    def fingerprint(self):
        # Usage/request counters are validated but never drift predicates.
        return self.link, self.admin, self.date, self.permanent, self.revoked, self.request_needed, self.title


def invite(raw, owner, *, revoked=False):
    if raw is None or type(raw) is tl.ChatInvitePublicJoinRequests:
        return None
    if type(raw) is not tl.ChatInviteExported:
        raise fail()
    url = link(raw.link)
    admin = metadata.number(raw.admin_id, minimum=1, bits=64)
    created = date(raw.date)
    permanent, is_revoked, request = (metadata.flag(getattr(raw, field))
                                      for field in ("permanent", "revoked", "request_needed"))
    for field in ("start_date", "expire_date"):
        if getattr(raw, field) is not None:
            date(getattr(raw, field))
    for field in ("usage_limit", "usage", "requested", "subscription_expired"):
        value = getattr(raw, field)
        if value is not None:
            metadata.number(value, minimum=1 if field == "usage_limit" else 0)
    title = raw.title
    if title is not None:
        metadata.text(title)
    if (not permanent or is_revoked != revoked or admin != owner or request or title not in (None, "")
            or any(getattr(raw, field) is not None for field in
                   ("start_date", "expire_date", "usage_limit", "subscription_pricing"))):
        return None
    return Invite(url, admin, created, permanent, is_revoked, request, title)


def counters(snapshot):
    # TL's integer serializer accepts bool and negative counters. Validate the
    # pinned complete fields before deliberately excluding mutable counters from
    # drift equality. These are observations only, never member authority.
    raw, full = snapshot.raw_entity, snapshot.raw_full
    if type(raw) is tl.Chat:
        metadata.number(raw.participants_count)
        metadata.number(raw.version)
        participants = full.participants
        if type(participants) not in (tl.ChatParticipants, tl.ChatParticipantsForbidden):
            raise fail()
        if metadata.number(participants.chat_id, minimum=1, bits=64) != raw.id:
            raise fail()
        if type(participants) is tl.ChatParticipants:
            metadata.number(participants.version)
            if type(participants.participants) is not list:
                raise fail()
    elif raw.participants_count is not None:
        metadata.number(raw.participants_count)
    optional = ("requests_pending",)
    if type(full) is tl.ChannelFull:
        for field in ("read_inbox_max_id", "read_outbox_max_id", "unread_count", "pts"):
            metadata.number(getattr(full, field))
        optional += ("participants_count", "admins_count", "kicked_count", "banned_count", "online_count",
                     "boosts_applied", "boosts_unrestrict", "stargifts_count")
    for field in optional:
        value = getattr(full, field)
        if value is not None:
            metadata.number(value)
    recent = full.recent_requesters
    if recent is not None:
        if type(recent) is not list:
            raise fail()
        for uid in recent:
            metadata.number(uid, minimum=1, bits=64)


def settings(snapshot):
    # Reuse the strict notification decoder without creating another read.
    from .chat_flags import notify_snapshot
    full, raw = snapshot.raw_full, snapshot.raw_entity
    counters(snapshot)
    ttl = full.ttl_period
    if ttl is not None:
        metadata.number(ttl)
    notify_snapshot(full.notify_settings)
    interval = None
    classification = ()
    if type(full) is tl.ChannelFull:
        interval = 0 if full.slowmode_seconds is None else metadata.number(full.slowmode_seconds)
        classification = tuple(metadata.flag(getattr(raw, field)) for field in
                               ("megagroup", "broadcast", "forum", "slowmode_enabled"))
    return (0 if ttl is None else ttl, bytes(full.notify_settings), interval, classification)


@dataclass(frozen=True, repr=False)
class Snapshot:
    metadata: metadata.Snapshot
    invite: Invite | None
    can_use: bool
    settings: tuple

    @property
    def fingerprint(self):
        return self.metadata.fingerprint, self.settings, None if self.invite is None else self.invite.fingerprint


def observe(snapshot, raw, complete, owner):
    if not complete:
        raise fail()
    original = invite(raw, owner)
    rights = snapshot.raw_entity.admin_rights
    authority = metadata.flag(snapshot.raw_entity.creator) or rights is not None and metadata.flag(rights.invite_users)
    return Snapshot(snapshot, original, original is not None and authority, settings(snapshot))


async def fresh(guard, peer, chat_id):
    snapshot, raw, complete = await metadata.observe(guard, peer, chat_id, include_invite=True)
    return observe(snapshot, raw, complete, guard.work["me"])


def replaced(value, original, self_key):
    if type(value) is not tl.messages.ExportedChatInviteReplaced:
        raise fail()
    users = metadata.vector(value.users, 256)
    seen = set()
    for row in users:
        metadata.family(row, tl.User)
        uid = metadata.number(row.id, minimum=1, bits=64)
        if uid in seen:
            raise fail()
        seen.add(uid)
        if type(row) is tl.User:
            is_self = metadata.flag(row.is_self)
            metadata.flag(row.min)
            metadata.flag(row.deleted)
            if row.access_hash is not None:
                metadata.number(row.access_hash, minimum=-(2**63), bits=64)
            if is_self and uid != self_key[0]:
                raise fail()
        if uid == self_key[0]:
            if (type(row) is not tl.User or row.is_self is not True or metadata.flag(row.min)
                    or metadata.flag(row.deleted) or type(row.access_hash) is not int or row.access_hash != self_key[1]):
                raise fail()
    old = invite(value.invite, original.admin, revoked=True)
    new = invite(value.new_invite, original.admin)
    if (old is None or new is None or old.fingerprint[:4] + old.fingerprint[5:] !=
            original.fingerprint[:4] + original.fingerprint[5:] or new.link == original.link):
        raise fail()
    metadata.envelope(value)
    return new


async def execute(guard, p):
    view = guard.state["invite_view"]
    if (view is None or view["expires"] <= monotonic() or view["me"] != guard.work["me"]
            or view["self_key"] != guard.work["self_key"]):
        raise rpc.Unavailable("Read a fresh group invite before another action.")
    original = view["snapshot"]
    if peer_id(original.metadata.peer) != p.chat_id or not original.can_use or original.invite is None:
        raise rpc.Forbidden("Fresh creator or invite-users administrator rights are required.")
    peer = await resolve_chat(guard, p.chat_id)
    current = await fresh(guard, peer, p.chat_id)
    if current.fingerprint != original.fingerprint or not current.can_use:
        raise rpc.Unavailable("The original group invite or permissions changed. Read them again.")
    if getattr(p, "revoke", None) is not True:
        await guard.identity()
        guard.check()
        return dto.GroupInviteLinkResult(link=original.invite.link)
    reply = await guard.mutate(functions.messages.EditExportedChatInviteRequest(
        peer=original.metadata.peer, link=original.invite.link, revoked=True))
    replacement = replaced(reply, original.invite, view["self_key"])
    guard.state["acknowledged"] = True
    await guard.identity()
    after = await fresh(guard, peer, p.chat_id)
    if (not after.can_use or after.metadata.fingerprint != original.metadata.fingerprint
            or after.settings != original.settings or after.invite.fingerprint != replacement.fingerprint):
        raise fail()
    guard.check()
    return dto.GroupInviteLinkResult(link=replacement.link)
