"""Locked TL constructors and real owned coroutines; no messenger connection."""
import asyncio
import copy
from dataclasses import replace
from datetime import UTC, datetime, timedelta
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.wire import to_wire
from telethon import errors as tg, functions, types as tl
from telethon.extensions import BinaryReader

from telegram_plugin import sessions
from telegram_plugin.plugin import TelegramPlugin
from test_wire import core, start  # Actual isolated SDK/NDJSON + schema validation.

NOW = datetime(2025, 1, 1, tzinfo=UTC)
HIGH = 9007199254740993
LOW = -(2**63)


def native(hash, *, current=False):
    # Go through the real pinned binary reader, including absent flag bits.
    value = tl.Authorization(hash, "Literal <device> 😀", "Observed OS", "system-version",
        1234, "Observed app", "app-version", NOW, NOW, "203.0.113.4", "Country", "Region",
        current=current, official_app=True)
    return BinaryReader(bytes(value)).tgread_object()


def fixture():
    state = {"rows": [native(0, current=True), native(HIGH), native(LOW)], "calls": [], "reads": 0,
             "me": 100, "hook": None, "write_result": True, "write_error": None, "keep_target": False}
    async def respond(request):
        request = BinaryReader(bytes(request)).tgread_object(); state["calls"].append(request)
        if isinstance(request, functions.account.GetAuthorizationsRequest):
            state["reads"] += 1
            result = tl.account.Authorizations(180, copy.deepcopy(state["rows"]))
            result = BinaryReader(bytes(result)).tgread_object()
        else:
            assert isinstance(request, (functions.account.ResetAuthorizationRequest, functions.auth.ResetAuthorizationsRequest))
            if state["write_error"] is not None:
                raise state["write_error"]
            if not state["keep_target"]:
                state["rows"] = [row for row in state["rows"] if row.current or
                    isinstance(request, functions.account.ResetAuthorizationRequest) and row.hash != request.hash]
            result = state["write_result"]
        if state["hook"] is not None:
            result = await state["hook"](request, result)
        return result
    client = AsyncMock(side_effect=respond)
    async def me(**kwargs):
        assert kwargs == {"input_peer": True}
        return tl.InputPeerUser(state["me"], 123)
    client.get_me.side_effect = me
    account = SimpleNamespace(id="a", running=True, state="connected", data={"client": client})
    plugin = TelegramPlugin(); plugin.capabilities = {**plugin.capabilities}; plugin.accounts["a"] = account
    return plugin, account, client, state


def request(value=HIGH):
    return dto.SessionsTerminateParams(account_id="a", session_id=None if value is None else str(value))


def writes(state):
    return [value for value in state["calls"] if not isinstance(value, functions.account.GetAuthorizationsRequest)]


