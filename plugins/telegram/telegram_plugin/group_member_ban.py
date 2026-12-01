"""One original ordinary-member permanent view ban or pure-ban removal.

The shared settings Guard owns actual admission and settlement. No update ingest,
cache adoption, invitation, repair, fallback or second mutation is performed.
"""
from dataclasses import dataclass, replace
from datetime import UTC, datetime, timedelta
from time import monotonic

from contact_hub_sdk import current_request, errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from telethon import errors as tg, functions, types as tl, utils

from . import group_metadata as meta, group_member_invite as pairs, group_permissions as permissions, permissions_wire as wire
from .mapping import identifier, peer_id

PREVIEW = "members.preview_ban"
METHOD = "members.ban"
CAPS = ("members", "members.ban", "members.ban.preview")
EPOCH = datetime(1970, 1, 1, tzinfo=UTC)
USER_FLAGS = (
    'is_self', 'contact', 'mutual_contact', 'deleted', 'bot',
    'bot_chat_history', 'bot_nochats', 'verified', 'restricted', 'min',
    'bot_inline_geo', 'support', 'scam', 'apply_min_photo', 'fake',
    'bot_attach_menu', 'premium', 'attach_menu_enabled', 'bot_can_edit', 'close_friend',
    'stories_hidden', 'stories_unavailable', 'contact_require_premium', 'bot_business', 'bot_has_main_app',
    'bot_forum_view', 'bot_forum_can_manage_topics', 'bot_can_manage_bots', 'bot_guestchat', 'bot_guard',
    'bot_forum_sidebar',
)


def version_supported(plugin):
    return (pairs.version_supported(plugin) and plugin.core_api_version[1] >= 5
            and all(name in METHODS and name in plugin._handlers for name in (PREVIEW, METHOD)))


def require(plugin):
    if not version_supported(plugin):
        raise rpc.NotSupported("This member action requires API 1.5.", capability="members.ban.preview")
    for key in CAPS:
        if plugin.capabilities.get(key) is not True:
            raise rpc.NotSupported(capability=key)


def validate(p, method):
    required = {"account_id", "chat_id", "user_id"}
    if method == METHOD:
        required.add("banned")
    allowed = required | ({"until"} if method == METHOD else set())
    context = current_request()
    raw = context.raw_params if context is not None else None
    if context is not None and (type(raw) is not dict or not required <= set(raw) <= allowed):
        raise rpc.InvalidParams()
    expected = dto.MembersPreviewBanParams if method == PREVIEW else dto.MembersBanParams
    if type(p) is not expected and (not hasattr(p, "__dict__") or not required <= set(vars(p)) <= allowed):
        raise rpc.InvalidParams()
    if type(p.account_id) is not str or not p.account_id:
        raise rpc.InvalidParams(field="account_id")
    identifier(p.chat_id, "chat_id", peer=True)
    pairs.user_id(p.user_id)
    if method == METHOD and (type(p.banned) is not bool or getattr(p, "until", None) is not None):
        raise rpc.InvalidParams()
    if context is not None:
        if any(type(raw[key]) is not str or raw[key] != getattr(p, key) for key in ("account_id", "chat_id", "user_id")):
            raise rpc.InvalidParams()
        if method == METHOD and (type(raw["banned"]) is not bool or raw["banned"] is not p.banned or raw.get("until") is not None):
            raise rpc.InvalidParams()


def identity(user, chosen, access_hash=None):
    facts, _ = pairs.user_facts(user, chosen, access_hash)
    flags = tuple(pairs.strict_flag(getattr(user, key)) for key in USER_FLAGS)
    names = []
    if user.usernames is not None:
        for name in meta.vector(user.usernames, 256):
            if type(name) is not tl.Username:
                raise meta.fail()
            names.append((pairs.safe_text(name.username), pairs.strict_flag(name.active), pairs.strict_flag(name.editable)))
    return (*facts[:-1], (flags, None if user.usernames is None else tuple(names)), facts[-1])


def date(value):
    if (type(value) is not datetime or value.utcoffset() != timedelta(0)
            or value.microsecond or not 0 <= value.timestamp() < 2**31):
        raise meta.fail()
    return value


def admin(value):
    if type(value) is not tl.ChatAdminRights:
        raise meta.fail()
    return tuple((key, pairs.strict_flag(flag)) for key, flag in value.to_dict().items() if key != "_")


