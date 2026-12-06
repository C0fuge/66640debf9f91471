"""One original contact/group pair, pure preview and one nonreplayable addition.

No native update ingestion, link fallback, contact edits or replacement authority.
Only the existing settings Guard owns admission, deadlines and actual settlement.
"""
from dataclasses import dataclass, replace
from time import monotonic
import re
import unicodedata

from contact_hub_sdk import current_request, errors as rpc, types as dto
from telethon import errors as tg, functions, types as tl, utils

from . import group_metadata as meta, group_invite_link as links, group_permissions as permissions, permissions_wire
from .mapping import identifier, peer_id, resolve_chat

PREVIEW = "members.preview_invite"
METHOD = "members.invite"
CAPS = ("contacts.list", "members", "members.invite", "members.invite.preview")
FAMILIES = ("group_view", "slow_view", "invite_view", "permissions_view", "member_invite_view", "member_ban_view", "member_admin_view", "join_requests_view", "photo_view", "create_view", "join_view", "clear_view", "profile_update_view", "chat_leave_view", "pinned_order_view", "folder_rules_view", "sign_out_view")


def revoke_proofs(work):
    """Clear every shared proof slot, retaining actual tasks and receipts.

    Callers must consume their original write proof first. Clear-generation and
    provisional authority revocation remain owned by clear_history.revoke.
    """
    if work is not None:
        own = work.get("profile_update_view")
        if type(own) is dict and "boundary" in own and "account" in own:
            from .own_profile_update import expire
            expire(own)
        leave=work.get("chat_leave_view")
        if type(leave) is dict and "boundary" in leave and "account" in leave:
            from .chat_leave import expire as expire_leave
            expire_leave(leave)
        pinned=work.get('pinned_order_view')
        if type(pinned) is dict and 'boundary' in pinned and 'account' in pinned:
            from .pinned_order import expire as expire_pinned
            expire_pinned(pinned)
        folder=work.get('folder_rules_view')
        if type(folder) is dict and 'boundary' in folder and 'account' in folder:
            from .folder_rules import expire as expire_folder
            expire_folder(folder)
        signout=work.get('sign_out_view')
        if type(signout) is dict and 'boundary' in signout and 'account' in signout:
            from .sign_out import expire as expire_sign_out
            expire_sign_out(signout)
        for family in FAMILIES:
            work[family] = None
        for key in ("invite_timer", "join_requests_timer", "photo_timer", "create_timer", "group_join_timer"):
            timer = work.pop(key, None)
            if timer is not None:
                timer.cancel()


def version_supported(plugin):
    # The actual InitializeParams is necessary: assigning a convenience tuple
    # cannot negotiate the new seam on an old/uninitialized run.
    params = plugin.init_params
    value = getattr(params, "api_version", None)
    if type(params) is not dto.InitializeParams or type(value) is not str:
        return False
    match = re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", value, re.ASCII)
    version = tuple(map(int, match.groups())) if match else None
    return (version is not None and version[0] == 1 and version[1] >= 4
            and version == plugin.core_api_version)


def require(plugin):
    if not version_supported(plugin):
        raise rpc.NotSupported("This invitation requires API 1.4.", capability="members.invite.preview")
    for key in CAPS:
        if plugin.capabilities.get(key) is not True:
            raise rpc.NotSupported(capability=key)


def user_id(value):
    if (type(value) is not str or not re.fullmatch(r"[1-9][0-9]{0,18}", value, re.ASCII)
            or int(value) >= 2**63):
        raise rpc.InvalidParams(field="user_id")
    return int(value)


def validate(p, method):
    keys = {"account_id", "chat_id", "user_id" if method == PREVIEW else "user_ids"}
    context = current_request()
    raw = context.raw_params if context is not None else None
    if context is not None and (type(raw) is not dict or set(raw) != keys):
        raise rpc.InvalidParams("Only one original whole-group invitation is supported.")
    expected = dto.MembersPreviewInviteParams if method == PREVIEW else dto.MembersInviteParams
    if type(p) is not expected and (not hasattr(p, "__dict__") or set(vars(p)) != keys):
        raise rpc.InvalidParams()
    if type(p.account_id) is not str or not p.account_id:
        raise rpc.InvalidParams(field="account_id")
    identifier(p.chat_id, "chat_id", peer=True)
    values = [p.user_id] if method == PREVIEW else p.user_ids
    if type(values) is not list or len(values) != 1:
        raise rpc.InvalidParams(field="user_ids")
    user_id(values[0])
    if context is not None:
        raw_values = [raw["user_id"]] if method == PREVIEW else raw["user_ids"]
        if (type(raw_values) is not list or len(raw_values) != 1 or raw_values != values
                or any(type(value) is not str for value in raw_values)
                or raw["account_id"] != p.account_id or raw["chat_id"] != p.chat_id):
            raise rpc.InvalidParams()


