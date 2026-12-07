"""One original joined-peer observation and one reviewed self leave.

Wire tuples are private lineage, not authority by themselves. Actual raw work,
account lane and sync lock survive every caller/SDK cancellation until settlement.
"""
import asyncio
import copy
import secrets
import weakref
from dataclasses import dataclass
from dataclasses import replace
from time import monotonic

from contact_hub_sdk import Account, current_request, errors as rpc, types as dto
from contact_hub_sdk import chat_leave as contract
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.transport import RequestContext
from telethon import functions, types as tl
from . import chat_leave_wire as wire, raw_transport
from . import group_create as facts, group_member_admin as admin, group_member_invite as proofs
from . import profile_photos
from .group_member_ban import date as valid_date

READ, METHOD, FAMILY = "chats.get", "chats.leave", "chat_leave_view"
CAPABILITY = {"review_profile": 1, "delete": False, "kinds": ["basicGroup", "supergroup", "broadcast"]}
SIBLINGS = frozenset(("profile.get", "profile.update", "profile.photos", "contacts.info", "contacts.common_chats", "stories.list", "contacts.set", "blocked.list", "blocked.set", "lookup.username", "lookup.phone"))
_HANDLERS = None
_METHODS = tuple(METHODS[n] for n in (READ, METHOD))
_METHOD_SHAPES = tuple((n.name,n.direction,n.capability,n.timeout_seconds,n.progress,n.params,n.result) for n in _METHODS)
_TYPES = (dto.ChatsGetParams, dto.ChatsLeaveParams, dto.ChatsGetResult)


def bind_handlers(cls):
    global _HANDLERS
    if _HANDLERS is None:
        from .chat_flags import AUTHORITY_METHODS
        _HANDLERS=tuple((getattr(fn,"__ch_method__"),attr,fn,fn.__code__)
            for attr,fn in vars(cls).items() if type(getattr(fn,"__ch_method__",None)) is str
            and (getattr(fn,"__ch_method__") in AUTHORITY_METHODS | SIBLINGS | {READ,METHOD}
                or getattr(fn,"__ch_method__").startswith(("group.","members."))))


def initialize(plugin, params):
    revoke(plugin)
    plugin._chat_leave_initialize = getattr(plugin, "_create_initialize", None)
    if not hasattr(plugin, "_leave_nonce"):
        plugin._leave_nonce, plugin._leave_sequence = secrets.token_hex(16), 0


def method_facts(plugin):
    return tuple((id(METHODS.get(name)), plugin._handlers.get(name),
        getattr(getattr(plugin, plugin._handlers.get(name, ""), None), "__func__", None))
        for name in (READ, METHOD))


def supported(plugin, *, advertising=False):
    from .chat_leave_boundary import Boundary
    init, original = plugin.init_params, getattr(plugin, "_chat_leave_initialize", None)
    boundary = getattr(plugin, "_chat_leave_boundary", None)
    caps = dict(plugin.capabilities)
    if advertising: caps["chat.leave"] = copy.deepcopy(CAPABILITY)
    return (type(getattr(plugin,"accounts",None)) is dict
        and type(original) is tuple and len(original) == 8 and original[0] is init
        and original[1] is plugin._conn
        and original[2:6] == (plugin.api_version, plugin.version, getattr(init, "api_version", None), plugin.core_api_version)
        and type(init) is dto.InitializeParams and type(plugin.manifest) is dto.Manifest
        and original[6] is plugin.manifest
        and original[7] == (plugin.manifest.id, plugin.manifest.api_version, plugin.manifest.version)
        and plugin.manifest.api_version == plugin.api_version and plugin.manifest.version == plugin.version
        and type(plugin.core_api_version) is tuple and plugin.core_api_version[:1] == (1,)
        and len(plugin.core_api_version) == 3 and plugin.core_api_version[1] >= 13
        and contract.declarations_supported(init.api_version, plugin.api_version, caps, plugin._handlers)
        and type(boundary) is Boundary and boundary.conn is plugin._conn and boundary.live()
        and _HANDLERS is not None and all(plugin._handlers.get(name) == attr
            and getattr(getattr(plugin, attr, None), "__func__", None) is fn and fn.__code__ is code
            for name, attr, fn, code in _HANDLERS)
        and tuple(METHODS.get(n) for n in (READ, METHOD)) == _METHODS
        and all(METHODS.get(n) is old for n, old in zip((READ, METHOD), _METHODS))
        and tuple((n.name,n.direction,n.capability,n.timeout_seconds,n.progress,n.params,n.result) for n in _METHODS)==_METHOD_SHAPES
        and (_METHODS[0].timeout_seconds, _METHODS[0].progress, _METHODS[0].capability) == (60, False, "chat.get")
        and (_METHODS[1].timeout_seconds, _METHODS[1].progress, _METHODS[1].capability) == (60, False, "chat.leave")
        and (dto.ChatsGetParams, dto.ChatsLeaveParams, dto.ChatsGetResult) == _TYPES
        and wire.pinned())


