"""Bounded observed MTProto authorizations, never login keys or web tokens."""
import asyncio
import json
import re
from datetime import UTC, datetime

from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.wire import to_wire
from telethon import errors as tg, functions, types as tl

from .self_identity import fresh_self_peer

from .session import translated
from .user_lists import unknown_marker

MAX_SESSIONS = 256
MAX_TEXT = 4096
MAX_RESULT = 1024 * 1024


def invalidate(account):
    account.data.pop("sessions_work", None)
    account.data["sessions_ready"] = False
    # Actual jobs and the nonwaiting write lane remain until native settlement.


async def drain(account):
    pool = account.data.get("sessions_pool")
    if pool is not None and pool["tasks"]:
        await asyncio.shield(asyncio.gather(*tuple(pool["tasks"]), return_exceptions=True))


def unknown(error=None):
    data = {"reason": "outcome_unknown", "outcome": "unknown", "retry_safe": False}
    message = "Sessions may have changed. Read the session list before another action."
    if isinstance(error, rpc.FloodWait):
        return rpc.PluginError(message, code=error.code, seconds=error.seconds, **data)
    if isinstance(error, (rpc.RpcTimeout, TimeoutError)):
        return rpc.RpcTimeout(message, **data)
    return rpc.NetworkError(message, **data)


def number(value, bits=64):
    if type(value) is not int or not -(2**(bits-1)) <= value < 2**(bits-1):
        raise rpc.Internal("Telegram returned an invalid session number.")
    return value


def session_id(value):
    if (not isinstance(value, str) or not 1 <= len(value) <= 20
            or re.fullmatch(r"-?(0|[1-9][0-9]*)", value) is None):
        raise rpc.InvalidParams(field="session_id")
    parsed = int(value)
    if str(parsed) != value or not -(2**63) <= parsed < 2**63:
        raise rpc.InvalidParams(field="session_id")
    return parsed


def text(value):
    try:
        valid = isinstance(value, str) and len(value) <= MAX_TEXT and len(value.encode()) <= MAX_TEXT
    except UnicodeError:
        valid = False
    if not valid:
        raise rpc.Internal("Telegram returned unavailable or excessive session text.")
    return value


def flag(value):
    # Actual Authorization.from_reader produces bool for every native flag.
    if type(value) is not bool:
        raise rpc.Internal("Telegram returned an unavailable session flag.")
    return value


def date(value):
    if value is None:
        return None  # Unknown dates stay absent; never substitute now.
    if not isinstance(value, datetime) or value.tzinfo is None or value.utcoffset() is None or value.microsecond:
        raise rpc.Internal("Telegram returned an invalid session date.")
    value = value.astimezone(UTC)
    if not -(2**31) <= int(value.timestamp()) < 2**31:
        raise rpc.Internal("Telegram returned an out-of-range session date.")
    return value


class Work:
    def __init__(self, plugin, account, client, work, state):
        self.plugin, self.account, self.client, self.work, self.state = plugin, account, client, work, state
        self.me = None

    def check(self):
        if (self.plugin.accounts.get(self.account.id) is not self.account
                or not self.account.running or self.account.state != "connected"
                or self.account.data.get("client") is not self.client
                or self.account.data.get("sessions_work") is not self.work
                or self.account.data.get("sessions_ready", True) is not True
                or self.plugin.capabilities is not self.work["caps"]
                or self.plugin.capabilities.get("sessions") is not True):
            raise rpc.Unavailable("This session operation belongs to an unavailable account run.")
        if self.state["cancelled"] and not self.state["dispatched"]:
            raise rpc.Cancelled()

    async def call(self, request):
        self.check()
        try:
            return await self.client(request)
        finally:
            self.check()

    async def self_identity(self):
        self.check()
        try:
            me = await fresh_self_peer(self.client)
        finally:
            self.check()
        if not isinstance(me, tl.InputPeerUser) or type(me.user_id) is not int or not 0 < me.user_id < 2**63:
            raise rpc.AuthRequired()
        if self.me is not None and me.user_id != self.me:
            raise rpc.Unavailable("The original Telegram session identity changed.")
        self.me = me.user_id


