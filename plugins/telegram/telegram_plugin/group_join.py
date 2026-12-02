"""One original private Peek proof, one raw import, and new membership reads.

Bearer links and native access hashes stay only in the live proof/work interval.
No own updates are ingested and no helper, retry, repair or compensation is used.
"""
import asyncio
import copy
import secrets
from dataclasses import dataclass
from datetime import UTC, datetime
from time import monotonic
from contact_hub_sdk import Account, current_request, errors as rpc, types as dto
from contact_hub_sdk.group_join import declarations_supported, validate_wire, REFUSAL_MESSAGE
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.transport import RequestContext
from telethon import errors as tg, functions, types as tl
from . import group_join_wire as wire, group_join_boundary as boundary_module, raw_transport
from . import group_create as creation, group_member_invite as pairs, group_member_ban as ban, group_member_admin as admin
from . import group_metadata as meta, permissions_wire
from .mapping import peer_id

PREVIEW, METHOD = boundary_module.PREVIEW, boundary_module.METHOD
FAMILY = "join_view"
CAPS = ("chat.get", "group.join_by_link", "group.join_by_link.preview")
_HANDLERS = None


def bind_handlers(cls):
    global _HANDLERS
    if _HANDLERS is None:
        _HANDLERS = tuple((name, attr, getattr(cls, attr), getattr(cls, attr).__code__) for name, attr in (
            ("chats.get", "chats_get"), (PREVIEW, "preview_group_join"), (METHOD, "join_group_by_link")))


def original_handlers(plugin):
    return (_HANDLERS is not None and all(plugin._handlers.get(name) == attr
        and getattr(getattr(plugin, attr, None), "__func__", None) is fn and fn.__code__ is code
        for name, attr, fn, code in _HANDLERS))

def methods(plugin):
    return tuple((name, METHODS.get(name), plugin._handlers.get(name),
        getattr(getattr(plugin, plugin._handlers.get(name, ""), None), "__func__", None))
        for name in ("chats.get", PREVIEW, METHOD))


def initialize(plugin, params):
    """Record only the SDK's actual original initialize request interval."""
    ctx = current_request()
    plugin._group_join_initialize = None
    conn = plugin._conn
    if (type(ctx) is RequestContext and ctx.method == "initialize" and ctx.conn is conn
            and type(ctx.id) is int and 0 < ctx.id < 2**63 and not ctx.cancelled
            and conn is not None and not conn.closed and not conn._done_reading
            and conn._inflight.get(ctx.id, (None, None))[1] is ctx
            and type(params) is dto.InitializeParams and plugin.init_params is params
            and type(plugin.manifest) is dto.Manifest):
        plugin._group_join_initialize = (params, conn, plugin.api_version, plugin.version,
            params.api_version, plugin.core_api_version, plugin.manifest,
            (plugin.manifest.id, plugin.manifest.api_version, plugin.manifest.version))


def supported(plugin, *, advertising=False):
    init = plugin.init_params
    caps = dict(plugin.capabilities)
    if advertising:
        caps.update({"group.join_by_link": True, "group.join_by_link.preview": True})
    boundary = getattr(plugin, "_group_join_boundary", None)
    declarations = methods(plugin)
    negotiated = getattr(plugin, "_group_join_initialize", None)
    expected = {"chats.get": ("chat.get", 60),
                PREVIEW: ("group.join_by_link.preview", 60), METHOD: ("group.join_by_link", 60)}
    return (type(negotiated) is tuple and len(negotiated) == 8
        and negotiated[0] is init and negotiated[1] is plugin._conn
        and negotiated[2:6] == (plugin.api_version, plugin.version, getattr(init, "api_version", None), plugin.core_api_version)
        and type(plugin.manifest) is dto.Manifest and negotiated[6] is plugin.manifest
        and negotiated[7] == (plugin.manifest.id, plugin.manifest.api_version, plugin.manifest.version)
        and plugin.manifest.api_version == plugin.api_version
        and type(plugin.version) is str and plugin.version == plugin.manifest.version
        and type(init) is dto.InitializeParams and pairs.version_supported(plugin)
        and plugin.core_api_version[1] >= 10
        and declarations_supported(init.api_version, plugin.api_version, caps, plugin._handlers)
        and type(boundary) is boundary_module.Boundary and boundary.conn is plugin._conn and boundary.live()
        and all(info is not None and info.name == name and info.direction == "core_to_plugin"
            and info.capability == expected[name][0] and info.timeout_seconds == expected[name][1]
            and info.progress is False and handler is not None and implementation is not None
            and getattr(implementation, "__ch_method__", None) == name
            for name, info, handler, implementation in declarations)
        and original_handlers(plugin) and wire.pinned())


