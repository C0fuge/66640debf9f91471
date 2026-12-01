"""One original selected-user administrator transition, without update ingestion.

Received masks are checked on their actual objects before retaining detached
scalar facts. The shared settings Guard owns admission, lifetime and settlement.
"""
from dataclasses import dataclass, replace
from time import monotonic
import re

from contact_hub_sdk import current_request, errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from telethon import errors as tg, functions, types as tl, utils

from . import group_metadata as meta, group_member_ban as ban, group_member_invite as pairs, permissions_wire as wire
from .mapping import identifier, peer_id

PREVIEW = "members.preview_admin"
METHOD = "members.set_admin"
CAPS = ("members", "members.admin", "members.admin.preview")
KEYS = ("change_info", "delete_messages", "ban_users", "invite_users", "pin_messages", "add_admins", "manage_call", "manage_topics")
CHANNEL_FLAGS = ("creator", "left", "broadcast", "verified", "megagroup", "restricted", "signatures", "min",
    "scam", "has_link", "has_geo", "slowmode_enabled", "call_active", "call_not_empty", "fake", "gigagroup",
    "noforwards", "join_to_send", "join_request", "forum", "stories_hidden", "stories_hidden_min", "stories_unavailable",
    "signature_profiles", "autotranslation", "broadcast_messages_allowed", "monoforum", "forum_tabs", "in_news", "forum_sidebar")
FULL_FLAGS = ("can_view_participants", "can_set_username", "can_set_stickers", "hidden_prehistory", "can_set_location",
    "has_scheduled", "can_view_stats", "blocked", "can_delete_channel", "antispam", "participants_hidden",
    "translations_disabled", "stories_pinned_available", "view_forum_as_messages", "restricted_sponsored",
    "can_view_revenue", "paid_media_allowed", "can_view_stars_revenue", "paid_reactions_available", "stargifts_available",
    "paid_messages_available", "has_welcome_messages")
PARTICIPANT_FIELDS = {
    tl.ChannelParticipant: {"user_id", "date", "rank", "subscription_until_date"},
    tl.ChannelParticipantAdmin: {"user_id", "promoted_by", "date", "admin_rights", "can_edit", "is_self", "inviter_id", "rank"},
    tl.ChannelParticipantCreator: {"user_id", "admin_rights", "rank"},
    tl.ChannelParticipantSelf: {"user_id", "inviter_id", "date", "via_request", "subscription_until_date", "rank"},
    tl.ChannelParticipantBanned: {"peer", "kicked_by", "date", "banned_rights", "left", "rank"},
    tl.ChannelParticipantLeft: {"peer"},
}


def methods(plugin):
    # Keep both the registry and actual registered implementation identities.
    return tuple((name, METHODS.get(name), plugin._handlers.get(name),
                  getattr(getattr(plugin, plugin._handlers.get(name, ""), None), "__func__", None))
                 for name in (PREVIEW, METHOD))


def handshake(plugin):
    params = plugin.init_params
    return (plugin.api_version, plugin.version,
            None if type(params) is not dto.InitializeParams else tuple(getattr(params, key) for key in
                ("api_version", "core_version", "plugin_dir", "locale", "log_level")))


def version_supported(plugin):
    version = plugin.core_api_version
    advertised = plugin.api_version
    match = re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", advertised, re.ASCII) if type(advertised) is str else None
    own = tuple(map(int, match.groups())) if match else None
    return (type(version) is tuple and len(version) == 3 and all(type(value) is int and value >= 0 for value in version)
            and pairs.version_supported(plugin) and version[1] >= 6
            and own is not None and own[0] == 1 and own[1] >= 6
            and all(info is not None and handler is not None and implementation is not None
                    for _, info, handler, implementation in methods(plugin)))


def require(plugin):
    if not version_supported(plugin):
        raise rpc.NotSupported("This member action requires API 1.6.", capability="members.admin.preview")
    for key in CAPS:
        if plugin.capabilities.get(key) is not True:
            raise rpc.NotSupported(capability=key)


