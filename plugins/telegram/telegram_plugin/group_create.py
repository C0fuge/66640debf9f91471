"""One original account/contact/title review and one raw basic-group creation.

Private full/hash facts never leave Native. No update ingestion, retry, repair,
source callback or existing group authority participates in this operation.
"""
import asyncio
import copy
import secrets
from dataclasses import dataclass
from time import monotonic

from contact_hub_sdk import Account, current_request, errors as rpc, types as dto
from contact_hub_sdk.group_create import declarations_supported, validate_wire
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.transport import RequestContext
from telethon import errors as tg, functions, types as tl, utils

from . import group_create_wire as wire, raw_transport, group_metadata as meta
from . import group_member_invite as pairs, group_member_ban as ban, group_member_admin as admin, permissions_wire
from .mapping import peer_id

PREVIEW, METHOD = wire.PREVIEW, wire.METHOD
FAMILY = "create_view"
CAPS = ("contacts.list", "chat.get", "group.create", "group.create.preview")
REFUSAL_MESSAGE = "The group was not created."


def methods(plugin):
    return tuple((name, METHODS.get(name), plugin._handlers.get(name),
        getattr(getattr(plugin, plugin._handlers.get(name, ""), None), "__func__", None))
        for name in ("contacts.list", "chats.get", PREVIEW, METHOD))


def initialize(plugin, params):
    """Record only the SDK's actual original initialize request interval."""
    ctx = current_request()
    plugin._create_initialize = None
    conn = plugin._conn
    if (type(ctx) is RequestContext and ctx.method == "initialize" and ctx.conn is conn
            and type(ctx.id) is int and 0 < ctx.id < 2**63 and not ctx.cancelled
            and conn is not None and not conn.closed and not conn._done_reading
            and conn._inflight.get(ctx.id, (None, None))[1] is ctx
            and type(params) is dto.InitializeParams and plugin.init_params is params
            and type(plugin.manifest) is dto.Manifest):
        plugin._create_initialize = (params, conn, plugin.api_version, plugin.version,
            params.api_version, plugin.core_api_version, plugin.manifest,
            (plugin.manifest.id, plugin.manifest.api_version, plugin.manifest.version))


def supported(plugin, *, advertising=False):
    init = plugin.init_params
    caps = dict(plugin.capabilities)
    if advertising:
        caps.update({"group.create": True, "group.create.preview": True})
    boundary = getattr(plugin, "_create_boundary", None)
    declarations = methods(plugin)
    negotiated = getattr(plugin, "_create_initialize", None)
    expected = {"contacts.list": ("contacts.list", 60), "chats.get": ("chat.get", 60),
                PREVIEW: ("group.create.preview", 60), METHOD: ("group.create", 60)}
    return (type(negotiated) is tuple and len(negotiated) == 8
        and negotiated[0] is init and negotiated[1] is plugin._conn
        and negotiated[2:6] == (plugin.api_version, plugin.version, getattr(init, "api_version", None), plugin.core_api_version)
        and type(plugin.manifest) is dto.Manifest and negotiated[6] is plugin.manifest
        and negotiated[7] == (plugin.manifest.id, plugin.manifest.api_version, plugin.manifest.version)
        and plugin.manifest.api_version == plugin.api_version
        and type(plugin.version) is str and plugin.version == plugin.manifest.version
        and type(init) is dto.InitializeParams and pairs.version_supported(plugin)
        and plugin.core_api_version[1] >= 9
        and declarations_supported(init.api_version, plugin.api_version, caps, plugin._handlers)
        and type(boundary) is wire.Boundary and boundary.conn is plugin._conn and boundary.live()
        and all(info is not None and info.name == name and info.direction == "core_to_plugin"
            and info.capability == expected[name][0] and info.timeout_seconds == expected[name][1]
            and info.progress is False and handler is not None and implementation is not None
            and getattr(implementation, "__ch_method__", None) == name
            for name, info, handler, implementation in declarations)
        and wire.pinned())


