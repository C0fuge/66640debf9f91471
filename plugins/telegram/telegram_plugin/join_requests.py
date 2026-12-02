"""Bounded original request observations and one selected request answer.

The settings Guard owns the existing actual slot, account lane and sync_lock.
Opaque pages and pair proofs occupy the SAME eighth family; no raw invite or
native observation is published, ingested or written to application storage.
"""
import asyncio
from dataclasses import dataclass, replace
from time import monotonic
import re
import secrets

from contact_hub_sdk import current_request, errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from telethon import errors as tg, functions, types as tl, utils

from . import group_metadata as meta, group_member_invite as pairs, group_member_ban as ban
from . import group_member_admin as admin, group_invite_link as links, group_permissions as permissions
from .mapping import identifier, peer_id

LIST = "join_requests.list"
PREVIEW = "join_requests.preview_answer"
METHOD = "join_requests.answer"
OPERATIONS = (LIST, PREVIEW, METHOD)
CAPS = ("join_requests", "join_requests.preview")
FAMILY = "join_requests_view"
IMPORTER_FIELDS = {"requested", "via_chatlist", "user_id", "date", "about", "approved_by"}
INVITE_FIELDS = {"revoked", "permanent", "request_needed", "link", "admin_id", "date", "start_date",
    "expire_date", "usage_limit", "usage", "requested", "title", "subscription_pricing", "subscription_expired"}


def methods(plugin):
    return tuple((name, METHODS.get(name), plugin._handlers.get(name),
                  getattr(getattr(plugin, plugin._handlers.get(name, ""), None), "__func__", None))
                 for name in OPERATIONS)


def version_supported(plugin):
    match = re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", plugin.api_version, re.ASCII) if type(plugin.api_version) is str else None
    own = tuple(map(int, match.groups())) if match else None
    core = plugin.core_api_version
    return (type(core) is tuple and len(core) == 3 and all(type(value) is int and value >= 0 for value in core)
            and pairs.version_supported(plugin) and core[1] >= 7
            and own is not None and own[0] == 1 and own[1] >= 7
            and all(info is not None and info.name == name and info.direction == "core_to_plugin"
                    and info.capability == (CAPS[1] if name == PREVIEW else CAPS[0]) and info.timeout_seconds == 60
                    and handler is not None and implementation is not None
                    and getattr(implementation, "__ch_method__", None) == name
                    for name, info, handler, implementation in methods(plugin)))


def require(plugin):
    if not version_supported(plugin):
        raise rpc.NotSupported("Join request review requires API 1.7.", capability=CAPS[1])
    for key in CAPS:
        if plugin.capabilities.get(key) is not True:
            raise rpc.NotSupported(capability=key)


def validate(p, method):
    required = {"account_id", "chat_id", "limit"} if method == LIST else {"account_id", "chat_id", "user_id"}
    if method == METHOD:
        required.add("approve")
    allowed = required | ({"cursor"} if method == LIST else set())
    context = current_request()
    raw = context.raw_params if context is not None else None
    expected = {LIST: dto.JoinRequestsListParams, PREVIEW: dto.JoinRequestsPreviewAnswerParams,
                METHOD: dto.JoinRequestsAnswerParams}[method]
    if context is not None:
        if type(raw) is not dict or not required <= set(raw) <= allowed:
            raise rpc.InvalidParams()
    elif type(p) is not expected:
        if not hasattr(p, "__dict__") or not required <= set(vars(p)) <= allowed:
            raise rpc.InvalidParams()
        raw = vars(p)
    if type(p.account_id) is not str or not p.account_id:
        raise rpc.InvalidParams(field="account_id")
    identifier(p.chat_id, "chat_id", peer=True)
    strings = ("account_id", "chat_id") if method == LIST else ("account_id", "chat_id", "user_id")
    if raw is not None and any(type(raw[key]) is not str or raw[key] != getattr(p, key) for key in strings):
        raise rpc.InvalidParams()
    if method == LIST:
        if type(p.limit) is not int or not 1 <= p.limit <= 32:
            raise rpc.InvalidParams(field="limit")
        cursor = getattr(p, "cursor", None)
        if cursor is not None and (type(cursor) is not str or not re.fullmatch(r"[A-Za-z0-9_-]{43}", cursor, re.ASCII)):
            raise rpc.InvalidParams(field="cursor")
        if raw is not None and (type(raw["limit"]) is not int or raw["limit"] != p.limit
                or raw.get("cursor") != cursor or raw.get("cursor") is not None and type(raw["cursor"]) is not str):
            raise rpc.InvalidParams()
    else:
        pairs.user_id(p.user_id)
        if method == METHOD and (type(p.approve) is not bool or raw is not None
                and (type(raw["approve"]) is not bool or raw["approve"] is not p.approve)):
            raise rpc.InvalidParams(field="approve")