def validate(p, method):
    required = {"account_id", "chat_id", "user_id"} | ({"admin"} if method == METHOD else set())
    allowed = required | ({"rights"} if method == METHOD else set())
    context = current_request()
    raw = context.raw_params if context is not None else None
    expected = dto.MembersPreviewAdminParams if method == PREVIEW else dto.MembersSetAdminParams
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
    pairs.user_id(p.user_id)
    if raw is not None and any(type(raw[key]) is not str or raw[key] != getattr(p, key)
                               for key in ("account_id", "chat_id", "user_id")):
        raise rpc.InvalidParams()
    if method == PREVIEW:
        return
    if type(p.admin) is not bool or raw is not None and (type(raw["admin"]) is not bool or raw["admin"] is not p.admin):
        raise rpc.InvalidParams(field="admin")
    # A generated DTO's absent optional fields default to None. At the actual
    # wire boundary raw presence wins, including rank:null and rights:null.
    if getattr(p, "rank", None) is not None:
        raise rpc.InvalidParams(field="rank")
    rights = getattr(p, "rights", None)
    supplied = "rights" in raw if raw is not None else rights is not None
    if not p.admin:
        if supplied or rights is not None:
            raise rpc.InvalidParams(field="rights")
        return
    if (not supplied or type(rights) is not dict or not rights or not set(rights) <= {*KEYS, "other"}
            or any(type(key) is not str or type(value) is not bool for key, value in rights.items())
            or raw is not None and (type(raw.get("rights")) is not dict or raw["rights"] != rights
                or any(type(value) is not bool for value in raw["rights"].values()))):
        raise rpc.InvalidParams(field="rights")


def rights(value):
    if type(value) is not tl.ChatAdminRights:
        raise meta.fail()
    values = tuple(pairs.strict_flag(getattr(value, key)) for key in wire.ADMIN_FIELDS)
    # Evidence is deliberately nullable for a read-only unsupported profile.
    return values, wire.admin_evidence(value)


def supported(values, mask):
    return (mask is not None and values[tuple(wire.ADMIN_FIELDS).index("other")] is True
            and all(not value for key, value in zip(wire.ADMIN_FIELDS, values) if key not in (*KEYS, "other")))


def projection(values):
    all_values = dict(zip(wire.ADMIN_FIELDS, values))
    return dto.AdminRights(**{key: all_values[key] for key in KEYS})


def participant_shape(row, chosen):
    if type(row) not in PARTICIPANT_FIELDS or set(vars(row)) != PARTICIPANT_FIELDS[type(row)]:
        raise meta.fail()
    pairs.participant(row, chosen)
    if hasattr(row, "date"):
        ban.date(row.date)


def participant(row, chosen):
    participant_shape(row, chosen)
    if type(row) is tl.ChannelParticipant:
        if row.subscription_until_date is not None:
            ban.date(row.subscription_until_date)
        return ("member" if row.rank is None and row.subscription_until_date is None else "unavailable",
                (type(row), chosen, row.date, row.rank, row.subscription_until_date), None, None)
    if type(row) is tl.ChannelParticipantAdmin:
        values, mask = rights(row.admin_rights)
        # Validate promoter even where the target is otherwise read-only.
        meta.number(row.promoted_by, minimum=1, bits=64)
        facts = (type(row), chosen, row.date, row.inviter_id, row.promoted_by,
                 row.can_edit, row.is_self, values, mask, row.rank)
        return "admin", facts, values, mask
    if type(row) is tl.ChannelParticipantCreator:
        values, mask = rights(row.admin_rights)
        return "unavailable", (type(row), chosen, values, mask, row.rank), None, None
    if type(row) is tl.ChannelParticipantBanned:
        ban.date(row.banned_rights.until_date)
        return "unavailable", (type(row), bytes(row), wire.evidence(row.banned_rights)), None, None
    return "unavailable", (type(row), bytes(row)), None, None