def strict_flag(value):
    if type(value) is not bool:
        raise meta.fail()
    return value


def safe_text(value, *, optional=False):
    if value is None and optional:
        return None
    value = meta.text(value)
    if any(unicodedata.category(char) in ("Cc", "Cs") or char in "\u202a\u202b\u202c\u202d\u202e\u2066\u2067\u2068\u2069" for char in value):
        raise meta.fail()
    return value


def hash_value(value):
    meta.number(value, minimum=-(2**63), bits=64)
    if value == 0:
        raise meta.fail()
    return value


def user_facts(user, expected, access_hash=None):
    if type(user) is not tl.User or meta.number(user.id, minimum=1, bits=64) != expected:
        raise meta.fail()
    observed_hash = hash_value(user.access_hash)
    if access_hash is not None and access_hash != observed_hash:
        raise meta.fail()
    flags = tuple(strict_flag(getattr(user, key)) for key in
                  ("is_self", "min", "deleted", "bot", "contact", "mutual_contact", "premium", "contact_require_premium"))
    first, last, username = (safe_text(getattr(user, key), optional=True) for key in ("first_name", "last_name", "username"))
    label = " ".join(part for part in (first, last) if part).strip()
    safe_text(label)
    # Flags from a complete target User must be known, even for an unavailable
    # contact. No ID-as-name and no hash-only eligibility.
    return (expected, observed_hash, first, last, username, flags), label or None


def auxiliary(chats, users):
    seen_chats, seen_users = set(), {}
    for row in meta.vector(chats, 256):
        meta.family(row, tl.Chat)
        mid = meta.number(row.id, minimum=1, bits=64)
        key = peer_id(row)
        if key in seen_chats:
            raise meta.fail()
        seen_chats.add(key)
    for row in meta.vector(users, 256):
        meta.family(row, tl.User)
        uid = meta.number(row.id, minimum=1, bits=64)
        if uid in seen_users:
            raise meta.fail()
        seen_users[uid] = row
    return seen_users


@dataclass(frozen=True, repr=False)
class User:
    peer: object
    facts: tuple
    privacy: tuple
    label: str | None
    ordinary: bool

    @property
    def fingerprint(self):
        return self.facts, self.privacy, self.label, self.ordinary


async def fresh_user(guard, chosen, *, validate_auxiliary=None):
    peer = await guard.get_input_entity(tl.PeerUser(chosen))
    if (type(peer) is not tl.InputPeerUser or meta.number(peer.user_id, minimum=1, bits=64) != chosen):
        raise meta.fail()
    hash_value(peer.access_hash)
    result = await guard(functions.users.GetFullUserRequest(tl.InputUser(chosen, peer.access_hash)))
    if (type(result) is not tl.users.UserFull or type(result.full_user) is not tl.UserFull
            or meta.number(result.full_user.id, minimum=1, bits=64) != chosen):
        raise meta.fail()
    users = auxiliary(result.chats, result.users)
    facts, label = user_facts(users.get(chosen), chosen, peer.access_hash)
    full = result.full_user
    blocked = strict_flag(full.blocked)
    privacy = tuple(strict_flag(getattr(full, key)) for key in
                    ("blocked", "contact_require_premium", "phone_calls_private", "voice_messages_forbidden", "read_dates_private"))
    meta.envelope(result)
    if validate_auxiliary is not None:
        validate_auxiliary(result)
    flags = facts[-1]
    ordinary = (chosen != guard.work["me"] and not any(flags[:4]) and flags[4] and not blocked and label is not None)
    return User(tl.InputUser(chosen, peer.access_hash), facts, privacy, label, ordinary)