def freeze(p, method):
    """Retain admission scalars; an external DTO reference cannot change intent."""
    values = {"account_id": p.account_id, "chat_id": p.chat_id}
    if method == LIST:
        return dto.JoinRequestsListParams(**values, limit=p.limit, cursor=getattr(p, "cursor", None))
    if method == PREVIEW:
        return dto.JoinRequestsPreviewAnswerParams(**values, user_id=p.user_id)
    return dto.JoinRequestsAnswerParams(**values, user_id=p.user_id, approve=p.approve)


def group(snapshot):
    raw, full = snapshot.raw_entity, snapshot.raw_full
    if snapshot.kind != "supergroup" or type(raw) is not tl.Channel or type(full) is not tl.ChannelFull:
        raise rpc.NotSupported(capability=CAPS[0])
    pairs.hash_value(snapshot.peer.access_hash)
    channel_flags = tuple(pairs.strict_flag(getattr(raw, key)) for key in admin.CHANNEL_FLAGS)
    full_flags = tuple(pairs.strict_flag(getattr(full, key)) for key in admin.FULL_FLAGS)
    for key in ("linked_monoforum_id", "linked_community_id"):
        value = getattr(raw, key)
        if value is not None:
            meta.number(value, minimum=1, bits=64)
            raise rpc.NotSupported(capability=CAPS[0])
    classification, private = permissions.classification(snapshot)
    for row in meta.vector(raw.usernames, 256) if raw.usernames is not None else ():
        pairs.strict_flag(row.active); pairs.strict_flag(row.editable)
    ban.date(raw.date)
    pairs.safe_text(snapshot.title); pairs.safe_text(snapshot.about)
    defaults, known = pairs.default_rights(snapshot)
    if raw.default_banned_rights is not None:
        ban.date(raw.default_banned_rights.until_date)
    for key in ("migrated_from_chat_id", "migrated_from_max_id"):
        value = getattr(full, key)
        if value is not None:
            meta.number(value, minimum=1, bits=64 if key.endswith("chat_id") else 32)
    for value in (raw.subscription_until_date, full.slowmode_next_send_date):
        if value is not None:
            ban.date(value)
    settings = links.settings(snapshot)  # Validates counters, WITHOUT comparing them.
    allowed = bool(private and raw.megagroup is True and raw.broadcast is False and raw.left is False
        and raw.min is False and raw.gigagroup is False and raw.monoforum is False
        and raw.banned_rights is None and raw.subscription_until_date is None
        and full.migrated_from_chat_id is None and full.migrated_from_max_id is None
        and known and snapshot.title.strip())
    # Pending queues and join_request are deliberately permitted. Their changing
    # counters are observations, never a request incarnation or CAS version.
    return (snapshot.fingerprint, classification, defaults, settings, channel_flags, full_flags,
            raw.date, raw.subscription_until_date, full.ttl_period, full.slowmode_seconds,
            full.migrated_from_chat_id, full.migrated_from_max_id), allowed


@dataclass(frozen=True, repr=False)
class Base:
    metadata: meta.Snapshot
    group: tuple
    group_rights: tuple | None
    self_facts: tuple
    self_role: tuple
    eligible: bool

    @property
    def fingerprint(self):
        return self.group, self.group_rights, self.self_facts, self.self_role, self.eligible


