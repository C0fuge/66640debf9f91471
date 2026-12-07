"""One original main-list observation and one reviewed complete permutation.

Wire tuples are private lineage, not authority by themselves. Actual raw work,
account lane and sync lock survive every caller/SDK cancellation until settlement.
"""
import asyncio
import copy
import secrets
import weakref
from dataclasses import dataclass
from time import monotonic

from contact_hub_sdk import Account, current_request, errors as rpc, types as dto
from contact_hub_sdk import pinned_order as contract
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.transport import RequestContext
from telethon import functions, types as tl
from . import pinned_order_wire as wire, raw_transport
from . import group_create as facts, group_member_admin as admin, group_member_invite as proofs
from . import profile_photos
from .group_member_ban import date as valid_date

READ, METHOD, FAMILY = "chats.preview_pinned_order", "chats.reorder_pinned", "pinned_order_view"
CAPABILITY = {"review_profile": 1, "folder": "inbox", "force": False}
SIBLINGS = frozenset(("profile.get", "profile.update", "profile.photos", "contacts.info", "contacts.common_chats", "stories.list", "contacts.set", "blocked.list", "blocked.set", "lookup.username", "lookup.phone"))
_HANDLERS = None
_RAW_IMPLEMENTATIONS = tuple((name,getattr(raw_transport,name),getattr(raw_transport,name).__code__)
    for name in ('raw','owner','settle','received_exception','received_error'))
_METHODS = tuple(METHODS[n] for n in (READ, METHOD))
_METHOD_SHAPES = tuple((n.name,n.direction,n.capability,n.timeout_seconds,n.progress,n.params,n.result) for n in _METHODS)
_TYPES = (dto.PinnedOrderReadParams, dto.ChatsReorderPinnedParams, dto.PinnedOrderPreviewResult)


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
    plugin._pinned_order_initialize = getattr(plugin, "_create_initialize", None)
    if not hasattr(plugin, "_pinned_nonce"):
        plugin._pinned_nonce, plugin._pinned_sequence = secrets.token_hex(16), 0


def method_facts(plugin):
    return tuple((id(METHODS.get(name)), plugin._handlers.get(name),
        getattr(getattr(plugin, plugin._handlers.get(name, ""), None), "__func__", None))
        for name in (READ, METHOD))


def supported(plugin, *, advertising=False):
    from .pinned_order_boundary import Boundary
    init, original = plugin.init_params, getattr(plugin, "_pinned_order_initialize", None)
    boundary = getattr(plugin, "_pinned_order_boundary", None)
    caps = dict(plugin.capabilities)
    if advertising: caps.update({"chat.reorder_pinned": copy.deepcopy(CAPABILITY), "chat.reorder_pinned.preview": True})
    return (type(getattr(plugin,"accounts",None)) is dict
        and type(original) is tuple and len(original) == 8 and original[0] is init
        and original[1] is plugin._conn
        and original[2:6] == (plugin.api_version, plugin.version, getattr(init, "api_version", None), plugin.core_api_version)
        and type(init) is dto.InitializeParams and type(plugin.manifest) is dto.Manifest
        and original[6] is plugin.manifest
        and original[7] == (plugin.manifest.id, plugin.manifest.api_version, plugin.manifest.version)
        and plugin.manifest.api_version == plugin.api_version and plugin.manifest.version == plugin.version
        and type(plugin.core_api_version) is tuple and plugin.core_api_version[:1] == (1,)
        and len(plugin.core_api_version) == 3 and plugin.core_api_version[1] >= 14
        and contract.declarations_supported(init.api_version, plugin.api_version, caps, plugin._handlers)
        and type(boundary) is Boundary and boundary.conn is plugin._conn and boundary.live()
        and _HANDLERS is not None and all(plugin._handlers.get(name) == attr
            and getattr(getattr(plugin, attr, None), "__func__", None) is fn and fn.__code__ is code
            for name, attr, fn, code in _HANDLERS)
        and tuple(METHODS.get(n) for n in (READ, METHOD)) == _METHODS
        and all(METHODS.get(n) is old for n, old in zip((READ, METHOD), _METHODS))
        and tuple((n.name,n.direction,n.capability,n.timeout_seconds,n.progress,n.params,n.result) for n in _METHODS)==_METHOD_SHAPES
        and (_METHODS[0].timeout_seconds, _METHODS[0].progress, _METHODS[0].capability) == (60, False, "chat.reorder_pinned.preview")
        and (_METHODS[1].timeout_seconds, _METHODS[1].progress, _METHODS[1].capability) == (60, False, "chat.reorder_pinned")
        and (dto.PinnedOrderReadParams, dto.ChatsReorderPinnedParams, dto.PinnedOrderPreviewResult) == _TYPES
        and all(getattr(raw_transport,name) is fn and fn.__code__ is code for name,fn,code in _RAW_IMPLEMENTATIONS)
        and wire.pinned())