def unavailable_metadata():
    return {"version": 1, "can_leave": False, "kind": None, "peer_label": None, "proof_id": None, "read_id": None}


def expire(saved):
    saved["valid"] = False
    timer = saved.pop("timer", None)
    if timer is not None: timer.cancel()
    account = saved["account"]
    if account.data.get("chat_leave_authority") is saved:
        account.data.pop("chat_leave_authority", None)
    work = account.data.get("chat_settings_work") or {}
    if work.get(FAMILY) is saved: work[FAMILY] = None
    if not saved.get("working") and not saved.get("receipt"):
        boundary = saved["boundary"]
        if boundary.reads.get(saved.get("read_id")) is saved:
            boundary.reads.pop(saved["read_id"], None)


def revoke(plugin, account_id=None, *, preserve=None):
    boundary = getattr(plugin, "_chat_leave_boundary", None)
    for account in plugin.accounts.values():
        if account_id is not None and account.id != account_id: continue
        generation = account.data.get("chat_leave_generation", 0) + 1
        account.data["chat_leave_generation"] = generation
        if boundary is not None:
            for saved in tuple(boundary.reads.values()):
                if saved["account"] is account and saved is not preserve: expire(saved)
        saved = account.data.get("chat_leave_authority")
        if saved is not None and saved is not preserve: expire(saved)
        if preserve is not None and preserve["account"] is account:
            preserve["publication_generation"] = generation


def invalidate(account):
    if getattr(account, "plugin", None) is not None: revoke(account.plugin, account.id)


async def drain(account):
    tasks = tuple(account.data.get("chat_leave_tasks", ()))
    if tasks: await raw_transport.settle(asyncio.gather(*tasks, return_exceptions=True), {"cancelled": False})


def prune_receipts(plugin):
    for token, receipt in tuple(getattr(plugin, "_chat_leave_receipts", {}).items()):
        if receipt["status"] not in ("pending", "unknown") and receipt["expires"] <= monotonic():
            plugin._chat_leave_receipts.pop(token, None)
            saved = receipt["saved"]
            saved.pop("receipt", None)
            expire(saved)


def admit(plugin, account, started):
    saved = {"account": account, "boundary": plugin._chat_leave_boundary,
        "generation": account.data["chat_leave_generation"], "publication_generation": account.data["chat_leave_generation"],
        "started": started, "expires": started+60, "valid": True, "consumed": False,
        "read_id": None, "proof_id": None, "snapshot": None}
    saved["timer"] = asyncio.get_running_loop().call_later(max(0, saved["expires"]-monotonic()), expire, saved)
    account.data["chat_leave_authority"] = saved
    return saved


def handler_admission(plugin, account, method):
    from . import folder_rules
    folder_rules.handler_admission(plugin, account, method)
    from . import pinned_order
    pinned_order.handler_admission(plugin, account, method)
    if plugin is None or type(getattr(plugin,"accounts",None)) is not dict:return None
    ctx = current_request()
    saved = getattr(ctx, "_native_chat_leave", None)
    if (type(saved) is dict and saved.get("account") is account
            and saved.get("parent") is ctx and ctx.method == method
            and saved["boundary"].reads.get(saved.get("read_id")) is saved):
        return saved
    aid = getattr(account,"id",None)
    revoke(plugin, aid if type(aid) is str and plugin.accounts.get(aid) is account else None)
    return None