def auxiliary(result, base, user=None):
    if type(result.users) is not list or type(getattr(result, "chats", [])) is not list:
        raise meta.fail()
    users = pairs.auxiliary(getattr(result, "chats", []), result.users)
    for row in getattr(result, "chats", []):
        if peer_id(row) != peer_id(base.metadata.peer):
            raise meta.fail()
        pairs.auxiliary_group(row, base.metadata)
        observed = None if row.admin_rights is None else admin.rights(row.admin_rights)
        if group(replace(base.metadata, raw_entity=row))[0] != base.group or observed != base.group_rights:
            raise meta.fail()
    for uid, native in users.items():
        if type(native) is tl.User:
            for key in ban.USER_FLAGS:
                pairs.strict_flag(getattr(native, key))
            for key in ("first_name", "last_name", "username"):
                pairs.safe_text(getattr(native, key), optional=True)
            if native.access_hash is not None:
                ban.identity(native, uid)
            if native.is_self is True and uid != base.self_facts[0]:
                raise meta.fail()
        elif type(native) is not tl.UserEmpty:
            raise meta.fail()
    for uid, facts in ((base.self_facts[0], base.self_facts),) + (() if user is None else ((user.facts[0], user.facts),)):
        if uid in users and ban.identity(users[uid], uid, facts[1]) != facts:
            raise meta.fail()
    return users


async def targeted(guard, base, peer, user=None, *, absent=False):
    request = functions.channels.GetParticipantRequest(utils.get_input_channel(base.metadata.peer), peer)
    try:
        result = await guard(request)
    except tg.UserNotParticipantError as exc:
        if type(exc) is tg.UserNotParticipantError and exc.request is request and absent:
            return None
        raise
    if type(result) is not tl.channels.ChannelParticipant:
        raise meta.fail()
    auxiliary(result, base, user)
    meta.envelope(result)
    return result.participant


def self_role(row, snapshot, owner, group_rights):
    admin.participant_shape(row, owner)
    values, mask, allowed = None, None, False
    if type(row) in (tl.ChannelParticipantCreator, tl.ChannelParticipantAdmin):
        values, mask = admin.rights(row.admin_rights)
        facts = ((type(row), owner, values, mask, row.rank) if type(row) is tl.ChannelParticipantCreator else
            (type(row), owner, row.date, row.inviter_id, row.promoted_by, row.can_edit, row.is_self, values, mask, row.rank))
        if type(row) is tl.ChannelParticipantCreator:
            allowed = snapshot.raw_entity.creator is True and (group_rights is None or group_rights == (values, mask))
        else:
            allowed = (snapshot.raw_entity.creator is False and row.is_self is True
                and group_rights == (values, mask) and dict(zip(admin.wire.ADMIN_FIELDS, values))["invite_users"] is True)
    else:
        _, facts, _, _ = admin.participant(row, owner)
    return facts, bool(allowed and mask is not None and (group_rights is None or group_rights[1] is not None))


async def fresh_base(guard, p):
    await guard.identity()
    owner, self_hash = guard.work["self_key"]
    pairs.hash_value(self_hash)
    self_facts = ban.identity(guard.state["self"], owner, self_hash)
    if guard.state["self"].bot is not False:
        raise rpc.AuthRequired()
    previous = guard.state.setdefault("join_self_facts", self_facts)
    if previous != self_facts:
        raise meta.fail()
    channel_id, peer_type = utils.resolve_id(identifier(p.chat_id, "chat_id", peer=True))
    if peer_type is not tl.PeerChannel:
        raise rpc.NotSupported(capability=CAPS[0])
    peer = await guard.get_input_entity(tl.PeerChannel(channel_id))
    if (type(peer) is not tl.InputPeerChannel or type(peer.channel_id) is not int
            or peer.channel_id != channel_id or peer_id(peer) != p.chat_id):
        raise meta.fail()
    pairs.hash_value(peer.access_hash)
    captured = []
    def full_auxiliary(result, snapshot):
        facts, allowed = group(snapshot)
        raw = next(row for row in result.chats if peer_id(row) == p.chat_id)
        observed = None if raw.admin_rights is None else admin.rights(raw.admin_rights)
        provisional = Base(snapshot, facts, observed, self_facts, (), allowed)
        auxiliary(result, provisional)
        captured.append(provisional)
    def scope(raw):
        if type(raw) is tl.ChannelForbidden:
            raise rpc.NotSupported(capability=CAPS[0])
    snapshot, raw_invite, complete = await meta.observe(guard, peer, p.chat_id, include_invite=True,
        strict_auxiliary=True, validate_auxiliary=full_auxiliary, validate_scope=scope)
    base = captured[0]
    own = await targeted(guard, base, tl.InputPeerUser(owner, self_hash))
    role, authority = self_role(own, snapshot, owner, base.group_rights)
    base = replace(base, self_role=role, eligible=base.eligible and authority)
    await guard.identity()
    return base, raw_invite, complete