def test_literal_bounded_session_projection_and_exact_constructor_hashes():
    async def run():
        plugin, account, _, state = fixture()
        result = to_wire(await plugin.list_sessions(account, dto.AccountParams(account_id="a")))
        assert [row["id"] for row in result["sessions"]] == ["0", str(HIGH), str(LOW)]
        assert result["sessions"][0] == {"id": "0", "device": "Literal <device> 😀", "platform": "Observed OS", "app": "Observed app",
            "ip": "203.0.113.4", "country": "Country", "location": "Region", "created_at": "2025-01-01T00:00:00.000Z",
            "active_at": "2025-01-01T00:00:00.000Z", "current": True, "official": True}
        assert all(key not in str(result) for key in ("access_hash", "api_hash", "system-version", "app-version", "ext"))
        assert len(state["calls"]) == 1 and state["calls"][0].CONSTRUCTOR_ID == 0xe320c158
        assert account.data["sessions_pool"]["active"] == 0
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("kind", ["duplicate", "empty", "no-current", "two-current", "type", "flag", "unknown-flag", "float-id", "overflow", "date", "text", "oversize", "ttl"])
def test_invalid_whole_authorization_list_never_becomes_filtered_success(kind):
    async def run():
        plugin, account, _, state = fixture()
        async def alter(req, value):
            if kind == "duplicate": value.authorizations.append(copy.deepcopy(value.authorizations[-1]))
            elif kind == "empty": value.authorizations = []
            elif kind == "no-current": value.authorizations[0].current = False
            elif kind == "two-current": value.authorizations[-1].current = True
            elif kind == "type": value.authorizations = [tl.User(100)]
            elif kind == "flag": value.authorizations[0].current = 1
            elif kind == "unknown-flag": value.authorizations[0].official_app = None
            elif kind == "float-id": value.authorizations[-1].hash = 1.0
            elif kind == "overflow": value.authorizations[-1].hash = 2**63
            elif kind == "date": value.authorizations[-1].date_active = NOW.replace(tzinfo=None)
            elif kind == "text": value.authorizations[-1].device_model = "x" * 4097
            elif kind == "oversize": value.authorizations *= 100
            else: value.authorization_ttl_days = True
            return value
        state["hook"] = alter
        with pytest.raises(rpc.Internal) as caught:
            await plugin.list_sessions(account, dto.AccountParams(account_id="a"))
        assert "203.0.113.4" not in str(caught.value) and writes(state) == []
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("value", ["00", "-0", "+1", " 1", "1.0", "1e3", "9223372036854775808", "-9223372036854775809", "", True, 1])
def test_invalid_session_ids_refuse_before_any_native_call(value):
    async def run():
        plugin, account, client, state = fixture()
        with pytest.raises(rpc.InvalidParams):
            await plugin.terminate_session(account, dto.SessionsTerminateParams(account_id="a", session_id=value))
        assert state["calls"] == [] and client.get_me.await_count == 0
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("target", [HIGH, LOW, None])
def test_exact_one_mutation_ack_and_postread_preserve_current_and_signed64_target(target):
    async def run():
        plugin, account, _, state = fixture()
        assert await plugin.terminate_session(account, request(target)) is None
        assert len(writes(state)) == 1 and state["reads"] == 2
        write = writes(state)[0]
        if target is None:
            assert write.CONSTRUCTOR_ID == 0x9fab0d1a and [row.hash for row in state["rows"]] == [0]
        else:
            assert write.CONSTRUCTOR_ID == 0xdf77f3bc and write.hash == target
            assert {row.hash for row in state["rows"]} == {0, LOW if target == HIGH else HIGH}
        assert account.data["sessions_pool"]["active"] == 0 and not account.data["sessions_pool"]["writing"]
    asyncio.run(asyncio.wait_for(run(), 5))


