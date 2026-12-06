"""One original own-profile observation and one reviewed name/bio mutation.

Wire tuples are private lineage, not authority by themselves. Actual raw work,
account lane and sync lock survive every caller/SDK cancellation until settlement.
"""
import asyncio
import copy
import secrets
import weakref
from dataclasses import replace
from time import monotonic

from contact_hub_sdk import Account, current_request, errors as rpc, types as dto
from contact_hub_sdk import profile_update as contract
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.transport import RequestContext
from telethon import functions, types as tl
from . import own_profile_update_wire as wire, raw_transport, profiles
from . import group_create as facts, group_member_admin as admin, group_member_invite as proofs
from . import profile_photos

READ, METHOD, FAMILY = "profile.get", "profile.update", "profile_update_view"
CAPABILITY = {"review_profile": 1, "fields": ["first_name", "last_name", "bio"]}
SIBLINGS = frozenset(("contacts.info", "contacts.set", "blocked.set", "lookup.username", "lookup.phone"))
_HANDLERS = None
_METHODS = tuple(METHODS[n] for n in (READ, METHOD))
_TYPES = (dto.ProfileGetParams, dto.ProfileUpdateParams, dto.ProfileResult)


def bind_handlers(cls):
    global _HANDLERS
    _HANDLERS = tuple((name, attr, getattr(cls, attr), getattr(cls, attr).__code__)
        for name, attr in ((READ, "own_profile"), (METHOD, "update_own_profile")))


def initialize(plugin, params):
    revoke(plugin)
    plugin._own_profile_initialize = getattr(plugin, "_create_initialize", None)


def method_facts(plugin):
    return tuple((id(METHODS.get(name)), plugin._handlers.get(name),
        getattr(getattr(plugin, plugin._handlers.get(name, ""), None), "__func__", None))
        for name in (READ, METHOD))


def supported(plugin, *, advertising=False):
    from .own_profile_update_boundary import Boundary
    init, original = plugin.init_params, getattr(plugin, "_own_profile_initialize", None)
    boundary = getattr(plugin, "_own_profile_boundary", None)
    caps = dict(plugin.capabilities)
    if advertising: caps["profile.edit"] = copy.deepcopy(CAPABILITY)
    return (type(original) is tuple and len(original) == 8 and original[0] is init
        and original[1] is plugin._conn
        and original[2:6] == (plugin.api_version, plugin.version, getattr(init, "api_version", None), plugin.core_api_version)
        and type(init) is dto.InitializeParams and type(plugin.manifest) is dto.Manifest
        and original[6] is plugin.manifest
        and original[7] == (plugin.manifest.id, plugin.manifest.api_version, plugin.manifest.version)
        and plugin.manifest.api_version == plugin.api_version and plugin.manifest.version == plugin.version
        and type(plugin.core_api_version) is tuple and plugin.core_api_version[:1] == (1,)
        and len(plugin.core_api_version) == 3 and plugin.core_api_version[1] >= 12
        and contract.declarations_supported(init.api_version, plugin.api_version, caps, plugin._handlers)
        and type(boundary) is Boundary and boundary.conn is plugin._conn and boundary.live()
        and _HANDLERS is not None and all(plugin._handlers.get(name) == attr
            and getattr(getattr(plugin, attr, None), "__func__", None) is fn and fn.__code__ is code
            for name, attr, fn, code in _HANDLERS)
        and tuple(METHODS.get(n) for n in (READ, METHOD)) == _METHODS
        and all(METHODS.get(n) is old for n, old in zip((READ, METHOD), _METHODS))
        and (_METHODS[0].timeout_seconds, _METHODS[0].progress, _METHODS[0].capability) == (60, False, "profile")
        and (_METHODS[1].timeout_seconds, _METHODS[1].progress, _METHODS[1].capability) == (600, True, "profile.edit")
        and (dto.ProfileGetParams, dto.ProfileUpdateParams, dto.ProfileResult) == _TYPES
        and wire.pinned())


def unavailable_metadata():
    return {"version": 1, "can_edit": False, "proof_id": None, "read_id": None, "fields": None}


