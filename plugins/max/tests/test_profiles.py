"""Fresh pinned native CONTACT_INFO and original-runtime profile projection."""
import asyncio
import json
import time
from types import SimpleNamespace

import pytest
from contact_hub_sdk import AuthRequired, InvalidParams, NotFound, PluginError, Unavailable, types as T
from contact_hub_sdk.wire import to_wire
from pymax.protocol import Opcode
from pymax.types.domain.user import User

from max_plugin.adapter import PyMaxAdapter
from max_plugin.plugin import MaxPlugin, Runtime
from max_plugin.settings import Settings
from test_wire import sign_in


def row(user=1, **changes):
    value = {"id": user, "updateTime": 1767225600123,
             "names": [{"type": "CUSTOM", "firstName": "Local address label"},
                       {"type": "ONEME", "firstName": "Original", "lastName": "<name> 😀"}],
             "description": "Literal <bio>", "phone": 15550000001,
             "baseUrl": "https://example.invalid/avatar", "photoId": 99, "link": "https://example.invalid/unproved-handle",
             "bday": "unproved-format", "flags": 255, "accountStatus": 1}
    value.update(changes)
    return value


def adapter(response, *, on_call=None):
    calls = []
    value = PyMaxAdapter(None, None, Settings(30, None), None)
    value.me = 1
    value._profile_active = True

    async def invoke(opcode, payload):
        calls.append((opcode, payload))
        if on_call:
            await on_call(value)
        if isinstance(response, BaseException):
            raise response
        return SimpleNamespace(payload=response)

    async def close():
        return None

    value.client = SimpleNamespace(_app=SimpleNamespace(invoke=invoke), close=close,
        users={1: User(id=1, names=[{"name": "Stale cached login name"}])},
        me=SimpleNamespace(contact=User(id=1, names=[{"name": "Stale self name"}])))
    return value, calls


@pytest.mark.parametrize("user", [1, 2])
def test_native_profile_reads_exactly_one_fresh_contact_and_ignores_cached_or_custom_labels(user):
    async def run():
        raw = row(user)
        assert User.model_validate(raw).id == user
        value, calls = adapter({"contacts": [raw]})
        result = to_wire(await value.profile(user))
        assert calls == [(Opcode.CONTACT_INFO, {"contactIds": [user]})]
        assert result == {"user_id": str(user), "display_name": "Original <name> 😀", "first_name": "Original",
                          "last_name": "<name> 😀", "phone": "15550000001", "bio": "Literal <bio>", "is_contact": False}
        assert "avatar_path" not in result and "username" not in result and "status" not in result
    asyncio.run(run())


def test_missing_optional_fields_remain_absent_and_explicit_empty_bio_is_preserved():
    async def run():
        raw = {"id": 1, "updateTime": 1, "names": [{"type": "ONEME", "firstName": "Only"}], "phone": 0}
        value, _ = adapter({"contacts": [raw]})
        assert to_wire(await value.profile(1)) == {"user_id": "1", "display_name": "Only", "first_name": "Only"}
        raw["description"] = ""
        assert to_wire(await value.profile(1))["bio"] == ""
    asyncio.run(run())


@pytest.mark.parametrize("changed", [
    {"id": True}, {"id": 2}, {"updateTime": None}, {"updateTime": True}, {"updateTime": "1"},
    {"names": []}, {"names": [{"type": "CUSTOM", "firstName": "Label"}]},
    {"names": [{"type": "ONEME", "name": "Unproved fallback"}]},
    {"names": [{"type": "ONEME", "firstName": "One"}, {"type": "ONEME", "firstName": "Two"}]},
    {"names": [{"type": "ONEME", "firstName": True}]}, {"names": [{"type": "ONEME", "firstName": "x" * 4097}]},
    {"phone": True}, {"phone": "15550000001"}, {"description": False}, {"description": "x" * 16385},
])
def test_partial_foreign_or_coerced_profiles_are_not_accepted(changed):
    async def run():
        value, calls = adapter({"contacts": [row(**changed)]})
        with pytest.raises(PluginError):
            await value.profile(1)
        assert len(calls) == 1
    asyncio.run(run())