def default_rights(snapshot):
    raw = snapshot.raw_entity.default_banned_rights
    if raw is None:
        return (None,), True
    if type(raw) is not tl.ChatBannedRights:
        raise meta.fail()
    values = tuple(strict_flag(getattr(raw, key)) for key in permissions_wire.FIELDS)
    links.date(raw.until_date)
    wire = snapshot.default_rights_wire
    return (type(raw), values, raw.until_date, wire), wire is not None


def group_facts(snapshot):
    raw = snapshot.raw_entity
    classification, private = permissions.classification(snapshot)
    # deactivated exists only on the pinned basic Chat constructor. Channel
    # liveness is established by its own complete flags and metadata.entity;
    # reading a nonexistent Chat-only field must not reject every supergroup.
    common = ("creator", "left", "deactivated") if type(raw) is tl.Chat else ("creator", "left")
    for key in common:
        strict_flag(getattr(raw, key))
    if snapshot.kind == "supergroup":
        for key in ("megagroup", "broadcast", "forum", "has_link", "gigagroup", "monoforum", "min"):
            strict_flag(getattr(raw, key))
    if snapshot.kind == "supergroup":
        hash_value(snapshot.peer.access_hash)
        if strict_flag(raw.join_request):
            private = False
    authority = strict_flag(raw.creator) or raw.admin_rights is not None and strict_flag(raw.admin_rights.invite_users)
    defaults, known = default_rights(snapshot)
    settings = links.settings(snapshot)
    # Complete classification and all authority flags are compared. Existing
    # default-rights receive provenance is retained independently of deepcopies.
    title = safe_text(snapshot.title)
    return (snapshot.fingerprint, classification, defaults, settings), bool(private and authority and known and title.strip())


def auxiliary_group(row, snapshot):
    if (meta.entity(row, snapshot.peer)[2] != snapshot.identity or row.title != snapshot.title
            or permissions_wire.evidence(row.default_banned_rights) != snapshot.default_rights_wire
            or permissions.classification(replace(snapshot, raw_entity=row))[0] != permissions.classification(snapshot)[0]):
        raise meta.fail()


def participant(row, chosen, *, basic=False, owner=None):
    allowed = ((tl.ChatParticipant, tl.ChatParticipantAdmin, tl.ChatParticipantCreator) if basic else
               (tl.ChannelParticipant, tl.ChannelParticipantSelf, tl.ChannelParticipantAdmin,
                tl.ChannelParticipantCreator, tl.ChannelParticipantLeft, tl.ChannelParticipantBanned))
    if type(row) not in allowed:
        raise meta.fail()
    uid = (row.peer.user_id if type(row) in (tl.ChannelParticipantLeft, tl.ChannelParticipantBanned)
           and type(row.peer) is tl.PeerUser else getattr(row, "user_id", None))
    if meta.number(uid, minimum=1, bits=64) != chosen:
        raise meta.fail()
    if type(row) in (tl.ChannelParticipantLeft,):
        return "left"
    if hasattr(row, "date"):
        links.date(row.date)
    if hasattr(row, "rank"):
        safe_text(row.rank, optional=True)
    for key in ("inviter_id", "promoted_by", "kicked_by"):
        value = getattr(row, key, None)
        if value is not None:
            meta.number(value, minimum=1, bits=64)
    if type(row) in (tl.ChannelParticipantAdmin, tl.ChannelParticipantCreator):
        if type(row.admin_rights) is not tl.ChatAdminRights:
            raise meta.fail()
        for key, value in row.admin_rights.to_dict().items():
            if key != "_": strict_flag(value)
    if type(row) is tl.ChannelParticipantAdmin:
        strict_flag(row.can_edit); strict_flag(row.is_self)
    if type(row) is tl.ChannelParticipantSelf:
        strict_flag(row.via_request)
    if type(row) is tl.ChannelParticipantBanned:
        strict_flag(row.left)
        if type(row.banned_rights) is not tl.ChatBannedRights:
            raise meta.fail()
        for key in permissions_wire.FIELDS:
            strict_flag(getattr(row.banned_rights, key))
        links.date(row.banned_rights.until_date)
        return "banned" if row.left or row.banned_rights.view_messages else "restricted"
    if type(row) in (tl.ChatParticipant, tl.ChannelParticipant):
        if type(row) is tl.ChannelParticipant:
            if row.subscription_until_date is not None: links.date(row.subscription_until_date)
        elif owner is not None and row.inviter_id != owner:
            raise meta.fail()
        return "ordinary"
    return "present"