def expire(saved):
    saved["valid"] = False
    timer = saved.pop("timer", None)
    if timer is not None: timer.cancel()
    account = saved["account"]
    if account.data.get("own_profile_authority") is saved:
        account.data.pop("own_profile_authority", None)
    work = account.data.get("chat_settings_work") or {}
    if work.get(FAMILY) is saved: work[FAMILY] = None
    if not saved.get("working") and not saved.get("receipt"):
        boundary = saved["boundary"]
        if boundary.reads.get(saved.get("read_id")) is saved:
            boundary.reads.pop(saved["read_id"], None)


def revoke(plugin, account_id=None, *, preserve=None):
    boundary = getattr(plugin, "_own_profile_boundary", None)
    for account in plugin.accounts.values():
        if account_id is not None and account.id != account_id: continue
        generation = account.data.get("own_profile_generation", 0) + 1
        account.data["own_profile_generation"] = generation
        if boundary is not None:
            for saved in tuple(boundary.reads.values()):
                if saved["account"] is account and saved is not preserve: expire(saved)
        saved = account.data.get("own_profile_authority")
        if saved is not None and saved is not preserve: expire(saved)
        if preserve is not None and preserve["account"] is account:
            preserve["publication_generation"] = generation
        profile_photos.invalidate(account)


def invalidate(account):
    if getattr(account, "plugin", None) is not None: revoke(account.plugin, account.id)


async def drain(account):
    tasks = tuple(account.data.get("own_profile_tasks", ()))
    if tasks: await raw_transport.settle(asyncio.gather(*tasks, return_exceptions=True), {"cancelled": False})


def prune_receipts(plugin):
    for token, receipt in tuple(getattr(plugin, "_own_profile_receipts", {}).items()):
        if receipt["status"] not in ("pending", "unknown") and receipt["expires"] <= monotonic():
            plugin._own_profile_receipts.pop(token, None)
            saved = receipt["saved"]
            saved.pop("receipt", None)
            expire(saved)


def admit(plugin, account, started):
    saved = {"account": account, "boundary": plugin._own_profile_boundary,
        "generation": account.data["own_profile_generation"], "publication_generation": account.data["own_profile_generation"],
        "started": started, "expires": started+60, "valid": True, "consumed": False,
        "read_id": None, "proof_id": None, "snapshot": None}
    saved["timer"] = asyncio.get_running_loop().call_later(max(0, saved["expires"]-monotonic()), expire, saved)
    account.data["own_profile_authority"] = saved
    return saved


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
    saved = account.data.get("own_profile_authority")
    if (type(saved) is not dict or saved.get("valid") is not True or saved["consumed"]
            or saved.get("published") is not True or saved["expires"] <= monotonic()
            or saved.get("snapshot") is None or saved.get("proof_id") != params["review"]["proof_id"]
            or saved.get("read_id") != params["review"]["read_id"]
            or saved["account"] is not account or saved["boundary"].reads.get(saved["read_id"]) is not saved
            or saved["read_ctx"].cancelled or saved["read_ctx"].raw_params != saved["raw_params"]
            or saved["read_ctx"].raw_params is not saved["read_raw_object"]
            or saved["read_ctx"].id != saved["read_id"] or saved["read_ctx"].method != READ
            or getattr(saved["read_ctx"], "_native_own_profile", None) is not saved
            or saved["publication_generation"] != account.data.get("own_profile_generation")):
        raise rpc.Unavailable("Read this original own profile again.")
    saved["consumed"] = True
    account.data.pop("own_profile_authority", None)
    work = account.data.get("chat_settings_work") or {}
    if work.get(FAMILY) is saved: work[FAMILY] = None
    return saved