def participant(row, chosen):
    # Validate all native counterparts before classifying a supported state.
    pairs.participant(row, chosen)
    if type(row) is tl.ChannelParticipant:
        date(row.date)
        if row.subscription_until_date is not None:
            date(row.subscription_until_date)
        rank = getattr(row, "rank", None)
        return ("member" if rank is None and row.subscription_until_date is None else "unavailable",
                (type(row), chosen, row.date, rank, row.subscription_until_date))
    if type(row) is tl.ChannelParticipantBanned:
        date(row.date); date(row.banned_rights.until_date)
        meta.number(row.kicked_by, minimum=1, bits=64)
        values = tuple(pairs.strict_flag(getattr(row.banned_rights, key)) for key in wire.FIELDS)
        evidence = wire.evidence(row.banned_rights)
        facts = (type(row), chosen, row.left, row.kicked_by, row.date, row.rank, values, evidence)
        state = ("permanently_banned" if row.left is True and row.rank is None and evidence == (1, 0) else "unavailable")
        return state, facts
    if type(row) is tl.ChannelParticipantLeft:
        return "left", (type(row), chosen)
    # Admin/self/creator observations never authorize this editor.
    if hasattr(row, "date"):
        date(row.date)
    return "unavailable", (type(row), bytes(row))


def self_role(row, snapshot, owner):
    pairs.participant(row, owner)
    raw = snapshot.raw_entity
    if type(row) is tl.ChannelParticipantCreator:
        rights = admin(row.admin_rights)
        facts = (type(row), owner, rights, row.rank)
        allowed = raw.creator is True and (raw.admin_rights is None or admin(raw.admin_rights) == rights)
    elif type(row) is tl.ChannelParticipantAdmin:
        date(row.date)
        rights = admin(row.admin_rights)
        facts = (type(row), owner, row.date, row.inviter_id, row.promoted_by, row.can_edit, row.is_self, rights, row.rank)
        allowed = (raw.creator is False and row.is_self is True and raw.admin_rights is not None
                   and admin(raw.admin_rights) == rights and row.admin_rights.ban_users is True)
    else:
        _, facts = participant(row, owner)
        allowed = False
    return facts, bool(allowed and raw.banned_rights is None)


def auxiliary(result, snapshot, user, self_facts):
    # Refuse unsupported peers before the shared invite validator reaches its
    # narrower permission classifier. Supported peers retain every comparison.
    group(snapshot)
    users = pairs.auxiliary(result.chats, result.users)
    for row in result.chats:
        if peer_id(row) == peer_id(snapshot.peer):
            pairs.auxiliary_group(row, snapshot)
            if group(replace(snapshot, raw_entity=row))[0] != group(snapshot)[0]:
                raise meta.fail()
    for uid, facts in ((user.facts[0], user.facts), (self_facts[0], self_facts)):
        if uid in users and identity(users[uid], uid, facts[1]) != facts:
            raise meta.fail()
    return users


async def targeted(guard, snapshot, peer, user, self_facts, *, allow_absent=False):
    request = functions.channels.GetParticipantRequest(utils.get_input_channel(snapshot.peer), peer)
    try:
        result = await guard(request)
    except tg.UserNotParticipantError as exc:
        if type(exc) is tg.UserNotParticipantError and exc.request is request and allow_absent:
            return None
        raise
    if type(result) is not tl.channels.ChannelParticipant:
        raise meta.fail()
    auxiliary(result, snapshot, user, self_facts)
    meta.envelope(result)
    return result.participant


def group(snapshot):
    raw, full = snapshot.raw_entity, snapshot.raw_full
    if snapshot.kind != "supergroup" or type(raw) is not tl.Channel or type(full) is not tl.ChannelFull:
        raise rpc.NotSupported(capability="members.ban")
    pairs.hash_value(snapshot.peer.access_hash)
    for key in ("creator", "left", "min", "megagroup", "broadcast", "forum", "has_link", "gigagroup", "monoforum", "join_request", "slowmode_enabled"):
        pairs.strict_flag(getattr(raw, key))
    for key in ("linked_monoforum_id", "linked_community_id"):
        value = getattr(raw, key)
        if value is not None:
            meta.number(value, minimum=1, bits=64)
            raise rpc.NotSupported(capability="members.ban")
    classification, private = permissions.classification(snapshot)
    # No join-request RPC or absence inference from omitted request counters.
    pending = full.requests_pending
    if pending is not None:
        meta.number(pending)
    if raw.admin_rights is not None:
        admin(raw.admin_rights)
    defaults, known = pairs.default_rights(snapshot)
    if raw.default_banned_rights is not None:
        date(raw.default_banned_rights.until_date)
    if raw.banned_rights is not None:
        # A current-self restriction cannot become action authority. The parent
        # decoder has already validated its structure, but it is never normalized.
        known = False
    title = pairs.safe_text(snapshot.title)
    facts = (snapshot.fingerprint, classification, defaults, pairs.links.settings(snapshot), raw.join_request)
    allowed = (private and raw.megagroup is True and raw.broadcast is False and not raw.gigagroup
               and not raw.monoforum and not raw.join_request and not pending and known and bool(title.strip()))
    return facts, allowed