def test_current_foreign_and_empty_all_other_noop_have_only_real_fresh_preflight():
    async def run():
        plugin, account, _, state = fixture()
        with pytest.raises(rpc.NotSupported): await plugin.terminate_session(account, request(0))
        with pytest.raises(rpc.NotFound): await plugin.terminate_session(account, request(9876))
        state["rows"] = [native(0, current=True)]
        assert await plugin.terminate_session(account, request(None)) is None
        assert state["reads"] == 3 and writes(state) == []
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("kind,unknown", [("false", True), ("integer", True), ("postread", True), ("network", True), ("fresh", False), ("hash", False), ("flood", False), ("marker", True)])
def test_definite_native_rejection_vs_possible_write_unknown_no_replay(kind, unknown):
    async def run():
        plugin, account, _, state = fixture()
        if kind == "false": state["write_result"] = False
        elif kind == "integer": state["write_result"] = 1
        elif kind == "postread": state["keep_target"] = True
        elif kind == "network": state["write_error"] = OSError("private token or IP detail")
        elif kind == "fresh": state["write_error"] = tg.FreshResetAuthorisationForbiddenError(None)
        elif kind == "hash": state["write_error"] = tg.HashInvalidError(None)
        elif kind == "flood": state["write_error"] = tg.FloodWaitError(None, capture=23)
        else:
            marked = tg.HashInvalidError(None)
            marked.data = {"outcome": "unknown"}
            state["write_error"] = marked
        with pytest.raises(rpc.PluginError) as caught: await plugin.terminate_session(account, request())
        assert (caught.value.data.get("outcome") == "unknown") is unknown
        assert "private" not in str(caught.value) and "203.0.113.4" not in str(caught.value)
        assert len(writes(state)) == 1 and account.data["sessions_pool"]["active"] == 0
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("point", ["self", "preflight", "write", "postread", "account", "client", "caps", "me", "stop"])
def test_original_account_run_self_and_caps_checked_after_actual_awaits(point):
    async def run():
        plugin, account, client, state = fixture()
        original_me = client.get_me.side_effect
        if point == "self":
            async def changed_me(**kw):
                sessions.invalidate(account); return await original_me(**kw)
            client.get_me.side_effect = changed_me
        async def alter(req, value):
            if point == "preflight" and state["reads"] == 1: sessions.invalidate(account)
            if not isinstance(req, functions.account.GetAuthorizationsRequest):
                if point == "write": sessions.invalidate(account)
                elif point == "account": plugin.accounts["a"] = SimpleNamespace(id="a")
                elif point == "client": account.data["client"] = AsyncMock()
                elif point == "caps": plugin.capabilities = {**plugin.capabilities}
                elif point == "me": state["me"] = 101
                elif point == "stop": account.running = False
            if point == "postread" and state["reads"] == 2: sessions.invalidate(account)
            return value
        state["hook"] = alter
        with pytest.raises(rpc.PluginError) as caught: await plugin.terminate_session(account, request())
        expected = point not in ("self", "preflight")
        assert (caught.value.data.get("outcome") == "unknown") is expected
        assert len(writes(state)) == int(expected)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_four_actual_jobs_and_nonwaiting_mutation_lane_survive_lost_callers_and_drain_waiter():
    async def run():
        plugin, account, _, state = fixture(); reached = asyncio.Queue(); release = asyncio.Event()
        async def hold(req, value):
            await reached.put(None); await release.wait(); return value
        state["hook"] = hold
        callers = [asyncio.create_task(plugin.list_sessions(account, dto.AccountParams(account_id="a"))) for _ in range(4)]
        for _ in range(4): await reached.get()
        for caller in callers:
            caller.cancel()
            with pytest.raises(rpc.Cancelled): await caller
        assert account.data["sessions_pool"]["active"] == 4
        with pytest.raises(rpc.Unavailable): await plugin.list_sessions(account, dto.AccountParams(account_id="a"))
        waiter = asyncio.create_task(sessions.drain(account)); await asyncio.sleep(0); waiter.cancel()
        with pytest.raises(asyncio.CancelledError): await waiter
        assert account.data["sessions_pool"]["active"] == 4
        sessions.invalidate(account); release.set(); await sessions.drain(account)
        assert account.data["sessions_pool"]["active"] == 0 and writes(state) == []
        account.data["sessions_ready"] = True; state["hook"] = None
        entered = asyncio.Event(); release = asyncio.Event(); native_cancelled = asyncio.Event()
        async def hold_write(req, value):
            if not isinstance(req, functions.account.GetAuthorizationsRequest):
                entered.set()
                try: await release.wait()
                except asyncio.CancelledError:
                    native_cancelled.set(); await release.wait()  # Actual native task ignores cancel until explicit release.
            return value
        state["hook"] = hold_write
        caller = asyncio.create_task(plugin.terminate_session(account, request())); await entered.wait(); caller.cancel()
        with pytest.raises(rpc.PluginError) as caught: await caller
        assert caught.value.data["outcome"] == "unknown"
        with pytest.raises(rpc.Unavailable): await plugin.terminate_session(account, request(LOW))
        assert account.data["sessions_pool"]["writing"] and len(writes(state)) == 1
        actual, = tuple(account.data["sessions_pool"]["tasks"]); actual.cancel(); await native_cancelled.wait()
        assert account.data["sessions_pool"]["active"] == 1 and account.data["sessions_pool"]["writing"]
        sessions.invalidate(account); waiting = asyncio.create_task(sessions.drain(account)); await asyncio.sleep(0)
        assert not waiting.done(); release.set(); await waiting
        assert not account.data["sessions_pool"]["writing"] and account.data["sessions_pool"]["active"] == 0
    asyncio.run(asyncio.wait_for(run(), 5))


def test_deadline_before_native_write_is_read_failure_and_after_possible_write_is_unknown(monkeypatch):
    async def run():
        for method in ("sessions.list", "sessions.terminate"):
            plugin, account, client, state = fixture(); original = client.side_effect
            async def held(req):
                if method == "sessions.list" or isinstance(req, functions.account.ResetAuthorizationRequest):
                    await asyncio.Future()
                return await original(req)
            client.side_effect = held
            monkeypatch.setitem(METHODS, method, replace(METHODS[method], timeout_seconds=0.02))
            p = dto.AccountParams(account_id="a") if method == "sessions.list" else request()
            with pytest.raises(rpc.RpcTimeout) as caught: await sessions.invoke(plugin, account, client, p, method)
            assert (caught.value.data.get("outcome") == "unknown") is (method == "sessions.terminate")
            assert account.data["sessions_pool"]["active"] == 0 and not account.data["sessions_pool"]["writing"]
            assert client.call_count == (1 if method == "sessions.list" else 2)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_native_zero_dates_preserve_the_actual_decoded_epoch_instead_of_now():
    async def run():
        plugin, account, _, state = fixture()
        state["rows"][-1].date_created = state["rows"][-1].date_active = None
        value = to_wire(await plugin.list_sessions(account, dto.AccountParams(account_id="a")))
        assert value["sessions"][-1]["created_at"] == "1970-01-01T00:00:00.000Z"
        assert value["sessions"][-1]["active_at"] == "1970-01-01T00:00:00.000Z"
    asyncio.run(asyncio.wait_for(run(), 5))