_IDENTITY_KEYS = ("sender", "conn", "init", "negotiated", "caps", "boundary", "data", "params", "lock", "work", "client")
_FACT_KEYS = ("methods", "handshake", "cap_values", "account_facts", "self_key")


def reference(value):
    try: return (True,weakref.ref(value))
    except TypeError: return (False,value)


def same_reference(saved,value):
    return (saved[1]() if saved[0] else saved[1]) is value


def freeze_read_owner(saved):
    owner = saved.get("owner")
    if owner is None or "identities" in owner: return
    # Completed read Task/lock/sender/network handles are not proof resources.
    # Weak original task identities prevent a replacement handle from settling
    # a later final, without retaining those workers during human review.
    saved["owner"] = {"identities": {k:reference(owner[k]) for k in _IDENTITY_KEYS},
        "transport": tuple(reference(v) for v in owner["transport"]),
        **{k:owner[k] for k in _FACT_KEYS}}


def consume(plugin, account, params):
    saved = account.data.get("chat_leave_authority")
    if (type(saved) is not dict or saved.get("valid") is not True or saved["consumed"]
            or saved.get("published") is not True or saved["expires"] <= monotonic()
            or saved.get("snapshot") is None or saved.get("chat_id") != params["chat_id"] or saved.get("proof_id") != params["review"]["proof_id"]
            or saved.get("read_id") != params["review"]["read_id"]
            or saved["account"] is not account or saved["boundary"].reads.get(saved["read_id"]) is not saved
            or saved["read_ctx"].cancelled or saved["read_ctx"].raw_params != saved["raw_params"]
            or saved["read_ctx"].raw_params is not saved["read_raw_object"]
            or saved["read_ctx"].id != saved["read_id"] or saved["read_ctx"].method != READ
            or getattr(saved["read_ctx"], "_native_chat_leave", None) is not saved
            or saved["publication_generation"] != account.data.get("chat_leave_generation")):
        raise rpc.Unavailable("Read this original joined peer again.")
    saved["consumed"] = True
    account.data.pop("chat_leave_authority", None)
    work = account.data.get("chat_settings_work") or {}
    if work.get(FAMILY) is saved: work[FAMILY] = None
    return saved


