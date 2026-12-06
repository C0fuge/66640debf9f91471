"""One original read, one finite self-only whole-chat attempt.

Private authority is attached to original SDK/raw receive owners. Descriptive
metadata and equal replacement DTOs cannot mint, renew, or select that authority.
"""
import asyncio
import copy
import secrets
from dataclasses import dataclass, replace
from time import monotonic

from contact_hub_sdk import Account, current_request, errors as rpc, types as dto
from contact_hub_sdk.clear_history import declarations_supported, validate_wire
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.transport import RequestContext
from telethon import functions, types as tl, utils, errors as tg

from . import clear_history_wire as wire, raw_transport, group_metadata as meta
from . import group_join as joining, group_member_invite as pairs, group_member_ban as ban
from . import group_member_admin as admin
from .mapping import peer_id

READ, METHOD, FAMILY = "chats.get", "chats.clear_history", "clear_view"
CAPABILITY = {"revoke": False, "review_profile": 1}
_HANDLERS = None


def bind_handlers(cls):
    global _HANDLERS
    if _HANDLERS is None:
        from .chat_flags import AUTHORITY_METHODS
        _HANDLERS = tuple((getattr(fn, "__ch_method__"), attr, fn, fn.__code__)
            for attr, fn in vars(cls).items() if getattr(fn, "__ch_method__", None) in AUTHORITY_METHODS | {METHOD})


def methods(plugin):
    return tuple((name, METHODS.get(name), plugin._handlers.get(name),
        getattr(getattr(plugin, plugin._handlers.get(name, ""), None), "__func__", None))
        for name in (READ, METHOD))


def method_facts(plugin):
    return tuple((id(info), None if info is None else (info.name, info.direction, info.capability,
        info.timeout_seconds, info.progress, info.params, info.result), handler, fn)
        for name, info, handler, fn in methods(plugin))


def initialize(plugin, params):
    revoke(plugin)
    # The creation module records the original actual initialize interval. Share
    # its identity evidence, never its creation proof, holder or dispatch state.
    plugin._clear_initialize = getattr(plugin, "_create_initialize", None)
    if not hasattr(plugin, "_clear_nonce"):
        plugin._clear_nonce, plugin._clear_sequence = secrets.token_hex(16), 0


def supported(plugin, *, advertising=False):
    from .clear_history_boundary import Boundary
    init, negotiated = plugin.init_params, getattr(plugin, "_clear_initialize", None)
    boundary = getattr(plugin, "_clear_boundary", None)
    caps = dict(plugin.capabilities)
    if advertising:
        caps["chat.clear"] = dict(CAPABILITY)
    return (type(negotiated) is tuple and len(negotiated) == 8 and negotiated[0] is init
        and negotiated[1] is plugin._conn
        and negotiated[2:6] == (plugin.api_version, plugin.version, getattr(init, "api_version", None), plugin.core_api_version)
        and type(plugin.manifest) is dto.Manifest and negotiated[6] is plugin.manifest
        and negotiated[7] == (plugin.manifest.id, plugin.manifest.api_version, plugin.manifest.version)
        and plugin.manifest.api_version == plugin.api_version and plugin.version == plugin.manifest.version
        and type(init) is dto.InitializeParams and type(plugin.core_api_version) is tuple
        and plugin.core_api_version[:1] == (1,) and plugin.core_api_version[1] >= 11
        and declarations_supported(init.api_version, plugin.api_version, caps, plugin._handlers)
        and type(boundary) is Boundary and boundary.conn is plugin._conn and boundary.live()
        and _HANDLERS is not None and all(plugin._handlers.get(name) == attr
            and getattr(getattr(plugin, attr, None), "__func__", None) is fn and fn.__code__ is code
            for name, attr, fn, code in _HANDLERS)
        and all(info is not None and info.name == name and info.direction == "core_to_plugin"
            and info.capability == ("chat.get" if name == READ else "chat.clear")
            and info.timeout_seconds == 60 and info.progress is False
            and handler is not None and getattr(fn, "__ch_method__", None) == name
            for name, info, handler, fn in methods(plugin)) and wire.pinned())