def require(plugin):
    if not supported(plugin):
        raise rpc.NotSupported("Original group creation requires API 1.9.")


def original_parent(plugin, account, method):
    ctx = current_request()
    conn = plugin._conn
    if (type(account) is not Account or account.plugin is not plugin
            or type(account.params) is not dto.AccountStartParams or account.params.account_id != account.id
            or type(ctx) is not RequestContext or ctx.conn is not conn or ctx.method != method
            or type(ctx.id) is not int or not 0 < ctx.id < 2**63 or ctx.account is not account
            or conn is None or conn.closed or conn._done_reading or ctx.cancelled
            or conn._inflight.get(ctx.id, (None, None))[1] is not ctx):
        raise rpc.Unavailable("The original creation request is unavailable.")
    return ctx


def cap_facts(value):
    if type(value) is dict:
        return (dict, tuple((key, cap_facts(item)) for key, item in sorted(value.items())))
    if type(value) is list:
        return (list, tuple(cap_facts(item) for item in value))
    return type(value), value


def method_facts(plugin):
    return tuple((id(info), None if info is None else (info.name, info.direction, info.capability,
        info.timeout_seconds, info.progress, info.params, info.result), handler, implementation)
        for name, info, handler, implementation in methods(plugin))


def transport_refs(client):
    sender = getattr(client, "_sender", None)
    connection = getattr(sender, "_connection", None)
    return (connection, getattr(connection, "_reader", None), getattr(connection, "_writer", None),
        getattr(connection, "_send_task", None), getattr(connection, "_recv_task", None),
        getattr(sender, "_send_loop_handle", None), getattr(sender, "_recv_loop_handle", None),
        getattr(sender, "_state", None), getattr(sender, "_send_queue", None),
        getattr(client, "session", None), getattr(client, "_mb_entity_cache", None))


def account_facts(account):
    return (account.id, account.state_dir, account.cache_dir, account.ghost, account.data.get("path"))


def capture(plugin, account, client, work, method):
    require(plugin)
    return {"parent": original_parent(plugin, account, method), "sender": getattr(client, "_sender", None),
        "methods": method_facts(plugin), "handshake": admin.handshake(plugin), "conn": plugin._conn,
        "lock": account.data.get("sync_lock"), "self_key": copy.deepcopy(account.data.get("chat_settings_self_key")),
        "account_data": account.data, "client": client, "work": work, "caps": plugin.capabilities,
        "cap_values": cap_facts(plugin.capabilities), "init": plugin.init_params,
        "boundary": plugin._create_boundary, "transport": transport_refs(client),
        "account_params": account.params, "account_facts": account_facts(account)}


def same_interval(left, right):
    identity = ("sender", "conn", "lock", "account_data", "client", "work", "caps", "init", "boundary")
    return (all(left[key] is right[key] for key in identity)
        and left["methods"] == right["methods"] and left["handshake"] == right["handshake"]
        and left["self_key"] == right["self_key"] and left["cap_values"] == right["cap_values"]
        and left["account_params"] is right["account_params"] and left["account_facts"] == right["account_facts"]
        and all(a is b for a, b in zip(left["transport"], right["transport"])))