class Guard:
    def __init__(self, plugin, account, client, work, state):
        self.plugin, self.account, self.client, self.work, self.state = plugin, account, client, work, state
        ctx = current_request()
        self.task = None
        self.owner = state["chat_leave_owner"] = {
            "parent": ctx, "sender": getattr(client, "_sender", None), "conn": plugin._conn,
            "init": plugin.init_params, "negotiated": plugin._chat_leave_initialize,
            "methods": method_facts(plugin), "handshake": admin.handshake(plugin),
            "caps": plugin.capabilities, "cap_values": facts.cap_facts(plugin.capabilities),
            "boundary": plugin._chat_leave_boundary, "data": account.data, "params": account.params,
            "account_facts": facts.account_facts(account), "lock": account.data.get("sync_lock"),
            "self_key": copy.deepcopy(account.data.get("chat_settings_self_key")),
            "transport": facts.transport_refs(client), "raw_params": copy.deepcopy(ctx.raw_params),
            "ctx_params": ctx.raw_params, "raw_id": ctx.id, "method": ctx.method,
            "generation": account.data.get("chat_leave_generation"), "work": work, "client": client}

    def check(self):
        o, p, a, c, s = self.owner, self.plugin, self.account, self.client, self.state
        ctx, sender, saved = o["parent"], o["sender"], s["admission"]
        if monotonic() >= s["deadline"]: raise rpc.RpcTimeout()
        if s["cancelled"] or (s.get("base_state") or {}).get("cancelled") or ctx.cancelled or self.task is not None and self.task.cancelling(): raise rpc.Cancelled()
        if (not supported(p) or p.accounts.get(a.id) is not a or type(a) is not Account or a.plugin is not p
                or a.id != s["account_id"] or a.running is not True or a.state != "connected"
                or a.data is not o["data"] or a.params is not o["params"] or type(a.params) is not dto.AccountStartParams
                or a.params.account_id != a.id or facts.account_facts(a) != o["account_facts"]
                or a.data.get("client") is not c or a.data.get("chat_settings_work") is not self.work
                or a.data.get("chat_settings_ready") is not True or a.data.get("chat_settings_self_key") != o["self_key"]
                or a.data.get("sync_lock") is not o["lock"] or type(o["lock"]) is not asyncio.Lock
                or a.data.get("chat_leave_generation") != o["generation"]
                or p._conn is not o["conn"] or p.init_params is not o["init"] or p._chat_leave_initialize is not o["negotiated"]
                or p._chat_leave_boundary is not o["boundary"] or p.capabilities is not o["caps"]
                or facts.cap_facts(p.capabilities) != o["cap_values"] or method_facts(p) != o["methods"]
                or admin.handshake(p) != o["handshake"]
                or type(ctx) is not RequestContext or ctx.method != o["method"] or ctx.account is not a
                or type(ctx.id) is not int or ctx.id != o["raw_id"] or ctx.raw_params is not o["ctx_params"]
                or ctx.raw_params != o["raw_params"] or ctx.conn is not o["conn"] or ctx.conn.closed or ctx.conn._done_reading
                or ctx.conn._inflight.get(ctx.id, (None, None))[1] is not ctx
                or getattr(ctx, "_native_chat_leave", None) is not saved or saved.get("parent") is not ctx
                or not saved["valid"] or saved["expires"] <= monotonic()
                or saved["publication_generation"] != a.data.get("chat_leave_generation")
                or saved["boundary"].reads.get(saved["read_id"]) is not saved
                or getattr(c, "_sender", None) is not sender or type(sender) is not raw_transport.MTProtoSender
                or any(x is None for x in o["transport"])
                or any(x is not y for x,y in zip(facts.transport_refs(c), o["transport"]))
                or sender._user_connected is not True or sender._reconnecting is not False
                or getattr(o["transport"][0], "_connected", None) is not True
                or type(c._request_retries) is not int or c._request_retries != 0
                or type(c._connection_retries) is not int or c._connection_retries != 0
                or c._auto_reconnect is not False or type(c.flood_sleep_threshold) is not int or c.flood_sleep_threshold != 0):
            raise rpc.Unavailable("The original joined peer interval is unavailable.")
        key = o["self_key"]
        if type(key) is not tuple or len(key) != 2 or any(type(v) is not int for v in key) or not 0 < key[0] < 2**63 or not -(2**63) <= key[1] < 2**63 or key[1] == 0:
            raise rpc.AuthRequired()
        if s["final"]:
            old = saved["owner"]
            if (saved["read_ctx"].cancelled or saved["read_ctx"] is not saved["original_read_ctx"]
                    or getattr(saved["read_ctx"], "_native_chat_leave", None) is not saved
                    or saved["read_ctx"].raw_params != saved["raw_params"]
                    or saved["read_ctx"].raw_params is not saved["read_raw_object"]
                    or any(not same_reference(old["identities"][k],o[k]) for k in _IDENTITY_KEYS)
                    or any(o[k] != old[k] for k in _FACT_KEYS)
                    or any(not same_reference(ref,v) for ref,v in zip(old["transport"],o["transport"]))):
                raise rpc.Unavailable("The original joined peer observation changed.")


class Unsupported(Exception):
    """Ordinary safe getter remains useful, but cannot issue leave authority."""


@dataclass(frozen=True, repr=False)
class Facts:
    self_facts: tuple
    peer: tuple
    kind: str
    label: str
    role: str


def number(value, *, positive=False):
    if type(value) is not int or not (0 < value < 2**63 if positive else 0 <= value < 2**31):
        raise wire.fail()
    return value


