"""One original current-human logout and owned local completion.

Wire tuples are private lineage, not authority by themselves. Actual raw work,
account lane and sync lock survive every caller/SDK cancellation until settlement.
"""
import asyncio
import copy
import hmac
import json
import secrets
import weakref
from dataclasses import dataclass
from time import monotonic

from contact_hub_sdk import Account, current_request, errors as rpc, types as dto
from contact_hub_sdk import sign_out as contract
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.transport import RequestContext
from telethon import functions, types as tl
from . import sign_out_wire as wire, raw_transport
from . import group_create as facts, group_member_admin as admin, group_member_invite as proofs
from . import profile_photos, sign_out_session

READ, METHOD, FAMILY = "account.preview_sign_out", "account.sign_out", "sign_out_view"
CAPABILITY = copy.deepcopy(contract.CAPABILITY)
SIBLINGS = frozenset(("folders.list", "folders.create", "folders.rename", "folders.delete", "folders.set_chats", "chats.preview_pinned_order", "chats.reorder_pinned", "profile.get", "profile.update", "profile.photos", "contacts.info", "contacts.common_chats", "stories.list", "contacts.set", "blocked.list", "blocked.set", "lookup.username", "lookup.phone"))
_HANDLERS = None
_RAW_IMPLEMENTATIONS = tuple((name,getattr(raw_transport,name),getattr(raw_transport,name).__code__)
    for name in ('raw','owner','settle','received_exception','received_error','contains_dispatch','scan_collisions','request_fields'))
_METHODS = tuple(METHODS[n] for n in (READ, METHOD))
_METHOD_SHAPES = tuple((n.name,n.direction,n.capability,n.timeout_seconds,n.progress,n.params,n.result) for n in _METHODS)
_TYPES = (dto.SignOutReadParams, dto.AccountSignOutParams, dto.SignOutPreviewResult)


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
    plugin._sign_out_initialize = getattr(plugin, "_create_initialize", None)
    if not hasattr(plugin, "_sign_out_nonce"):
        plugin._sign_out_nonce, plugin._sign_out_sequence = secrets.token_hex(16), 0
        plugin._sign_out_facts_key = secrets.token_bytes(32)


def method_facts(plugin):
    return tuple((id(METHODS.get(name)), plugin._handlers.get(name),
        getattr(getattr(plugin, plugin._handlers.get(name, ""), None), "__func__", None))
        for name in (READ, METHOD))


def supported(plugin, *, advertising=False):
    from .sign_out_boundary import Boundary
    init, original = plugin.init_params, getattr(plugin, "_sign_out_initialize", None)
    boundary = getattr(plugin, "_sign_out_boundary", None)
    caps = dict(plugin.capabilities)
    if advertising: caps.update({"sign_out": copy.deepcopy(CAPABILITY), "sign_out.preview": True})
    return (type(getattr(plugin,"accounts",None)) is dict
        and type(original) is tuple and len(original) == 8 and original[0] is init
        and original[1] is plugin._conn
        and original[2:6] == (plugin.api_version, plugin.version, getattr(init, "api_version", None), plugin.core_api_version)
        and type(init) is dto.InitializeParams and type(plugin.manifest) is dto.Manifest
        and original[6] is plugin.manifest
        and original[7] == (plugin.manifest.id, plugin.manifest.api_version, plugin.manifest.version)
        and plugin.manifest.api_version == plugin.api_version and plugin.manifest.version == plugin.version
        and type(plugin.core_api_version) is tuple and plugin.core_api_version[:1] == (1,)
        and len(plugin.core_api_version) == 3 and plugin.core_api_version[1] >= 16
        and contract.declarations_supported(init.api_version, plugin.api_version, caps, plugin._handlers)
        and type(boundary) is Boundary and boundary.conn is plugin._conn and boundary.live()
        and _HANDLERS is not None and all(plugin._handlers.get(name) == attr
            and getattr(getattr(plugin, attr, None), "__func__", None) is fn and fn.__code__ is code
            for name, attr, fn, code in _HANDLERS)
        and tuple(METHODS.get(n) for n in (READ, METHOD)) == _METHODS
        and all(METHODS.get(n) is old for n, old in zip((READ, METHOD), _METHODS))
        and tuple((n.name,n.direction,n.capability,n.timeout_seconds,n.progress,n.params,n.result) for n in _METHODS)==_METHOD_SHAPES
        and (_METHODS[0].timeout_seconds, _METHODS[0].progress, _METHODS[0].capability) == (60, False, "sign_out.preview")
        and (_METHODS[1].timeout_seconds, _METHODS[1].progress, _METHODS[1].capability) == (60, False, "sign_out")
        and (dto.SignOutReadParams, dto.AccountSignOutParams, dto.SignOutPreviewResult) == _TYPES
        and all(getattr(raw_transport,name) is fn and fn.__code__ is code for name,fn,code in _RAW_IMPLEMENTATIONS)
        and wire.pinned() and sign_out_session.pinned())