def require(plugin):
    if not supported(plugin):
        raise rpc.NotSupported("Original group join requires API 1.10.")


def original_parent(plugin, account, method):
    ctx = current_request()
    conn = plugin._conn
    if (type(account) is not Account or account.plugin is not plugin
            or type(account.params) is not dto.AccountStartParams or account.params.account_id != account.id
            or type(ctx) is not RequestContext or ctx.conn is not conn or ctx.method != method
            or type(ctx.id) is not int or not 0 < ctx.id < 2**63 or ctx.account is not account
            or conn is None or conn.closed or conn._done_reading or ctx.cancelled
            or conn._inflight.get(ctx.id, (None, None))[1] is not ctx):
        raise rpc.Unavailable("The original join request is unavailable.")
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
        "boundary": plugin._group_join_boundary, "transport": transport_refs(client),
        "account_params": account.params, "account_facts": account_facts(account)}


def same_interval(left, right):
    identity = ("sender", "conn", "lock", "account_data", "client", "work", "caps", "init", "boundary")
    return (all(left[key] is right[key] for key in identity)
        and left["methods"] == right["methods"] and left["handshake"] == right["handshake"]
        and left["self_key"] == right["self_key"] and left["cap_values"] == right["cap_values"]
        and left["account_params"] is right["account_params"] and left["account_facts"] == right["account_facts"]
        and all(a is b for a, b in zip(left["transport"], right["transport"])))