def unavailable_metadata():
    return {"version": 1, "can_reorder": False, "items": [], "proof_id": None, "read_id": None}


def expire(saved):
    saved["valid"] = False
    timer = saved.pop("timer", None)
    if timer is not None: timer.cancel()
    account = saved["account"]
    if account.data.get("pinned_order_authority") is saved:
        account.data.pop("pinned_order_authority", None)
    work = account.data.get("chat_settings_work") or {}
    if work.get(FAMILY) is saved: work[FAMILY] = None
    if not saved.get("working") and not saved.get("receipt"):
        boundary = saved["boundary"]
        if boundary.reads.get(saved.get("read_id")) is saved:
            boundary.reads.pop(saved["read_id"], None)


def revoke(plugin, account_id=None, *, preserve=None):
    boundary = getattr(plugin, "_pinned_order_boundary", None)
    for account in plugin.accounts.values():
        if account_id is not None and account.id != account_id: continue
        generation = account.data.get("pinned_order_generation", 0) + 1
        account.data["pinned_order_generation"] = generation
        if boundary is not None:
            for saved in tuple(boundary.reads.values()):
                if saved["account"] is account and saved is not preserve: expire(saved)
        saved = account.data.get("pinned_order_authority")
        if saved is not None and saved is not preserve: expire(saved)
        if preserve is not None and preserve["account"] is account:
            preserve["publication_generation"] = generation


def invalidate(account):
    if getattr(account, "plugin", None) is not None: revoke(account.plugin, account.id)


async def drain(account):
    tasks = tuple(account.data.get("pinned_order_tasks", ()))
    if tasks: await raw_transport.settle(asyncio.gather(*tasks, return_exceptions=True), {"cancelled": False})


def prune_receipts(plugin):
    for token, receipt in tuple(getattr(plugin, "_pinned_order_receipts", {}).items()):
        if receipt["status"] not in ("pending", "unknown") and receipt["expires"] <= monotonic():
            plugin._pinned_order_receipts.pop(token, None)
            saved = receipt["saved"]
            saved.pop("receipt", None)
            expire(saved)


def admit(plugin, account, started):
    saved = {"account": account, "boundary": plugin._pinned_order_boundary,
        "generation": account.data["pinned_order_generation"], "publication_generation": account.data["pinned_order_generation"],
        "started": started, "expires": started+60, "valid": True, "consumed": False,
        "read_id": None, "proof_id": None, "snapshot": None}
    saved["timer"] = asyncio.get_running_loop().call_later(max(0, saved["expires"]-monotonic()), expire, saved)
    account.data["pinned_order_authority"] = saved
    return saved