def check(guard):
    owner = guard.state["create_owner"]
    ctx = owner["parent"]
    sender = owner["sender"]
    current_transport = transport_refs(guard.client)
    if (not supported(guard.plugin) or guard.account.running is not True
            or guard.account.data.get("chat_settings_ready") is not True
            or type(owner["lock"]) is not asyncio.Lock or guard.plugin._conn is not owner["conn"]
            or guard.plugin._create_boundary is not owner["boundary"]
            or guard.plugin.init_params is not owner["init"]
            or guard.plugin.capabilities is not owner["caps"]
            or cap_facts(guard.plugin.capabilities) != owner["cap_values"]
            or method_facts(guard.plugin) != owner["methods"] or admin.handshake(guard.plugin) != owner["handshake"]
            or guard.account.data is not owner["account_data"]
            or guard.account.params is not owner["account_params"] or account_facts(guard.account) != owner["account_facts"]
            or any(value is None for value in owner["transport"])
            or any(a is not b for a, b in zip(current_transport, owner["transport"]))
            or getattr(sender, "_user_connected", None) is not True
            or getattr(sender, "_reconnecting", None) is not False
            or getattr(owner["transport"][0], "_connected", None) is not True
            or guard.account.data.get("sync_lock") is not owner["lock"]
            or guard.account.data.get("chat_settings_self_key") != owner["self_key"]
            or guard.client is not owner["client"] or guard.work is not owner["work"]
            or getattr(guard.client, "_sender", None) is not sender or type(sender) is not raw_transport.MTProtoSender
            or getattr(sender.send, "__func__", None) is not raw_transport.SEND
            or (guard.client._request_retries, guard.client._connection_retries,
                guard.client._auto_reconnect, guard.client.flood_sleep_threshold) != (0, 0, False, 0)
            or type(guard.client._request_retries) is not int or type(guard.client._connection_retries) is not int
            or guard.client._auto_reconnect is not False or type(guard.client.flood_sleep_threshold) is not int
            or ctx.conn is not owner["conn"] or ctx.account is not guard.account or ctx.cancelled
            or ctx.conn.closed or ctx.conn._done_reading
            or ctx.conn._inflight.get(ctx.id, (None, None))[1] is not ctx):
        guard.work[FAMILY] = None
        raise rpc.Unavailable("The original creation interval is unavailable.")
    key = owner["self_key"]
    if (type(key) is not tuple or len(key) != 2 or type(key[0]) is not int or not 0 < key[0] < 2**63
            or type(key[1]) is not int or not -(2**63) <= key[1] < 2**63 or key[1] == 0):
        raise rpc.AuthRequired()


async def cached_user(guard, chosen):
    guard.check()
    cached = guard.client._mb_entity_cache.get(chosen)
    if cached is not None:
        peer = cached._as_input_peer()
    else:
        try:
            peer = await raw_transport.settle(utils.maybe_async(guard.client.session.get_input_entity(tl.PeerUser(chosen))), guard.state)
        except ValueError:
            raise rpc.Unavailable("The selected original contact is not cached.") from None
    guard.check()
    if type(peer) not in (tl.InputPeerUser, tl.InputUser) or type(peer.user_id) is not int or peer.user_id != chosen:
        raise meta.fail()
    return tl.InputUser(chosen, pairs.hash_value(peer.access_hash))


@dataclass(frozen=True, repr=False)
class Facts:
    self_facts: tuple
    user: pairs.User
    ttl: int

    @property
    def fingerprint(self):
        return self.self_facts, self.user.fingerprint, self.ttl


def identity(user, chosen, access_hash=None):
    facts = ban.identity(user, chosen, access_hash)
    texts = [user.first_name, user.last_name, user.username]
    if user.usernames is not None:
        texts.extend(row.username for row in user.usernames)
    for value in texts:
        if value is not None and value != "":
            try:
                validate_wire("GroupPreviewCreateResult", {"title": "Observation", "user_id": "1",
                    "user_label": value, "kind": None, "auto_delete_seconds": None, "can_create": False})
            except ValueError:
                raise meta.fail() from None
    return facts


def auxiliary_users(result, expected):
    users = pairs.auxiliary(result.chats, result.users)
    for uid, facts in expected:
        if uid in users and identity(users[uid], uid, facts[1]) != facts:
            raise meta.fail()
    # Every full auxiliary User has the same strict scalar validation. Empty/min
    # auxiliaries cannot become eligibility evidence or a hidden lookup.
    for uid, row in users.items():
        identity(row, uid)
    return users


