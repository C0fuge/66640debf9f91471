"""One original complete folder snapshot and one reviewed rule-only upsert.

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
from contact_hub_sdk import folder_rules as contract
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.transport import RequestContext
from telethon import functions, types as tl
from . import folder_rules_wire as wire, raw_transport
from . import group_create as facts, group_member_admin as admin, group_member_invite as proofs
from . import profile_photos

READ, METHOD, FAMILY = "folders.preview_rules", "folders.set_rules", "folder_rules_view"
CAPABILITY = {"review_profile": 1, "fields": list(contract.FIELDS)}
SIBLINGS = frozenset(("folders.list", "folders.create", "folders.rename", "folders.delete", "folders.set_chats", "chats.preview_pinned_order", "chats.reorder_pinned", "profile.get", "profile.update", "profile.photos", "contacts.info", "contacts.common_chats", "stories.list", "contacts.set", "blocked.list", "blocked.set", "lookup.username", "lookup.phone"))
_HANDLERS = None
_RAW_IMPLEMENTATIONS = tuple((name,getattr(raw_transport,name),getattr(raw_transport,name).__code__)
    for name in ('raw','owner','settle','received_exception','received_error','contains_dispatch','scan_collisions','request_fields'))
_METHODS = tuple(METHODS[n] for n in (READ, METHOD))
_METHOD_SHAPES = tuple((n.name,n.direction,n.capability,n.timeout_seconds,n.progress,n.params,n.result) for n in _METHODS)
_TYPES = (dto.FolderRulesReadParams, dto.FoldersSetRulesParams, dto.FolderRulesPreviewResult)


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
    plugin._folder_rules_initialize = getattr(plugin, "_create_initialize", None)
    if not hasattr(plugin, "_folder_rules_nonce"):
        plugin._folder_rules_nonce, plugin._folder_rules_sequence = secrets.token_hex(16), 0


def method_facts(plugin):
    return tuple((id(METHODS.get(name)), plugin._handlers.get(name),
        getattr(getattr(plugin, plugin._handlers.get(name, ""), None), "__func__", None))
        for name in (READ, METHOD))


def supported(plugin, *, advertising=False):
    from .folder_rules_boundary import Boundary
    init, original = plugin.init_params, getattr(plugin, "_folder_rules_initialize", None)
    boundary = getattr(plugin, "_folder_rules_boundary", None)
    caps = dict(plugin.capabilities)
    if advertising: caps.update({"folders.rules": copy.deepcopy(CAPABILITY), "folders.rules.preview": True})
    return (type(getattr(plugin,"accounts",None)) is dict
        and type(original) is tuple and len(original) == 8 and original[0] is init
        and original[1] is plugin._conn
        and original[2:6] == (plugin.api_version, plugin.version, getattr(init, "api_version", None), plugin.core_api_version)
        and type(init) is dto.InitializeParams and type(plugin.manifest) is dto.Manifest
        and original[6] is plugin.manifest
        and original[7] == (plugin.manifest.id, plugin.manifest.api_version, plugin.manifest.version)
        and plugin.manifest.api_version == plugin.api_version and plugin.manifest.version == plugin.version
        and type(plugin.core_api_version) is tuple and plugin.core_api_version[:1] == (1,)
        and len(plugin.core_api_version) == 3 and plugin.core_api_version[1] >= 15
        and contract.declarations_supported(init.api_version, plugin.api_version, caps, plugin._handlers)
        and type(boundary) is Boundary and boundary.conn is plugin._conn and boundary.live()
        and _HANDLERS is not None and all(plugin._handlers.get(name) == attr
            and getattr(getattr(plugin, attr, None), "__func__", None) is fn and fn.__code__ is code
            for name, attr, fn, code in _HANDLERS)
        and tuple(METHODS.get(n) for n in (READ, METHOD)) == _METHODS
        and all(METHODS.get(n) is old for n, old in zip((READ, METHOD), _METHODS))
        and tuple((n.name,n.direction,n.capability,n.timeout_seconds,n.progress,n.params,n.result) for n in _METHODS)==_METHOD_SHAPES
        and (_METHODS[0].timeout_seconds, _METHODS[0].progress, _METHODS[0].capability) == (60, False, "folders.rules.preview")
        and (_METHODS[1].timeout_seconds, _METHODS[1].progress, _METHODS[1].capability) == (60, False, "folders.rules")
        and (dto.FolderRulesReadParams, dto.FoldersSetRulesParams, dto.FolderRulesPreviewResult) == _TYPES
        and all(getattr(raw_transport,name) is fn and fn.__code__ is code for name,fn,code in _RAW_IMPLEMENTATIONS)
        and wire.pinned())


def unavailable_metadata():
    return {"version": 1, "can_edit": False, "folder": None, "proof_id": None, "read_id": None}


def expire(saved):
    saved["valid"] = False
    timer = saved.pop("timer", None)
    if timer is not None: timer.cancel()
    account = saved["account"]
    if account.data.get("folder_rules_authority") is saved:
        account.data.pop("folder_rules_authority", None)
    work = account.data.get("chat_settings_work") or {}
    if work.get(FAMILY) is saved: work[FAMILY] = None
    if not saved.get("working") and not saved.get("receipt"):
        boundary = saved["boundary"]
        if boundary.reads.get(saved.get("read_id")) is saved:
            boundary.reads.pop(saved["read_id"], None)


def revoke(plugin, account_id=None, *, preserve=None):
    boundary = getattr(plugin, "_folder_rules_boundary", None)
    for account in plugin.accounts.values():
        if account_id is not None and account.id != account_id: continue
        generation = account.data.get("folder_rules_generation", 0) + 1
        account.data["folder_rules_generation"] = generation
        if boundary is not None:
            for saved in tuple(boundary.reads.values()):
                if saved["account"] is account and saved is not preserve: expire(saved)
        saved = account.data.get("folder_rules_authority")
        if saved is not None and saved is not preserve: expire(saved)
        if preserve is not None and preserve["account"] is account:
            preserve["publication_generation"] = generation


def invalidate(account):
    if getattr(account, "plugin", None) is not None: revoke(account.plugin, account.id)


async def drain(account):
    tasks = tuple(account.data.get("folder_rules_tasks", ()))
    if tasks: await raw_transport.settle(asyncio.gather(*tasks, return_exceptions=True), {"cancelled": False})


def prune_receipts(plugin):
    for token, receipt in tuple(getattr(plugin, "_folder_rules_receipts", {}).items()):
        if receipt["status"] not in ("pending", "unknown") and receipt["expires"] <= monotonic():
            plugin._folder_rules_receipts.pop(token, None)
            saved = receipt["saved"]
            saved.pop("receipt", None)
            expire(saved)


def admit(plugin, account, started):
    saved = {"account": account, "boundary": plugin._folder_rules_boundary,
        "generation": account.data["folder_rules_generation"], "publication_generation": account.data["folder_rules_generation"],
        "started": started, "expires": started+60, "valid": True, "consumed": False,
        "read_id": None, "proof_id": None, "snapshot": None}
    saved["timer"] = asyncio.get_running_loop().call_later(max(0, saved["expires"]-monotonic()), expire, saved)
    account.data["folder_rules_authority"] = saved
    return saved


def handler_admission(plugin, account, method):
    from . import sign_out
    sign_out.handler_admission(plugin,account,method)
    if plugin is None or type(getattr(plugin,"accounts",None)) is not dict:return None
    ctx = current_request()
    saved = getattr(ctx, "_native_folder_rules", None)
    if (type(saved) is dict and saved.get("account") is account
            and saved.get("parent") is ctx and ctx.method == method
            and saved["boundary"].reads.get(saved.get("read_id")) is saved):
        return saved
    if method in (READ,METHOD):
        getattr(account,"data",{}).pop("folder_read_work",None)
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
    saved = account.data.get("folder_rules_authority")
    if (type(saved) is not dict or saved.get("valid") is not True or saved["consumed"]
            or saved.get("published") is not True or saved["expires"] <= monotonic()
            or saved.get("snapshot") is None or saved.get("proof_id") != params["review"]["proof_id"]
            or saved.get("read_id") != params["review"]["read_id"]
            or saved["account"] is not account or saved["boundary"].reads.get(saved["read_id"]) is not saved
            or saved["read_ctx"].cancelled or saved["read_ctx"].raw_params != saved["raw_params"]
            or saved["read_ctx"].raw_params is not saved["read_raw_object"]
            or saved["read_ctx"].id != saved["read_id"] or saved["read_ctx"].method != READ
            or getattr(saved["read_ctx"], "_native_folder_rules", None) is not saved
            or saved["publication_generation"] != account.data.get("folder_rules_generation")):
        raise rpc.Unavailable("Read this original folder rules again.")
    if params['folder_id'] != saved['snapshot'].folder_id:
        raise rpc.InvalidParams('The original folder selector changed.')
    before = rules_value(saved['snapshot'])
    changes = params['rules']
    if any(before[k] == v for k,v in changes.items()):
        raise rpc.InvalidParams('Every submitted rule must change its original value.')
    proposed = {**before, **changes}
    if not contract.supported_expression(proposed, dict(saved['snapshot'].counts)):
        raise rpc.InvalidParams('This proposed folder expression is unsupported.')
    saved['submitted'] = tuple((k, tuple(v) if type(v) is list else v) for k,v in changes.items())
    saved["consumed"] = True
    account.data.pop("folder_rules_authority", None)
    work = account.data.get("chat_settings_work") or {}
    if work.get(FAMILY) is saved: work[FAMILY] = None
    return saved


class Guard:
    def __init__(self, plugin, account, client, work, state):
        self.plugin, self.account, self.client, self.work, self.state = plugin, account, client, work, state
        ctx = current_request()
        self.task = None
        self.owner = state["folder_rules_owner"] = {
            "parent": ctx, "sender": getattr(client, "_sender", None), "conn": plugin._conn,
            "init": plugin.init_params, "negotiated": plugin._folder_rules_initialize,
            "methods": method_facts(plugin), "handshake": admin.handshake(plugin),
            "caps": plugin.capabilities, "cap_values": facts.cap_facts(plugin.capabilities),
            "boundary": plugin._folder_rules_boundary, "data": account.data, "params": account.params,
            "account_facts": facts.account_facts(account), "lock": account.data.get("sync_lock"),
            "self_key": copy.deepcopy(account.data.get("chat_settings_self_key")),
            "transport": facts.transport_refs(client), "raw_params": copy.deepcopy(ctx.raw_params),
            "ctx_params": ctx.raw_params, "raw_id": ctx.id, "method": ctx.method,
            "generation": account.data.get("folder_rules_generation"), "work": work, "client": client}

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
                or a.data.get("folder_rules_generation") != o["generation"]
                or p._conn is not o["conn"] or p.init_params is not o["init"] or p._folder_rules_initialize is not o["negotiated"]
                or p._folder_rules_boundary is not o["boundary"] or p.capabilities is not o["caps"]
                or facts.cap_facts(p.capabilities) != o["cap_values"] or method_facts(p) != o["methods"]
                or admin.handshake(p) != o["handshake"]
                or type(ctx) is not RequestContext or ctx.method != o["method"] or ctx.account is not a
                or type(ctx.id) is not int or ctx.id != o["raw_id"] or ctx.raw_params is not o["ctx_params"]
                or ctx.raw_params != o["raw_params"] or ctx.conn is not o["conn"] or ctx.conn.closed or ctx.conn._done_reading
                or ctx.conn._inflight.get(ctx.id, (None, None))[1] is not ctx
                or getattr(ctx, "_native_folder_rules", None) is not saved or saved.get("parent") is not ctx
                or not saved["valid"] or saved["expires"] <= monotonic()
                or saved["publication_generation"] != a.data.get("folder_rules_generation")
                or saved["boundary"].reads.get(saved["read_id"]) is not saved
                or getattr(c, "_sender", None) is not sender or type(sender) is not raw_transport.MTProtoSender
                or any(x is None for x in o["transport"])
                or any(x is not y for x,y in zip(facts.transport_refs(c), o["transport"]))
                or sender._user_connected is not True or sender._reconnecting is not False
                or getattr(o["transport"][0], "_connected", None) is not True
                or type(c._request_retries) is not int or c._request_retries != 0
                or type(c._connection_retries) is not int or c._connection_retries != 0
                or c._auto_reconnect is not False or type(c.flood_sleep_threshold) is not int or c.flood_sleep_threshold != 0):
            raise rpc.Unavailable("The original folder rules interval is unavailable.")
        key = o["self_key"]
        if type(key) is not tuple or len(key) != 2 or any(type(v) is not int for v in key) or not 0 < key[0] < 2**63 or not -(2**63) <= key[1] < 2**63 or key[1] == 0:
            raise rpc.AuthRequired()
        if s["final"]:
            old = saved["owner"]
            if (saved["read_ctx"].cancelled or saved["read_ctx"] is not saved["original_read_ctx"]
                    or getattr(saved["read_ctx"], "_native_folder_rules", None) is not saved
                    or saved["read_ctx"].raw_params != saved["raw_params"]
                    or saved["read_ctx"].raw_params is not saved["read_raw_object"]
                    or any(not same_reference(old["identities"][k],o[k]) for k in _IDENTITY_KEYS)
                    or any(o[k] != old[k] for k in _FACT_KEYS)
                    or any(not same_reference(ref,v) for ref,v in zip(old["transport"],o["transport"]))):
                raise rpc.Unavailable("The original folder rules observation changed.")


class Unsupported(Exception):
    """A complete valid observation outside the supported ordinary profile."""


@dataclass(frozen=True, repr=False)
class Facts:
    self_facts: tuple
    body: bytes
    target: bytes
    folder_id: str
    title: str
    rules: tuple
    counts: tuple


def self_user(row, key):
    wire.validate(row)
    return profile_photos.user(row, key[0], key[1], own=True)


async def identity(guard):
    request=functions.users.GetUsersRequest([tl.InputUserSelf()])
    wire.validate(request)
    rows=await raw_transport.raw(guard,request)
    if type(rows) is not list or len(rows)!=1:raise wire.fail()
    return self_user(rows[0],guard.owner['self_key'])


def peer_key(peer, own):
    if type(peer) is tl.InputPeerSelf:return ('user', own[0])
    if type(peer) is tl.InputPeerUser:
        if peer.user_id==own[0] and peer.access_hash!=own[1]:raise wire.fail()
        return ('user', peer.user_id)
    if type(peer) is tl.InputPeerChat:return ('chat', peer.chat_id)
    if type(peer) is tl.InputPeerChannel:return ('channel', peer.channel_id)
    raise wire.fail()


def rules_of(target):
    return {'include_kinds':[name for field,name in wire.CATEGORIES if getattr(target,field)],
        **{k:getattr(target,k) is True for k in contract.FIELDS[1:]}}


async def observation(guard):
    own=await identity(guard)
    request=functions.messages.GetDialogFiltersRequest();wire.validate(request)
    result=await raw_transport.raw(guard,request)
    wire.validate(result)
    if type(result) is not tl.messages.DialogFilters:raise wire.fail()
    selector=guard.state['admission']['raw_params']['folder_id']
    target=None;seen=set()
    for row in result.filters:
        ident=0 if type(row) is tl.DialogFilterDefault else row.id
        if ident in seen:raise wire.fail()
        seen.add(ident)
        if str(ident)==selector:target=row
    if target is None:raise rpc.NotFound('The original folder no longer exists.')
    if type(target) is not tl.DialogFilter or target.id<2:raise Unsupported()
    vectors=[target.include_peers,target.pinned_peers,target.exclude_peers]
    keys=[[peer_key(p,guard.owner['self_key']) for p in vector] for vector in vectors]
    if any(len(set(v))!=len(v) for v in keys) or any(set(keys[a])&set(keys[b]) for a,b in ((0,1),(0,2),(1,2))):raise Unsupported()
    from .folders import title
    literal=title(target.title)
    if not literal.strip():raise Unsupported()
    rules=rules_of(target)
    counts=dict(zip(('included','pinned','excluded'),map(len,vectors)))
    if not contract.supported_expression(rules,counts):raise Unsupported()
    # Only immutable scalars/bytes survive human review, never received TL objects.
    return Facts(own,bytes(result),bytes(target),selector,literal,
        tuple((k,tuple(v) if type(v) is list else v) for k,v in rules.items()),tuple(counts.items()))


def rules_value(snapshot):
    return {k:list(v) if k=='include_kinds' else v for k,v in snapshot.rules}


def issue(guard,snapshot):
    saved=guard.state['admission'];guard.check()
    if snapshot is None or proofs.proof_count(guard.plugin)>64:return unavailable_metadata()
    sequence=guard.plugin._folder_rules_sequence
    if type(sequence) is not int or not 0<=sequence<2**128-1:return unavailable_metadata()
    guard.plugin._folder_rules_sequence=sequence+1
    token=guard.plugin._folder_rules_nonce+format(sequence+1,'032x')
    if proofs.token_live(guard.plugin,token):return unavailable_metadata()
    value={'version':1,'can_edit':True,'folder':{'folder_id':snapshot.folder_id,'title':snapshot.title,
        'rules':rules_value(snapshot),'reference_counts':dict(snapshot.counts)},'proof_id':token,'read_id':saved['read_id']}
    contract.validate_wire('FolderRulesPreviewResult',value)
    saved.update(snapshot=snapshot,proof_id=token,owner=guard.owner)
    guard.work[FAMILY]=saved
    return value


def unknown():
    return rpc.Unavailable('Telegram may have changed these folder rules. This action is not retried.',outcome='unknown',retry_safe=False)


async def execute(guard):
    import struct
    from telethon.extensions import BinaryReader
    saved=guard.state['admission'];snapshot=saved['snapshot']
    if await observation(guard)!=snapshot:raise rpc.Unavailable('The original complete folder definitions changed after review.')
    with BinaryReader(snapshot.target) as reader:target=reader.tgread_object()
    proposed=rules_value(snapshot)
    proposed.update({k:list(v) if k=='include_kinds' else v for k,v in saved['submitted']})
    for field,name in wire.CATEGORIES:setattr(target,field,name in proposed['include_kinds'])
    for field in contract.FIELDS[1:]:setattr(target,field,proposed[field])
    wire.validate(target)
    # Byte-for-byte preservation except the eight requested rule flag bits.
    old_flags=struct.unpack_from('<I',snapshot.target,4)[0]
    mask=31|(7<<11)
    new_flags=sum(1<<i for i,(_,name) in enumerate(wire.CATEGORIES) if name in proposed['include_kinds'])
    new_flags |= sum(1<<(11+i) for i,k in enumerate(contract.FIELDS[1:]) if proposed[k])
    expected=snapshot.target[:4]+struct.pack('<I',(old_flags&~mask)|new_flags)+snapshot.target[8:]
    if bytes(target)!=expected:raise wire.fail()
    request=functions.messages.UpdateDialogFilterRequest(id=int(snapshot.folder_id),filter=target)
    wire.validate(request)
    result=await raw_transport.raw(guard,request,mutation=True)
    if result is not True:raise unknown()
    guard.check()
    return {'folder_rules':{'version':1,'proof_id':saved['proof_id'],'read_id':saved['read_id']}}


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
    except (Exception,asyncio.CancelledError) as error:
        expire(state['admission'])
        if state['dispatched']:raise unknown() from None
        if isinstance(error,rpc.NotFound):raise rpc.NotFound('The original folder no longer exists.') from None
        raise rpc.Unavailable('The original folder rules is unavailable.') from None
    finally:
        if locked:guard.owner['lock'].release()


async def invoke(plugin,account,client,params,*,final=False):
    from . import sign_out
    sign_out.handler_admission(plugin,account,method if "method" in locals() else "native.direct")
    saved=handler_admission(plugin,account,METHOD if final else READ);ctx=current_request()
    if (not supported(plugin) or type(ctx) is not RequestContext or type(saved) is not dict
            or saved.get('parent') is not ctx or saved['account'] is not account
            or params.account_id!=account.id or saved['consumed'] is not final):
        raise rpc.Unavailable('Read the original folder rules again.')
    state=saved['job']
    from .chat_flags import original_work
    work=original_work(plugin,account,client)
    guard=Guard(plugin,account,client,work,state);state['guard']=guard;guard.check()
    if final:
        if proofs.proof_count(plugin)>=64:raise rpc.Unavailable()
        receipt={'status':'pending','expires':None,'saved':saved}
        plugin.__dict__.setdefault('_folder_rules_receipts',{})[saved['proof_id']]=receipt;saved['receipt']=receipt
    task=asyncio.create_task(perform(guard));state['task']=task;saved['working']=True
    owned=account.data.setdefault('folder_rules_tasks',set());owned.add(task)
    pool=plugin._chat_settings_pool;pool['tasks'].add(task)
    try:
        result=await raw_transport.settle(task,state);guard.check();return result
    finally:
        if task.done():
            owned.discard(task);pool['tasks'].discard(task);saved['working']=False;state['settled']=True
            if final:saved['receipt'].update(status='pending' if state['success'] else 'unknown',expires=None)
