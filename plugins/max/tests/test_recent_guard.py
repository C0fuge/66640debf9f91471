"""Newest-page reads retain their actual original native/runtime identity."""
import asyncio
import json
from datetime import UTC, datetime
from types import SimpleNamespace

import pytest
from contact_hub_sdk import PluginError, Unavailable, types as T
from pymax.protocol import Opcode
from pymax.types.domain.message import Message

from max_plugin.adapter import PyMaxAdapter
from max_plugin.plugin import MaxPlugin, Runtime
from max_plugin.settings import Settings
from test_wire import sign_in


def native_message():
    return Message(id=20, chat_id=10, sender=1, time=1767225600123, type="USER", text="original run")


@pytest.mark.parametrize("change", [None, "client", "close", "restart-same-client", "me", "bool-me", "fatal"])
def test_native_delayed_recent_preserves_captured_client_epoch_and_mapping_identity(change):
    async def run():
        reached, release = asyncio.Event(), asyncio.Event()
        calls = []

        async def invoke(opcode, params):
            calls.append((opcode, params))
            reached.set()
            await release.wait()
            return SimpleNamespace(payload={"messages": [native_message().model_dump(by_alias=True)]})

        async def close():
            pass

        adapter = PyMaxAdapter(None, None, Settings(30, None), None)
        adapter.me = 1
        adapter._profile_active = True
        adapter.client = SimpleNamespace(_app=SimpleNamespace(invoke=invoke), close=close)
        request = asyncio.create_task(adapter.recent(10, 3))
        await asyncio.wait_for(reached.wait(), timeout=5)
        if change == "client":
            adapter.client = SimpleNamespace()
        elif change in ("close", "restart-same-client"):
            await adapter.close()
            if change == "restart-same-client":
                adapter._profile_active = True
        elif change == "me":
            adapter.me = 2
        elif change == "bool-me":
            adapter.me = True
        elif change == "fatal":
            adapter._fatal = PluginError("synthetic private history failure")
        release.set()
        if change is not None:
            with pytest.raises(Unavailable):
                await request
        else:
            rows = await request
            assert len(rows) == 1 and rows[0].id == "20" and rows[0].direction == "out"
        assert len(calls) == 1
        opcode, payload = calls[0]
        assert opcode == Opcode.CHAT_HISTORY
        assert payload["chatId"] == 10 and payload["backward"] == 3 and payload["forward"] == 0
    asyncio.run(run())


@pytest.mark.parametrize("change", [None, "runtime", "generation", "adapter", "stopped", "reconnected", "revoked", "me", "bool-me", "fatal"])
def test_plugin_delayed_recent_rejects_original_run_replacement_before_return(change):
    async def run():
        reached, release = asyncio.Event(), asyncio.Event()
        calls = []

        async def recent(chat_id, limit):
            calls.append((chat_id, limit))
            reached.set()
            await release.wait()
            return [T.Message(id="20", chat_id="10", direction="out", sent_at=datetime(2026, 1, 1, tzinfo=UTC))]

        adapter = SimpleNamespace(me=1, recent=recent)
        state = Runtime(None, Settings(30, None), adapter=adapter, ready=True, generation=1)
        owner = SimpleNamespace(id="owner", data={"max": state}, running=True, state="connected")
        plugin = MaxPlugin()
        params = T.MessagesFetchRecentParams(account_id="owner", chat_id="10", limit=3)
        request = asyncio.create_task(plugin.recent(owner, params))
        await asyncio.wait_for(reached.wait(), timeout=5)
        if change == "runtime":
            # Equal local generation and the same adapter do not adopt a replacement Runtime.
            owner.data["max"] = Runtime(None, Settings(30, None), adapter=adapter, ready=True, generation=1)
        elif change == "generation":
            state.generation += 1
        elif change == "adapter":
            state.adapter = SimpleNamespace(me=1)
        elif change == "stopped":
            owner.running = False
            state.ready = False
        elif change == "reconnected":
            # Final visible values can match; the original runtime generation cannot.
            state.ready = False
            state.generation += 1
            state.ready = True
        elif change == "revoked":
            state.revoked = True
        elif change == "me":
            adapter.me = 2
        elif change == "bool-me":
            adapter.me = True
        elif change == "fatal":
            state.fatal = PluginError("synthetic private runtime failure")
        release.set()
        if change is not None:
            with pytest.raises(Unavailable):
                await request
        else:
            result = await request
            assert [message.id for message in result["messages"]] == ["20"]
            assert result["next_cursor"].startswith("max-recent-v1:")
        assert calls == [(10, 3)]
    asyncio.run(run())