async def fresh(guard, p, reference=None):
    own = await guard(functions.users.GetUsersRequest([tl.InputUserSelf()]))
    if type(own) is not list or len(own) != 1:
        raise meta.fail()
    uid, access_hash = guard.state["create_owner"]["self_key"]
    me = own[0]
    self_facts = identity(me, uid, access_hash)
    if me.is_self is not True or me.bot is not False or me.min is not False or me.deleted is not False:
        raise rpc.AuthRequired()
    meta.envelope(me)
    chosen = wire.canonical_user(p.user_id)
    if chosen == uid:
        raise rpc.InvalidParams("Choose an ordinary existing contact.")
    peer = await cached_user(guard, chosen)
    if reference is not None and (chosen != reference.user.peer.user_id or peer.access_hash != reference.user.peer.access_hash):
        raise rpc.Unavailable("The original contact reference changed.")
    result = await guard(functions.users.GetFullUserRequest(peer))
    if (type(result) is not tl.users.UserFull or type(result.full_user) is not tl.UserFull
            or meta.number(result.full_user.id, minimum=1, bits=64) != chosen):
        raise meta.fail()
    if type(result.chats) is not list or result.chats:
        raise meta.fail()
    users = auxiliary_users(result, [(uid, self_facts)])
    user = users.get(chosen)
    facts = identity(user, chosen, peer.access_hash)
    _, label = pairs.user_facts(user, chosen, peer.access_hash)
    full = result.full_user
    meta.number(full.common_chats_count)
    privacy = tuple(pairs.strict_flag(getattr(full, key)) for key in
        ("blocked", "contact_require_premium", "phone_calls_private", "voice_messages_forbidden", "read_dates_private"))
    ordinary = (user.is_self is False and user.bot is False and user.min is False and user.deleted is False
        and user.contact is True and full.blocked is False and label is not None and bool(label.strip()))
    meta.envelope(result)
    contact = pairs.User(peer, facts, privacy, label, bool(ordinary))
    ttl = await guard(functions.messages.GetDefaultHistoryTTLRequest())
    wire.shape(ttl, tl.DefaultHistoryTTL)
    period = meta.number(ttl.period)
    meta.envelope(ttl)
    observed = Facts(self_facts, contact, period)
    if reference is not None and observed.fingerprint != reference.fingerprint:
        raise rpc.Unavailable("The original creator, contact or default timer changed.")
    guard.check()
    return observed


async def preview(guard, p):
    observed = await fresh(guard, p)
    can = observed.user.ordinary and pairs.proof_count(guard.plugin) < 64
    result = {"title": p.title, "user_id": p.user_id, "user_label": observed.user.label,
        "kind": "basicGroup" if observed.user.ordinary else None,
        "auto_delete_seconds": observed.ttl, "can_create": bool(can)}
    validate_wire("GroupPreviewCreateResult", result)
    guard.check()
    if can:
        saved = {"snapshot": observed, "intent": p, "owner": guard.state["create_owner"],
            "expires": guard.state["started"] + 60}
        guard.work[FAMILY] = saved
        def expire():
            if guard.work.get(FAMILY) is saved:
                guard.work[FAMILY] = None
            guard.work.pop("create_timer", None)
        guard.work["create_timer"] = asyncio.get_running_loop().call_later(max(0, saved["expires"] - monotonic()), expire)
    return result


def rights(value, *, admin_rights=False):
    if value is None:
        return None
    if admin_rights:
        values = ban.admin(value)
        evidence = permissions_wire.admin_evidence(value)
    else:
        if type(value) is not tl.ChatBannedRights:
            raise meta.fail()
        values = tuple((key, pairs.strict_flag(getattr(value, key))) for key in permissions_wire.FIELDS)
        ban.date(value.until_date)
        evidence = permissions_wire.evidence(value)
    if evidence is None:
        raise meta.fail()
    return values, evidence