@dataclass(frozen=True, repr=False)
class Source:
    link: str
    owner: int
    date: object
    start_date: object
    title: str | None


def source(raw, owner, *, revoked=False):
    if raw is None or type(raw) is tl.ChatInvitePublicJoinRequests:
        return None
    if type(raw) is not tl.ChatInviteExported or set(vars(raw)) != INVITE_FIELDS:
        raise meta.fail()
    url = links.link(raw.link)
    meta.number(raw.admin_id, minimum=1, bits=64); ban.date(raw.date)
    flags = tuple(pairs.strict_flag(getattr(raw, key)) for key in ("permanent", "request_needed", "revoked"))
    for key in ("start_date", "expire_date"):
        if getattr(raw, key) is not None:
            ban.date(getattr(raw, key))
    for key in ("usage_limit", "usage", "requested", "subscription_expired"):
        if getattr(raw, key) is not None:
            meta.number(getattr(raw, key), minimum=1 if key == "usage_limit" else 0)
    title = pairs.safe_text(raw.title, optional=True)
    if raw.subscription_pricing is not None:
        if type(raw.subscription_pricing) is not tl.StarsSubscriptionPricing:
            raise meta.fail()
        meta.number(raw.subscription_pricing.period, minimum=1)
        meta.number(raw.subscription_pricing.amount, bits=64)
    meta.envelope(raw)
    if (flags != (True, True, revoked) or raw.admin_id != owner
            or any(getattr(raw, key) is not None for key in ("expire_date", "usage_limit", "subscription_pricing", "subscription_expired"))):
        return None
    return Source(url, owner, raw.date, raw.start_date, title)


async def fresh_source(guard, base, raw, complete):
    if not complete:
        raise meta.fail()
    original = source(raw, base.self_facts[0])
    if original is None:
        return None
    result = await guard(functions.messages.GetExportedChatInviteRequest(peer=base.metadata.peer, link=original.link))
    if type(result) is tl.messages.ExportedChatInviteReplaced:
        # Replacement is legitimate but never silently adopted as provenance.
        auxiliary(result, base)
        old = source(result.invite, base.self_facts[0], revoked=True)
        new = source(result.new_invite, base.self_facts[0])
        meta.envelope(result)
        if old != original or new is None or new.link == original.link:
            raise meta.fail()
        return None
    if type(result) is not tl.messages.ExportedChatInvite:
        raise meta.fail()
    auxiliary(result, base)
    meta.envelope(result)
    observed = source(result.invite, base.self_facts[0])
    return original if observed == original else None


@dataclass(frozen=True, repr=False)
class Row:
    user_id: int
    date: object
    about: str | None
    requested: bool
    via_chatlist: bool
    approved_by: int | None
    facts: tuple | None
    label: str | None
    is_bot: bool | None
    is_deleted: bool | None

    @property
    def importer(self):
        return self.user_id, self.date, self.about, self.requested, self.via_chatlist, self.approved_by

    @property
    def anchor(self):
        if self.facts is None:
            raise meta.fail()
        return self.date, tl.InputUser(self.user_id, self.facts[1])


def page(result, limit, requested, base, user=None):
    if type(result) is not tl.messages.ChatInviteImporters:
        raise meta.fail()
    count = meta.number(result.count)
    if type(result.importers) is not list:
        raise meta.fail()
    rows = meta.vector(result.importers, limit)
    users = auxiliary(result, base, user)
    seen, answer, last_date = set(), [], None
    for row in rows:
        if type(row) is not tl.ChatInviteImporter or set(vars(row)) != IMPORTER_FIELDS:
            raise meta.fail()
        uid = meta.number(row.user_id, minimum=1, bits=64)
        when = ban.date(row.date)
        pending, chatlist = pairs.strict_flag(row.requested), pairs.strict_flag(row.via_chatlist)
        about = meta.text(row.about) if row.about is not None else None
        if row.approved_by is not None:
            meta.number(row.approved_by, minimum=1, bits=64)
        if uid in seen or uid not in users or pending is not requested or last_date is not None and when > last_date:
            raise meta.fail()
        seen.add(uid); last_date = when
        native, facts, label = users[uid], None, None
        if type(native) is tl.User and native.access_hash is not None:
            facts = ban.identity(native, uid)
            label = pairs.user_facts(native, uid)[1]
        elif type(native) not in (tl.User, tl.UserEmpty):
            raise meta.fail()
        answer.append(Row(uid, when, about, pending, chatlist, row.approved_by, facts, label,
            native.bot if type(native) is tl.User else None, native.deleted if type(native) is tl.User else None))
    if set(users) != seen or len(answer) > count:
        raise meta.fail()
    meta.envelope(result)
    return count, answer