async def snapshot(guard):
    result = await guard.call(functions.account.GetAuthorizationsRequest())
    await guard.self_identity()
    if (not isinstance(result, tl.account.Authorizations) or not isinstance(result.authorizations, list)
            or not 1 <= len(result.authorizations) <= MAX_SESSIONS
            or number(result.authorization_ttl_days, 32) < 0):
        raise rpc.Internal("Telegram returned an unavailable or excessive authorization list.")
    rows, ids, current = [], set(), []
    for raw in result.authorizations:
        if not isinstance(raw, tl.Authorization):
            raise rpc.Internal("Telegram returned an incomplete authorization.")
        key = number(raw.hash)
        if key in ids:
            raise rpc.Internal("Telegram returned duplicate authorization identities.")
        ids.add(key)
        active, official = flag(raw.current), flag(raw.official_app)
        for field in ("password_pending", "encrypted_requests_disabled", "call_requests_disabled", "unconfirmed"):
            flag(getattr(raw, field))
        number(raw.api_id, 32)
        # Validate ignored native strings too; never project raw TL dictionaries.
        text(raw.system_version); text(raw.app_version)
        row = dto.Session(id=str(key), device=text(raw.device_model), platform=text(raw.platform), app=text(raw.app_name),
            ip=text(raw.ip), country=text(raw.country), location=text(raw.region),
            created_at=date(raw.date_created), active_at=date(raw.date_active), current=active, official=official)
        if active:
            current.append((key, row.created_at, raw.api_id))
        rows.append(row)
    if len(current) != 1:
        raise rpc.Internal("Telegram did not identify exactly one current session.")
    value = dto.SessionsListResult(sessions=rows)
    if len(json.dumps(to_wire(value), ensure_ascii=False, separators=(",", ":")).encode()) > MAX_RESULT:
        raise rpc.Internal("Telegram returned excessive authorization metadata.")
    return value, current[0]


async def terminate(guard, p):
    before, current = await snapshot(guard)
    target = None if p.session_id is None else session_id(p.session_id)
    if target is not None:
        matches = [row for row in before.sessions if row.id == p.session_id]
        if len(matches) != 1:
            raise rpc.NotFound("This authorization is absent from the current account.", kind="session")
        if matches[0].current or target == 0:
            raise rpc.NotSupported("Terminating the current session is not supported.", capability="sessions")
        request = functions.account.ResetAuthorizationRequest(hash=target)
    else:
        if all(row.current for row in before.sessions):
            return None  # Genuine full fresh observation, no mutation was issued.
        request = functions.auth.ResetAuthorizationsRequest()
    guard.check()
    guard.state["dispatched"] = True
    try:
        result = await guard.call(request)
    except Exception as error:
        failure = translated(error)
        if isinstance(error, tg.FreshResetAuthorisationForbiddenError):
            failure = rpc.Forbidden("Telegram does not yet allow this session to terminate others.")
        if (isinstance(error, tg.RPCError) and not unknown_marker(error) and not unknown_marker(failure)
                and isinstance(failure, (rpc.Forbidden, rpc.InvalidParams, rpc.NotFound, rpc.AuthRequired, rpc.FloodWait))):
            guard.state["rejected"] = True
        raise failure from None
    if result is not True:
        raise rpc.Internal("Telegram did not confirm authorization termination.")
    after, observed = await snapshot(guard)
    if observed != current or (target is None and any(not row.current for row in after.sessions)) or (
            target is not None and any(row.id == p.session_id for row in after.sessions)):
        raise rpc.Internal("Telegram did not confirm the requested final session state.")
    return None


async def perform(plugin, account, client, work, pool, state, p, method):
    guard = Work(plugin, account, client, work, state)
    try:
        async with asyncio.timeout(METHODS[method].timeout_seconds):
            guard.check()
            await guard.self_identity()
            if method == "sessions.list":
                result, _ = await snapshot(guard)
            else:
                result = await terminate(guard, p)
            guard.check()
            return result
    except (Exception, asyncio.CancelledError) as error:
        failure = translated(error) if isinstance(error, Exception) else rpc.Cancelled()
        if state["dispatched"] and not state.get("rejected"):
            raise unknown(failure) from None
        if isinstance(error, TimeoutError):
            raise rpc.RpcTimeout() from None
        raise failure from None
    finally:
        pool["active"] -= 1
        if method == "sessions.terminate":
            pool["writing"] = False


async def invoke(plugin, account, client, p, method):
    from . import sign_out
    sign_out.handler_admission(plugin,account,method if "method" in locals() else "native.direct")
    if p.account_id != account.id:
        raise rpc.InvalidParams(field="account_id")
    if method == "sessions.terminate" and p.session_id is not None:
        session_id(p.session_id)
    pool = account.data.setdefault("sessions_pool", {"active": 0, "tasks": set(), "writing": False})
    work = account.data.get("sessions_work")
    if work is None or work["client"] is not client or work["caps"] is not plugin.capabilities:
        work = {"client": client, "caps": plugin.capabilities}
        account.data["sessions_work"] = work
    state = {"cancelled": False, "dispatched": False}
    Work(plugin, account, client, work, state).check()
    writing = method == "sessions.terminate"
    if pool["active"] >= 4 or writing and pool["writing"]:
        raise rpc.Unavailable("Too many session operations are active.")
    pool["active"] += 1
    if writing:
        pool["writing"] = True
    task = asyncio.create_task(perform(plugin, account, client, work, pool, state, p, method))
    pool["tasks"].add(task)
    def completed(task):
        pool["tasks"].discard(task)
        if not task.cancelled():
            task.exception()
    task.add_done_callback(completed)
    try:
        return await asyncio.shield(task)
    except asyncio.CancelledError:
        state["cancelled"] = True
        if state["dispatched"]:
            raise unknown() from None
        raise rpc.Cancelled() from None