def chat(row, p, expected=None):
    wire.shape(row, tl.Chat)
    cid = meta.number(row.id, minimum=1, bits=64)
    marked = peer_id(tl.PeerChat(cid))
    native, kind = utils.resolve_id(int(marked))
    if native != cid or kind is not tl.PeerChat or peer_id(tl.InputPeerChat(cid)) != marked:
        raise meta.fail()
    if expected is not None and cid != expected:
        raise meta.fail()
    if row.title != p.title or meta.number(row.participants_count) != 2:
        raise meta.fail()
    flags = tuple(pairs.strict_flag(getattr(row, key)) for key in
        ("creator", "left", "deactivated", "call_active", "call_not_empty", "noforwards"))
    if flags[:3] != (True, False, False) or any(flags[3:]) or row.migrated_to is not None:
        raise meta.fail()
    wire.shape(row.photo, tl.ChatPhotoEmpty)
    ban.date(row.date)
    meta.number(row.version)
    return cid, (row.title, flags, rights(row.admin_rights, admin_rights=True), rights(row.default_banned_rights))


def roster(value, cid, observed):
    wire.shape(value, tl.ChatParticipants)
    if meta.number(value.chat_id, minimum=1, bits=64) != cid:
        raise meta.fail()
    meta.number(value.version)
    rows = meta.vector(value.participants, 512)
    own, chosen = observed.self_facts[0], observed.user.facts[0]
    if len(rows) != 2:
        raise meta.fail()
    seen = set()
    for row in rows:
        uid = meta.number(getattr(row, "user_id", None), minimum=1, bits=64)
        if uid in seen:
            raise meta.fail()
        seen.add(uid)
        if getattr(row, "rank", None) is not None:
            raise meta.fail()
        if uid == own:
            wire.shape(row, tl.ChatParticipantCreator)
        elif uid == chosen:
            wire.shape(row, tl.ChatParticipant)
            if meta.number(row.inviter_id, minimum=1, bits=64) != own:
                raise meta.fail()
            ban.date(row.date)
        else:
            raise meta.fail()
    if seen != {own, chosen}:
        raise meta.fail()


def service(message, cid, p, observed):
    # Use names, never the patched constructor's fourth positional parameter.
    wire.shape(message, tl.MessageService)
    meta.number(message.id, minimum=1)
    ban.date(message.date)
    if (type(message.peer_id) is not tl.PeerChat or message.peer_id.chat_id != cid
            or type(message.from_id) is not tl.PeerUser or message.from_id.user_id != observed.self_facts[0]):
        raise meta.fail()
    for field in ("out", "mentioned", "media_unread", "reactions_are_possible", "silent", "post", "legacy"):
        pairs.strict_flag(getattr(message, field))
    if (message.post or message.legacy or message.saved_peer_id is not None or message.reply_to is not None
            or message.reactions is not None):
        raise meta.fail()
    if message.ttl_period is not None and meta.number(message.ttl_period) != observed.ttl:
        raise meta.fail()
    action = wire.shape(message.action, tl.MessageActionChatCreate)
    ids = meta.vector(action.users, 2)
    ids = [meta.number(uid, minimum=1, bits=64) for uid in ids]
    chosen, own = observed.user.facts[0], observed.self_facts[0]
    if action.title != p.title or len(ids) != len(set(ids)) or set(ids) not in ({chosen}, {own, chosen}):
        raise meta.fail()