def group(snapshot):
    # Scope exclusions must precede shared permission classification, which
    # intentionally rejects communities as malformed for its narrower purpose.
    facts, allowed = ban.group(snapshot)
    raw, full = snapshot.raw_entity, snapshot.raw_full
    channel_flags = tuple(pairs.strict_flag(getattr(raw, key)) for key in CHANNEL_FLAGS)
    full_flags = tuple(pairs.strict_flag(getattr(full, key)) for key in FULL_FLAGS)
    for row in meta.vector(raw.usernames, 256) if raw.usernames is not None else ():
        pairs.strict_flag(row.active)
        pairs.strict_flag(row.editable)
    ban.date(raw.date)
    pairs.safe_text(snapshot.about)
    for key in ("migrated_from_chat_id", "migrated_from_max_id"):
        value = getattr(full, key)
        if value is not None:
            meta.number(value, minimum=1, bits=64 if key.endswith("chat_id") else 32)
            allowed = False
    for value in (raw.subscription_until_date, full.slowmode_next_send_date):
        if value is not None:
            ban.date(value)
    # An omitted pending counter is an unknown observation, not an empty queue.
    allowed = allowed and type(full.requests_pending) is int and full.requests_pending == 0
    # Preserve optional setting presence too; None and explicit zero are not
    # silently merged when checking this review's original counterparts.
    # Pending requests are a scope gate, unlike member/online/usage counters.
    # Preserve the original explicit zero through both preflight and readback;
    # target-role eligibility itself may change with the reviewed transition.
    return (*facts, channel_flags, full_flags, raw.date, raw.subscription_until_date, full.ttl_period, full.slowmode_seconds,
            full.migrated_from_chat_id, full.migrated_from_max_id, full.requests_pending), bool(allowed)


def auxiliary(result, snapshot, user, self_facts, group_rights):
    group(snapshot)
    users = pairs.auxiliary(result.chats, result.users)
    for row in result.chats:
        if peer_id(row) == peer_id(snapshot.peer):
            pairs.auxiliary_group(row, snapshot)
            if (group(replace(snapshot, raw_entity=row))[0] != group(snapshot)[0]
                    or (None if row.admin_rights is None else rights(row.admin_rights)) != group_rights):
                raise meta.fail()
    for uid, facts in ((user.facts[0], user.facts), (self_facts[0], self_facts)):
        if uid in users and ban.identity(users[uid], uid, facts[1]) != facts:
            raise meta.fail()
    return users


async def targeted(guard, snapshot, peer, user, self_facts, group_rights, *, allow_absent=False):
    request = functions.channels.GetParticipantRequest(utils.get_input_channel(snapshot.peer), peer)
    try:
        result = await guard(request)
    except tg.UserNotParticipantError as exc:
        if type(exc) is tg.UserNotParticipantError and exc.request is request and allow_absent:
            return None
        raise
    if type(result) is not tl.channels.ChannelParticipant:
        raise meta.fail()
    auxiliary(result, snapshot, user, self_facts, group_rights)
    meta.envelope(result)
    return result.participant


def self_role(row, snapshot, owner, group_rights):
    participant_shape(row, owner)
    raw = snapshot.raw_entity
    values, mask, allowed = None, None, False
    if type(row) is tl.ChannelParticipantCreator:
        values, mask = rights(row.admin_rights)
        facts = (type(row), owner, values, mask, row.rank)
        allowed = raw.creator is True and (group_rights is None or group_rights == (values, mask))
    elif type(row) is tl.ChannelParticipantAdmin:
        ban.date(row.date)
        values, mask = rights(row.admin_rights)
        facts = (type(row), owner, row.date, row.inviter_id, row.promoted_by,
                 row.can_edit, row.is_self, values, mask, row.rank)
        meta.number(row.promoted_by, minimum=1, bits=64)
        flags = dict(zip(wire.ADMIN_FIELDS, values))
        allowed = (raw.creator is False and row.is_self is True and group_rights == (values, mask)
                   and flags["add_admins"] is True and flags["other"] is True)
    else:
        _, facts, _, _ = participant(row, owner)
    return facts, values, mask, bool(allowed and mask is not None and raw.banned_rights is None)


@dataclass(frozen=True, repr=False)
class Pair:
    metadata: meta.Snapshot
    group: tuple
    group_rights: tuple | None
    user: pairs.User
    self_facts: tuple
    self_role: tuple
    self_mask: int | None
    state: str
    target: tuple | None
    values: tuple | None
    mask: int | None
    rank: str | None
    grantable: tuple | None
    eligible: bool

    @property
    def counterpart(self):
        # Eligibility may change when demotion changes the target's constructor;
        # only unedited observations belong to the preservation counterpart.
        return (self.group, self.group_rights, self.user.fingerprint, self.self_facts,
                self.self_role, self.self_mask, self.grantable)

    @property
    def fingerprint(self):
        return self.counterpart, self.state, self.target, self.eligible