def require(plugin):
    if not supported(plugin):
        raise rpc.NotSupported("Original whole-chat clear requires API 1.11.", capability="chat.clear")


def expire(admission):
    """Metadata expiry vetoes future publications; actual work is never aborted."""
    admission["valid"] = False
    timer = admission.pop("timer", None)
    if timer is not None:
        timer.cancel()
    account = admission["account"]
    if account.data.get("clear_history_authority") is admission:
        account.data.pop("clear_history_authority", None)
    work = account.data.get("chat_settings_work")
    if type(work) is dict and work.get(FAMILY) is admission:
        work[FAMILY] = None
    # Original read IDs remain held by pending/unknown attempts. They cannot be
    # reused to replace a proof or to release the original receive/drain work.
    if admission.get("consumed") and not admission.get("working"):
        retire(admission)
    if not admission.get("receipt") and not admission.get("working"):
        boundary = admission["boundary"]
        if boundary.reads.get(admission.get("read_id")) is admission:
            boundary.reads.pop(admission["read_id"], None)


def revoke(plugin, account_id=None, *, preserve=None):
    for account in plugin.accounts.values():
        if account_id is not None and account.id != account_id:
            continue
        generation = account.data.get("clear_history_generation", 0) + 1
        account.data["clear_history_generation"] = generation
        boundary = getattr(plugin, "_clear_boundary", None)
        if boundary is not None:
            for admission in tuple(boundary.reads.values()):
                if admission["account"] is account and admission is not preserve:
                    expire(admission)
        admission = account.data.get("clear_history_authority")
        if admission is not None and admission is not preserve:
            expire(admission)
        if preserve is not None and preserve["account"] is account:
            preserve["publication_generation"] = generation


def invalidate(account):
    plugin = getattr(account, "plugin", None)
    if plugin is not None:
        revoke(plugin, account.id)
    else:
        account.data["clear_history_generation"] = account.data.get("clear_history_generation", 0) + 1
        saved = account.data.get("clear_history_authority")
        if saved is not None:
            expire(saved)
    # Receipts and actual tasks deliberately survive account/run invalidation.


def admit(plugin, account, started):
    boundary = plugin._clear_boundary
    admission = {"account": account, "generation": account.data["clear_history_generation"],
        "publication_generation": account.data["clear_history_generation"], "started": started,
        "expires": started + 60, "valid": True, "boundary": boundary, "read_id": None,
        "read_ctx": None, "snapshot": None, "proof_id": None, "consumed": False}
    # Schedule at raw admission, before SDK validation, lock waits or observations.
    admission["timer"] = asyncio.get_running_loop().call_later(max(0, admission["expires"] - monotonic()), expire, admission)
    account.data["clear_history_authority"] = admission
    return admission


def handler_admission(plugin, account, method):
    from . import folder_rules
    folder_rules.handler_admission(plugin, account, method)
    from . import pinned_order
    pinned_order.handler_admission(plugin, account, method)
    """All internal/direct ingress revokes too; only an original raw one can issue."""
    ctx = current_request()
    token = getattr(ctx, "_native_clear_admission", None)
    if (type(token) is dict and token.get("account") is account
            and token.get("parent") is ctx and ctx.method == method
            and plugin._clear_boundary.reads.get(token.get("read_id")) is token):
        return token
    aid = getattr(account, "id", None)
    revoke(plugin, aid if type(aid) is str and plugin.accounts.get(aid) is account else None)
    return None


def original_parent(plugin, account, method):
    ctx, conn = current_request(), plugin._conn
    if (type(account) is not Account or account.plugin is not plugin
            or type(account.params) is not dto.AccountStartParams or account.params.account_id != account.id
            or type(ctx) is not RequestContext or ctx.method != method or ctx.conn is not conn
            or ctx.account is not account or ctx.cancelled or type(ctx.id) is not int or not 0 < ctx.id < 2**63
            or conn is None or conn.closed or conn._done_reading
            or conn._inflight.get(ctx.id, (None, None))[1] is not ctx):
        raise rpc.Unavailable("The original clear request is unavailable.")
    return ctx