@dataclass(frozen=True, repr=False)
class Pair:
    metadata: meta.Snapshot
    group: tuple
    user: pairs.User
    self_facts: tuple
    self_role: tuple
    state: str
    target: tuple | None
    eligible: bool

    @property
    def counterpart(self):
        return self.group, self.user.fingerprint, self.self_facts, self.self_role, self.eligible

    @property
    def fingerprint(self):
        return self.counterpart, self.state, self.target


async def fresh(guard, p, *, readback=False):
    await guard.identity()
    owner, self_hash = guard.work["self_key"]
    pairs.hash_value(self_hash)
    self_facts = identity(guard.state["self"], owner, self_hash)
    if guard.state["self"].bot:
        raise rpc.AuthRequired()
    if guard.state.get("ban_self_facts", self_facts) != self_facts:
        raise meta.fail()
    guard.state["ban_self_facts"] = self_facts
    channel_id, peer_type = utils.resolve_id(identifier(p.chat_id, "chat_id", peer=True))
    if peer_type is not tl.PeerChannel:
        raise rpc.NotSupported(capability="members.ban")
    peer = await guard.get_input_entity(tl.PeerChannel(channel_id))
    if (type(peer) is not tl.InputPeerChannel or type(peer.channel_id) is not int
            or peer.channel_id != channel_id or peer_id(peer) != p.chat_id):
        raise meta.fail()
    pairs.hash_value(peer.access_hash)
    user_results = []
    user = await pairs.fresh_user(guard, pairs.user_id(p.user_id), validate_auxiliary=user_results.append)
    selected = next(row for row in user_results[0].users if row.id == user.facts[0])
    user = replace(user, facts=identity(selected, user.facts[0], user.peer.access_hash))
    snapshot = await meta.observe(guard, peer, p.chat_id, strict_auxiliary=True,
        validate_auxiliary=lambda result, observed: auxiliary(result, observed, user, self_facts))
    facts, allowed = group(snapshot)
    auxiliary(user_results[0], snapshot, user, self_facts)
    # Group selection requires an ordinary complete user, without a contact or
    # privacy-status prerequisite. Those observed fields still remain compared.
    ordinary = (user.facts[0] != owner and not any(user.facts[-1][:4]) and bool(user.label and user.label.strip()))
    user = replace(user, ordinary=ordinary)
    own = await targeted(guard, snapshot, tl.InputPeerUser(owner, self_hash), user, self_facts)
    authority, can_ban = self_role(own, snapshot, owner)
    row = await targeted(guard, snapshot, tl.InputPeerUser(user.facts[0], user.peer.access_hash), user, self_facts,
                         allow_absent=True)
    state, target = ("absent", None) if row is None else participant(row, user.facts[0])
    await guard.identity()
    if identity(guard.state["self"], owner, self_hash) != self_facts:
        raise meta.fail()
    return Pair(snapshot, facts, user, self_facts, authority, state, target, bool(allowed and can_ban and ordinary))


async def preview(guard, p):
    require(guard.plugin)
    try:
        original = await fresh(guard, p)
    except rpc.NotSupported:
        guard.check()
        return dto.MembersPreviewBanResult(chat_id=p.chat_id, user_id=p.user_id, title=None, user_label=None,
                                          kind=None, state="unavailable", can_set=False)
    state = original.state if original.state in ("member", "permanently_banned") else "unavailable"
    can_set = (state != "unavailable" and original.eligible and pairs.proof_count(guard.plugin) < 64
               and monotonic() < guard.state["started"] + 60)
    if can_set:
        guard.state["member_ban_issue"] = original
    return dto.MembersPreviewBanResult(chat_id=p.chat_id, user_id=p.user_id, title=original.metadata.title,
        user_label=original.user.label, kind="supergroup", state=state, can_set=can_set)


def publish_preview(guard, result):
    original = guard.state.get("member_ban_issue")
    expires = guard.state["started"] + 60
    if original is None:
        return result
    guard.check()
    if pairs.proof_count(guard.plugin) >= 64 or monotonic() >= expires:
        return replace(result, can_set=False)
    guard.work["member_ban_view"] = {"snapshot": original, "me": guard.work["me"],
        "self_key": guard.work["self_key"], "expires": expires}
    return result