def label(value):
    if type(value) is not str or not value.strip() or len(value.encode('utf-8'))>32768 or '\0' in value:
        raise wire.fail()
    return value


def self_user(row, key):
    wire.validate(row)
    value = profile_photos.user(row,key[0],key[1],own=True)
    if row.id%1000==0 or row.id in (1271266957,708513):raise wire.fail()
    return value


async def fresh_self_user(guard):
    rows=await raw_transport.raw(guard,functions.users.GetUsersRequest([tl.InputUserSelf()]))
    if type(rows) is not list or len(rows)!=1:raise wire.fail()
    self_user(rows[0],guard.owner['self_key'])
    return rows[0]


async def identity(guard):
    return self_user(await fresh_self_user(guard),guard.owner['self_key'])


def auxiliaries(guard, users, chats, own):
    if type(users) is not list or type(chats) is not list or len(users)>256 or len(chats)>256:raise wire.fail()
    seen=set(); own_present=False
    for row in users:
        if type(row) is not tl.User:raise wire.fail()
        uid=number(row.id,positive=True)
        if uid in seen:raise wire.fail()
        seen.add(uid)
        if uid==guard.owner['self_key'][0]:
            if self_user(row,guard.owner['self_key'])!=own:raise wire.fail()
            own_present=True
        elif row.is_self is not False or row.min is not False or row.deleted is not False:raise wire.fail()
    seen=set()
    for row in chats:
        if type(row) not in (tl.Chat,tl.Channel):raise wire.fail()
        key=('channel' if type(row) is tl.Channel else 'chat',number(row.id,positive=True))
        if key in seen:raise wire.fail()
        seen.add(key)
        if getattr(row,'min',False) is not False:raise wire.fail()
    return own_present


async def input_peer(guard, chat_id):
    if not contract.canonical_chat_id(chat_id):raise Unsupported()
    from telethon import utils
    real,kind=utils.resolve_id(int(chat_id))
    if kind is tl.PeerChat:return tl.InputPeerChat(real)
    if kind is not tl.PeerChannel:raise Unsupported()
    cached=guard.client._mb_entity_cache.get(real)
    target=cached._as_input_peer() if cached is not None else None
    if target is not None and (type(target) is not tl.InputPeerChannel or target.channel_id!=real):raise wire.fail()
    if target is None:
        try:
            target=await raw_transport.settle(utils.maybe_async(guard.client.session.get_input_entity(tl.PeerChannel(real))),guard.state)
        except ValueError:raise Unsupported() from None
        guard.check()
    if type(target) is not tl.InputPeerChannel or target.channel_id!=real:raise wire.fail()
    proofs.hash_value(target.access_hash)
    return target


def entity_facts(row,target):
    if type(target) is tl.InputPeerChat:
        if type(row) is not tl.Chat or row.id!=target.chat_id:raise wire.fail()
        if row.creator is not False or row.left is not False or row.deactivated is not False or row.migrated_to is not None:raise Unsupported()
        number(row.participants_count,positive=True);number(row.version);valid_date(row.date)
        facts.rights(row.admin_rights,admin_rights=True);facts.rights(row.default_banned_rights)
        return ('chat',row.id),'basicGroup',label(row.title)
    if type(row) is not tl.Channel or row.id!=target.channel_id or row.access_hash!=target.access_hash:raise wire.fail()
    if (row.creator is not False or row.left is not False or row.min is not False
            or any(getattr(row,k) is not False for k in ('forum','gigagroup','monoforum','forum_tabs','forum_sidebar','has_geo'))
            or any(getattr(row,k) is not None for k in ('subscription_until_date','linked_monoforum_id','linked_community_id'))
            or row.send_paid_messages_stars not in (None,0)):
        raise Unsupported()
    valid_date(row.date)
    if type(row.megagroup) is not bool or type(row.broadcast) is not bool or row.megagroup==row.broadcast:raise wire.fail()
    facts.rights(row.admin_rights,admin_rights=True);facts.rights(row.banned_rights);facts.rights(row.default_banned_rights)
    if row.banned_rights is not None:raise Unsupported()
    return ('channel',row.id,proofs.hash_value(row.access_hash)),('supergroup' if row.megagroup else 'broadcast'),label(row.title)