def ack(reply, p, observed):
    wire.shape(reply, tl.messages.InvitedUsers)
    missing = meta.vector(reply.missing_invitees, 256)
    seen = set()
    for row in missing:
        wire.shape(row, tl.MissingInvitee)
        uid = meta.number(row.user_id, minimum=1, bits=64)
        if uid in seen:
            raise meta.fail()
        seen.add(uid)
        pairs.strict_flag(row.premium_would_allow_invite)
        pairs.strict_flag(row.premium_required_for_pm)
    if missing:
        raise rpc.NetworkError("A group may have been created without the selected contact.",
            outcome="unknown", retry_safe=False)
    updates = reply.updates
    if type(updates) not in (tl.Updates, tl.UpdatesCombined):
        raise meta.fail()
    wire.shape(updates, type(updates))
    ban.date(updates.date)
    meta.number(updates.seq)
    if type(updates) is tl.UpdatesCombined and meta.number(updates.seq_start) > updates.seq:
        raise meta.fail()
    auxiliary_users(updates, [(observed.self_facts[0], observed.self_facts), (observed.user.facts[0], observed.user.facts)])
    chats = meta.vector(updates.chats, 256)
    # Supported rich subset: exactly one new basic Chat, never a first-row guess.
    if len(chats) != 1:
        raise meta.fail()
    cid, counterpart = chat(chats[0], p)
    witness, messages = False, set()
    for update in meta.vector(updates.updates, 512):
        meta.family(update, tl.UpdateNewMessage)
        if type(update) is tl.UpdateNewMessage:
            meta.number(update.pts)
            meta.number(update.pts_count)
            message = update.message
            if type(message) is not tl.MessageService:
                raise meta.fail()
            mid = meta.number(message.id, minimum=1)
            if mid in messages or witness:
                raise meta.fail()
            messages.add(mid)
            service(message, cid, p, observed)
            witness = True
        elif type(update) is tl.UpdateChatParticipants:
            roster(update.participants, cid, observed)
        else:
            # Refuse unknown/contradictory effects rather than invent a partial
            # validator for target membership/title/settings changes.
            raise meta.fail()
    meta.envelope(reply)
    if not witness:
        raise meta.fail()
    return cid, counterpart


def ttl(value):
    return 0 if value is None else meta.number(value)


def notify(value):
    from .chat_flags import notify_snapshot
    wire.shape(value, tl.PeerNotifySettings)
    end, native = notify_snapshot(value)
    if native is None:
        raise meta.fail()
    meta.envelope(value)
    return bytes(value)