def capture(plugin, account, client, work, method):
    require(plugin)
    return {"parent": original_parent(plugin, account, method), "sender": getattr(client, "_sender", None),
        "methods": method_facts(plugin), "handshake": admin.handshake(plugin), "conn": plugin._conn,
        "lock": account.data.get("sync_lock"), "self_key": copy.deepcopy(account.data.get("chat_settings_self_key")),
        "account_data": account.data, "client": client, "work": work, "caps": plugin.capabilities,
        "cap_values": joining.cap_facts(plugin.capabilities), "init": plugin.init_params,
        "boundary": plugin._clear_boundary, "transport": joining.transport_refs(client),
        "account_params": account.params, "account_facts": joining.account_facts(account)}


def same_interval(left, right):
    return joining.same_interval(left, right)


def check(guard):
    owner, state = guard.state["clear_owner"], guard.state
    ctx, client, account, plugin = owner["parent"], guard.client, guard.account, guard.plugin
    if (not supported(plugin) or plugin._clear_boundary is not owner["boundary"]
            or plugin._conn is not owner["conn"] or plugin.init_params is not owner["init"]
            or plugin.capabilities is not owner["caps"] or joining.cap_facts(plugin.capabilities) != owner["cap_values"]
            or method_facts(plugin) != owner["methods"] or admin.handshake(plugin) != owner["handshake"]
            or account.data is not owner["account_data"] or account.params is not owner["account_params"]
            or joining.account_facts(account) != owner["account_facts"]
            or account.data.get("sync_lock") is not owner["lock"] or type(owner["lock"]) is not asyncio.Lock
            or account.data.get("chat_settings_self_key") != owner["self_key"]
            or client is not owner["client"] or guard.work is not owner["work"]
            or getattr(client, "_sender", None) is not owner["sender"]
            or type(owner["sender"]) is not raw_transport.MTProtoSender
            or any(x is None for x in owner["transport"])
            or any(a is not b for a, b in zip(joining.transport_refs(client), owner["transport"]))
            or getattr(owner["sender"], "_user_connected", None) is not True
            or getattr(owner["sender"], "_reconnecting", None) is not False
            or getattr(owner["transport"][0], "_connected", None) is not True
            or type(client._request_retries) is not int or client._request_retries != 0
            or type(client._connection_retries) is not int or client._connection_retries != 0
            or client._auto_reconnect is not False or type(client.flood_sleep_threshold) is not int
            or client.flood_sleep_threshold != 0 or ctx.conn is not owner["conn"] or ctx.account is not account
            or ctx.cancelled or ctx.conn.closed or ctx.conn._done_reading
            or ctx.conn._inflight.get(ctx.id, (None, None))[1] is not ctx):
        saved = state.get("clear_admission") or state.get("clear_read")
        if saved is not None:
            expire(saved)
        raise rpc.Unavailable("The original clear interval is unavailable.")
    key = owner["self_key"]
    if (type(key) is not tuple or len(key) != 2 or type(key[0]) is not int or not 0 < key[0] < 2**63
            or type(key[1]) is not int or not -(2**63) <= key[1] < 2**63 or key[1] == 0):
        raise rpc.AuthRequired()
    if state.get("clear_final"):
        saved = state["clear_admission"]
        if (saved.get("valid") is not True or saved["expires"] <= monotonic()
                or saved["boundary"].reads.get(saved["read_id"]) is not saved
                or saved["read_ctx"] is not saved["owner"]["parent"]
                or saved["read_ctx"].cancelled or saved["read_ctx"].conn is not owner["conn"]
                or saved["read_ctx"].raw_params != saved["raw_params"]
                or getattr(saved["read_ctx"], "_native_clear_admission", None) is not saved
                or saved["publication_generation"] != account.data.get("clear_history_generation")
                or not same_interval(saved["owner"], owner)):
            raise rpc.Unavailable("Review this whole chat again.")


def vector(value):
    if type(value) is not list or len(value) > 256:
        raise meta.fail()
    return value


def label(value):
    value = joining.text(value, title=True)
    if len(value.encode("utf-8")) > 32768:
        raise meta.fail()
    return value