def target_entity(chats,target):
    expected=tl.Chat if type(target) is tl.InputPeerChat else tl.Channel
    ident=target.chat_id if expected is tl.Chat else target.channel_id
    rows=[row for row in chats if type(row) is expected and row.id==ident]
    if len(rows)!=1:raise wire.fail()
    return rows[0]


def membership(guard,result,target,own):
    wire.validate(result)
    own_present=auxiliaries(guard,result.users,result.chats,own)
    if type(result) is tl.messages.ChatFull:
        row=target_entity(result.chats,target); peer,kind,title=entity_facts(row,target)
        full=result.full_chat
        if type(target) is tl.InputPeerChat:
            if type(full) is not tl.ChatFull or full.id!=target.chat_id:raise wire.fail()
            roster=full.participants
            if type(roster) is not tl.ChatParticipants or roster.chat_id!=target.chat_id:raise Unsupported()
            number(roster.version);seen=set();roles=[]
            for participant in roster.participants:
                if type(participant) not in (tl.ChatParticipant,tl.ChatParticipantAdmin,tl.ChatParticipantCreator):raise wire.fail()
                uid=number(participant.user_id,positive=True)
                if uid in seen:raise wire.fail()
                seen.add(uid)
                if type(participant) is not tl.ChatParticipantCreator:valid_date(participant.date)
                if uid==guard.owner['self_key'][0]:roles.append(type(participant))
            if len(roles)!=1 or roles[0] is tl.ChatParticipantCreator:raise Unsupported()
            role='admin' if roles[0] is tl.ChatParticipantAdmin else 'member'
            return Facts(own,peer,kind,title,role)
        if type(full) is not tl.ChannelFull or full.id!=target.channel_id:raise wire.fail()
        if (full.migrated_from_chat_id is not None or full.migrated_from_max_id is not None
                or full.paid_messages_available is not False or full.send_paid_messages_stars not in (None,0)):
            raise Unsupported()
        return peer,kind,title
    if type(result) is not tl.channels.ChannelParticipant or not own_present:raise wire.fail()
    participant=result.participant
    if type(participant) not in (tl.ChannelParticipant,tl.ChannelParticipantSelf,tl.ChannelParticipantAdmin):raise Unsupported()
    if participant.user_id!=guard.owner['self_key'][0] or type(participant.user_id) is not int:raise wire.fail()
    valid_date(participant.date)
    if getattr(participant,'subscription_until_date',None) is not None:raise Unsupported()
    if type(participant) is tl.ChannelParticipantAdmin:
        facts.rights(participant.admin_rights,admin_rights=True)
        if participant.is_self is not True:raise wire.fail()
    return 'admin' if type(participant) is tl.ChannelParticipantAdmin else 'member'