async def read_page(guard, base, *, limit, requested, link=None, anchor=None, user=None):
    when, who = anchor if anchor is not None else (0, tl.InputUserEmpty())
    request = functions.messages.GetChatInviteImportersRequest(peer=base.metadata.peer,
        offset_date=when, offset_user=who, limit=limit, requested=True if requested else None, link=link)
    result = await guard(request)
    return page(result, limit, requested, base, user)


async def scan(guard, base, *, requested, link=None, user=None):
    seen, rows, expected, anchor = set(), [], None, None
    for _ in range(3):
        count, chunk = await read_page(guard, base, limit=32, requested=requested, link=link, anchor=anchor, user=user)
        if expected is not None and count != expected or count > 64:
            raise meta.fail()
        expected = count
        if not chunk:
            if len(rows) != count:
                raise meta.fail()
            return tuple(rows)
        if len(rows) + len(chunk) > 64 or any(row.user_id in seen for row in chunk):
            raise meta.fail()
        if anchor is not None and chunk[0].date > anchor[0]:
            raise meta.fail()
        seen.update(row.user_id for row in chunk); rows.extend(chunk)
        anchor = chunk[-1].anchor
    raise rpc.Unavailable("This request list exceeds the supported complete read bound.")


def selected(rows, uid):
    return next((row for row in rows if row.user_id == uid), None)


@dataclass(frozen=True, repr=False)
class Pair:
    base: Base
    user: pairs.User
    source: Source | None
    state: str
    target: tuple | None
    pending: Row | None
    linked: Row | None
    joined: Row | None
    eligible: bool

    @property
    def counterpart(self):
        return self.base.fingerprint, self.user.fingerprint, self.source

    @property
    def fingerprint(self):
        return (self.counterpart, self.state, self.target,
                None if self.pending is None else self.pending.importer,
                None if self.linked is None else self.linked.importer,
                None if self.joined is None else self.joined.importer, self.eligible)


async def fresh(guard, p):
    base, raw, complete = await fresh_base(guard, p)
    chosen = pairs.user_id(p.user_id)
    results = []
    async def read_user():
        # Resolve/full identity is independently repeated for every pre/post read.
        peer = await guard.get_input_entity(tl.PeerUser(chosen))
        if type(peer) is not tl.InputPeerUser or meta.number(peer.user_id, minimum=1, bits=64) != chosen:
            raise meta.fail()
        pairs.hash_value(peer.access_hash)
        result = await guard(functions.users.GetFullUserRequest(tl.InputUser(chosen, peer.access_hash)))
        if (type(result) is not tl.users.UserFull or type(result.full_user) is not tl.UserFull
                or meta.number(result.full_user.id, minimum=1, bits=64) != chosen):
            raise meta.fail()
        users = auxiliary(result, base)
        selected_user = users.get(chosen)
        if (type(selected_user) is tl.UserEmpty or type(selected_user) is tl.User
                and selected_user.access_hash is None and (selected_user.deleted is True or selected_user.min is True)):
            meta.envelope(result)
            raise rpc.NotSupported(capability=CAPS[0])
        facts, label = pairs.user_facts(users.get(chosen), chosen, peer.access_hash)
        privacy = tuple(pairs.strict_flag(getattr(result.full_user, key)) for key in
            ("blocked", "contact_require_premium", "phone_calls_private", "voice_messages_forbidden", "read_dates_private"))
        meta.envelope(result)
        results.append(result)
        return pairs.User(tl.InputUser(chosen, peer.access_hash), facts, privacy, label, False)
    user = await read_user()
    native = next(row for row in results[0].users if row.id == chosen)
    user = replace(user, facts=ban.identity(native, chosen, user.peer.access_hash),
        ordinary=chosen != base.self_facts[0] and not any(user.facts[-1][:4])
            and user.privacy[0] is False and bool(user.label and user.label.strip()))
    auxiliary(results[0], base, user)
    row = await targeted(guard, base, tl.InputPeerUser(chosen, user.peer.access_hash), user, absent=True)
    if row is None:
        state, target = "absent", None
    else:
        admin.participant_shape(row, chosen)
        role, target = ban.participant(row, chosen)
        state = "absent" if role == "left" else "already_member" if role == "member" else "unavailable"
    invite = await fresh_source(guard, base, raw, complete)
    aggregate = await scan(guard, base, requested=True, user=user)
    pending = selected(aggregate, chosen)
    linked = joined = None
    if invite is not None:
        linked = selected(await scan(guard, base, requested=True, link=invite.link, user=user), chosen)
        joined = selected(await scan(guard, base, requested=False, link=invite.link, user=user), chosen)
    provenance = bool(pending is not None and linked is not None and pending.importer == linked.importer
        and pending.via_chatlist is False and pending.approved_by is None
        and pending.facts == user.facts and linked.facts == user.facts and joined is None)
    eligible = bool(base.eligible and user.ordinary and state == "absent" and provenance and invite is not None)
    await guard.identity()
    return Pair(base, user, invite, state, target, pending, linked, joined, eligible)


