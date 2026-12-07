"""Complete folder definitions and actual lifetime, never dynamic chat matching."""
import asyncio
import os
import sys
from dataclasses import replace
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.testing import FakeCore, schema_check
from contact_hub_sdk.wire import to_wire
from telethon import types as tl

from folders_native import Native
from telegram_plugin import folders
from telegram_plugin.plugin import TelegramPlugin


def fixture():
    native = Native()
    client = AsyncMock(side_effect=native.__call__)
    client.get_me.side_effect = native.get_me
    client.session = SimpleNamespace(close=lambda: None)
    account = SimpleNamespace(id="a", running=True, state="connected", data={"client": client})
    plugin = TelegramPlugin()
    plugin.core_api_version = (1, 3, 0)
    plugin.capabilities.update({"folders": True, "folders.matching": True})
    plugin.accounts["a"] = account
    return plugin, account, client, native


async def read(plugin, account):
    return await plugin.folder_list(account, dto.AccountParams(account_id=account.id))


def test_full_native_definition_order_default_chatlist_null_and_explicit_evidence_are_exact():
    async def run():
        plugin, account, client, native = fixture()
        result = to_wire(await read(plugin, account))
        assert [row["id"] for row in result["folders"]] == ["7", "0", "9"]
        assert [row["position"] for row in result["folders"]] == [0, 1, 2]
        normal, default, shared = result["folders"]
        assert normal["kind"] == "custom" and normal["matching"] == "telegram" and normal["is_shared"] is False
        assert normal["title"] == "Literal <folder> 😀" and normal["emoticon"] == "🙂"
        assert normal["chat_ids"] == ["-7", "-1000000000008", "100"]
        assert normal["rules"] == {"include_kinds": ["contacts", "non_contacts", "groups", "channels", "bots"],
            "exclude_muted": True, "exclude_read": True, "exclude_archived": True,
            "exclude_chat_ids": ["-7"], "pinned_chat_ids": ["100", "-1000000000008"]}
        assert default == {"id": "0", "title": "", "kind": "default", "matching": "telegram", "position": 1, "chat_ids": [], "is_shared": False}
        assert shared["kind"] == "chatlist" and shared["is_shared"] is None
        assert shared["chat_ids"] == ["17", "18"] and shared["rules"]["include_kinds"] == []
        assert "access_hash" not in str(result) and "has_my_invites" not in str(result) and "entities" not in str(result)
        assert len(native.calls) == 1 and native.calls[0].CONSTRUCTOR_ID == 0xefd48c89
        assert native.self_calls == 2 and account.data["folder_read_pool"]["active"] == 0
        client.get_input_entity.assert_not_awaited()
    asyncio.run(asyncio.wait_for(run(), 5))


def test_missing_default_and_empty_custom_stay_observed_without_fabricated_inbox_or_roster():
    async def run():
        plugin, account, _, native = fixture()
        native.filters = []
        assert to_wire(await read(plugin, account)) == {"folders": []}
        native.filters = [tl.DialogFilter(5, tl.TextWithEntities("", []), [], [], [])]
        row, = to_wire(await read(plugin, account))["folders"]
        assert row["id"] == "5" and row["kind"] == "custom" and row["chat_ids"] == []
        assert row["rules"]["include_kinds"] == [] and row["position"] == 0
        assert row["is_shared"] is False and len(native.calls) == 2
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["type", "duplicate", "default", "zero", "bool-id", "unknown-peer", "duplicate-peer", "flag", "tag", "title", "spoiler", "bold", "surrogate", "split", "custom-id", "emoticon", "vector"])
def test_whole_response_and_malformed_suffix_refusal_never_exposes_hidden_title_or_partial_success(defect):
    async def run():
        plugin, account, _, native = fixture()
        async def alter(value):
            row = value.filters[-1]
            if defect == "type": value.filters.append(tl.User(100))
            elif defect == "duplicate": row.id = 7
            elif defect == "default": value.filters.append(tl.DialogFilterDefault())
            elif defect == "zero": row.id = 0
            elif defect == "bool-id": row.id = True
            elif defect == "unknown-peer": row.include_peers.append(tl.InputPeerEmpty())
            elif defect == "duplicate-peer": row.pinned_peers *= 2
            elif defect == "flag": row.has_my_invites = 1
            elif defect == "tag": value.tags_enabled = "true"
            elif defect == "title": row.title.text = "x" * 4097
            elif defect == "spoiler": row.title = tl.TextWithEntities("private folder title", [tl.MessageEntitySpoiler(0, 20)])
            elif defect == "bold": row.title.entities = [tl.MessageEntityBold(0, 3)]
            elif defect == "surrogate": row.title.text = "\ud800"
            elif defect == "split": row.title = tl.TextWithEntities("😀", [tl.MessageEntityCustomEmoji(0, 1, 100)])
            elif defect == "custom-id": row.title = tl.TextWithEntities("😀", [tl.MessageEntityCustomEmoji(0, 2, -1)])
            elif defect == "emoticon": row.emoticon = "é" * 129
            elif defect == "vector": row.include_peers = [tl.InputPeerChat(i + 1) for i in range(4097)]
            return value
        native.hook = alter
        with pytest.raises(rpc.PluginError) as caught: await read(plugin, account)
        assert not caught.value.data.get("outcome") and "private folder title" not in str(caught.value)
        assert len(native.calls) == 1 and account.data["folder_read_pool"]["active"] == 0
    asyncio.run(asyncio.wait_for(run(), 5))