def handler_admission(plugin, account, method):
    from . import folder_rules
    folder_rules.handler_admission(plugin, account, method)
    if plugin is None or type(getattr(plugin,"accounts",None)) is not dict:return None
    ctx = current_request()
    saved = getattr(ctx, "_native_pinned_order", None)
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
    saved = account.data.get("pinned_order_authority")
    if (type(saved) is not dict or saved.get("valid") is not True or saved["consumed"]
            or saved.get("published") is not True or saved["expires"] <= monotonic()
            or saved.get("snapshot") is None or saved.get("proof_id") != params["review"]["proof_id"]
            or saved.get("read_id") != params["review"]["read_id"]
            or saved["account"] is not account or saved["boundary"].reads.get(saved["read_id"]) is not saved
            or saved["read_ctx"].cancelled or saved["read_ctx"].raw_params != saved["raw_params"]
            or saved["read_ctx"].raw_params is not saved["read_raw_object"]
            or saved["read_ctx"].id != saved["read_id"] or saved["read_ctx"].method != READ
            or getattr(saved["read_ctx"], "_native_pinned_order", None) is not saved
            or saved["publication_generation"] != account.data.get("pinned_order_generation")):
        raise rpc.Unavailable("Read this original pinned order again.")
    original = [item.chat_id for item in saved['snapshot'].items]
    if params['chat_ids'] == original or len(params['chat_ids']) != len(original) or set(params['chat_ids']) != set(original):
        raise rpc.InvalidParams('Submit one changed complete original pinned order.')
    saved['submitted'] = tuple(params['chat_ids'])
    saved["consumed"] = True
    account.data.pop("pinned_order_authority", None)
    work = account.data.get("chat_settings_work") or {}
    if work.get(FAMILY) is saved: work[FAMILY] = None
    return saved


class Guard:
    def __init__(self, plugin, account, client, work, state):
        self.plugin, self.account, self.client, self.work, self.state = plugin, account, client, work, state
        ctx = current_request()
        self.task = None
        self.owner = state["pinned_order_owner"] = {
            "parent": ctx, "sender": getattr(client, "_sender", None), "conn": plugin._conn,
            "init": plugin.init_params, "negotiated": plugin._pinned_order_initialize,
            "methods": method_facts(plugin), "handshake": admin.handshake(plugin),
            "caps": plugin.capabilities, "cap_values": facts.cap_facts(plugin.capabilities),
            "boundary": plugin._pinned_order_boundary, "data": account.data, "params": account.params,
            "account_facts": facts.account_facts(account), "lock": account.data.get("sync_lock"),
            "self_key": copy.deepcopy(account.data.get("chat_settings_self_key")),
            "transport": facts.transport_refs(client), "raw_params": copy.deepcopy(ctx.raw_params),
            "ctx_params": ctx.raw_params, "raw_id": ctx.id, "method": ctx.method,
            "generation": account.data.get("pinned_order_generation"), "work": work, "client": client}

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
                or a.data.get("pinned_order_generation") != o["generation"]
                or p._conn is not o["conn"] or p.init_params is not o["init"] or p._pinned_order_initialize is not o["negotiated"]
                or p._pinned_order_boundary is not o["boundary"] or p.capabilities is not o["caps"]
                or facts.cap_facts(p.capabilities) != o["cap_values"] or method_facts(p) != o["methods"]
                or admin.handshake(p) != o["handshake"]
                or type(ctx) is not RequestContext or ctx.method != o["method"] or ctx.account is not a
                or type(ctx.id) is not int or ctx.id != o["raw_id"] or ctx.raw_params is not o["ctx_params"]
                or ctx.raw_params != o["raw_params"] or ctx.conn is not o["conn"] or ctx.conn.closed or ctx.conn._done_reading
                or ctx.conn._inflight.get(ctx.id, (None, None))[1] is not ctx
                or getattr(ctx, "_native_pinned_order", None) is not saved or saved.get("parent") is not ctx
                or not saved["valid"] or saved["expires"] <= monotonic()
                or saved["publication_generation"] != a.data.get("pinned_order_generation")
                or saved["boundary"].reads.get(saved["read_id"]) is not saved
                or getattr(c, "_sender", None) is not sender or type(sender) is not raw_transport.MTProtoSender
                or any(x is None for x in o["transport"])
                or any(x is not y for x,y in zip(facts.transport_refs(c), o["transport"]))
                or sender._user_connected is not True or sender._reconnecting is not False
                or getattr(o["transport"][0], "_connected", None) is not True
                or type(c._request_retries) is not int or c._request_retries != 0
                or type(c._connection_retries) is not int or c._connection_retries != 0
                or c._auto_reconnect is not False or type(c.flood_sleep_threshold) is not int or c.flood_sleep_threshold != 0):
            raise rpc.Unavailable("The original pinned order interval is unavailable.")
        key = o["self_key"]
        if type(key) is not tuple or len(key) != 2 or any(type(v) is not int for v in key) or not 0 < key[0] < 2**63 or not -(2**63) <= key[1] < 2**63 or key[1] == 0:
            raise rpc.AuthRequired()
        if s["final"]:
            old = saved["owner"]
            if (saved["read_ctx"].cancelled or saved["read_ctx"] is not saved["original_read_ctx"]
                    or getattr(saved["read_ctx"], "_native_pinned_order", None) is not saved
                    or saved["read_ctx"].raw_params != saved["raw_params"]
                    or saved["read_ctx"].raw_params is not saved["read_raw_object"]
                    or any(not same_reference(old["identities"][k],o[k]) for k in _IDENTITY_KEYS)
                    or any(o[k] != old[k] for k in _FACT_KEYS)
                    or any(not same_reference(ref,v) for ref,v in zip(old["transport"],o["transport"]))):
                raise rpc.Unavailable("The original pinned order observation changed.")