async def observation(guard,chat_id):
    own=await identity(guard)
    target=await input_peer(guard,chat_id)
    result=await raw_transport.raw(guard,functions.messages.GetPeerDialogsRequest([tl.InputDialogPeer(target)]))
    wire.validate(result)
    if type(result) is not tl.messages.PeerDialogs:raise wire.fail()
    auxiliaries(guard,result.users,result.chats,own)
    from .mapping import peer_id
    if len(result.dialogs)!=1 or type(result.dialogs[0]) is not tl.Dialog:raise wire.fail()
    dialog=result.dialogs[0]
    if peer_id(dialog.peer)!=chat_id or type(dialog.peer) is not (tl.PeerChat if type(target) is tl.InputPeerChat else tl.PeerChannel):raise wire.fail()
    if dialog.view_forum_as_messages is not False:raise Unsupported()
    for field in ('top_message','read_inbox_max_id','read_outbox_max_id','unread_count','unread_mentions_count','unread_reactions_count','unread_poll_votes_count'):number(getattr(dialog,field))
    if type(result.state) is not tl.updates.State:raise wire.fail()
    for field in ('pts','qts','seq','unread_count'):number(getattr(result.state,field))
    valid_date(result.state.date)
    seen=set()
    for message in result.messages:
        if type(message) not in (tl.Message,tl.MessageService) or peer_id(message.peer_id)!=chat_id:raise wire.fail()
        mid=number(message.id,positive=True)
        if mid in seen:raise wire.fail()
        seen.add(mid);valid_date(message.date)
    entity_facts(target_entity(result.chats,target),target)
    if type(target) is tl.InputPeerChat:
        full=await raw_transport.raw(guard,functions.messages.GetFullChatRequest(target.chat_id))
        snapshot=membership(guard,full,target,own)
    else:
        channel=tl.InputChannel(target.channel_id,target.access_hash)
        full=await raw_transport.raw(guard,functions.channels.GetFullChannelRequest(channel))
        peer,kind,title=membership(guard,full,target,own)
        participant=await raw_transport.raw(guard,functions.channels.GetParticipantRequest(channel,tl.InputPeerSelf()))
        role=membership(guard,participant,target,own)
        snapshot=Facts(own,peer,kind,title,role)
    # Dialog and full observations agree; no mutable entity is a retained proof.
    if entity_facts(target_entity(result.chats,target),target)!=(snapshot.peer,snapshot.kind,snapshot.label):raise wire.fail()
    if await identity(guard)!=own:raise wire.fail()
    return snapshot


def issue(guard,result,snapshot):
    saved=guard.state['admission'];meta=unavailable_metadata()
    guard.check()
    if snapshot is not None:
        conv=result.conversation
        if (conv.id!=saved['chat_id'] or conv.kind!=('channel' if snapshot.kind=='broadcast' else 'group') or conv.title!=snapshot.label):raise wire.fail()
        if saved.get('issue_allowed',True) and proofs.proof_count(guard.plugin)<=64:
            sequence=guard.plugin._leave_sequence
            if type(sequence) is int and 0<=sequence<2**128-1:
                guard.plugin._leave_sequence=sequence+1
                token=guard.plugin._leave_nonce+format(sequence+1,'032x')
                if not proofs.token_live(guard.plugin,token):
                    saved.update(snapshot=snapshot,proof_id=token,owner=guard.owner)
                    guard.work[FAMILY]=saved
                    meta={'version':1,'can_leave':True,'kind':snapshot.kind,'peer_label':snapshot.label,'proof_id':token,'read_id':saved['read_id']}
    contract.validate_wire('ChatLeaveMetadata',meta)
    ext=copy.deepcopy(result.conversation.ext or {});ext.setdefault('telegram',{})['chat_leave']=meta
    return dto.ChatsGetResult(conversation=replace(result.conversation,ext=ext))


async def publish(base,result):
    saved=handler_admission(base.plugin,base.account,READ)
    if saved is None or not supported(base.plugin):return result
    state=saved['job'];guard=state['guard'];guard.task=asyncio.current_task()
    try:
        try:snapshot=await observation(guard,saved['chat_id'])
        except Unsupported:snapshot=None
        guard.check();value=issue(guard,result,snapshot);state['success']=True
        return value
    except (Exception,asyncio.CancelledError):
        expire(saved)
        raise rpc.Unavailable('The original joined peer could not be read.') from None
    finally:
        state['settled']=True


def attach_job(base):
    saved=handler_admission(base.plugin,base.account,READ)
    if saved is None or not supported(base.plugin):return
    state=saved['job'];state['base_state']=base.state
    state['deadline']=min(state['deadline'],base.state['deadline'])
    base.state['deadline']=state['deadline']
    guard=Guard(base.plugin,base.account,base.client,base.work,state)
    state['guard']=guard;base.state['leave_guard']=guard
    guard.check()


def unknown():
    return rpc.Unavailable('Leaving may have occurred. This action is not retried.',outcome='unknown',retry_safe=False)