async def membership(guard, snapshot, user, *, readback=False):
    chosen = user.facts[0]
    if snapshot.kind == "basicGroup":
        roster = snapshot.raw_full.participants
        if type(roster) is tl.ChatParticipantsForbidden:
            return "unavailable"
        if type(roster) is not tl.ChatParticipants or meta.number(roster.chat_id, minimum=1, bits=64) != snapshot.peer.chat_id:
            raise meta.fail()
        meta.number(roster.version)
        seen, found = set(), None
        for row in meta.vector(roster.participants, 512):
            uid = meta.number(getattr(row, "user_id", None), minimum=1, bits=64)
            if uid in seen:
                raise meta.fail()
            seen.add(uid)
            role = participant(row, uid, basic=True, owner=guard.work["me"] if readback and uid == chosen else None)
            if uid == chosen: found = role
        return found or "basic_absent"
    request = functions.channels.GetParticipantRequest(utils.get_input_channel(snapshot.peer), tl.InputPeerUser(chosen, user.peer.access_hash))
    try:
        result = await guard(request)
    except tg.UserNotParticipantError as exc:
        if type(exc) is tg.UserNotParticipantError and exc.request is request:
            return "not_participant"
        raise
    if type(result) is not tl.channels.ChannelParticipant:
        raise meta.fail()
    users = auxiliary(result.chats, result.users)
    facts, _ = user_facts(users.get(chosen), chosen, user.peer.access_hash)
    if facts != user.facts:
        raise meta.fail()
    # Targeted auxiliary target rows, when supplied, must remain coherent too.
    for row in result.chats:
        if peer_id(row) == peer_id(snapshot.peer):
            auxiliary_group(row, snapshot)
    meta.envelope(result)
    return participant(result.participant, chosen)


async def empty_pending(guard, snapshot):
    request = functions.messages.GetChatInviteImportersRequest(
        peer=snapshot.peer, offset_date=0, offset_user=tl.InputUserEmpty(), limit=1, requested=True)
    result = await guard(request)
    if type(result) is not tl.messages.ChatInviteImporters:
        raise meta.fail()
    count = meta.number(result.count)
    rows, users = meta.vector(result.importers, 1), meta.vector(result.users, 256)
    meta.envelope(result)
    if count == 0 and (rows or users):
        raise meta.fail()
    return count == 0 and not rows and not users and not snapshot.raw_full.requests_pending


@dataclass(frozen=True, repr=False)
class Pair:
    metadata: meta.Snapshot
    group: tuple
    user: User
    absence: str
    eligible: bool
    self_key: tuple

    @property
    def fingerprint(self):
        return self.group, self.user.fingerprint, self.absence, self.eligible

    @property
    def counterpart(self):
        return self.group, self.user.fingerprint, self.eligible


async def fresh(guard, p, *, readback=False):
    await guard.identity()
    hash_value(guard.work["self_key"][1])
    for key in ("is_self", "min", "deleted", "bot"):
        strict_flag(getattr(guard.state["self"], key))
    if guard.state["self"].bot:
        raise rpc.AuthRequired()
    peer = await resolve_chat(guard, p.chat_id)
    snapshot = await meta.observe(guard, peer, p.chat_id, strict_auxiliary=True)
    facts, allowed = group_facts(snapshot)
    selected = p.user_id if hasattr(p, "user_id") else p.user_ids[0]
    user = await fresh_user(guard, user_id(selected))
    role = await membership(guard, snapshot, user, readback=readback)
    empty = await empty_pending(guard, snapshot)
    await guard.identity()
    return Pair(snapshot, facts, user, role, bool(allowed and user.ordinary and empty), guard.work["self_key"])