def retained(guard, value):
    return {"snapshot": value, "me": guard.work["me"], "self_key": guard.work["self_key"],
            "expires": guard.state["deadline"]}


def consume(guard, p, method):
    """Detach only the exact original continuation/pair BEFORE sibling revocation."""
    saved = guard.work.get(FAMILY)
    cursor = getattr(p, "cursor", None) if method == LIST else None
    if method == LIST and cursor is None or method == PREVIEW:
        return
    if (saved is None or saved["expires"] <= monotonic()
            or saved["me"] != guard.work["me"] or saved["self_key"] != guard.work["self_key"]):
        raise rpc.Unavailable("Refresh the requests and check this person again.")
    value = saved["snapshot"]
    if method == LIST:
        if (saved.get("kind") != "cursor" or saved.get("token") != cursor
                or value[0] != p.chat_id or value[1] != p.limit):
            raise rpc.InvalidParams(field="cursor")
    elif (saved.get("kind") != "pair" or peer_id(value.base.metadata.peer) != p.chat_id
            or value.user.facts[0] != pairs.user_id(p.user_id)):
        raise rpc.Unavailable("Check this original request again.")
    guard.work[FAMILY] = None
    guard.state[FAMILY] = saved
    guard.state["deadline"] = min(guard.state["deadline"], saved["expires"])


async def list_requests(guard, p):
    base, _, _ = await fresh_base(guard, p)
    if not base.eligible:
        raise rpc.Forbidden("Reading this request queue requires current invite authority.")
    old = guard.state.get(FAMILY)
    seen, calls, anchor = frozenset(), 0, None
    if old is not None:
        _, _, original, seen, calls, anchor = old["snapshot"]
        if base.fingerprint != original:
            raise rpc.Unavailable("The original request traversal changed. Refresh requests.")
    if calls >= 9:
        raise rpc.Unavailable("Refresh this bounded request traversal.")
    _, rows = await read_page(guard, base, limit=p.limit, requested=True, anchor=anchor)
    if any(row.user_id in seen for row in rows) or anchor is not None and rows and rows[0].date > anchor[0]:
        raise rpc.Unavailable("The request traversal changed. Refresh requests.")
    if rows and (calls >= 8 or len(seen) + len(rows) > 256):
        raise rpc.Unavailable("This request traversal exceeds its supported bound.")
    projected = []
    for row in rows:
        ordinary = (row.facts is not None and row.user_id != base.self_facts[0]
                    and not any(row.facts[-1][:4]) and bool(row.label and row.label.strip()))
        contact = dto.Contact(id=str(row.user_id), display_name=row.label if ordinary else None,
            first_name=row.facts[2] if ordinary else None, last_name=row.facts[3] if ordinary else None,
            username=row.facts[4] if ordinary else None,
            is_bot=row.is_bot, is_deleted=row.is_deleted)
        projected.append(dto.JoinRequest(user=contact, requested_at=row.date, about=row.about))
    cursor = None
    if rows:
        if pairs.proof_count(guard.plugin) >= 64:
            raise rpc.Unavailable("Request observation capacity is full. Refresh later.")
        cursor = secrets.token_urlsafe(32)
        old = guard.state.get(FAMILY) or {}
        if pairs.token_live(guard.plugin, cursor) or old.get("token") == cursor:
            raise rpc.Unavailable("No original request cursor token is available.")
        saved = retained(guard, (p.chat_id, p.limit, base.fingerprint,
            seen | frozenset(row.user_id for row in rows), calls + 1, rows[-1].anchor))
        saved.update(kind="cursor", token=cursor)
        guard.state["join_issue"] = saved
    return dto.JoinRequestsListResult(requests=projected, next_cursor=cursor)