async def postread(guard, p, observed, cid, counterpart):
    await fresh(guard, p, observed)
    result = await guard(functions.messages.GetFullChatRequest(cid))
    wire.shape(result, tl.messages.ChatFull)
    auxiliary_users(result, [(observed.self_facts[0], observed.self_facts), (observed.user.facts[0], observed.user.facts)])
    if len(result.chats) != 1 or chat(result.chats[0], p, cid)[1] != counterpart:
        raise meta.fail()
    full = wire.shape(result.full_chat, tl.ChatFull)
    if meta.number(full.id, minimum=1, bits=64) != cid or full.about != "" or ttl(full.ttl_period) != observed.ttl:
        raise meta.fail()
    roster(full.participants, cid, observed)
    for field in ("can_set_username", "has_scheduled", "translations_disabled", "has_welcome_messages"):
        if pairs.strict_flag(getattr(full, field)):
            raise meta.fail()
    if full.chat_photo is not None:
        wire.shape(full.chat_photo, tl.PhotoEmpty)
        meta.number(full.chat_photo.id, minimum=-(2**63), bits=64)
    # No preexisting settings to restore; unsupported present settings cannot
    # become guessed defaults. Bearer invites are validated then discarded.
    for field in ("pinned_msg_id", "folder_id", "call", "groupcall_default_join_as", "theme_emoticon",
                  ):
        if getattr(full, field) is not None:
            raise meta.fail()
    if full.available_reactions is not None:
        reactions = full.available_reactions
        if type(reactions) is tl.ChatReactionsAll:
            pairs.strict_flag(reactions.allow_custom)
        elif type(reactions) is tl.ChatReactionsSome:
            seen_reactions = set()
            for reaction in meta.vector(reactions.reactions, 256):
                if type(reaction) is tl.ReactionEmoji:
                    pairs.safe_text(reaction.emoticon)
                elif type(reaction) is tl.ReactionCustomEmoji:
                    meta.number(reaction.document_id, minimum=1, bits=64)
                elif type(reaction) is not tl.ReactionPaid:
                    raise meta.fail()
                encoded = bytes(reaction)
                if encoded in seen_reactions:
                    raise meta.fail()
                seen_reactions.add(encoded)
        elif type(reactions) is not tl.ChatReactionsNone:
            raise meta.fail()
    if full.reactions_limit is not None:
        meta.number(full.reactions_limit)
    if ((full.bot_info is not None and (type(full.bot_info) is not list or full.bot_info))
            or (full.requests_pending is not None and meta.number(full.requests_pending) != 0)
            or (full.recent_requesters is not None and (type(full.recent_requesters) is not list or full.recent_requesters))):
        raise meta.fail()
    if full.requests_pending is not None:
        meta.number(full.requests_pending)
    if full.exported_invite is not None:
        from .group_invite_link import invite
        invite(full.exported_invite, observed.self_facts[0])  # sanitized validation only; never export link
    full_notify = notify(full.notify_settings)
    meta.envelope(result)
    dialog_result = await guard(functions.messages.GetPeerDialogsRequest([tl.InputDialogPeer(tl.InputPeerChat(cid))]))
    wire.shape(dialog_result, tl.messages.PeerDialogs)
    auxiliary_users(dialog_result, [(observed.self_facts[0], observed.self_facts), (observed.user.facts[0], observed.user.facts)])
    if len(dialog_result.chats) != 1 or chat(dialog_result.chats[0], p, cid)[1] != counterpart:
        raise meta.fail()
    dialogs = meta.vector(dialog_result.dialogs, 1)
    if len(dialogs) != 1:
        raise meta.fail()
    dialog = wire.shape(dialogs[0], tl.Dialog)
    if type(dialog.peer) is not tl.PeerChat or dialog.peer.chat_id != cid or ttl(dialog.ttl_period) != observed.ttl:
        raise meta.fail()
    for field in ("top_message", "read_inbox_max_id", "read_outbox_max_id", "unread_count", "unread_mentions_count",
                  "unread_reactions_count", "unread_poll_votes_count"):
        meta.number(getattr(dialog, field))
    for field in ("pinned", "unread_mark", "view_forum_as_messages"):
        if pairs.strict_flag(getattr(dialog, field)):
            raise meta.fail()
    if dialog.pts is not None:
        meta.number(dialog.pts)
    if dialog.folder_id is not None or dialog.draft is not None or notify(dialog.notify_settings) != full_notify:
        raise meta.fail()
    # Bound and validate the complete targeted envelope; messages are never
    # ingested or used as a fallback ACK/creation witness.
    for message in meta.vector(dialog_result.messages, 512):
        if type(message) is not tl.MessageService:
            raise meta.fail()
        service(message, cid, p, observed)
    state = dialog_result.state
    if type(state) is not tl.updates.State:
        raise meta.fail()
    for field in ("pts", "qts", "seq", "unread_count"):
        meta.number(getattr(state, field))
    ban.date(state.date)
    meta.envelope(dialog_result)
    await fresh(guard, p, observed)
    guard.check()


_DENIALS = {"CHAT_TITLE_EMPTY": "ChatTitleEmptyError", "INPUT_USER_DEACTIVATED": "InputUserDeactivatedError",
    "TTL_PERIOD_INVALID": "TtlPeriodInvalidError", "USERS_TOO_FEW": "UsersTooFewError", "USER_RESTRICTED": "UserRestrictedError"}


def raw_denial(exc, request):
    # The exact request-local receiver slot preserves the raw name AND numeric
    # code before Telethon's case-insensitive mapping discards both.
    received = raw_transport.received_error(request, exc)
    if received is None:
        return None
    code, name = received
    if name not in _DENIALS:
        return None
    cls = getattr(tg, _DENIALS[name], None)
    expected_code = 403 if name == "USER_RESTRICTED" else 400
    if (type(code) is int and code == expected_code and type(exc) is cls
            and exc.request is request and tg.rpc_errors_dict.get(name) is cls):
        return name
    return None