class Unsupported(Exception):
    """A complete valid observation outside the supported ordinary profile."""


@dataclass(frozen=True, repr=False)
class Item:
    chat_id: str
    peer: tuple
    kind: str
    label: str
    classification: tuple


@dataclass(frozen=True, repr=False)
class Facts:
    self_facts: tuple
    items: tuple


def number(value, *, positive=False):
    if type(value) is not int or not (0 < value < 2**63 if positive else 0 <= value < 2**31):
        raise wire.fail()
    return value


def label(value):
    from .group_join import text
    value = text(value, title=True)
    if len(value.encode('utf-8')) > 32768: raise wire.fail()
    return value


def self_user(row, key):
    wire.validate(row)
    return profile_photos.user(row, key[0], key[1], own=True)


async def identity(guard):
    request=functions.users.GetUsersRequest([tl.InputUserSelf()])
    wire.validate(request)
    rows=await raw_transport.raw(guard,request)
    if type(rows) is not list or len(rows)!=1:raise wire.fail()
    return self_user(rows[0],guard.owner['self_key'])


def item(guard,peer,users,chats,own):
    from .group_member_ban import USER_FLAGS
    if type(peer) is tl.PeerUser:
        uid=number(peer.user_id,positive=True);row=users.get(uid)
        if type(row) is not tl.User:raise wire.fail()
        if row.is_self is not (uid==guard.owner['self_key'][0]):raise wire.fail()
        if row.min or row.deleted or row.support or uid%1000==0 or uid in (1271266957,708513):raise Unsupported()
        if row.linked_community_id is not None:raise Unsupported()
        access=proofs.hash_value(row.access_hash)
        if row.is_self:
            if self_user(row,guard.owner['self_key'])!=own:raise wire.fail()
            kind, target, title='savedMessages',('self',),label(' '.join(v for v in (row.first_name,row.last_name) if v))
        else:
            _,title=proofs.user_facts(row,uid,access)
            kind,target=('bot' if row.bot else 'user'),('user',uid,access)
            title=label(title)
        classification=tuple(getattr(row,k) for k in USER_FLAGS)
        return Item(str(uid),target,kind,title,classification)
    if type(peer) not in (tl.PeerChat,tl.PeerChannel):raise Unsupported()
    basic=type(peer) is tl.PeerChat
    ident=number(peer.chat_id if basic else peer.channel_id,positive=True)
    row=chats.get(('chat' if basic else 'channel',ident))
    if type(row) is not (tl.Chat if basic else tl.Channel):raise wire.fail()
    if row.left or getattr(row,'deactivated',False) or getattr(row,'min',False):raise Unsupported()
    if basic:
        if row.migrated_to is not None:raise Unsupported()
        number(row.participants_count,positive=True);number(row.version)
        target,kind,marked=('chat',ident),'basicGroup',-ident
        classification=(row.creator,row.left,row.deactivated,row.migrated_to)
    else:
        if (any(getattr(row,k) for k in ('forum','gigagroup','monoforum','forum_tabs','forum_sidebar','has_geo'))
                or any(getattr(row,k) is not None for k in ('subscription_until_date','linked_monoforum_id','linked_community_id'))):raise Unsupported()
        if type(row.megagroup) is not bool or type(row.broadcast) is not bool or row.megagroup==row.broadcast:raise wire.fail()
        target=('channel',ident,proofs.hash_value(row.access_hash))
        kind='supergroup' if row.megagroup else 'broadcast';marked=-(1000000000000+ident)
        classification=tuple(getattr(row,k) for k in ('creator','left','min','megagroup','broadcast','forum','gigagroup','monoforum','forum_tabs','forum_sidebar','has_geo'))
    # The accepted SDK canonical helper is deliberately signed64 only. Refuse
    # an unsupported marked-channel overflow without widening shared syntax.
    if not contract.canonical_chat_id(str(marked)):raise Unsupported()
    facts.rights(row.admin_rights,admin_rights=True);facts.rights(row.default_banned_rights)
    if not basic:facts.rights(row.banned_rights)
    valid_date(row.date)
    return Item(str(marked),target,kind,label(row.title),classification)