def unavailable_metadata():
    return {"version": 1, "can_sign_out": False, "self": None, "proof_id": None, "read_id": None}


def expire(saved):
    saved["valid"] = False
    timer = saved.pop("timer", None)
    if timer is not None: timer.cancel()
    account = saved["account"]
    if account.data.get("sign_out_authority") is saved:
        account.data.pop("sign_out_authority", None)
    work = account.data.get("chat_settings_work") or {}
    if work.get(FAMILY) is saved: work[FAMILY] = None
    if not saved.get("working") and not saved.get("receipt"):
        boundary = saved["boundary"]
        if boundary.reads.get(saved.get("read_id")) is saved:
            boundary.reads.pop(saved["read_id"], None)


def revoke(plugin, account_id=None, *, preserve=None):
    boundary = getattr(plugin, "_sign_out_boundary", None)
    reads = () if boundary is None else tuple(boundary.reads.values())
    # A rejected direct handler may see a foreign/missing current map entry.
    # Original issued and actual working reads still own their old Account;
    # fence that lineage too, before equal restoration can make it current.
    accounts = {id(account): account for account in plugin.accounts.values()}
    accounts.update((id(saved["account"]), saved["account"]) for saved in reads)
    for account in accounts.values():
        if account_id is not None and getattr(account, "id", None) != account_id: continue
        data = getattr(account, "data", None)
        if type(data) is not dict: continue
        generation = data.get("sign_out_generation", 0) + 1
        data["sign_out_generation"] = generation
        for saved in reads:
            if saved["account"] is account and saved is not preserve: expire(saved)
        saved = data.get("sign_out_authority")
        if saved is not None and saved is not preserve: expire(saved)
        if preserve is not None and preserve["account"] is account:
            preserve["publication_generation"] = generation


def invalidate(account):
    if getattr(account, "plugin", None) is not None: revoke(account.plugin, account.id)


async def drain(account):
    state=account.data.get("sign_out_retiring")
    if state is not None and state.get("release_failed"):
        await raw_transport.lost_completion(state)
    tasks = tuple(account.data.get("sign_out_tasks", ()))
    if tasks: await raw_transport.settle(asyncio.gather(*tasks, return_exceptions=True), {"cancelled": False})


def prune_receipts(plugin):
    for token, receipt in tuple(getattr(plugin, "_sign_out_receipts", {}).items()):
        if receipt["status"] not in ("pending", "unknown") and receipt["expires"] <= monotonic():
            plugin._sign_out_receipts.pop(token, None)
            saved = receipt["saved"]
            saved.pop("receipt", None)
            expire(saved)


def admit(plugin, account, started):
    saved = {"account": account, "boundary": plugin._sign_out_boundary,
        "generation": account.data["sign_out_generation"], "publication_generation": account.data["sign_out_generation"],
        "started": started, "expires": started+60, "valid": True, "consumed": False,
        "read_id": None, "proof_id": None, "snapshot": None}
    saved["timer"] = asyncio.get_running_loop().call_later(max(0, saved["expires"]-monotonic()), expire, saved)
    account.data["sign_out_authority"] = saved
    return saved


def handler_admission(plugin, account, method):
    if plugin is None or type(getattr(plugin,"accounts",None)) is not dict:return None
    ctx = current_request()
    saved = getattr(ctx, "_native_sign_out", None)
    if (type(saved) is dict and saved.get("account") is account
            and saved.get("parent") is ctx and ctx.method == method
            and saved["boundary"].reads.get(saved.get("read_id")) is saved):
        return saved
    ordinary_available(account)
    aid = getattr(account,"id",None)
    revoke(plugin, aid if type(aid) is str and plugin.accounts.get(aid) is account else None)
    return None