async def execute(guard):
    saved=guard.state['admission'];snapshot=saved['snapshot']
    current=await observation(guard,saved['chat_id'])
    if current!=snapshot:raise rpc.Unavailable('The reviewed membership changed.')
    if snapshot.peer[0]=='chat':
        request=functions.messages.DeleteChatUserRequest(snapshot.peer[1],tl.InputUserSelf(),revoke_history=False)
    else:request=functions.channels.LeaveChannelRequest(tl.InputChannel(snapshot.peer[1],snapshot.peer[2]))
    wire.validate(request)
    result=await raw_transport.raw(guard,request,mutation=True)
    wire.validate(result)
    if type(result) not in (tl.Updates,tl.UpdatesCombined):raise wire.fail()
    auxiliaries(guard,result.users,result.chats,snapshot.self_facts)
    valid_date(result.date)
    updates=set()
    for update in result.updates:
        encoded=bytes(update)
        if encoded in updates:raise wire.fail()
        updates.add(encoded)
        if type(update) is tl.UpdateChannel:number(update.channel_id,positive=True)
        if type(update) is tl.UpdateChatParticipants:
            roster=update.participants
            if type(roster) is not tl.ChatParticipants:raise wire.fail()
            number(roster.chat_id,positive=True);number(roster.version);uids=set()
            for row in roster.participants:
                uid=number(row.user_id,positive=True)
                if uid in uids:raise wire.fail()
                uids.add(uid)
    if snapshot.peer[0]=='channel':
        for row in result.chats:
            if type(row) is tl.Channel and row.id==snapshot.peer[1] and row.access_hash!=snapshot.peer[2]:raise wire.fail()
    for field in ('seq',):number(getattr(result,field))
    if type(result) is tl.UpdatesCombined:
        number(result.seq_start)
        if result.seq_start>result.seq:raise wire.fail()
    guard.check()
    return {'chat_leave':{'version':1,'proof_id':saved['proof_id'],'read_id':saved['read_id']}}


async def perform(guard):
    guard.task=asyncio.current_task();state=guard.state;locked=False
    try:
        async with asyncio.timeout_at(state['deadline']):
            guard.check()
            await raw_transport.settle(guard.owner['lock'].acquire(),state);locked=True
            guard.check();result=await execute(guard);guard.check();state['success']=True
            return result
    except (Exception,asyncio.CancelledError):
        raise unknown() from None
    finally:
        if locked:guard.owner['lock'].release()


async def invoke(plugin,account,client,params):
    from . import sign_out
    sign_out.handler_admission(plugin,account,method if "method" in locals() else "native.direct")
    saved=handler_admission(plugin,account,METHOD);ctx=current_request()
    if (not supported(plugin) or type(ctx) is not RequestContext or type(saved) is not dict
            or saved.get('parent') is not ctx or saved['account'] is not account
            or params.account_id!=account.id or not saved['consumed']):
        raise rpc.Unavailable('Review the original joined peer again.')
    state=saved['job']
    from .chat_flags import original_work
    work=original_work(plugin,account,client)
    guard=Guard(plugin,account,client,work,state);state['guard']=guard;guard.check()
    if proofs.proof_count(plugin)>=64:raise rpc.Unavailable()
    receipt={'status':'pending','expires':None,'saved':saved}
    plugin.__dict__.setdefault('_chat_leave_receipts',{})[saved['proof_id']]=receipt;saved['receipt']=receipt
    task=asyncio.create_task(perform(guard));state['task']=task;saved['working']=True
    owned=account.data.setdefault('chat_leave_tasks',set());owned.add(task)
    pool=plugin._chat_settings_pool;pool['tasks'].add(task)
    try:
        result=await raw_transport.settle(task,state);guard.check();return result
    finally:
        if task.done():
            owned.discard(task);pool['tasks'].discard(task);saved['working']=False;state['settled']=True
            # Keep original receipt non-evictable until its actual SDK writer
            # publishes an admissible ACK; caller/source loss can still fence it.
            receipt['status']='pending' if state['success'] else 'unknown'
            receipt['expires']=None