def self_facts(user, key):
    wire.shape(user, tl.User)
    facts = ban.identity(user, key[0], key[1])
    if (user.is_self is not True or user.min is not False or user.deleted is not False
            or user.bot is not False or user.support is not False
            or any(getattr(user, field) is not False for field in ban.USER_FLAGS if field.startswith("bot"))):
        raise meta.fail()
    return facts


async def identity(guard):
    result = await raw_transport.raw(guard, functions.users.GetUsersRequest([tl.InputUserSelf()]))
    if type(result) is not list or len(result) != 1:
        raise meta.fail()
    try:
        own = self_facts(result[0], guard.state["clear_owner"]["self_key"])
    except rpc.PluginError:
        if guard.state.get("clear_final"):
            raise
        guard.state["clear_self"] = None
        guard.state["clear_allowed"] = False
        return result[0]
    saved = guard.state.get("clear_self")
    if saved is not None and saved != own:
        raise meta.fail()
    guard.state["clear_self"] = own
    guard.work["me"], guard.work["self_key"] = own[0], guard.state["clear_owner"]["self_key"]
    return result[0]


def input_peer(guard, peer):
    """Cache-only typed resolution; no helper network call or fallback scan."""
    if type(peer) is tl.PeerChat:
        meta.number(peer.chat_id, minimum=1, bits=64)
        return tl.InputPeerChat(peer.chat_id)
    if type(peer) is not tl.PeerUser:
        raise rpc.NotSupported("This peer cannot be reviewed for clearing.")
    cached = guard.client._mb_entity_cache.get(peer.user_id)
    result = cached._as_input_peer() if cached is not None else guard.client.session.get_input_entity(peer)
    if type(result) is not tl.InputPeerUser or result.user_id != peer.user_id:
        raise meta.fail()
    pairs.hash_value(result.access_hash)
    return result


async def resolve_peer(guard, peer):
    """Numeric getter resolution with every network fallback owned raw.

    Preserve the ordinary getter's user/channel hash-zero fallback and group
    observations without invoking get_input_entity's hidden generic _call.
    Resolution cannot itself establish destructive target authority.
    """
    guard.check()
    if type(peer) is tl.PeerChat:
        return input_peer(guard, peer)
    if type(peer) not in (tl.PeerUser, tl.PeerChannel):
        raise ValueError("Unsupported original getter peer")
    marked = utils.get_peer_id(peer)
    ident = peer.user_id if type(peer) is tl.PeerUser else peer.channel_id
    cached = guard.client._mb_entity_cache.get(ident)
    result = cached._as_input_peer() if cached is not None else None
    if result is None or utils.get_peer_id(result) != marked:
        if result is not None:
            guard.state["clear_allowed"] = False
        try:
            # Session lookup is local; shield an asynchronous session's original
            # task too. It must not be forgotten when the caller disappears.
            result = await raw_transport.settle(
                utils.maybe_async(guard.client.session.get_input_entity(peer)), guard.state)
        except ValueError:
            result = None
        guard.check()
    if result is None:
        # Preserve cache-only destructive eligibility. The ordinary getter may
        # still resolve and observe this peer under the same actual-work owner.
        guard.state["clear_allowed"] = False
        if type(peer) is tl.PeerUser:
            rows = await raw_transport.raw(guard, functions.users.GetUsersRequest([tl.InputUser(ident, 0)]))
            if type(rows) is not list or len(rows) != 1 or type(rows[0]) is not tl.User or rows[0].id != ident:
                raise ValueError("Original getter user unavailable")
            result = utils.get_input_peer(rows[0])
        else:
            try:
                rows = await raw_transport.raw(guard, functions.channels.GetChannelsRequest([tl.InputChannel(ident, 0)]))
            except tg.ChannelInvalidError:
                raise ValueError("Original getter channel unavailable") from None
            if (type(rows) not in (tl.messages.Chats, tl.messages.ChatsSlice) or type(rows.chats) is not list
                    or len(rows.chats) != 1 or type(rows.chats[0]) is not tl.Channel or rows.chats[0].id != ident):
                raise ValueError("Original getter channel unavailable")
            result = utils.get_input_peer(rows.chats[0])
    guard.check()
    expected = tl.InputPeerUser if type(peer) is tl.PeerUser else tl.InputPeerChannel
    if type(result) is not expected or utils.get_peer_id(result) != marked:
        raise ValueError("Original getter peer mismatch")
    if expected is tl.InputPeerUser:
        try:
            pairs.hash_value(result.access_hash)
        except rpc.PluginError:
            guard.state["clear_allowed"] = False
    return result


