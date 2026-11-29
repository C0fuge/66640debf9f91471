"""Newest-page reads retain their actual original native/runtime identity."""
import asyncio
from datetime import UTC, datetime
from types import SimpleNamespace

import pytest
from contact_hub_sdk import PluginError, Unavailable, types as T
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

        async def fetch_history(chat_id, **params):
            calls.append((chat_id, params))
            reached.set()
            await release.wait()
            return [native_message()]

        async def close():
            pass

        adapter = PyMaxAdapter(None, None, Settings(30, None), None)
        adapter.me = 1
        adapter.client = SimpleNamespace(fetch_history=fetch_history, close=close)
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
        assert calls == [(10, {"backward": 3})]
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