_IDENTITY_KEYS = ("sender", "conn", "init", "negotiated", "caps", "boundary", "data", "params", "lock", "work", "client", "session_owner")
_FACT_KEYS = ("methods", "handshake", "cap_values", "account_facts", "self_key", "settings", "runtime", "runtime_values", "secrets")


def private_facts(plugin, value):
    # Human-review metadata contains no reusable setting or credential value.
    # The private run key is never part of a proof, response or diagnostic.
    return hmac.digest(plugin._sign_out_facts_key,
        json.dumps(value,ensure_ascii=True,sort_keys=True,separators=(",",":")).encode(),"sha256")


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


def ordinary_available(account):
    if getattr(account,"data",{}).get("sign_out_retiring") is not None:
        raise rpc.Unavailable("This account is retiring from this session.")

def begin_retirement(guard):
    a,p,state=guard.account,guard.plugin,guard.state
    guard.check()
    if a.data.get("sign_out_retiring") is not None:raise rpc.Unavailable()
    if a.data.get("sync_lock").locked():raise rpc.Unavailable()
    # A reply/frame/map is not actual closure. Refuse all other actual SDK
    # contexts, active account jobs/update callbacks, exported and pending senders.
    if any(entry[1] is not guard.owner["parent"] and getattr(entry[1],"account",None) is a
            for entry in p._conn._inflight.values()):raise rpc.Unavailable()
    supervisor=a.data.get("sign_out_supervisor")
    if any(not task.done() and task is not supervisor for task in a._tasks):raise rpc.Unavailable()
    if supervisor is not None and (supervisor.done() or a.data.get("sign_out_supervisor_waiting") is not True):raise rpc.Unavailable()
    for value in a.data.values():
        if type(value) is set and any(isinstance(v,asyncio.Future) and not v.done() and v is not state.get("task") for v in value):raise rpc.Unavailable()
    c=guard.client
    if (getattr(c,"_event_handler_tasks",None) or getattr(c,"_borrowed_senders",None)
            or getattr(c,"_sender")._pending_state):raise rpc.Unavailable()
    if getattr(c,"_updates_queue",None) is not None and not c._updates_queue.empty():raise rpc.Unavailable()
    a.data["sign_out_retiring"]=state
    # Actual direct handlers' original connected checks now fail, without
    # fabricating a Host status event. Only this original guard permits it.
    a.state="unavailable"
    state["retiring"]=True

def consume(plugin,account,params):
    saved=account.data.get("sign_out_authority")
    if (type(saved) is not dict or saved.get("valid") is not True or saved["consumed"]
            or saved.get("published") is not True or saved["expires"]<=monotonic()
            or saved.get("snapshot") is None or saved.get("proof_id")!=params["review"]["proof_id"]
            or saved.get("read_id")!=params["review"]["read_id"] or saved["account"] is not account
            or saved["boundary"].reads.get(saved["read_id"]) is not saved
            or saved["read_ctx"].cancelled or saved["read_ctx"].raw_params!=saved["raw_params"]
            or saved["read_ctx"].raw_params is not saved["read_raw_object"]
            or saved["read_ctx"].id!=saved["read_id"] or saved["read_ctx"].method!=READ
            or getattr(saved["read_ctx"],"_native_sign_out",None) is not saved
            or saved["publication_generation"]!=account.data.get("sign_out_generation")):
        raise rpc.Unavailable("Read this original account again.")
    saved["consumed"]=True;account.data.pop("sign_out_authority",None)
    work=account.data.get("chat_settings_work") or {}
    if work.get(FAMILY) is saved:work[FAMILY]=None
    return saved