@dataclass(frozen=True, repr=False)
class Facts:
    self_facts: tuple
    peer: tuple
    kind: str
    boundary: int
    label: str
    target: tuple


def observation(guard, result, target, chat_id):
    if guard.state.get("clear_self") is None or guard.state.get("clear_allowed") is False:
        raise meta.fail()
    wire.shape(result, tl.messages.PeerDialogs)
    dialogs, users, chats, messages = vector(result.dialogs), vector(result.users), vector(result.chats), vector(result.messages)
    if len(dialogs) != 1:
        raise meta.fail()
    dialog = wire.shape(dialogs[0], tl.Dialog)
    if peer_id(dialog.peer) != chat_id or type(dialog.peer) not in (tl.PeerUser, tl.PeerChat):
        raise meta.fail()
    for field in ("pinned", "unread_mark", "view_forum_as_messages"):
        pairs.strict_flag(getattr(dialog, field))
    if dialog.view_forum_as_messages is not False:
        raise meta.fail()
    boundary = meta.number(dialog.top_message, minimum=1)
    for field in ("read_inbox_max_id", "read_outbox_max_id", "unread_count", "unread_mentions_count",
                  "unread_reactions_count", "unread_poll_votes_count"):
        meta.number(getattr(dialog, field))
    for field in ("pts", "ttl_period"):
        if getattr(dialog, field) is not None:
            meta.number(getattr(dialog, field))
    if dialog.folder_id is not None:
        meta.number(dialog.folder_id)
    wire.shape(dialog.notify_settings, tl.PeerNotifySettings)
    state = wire.shape(result.state, tl.updates.State)
    for field in ("pts", "qts", "seq", "unread_count"):
        meta.number(getattr(state, field))
    ban.date(state.date)
    # Validate the COMPLETE auxiliary envelope before choosing any row. Family
    # registry checks plus lossless raw decoding reject unknown used flags.
    seen_users, seen_chats = {}, {}
    for row in users:
        meta.family(row, tl.User)
        uid = meta.number(row.id, minimum=1, bits=64)
        if uid in seen_users:
            raise meta.fail()
        seen_users[uid] = row
        if type(row) is tl.User:
            wire.shape(row, tl.User)
            for flag in ban.USER_FLAGS:
                pairs.strict_flag(getattr(row, flag))
            if row.is_self is True and uid != guard.work["me"]:
                raise meta.fail()
        if uid == guard.work["me"] and self_facts(row, guard.state["clear_owner"]["self_key"]) != guard.state["clear_self"]:
            raise meta.fail()
    for row in chats:
        meta.family(row, tl.Chat)
        cid = peer_id(row)
        if cid in seen_chats:
            raise meta.fail()
        seen_chats[cid] = row
    if type(target) is tl.InputPeerUser and type(dialog.peer) is tl.PeerUser:
        row = seen_users.get(target.user_id)
        wire.shape(row, tl.User)
        facts = ban.identity(row, target.user_id, target.access_hash)
        if (row.is_self is not False or row.min is not False or row.deleted is not False
                or row.bot is not False or row.support is not False or target.user_id == guard.work["me"]
                # Pinned Desktop service-user and Replies special-peer rules.
                or target.user_id % 1000 == 0 or target.user_id in (1271266957, 708513)
                or any(getattr(row, field) is not False for field in ban.USER_FLAGS if field.startswith("bot"))
                or any(getattr(row, field) is not None for field in ("bot_info_version", "bot_active_users", "bot_inline_placeholder"))
                or row.linked_community_id is not None or row.send_paid_messages_stars not in (None, 0)):
            raise meta.fail()
        _, peer_label = pairs.user_facts(row, target.user_id, target.access_hash)
        kind, peer, target_facts = "dm", ("user", target.user_id, target.access_hash), facts
    elif type(target) is tl.InputPeerChat and type(dialog.peer) is tl.PeerChat:
        row = wire.shape(seen_chats.get(chat_id), tl.Chat)
        if row.id != target.chat_id:
            raise meta.fail()
        flags = tuple(pairs.strict_flag(getattr(row, field)) for field in
            ("creator", "left", "deactivated", "call_active", "call_not_empty", "noforwards"))
        if flags[1:3] != (False, False) or row.migrated_to is not None:
            raise meta.fail()
        count = meta.number(row.participants_count, minimum=1)
        version = meta.number(row.version)
        date = ban.date(row.date)
        peer_label = row.title
        # Detached scalar target facts; no mutable TL entity/peer survives.
        from .group_create import rights
        target_facts = (row.id, label(row.title), count, version, date, flags, rights(row.admin_rights, admin_rights=True), rights(row.default_banned_rights))
        kind, peer = "basicGroup", ("chat", target.chat_id)
    else:
        raise meta.fail()
    peer_label = label(peer_label)
    if peer_id(target) != chat_id:
        raise meta.fail()
    seen_messages, witness = set(), False
    for message in messages:
        if type(message) not in (tl.Message, tl.MessageService):
            raise meta.fail()
        wire.shape(message, type(message))
        if type(message) is tl.MessageService and type(message.action) in (tl.MessageActionChatMigrateTo, tl.MessageActionChannelMigrateFrom):
            raise meta.fail()
        mid = meta.number(message.id, minimum=1)
        if mid in seen_messages or type(message.peer_id) is not type(dialog.peer) or peer_id(message.peer_id) != chat_id:
            raise meta.fail()
        seen_messages.add(mid)
        ban.date(message.date)
        if message.post or message.legacy or message.saved_peer_id is not None:
            raise meta.fail()
        witness |= mid == boundary
    if not witness:
        raise meta.fail()
    # raw_transport's original 1MiB lossless receive check already covers every
    # nested constructor and its actual flags, including unrelated auxiliaries.
    return Facts(guard.state["clear_self"], peer, kind, boundary, peer_label, target_facts)