def proof_count(plugin):
    from .group_create import prune_receipts
    prune_receipts(plugin)
    from .group_join import prune_receipts as prune_join_receipts
    prune_join_receipts(plugin)
    from .clear_history import prune_receipts as prune_clear_receipts
    prune_clear_receipts(plugin)
    from .own_profile_update import prune_receipts as prune_own_receipts
    prune_own_receipts(plugin)
    from .chat_leave import prune_receipts as prune_leave_receipts
    prune_leave_receipts(plugin)
    from .pinned_order import prune_receipts as prune_pinned_receipts
    prune_pinned_receipts(plugin)
    from .folder_rules import prune_receipts as prune_folder_receipts
    prune_folder_receipts(plugin)
    from .sign_out import prune_receipts as prune_sign_out_receipts
    prune_sign_out_receipts(plugin)
    now = monotonic()
    provisional = sum(view is not None and view["expires"] > now
        and view.get("valid") is True and not view.get("proof_id")
        for account in plugin.accounts.values() for view in (account.data.get("clear_history_authority"), account.data.get("own_profile_authority"), account.data.get("chat_leave_authority"), account.data.get("pinned_order_authority"), account.data.get("folder_rules_authority"), account.data.get("sign_out_authority")))
    proofs = sum(view is not None and view["expires"] > now
               for account in plugin.accounts.values()
               for work in [account.data.get("chat_settings_work", {})]
               for key in FAMILIES for view in [work.get(key)])
    receipts = sum(len(account.data.get("group_create_receipts", {})) for account in plugin.accounts.values())
    receipts += sum(len(account.data.get("group_join_receipts", {})) for account in plugin.accounts.values())
    receipts += len(getattr(plugin, "_clear_receipts", {}))
    receipts += len(getattr(plugin, "_own_profile_receipts", {}))
    receipts += len(getattr(plugin,"_chat_leave_receipts",{}))
    receipts += len(getattr(plugin,"_pinned_order_receipts",{}))
    receipts += len(getattr(plugin,"_folder_rules_receipts",{}))
    receipts += len(getattr(plugin,"_sign_out_receipts",{}))
    return proofs + receipts + provisional


def token_live(plugin, token):
    if token in getattr(plugin,"_sign_out_receipts",{}):return True
    if token in getattr(plugin,"_folder_rules_receipts",{}):return True
    if token in getattr(plugin,"_pinned_order_receipts",{}):return True
    if token in getattr(plugin, "_chat_leave_receipts", {}) or token in getattr(plugin, "_clear_receipts", {}) or token in getattr(plugin, "_own_profile_receipts", {}):
        return True
    for account in plugin.accounts.values():
        if token in account.data.get("clear_history_receipts", {}):
            return True
        if token in account.data.get("group_join_receipts", {}):
            return True
        if token in account.data.get("group_create_receipts", {}):
            return True
        work = account.data.get("chat_settings_work") or {}
        for family in FAMILIES:
            view = work.get(family)
            if view is not None and (view.get("context") == token or view.get("token") == token or view.get("proof_id") == token):
                return True
    return False


async def preview(guard, p):
    require(guard.plugin)
    try:
        original = await fresh(guard, p)
    except rpc.NotSupported:
        guard.check()
        return dto.MembersPreviewInviteResult(chat_id=p.chat_id, user_id=p.user_id, title=None,
            user_label=None, kind=None, eligibility="unavailable", can_invite=False)
    role = original.absence
    eligibility = ("already_member" if role in ("ordinary", "present", "restricted") else
                   "eligible" if original.eligible and role in ("basic_absent", "left", "not_participant") else "unavailable")
    expires = guard.state["started"] + 60
    can_invite = eligibility == "eligible" and proof_count(guard.plugin) < 64 and monotonic() < expires
    if can_invite:
        guard.state["member_invite_issue"] = original
    return dto.MembersPreviewInviteResult(chat_id=p.chat_id, user_id=p.user_id,
        title=original.metadata.title, user_label=original.user.label, kind=original.metadata.kind,
        eligibility=eligibility if can_invite or eligibility != "eligible" else "unavailable", can_invite=can_invite)


def publish_preview(guard, result):
    original = guard.state.get("member_invite_issue")
    expires = guard.state["started"] + 60
    if original is None:
        return result
    guard.check()
    if proof_count(guard.plugin) >= 64 or monotonic() >= expires:
        return replace(result, eligibility="unavailable", can_invite=False)
    guard.work["member_invite_view"] = {"snapshot": original, "me": guard.work["me"],
        "self_key": guard.work["self_key"], "expires": expires}
    return result