class Guard:
    def __init__(self,plugin,account,client,work,state):
        self.plugin,self.account,self.client,self.work,self.state=plugin,account,client,work,state
        ctx=current_request();self.task=None
        self.owner=state["sign_out_owner"]={"parent":ctx,"sender":getattr(client,"_sender",None),
            "conn":plugin._conn,"init":plugin.init_params,"negotiated":plugin._sign_out_initialize,
            "methods":method_facts(plugin),"handshake":admin.handshake(plugin),
            "caps":plugin.capabilities,"cap_values":facts.cap_facts(plugin.capabilities),
            "boundary":plugin._sign_out_boundary,"data":account.data,"params":account.params,
            "account_facts":facts.account_facts(account),"lock":account.data.get("sync_lock"),
            "self_key":copy.deepcopy(account.data.get("chat_settings_self_key")),
            "transport":facts.transport_refs(client),"raw_params":copy.deepcopy(ctx.raw_params),
            "ctx_params":ctx.raw_params,"raw_id":ctx.id,"method":ctx.method,
            "generation":account.data.get("sign_out_generation"),"work":work,"client":client,
            "settings":private_facts(plugin,account.settings),"runtime":tuple(sorted(account.params.secrets)),
            "runtime_values":private_facts(plugin,account.params.secrets),
            "secrets":private_facts(plugin,account.secrets),"session_owner":account.data.get("sign_out_session_owner")}
    def check(self):
        o,p,a,c,s=self.owner,self.plugin,self.account,self.client,self.state
        ctx,saved=o["parent"],s["admission"];local=s.get("remote_received") is True
        if not local and (monotonic()>=s["deadline"] or saved["expires"]<=monotonic()):raise rpc.RpcTimeout()
        if not local and (s["cancelled"] or (s.get("base_state") or {}).get("cancelled") or ctx.cancelled
                or self.task is not None and self.task.cancelling()):raise rpc.Cancelled()
        expected="auth_required" if s.get("auth_required") else "unavailable" if s.get("retiring") else "connected"
        if (not supported(p) or p.accounts.get(a.id) is not a or type(a) is not Account or a.plugin is not p
                or a.id!=s["account_id"] or a.running is not True or a.state!=expected
                or a.data is not o["data"] or a.params is not o["params"] or type(a.params) is not dto.AccountStartParams
                or a.params.account_id!=a.id or facts.account_facts(a)!=o["account_facts"]
                or a.data.get("client") is not c or a.data.get("chat_settings_work") is not self.work
                or a.data.get("chat_settings_self_key")!=o["self_key"]
                or a.data.get("sync_lock") is not o["lock"] or type(o["lock"]) is not asyncio.Lock
                or a.data.get("sign_out_generation")!=o["generation"]
                or p._conn is not o["conn"] or p.init_params is not o["init"] or p._sign_out_initialize is not o["negotiated"]
                or p._sign_out_boundary is not o["boundary"] or p.capabilities is not o["caps"]
                or facts.cap_facts(p.capabilities)!=o["cap_values"] or method_facts(p)!=o["methods"]
                or admin.handshake(p)!=o["handshake"] or private_facts(p,a.settings)!=o["settings"]
                or tuple(sorted(a.params.secrets))!=o["runtime"]
                or private_facts(p,a.params.secrets)!=o["runtime_values"] or private_facts(p,a.secrets)!=o["secrets"]
                or a.data.get("sign_out_session_owner") is not o["session_owner"]
                or type(ctx) is not RequestContext or ctx.method!=o["method"] or ctx.account is not a
                or type(ctx.id) is not int or ctx.id!=o["raw_id"] or ctx.raw_params is not o["ctx_params"]
                or ctx.raw_params!=o["raw_params"] or ctx.conn is not o["conn"] or ctx.conn.closed or ctx.conn._done_reading
                or ctx.conn._inflight.get(ctx.id,(None,None))[1] is not ctx
                or getattr(ctx,"_native_sign_out",None) is not saved or saved.get("parent") is not ctx
                or not local and not saved["valid"]
                or saved["publication_generation"]!=a.data.get("sign_out_generation")
                or saved["boundary"].reads.get(saved["read_id"]) is not saved
                or getattr(c,"_sender",None) is not o["sender"] or type(o["sender"]) is not raw_transport.MTProtoSender
                or s.get("retiring") and a.data.get("sign_out_retiring") is not s):
            raise rpc.Unavailable("The original sign-out owner changed.")
        if not local and (any(x is None for x in o["transport"])
                or any(x is not y for x,y in zip(facts.transport_refs(c),o["transport"]))
                or o["sender"]._user_connected is not True or o["sender"]._reconnecting is not False
                or getattr(o["transport"][0],"_connected",None) is not True):raise rpc.Unavailable()
        if (type(c._request_retries) is not int or c._request_retries!=0
                or type(c._connection_retries) is not int or c._connection_retries!=0
                or c._auto_reconnect is not False or type(c.flood_sleep_threshold) is not int or c.flood_sleep_threshold!=0):raise rpc.Unavailable()
        key=o["self_key"]
        if type(key) is not tuple or len(key)!=2 or any(type(v) is not int for v in key) or not 0<key[0]<2**63 or not -(2**63)<=key[1]<2**63 or key[1]==0:raise rpc.AuthRequired()
        if s["final"]:
            old=saved["owner"]
            if (saved["read_ctx"] is not saved["original_read_ctx"]
                    or getattr(saved["read_ctx"],"_native_sign_out",None) is not saved
                    or saved["read_ctx"].raw_params!=saved["raw_params"]
                    or saved["read_ctx"].raw_params is not saved["read_raw_object"]
                    or any(not same_reference(old["identities"][k],o[k]) for k in _IDENTITY_KEYS)
                    or any(o[k]!=old[k] for k in _FACT_KEYS)
                    or not local and any(not same_reference(ref,v) for ref,v in zip(old["transport"],o["transport"]))):raise rpc.Unavailable()