def test_cancelled_delayed_recent_never_returns_a_page_or_repeats_native_read():
    async def run():
        reached, cancelled = asyncio.Event(), asyncio.Event()
        calls = 0

        async def recent(chat_id, limit):
            nonlocal calls
            calls += 1
            reached.set()
            try:
                await asyncio.Event().wait()
            finally:
                cancelled.set()

        state = Runtime(None, Settings(30, None), adapter=SimpleNamespace(me=1, recent=recent), ready=True, generation=1)
        owner = SimpleNamespace(id="owner", data={"max": state}, running=True, state="connected")
        request = asyncio.create_task(MaxPlugin().recent(owner, T.MessagesFetchRecentParams(account_id="owner", chat_id="10", limit=3)))
        await asyncio.wait_for(reached.wait(), timeout=5)
        request.cancel()
        with pytest.raises(asyncio.CancelledError):
            await request
        await asyncio.wait_for(cancelled.wait(), timeout=1)
        assert cancelled.is_set() and calls == 1
    asyncio.run(run())


def test_schema_wire_obsolete_recent_reply_is_unavailable_without_completion_or_unknown_outcome(core_factory):
    core = core_factory("recent-generation")
    core.start(); core.event("status", state="auth_required"); sign_in(core)
    error = core.error("messages.fetch_recent", {"account_id": "max", "chat_id": "10", "limit": 3})
    assert error["data"]["code"] == "UNAVAILABLE"
    assert error["data"].get("outcome") != "unknown"
    assert "synthetic-private" not in str(error)
    core.shutdown()


@pytest.mark.parametrize("exit_kind", ["cancel", "timeout", "stop"])
def test_actual_native_tasks_remain_bounded_until_cancellation_ignoring_reads_settle(exit_kind):
    async def run():
        reached, release, cancelled = asyncio.Event(), asyncio.Event(), asyncio.Event()
        active = calls = closes = 0

        async def invoke(opcode, params):
            nonlocal active, calls
            calls += 1
            active += 1
            if active == 4:
                reached.set()
            try:
                while not release.is_set():
                    try:
                        await release.wait()
                    except asyncio.CancelledError:
                        cancelled.set()
                return SimpleNamespace(payload={"messages": [native_message().model_dump(by_alias=True)]})
            finally:
                active -= 1

        async def close():
            nonlocal closes
            closes += 1

        adapter = PyMaxAdapter(None, None, Settings(30, None), None)
        adapter.client = SimpleNamespace(_app=SimpleNamespace(invoke=invoke), close=close)
        adapter.me, adapter._profile_active = 1, True
        # A shortened synthetic deadline exercises the same configured timeout.
        settings = Settings(0.05 if exit_kind == "timeout" else 30, None)
        released = []
        state = Runtime(SimpleNamespace(release=lambda: released.append(True)), settings,
                        adapter=adapter, ready=True, generation=1)
        owner = SimpleNamespace(id="owner", data={"max": state}, running=True, state="connected")
        plugin = MaxPlugin()
        params = T.MessagesFetchRecentParams(account_id="owner", chat_id="10", limit=3)
        requests = [asyncio.create_task(plugin.recent(owner, params)) for _ in range(4)]
        try:
            await asyncio.wait_for(reached.wait(), timeout=5)
            native_tasks = tuple(state.recent_tasks)
            assert active == len(native_tasks) == calls == 4
            with pytest.raises(Unavailable):
                await plugin.recent(owner, params)
            if exit_kind == "cancel":
                for request in requests:
                    request.cancel()
            elif exit_kind == "stop":
                await asyncio.wait_for(plugin.on_account_stop(owner), timeout=1)
                assert closes == 1 and released == [True]
            if exit_kind != "stop":
                results = await asyncio.wait_for(asyncio.gather(*requests, return_exceptions=True), timeout=1)
                expected = asyncio.CancelledError if exit_kind == "cancel" else PluginError
                assert all(isinstance(result, expected) for result in results)
            await asyncio.wait_for(cancelled.wait(), timeout=1)
            assert active == len(state.recent_tasks) == calls == 4
            assert all(not task.done() for task in native_tasks)
            with pytest.raises(Unavailable):
                await plugin.recent(owner, params)
            release.set()
            await asyncio.gather(*native_tasks, return_exceptions=True)
            results = await asyncio.gather(*requests, return_exceptions=True)
            assert all(isinstance(result, BaseException) for result in results)
            assert not state.recent_tasks and active == 0 and calls == 4
            if exit_kind != "stop":
                # Admission recovers only after the actual native tasks settle.
                result = await plugin.recent(owner, params)
                assert result["next_cursor"] and calls == 5
        finally:
            release.set()
            for request in requests:
                request.cancel()
            await asyncio.gather(*requests, *tuple(state.recent_tasks), return_exceptions=True)
    asyncio.run(run())