def unavailable_metadata():
    return {"version": 1, "can_clear": False, "kind": None, "boundary_id": None,
        "peer_label": None, "proof_id": None, "read_id": None}


def strip_metadata(conversation):
    """Explicit ordinary-cache/persistence seam: private proof IDs never persist."""
    original = conversation.ext
    if type(original) is not dict or type(original.get("telegram")) is not dict or "clear_history" not in original["telegram"]:
        return conversation
    ext = copy.deepcopy(original)
    ext["telegram"].pop("clear_history", None)
    return replace(conversation, ext=ext)


def publish(guard, result):
    admission = guard.state.get("clear_read")
    if admission is None:
        return dto.ChatsGetResult(conversation=strip_metadata(result.conversation))
    metadata = unavailable_metadata()
    guard.check()
    facts = guard.state.get("clear_observation")
    if (facts is not None and admission["valid"] is True and admission["expires"] > monotonic()
            and admission["read_ctx"] is guard.state["clear_owner"]["parent"]
            and not admission["read_ctx"].cancelled
            and admission["generation"] == guard.account.data.get("clear_history_generation")
            and guard.account.data.get("clear_history_authority") is admission
            and admission["boundary"].reads.get(admission["read_id"]) is admission
            and pairs.proof_count(guard.plugin) <= 64):
        sequence = guard.plugin._clear_sequence
        if type(sequence) is int and 0 <= sequence < 2**128 - 1:
            guard.plugin._clear_sequence = sequence + 1
            nonce = guard.plugin._clear_nonce + format(sequence + 1, "032x")
            if not pairs.token_live(guard.plugin, nonce):
                admission.update(snapshot=facts, proof_id=nonce, owner=guard.state["clear_owner"])
                guard.work[FAMILY] = admission
                metadata = {"version": 1, "can_clear": True, "kind": facts.kind, "boundary_id": str(facts.boundary),
                    "peer_label": facts.label, "proof_id": nonce, "read_id": admission["read_id"]}
    validate_wire("ClearHistoryMetadata", metadata)
    ext = copy.deepcopy(result.conversation.ext or {})
    ext.setdefault("telegram", {})["clear_history"] = metadata
    return dto.ChatsGetResult(conversation=replace(result.conversation, ext=ext))