@pytest.mark.parametrize("payload", [{}, {"contacts": None}, {"contacts": [row(), row()]}, {"contacts": {"id": 1}}])
def test_missing_or_non_single_native_card_is_not_a_successful_profile(payload):
    async def run():
        value, _ = adapter(payload)
        with pytest.raises(PluginError):
            await value.profile(1)
    asyncio.run(run())


def test_actual_absence_and_invalid_owner_never_become_fabricated_profiles():
    async def run():
        value, calls = adapter({"contacts": []})
        with pytest.raises(NotFound):
            await value.profile(1)
        value.me = None
        with pytest.raises(AuthRequired):
            await value.profile(1)
        assert len(calls) == 1
    asyncio.run(run())


@pytest.mark.parametrize("change", ["closed", "client", "epoch", "me", "bool-me", "fatal"])
def test_native_current_connection_is_rechecked_after_the_actual_await(change):
    async def run():
        async def replace(value):
            if change == "closed":
                await value.close()
            elif change == "client":
                value.client = SimpleNamespace()
            elif change == "epoch":
                await value.close()
                value._profile_active = True  # Reactivation cannot revive the original closed epoch.
            elif change == "me":
                value.me = 2
            elif change == "bool-me":
                value.me = True
            else:
                value._fatal = PluginError("synthetic fatal")
        value, _ = adapter({"contacts": [row()]}, on_call=replace)
        with pytest.raises(Unavailable):
            await value.profile(1)
    asyncio.run(run())


def runtime(adapter):
    state = Runtime(None, Settings(30, None), adapter=adapter, ready=True, live=True, generation=1)
    owner = SimpleNamespace(data={"max": state}, running=True, state="connected")
    return MaxPlugin(), owner, state


def test_plugin_bounded_real_reads_and_cancellation_preserve_the_original_runtime():
    async def run():
        reached, release = asyncio.Event(), asyncio.Event()
        calls = 0

        async def profile(user):
            nonlocal calls
            calls += 1
            if calls == 4:
                reached.set()
            await release.wait()
            return T.Profile(user_id=str(user), display_name="Original")

        plugin, owner, state = runtime(SimpleNamespace(me=1, profile=profile))
        requests = [asyncio.create_task(plugin.profile(owner, T.AccountParams(account_id="a"))) for _ in range(4)]
        await asyncio.wait_for(reached.wait(), timeout=5)
        with pytest.raises(Unavailable):
            await plugin.profile(owner, T.AccountParams(account_id="a"))
        assert calls == 4
        requests[0].cancel()
        with pytest.raises(asyncio.CancelledError):
            await requests[0]
        assert state.profile_reads == 3
        owner.data["max"] = Runtime(None, Settings(30, None), adapter=state.adapter, ready=True, live=True, generation=1)
        release.set()
        results = await asyncio.gather(*requests[1:], return_exceptions=True)
        assert all(isinstance(result, Unavailable) for result in results)
        assert state.profile_reads == 0
    asyncio.run(run())


@pytest.mark.parametrize("change", ["generation", "owner", "adapter", "me", "stopped"])
def test_plugin_rechecks_the_actual_original_runtime_after_native_completion(change):
    async def run():
        async def profile(user):
            if change == "generation":
                state.generation += 1
            elif change == "owner":
                owner.data["max"] = Runtime(None, Settings(30, None), adapter=state.adapter, ready=True, generation=1)
            elif change == "adapter":
                state.adapter = SimpleNamespace(me=1)
            elif change == "me":
                state.adapter.me = True
            else:
                owner.running = False
            return T.Profile(user_id=str(user), display_name="Original")
        plugin, owner, state = runtime(SimpleNamespace(me=1, profile=profile))
        with pytest.raises(Unavailable):
            await plugin.profile(owner, T.AccountParams(account_id="a"))
        assert state.profile_reads == 0
    asyncio.run(run())