@pytest.mark.parametrize("exit_kind", ["cancel", "stop", "eof"])
def test_wire_pending_recent_cancellation_stop_and_caller_loss_cancel_actual_read(core_factory, tmp_path, exit_kind):
    core = core_factory("recent-pending")
    core.start(); core.event("status", state="auth_required"); sign_in(core)
    request = core.send_request("messages.fetch_recent", {"account_id": "max", "chat_id": "10", "limit": 3})
    core.event("conversations.upsert", lambda p: p["conversations"][0].get("title") == "Recent pending")
    if exit_kind == "cancel":
        core.cancel(request)
        assert core.response(request)["error"]["data"]["code"] == "CANCELLED"
        core.shutdown()
    elif exit_kind == "stop":
        core.stop()
        assert core.response(request)["error"]["data"]["code"] in {"CANCELLED", "UNAVAILABLE"}
        core.shutdown()
    else:
        core.close_stdin()
        assert core.wait_exit(5) == 0
    identity = json.loads((tmp_path / "accounts/max/state/identity.json").read_text())
    assert identity["recent_calls"] == identity["recent_cancelled"] == 1
    assert identity["close_count"] == 1
    assert "synthetic-private" not in core.stderr_text


@pytest.mark.parametrize("foreign", [False, True])
def test_max_date_sample_uses_original_bounded_opcode_and_strict_boundary(foreign):
    async def run():
        instant = datetime(2026, 1, 1, 0, 0, 0, 123000, tzinfo=UTC)
        cutoff = 1767225600123
        row = native_message().model_dump(by_alias=True)
        allowed = {**row, "id": 19, "time": cutoff - 1}
        calls = []

        async def invoke(opcode, params):
            calls.append((opcode, params))
            return SimpleNamespace(payload={"messages": [
                {**allowed, "chatId": 99} if foreign else allowed,
                allowed,
                row,
                {**row, "id": 21, "time": cutoff + 1},
                {**allowed, "id": 18, "status": "REMOVED"},
                {**allowed, "id": 17},
            ]})

        adapter = PyMaxAdapter(None, None, Settings(30, None), None)
        adapter.client = SimpleNamespace(_app=SimpleNamespace(invoke=invoke))
        adapter.me, adapter._profile_active = 1, True
        state = Runtime(None, Settings(30, None), adapter=adapter, ready=True)
        owner = SimpleNamespace(id="owner", data={"max": state}, running=True, state="connected")
        plugin = MaxPlugin()
        plugin.manifest = SimpleNamespace(api_version=plugin.api_version, id="max")
        plugin.core_api_version = (1, 17)
        assert "history.sample_before" not in plugin.get_capabilities()
        plugin.core_api_version = (1, 18)
        assert plugin.get_capabilities()["history.sample_before"] is True
        params = T.HistorySampleBeforeParams(account_id=owner.id, chat_id="10", before_at=instant, limit=6)
        if foreign:
            with pytest.raises(PluginError, match="scope"):
                await plugin.sample_history_before(owner, params)
        else:
            page = await plugin.sample_history_before(owner, params)
            assert set(page) == {"messages"}
            assert [message.id for message in page["messages"]] == ["19", "17"]
            assert all(message.chat_id == "10" and message.sent_at < instant for message in page["messages"])
        assert calls == [(Opcode.CHAT_HISTORY, {
            "chatId": 10, "from": cutoff, "backward": 6, "forward": 0,
            "backwardTime": 0, "forwardTime": 0, "getChat": False,
            "itemType": "REGULAR", "getMessages": True, "interactive": False,
        })]

    asyncio.run(run())