async def fresh(guard, p, *, readback=False):
    await guard.identity()
    owner, self_hash = guard.work["self_key"]
    pairs.hash_value(self_hash)
    self_facts = ban.identity(guard.state["self"], owner, self_hash)
    if guard.state["self"].bot:
        raise rpc.AuthRequired()
    if guard.state.get("admin_self_facts", self_facts) != self_facts:
        raise meta.fail()
    guard.state["admin_self_facts"] = self_facts
    channel_id, peer_type = utils.resolve_id(identifier(p.chat_id, "chat_id", peer=True))
    if peer_type is not tl.PeerChannel:
        raise rpc.NotSupported(capability="members.admin")
    peer = await guard.get_input_entity(tl.PeerChannel(channel_id))
    if (type(peer) is not tl.InputPeerChannel or type(peer.channel_id) is not int
            or peer.channel_id != channel_id or peer_id(peer) != p.chat_id):
        raise meta.fail()
    pairs.hash_value(peer.access_hash)
    user_results = []
    user = await pairs.fresh_user(guard, pairs.user_id(p.user_id), validate_auxiliary=user_results.append)
    selected = next(row for row in user_results[0].users if row.id == user.facts[0])
    user = replace(user, facts=ban.identity(selected, user.facts[0], user.peer.access_hash))
    captured = []
    def full_auxiliary(result, snapshot):
        group(snapshot)
        raw = next(row for row in result.chats if peer_id(row) == p.chat_id)
        observed = None if raw.admin_rights is None else rights(raw.admin_rights)
        auxiliary(result, snapshot, user, self_facts, observed)
        captured.append(observed)
    snapshot = await meta.observe(guard, peer, p.chat_id, strict_auxiliary=True, validate_auxiliary=full_auxiliary)
    facts, allowed = group(snapshot)
    group_rights = captured[0]
    auxiliary(user_results[0], snapshot, user, self_facts, group_rights)
    ordinary = (user.facts[0] != owner and not any(user.facts[-1][:4]) and bool(user.label and user.label.strip()))
    user = replace(user, ordinary=ordinary)
    own = await targeted(guard, snapshot, tl.InputPeerUser(owner, self_hash), user, self_facts, group_rights)
    authority, self_values, self_mask, can_admin = self_role(own, snapshot, owner, group_rights)
    row = await targeted(guard, snapshot, tl.InputPeerUser(user.facts[0], user.peer.access_hash),
                         user, self_facts, group_rights, allow_absent=True)
    state, target, values, mask = ("unavailable", None, None, None) if row is None else participant(row, user.facts[0])
    rank = getattr(row, "rank", None)
    profile = state == "member" or (state == "admin" and supported(values, mask)
        and (snapshot.raw_entity.forum is True or not dict(zip(wire.ADMIN_FIELDS, values))["manage_topics"])
        and row.is_self is False and row.inviter_id is None and row.can_edit is True)
    creator = snapshot.raw_entity.creator is True
    delegated = creator or mask is None and state == "member" or mask is not None and self_mask is not None and mask & ~self_mask == 0
    # Group admin rights themselves also need genuine receive provenance.
    known_group = group_rights is None or group_rights[1] is not None
    eligible = bool(allowed and can_admin and ordinary and profile and delegated and known_group)
    grantable = None
    if allowed and can_admin and ordinary and known_group:
        own_values = dict(zip(wire.ADMIN_FIELDS, self_values))
        grantable = tuple((creator or own_values[key]) and (key != "manage_topics" or snapshot.raw_entity.forum is True) for key in KEYS)
    await guard.identity()
    return Pair(snapshot, facts, group_rights, user, self_facts, authority, self_mask, state,
                target, values, mask, rank, grantable, eligible)


def view(original, p, can_set=False):
    profile = (original.state == "admin" and supported(original.values, original.mask)
        and (original.metadata.raw_entity.forum is True
             or not dict(zip(wire.ADMIN_FIELDS, original.values))["manage_topics"]))
    return dto.MembersPreviewAdminResult(chat_id=p.chat_id, user_id=p.user_id, title=original.metadata.title,
        user_label=original.user.label, kind="supergroup", state=original.state,
        rights=projection(original.values) if profile else None,
        grantable=dto.AdminRights(**dict(zip(KEYS, original.grantable))) if can_set else None,
        rank=original.rank, can_set=can_set, can_demote=can_set and profile and original.rank is None)