@pytest.mark.parametrize("method,params", [("profile.get", {}), ("contacts.info", {"user_id": "2"})])
def test_schema_checked_wire_profiles_are_fresh_typed_and_account_scoped(core_factory, tmp_path, method, params):
    core = core_factory()
    core.start();core.event("status", state="auth_required");sign_in(core)
    before = len(core.all_events)
    result = core.call(method, {"account_id": "max", **params})
    assert result == {"profile": {"user_id": params.get("user_id", "1"), "display_name": "Original <name> 😀",
                                   "first_name": "Original", "last_name": "<name> 😀", "bio": "Literal profile <bio>", "phone": "15550000001"}}
    assert len(core.all_events) == before
    assert core.capabilities.get("profile.edit") is True
    assert core.capabilities.get("profile.photos") is True
    core.stop("max");core.shutdown()


@pytest.mark.parametrize("scenario", ["profile-foreign", "profile-generation", "profile-network"])
def test_wire_stale_or_failed_profile_does_not_leak_payload_or_return_a_card(core_factory, scenario):
    core = core_factory(scenario)
    core.start();core.event("status", state="auth_required");sign_in(core)
    error = core.error("profile.get", {"account_id": "max"})
    assert error["data"]["code"] in {"INTERNAL", "UNAVAILABLE", "NETWORK"}
    assert "synthetic-private-profile-marker" not in str(error)
    assert error["data"].get("outcome") != "unknown"
    core.shutdown()


def test_sdk_cancellation_releases_real_profile_admission_without_a_profile_or_repeat(core_factory, tmp_path):
    core = core_factory("profile-pending")
    core.start();core.event("status", state="auth_required");sign_in(core)
    path = tmp_path / "accounts/max/state/identity.json"

    def reads(count):
        until = time.monotonic() + 5
        while json.loads(path.read_text()).get("profile_reads", 0) < count:
            assert time.monotonic() < until, "Synthetic profile adapter did not receive admitted reads"
            time.sleep(0.005)

    requests = [core.send_request("profile.get", {"account_id": "max"}) for _ in range(4)]
    reads(4)
    assert core.error("profile.get", {"account_id": "max"})["data"]["code"] == "UNAVAILABLE"
    for request in requests:
        core.cancel(request)
        error = core.response(request)["error"]
        assert error["data"]["code"] == "CANCELLED"
        assert error["data"].get("outcome") != "unknown"
    fresh = core.send_request("contacts.info", {"account_id": "max", "user_id": "2"})
    reads(5);core.cancel(fresh)
    assert core.response(fresh)["error"]["data"]["code"] == "CANCELLED"
    assert json.loads(path.read_text())["profile_reads"] == 5
    core.shutdown()


@pytest.mark.parametrize("user", ["0", "-1", "+1", "01", str(2**63)])
def test_invalid_user_selector_refuses_before_native_read(core_factory, tmp_path, user):
    core = core_factory()
    core.start();core.event("status", state="auth_required");sign_in(core)
    assert core.error("contacts.info", {"account_id": "max", "user_id": user})["data"]["code"] == "INVALID_PARAMS"
    assert json.loads((tmp_path / "accounts/max/state/identity.json").read_text()).get("profile_reads", 0) == 0
    core.shutdown()


@pytest.mark.parametrize("capability,method,params", [
    ("profile", "profile.get", {}), ("contacts.info", "contacts.info", {"user_id": "2"}),
])
def test_frozen_capability_gate_rejects_before_account_or_native_lookup(core_factory, capability, method, params):
    core = core_factory("without-" + capability)
    core.initialize()
    assert core.error(method, {"account_id": "missing", **params})["data"] == {"code": "NOT_SUPPORTED", "capability": capability}
    core.shutdown()