def ack(reply, original, banned):
    if type(reply) not in (tl.Updates, tl.UpdatesCombined):
        raise meta.fail()
    updates = meta.vector(reply.updates, 512)
    date(reply.date); meta.number(reply.seq)
    if type(reply) is tl.UpdatesCombined and meta.number(reply.seq_start) > reply.seq:
        raise meta.fail()
    auxiliary(reply, original.metadata, original.user, original.self_facts)
    meta.envelope(reply)
    chosen, owner = original.user.facts[0], original.self_facts[0]
    channel = original.metadata.peer.channel_id
    witness, messages = None, set()
    for update in updates:
        meta.family(update, tl.UpdateChannelParticipant)
        if type(update) is tl.UpdateChannelParticipant:
            for key in ("channel_id", "user_id", "actor_id"):
                meta.number(getattr(update, key), minimum=1, bits=64)
            date(update.date); meta.number(update.qts); pairs.strict_flag(update.via_chatlist)
            if update.channel_id != channel or update.user_id != chosen:
                for row in (update.prev_participant, update.new_participant):
                    if row is not None:
                        participant(row, update.user_id)
                continue
            if (witness is not None or update.actor_id != owner or update.via_chatlist is not False
                    or update.invite is not None or participant(update.prev_participant, chosen)[1] != original.target):
                raise meta.fail()
            state, facts = participant(update.new_participant, chosen)
            if banned:
                if state != "permanently_banned" or update.new_participant.kicked_by != owner:
                    raise meta.fail()
            elif state != "left":
                raise meta.fail()
            witness = facts
        elif type(update) in (tl.UpdateNewMessage, tl.UpdateNewChannelMessage):
            message = update.message
            if type(message) not in (tl.Message, tl.MessageService, tl.MessageEmpty):
                raise meta.fail()
            destination = getattr(message, "peer_id", None)
            if destination is None or peer_id(destination) != peer_id(original.metadata.peer):
                continue
            action = getattr(message, "action", None)
            if type(message) is not tl.MessageService:
                continue
            if (not banned or type(update) is not tl.UpdateNewChannelMessage or type(action) is not tl.MessageActionChatDeleteUser
                    or type(destination) is not tl.PeerChannel or type(message.from_id) is not tl.PeerUser
                    or meta.number(action.user_id, minimum=1, bits=64) != chosen or message.from_id.user_id != owner
                    or message.reply_to is not None or message.saved_peer_id is not None or message.out is not True):
                raise meta.fail()
            mid = meta.number(message.id, minimum=1)
            if mid in messages:
                raise meta.fail()
            messages.add(mid)
            date(message.date); meta.number(update.pts); meta.number(update.pts_count)
            for key in ("out", "mentioned", "media_unread", "reactions_are_possible", "silent", "post", "legacy"):
                pairs.strict_flag(getattr(message, key))
            if message.ttl_period is not None:
                meta.number(message.ttl_period)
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
    "UserAdminInvalidError", "BannedRightsInvalidError", "UserNotParticipantError", "UserAlreadyParticipantError",
    "UserBannedInChannelError", "ChatNotModifiedError", "NotModifiedError")
DENIALS = tuple(getattr(tg, name) for name in DENIAL_NAMES if hasattr(tg, name))


async def execute(guard, p):
    require(guard.plugin)
    view = guard.state["member_ban_view"]
    if (view is None or view["expires"] <= monotonic() or view["me"] != guard.work["me"]
            or view["self_key"] != guard.work["self_key"]):
        raise rpc.Unavailable("Check this original group member again before acting.")
    original = view["snapshot"]
    expected = "member" if p.banned else "permanently_banned"
    if (peer_id(original.metadata.peer) != p.chat_id or original.user.facts[0] != pairs.user_id(p.user_id)
            or not original.eligible or original.state != expected):
        raise rpc.Forbidden()
    current = await fresh(guard, p)
    if current.fingerprint != original.fingerprint:
        raise rpc.Unavailable("The reviewed member, group or administrator changed. Check again.")
    rights = tl.ChatBannedRights(until_date=EPOCH, **{key: p.banned if key == "view_messages" else False for key in wire.FIELDS})
    request = functions.channels.EditBannedRequest(channel=utils.get_input_channel(original.metadata.peer),
        participant=tl.InputPeerUser(original.user.facts[0], original.user.peer.access_hash), banned_rights=rights)
    await guard.identity()
    guard.check()
    guard.state["dispatched"] = True
    try:
        reply = await guard(request)
    except tg.RPCError as exc:
        if exc.request is request and type(exc) in DENIALS:
            guard.state["rejected"] = True
            raise rpc.Forbidden("Telegram refused this member action.") from None
        raise
    transition = ack(reply, original, p.banned)
    guard.state["acknowledged"] = True
    after = await fresh(guard, p, readback=True)
    confirmed = (after.state == "permanently_banned" and after.target == transition) if p.banned else after.state in ("left", "absent")
    if after.counterpart != original.counterpart or not confirmed:
        raise meta.fail()
    guard.check()
    return {}