def ack(reply, original, owner):
    if type(reply) is not tl.messages.InvitedUsers or reply.CONSTRUCTOR_ID != 0x7f5defa6:
        raise meta.fail()
    missing = meta.vector(reply.missing_invitees, 1)
    chosen = original.user.facts[0]
    for row in missing:
        if (type(row) is not tl.MissingInvitee or row.CONSTRUCTOR_ID != 0x628c9224
                or meta.number(row.user_id, minimum=1, bits=64) != chosen):
            raise meta.fail()
        for key in ("premium_would_allow_invite", "premium_required_for_pm"):
            strict_flag(getattr(row, key))
    value = reply.updates
    if type(value) not in (tl.Updates, tl.UpdatesCombined):
        raise meta.fail()
    updates = meta.vector(value.updates, 512)
    users = auxiliary(value.chats, value.users)
    links.date(value.date); meta.number(value.seq)
    if type(value) is tl.UpdatesCombined and meta.number(value.seq_start) > value.seq:
        raise meta.fail()
    meta.envelope(reply)
    target = original.metadata
    for row in value.chats:
        if peer_id(row) == peer_id(target.peer):
            auxiliary_group(row, target)
    if chosen in users and user_facts(users[chosen], chosen, original.user.peer.access_hash)[0] != original.user.facts:
        raise meta.fail()
    if owner in users:
        user = users[owner]
        if (type(user) is not tl.User or user.is_self is not True or user.min or user.deleted
                or (user.id, user.access_hash) != (owner, original.self_key[1])):
            raise meta.fail()
    expected_update = tl.UpdateNewMessage if target.kind == "basicGroup" else tl.UpdateNewChannelMessage
    expected_peer = tl.PeerChat if target.kind == "basicGroup" else tl.PeerChannel
    witnesses, identities, supplemental = 0, set(), set()
    for update in updates:
        meta.family(update, tl.UpdateChat)
        if type(update) in (tl.UpdateNewMessage, tl.UpdateNewChannelMessage):
            message = update.message
            if type(message) not in (tl.Message, tl.MessageService, tl.MessageEmpty):
                raise meta.fail()
            destination = getattr(message, "peer_id", None)
            if destination is None or peer_id(destination) != peer_id(target.peer):
                continue
            if type(message) is not tl.MessageService:
                continue
            action = message.action
            # Any target membership removal/change or mismatched add is
            # contradictory. Unrelated ordinary target service actions confer
            # no authority but cannot conceal another membership action.
            if type(action) in (tl.MessageActionChatDeleteUser, tl.MessageActionChatJoinedByLink, tl.MessageActionChatJoinedByRequest):
                raise meta.fail()
            if type(action) is not tl.MessageActionChatAddUser:
                continue
            if (missing or type(update) is not expected_update or type(destination) is not expected_peer
                    or type(message.from_id) is not tl.PeerUser or message.from_id.user_id != owner
                    or message.reply_to is not None or meta.vector(action.users, 1) != [chosen]
                    or type(action.users[0]) is not int):
                raise meta.fail()
            if (strict_flag(message.out) is not True or message.saved_peer_id is not None
                    or meta.number(message.from_id.user_id, minimum=1, bits=64) != owner):
                raise meta.fail()
            for key in ("mentioned", "media_unread", "reactions_are_possible", "silent", "post", "legacy"):
                strict_flag(getattr(message, key))
            if message.ttl_period is not None: meta.number(message.ttl_period)
            mid = meta.number(message.id, minimum=1)
            links.date(message.date); meta.number(update.pts); meta.number(update.pts_count)
            identity = (type(destination), peer_id(destination), mid)
            if identity in identities:
                raise meta.fail()
            identities.add(identity); witnesses += 1
        elif type(update) is tl.UpdateChatParticipantAdd and target.kind == "basicGroup" and update.chat_id == target.peer.chat_id:
            meta.number(update.chat_id, minimum=1, bits=64)
            meta.number(update.inviter_id, minimum=1, bits=64)
            if (missing or meta.number(update.user_id, minimum=1, bits=64) != chosen
                    or update.inviter_id != owner or "add" in supplemental):
                raise meta.fail()
            links.date(update.date); meta.number(update.version)
            supplemental.add("add")
        elif type(update) is tl.UpdateChannelParticipant and target.kind == "supergroup" and update.channel_id == target.peer.channel_id:
            for key in ("channel_id", "user_id", "actor_id"):
                meta.number(getattr(update, key), minimum=1, bits=64)
            if (missing or update.user_id != chosen or update.actor_id != owner or "add" in supplemental
                    or participant(update.new_participant, chosen) != "ordinary"
                    or update.prev_participant is not None and participant(update.prev_participant, chosen) != "left"
                    or update.invite is not None or strict_flag(update.via_chatlist)):
                raise meta.fail()
            links.date(update.date); meta.number(update.qts)
            supplemental.add("add")
        elif type(update) in (tl.UpdateChatParticipantDelete, tl.UpdateChatParticipantAdmin, tl.UpdateChatParticipant, tl.UpdateChatParticipants):
            chat = getattr(update, "chat_id", getattr(getattr(update, "participants", None), "chat_id", None))
            if target.kind == "basicGroup" and chat == target.peer.chat_id:
                raise meta.fail()
        elif type(update) is tl.UpdateDeleteChannelMessages and target.kind == "supergroup" and update.channel_id == target.peer.channel_id:
            raise meta.fail()
        elif type(update) is tl.UpdateDeleteMessages:
            raise meta.fail()
    if not missing and witnesses != 1:
        raise meta.fail()
    return bool(missing)