class Guard:
    def __init__(self, plugin, account, client, work, state):
        self.plugin, self.account, self.client, self.work, self.state = plugin, account, client, work, state
        ctx = current_request()
        self.task = None
        self.owner = state["own_profile_owner"] = {
            "parent": ctx, "sender": getattr(client, "_sender", None), "conn": plugin._conn,
            "init": plugin.init_params, "negotiated": plugin._own_profile_initialize,
            "methods": method_facts(plugin), "handshake": admin.handshake(plugin),
            "caps": plugin.capabilities, "cap_values": facts.cap_facts(plugin.capabilities),
            "boundary": plugin._own_profile_boundary, "data": account.data, "params": account.params,
            "account_facts": facts.account_facts(account), "lock": account.data.get("sync_lock"),
            "self_key": copy.deepcopy(account.data.get("chat_settings_self_key")),
            "transport": facts.transport_refs(client), "raw_params": copy.deepcopy(ctx.raw_params),
            "ctx_params": ctx.raw_params, "raw_id": ctx.id, "method": ctx.method,
            "generation": account.data.get("own_profile_generation"), "work": work, "client": client}

    def check(self):
        o, p, a, c, s = self.owner, self.plugin, self.account, self.client, self.state
        ctx, sender, saved = o["parent"], o["sender"], s["admission"]
        if monotonic() >= s["deadline"]: raise rpc.RpcTimeout()
        if s["cancelled"] or ctx.cancelled or self.task is not None and self.task.cancelling(): raise rpc.Cancelled()
        if (not supported(p) or p.accounts.get(a.id) is not a or type(a) is not Account or a.plugin is not p
                or a.id != s["account_id"] or a.running is not True or a.state != "connected"
                or a.data is not o["data"] or a.params is not o["params"] or type(a.params) is not dto.AccountStartParams
                or a.params.account_id != a.id or facts.account_facts(a) != o["account_facts"]
                or a.data.get("client") is not c or a.data.get("chat_settings_work") is not self.work
                or a.data.get("chat_settings_ready") is not True or a.data.get("chat_settings_self_key") != o["self_key"]
                or a.data.get("sync_lock") is not o["lock"] or type(o["lock"]) is not asyncio.Lock
                or a.data.get("own_profile_generation") != o["generation"]
                or p._conn is not o["conn"] or p.init_params is not o["init"] or p._own_profile_initialize is not o["negotiated"]
                or p._own_profile_boundary is not o["boundary"] or p.capabilities is not o["caps"]
                or facts.cap_facts(p.capabilities) != o["cap_values"] or method_facts(p) != o["methods"]
                or admin.handshake(p) != o["handshake"]
                or type(ctx) is not RequestContext or ctx.method != o["method"] or ctx.account is not a
                or type(ctx.id) is not int or ctx.id != o["raw_id"] or ctx.raw_params is not o["ctx_params"]
                or ctx.raw_params != o["raw_params"] or ctx.conn is not o["conn"] or ctx.conn.closed or ctx.conn._done_reading
                or ctx.conn._inflight.get(ctx.id, (None, None))[1] is not ctx
                or getattr(ctx, "_native_own_profile", None) is not saved or saved.get("parent") is not ctx
                or not saved["valid"] or saved["expires"] <= monotonic()
                or saved["publication_generation"] != a.data.get("own_profile_generation")
                or saved["boundary"].reads.get(saved["read_id"]) is not saved
                or getattr(c, "_sender", None) is not sender or type(sender) is not raw_transport.MTProtoSender
                or any(x is None for x in o["transport"])
                or any(x is not y for x,y in zip(facts.transport_refs(c), o["transport"]))
                or sender._user_connected is not True or sender._reconnecting is not False
                or getattr(o["transport"][0], "_connected", None) is not True
                or type(c._request_retries) is not int or c._request_retries != 0
                or type(c._connection_retries) is not int or c._connection_retries != 0
                or c._auto_reconnect is not False or type(c.flood_sleep_threshold) is not int or c.flood_sleep_threshold != 0):
            raise rpc.Unavailable("The original own profile interval is unavailable.")
        key = o["self_key"]
        if type(key) is not tuple or len(key) != 2 or any(type(v) is not int for v in key) or not 0 < key[0] < 2**63 or not -(2**63) <= key[1] < 2**63 or key[1] == 0:
            raise rpc.AuthRequired()
        if s["final"]:
            old = saved["owner"]
            if (saved["read_ctx"].cancelled or saved["read_ctx"] is not saved["original_read_ctx"]
                    or getattr(saved["read_ctx"], "_native_own_profile", None) is not saved
                    or saved["read_ctx"].raw_params != saved["raw_params"]
                    or saved["read_ctx"].raw_params is not saved["read_raw_object"]
                    or any(not same_reference(old["identities"][k],o[k]) for k in _IDENTITY_KEYS)
                    or any(o[k] != old[k] for k in _FACT_KEYS)
                    or any(not same_reference(ref,v) for ref,v in zip(old["transport"],o["transport"]))):
                raise rpc.Unavailable("The original own profile observation changed.")


def self_user(row, key):
    wire.validate(row)
    result = profile_photos.user(row, key[0], key[1], own=True)
    if row.id % 1000 == 0 or row.id in (1271266957, 708513): raise wire.fail()
    if type(row.first_name) is not str or not row.first_name.strip(): raise wire.fail()
    return result