def test_native_custom_emoji_title_keeps_literal_text_and_large_peer_ids_without_lookup():
    async def run():
        plugin, account, client, native = fixture()
        native.filters = [tl.DialogFilter(7, tl.TextWithEntities("😀 <literal>", [tl.MessageEntityCustomEmoji(0, 2, 9007199254740993)]),
            [tl.InputPeerUser(9007199254740993, -(2**63))], [tl.InputPeerSelf()], [])]
        row, = to_wire(await read(plugin, account))["folders"]
        assert row["title"] == "😀 <literal>" and row["chat_ids"] == ["100", "9007199254740993"]
        assert row["rules"]["pinned_chat_ids"] == ["9007199254740993"]
        client.get_input_entity.assert_not_awaited()
        assert len(native.calls) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("bound", ["definitions", "union", "aggregate", "bytes"])
def test_complete_snapshot_limits_refuse_instead_of_truncating(bound):
    async def run():
        plugin, account, _, native = fixture()
        if bound == "definitions": native.filters = [tl.DialogFilter(i + 1, tl.TextWithEntities("F", []), [], [], []) for i in range(129)]
        elif bound == "union": native.filters = [tl.DialogFilter(7, tl.TextWithEntities("F", []),
            [tl.InputPeerChat(i + 1) for i in range(4096)], [tl.InputPeerChat(i + 4097) for i in range(4096)], [])]
        elif bound == "aggregate": native.filters = [tl.DialogFilter(i + 1, tl.TextWithEntities("F", []), [],
            [tl.InputPeerChat(peer + 1) for peer in range(4096)], []) for i in range(5)]
        else: native.filters = [tl.DialogFilter(i + 1, tl.TextWithEntities("x" * 4096, []),
            [tl.InputPeerUser(9007199254740993 + peer, 0) for peer in range(128)], [], []) for i in range(128)]
        with pytest.raises(rpc.PluginError): await read(plugin, account)
        assert len(native.calls) == 1 and account.data["folder_read_pool"]["active"] == 0
    asyncio.run(asyncio.wait_for(run(), 10))


@pytest.mark.parametrize("change", ["owner", "client", "work", "caps", "cap-off", "ready", "running", "self", "version"])
def test_actual_native_return_rechecks_original_control_and_self(change):
    async def run():
        plugin, account, _, native = fixture()
        async def alter(value):
            if change == "owner": plugin.accounts["a"] = SimpleNamespace(id="a")
            elif change == "client": account.data["client"] = AsyncMock()
            elif change == "work": folders.invalidate(account); account.data["folder_read_ready"] = True
            elif change == "caps": plugin.capabilities = {**plugin.capabilities}
            elif change == "cap-off": plugin.capabilities["folders.matching"] = False
            elif change == "ready": account.data["folder_read_ready"] = False
            elif change == "running": account.running = False
            elif change == "self": native.me = 101
            elif change == "version": plugin.core_api_version = (1, 2, 0)
            return value
        native.hook = alter
        with pytest.raises(rpc.PluginError) as caught: await read(plugin, account)
        assert not caught.value.data.get("outcome") and len(native.calls) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("point", [1, 2])
def test_both_real_self_awaits_have_original_control_checks(point):
    async def run():
        plugin, account, _, native = fixture()
        async def alter(value):
            if native.self_calls == point: folders.invalidate(account)
            return value
        native.self_hook = alter
        with pytest.raises(rpc.Unavailable): await read(plugin, account)
        assert len(native.calls) == point - 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("version", [None, (1, 2, 0), (2, 3, 0), (True, 3, 0)])
def test_actual_effective_old_version_gate_refuses_before_native_io_and_leaves_other_instances_unchanged(version):
    async def run():
        plugin, account, client, native = fixture()
        untouched = TelegramPlugin()
        plugin.core_api_version = version
        await plugin.on_initialize(None)
        assert "folders" not in plugin.get_capabilities() and "folders.matching" not in plugin.get_capabilities()
        assert "folders" not in untouched.capabilities
        with pytest.raises(rpc.NotSupported): await read(plugin, account)
        assert native.calls == [] and client.get_me.await_count == 0
    asyncio.run(asyncio.wait_for(run(), 5))