async def preview(guard, p):
    require(guard.plugin)
    try:
        original = await fresh(guard, p)
    except rpc.NotSupported:
        guard.check()
        return dto.MembersPreviewAdminResult(chat_id=p.chat_id, user_id=p.user_id, title=None, user_label=None,
            kind=None, state="unavailable", rights=None, grantable=None, rank=None, can_set=False, can_demote=False)
    can_set = (original.eligible and pairs.proof_count(guard.plugin) < 64 and monotonic() < guard.state["started"] + 60)
    if can_set:
        guard.state["member_admin_issue"] = original
    return view(original, p, can_set)


def publish_preview(guard, result):
    original = guard.state.get("member_admin_issue")
    expires = guard.state["started"] + 60
    if original is None:
        return result
    guard.check()
    if pairs.proof_count(guard.plugin) >= 64 or monotonic() >= expires:
        return replace(result, grantable=None, can_set=False, can_demote=False)
    guard.work["member_admin_view"] = {"snapshot": original, "me": guard.work["me"],
        "self_key": guard.work["self_key"], "expires": expires}
    return result


def expected_rights(original, p):
    if not p.admin:
        if original.state != "admin" or original.rank is not None:
            raise rpc.Forbidden()
        return {key: False for key in wire.ADMIN_FIELDS}
    patch = p.rights
    if original.state == "member":
        if set(patch) != {*KEYS, "other"} or patch["other"] is not True:
            raise rpc.InvalidParams(field="rights")
        expected = {key: patch.get(key, False) for key in wire.ADMIN_FIELDS}
    elif original.state == "admin":
        if not 1 <= len(patch) <= 8 or not set(patch) <= set(KEYS):
            raise rpc.InvalidParams(field="rights")
        expected = dict(zip(wire.ADMIN_FIELDS, original.values))
        if all(expected[key] is value for key, value in patch.items()):
            raise rpc.InvalidParams("Choose at least one changed administrator privilege.", field="rights")
        expected.update(patch)
    else:
        raise rpc.Forbidden()
    ceiling = dict(zip(KEYS, original.grantable))
    if any(expected[key] and not ceiling[key] for key in KEYS):
        raise rpc.Forbidden()
    mask = sum(1 << wire.ADMIN_FIELDS[key] for key, value in expected.items() if value)
    if original.metadata.raw_entity.creator is not True and mask & ~original.self_mask:
        raise rpc.Forbidden()
    return expected


def ack(reply, original, expected):
    if type(reply) not in (tl.Updates, tl.UpdatesCombined):
        raise meta.fail()
    updates = meta.vector(reply.updates, 512)
    ban.date(reply.date)
    meta.number(reply.seq)
    if type(reply) is tl.UpdatesCombined and meta.number(reply.seq_start) > reply.seq:
        raise meta.fail()
    auxiliary(reply, original.metadata, original.user, original.self_facts, original.group_rights)
    meta.envelope(reply)
    chosen, owner = original.user.facts[0], original.self_facts[0]
    channel, witness = original.metadata.peer.channel_id, None
    expected_values = tuple(expected.values())
    expected_mask = sum(1 << wire.ADMIN_FIELDS[key] for key, value in expected.items() if value)
    for update in updates:
        meta.family(update, tl.UpdateChannelParticipant)
        if type(update) is tl.UpdateChannelParticipant:
            for key in ("channel_id", "user_id", "actor_id"):
                meta.number(getattr(update, key), minimum=1, bits=64)
            ban.date(update.date)
            meta.number(update.qts)
            pairs.strict_flag(update.via_chatlist)
            if update.channel_id != channel or update.user_id != chosen:
                for row in (update.prev_participant, update.new_participant):
                    if row is not None:
                        participant(row, update.user_id)
                continue
            if (witness is not None or update.actor_id != owner or update.via_chatlist is not False
                    or update.invite is not None or participant(update.prev_participant, chosen)[1] != original.target):
                raise meta.fail()
            state, facts, values, mask = participant(update.new_participant, chosen)
            if expected_mask == 0:
                if state != "member":
                    raise meta.fail()
            elif (state != "admin" or values != expected_values or mask != expected_mask
                    or facts[3] is not None or facts[5] is not True or facts[6] is not False):
                raise meta.fail()
            elif original.state == "member":
                if facts[4] != owner or facts[9] is not None:
                    raise meta.fail()
            elif (facts[:7] != original.target[:7] or facts[9] != original.rank):
                raise meta.fail()
            witness = facts
        elif type(update) in (tl.UpdateNewMessage, tl.UpdateNewChannelMessage):
            message = update.message
            if type(message) not in (tl.Message, tl.MessageService, tl.MessageEmpty):
                raise meta.fail()
            # Service effects are never confirmation. Membership service
            # messages contradict this narrow administration-only operation.
            destination = getattr(message, "peer_id", None)
            if destination is not None and peer_id(destination) == peer_id(original.metadata.peer) and type(message) is tl.MessageService:
                raise meta.fail()
        elif (type(update) in (tl.UpdatePeerHistoryTTL, tl.UpdatePeerSettings)
              and peer_id(update.peer) == peer_id(original.metadata.peer)):
            raise meta.fail()
        elif (type(update) is tl.UpdateNotifySettings and type(update.peer) is tl.NotifyPeer
              and peer_id(update.peer.peer) == peer_id(original.metadata.peer)):
            raise meta.fail()
        elif ((type(update) is tl.UpdateChatDefaultBannedRights and peer_id(update.peer) == peer_id(original.metadata.peer))
              or (type(update) in (tl.UpdateChannel, tl.UpdateDeleteChannelMessages) and update.channel_id == channel)):
            raise meta.fail()
    if witness is None:
        raise meta.fail()
    return witness