def test_actual_sdk_schema_wire_list_target_and_all_other_native_sessions(core):
    assert core.initialize()["capabilities"]["sessions"] is True
    start(core, mode=60)
    p = {"account_id": "a"}
    result = core.call("sessions.list", p)
    assert [row["id"] for row in result["sessions"]] == ["0", str(HIGH), str(LOW)]
    assert core.error("sessions.terminate", {**p, "session_id": "0"})["data"]["code"] == "NOT_SUPPORTED"
    assert core.error("sessions.terminate", {**p, "session_id": "1234567"})["data"]["code"] == "NOT_FOUND"
    assert core.error("sessions.terminate", {**p, "session_id": "01"})["data"]["code"] == "INVALID_PARAMS"
    assert core.call("sessions.terminate", {**p, "session_id": str(LOW)}) == {}
    assert [row["id"] for row in core.call("sessions.list", p)["sessions"]] == ["0", str(HIGH)]
    assert core.call("sessions.terminate", p) == {}  # Absent means all others.
    assert [row["id"] for row in core.call("sessions.list", p)["sessions"]] == ["0"]
    assert core.call("sessions.terminate", {**p, "session_id": None}) == {}  # Fresh no-op, never current logout.
    start(core, mode=60, name="other")
    assert [row["id"] for row in core.call("sessions.list", {"account_id": "other"})["sessions"]] == ["0", str(HIGH), str(LOW)]
    assert core.shutdown() == 0


@pytest.mark.parametrize("mode,code,unknown", [(61,"NETWORK",True),(62,"NETWORK",True),(63,"FORBIDDEN",False),(64,"NETWORK",True),(65,"INTERNAL",False),(67,"NETWORK",True),(69,"INTERNAL",False)])
def test_actual_sdk_schema_wire_rejects_unverified_ack_page_self_and_native_failures(core, mode, code, unknown):
    start(core, mode=mode)
    result = core.error("sessions.terminate", {"account_id":"a", "session_id":str(HIGH)})
    assert result["data"]["code"] == code and (result["data"].get("outcome") == "unknown") is unknown
    assert "synthetic-private" not in str(result) and "203.0.113.4" not in str(result)
    assert core.shutdown() == 0


@pytest.mark.parametrize("core", ["without-sessions"], indirect=True)
def test_missing_sessions_capability_blocks_both_actual_sdk_handlers(core):
    assert not core.initialize()["capabilities"].get("sessions")
    start(core, mode=60)
    for method in ("sessions.list", "sessions.terminate"):
        assert core.error(method, {"account_id":"a"})["data"]["code"] == "NOT_SUPPORTED"
    assert core.shutdown() == 0


@pytest.mark.parametrize("change", ["hash", "created", "api", "flag"])
def test_postread_cannot_adopt_a_changed_current_authorization_or_malformed_flag(change):
    async def run():
        plugin, account, _, state = fixture()
        async def changed(req, value):
            if isinstance(req, functions.account.GetAuthorizationsRequest) and state["reads"] == 2:
                current = value.authorizations[0]
                if change == "hash": current.hash = 1
                elif change == "created": current.date_created += timedelta(seconds=1)
                elif change == "api": current.api_id += 1
                else: current.official_app = None
            return value
        state["hook"] = changed
        with pytest.raises(rpc.PluginError) as caught: await plugin.terminate_session(account, request())
        assert caught.value.data["outcome"] == "unknown" and len(writes(state)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


def test_original_capability_and_foreign_account_refuse_without_native_preflight():
    async def run():
        for change in ("capability", "foreign", "account", "running"):
            plugin, account, _, state = fixture()
            p = request()
            if change == "capability": plugin.capabilities["sessions"] = False
            elif change == "foreign": p = replace(p, account_id="other")
            elif change == "account": plugin.accounts["a"] = SimpleNamespace(id="a")
            else: account.running = False
            with pytest.raises(rpc.PluginError): await plugin.terminate_session(account, p)
            assert state["calls"] == []
    asyncio.run(asyncio.wait_for(run(), 5))