def check(guard):
    owner = guard.state["join_owner"]
    ctx = owner["parent"]
    sender = owner["sender"]
    current_transport = transport_refs(guard.client)
    if (not supported(guard.plugin) or guard.account.running is not True
            or guard.account.data.get("chat_settings_ready") is not True
            or type(owner["lock"]) is not asyncio.Lock or guard.plugin._conn is not owner["conn"]
            or guard.plugin._group_join_boundary is not owner["boundary"]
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
        raise rpc.Unavailable("The original join interval is unavailable.")
    key = owner["self_key"]
    if (type(key) is not tuple or len(key) != 2 or type(key[0]) is not int or not 0 < key[0] < 2**63
            or type(key[1]) is not int or not -(2**63) <= key[1] < 2**63 or key[1] == 0):
        raise rpc.AuthRequired()



def text(value, *, title=False):
    value = pairs.safe_text(value)
    if type(value) is not str or title and not value.strip() or any(c in value for c in "\u061c\u200e\u200f"):
        raise meta.fail()
    return value


def vector(value, bound):
    if type(value) is not list:
        raise meta.fail()
    return meta.vector(value, bound)


def scalar(value, depth=0):
    """Detached bounded facts; no mutable TL reference or bearer subread saved."""
    if depth > 12:
        raise meta.fail()
    if value is None or type(value) is bool:
        return value
    if type(value) is int:
        return meta.number(value, minimum=-(2**63), bits=64)
    if type(value) is datetime:
        return ban.date(value)
    if type(value) is str:
        return text(value)
    if type(value) is bytes:
        if len(value) > 256 * 1024:
            raise meta.fail()
        return value
    if type(value) is list:
        return tuple(scalar(row, depth + 1) for row in vector(value, 256))
    from telethon.tl.alltlobjects import tlobjects
    cls = type(value)
    if tlobjects.get(getattr(cls, "CONSTRUCTOR_ID", None)) is not cls:
        raise meta.fail()
    for key, (kind, optional) in wire._FIELD_TYPES.get(cls, {}).items():
        item = getattr(value, key)
        if item is None and optional:
            continue
        expected = {"bool": bool, "int": int, "str": str, "bytes": bytes, "datetime": datetime, "list": list}[kind]
        if type(item) is not expected:
            raise meta.fail()
    return (cls, tuple((key, scalar(item, depth + 1)) for key, item in vars(value).items()
        if key != "exported_invite"))


def flags(row):
    # These are generated flags:#?true, whose received representation is bool.
    fields = wire._FLAGS.get(type(row), ())
    return tuple((key, pairs.strict_flag(getattr(row, key))) for key in fields)


@dataclass(frozen=True, repr=False)
class Facts:
    self_facts: tuple
    cid: int
    access_hash: int
    title: str
    about: str
    channel: tuple
    full: tuple
    photo: tuple

    @property
    def fingerprint(self):
        return self.self_facts, self.cid, self.access_hash, self.title, self.about, self.channel, self.full, self.photo


def channel(row, *, left):
    wire.shape(row, tl.Channel)
    cid = meta.number(row.id, minimum=1, bits=64)
    access_hash = pairs.hash_value(row.access_hash)
    title = text(row.title, title=True)
    state = dict(flags(row))
    ban.date(row.date)
    if row.participants_count is not None:
        meta.number(row.participants_count)
    # Validate all present original fields before classifying unsupported forms.
    scalar(row)
    supported = (state["megagroup"] and not state["broadcast"] and state["left"] is left
        and not any(state[key] for key in ("creator", "min", "restricted", "scam", "fake", "forum", "gigagroup",
            "monoforum", "has_link", "has_geo", "join_request", "forum_tabs", "forum_sidebar"))
        and all(getattr(row, key) is None for key in ("admin_rights", "banned_rights", "username", "usernames",
            "restriction_reason", "subscription_until_date", "send_paid_messages_stars", "linked_monoforum_id", "linked_community_id")))
    rights = creation.rights(row.default_banned_rights)
    # Membership and mutable counters/date alone do not renew or drift a review.
    frozen = tuple((key, scalar(value)) for key, value in vars(row).items()
        if key not in ("left", "date", "participants_count", "default_banned_rights"))
    return cid, access_hash, title, (frozen, rights), bool(supported)


def auxiliary(result, expected):
    users = creation.auxiliary_users(result, [(expected[0], expected)])
    for row in vector(result.chats, 256):
        scalar(row)
    return users


async def self_read(guard):
    own = await guard(functions.users.GetUsersRequest([tl.InputUserSelf()]))
    if type(own) is not list or len(own) != 1:
        raise meta.fail()
    me = wire.shape(own[0], tl.User)
    uid, access_hash = guard.state["join_owner"]["self_key"]
    facts = creation.identity(me, uid, access_hash)
    if me.is_self is not True or me.min is not False or me.deleted is not False or me.bot is not False:
        raise rpc.AuthRequired()
    scalar(me)
    meta.envelope(me)
    guard.check()
    return facts


def expiry(value):
    # Pinned Peek.expires is read_date(), so received UTC datetime is required.
    ban.date(value)
    now = datetime.now(UTC)
    ban.date(now.replace(microsecond=0))
    remaining = value.timestamp() - now.timestamp()
    if not 0 < remaining < 2**31:
        raise rpc.Unavailable("The original invitation preview expired.")
    return value.timestamp(), monotonic() + remaining


async def participant(guard, facts, *, confirmed=False):
    result = await guard(functions.channels.GetParticipantRequest(
        channel=tl.InputChannel(facts.cid, facts.access_hash), participant=tl.InputPeerSelf()))
    wire.shape(result, tl.channels.ChannelParticipant)
    auxiliary(result, facts.self_facts)
    for row in result.chats:
        cid, access_hash, title, frozen, supported = channel(row, left=False)
        if (cid, access_hash, title, frozen, supported) != (facts.cid, facts.access_hash, facts.title, facts.channel, True):
            raise meta.fail()
    row = result.participant
    meta.family(row, tl.ChannelParticipant)
    scalar(row)
    if hasattr(row, "user_id"):
        if meta.number(row.user_id, minimum=1, bits=64) != facts.self_facts[0]:
            raise meta.fail()
    elif type(row) is tl.ChannelParticipantLeft:
        if type(row.peer) is not tl.PeerUser or row.peer.user_id != facts.self_facts[0]:
            raise meta.fail()
    else:
        raise meta.fail()
    if type(row) not in ((tl.ChannelParticipantSelf,) if confirmed else (tl.ChannelParticipant, tl.ChannelParticipantSelf)):
        meta.envelope(result)
        return False
    wire.shape(row, type(row))
    if meta.number(row.user_id, minimum=1, bits=64) != facts.self_facts[0]:
        raise meta.fail()
    ban.date(row.date)
    if type(row) is tl.ChannelParticipantSelf:
        meta.number(row.inviter_id, minimum=1, bits=64)
        if pairs.strict_flag(row.via_request):
            return False
    meta.envelope(result)
    return row.subscription_until_date is None and row.rank is None


async def full_read(guard, row, own, *, left):
    cid, access_hash, title, frozen, supported = channel(row, left=left)
    if not supported:
        return None
    result = await guard(functions.channels.GetFullChannelRequest(tl.InputChannel(cid, access_hash)))
    wire.shape(result, tl.messages.ChatFull)
    auxiliary(result, own)
    rows = vector(result.chats, 256)
    # This deliberately narrow subset rejects foreign chats, rather than selecting
    # a target from a partially validated envelope.
    if len(rows) != 1 or channel(rows[0], left=left) != (cid, access_hash, title, frozen, True):
        raise meta.fail()
    full = wire.shape(result.full_chat, tl.ChannelFull)
    if meta.number(full.id, minimum=1, bits=64) != cid:
        raise meta.fail()
    flags(full)
    scalar(full)
    about = text(full.about)
    for key in ("read_inbox_max_id", "read_outbox_max_id", "unread_count", "pts"):
        meta.number(getattr(full, key))
    for key in ("participants_count", "admins_count", "kicked_count", "banned_count", "online_count", "requests_pending",
                "pinned_msg_id", "available_min_id", "folder_id", "slowmode_seconds", "ttl_period", "reactions_limit"):
        value = getattr(full, key)
        if value is not None:
            meta.number(value)
    if full.slowmode_next_send_date is not None:
        ban.date(full.slowmode_next_send_date)
    if bool(row.slowmode_enabled) != bool(full.slowmode_seconds):
        raise meta.fail()
    if any(getattr(full, key) is not None for key in ("linked_chat_id", "location", "migrated_from_chat_id", "migrated_from_max_id",
            "send_paid_messages_stars", "guard_bot_id")) or full.paid_messages_available or full.paid_media_allowed:
        return None
    from .group_photo import photo
    photo_state, photo_facts = photo(row.photo, full.chat_photo)
    if photo_state == "unavailable":
        return None
    creation.notify(full.notify_settings)
    if full.exported_invite is not None:
        # Never retain exported bearer material or project it into getter ext.
        scalar(full.exported_invite)
    ignored = {"exported_invite", "chat_photo", "read_inbox_max_id", "read_outbox_max_id", "unread_count", "pts",
        "participants_count", "admins_count", "kicked_count", "banned_count", "online_count", "slowmode_next_send_date"}
    full_facts = tuple((key, scalar(value)) for key, value in vars(full).items() if key not in ignored)
    meta.envelope(result)
    guard.check()
    return Facts(own, cid, access_hash, title, about, frozen, full_facts, photo_facts)


async def observe(guard, p, *, confirmed=False):
    own = await self_read(guard)
    reply = await guard(functions.messages.CheckChatInviteRequest(hash=p.hash))
    if type(reply) is tl.ChatInvite:
        wire.shape(reply, tl.ChatInvite)
        flags(reply)
        vector(reply.participants, 256) if reply.participants is not None else None
        meta.number(reply.participants_count)
        meta.number(reply.color)
        scalar(reply)
        meta.envelope(reply)
        return "unavailable", None, text(reply.title), None if reply.about is None else text(reply.about), None
    if type(reply) not in (tl.ChatInvitePeek, tl.ChatInviteAlready):
        raise meta.fail()
    wire.shape(reply, type(reply))
    meta.envelope(reply)
    is_peek = type(reply) is tl.ChatInvitePeek
    interval = expiry(reply.expires) if is_peek else None
    row = reply.chat
    meta.family(row, tl.Chat)
    scalar(row)
    if type(row) is not tl.Channel:
        title = getattr(row, "title", None)
        return "unavailable", None, None if title is None else text(title), None, interval
    observed = await full_read(guard, row, own, left=is_peek)
    if observed is None:
        return "unavailable", None, text(row.title), None, interval
    if not is_peek and not await participant(guard, observed, confirmed=confirmed):
        return "unavailable", None, observed.title, observed.about, None
    return "eligible" if is_peek else "already_member", observed, observed.title, observed.about, interval


async def preview(guard, p):
    state, observed, title, about, interval = await observe(guard, p)
    if state == "eligible" and pairs.proof_count(guard.plugin) >= 64:
        state = "unavailable"
    result = {"chat_id": peer_id(tl.PeerChannel(observed.cid)) if state != "unavailable" else None,
        "title": title, "about": about, "kind": "supergroup" if state != "unavailable" else None,
        "state": state, "can_join": state == "eligible"}
    validate_wire("GroupPreviewJoinByLinkResult", result)
    guard.check()
    if state == "eligible":
        absolute, clamp = interval
        saved = {"snapshot": observed, "intent": p, "owner": guard.state["join_owner"], "absolute": absolute,
            "expires": min(guard.state["started"] + 60, clamp)}
        guard.work[FAMILY] = saved
        def expire():
            if guard.work.get(FAMILY) is saved:
                guard.work[FAMILY] = None
            guard.work.pop("group_join_timer", None)
        guard.work["group_join_timer"] = asyncio.get_running_loop().call_later(max(0, saved["expires"] - monotonic()), expire)
    return result


def ack(reply, original):
    wire.shape(reply, tl.messages.ChatInviteJoinResultOk)
    updates = reply.updates
    if type(updates) not in (tl.Updates, tl.UpdatesCombined):
        raise meta.fail()
    wire.shape(updates, type(updates))
    ban.date(updates.date)
    meta.number(updates.seq)
    if type(updates) is tl.UpdatesCombined and meta.number(updates.seq_start) > updates.seq:
        raise meta.fail()
    auxiliary(updates, original.self_facts)
    rows = vector(updates.chats, 256)
    if (len(rows) != 1 or channel(rows[0], left=False) !=
            (original.cid, original.access_hash, original.title, original.channel, True)):
        raise meta.fail()
    witness, messages = False, set()
    for update in vector(updates.updates, 512):
        # No partial generic-update validator or ingestion. Unsupported updates
        # make this narrow confirmation unknown even when Telegram joined.
        wire.shape(update, tl.UpdateNewChannelMessage)
        meta.number(update.pts)
        meta.number(update.pts_count)
        message = wire.shape(update.message, tl.MessageService)
        mid = meta.number(message.id, minimum=1)
        if witness or mid in messages:
            raise meta.fail()
        messages.add(mid)
        ban.date(message.date)
        if (type(message.peer_id) is not tl.PeerChannel or message.peer_id.channel_id != original.cid
                or type(message.from_id) is not tl.PeerUser or message.from_id.user_id != original.self_facts[0]):
            raise meta.fail()
        for field in ("out", "mentioned", "media_unread", "reactions_are_possible", "silent", "post", "legacy"):
            pairs.strict_flag(getattr(message, field))
        if (message.post or message.legacy or message.saved_peer_id is not None or message.reply_to is not None
                or message.reactions is not None):
            raise meta.fail()
        if message.ttl_period is not None:
            meta.number(message.ttl_period)
            if message.ttl_period != dict(original.full)["ttl_period"]:
                raise meta.fail()
        action = wire.shape(message.action, tl.MessageActionChatJoinedByLink)
        meta.number(action.inviter_id, minimum=1, bits=64)
        witness = True
    meta.envelope(reply)
    if not witness:
        raise meta.fail()


async def execute(guard, p):
    saved = guard.state.get(FAMILY)
    if (saved is None or saved["expires"] <= monotonic() or saved["intent"] != p
            or datetime.now(UTC).timestamp() >= saved["absolute"]
            or not same_interval(saved["owner"], guard.state["join_owner"])):
        raise rpc.Unavailable("Review the original invitation again.")
    original = saved["snapshot"]
    state, observed, _, _, interval = await observe(guard, p)
    if state != "eligible" or observed.fingerprint != original.fingerprint:
        raise rpc.Unavailable("The original invitation observation changed.")
    if datetime.now(UTC).timestamp() >= saved["absolute"]:
        raise rpc.Unavailable("The original invitation preview expired.")
    guard.check()
    reply = await raw_transport.raw(guard, functions.messages.ImportChatInviteRequest(hash=p.hash), mutation=True)
    ack(reply, original)
    guard.state["acknowledged"] = True
    # New futures and original received objects only; no preflight reuse.
    state, observed, _, _, _ = await observe(guard, p, confirmed=True)
    if state != "already_member" or observed.fingerprint != original.fingerprint:
        raise meta.fail()
    guard.check()
    return {"chat_id": peer_id(tl.PeerChannel(original.cid)), "pending": False}


_DENIALS = {"INVITE_HASH_EMPTY": "InviteHashEmptyError", "INVITE_HASH_INVALID": "InviteHashInvalidError",
    "INVITE_HASH_EXPIRED": "InviteHashExpiredError", "CHANNELS_TOO_MUCH": "ChannelsTooMuchError"}


def raw_denial(exc, request):
    received = raw_transport.received_error(request, exc)
    if received is None:
        return None
    code, name = received
    cls = getattr(tg, _DENIALS.get(name, ""), None)
    if (name in _DENIALS and type(code) is int and code == 400 and type(exc) is cls
            and exc.request is request and tg.rpc_errors_dict.get(name) is cls):
        return name
    return None


def refusal(code, basis):
    return rpc.PluginError(REFUSAL_MESSAGE, code=code, group_join={"version": 1,
        "outcome": "not_performed", "basis": basis, "retry_safe": False})


def unknown():
    return rpc.Unavailable("Joining may have occurred or a request may have been sent. This action is not retried.",
        outcome="unknown", retry_safe=False)


def terminal_error(guard, exc):
    # No raw/translated exception text can reach SDK exception logging or errors.
    if guard.state["join_owner"]["parent"].method != METHOD:
        return rpc.Unavailable("The original invitation could not be observed.")
    try:
        guard.check()
    except BaseException:
        return unknown()
    if guard.state["dispatched"]:
        if guard.state.get("join_denial") is not None:
            return refusal("INVALID_PARAMS", "telegram_rejected")
        return unknown()
    if not guard.state["cancelled"]:
        code = exc.code if isinstance(exc, rpc.PluginError) else "UNAVAILABLE"
        if code in ("INVALID_PARAMS", "NOT_SUPPORTED", "AUTH_REQUIRED", "UNAVAILABLE"):
            return refusal(code, "not_dispatched")
    return unknown()


def reserve(guard):
    if pairs.proof_count(guard.plugin) >= 64:
        raise rpc.Unavailable("No original join receipt capacity is available.")
    token = secrets.token_hex(16)
    if pairs.token_live(guard.plugin, token):
        raise rpc.Unavailable("No original join receipt token is available.")
    receipt = {"status": "pending", "expires": None}
    guard.account.data.setdefault("group_join_receipts", {})[token] = receipt
    guard.state["join_receipt"] = receipt


def finish_receipt(guard, *, success=False, error=None):
    receipt = guard.state.get("join_receipt")
    if receipt is None:
        return
    definitive = error is not None and "group_join" in error.data
    receipt["status"] = "succeeded" if success else "refused" if definitive else "unknown"
    receipt["expires"] = monotonic() + 60 if success or definitive else None


def prune_receipts(plugin):
    now = monotonic()
    for account in plugin.accounts.values():
        receipts = account.data.get("group_join_receipts", {})
        for token, receipt in tuple(receipts.items()):
            if receipt["status"] not in ("pending", "unknown") and receipt["expires"] <= now:
                receipts.pop(token, None)


def retain_canonical(guard):
    """One read reference after original confirmation, never a mutation proof.

    This is needed because raw joining deliberately never populates entity caches.
    Only native peer scalars survive; the bearer intent/proof and parent do not.
    """
    original = guard.state[FAMILY]["snapshot"]
    owner = {key: value for key, value in guard.state["join_owner"].items() if key != "parent"}
    saved = {"peer": (original.cid, original.access_hash), "owner": owner, "expires": guard.state["deadline"]}
    guard.account.data["group_join_canonical"] = saved
    def expire():
        if guard.account.data.get("group_join_canonical") is saved:
            guard.account.data.pop("group_join_canonical", None)
        guard.account.data.pop("group_join_canonical_timer", None)
    timer = guard.account.data.pop("group_join_canonical_timer", None)
    if timer is not None:
        timer.cancel()
    guard.account.data["group_join_canonical_timer"] = asyncio.get_running_loop().call_later(
        max(0, saved["expires"] - monotonic()), expire)


def take_canonical(account, chat_id):
    saved = account.data.get("group_join_canonical")
    if type(saved) is not dict or chat_id != peer_id(tl.PeerChannel(saved["peer"][0])):
        return None
    account.data.pop("group_join_canonical", None)
    timer = account.data.pop("group_join_canonical_timer", None)
    if timer is not None:
        timer.cancel()
    if monotonic() >= saved["expires"]:
        return None
    return saved