async def preview(guard, p):
    try:
        original = await fresh(guard, p)
    except rpc.NotSupported:
        guard.check()
        return dto.JoinRequestsPreviewAnswerResult(chat_id=p.chat_id, user_id=p.user_id, title=None,
            user_label=None, kind=None, state="unavailable", requested_at=None, about=None,
            can_approve=False, can_decline=False)
    can = original.eligible and pairs.proof_count(guard.plugin) < 64 and monotonic() < guard.state["deadline"]
    if can:
        saved = retained(guard, original)
        saved["kind"] = "pair"
        guard.state["join_issue"] = saved
    return dto.JoinRequestsPreviewAnswerResult(chat_id=p.chat_id, user_id=p.user_id,
        title=original.base.metadata.title, user_label=original.user.label if original.user.ordinary else None,
        kind="supergroup", state="already_member" if original.state == "already_member" else
            "pending" if original.pending is not None else "unavailable",
        requested_at=None if original.pending is None else original.pending.date,
        about=None if original.pending is None else original.pending.about, can_approve=can, can_decline=can)


def publish(guard, result):
    saved = guard.state.get("join_issue")
    if saved is None:
        return result
    guard.check()
    if pairs.proof_count(guard.plugin) >= 64 or monotonic() >= saved["expires"]:
        if saved["kind"] == "cursor":
            raise rpc.Unavailable("Request observation capacity is full. Refresh later.")
        return replace(result, can_approve=False, can_decline=False)
    guard.work[FAMILY] = saved
    def expire(work=guard.work, original=saved):
        if work.get(FAMILY) is original:
            work[FAMILY] = None
        work.pop("join_requests_timer", None)
    guard.work["join_requests_timer"] = asyncio.get_running_loop().call_later(
        max(0, saved["expires"] - monotonic()), expire)
    return result