async def observation(guard):
    own=await identity(guard)
    request=functions.messages.GetPinnedDialogsRequest(folder_id=0);wire.validate(request)
    result=await raw_transport.raw(guard,request)
    wire.validate(result)
    if type(result) is not tl.messages.PeerDialogs:raise wire.fail()
    if type(result.state) is not tl.updates.State:raise wire.fail()
    for key in ('pts','qts','seq','unread_count'):number(getattr(result.state,key))
    valid_date(result.state.date)
    users,chats={},{}
    for row in result.users:
        if type(row) not in (tl.User,tl.UserEmpty):raise wire.fail()
        uid=number(row.id,positive=True)
        if uid in users:raise wire.fail()
        users[uid]=row
        if type(row) is tl.User:
            if row.is_self is True and uid!=guard.owner['self_key'][0]:raise wire.fail()
            if uid==guard.owner['self_key'][0] and self_user(row,guard.owner['self_key'])!=own:raise wire.fail()
    for row in result.chats:
        if type(row) not in (tl.Chat,tl.ChatEmpty,tl.ChatForbidden,tl.Channel,tl.ChannelForbidden):raise wire.fail()
        key=('channel' if type(row) in (tl.Channel,tl.ChannelForbidden) else 'chat',number(row.id,positive=True))
        if key in chats:raise wire.fail()
        chats[key]=row
    seen_messages=set()
    from .mapping import peer_id
    for message in result.messages:
        if type(message) not in (tl.Message,tl.MessageService):raise wire.fail()
        key=(peer_id(message.peer_id),number(message.id,positive=True))
        if key in seen_messages:raise wire.fail()
        seen_messages.add(key);valid_date(message.date)
    entries=[];seen=set();unsupported=not 2<=len(result.dialogs)<=64
    for dialog in result.dialogs:
        if type(dialog) is not tl.Dialog:raise Unsupported()
        if dialog.pinned is not True or dialog.view_forum_as_messages is not False:raise Unsupported()
        if dialog.folder_id is not None and (type(dialog.folder_id) is not int or dialog.folder_id!=0):raise Unsupported()
        for key in ('top_message','read_inbox_max_id','read_outbox_max_id','unread_count','unread_mentions_count','unread_reactions_count','unread_poll_votes_count'):number(getattr(dialog,key))
        if dialog.pts is not None:number(dialog.pts)
        marked=peer_id(dialog.peer)
        if marked in seen:raise wire.fail()
        seen.add(marked)
        try:entries.append(item(guard,dialog.peer,users,chats,own))
        except Unsupported:unsupported=True
    if unsupported:raise Unsupported()
    return Facts(own,tuple(entries))