class Unsupported(Exception):pass
@dataclass(frozen=True,repr=False)
class Facts:
    self_facts:tuple
    label:str
    session:object

async def observation(guard):
    owner=guard.owner["session_owner"]
    unsupported=owner is None or bool(set(guard.account.params.secrets)-set(contract.CLEANUP_KEYS))
    lease=guard.state.get("cleanup_lease")
    if lease is not None:
        lease.check();session=lease.snapshot
    else:session=None if owner is None else owner.snapshot()
    request=functions.users.GetUsersRequest([tl.InputUserSelf()]);wire.validate(request)
    rows=await raw_transport.raw(guard,request)
    if type(rows) is not list or len(rows)!=1:raise wire.fail()
    row=rows[0];wire.validate(row)
    user=profile_photos.user(row,*guard.owner["self_key"],own=True)
    label=" ".join(value for value in (row.first_name,row.last_name) if value)
    contract.validate_wire("SignOutSelf",{"user_id":str(row.id),"display_name":label})
    if unsupported:raise Unsupported()
    if lease is not None:lease.check()
    elif owner.snapshot()!=session:raise rpc.Unavailable()
    return Facts(user,label,session)

def issue(guard,snapshot):
    saved=guard.state["admission"];guard.check()
    if snapshot is None or proofs.proof_count(guard.plugin)>64:return unavailable_metadata()
    sequence=guard.plugin._sign_out_sequence
    if type(sequence) is not int or not 0<=sequence<2**128-1:return unavailable_metadata()
    guard.plugin._sign_out_sequence=sequence+1
    token=guard.plugin._sign_out_nonce+format(sequence+1,"032x")
    if proofs.token_live(guard.plugin,token):return unavailable_metadata()
    value={"version":1,"can_sign_out":True,"self":{"user_id":str(guard.owner["self_key"][0]),"display_name":snapshot.label},"proof_id":token,"read_id":saved["read_id"]}
    contract.validate_wire("SignOutPreviewResult",value)
    saved.update(snapshot=snapshot,proof_id=token,owner=guard.owner);guard.work[FAMILY]=saved
    return value

def unknown():
    return rpc.Unavailable("Sign-out completion could not be confirmed. This attempt cannot be retried.",outcome="unknown",retry_safe=False)

async def execute(guard):
    saved,state=guard.state["admission"],guard.state
    lease=guard.owner["session_owner"].acquire(saved["snapshot"].session,guard.check)
    state["cleanup_lease"]=lease
    if await observation(guard)!=saved["snapshot"]:raise rpc.Unavailable("The original human/session changed.")
    request=functions.auth.LogOutRequest();wire.validate(request)
    received=await raw_transport.raw(guard,request,mutation=True)
    if received is not wire.LOGGED_OUT:raise unknown()