async def execute(guard, p):
    saved = guard.state.get(FAMILY)
    if (saved is None or saved["expires"] <= monotonic() or saved["intent"] != p
            or not same_interval(saved["owner"], guard.state["create_owner"])):
        raise rpc.Unavailable("Review the original creation intent again.")
    original = saved["snapshot"]
    if not original.user.ordinary:
        raise rpc.NotSupported("Choose an ordinary existing contact.")
    # Admission already reserved this actual attempt in the shared64 ledger.
    if pairs.proof_count(guard.plugin) > 64:
        raise rpc.Unavailable("No original creation review capacity is available.")
    await fresh(guard, p, original)
    guard.check()
    request = functions.messages.CreateChatRequest(users=[tl.InputUser(original.user.peer.user_id,
        original.user.peer.access_hash)], title=p.title, ttl_period=original.ttl)
    result = await raw_transport.raw(guard, request, mutation=True)
    cid, counterpart = ack(result, p, original)
    guard.state["acknowledged"] = True
    await postread(guard, p, original, cid, counterpart)
    guard.check()
    return {"chat_id": peer_id(tl.PeerChat(cid))}


def terminal_error(guard, exc):
    """Called exclusively after this actual original job's reads/sender settled.

    This cannot be invoked by a wire DTO or a caller supplied settled flag.
    Outer cancellation is drained by invoke before the SDK receives this error.
    """
    from .session import translated
    error = translated(exc) if isinstance(exc, Exception) else rpc.Cancelled()
    if guard.state["create_owner"]["parent"].method != METHOD:
        return error
    if guard.state["dispatched"]:
        if guard.state.get("create_denial") is not None:
            # Require the original still-live parent/owner, not replacement state.
            try:
                guard.check()
            except BaseException:
                return unknown()
            return refusal("FORBIDDEN" if guard.state["create_denial"] == "USER_RESTRICTED" else "INVALID_PARAMS", "telegram_rejected")
        return unknown()
    if not guard.state["cancelled"] and error.code in ("INVALID_PARAMS", "NOT_SUPPORTED", "AUTH_REQUIRED", "UNAVAILABLE"):
        try:
            guard.check()
        except BaseException:
            return error
        return refusal(error.code, "not_dispatched")
    return error


def refusal(code, basis):
    return rpc.PluginError(REFUSAL_MESSAGE, code=code, group_create={"version": 1,
        "outcome": "not_created", "basis": basis, "retry_safe": False})


def unknown():
    return rpc.NetworkError("A group may have been created. Check Telegram before starting a separate new action.",
        outcome="unknown", retry_safe=False)


def reserve(guard):
    if pairs.proof_count(guard.plugin) >= 64:
        raise rpc.Unavailable("No original creation receipt capacity is available.")
    token = secrets.token_hex(16)
    if pairs.token_live(guard.plugin, token):
        raise rpc.Unavailable("No original creation receipt token is available.")
    receipts = guard.account.data.setdefault("group_create_receipts", {})
    receipt = {"status": "pending", "expires": None}
    receipts[token] = receipt
    guard.state["create_receipt"] = receipt
    # Only the actual job completes this receipt. Unknown remains until account
    # run cleanup; equality or a later preview can never upgrade it.
    return receipt


def finish_receipt(guard, *, success=False, error=None):
    receipt = guard.state.get("create_receipt")
    if receipt is None:
        return
    definitive = error is not None and "group_create" in error.data
    if success or definitive:
        receipt["status"] = "succeeded" if success else "refused"
        receipt["expires"] = monotonic() + 60
    else:
        receipt["status"] = "unknown" if guard.state["dispatched"] else "refused"
        receipt["expires"] = None if guard.state["dispatched"] else monotonic() + 60


def prune_receipts(plugin):
    now = monotonic()
    for account in plugin.accounts.values():
        receipts = account.data.get("group_create_receipts", {})
        for token, receipt in tuple(receipts.items()):
            if receipt["status"] not in ("pending", "unknown") and receipt["expires"] <= now:
                receipts.pop(token, None)