def consume(plugin, account, params):
    saved = account.data.get("clear_history_authority") if account is not None else None
    review = params["review"]
    if (type(saved) is not dict or saved.get("proof_id") != review["proof_id"]
            or saved.get("read_id") != review["read_id"] or saved.get("snapshot") is None
            or str(saved["snapshot"].boundary) != review["boundary_id"]
            or saved["raw_params"]["chat_id"] != params["chat_id"]
            or saved["raw_params"]["account_id"] != params["account_id"]
            or saved["valid"] is not True or saved.get("published") is not True
            or saved["consumed"] or saved["expires"] <= monotonic()
            or saved["generation"] != account.data.get("clear_history_generation")
            or saved["boundary"].reads.get(saved["read_id"]) is not saved
            or saved["read_ctx"] is None or saved["read_ctx"].cancelled
            or saved["account"] is not account or saved["read_ctx"] is not saved["owner"]["parent"]
            or saved["read_ctx"].id != saved["read_id"] or saved["read_ctx"].method != READ
            or getattr(saved["read_ctx"], "_native_clear_admission", None) is not saved):
        raise rpc.Unavailable("Review this original whole chat again.")
    saved["consumed"] = True
    account.data.pop("clear_history_authority", None)
    work = account.data.get("chat_settings_work")
    if type(work) is dict and work.get(FAMILY) is saved:
        work[FAMILY] = None
    return saved


def reserve(guard):
    if pairs.proof_count(guard.plugin) >= 64:
        raise rpc.Unavailable("No original clear receipt capacity is available.")
    saved = guard.state["clear_admission"]
    receipt = {"status": "pending", "expires": None, "read_id": saved["read_id"],
        "chat_id": saved["raw_params"]["chat_id"], "kind": saved["snapshot"].kind,
        "boundary_id": str(saved["snapshot"].boundary), "peer_label": saved["snapshot"].label}
    guard.account.data.setdefault("clear_history_receipts", {})[saved["proof_id"]] = receipt
    if not hasattr(guard.plugin, "_clear_receipts"):
        guard.plugin._clear_receipts = {}
    guard.plugin._clear_receipts[saved["proof_id"]] = receipt
    saved["receipt"] = receipt
    guard.state["clear_receipt"] = receipt


def finish(guard, *, success=False):
    receipt = guard.state.get("clear_receipt")
    if receipt is not None:
        receipt["status"] = "acknowledged" if success else "unknown" if guard.state["dispatched"] else "refused"
        receipt["expires"] = None if receipt["status"] == "unknown" else monotonic() + 60


def retire(saved):
    """After actual settlement and response, retain safe collision lineage only."""
    if saved.get("working"):
        return
    saved["valid"] = False
    for key in ("snapshot", "owner", "read_guard", "final_guard", "final_params"):
        saved.pop(key, None)


def prune_receipts(plugin):
    # This run-level ledger survives SDK Account replacement/removal. Pending
    # and unknown original attempts always retain their combined64 charge.
    receipts = getattr(plugin, "_clear_receipts", {})
    for token, receipt in tuple(receipts.items()):
        if receipt["status"] not in ("pending", "unknown") and receipt["expires"] <= monotonic():
            receipts.pop(token, None)
            boundary = getattr(plugin, "_clear_boundary", None)
            saved = boundary.reads.get(receipt["read_id"]) if boundary is not None else None
            if saved is not None:
                saved["account"].data.get("clear_history_receipts", {}).pop(token, None)
                saved.pop("receipt", None)
                expire(saved)


def unknown():
    return rpc.NetworkError("History clearing may have partially completed. Review a new attempt only after the original work settles.",
        outcome="unknown", retry_safe=False)