def test_four_actual_jobs_retain_slots_after_caller_and_native_cancel_until_real_stop_drain():
    async def run():
        plugin, account, client, native = fixture()
        entered, cancelled, release, disconnected = asyncio.Queue(), asyncio.Queue(), asyncio.Event(), asyncio.Event()
        async def held(value):
            await entered.put(None)
            try: await release.wait()
            except asyncio.CancelledError:
                await cancelled.put(None)
                await release.wait()  # Actual native peer ignores the cancellation signal.
            return value
        async def disconnect(): disconnected.set()
        client.disconnect.side_effect = disconnect
        native.hook = held
        accounts, natives = [account], [native]
        for key in ("b", "c", "d"):
            _, other, _, peer = fixture()
            other.id = key
            plugin.accounts[key] = other
            peer.hook = held
            accounts.append(other)
            natives.append(peer)
        callers = [asyncio.create_task(read(plugin, item)) for item in accounts]
        stopping, waiting, disconnect_checkpoint = None, None, None
        try:
            for _ in range(4): await entered.get()
            for caller in callers:
                caller.cancel()
                with pytest.raises(rpc.Cancelled): await caller
            pool = account.data["folder_read_pool"]
            actual = plugin._folder_pool
            assert pool["active"] == 1 and len(actual["accounts"]) == 4
            with pytest.raises(rpc.Unavailable): await read(plugin, account)
            _, fifth, _, _ = fixture()
            fifth.id = "e"
            plugin.accounts["e"] = fifth
            with pytest.raises(rpc.Unavailable): await read(plugin, fifth)
            assert sum(len(peer.calls) for peer in natives) == 4
            for task in tuple(actual["tasks"]): task.cancel()
            for _ in range(4): await cancelled.get()
            begun = asyncio.Event()
            async def draining():
                begun.set()
                await folders.drain(account)
            waiting = asyncio.create_task(draining())
            await begun.wait()
            assert not waiting.done()
            waiting.cancel()
            with pytest.raises(asyncio.CancelledError): await waiting
            assert pool["active"] == 1 and len(actual["accounts"]) == 4
            stopping = asyncio.create_task(plugin.on_account_stop(account))
            disconnect_checkpoint = asyncio.create_task(disconnected.wait())
            await asyncio.wait({stopping, disconnect_checkpoint}, return_when=asyncio.FIRST_COMPLETED)
            if stopping.done():
                await stopping
                pytest.fail("Account stop returned before the held folder job drained")
            assert disconnected.is_set() and pool["active"] == 1
            release.set()
            await stopping
            assert pool["active"] == 0 and "folder_read_work" not in account.data
            native.hook = None
            account.data["folder_read_ready"] = True
            assert (await read(plugin, account)).folders
        finally:
            release.set()
            if disconnect_checkpoint is not None:
                disconnect_checkpoint.cancel()
                await asyncio.gather(disconnect_checkpoint, return_exceptions=True)
            await asyncio.gather(*callers, return_exceptions=True)
            await asyncio.gather(*(folders.drain(item) for item in accounts))
            for task in (stopping, waiting):
                if task is not None: await asyncio.gather(task, return_exceptions=True)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_actual_timeout_and_controlled_late_native_reply_are_ordinary_read_failures(monkeypatch):
    async def run():
        plugin, account, _, native = fixture()
        monkeypatch.setitem(METHODS, "folders.list", replace(METHODS["folders.list"], timeout_seconds=0.02))
        async def timeout(value): await asyncio.Future()
        native.hook = timeout
        with pytest.raises(rpc.RpcTimeout) as caught: await read(plugin, account)
        assert not caught.value.data.get("outcome") and account.data["folder_read_pool"]["active"] == 0
        clock = [100.0]
        monkeypatch.setattr(folders, "monotonic", lambda: clock[0])
        async def elapsed(value):
            clock[0] += 1
            return value
        native.hook = elapsed
        with pytest.raises(rpc.RpcTimeout): await read(plugin, account)
        assert len(native.calls) == 2 and account.data["folder_read_pool"]["active"] == 0
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.fixture
def folder_core(tmp_path):
    root = Path(__file__).resolve().parents[1]
    bootstrap = """
import os, sys
def no_network(event, args):
    if event == 'socket.connect': raise AssertionError('No network in folder tests.')
sys.addaudithook(no_network)
os.umask(0o077)
sys.path.insert(0, 'tests')
from folders_native import FolderStub
from telegram_plugin.plugin import TelegramPlugin
TelegramPlugin(factory=FolderStub).run()
"""
    with FakeCore([sys.executable, "-c", bootstrap], plugin_dir=root, tmp=tmp_path,
                  env={**os.environ, "HOME": str(tmp_path / "home")},
                  check=schema_check(root.parents[1] / "schemas")) as core:
        yield core