@dataclass(kw_only=True, slots=True)
class InviteResult(dto.MembersInviteResult):
    """Dedicated exact native result; the frozen wire shape remains {failed}."""
    __wire_strict__ = True


DENIALS = (tg.UserPrivacyRestrictedError, tg.UserNotMutualContactError, tg.UserIsBlockedError,
    tg.YouBlockedUserError, tg.InputUserDeactivatedError, tg.UserDeletedError, tg.UserIdInvalidError,
    tg.UsersTooMuchError, tg.UserChannelsTooMuchError, tg.ChatAdminRequiredError, tg.ChatWriteForbiddenError,
    tg.ChannelPrivateError, tg.ChannelInvalidError, tg.ChatIdInvalidError, tg.UserKickedError,
    tg.UserAlreadyParticipantError, tg.UserBannedInChannelError, tg.PeerIdInvalidError)


async def execute(guard, p):
    require(guard.plugin)
    view = guard.state["member_invite_view"]
    if (view is None or view["expires"] <= monotonic() or view["me"] != guard.work["me"]
            or view["self_key"] != guard.work["self_key"]):
        raise rpc.Unavailable("Check this contact and group again before another action.")
    original = view["snapshot"]
    if (peer_id(original.metadata.peer) != p.chat_id or original.user.facts[0] != user_id(p.user_ids[0])
            or not original.eligible or original.absence not in ("basic_absent", "left", "not_participant")):
        raise rpc.Forbidden()
    current = await fresh(guard, p)
    if current.fingerprint != original.fingerprint:
        raise rpc.Unavailable("The reviewed contact, group or membership changed. Check them again.")
    request = (functions.messages.AddChatUserRequest(original.metadata.peer.chat_id, original.user.peer, fwd_limit=0)
               if original.metadata.kind == "basicGroup" else
               functions.channels.InviteToChannelRequest(utils.get_input_channel(original.metadata.peer), [original.user.peer]))
    await guard.identity()
    guard.check()
    guard.state["dispatched"] = True
    try:
        reply = await guard(request)
    except tg.RPCError as exc:
        # Only a genuine typed Telegram error for this exact dispatched request
        # proves refusal. Translated generic SDK errors remain uncertain.
        if exc.request is request and type(exc) in DENIALS:
            guard.state["rejected"] = True
            raise rpc.Forbidden("Telegram could not add this person.") from None
        raise
    failed = ack(reply, original, view["me"])
    if failed:
        guard.check()
        # A valid failed list returns only while the original lifetime still
        # holds through the outer final identity check. Losing that ownership
        # before return must retain post-dispatch uncertainty.
        return InviteResult(failed=[p.user_ids[0]])
    guard.state["acknowledged"] = True
    after = await fresh(guard, p, readback=True)
    if after.counterpart != original.counterpart or after.absence != "ordinary":
        raise meta.fail()
    guard.check()
    return InviteResult(failed=[])