def ack(reply, original, approve):
    if type(reply) not in (tl.Updates, tl.UpdatesCombined):
        raise meta.fail()
    if type(reply.updates) is not list:
        raise meta.fail()
    updates = meta.vector(reply.updates, 512)
    ban.date(reply.date); meta.number(reply.seq)
    if type(reply) is tl.UpdatesCombined and meta.number(reply.seq_start) > reply.seq:
        raise meta.fail()
    users = auxiliary(reply, original.base, original.user)
    if not set(users) <= {original.user.facts[0], original.base.self_facts[0]}:
        raise meta.fail()
    meta.envelope(reply)
    chosen, owner = original.user.facts[0], original.base.self_facts[0]
    channel, witness = original.base.metadata.peer.channel_id, None
    for update in updates:
        meta.family(update, tl.UpdateChannelParticipant)
        if type(update) is tl.UpdateChannelParticipant:
            for key in ("channel_id", "user_id", "actor_id"):
                meta.number(getattr(update, key), minimum=1, bits=64)
            ban.date(update.date); meta.number(update.qts); pairs.strict_flag(update.via_chatlist)
            if update.channel_id != channel or update.user_id != chosen:
                # This bounded ACK subset retains only this channel/person.
                # Fresh post-state cannot repair foreign invocation evidence.
                raise meta.fail()
            if not approve or witness is not None or update.actor_id != owner or update.via_chatlist is not False:
                raise meta.fail()
            if update.prev_participant is not None:
                admin.participant_shape(update.prev_participant, chosen)
                if ban.participant(update.prev_participant, chosen)[0] != "left" or original.target != (tl.ChannelParticipantLeft, chosen):
                    raise meta.fail()
            if update.invite is not None and source(update.invite, owner) != original.source:
                raise meta.fail()
            admin.participant_shape(update.new_participant, chosen)
            role, witness = ban.participant(update.new_participant, chosen)
            if role != "member":
                raise meta.fail()
        elif (type(update) in (tl.UpdatePeerHistoryTTL, tl.UpdatePeerSettings)
                and peer_id(update.peer) == peer_id(original.base.metadata.peer)):
            raise meta.fail()
        elif (type(update) is tl.UpdateNotifySettings and type(update.peer) is tl.NotifyPeer
                and peer_id(update.peer.peer) == peer_id(original.base.metadata.peer)):
            raise meta.fail()
        elif ((type(update) is tl.UpdateChatDefaultBannedRights and peer_id(update.peer) == peer_id(original.base.metadata.peer))
                or (type(update) in (tl.UpdateChannel, tl.UpdateDeleteChannelMessages) and update.channel_id == channel)):
            raise meta.fail()
        elif type(update) in (tl.UpdateNewMessage, tl.UpdateNewChannelMessage):
            message = update.message
            if type(message) not in (tl.Message, tl.MessageService, tl.MessageEmpty):
                raise meta.fail()
            if (getattr(message, "peer_id", None) is not None and peer_id(message.peer_id) == peer_id(original.base.metadata.peer)
                    and type(message) is tl.MessageService and type(message.action) in
                        (tl.MessageActionChatDeleteUser, tl.MessageActionChatAddUser, tl.MessageActionChatJoinedByLink)):
                raise meta.fail()
    # Telegram promises the exact method result; EMPTY vectors are a valid ACK.
    return witness


DENIAL_NAMES = ("ChatAdminRequiredError", "ChatWriteForbiddenError", "ChannelPrivateError", "ChannelInvalidError",
    "ChatIdInvalidError", "UserIdInvalidError", "InputUserDeactivatedError", "UserDeletedError", "PeerIdInvalidError",
    "UserAlreadyParticipantError", "HideRequesterMissingError", "UsersTooMuchError", "UserChannelsTooMuchError",
    "UserBannedInChannelError", "ChatAdminInviteRequiredError", "ChannelMonoforumUnsupportedError")
DENIALS = tuple(getattr(tg, name) for name in DENIAL_NAMES if hasattr(tg, name))


async def execute(guard, p):
    saved = guard.state.get(FAMILY)
    if saved is None or saved.get("kind") != "pair" or saved["expires"] <= monotonic():
        raise rpc.Unavailable("Check this original join request again before answering.")
    original = saved["snapshot"]
    if not original.eligible:
        raise rpc.Forbidden()
    current = await fresh(guard, p)
    if current.fingerprint != original.fingerprint:
        raise rpc.Unavailable("The reviewed request, person, invite or group changed. Check again.")
    request = functions.messages.HideChatJoinRequestRequest(peer=original.base.metadata.peer,
        user_id=tl.InputUser(original.user.facts[0], original.user.peer.access_hash), approved=True if p.approve else None)
    await guard.identity()
    guard.check()
    guard.state["dispatched"] = True
    try:
        reply = await guard(request)
    except tg.RPCError as exc:
        if exc.request is request and type(exc) in DENIALS:
            guard.state["rejected"] = True
            raise rpc.Forbidden("Telegram refused this join request answer.") from None
        raise
    transition = ack(reply, original, p.approve)
    guard.state["acknowledged"] = True
    after = await fresh(guard, p)
    if (after.counterpart != original.counterpart or after.pending is not None or after.linked is not None):
        raise meta.fail()
    if p.approve:
        joined = after.joined
        if (after.state != "already_member" or joined is None or joined.requested is not False
                or joined.via_chatlist is not False or joined.approved_by != original.base.self_facts[0]
                or joined.about is not None or joined.facts != original.user.facts
                or transition is not None and after.target != transition):
            raise meta.fail()
    elif after.state != "absent" or after.joined is not None:
        raise meta.fail()
    guard.check()
    return {}