def issue(guard,snapshot):
    saved=guard.state['admission'];guard.check()
    if snapshot is None or proofs.proof_count(guard.plugin)>64:return unavailable_metadata()
    sequence=guard.plugin._pinned_sequence
    if type(sequence) is not int or not 0<=sequence<2**128-1:return unavailable_metadata()
    guard.plugin._pinned_sequence=sequence+1
    token=guard.plugin._pinned_nonce+format(sequence+1,'032x')
    if proofs.token_live(guard.plugin,token):return unavailable_metadata()
    value={'version':1,'can_reorder':True,'items':[{'chat_id':v.chat_id,'kind':v.kind,'label':v.label} for v in snapshot.items],
        'proof_id':token,'read_id':saved['read_id']}
    contract.validate_wire('PinnedOrderPreviewResult',value)
    saved.update(snapshot=snapshot,proof_id=token,owner=guard.owner)
    guard.work[FAMILY]=saved
    return value


def unknown():
    return rpc.Unavailable('Telegram may have reordered these pins. This action is not retried.',outcome='unknown',retry_safe=False)


def input_peer(value):
    if value[0]=='self':return tl.InputPeerSelf()
    if value[0]=='user':return tl.InputPeerUser(*value[1:])
    if value[0]=='chat':return tl.InputPeerChat(value[1])
    if value[0]=='channel':return tl.InputPeerChannel(*value[1:])
    raise wire.fail()


async def execute(guard):
    saved=guard.state['admission'];snapshot=saved['snapshot']
    if await observation(guard)!=snapshot:raise rpc.Unavailable('The original pinned list changed after review.')
    by_id={v.chat_id:v for v in snapshot.items}
    request=functions.messages.ReorderPinnedDialogsRequest(folder_id=0,
        order=[tl.InputDialogPeer(input_peer(by_id[k].peer)) for k in saved['submitted']],force=False)
    wire.validate(request)
    result=await raw_transport.raw(guard,request,mutation=True)
    if result is not True:raise unknown()
    guard.check()
    return {'pinned_order':{'version':1,'proof_id':saved['proof_id'],'read_id':saved['read_id']}}


async def perform(guard):
    guard.task=asyncio.current_task();state=guard.state;locked=False
    try:
        async with asyncio.timeout_at(state['deadline']):
            guard.check()
            await raw_transport.settle(guard.owner['lock'].acquire(),state);locked=True
            guard.check()
            if state['final']:result=await execute(guard)
            else:
                try:snapshot=await observation(guard)
                except Unsupported:snapshot=None
                result=issue(guard,snapshot)
            guard.check();state['success']=True
            return result
    except (Exception,asyncio.CancelledError):
        expire(state['admission'])
        if state['dispatched']:raise unknown() from None
        raise rpc.Unavailable('The original pinned order is unavailable.') from None
    finally:
        if locked:guard.owner['lock'].release()


async def invoke(plugin,account,client,params,*,final=False):
    from . import sign_out
    sign_out.handler_admission(plugin,account,method if "method" in locals() else "native.direct")
    saved=handler_admission(plugin,account,METHOD if final else READ);ctx=current_request()
    if (not supported(plugin) or type(ctx) is not RequestContext or type(saved) is not dict
            or saved.get('parent') is not ctx or saved['account'] is not account
            or params.account_id!=account.id or saved['consumed'] is not final):
        raise rpc.Unavailable('Read the original pinned order again.')
    state=saved['job']
    from .chat_flags import original_work
    work=original_work(plugin,account,client)
    guard=Guard(plugin,account,client,work,state);state['guard']=guard;guard.check()
    if final:
        if proofs.proof_count(plugin)>=64:raise rpc.Unavailable()
        receipt={'status':'pending','expires':None,'saved':saved}
        plugin.__dict__.setdefault('_pinned_order_receipts',{})[saved['proof_id']]=receipt;saved['receipt']=receipt
    task=asyncio.create_task(perform(guard));state['task']=task;saved['working']=True
    owned=account.data.setdefault('pinned_order_tasks',set());owned.add(task)
    pool=plugin._chat_settings_pool;pool['tasks'].add(task)
    try:
        result=await raw_transport.settle(task,state);guard.check();return result
    finally:
        if task.done():
            owned.discard(task);pool['tasks'].discard(task);saved['working']=False;state['settled']=True
            if final:saved['receipt'].update(status='pending' if state['success'] else 'unknown',expires=None)