async def complete(guard):
    from .session import disconnect
    state,saved,a=guard.state,guard.state["admission"],guard.account
    guard.check()
    state["close_started"]=True
    await raw_transport.settle(disconnect(guard.client),state)
    supervisor=a.data.get("sign_out_supervisor")
    if supervisor is not None:await raw_transport.settle(supervisor,state)
    # Original transport identities, captured before teardown, are the drain
    # owners; changed/None current handles never prove closure.
    original=state.get("transport_owner")
    if original is None:raise rpc.Unavailable()
    await original.drain(state)
    guard.check()
    await raw_transport.settle(asyncio.to_thread(state["cleanup_lease"].unlink),state)
    if state["cleanup_lease"].completed is not True:raise rpc.Unavailable()
    for key in contract.CLEANUP_KEYS:
        if key in guard.owner["runtime"]:
            guard.check()
            await raw_transport.settle(a.request("secrets.delete",{"key":key,"sign_out":{
                "proof_id":saved["proof_id"],"read_id":saved["read_id"],"final_id":state["id"]}}),state)
    guard.check();state["auth_required"]=True
    await raw_transport.settle(a.status("auth_required",ack=True),state)
    guard.check();state["completion"]=True
    return {"sign_out":{"version":1,"proof_id":saved["proof_id"],"read_id":saved["read_id"]}}

async def perform(guard):
    guard.task=asyncio.current_task();state=guard.state;locked=False
    try:
        async with asyncio.timeout_at(state["deadline"]):
            guard.check()
            if state["final"]:begin_retirement(guard)
            await raw_transport.settle(guard.owner["lock"].acquire(),state);locked=True
            guard.check()
            if state["final"]:
                state["transport_owner"]=raw_transport.TransportTasks(guard.owner["sender"],guard.client)
                await execute(guard)
            else:
                try:snapshot=await observation(guard)
                except Unsupported:snapshot=None
                result=issue(guard,snapshot)
        if state["final"]:result=await complete(guard)
        guard.check();state["success"]=True;return result
    except (Exception,asyncio.CancelledError):
        expire(state["admission"])
        if state["final"]:
            # Known received error has settled remote work, but never authorizes
            # unlink. Disconnect/close only; retain unmarked work in raw holder.
            if state.get("retiring") and state.get("task") is not None:
                from .session import disconnect
                try:
                    if not state.get("close_started"):
                        state["close_started"]=True
                        await raw_transport.settle(disconnect(guard.client),state)
                finally:
                    transport=state.get("transport_owner")
                    if transport is not None:await transport.drain(state)
            raise unknown() from None
        raise rpc.Unavailable("The original sign-out observation is unavailable.") from None
    finally:
        if locked:guard.owner["lock"].release()

async def invoke(plugin,account,client,params,*,final=False):
    saved=handler_admission(plugin,account,METHOD if final else READ);ctx=current_request()
    if (not supported(plugin) or type(ctx) is not RequestContext or type(saved) is not dict
            or saved.get("parent") is not ctx or saved["account"] is not account
            or params.account_id!=account.id or saved["consumed"] is not final):raise rpc.Unavailable()
    state=saved["job"]
    from .chat_flags import original_work
    work=original_work(plugin,account,client);guard=Guard(plugin,account,client,work,state);state["guard"]=guard;guard.check()
    if final:
        if proofs.proof_count(plugin)>=64:raise rpc.Unavailable()
        receipt={"status":"pending","expires":None,"saved":saved}
        plugin.__dict__.setdefault("_sign_out_receipts",{})[saved["proof_id"]]=receipt;saved["receipt"]=receipt
    task=asyncio.create_task(perform(guard));state["task"]=task;saved["working"]=True
    owned=account.data.setdefault("sign_out_tasks",set());owned.add(task)
    pool=plugin._chat_settings_pool;pool["tasks"].add(task)
    try:
        result=await raw_transport.settle(task,state);guard.check();return result
    finally:
        if task.done():
            owned.discard(task);pool["tasks"].discard(task);saved["working"]=False;state["settled"]=True
            if final:saved["receipt"].update(status="pending" if state["success"] else "unknown",expires=None)