def fields(user, full):
    value = {"first_name": user.first_name, "last_name": user.last_name or "", "bio": full.about or ""}
    contract.validate_wire("ProfileUpdateFields", value)
    return value, (user.first_name is not None, user.last_name is not None, full.about is not None)


async def identity(guard):
    key = guard.owner["self_key"]
    rows = await raw_transport.raw(guard, functions.users.GetUsersRequest([tl.InputUserSelf()]))
    if type(rows) is not list or len(rows) != 1: raise wire.fail()
    return (self_user(rows[0], key), rows[0].first_name, rows[0].last_name)


async def full_self(guard, expected, *, original_names=True):
    result = await raw_transport.raw(guard, functions.users.GetFullUserRequest(tl.InputUserSelf()))
    wire.validate(result)
    if type(result) is not tl.users.UserFull or type(result.full_user) is not tl.UserFull or result.full_user.id != guard.owner["self_key"][0]: raise wire.fail()
    if type(result.users) is not list or type(result.chats) is not list or len(result.users)>256 or len(result.chats)>256: raise wire.fail()
    seen = set(); own = None
    for row in result.users:
        if type(row) not in (tl.User, tl.UserEmpty) or type(row.id) is not int or not 0 < row.id < 2**63 or row.id in seen: raise wire.fail()
        seen.add(row.id)
        if row.id == guard.owner["self_key"][0]:
            if self_user(row, guard.owner["self_key"]) != expected[0]: raise wire.fail()
            if original_names and (row.first_name, row.last_name) != expected[1:]: raise wire.fail()
            own = row
        elif type(row) is tl.User:
            if row.min is not False or row.deleted is not False or row.bot is not False or row.support is not False or row.is_self is not False: raise wire.fail()
    if own is None: raise wire.fail()
    seen = set()
    for row in result.chats:
        if type(row) not in (tl.Chat, tl.ChatEmpty, tl.ChatForbidden, tl.Channel, tl.ChannelForbidden): raise wire.fail()
        if type(row.id) is not int or not 0 < row.id < 2**63 or row.id in seen: raise wire.fail()
        seen.add(row.id)
        if getattr(row,"min",False) is not False: raise wire.fail()
    full = result.full_user
    if type(full.common_chats_count) is not int or not 0 <= full.common_chats_count < 2**31: raise wire.fail()
    known, presence = fields(own, full)
    return result, known, presence


def project(result, key):
    # The ordinary DTO keeps None for absent last_name/about. Only edit fields
    # carry independently known empty values from the same complete raw read.
    value = profiles.project(result, key[0], own=True)
    return value.profile


def issue(guard, result, known, presence, identity_value):
    saved = guard.state["admission"]
    metadata = unavailable_metadata()
    if saved.get("issue_allowed",True) and proofs.proof_count(guard.plugin) <= 64:
        nonce = secrets.token_hex(32)
        if not proofs.token_live(guard.plugin, nonce):
            saved.update(snapshot=(identity_value, copy.deepcopy(known), presence), proof_id=nonce, owner=guard.owner, read_guard=guard)
            guard.work[FAMILY] = saved
            metadata = {"version":1,"can_edit":True,"proof_id":nonce,"read_id":saved["read_id"],"fields":known}
    contract.validate_wire("ProfileUpdateMetadata", metadata)
    profile = project(result, guard.owner["self_key"])
    return {"profile":replace(profile, ext={**(profile.ext or {}),"telegram":{"profile_update":metadata}})}


def detail(saved, phase):
    value = {"version":1,"proof_id":saved["proof_id"],"read_id":saved["read_id"],"phase":phase,"retry_safe":False}
    contract.validate_wire("ProfileUpdateDetail", value)
    return rpc.PluginError("The reviewed profile change was refused.", code="INVALID_PARAMS", profile_update=value)


def unknown():
    return rpc.NetworkError("The profile change may have applied. The original attempt cannot be retried.", outcome="unknown", retry_safe=False)