async def execute(guard):
    saved = guard.state["clear_admission"]
    original = saved["snapshot"]
    await identity(guard)
    target = tl.InputPeerUser(*original.peer[1:]) if original.peer[0] == "user" else tl.InputPeerChat(original.peer[1])
    result = await raw_transport.raw(guard, functions.messages.GetPeerDialogsRequest([tl.InputDialogPeer(target)]))
    if observation(guard, result, target, saved["raw_params"]["chat_id"]) != original:
        raise rpc.Unavailable("This chat changed after review.")
    previous = None
    for _ in range(128):
        guard.check()  # Original N0+60/cancellation/generation, never a new lease.
        result = await raw_transport.raw(guard, functions.messages.DeleteHistoryRequest(peer=target,
            max_id=original.boundary, just_clear=True, revoke=False, min_date=None, max_date=None), mutation=True)
        wire.shape(result, tl.messages.AffectedHistory)
        for field in ("pts", "pts_count", "offset"):
            meta.number(getattr(result, field))
        offset = result.offset
        guard.state["clear_rounds"] += 1
        if offset == 0:
            guard.check()
            guard.state["acknowledged"] = True
            ack = {"clear_history": {"version": 1, "proof_id": saved["proof_id"],
                "read_id": saved["read_id"], "boundary_id": str(original.boundary)}}
            validate_wire("ClearHistoryProfileResult", ack)
            return ack
        if previous is not None and offset >= previous:
            raise unknown()
        previous = offset
    raise unknown()


async def invoke(plugin, account, client, params):
    # Only the exact consumed tuple attached by the original raw boundary enters.
    from . import sign_out
    sign_out.handler_admission(plugin,account,method if "method" in locals() else "native.direct")
    admission = handler_admission(plugin, account, METHOD)
    require(plugin)
    parent = original_parent(plugin, account, METHOD)
    validate_wire("ClearHistoryProfileParams", parent.raw_params)
    if (admission is None or admission.get("consumed") is not True or admission.get("parent") is not parent
            or admission.get("final_params") != parent.raw_params):
        raise rpc.Unavailable("Review the original whole chat again.")
    from .chat_flags import Guard, perform
    work = account.data.get("chat_settings_work")
    pool = getattr(plugin, "_chat_settings_pool", None)
    if work is not admission["owner"]["work"] or pool is None or account.id in pool["accounts"] or len(pool["accounts"]) >= 4:
        expire(admission)
        raise rpc.Unavailable("Chat settings are already busy.")
    state = {"cancelled": False, "dispatched": False, "acknowledged": False, "rejected": False,
        "started": admission["started"], "deadline": min(admission["expires"], admission["final_started"] + 60),
        "clear_final": True, "clear_admission": admission, "clear_rounds": 0, "lane_account_id": account.id}
    state["clear_owner"] = capture(plugin, account, client, work, METHOD)
    guard = Guard(plugin, account, client, work, state, ("chat.get", "chat.clear"))
    guard.check()
    reserve(guard)
    admission["final_guard"] = guard
    pool["accounts"].add(account.id)
    owned = account.data.setdefault("chat_settings_tasks", set())
    admission["working"] = True
    try:
        task = asyncio.create_task(perform(guard, pool, params, METHOD))
    except BaseException:
        finish(guard)
        admission["working"] = False
        pool["accounts"].discard(account.id)
        raise
    pool["tasks"].add(task)
    owned.add(task)
    plugin._clear_boundary.parents[parent.id] = state
    def completed(task):
        pool["tasks"].discard(task)
        owned.discard(task)
        admission["working"] = False
        plugin._clear_boundary.parents.pop(parent.id, None)
        if not task.cancelled():
            task.exception()
    task.add_done_callback(completed)
    try:
        return await asyncio.shield(task)
    except asyncio.CancelledError:
        state["cancelled"] = True
        expire(admission)
        try:
            await raw_transport.settle(task, state)
        except (Exception, asyncio.CancelledError):
            pass
        if state["dispatched"]:
            raise unknown() from None
        raise rpc.Cancelled() from None