DENIAL_NAMES = ("ChatAdminRequiredError", "ChatWriteForbiddenError", "ChannelPrivateError", "ChannelInvalidError",
    "ChatIdInvalidError", "UserIdInvalidError", "InputUserDeactivatedError", "UserDeletedError", "PeerIdInvalidError",
    "UserAdminInvalidError", "AdminRankInvalidError", "AdminRankEmojiNotAllowedError", "RightForbiddenError",
    "AdminsTooMuchError", "FreshChangeAdminsForbiddenError", "UserCreatorError", "UserNotParticipantError",
    "ChatNotModifiedError", "NotModifiedError", "ChatAdminInviteRequiredError", "ChannelMonoforumUnsupportedError",
    "BotsTooMuchError", "BotChannelsNaError", "BotGroupsBlockedError", "MsgIdInvalidError", "UsersTooMuchError",
    "UserBlockedError", "UserChannelsTooMuchError", "UserKickedError", "UserNotMutualContactError",
    "UserPrivacyRestrictedError", "UserRestrictedError", "UserBannedInChannelError")
DENIALS = tuple(getattr(tg, name) for name in DENIAL_NAMES if hasattr(tg, name))


async def execute(guard, p):
    require(guard.plugin)
    saved = guard.state["member_admin_view"]
    if (saved is None or saved["expires"] <= monotonic() or saved["me"] != guard.work["me"]
            or saved["self_key"] != guard.work["self_key"]):
        raise rpc.Unavailable("Check this original group member again before acting.")
    original = saved["snapshot"]
    if (peer_id(original.metadata.peer) != p.chat_id or original.user.facts[0] != pairs.user_id(p.user_id)
            or not original.eligible):
        raise rpc.Forbidden()
    expected = expected_rights(original, p)
    current = await fresh(guard, p)
    if current.fingerprint != original.fingerprint:
        raise rpc.Unavailable("The reviewed member, group or administrator changed. Check again.")
    request = functions.channels.EditAdminRequest(channel=utils.get_input_channel(original.metadata.peer),
        user_id=tl.InputUser(original.user.facts[0], original.user.peer.access_hash),
        admin_rights=tl.ChatAdminRights(**expected), rank=None)
    await guard.identity()
    guard.check()
    guard.state["dispatched"] = True
    try:
        reply = await guard(request)
    except tg.RPCError as exc:
        if exc.request is request and type(exc) in DENIALS:
            guard.state["rejected"] = True
            raise rpc.Forbidden("Telegram refused this administrator change.") from None
        raise
    transition = ack(reply, original, expected)
    guard.state["acknowledged"] = True
    after = await fresh(guard, p, readback=True)
    if after.counterpart != original.counterpart or after.target != transition:
        raise meta.fail()
    guard.check()
    return {}