async def execute(guard):
    saved, patch = guard.state["admission"], guard.owner["raw_params"]
    expected_identity, before, presence = saved["snapshot"]
    if await identity(guard) != expected_identity: raise wire.fail()
    _, now, current_presence = await full_self(guard, expected_identity)
    if now != before or current_presence != presence: raise rpc.Unavailable()
    changes = {k:patch[k] for k in ("first_name","last_name","bio") if k in patch and patch[k] != before[k]}
    if not changes: raise rpc.InvalidParams()
    request = functions.account.UpdateProfileRequest(**{("about" if k=="bio" else k):v for k,v in changes.items()})
    wire.validate(request)
    reply = await raw_transport.raw(guard, request, mutation=True)
    if self_user(reply, guard.owner["self_key"]) != expected_identity[0]: raise wire.fail()
    for key in ("first_name","last_name"):
        if key in changes and (getattr(reply,key) or "") != changes[key]: raise wire.fail()
    result, observed, post_presence = await full_self(guard, expected_identity, original_names=False)
    final_self = await identity(guard)
    if final_self[0] != expected_identity[0]: raise wire.fail()
    for i, key in enumerate(("first_name", "last_name")):
        value = final_self[i+1]
        if (value or "") != observed[key] or key not in changes and (value is not None) != presence[i]: raise wire.fail()
    for i,key in enumerate(("first_name","last_name","bio")):
        if observed[key] != changes.get(key,before[key]) or key not in changes and post_presence[i] != presence[i]: raise wire.fail()
    guard.check()
    return {"profile":project(result, guard.owner["self_key"]), "profile_update":{"version":1,"proof_id":saved["proof_id"],"read_id":saved["read_id"]}}


async def perform(guard):
    guard.task = asyncio.current_task(); state = guard.state; locked = False
    try:
        async with asyncio.timeout_at(state["deadline"]):
            guard.check()
            await raw_transport.settle(guard.owner["lock"].acquire(), state); locked = True
            guard.check()
            if state["final"]: result = await execute(guard)
            else:
                own = await identity(guard)
                full, known, presence = await full_self(guard, own)
                guard.check(); result = issue(guard, full, known, presence, own)
            guard.check(); state["success"] = True
            return result
    except (Exception, asyncio.CancelledError):
        if state["final"]:
            if not state["dispatched"]:
                state["refusal"] = "before_remote"
            elif state.get("own_profile_received_error") in ((400,"FIRSTNAME_INVALID"),(400,"ABOUT_TOO_LONG")):
                state["refusal"] = "server_refused"
            if state.get("refusal") is not None: raise detail(state["admission"], state["refusal"]) from None
            raise unknown() from None
        expire(state["admission"])
        raise rpc.Unavailable("The original own profile could not be read.") from None
    finally:
        if locked: guard.owner["lock"].release()


async def invoke(plugin, account, client, params, *, final=False):
    from . import sign_out
    sign_out.handler_admission(plugin,account,method if "method" in locals() else "native.direct")
    from .chat_leave import handler_admission
    handler_admission(plugin,account,METHOD if final else READ)
    ctx = current_request(); saved = getattr(ctx,"_native_own_profile",None)
    if (not supported(plugin) or type(ctx) is not RequestContext or type(saved) is not dict
            or saved.get("parent") is not ctx or saved["account"] is not account
            or params.account_id != account.id or ctx.method != (METHOD if final else READ)
            or final != saved["consumed"]):
        raise rpc.Unavailable("Read the original own profile again.")
    state = saved["job"]
    from .chat_flags import original_work
    work = original_work(plugin, account, client)
    guard = Guard(plugin, account, client, work, state)
    state["guard"] = guard
    guard.check()
    if final:
        if proofs.proof_count(plugin) >= 64: raise rpc.Unavailable()
        receipt = {"status":"pending","expires":None,"saved":saved}
        plugin.__dict__.setdefault("_own_profile_receipts",{})[saved["proof_id"]] = receipt
        saved["receipt"] = receipt
    task = asyncio.create_task(perform(guard)); state["task"] = task; saved["working"] = True
    owned = account.data.setdefault("own_profile_tasks",set()); owned.add(task)
    pool = plugin._chat_settings_pool; pool["tasks"].add(task)
    try:
        result = await raw_transport.settle(task,state)
        guard.check()
        return result
    finally:
        if task.done():
            owned.discard(task); pool["tasks"].discard(task); saved["working"] = False; state["settled"] = True
            receipt = saved.get("receipt")
            if receipt is not None:
                receipt["status"] = "acknowledged" if state["success"] else "refused" if state.get("refusal") else "unknown"
                receipt["expires"] = None if receipt["status"] == "unknown" else monotonic()+60