def start_folder(core, mode=100):
    core.start("a", {"api_id": mode}, {"api_hash": "0" * 32})
    core.event("status", account_id="a", state="connected")


def test_actual_sdk_ndjson_definitions_preserve_chatlist_null_default_order_and_no_unsolicited_events(folder_core):
    core = folder_core
    capabilities = core.initialize(api_version="1.3.0")["capabilities"]
    assert capabilities["folders"] is capabilities["folders.matching"] is True
    assert capabilities["folders.manage"] is capabilities["folders.edit"] is True
    assert "folders.rules" not in capabilities
    start_folder(core)
    before = len(core.all_events)
    result = core.call("folders.list", {"account_id": "a"})
    assert [row["id"] for row in result["folders"]] == ["7", "0", "9"]
    assert [row["position"] for row in result["folders"]] == [0, 1, 2]
    assert result["folders"][-1]["is_shared"] is None
    assert result["folders"][1]["title"] == "" and result["folders"][0]["matching"] == "telegram"
    assert len(core.all_events) == before
    assert core.error("folders.create", {"account_id": "a", "title": "no write", "chat_ids": []})["data"]["code"] == "INVALID_PARAMS"
    assert core.call("ping") == {} and core.shutdown() == 0


def test_actual_sdk_four_frozen_management_shapes_preserve_readonly_exclusions_and_issue_no_events(folder_core):
    core = folder_core
    capabilities = core.initialize(api_version="1.3.0")["capabilities"]
    assert capabilities["folders.manage"] is capabilities["folders.edit"] is True
    start_folder(core, 107)
    before = len(core.all_events)
    core.call("folders.list", {"account_id": "a"})
    assert core.call("folders.rename", {"account_id": "a", "folder_id": "7", "title": "Renamed"}) == {}
    rows = core.call("folders.list", {"account_id": "a"})["folders"]
    assert rows[1]["title"] == "Renamed" and rows[1]["rules"]["exclude_chat_ids"] == ["-9"]
    assert core.call("folders.set_chats", {"account_id": "a", "folder_id": "7", "add": ["-8"], "remove": ["-7"]}) == {}
    rows = core.call("folders.list", {"account_id": "a"})["folders"]
    assert rows[1]["chat_ids"] == ["-8", "100"] and rows[1]["rules"]["pinned_chat_ids"] == ["100"]
    created = core.call("folders.create", {"account_id": "a", "title": "New", "chat_ids": ["17"]})["folder"]
    assert created["id"] == "2" and created["position"] == 2 and created["chat_ids"] == ["17"]
    core.call("folders.list", {"account_id": "a"})
    assert core.call("folders.delete", {"account_id": "a", "folder_id": created["id"]}) == {}
    assert [row["id"] for row in core.call("folders.list", {"account_id": "a"})["folders"]] == ["0", "7"]
    assert len(core.all_events) == before
    assert core.call("ping") == {} and core.shutdown() == 0


@pytest.mark.parametrize("version", ["1.2.0", "1.1.0", "2.3.0", "invalid"])
def test_actual_sdk_older_or_invalid_core_has_neither_folder_gate_and_refuses_before_native(folder_core, version):
    core = folder_core
    if version == "invalid":
        result = core.call("initialize", {"api_version": version, "core_version": "test", "plugin_dir": str(core.plugin_dir),
            "locale": "en-US", "log_level": "debug"}, check=False)
        core.init_result = result
    else: result = core.initialize(api_version=version)
    assert "folders" not in result["capabilities"] and "folders.matching" not in result["capabilities"]
    start_folder(core)
    assert core.error("folders.list", {"account_id": "a"})["data"]["code"] == "NOT_SUPPORTED"
    assert core.call("ping") == {} and core.shutdown() == 0


@pytest.mark.parametrize("mode", [101, 102, 103, 104, 105, 106])
def test_actual_sdk_empty_absent_default_title_privacy_and_malformed_whole_response(folder_core, mode):
    core = folder_core
    core.initialize()
    start_folder(core, mode)
    if mode in (101, 102, 105):
        rows = core.call("folders.list", {"account_id": "a"})["folders"]
        if mode == 101: assert rows == []
        elif mode == 102: assert len(rows) == 1 and rows[0]["kind"] == "custom" and rows[0]["id"] == "7"
        else: assert rows[0]["title"] == "😀 Literal"
    else:
        error = core.error("folders.list", {"account_id": "a"})
        assert error["data"]["code"] in ("INTERNAL", "NOT_SUPPORTED")
        assert "Chatlist" not in str(error) and not error["data"].get("outcome")
    assert core.shutdown() == 0
