"""Existing pack reads retain actual original native jobs through settlement."""
import asyncio
import copy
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
from telethon import TelegramClient, functions, types as tl
from telethon.sessions import MemorySession

from sticker_pack_native import Native, codec
from sticker_stub import pack_info
from telegram_plugin import sticker_packs as owned, stickers
from telegram_plugin.plugin import TelegramPlugin


def fixture(*, plugin=None, name="a"):
    native = Native()
    client = AsyncMock(side_effect=native.__call__)
    client.get_me.side_effect = native.get_me
    client.session = SimpleNamespace(close=lambda: None)
    owner = SimpleNamespace(id=name, running=True, state="connected", data={"client": client})
    plugin = plugin or TelegramPlugin()
    plugin.accounts[name] = owner
    state = stickers.catalog(owner)
    state.me = 100
    batch = stickers.Batch(state)
    token = stickers.pack_info(pack_info(), batch).id
    batch.commit({})
    return plugin, owner, client, native, token


async def read(fix, detail=False, token=None):
    plugin, owner, _, _, issued = fix
    if detail:
        return await plugin.sticker_pack(owner, dto.PackParams(account_id=owner.id, pack_id=issued if token is None else token))
    return await plugin.sticker_packs(owner, dto.AccountParams(account_id=owner.id))


@pytest.mark.parametrize("detail", [False, True])
def test_actual_full_tl_pack_order_documents_fresh_self_and_no_other_native_io(detail):
    async def run():
        fix = fixture()
        value = to_wire(await read(fix, detail))
        plugin, owner, client, native, token = fix
        assert native.self_reads == 2 and len(native.calls) == 1
        assert type(native.calls[0]) is (functions.messages.GetStickerSetRequest if detail else functions.messages.GetAllStickersRequest)
        assert plugin._sticker_pack_pool["accounts"] == set() and stickers.catalog(owner).waiters == 0
        if detail:
            assert value["pack"]["id"] == token and value["pack"]["count"] == 2
            assert [item["format"] for item in value["stickers"]] == ["static", "animated"]
            assert all(item["pack_id"] == token for item in value["stickers"])
        else:
            assert [item["title"] for item in value["packs"]] == ["Synthetic pack 71", "Synthetic pack 70"]
            assert all(item["installed"] is True for item in value["packs"])
        assert "access_hash" not in str(value) and "file_reference" not in str(value)
        client.download_file.assert_not_awaited(); client.upload_file.assert_not_awaited()
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("phase", ["self", "catalog"])
def test_exact_issued_reference_survives_eviction_during_real_self_or_catalog_wait_without_relookup(monkeypatch, phase):
    async def run():
        fix = fixture(); _, owner, _, native, old = fix
        state = stickers.catalog(owner)
        if phase == "catalog": await state.lock.acquire()
        entered, release_self = asyncio.Event(), asyncio.Event()
        async def self_read():
            value = await native.get_me()
            if native.self_reads == 1:
                entered.set()
                if phase == "self": await release_self.wait()
            return value
        fix[2].get_me.side_effect = self_read
        caller = asyncio.create_task(read(fix, True))
        try:
            await entered.wait()
            # A genuine competing Batch commits and evicts the old public token.
            # Restore the ordinary budget before the held detail can continue.
            with monkeypatch.context() as limits:
                limits.setattr(stickers, "MAX_REFS", 1)
                competing = stickers.Batch(state)
                newer = competing.reference("p", tl.InputStickerSetID(90, 91))
                competing.commit({})
                assert list(state.entries) == [newer]
            with pytest.raises(rpc.NotFound): state.resolve(old, "p")
            assert native.calls == [] and fix[0]._sticker_pack_pool["accounts"] == {"a"}
            release_self.set()
            if phase == "catalog": state.lock.release()
            result = await caller
            assert result.pack.id != old and result.pack.installed is True
            assert native.calls[0].stickerset.id == 70 and native.calls[0].stickerset.access_hash == 71
            assert state.resolve(result.pack.id, "p").id == 70
        finally:
            release_self.set()
            if state.lock.locked(): state.lock.release()
            await asyncio.gather(caller, return_exceptions=True); await owned.drain(owner)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("change", ["owner", "client", "catalog", "caps", "cap-loss", "self", "run", "stopped"])
@pytest.mark.parametrize("detail", [False, True])
def test_old_native_reply_cannot_commit_or_adopt_new_owner_client_catalog_caps_self_or_run(change, detail):
    async def run():
        fix = fixture(); plugin, owner, _, native, _ = fix
        original = stickers.catalog(owner); entries = copy.deepcopy(original.entries)
        async def changed(request, value):
            if change == "owner": plugin.accounts[owner.id] = SimpleNamespace(id=owner.id)
            elif change == "client": owner.data["client"] = AsyncMock()
            elif change == "catalog": stickers.revoke(owner); stickers.catalog(owner).me = 100
            elif change == "caps": plugin.capabilities = {**plugin.capabilities}
            elif change == "cap-loss": plugin.capabilities["stickers"] = False
            elif change == "self": native.me = 101
            elif change == "run": owned.invalidate(owner)
            else: owner.running = False
            return value
        native.hook = changed
        with pytest.raises(rpc.PluginError) as caught: await read(fix, detail)
        assert not caught.value.data.get("outcome") and len(native.calls) == 1
        assert original.entries == entries and plugin._sticker_pack_pool["accounts"] == set()
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["not-modified", "duplicate", "malformed-suffix", "foreign", "association", "count", "oversize"])
def test_whole_native_pack_validation_refuses_without_partial_reference_commit(defect):
    async def run():
        fix = fixture(); state = stickers.catalog(fix[1]); original = copy.deepcopy(state.entries)
        detail = defect in {"foreign", "association", "count"}
        result = fix[3].detail_result if detail else fix[3].list_result
        if defect == "not-modified": fix[3].list_result = tl.messages.AllStickersNotModified()
        elif defect == "duplicate": result.sets.append(copy.deepcopy(result.sets[0]))
        elif defect == "malformed-suffix": result.sets[-1].masks = True
        elif defect == "foreign": result.set.id = 99
        elif defect == "association": result.packs[0].documents.append(999)
        elif defect == "count": result.set.count += 1
        else: result.sets = [pack_info(i) for i in range(stickers.MAX_REFS + 1)]
        with pytest.raises(rpc.PluginError) as caught: await read(fix, detail)
        assert not caught.value.data.get("outcome") and state.entries == original
        assert len(fix[3].calls) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


def test_actual_fresh_detail_installation_observation_does_not_borrow_old_list_membership():
    async def run():
        fix = fixture(); listing = await read(fix)
        token = listing.packs[1].id
        fix[3].detail_result.set.installed_date = None
        detail = await read(fix, True, token)
        assert detail.pack.installed is False and listing.packs[1].installed is True
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("unknown", ["self", "foreign-token", "malformed-token"])
def test_missing_original_self_or_exact_receipt_never_uses_native_fallback(unknown):
    async def run():
        fix = fixture()
        if unknown == "self": stickers.catalog(fix[1]).me = None
        token = "70" if unknown == "malformed-token" else fixture()[4] if unknown == "foreign-token" else None
        with pytest.raises(rpc.PluginError): await read(fix, True, token)
        assert fix[3].calls == [] and fix[3].self_reads == 0
    asyncio.run(asyncio.wait_for(run(), 5))


class CachedClient(TelegramClient):
    def __init__(self, native):
        super().__init__(MemorySession(), 1, "0" * 32, request_retries=0, flood_sleep_threshold=0)
        self._mb_entity_cache.set_self_user(100, False, 123)
        self.native, self.queries = native, []

    async def __call__(self, request, **kwargs):
        request = codec(request); self.queries.append(request)
        if type(request) is functions.users.GetUsersRequest:
            assert len(request.id) == 1 and type(request.id[0]) is tl.InputUserSelf
            return [await self.native.get_me()]
        return await self.native(request)


@pytest.mark.parametrize("when", ["before", "after"])
def test_real_cached_telegram_client_still_issues_full_self_request_before_and_after_native(when):
    async def run():
        fix = fixture(); plugin, owner, _, native, token = fix
        client = CachedClient(native); owner.data["client"] = client
        fix = (plugin, owner, client, native, token)
        if when == "before": native.me = 101
        else:
            async def change(request, value): native.me = 101; return value
            native.hook = change
        try:
            assert (await client.get_me(input_peer=True)).user_id == 100 and client.queries == []
            with pytest.raises(rpc.Unavailable): await read(fix)
            assert native.self_reads == (1 if when == "before" else 2)
            assert len(native.calls) == (0 if when == "before" else 1)
            assert client._mb_entity_cache.self_id == 100
        finally: client.session.close()
    asyncio.run(asyncio.wait_for(run(), 5))


def test_four_actual_jobs_account_busy_lost_callers_repeated_cancel_and_lost_stop_waiter():
    async def run():
        plugin = TelegramPlugin(); fixes = [fixture(plugin=plugin, name=name) for name in "abcde"]
        entered, cancelled, release, disconnected = asyncio.Queue(), asyncio.Queue(), asyncio.Event(), asyncio.Event()
        async def held(request, value):
            await entered.put(None)
            while not release.is_set():
                try: await release.wait()
                except asyncio.CancelledError: await cancelled.put(None)
            return value
        for fix in fixes[:4]: fix[3].hook = held
        callers = [asyncio.create_task(read(fix, i % 2 == 0)) for i, fix in enumerate(fixes[:4])]
        stopping = waiter = None
        try:
            for _ in range(4): await entered.get()
            pool = plugin._sticker_pack_pool
            for fix in (fixes[0], fixes[4]):
                with pytest.raises(rpc.Unavailable): await read(fix)
            assert len(pool["accounts"]) == len(pool["tasks"]) == 4 and fixes[4][3].calls == []
            for caller in callers:
                caller.cancel()
                with pytest.raises(rpc.Cancelled): await caller
            for _ in range(2):
                for actual in tuple(pool["tasks"]): actual.cancel()
                for _ in range(4): await cancelled.get()
                assert len(pool["accounts"]) == 4
            begun = asyncio.Event()
            async def draining(): begun.set(); await owned.drain(fixes[0][1])
            waiter = asyncio.create_task(draining()); await begun.wait(); waiter.cancel()
            with pytest.raises(asyncio.CancelledError): await waiter
            fixes[0][2].disconnect.side_effect = lambda: disconnected.set()
            stopping = asyncio.create_task(plugin.on_account_stop(fixes[0][1])); await disconnected.wait()
            assert not stopping.done() and len(pool["accounts"]) == 4
            # The genuine stop waiter can disappear without releasing actual IO.
            stopping.cancel()
            with pytest.raises(asyncio.CancelledError): await stopping
            assert len(pool["accounts"]) == 4
            release.set()
            for fix in fixes: await owned.drain(fix[1])
            assert pool["accounts"] == set()
            assert all(len(fix[3].calls) == 1 for fix in fixes[:4])
            assert len((await read(fixes[4])).packs) == 2
        finally:
            release.set(); await asyncio.gather(*callers, return_exceptions=True)
            for fix in fixes: await owned.drain(fix[1])
            for task in (stopping, waiter):
                if task is not None: await asyncio.gather(task, return_exceptions=True)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_catalog_waiter_is_actual_owned_work_and_revocation_before_slot_prevents_rpc():
    async def run():
        fix = fixture(); state = stickers.catalog(fix[1]); entered = asyncio.Event()
        await state.lock.acquire()
        async def observed(): value = await fix[3].get_me(); entered.set(); return value
        fix[2].get_me.side_effect = observed
        caller = asyncio.create_task(read(fix, True))
        try:
            await entered.wait(); assert fix[0]._sticker_pack_pool["accounts"] == {"a"}
            owned.invalidate(fix[1]); state.lock.release()
            with pytest.raises(rpc.Unavailable): await caller
            assert fix[3].calls == [] and state.waiters == 0
        finally:
            if state.lock.locked(): state.lock.release()
            await asyncio.gather(caller, return_exceptions=True); await owned.drain(fix[1])
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("detail", [False, True])
def test_actual_deadline_does_not_release_cancellation_resistant_native_io(monkeypatch, detail):
    async def run():
        method = "stickers.pack" if detail else "stickers.packs"
        monkeypatch.setitem(METHODS, method, replace(METHODS[method], timeout_seconds=0.02))
        fix = fixture(); entered, cancelled, release = asyncio.Event(), asyncio.Event(), asyncio.Event()
        async def held(request, value):
            entered.set()
            try: await release.wait()
            except asyncio.CancelledError: cancelled.set(); await release.wait()
            return value
        fix[3].hook = held; caller = asyncio.create_task(read(fix, detail))
        try:
            await entered.wait(); await cancelled.wait()
            assert not caller.done() and fix[0]._sticker_pack_pool["accounts"] == {"a"}
            release.set()
            with pytest.raises(rpc.RpcTimeout) as caught: await caller
            assert not caught.value.data.get("outcome") and len(fix[3].calls) == 1
        finally: release.set(); await asyncio.gather(caller, return_exceptions=True); await owned.drain(fix[1])
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.fixture
def pack_core(tmp_path, request):
    root = Path(__file__).resolve().parents[1]
    bootstrap = """
import os,sys
os.umask(0o077)
sys.path.insert(0,'tests')
from sticker_pack_native import PackStub
from telegram_plugin.plugin import TelegramPlugin
plugin=TelegramPlugin(factory=PackStub)
if sys.argv[1]=='without-stickers':plugin.capabilities.pop('stickers')
plugin.run()
"""
    with FakeCore([sys.executable, "-c", bootstrap, getattr(request, "param", "normal")], plugin_dir=root,
        tmp=tmp_path, env={**os.environ, "HOME": str(tmp_path / "home")}, check=schema_check(root.parents[1] / "schemas")) as core:
        yield core


@pytest.mark.parametrize("mode", [120, 121, 122, 123, 124])
def test_actual_sdk_ndjson_full_pack_models_whole_failure_and_read_error_privacy(pack_core, mode):
    core = pack_core; assert core.initialize()["capabilities"]["stickers"] is True
    core.start("a", {"api_id": mode}, {"api_hash": "0" * 32}); core.event("status", account_id="a", state="connected")
    before = len(core.all_events)
    if mode in (121, 123, 124):
        error = core.error("stickers.packs", {"account_id": "a"})
    else:
        listing = core.call("stickers.packs", {"account_id": "a"})
        assert [item["title"] for item in listing["packs"]] == ["Synthetic pack 71", "Synthetic pack 70"]
        token = listing["packs"][1]["id"]
        if mode == 122:
            error = core.error("stickers.pack", {"account_id": "a", "pack_id": token})
        else:
            result = core.call("stickers.pack", {"account_id": "a", "pack_id": token})
            assert result["pack"]["id"] == token and result["pack"]["count"] == len(result["stickers"]) == 2
            assert result["pack"]["installed"] is True
            assert [item["format"] for item in result["stickers"]] == ["static", "animated"]
            assert "access_hash" not in str(result) and "file_reference" not in str(result)
    if mode != 120:
        assert not error["data"].get("outcome") and "private-native-error" not in str(error)
    assert len(core.all_events) == before, "read never emits cache writes or receipts"
    assert core.shutdown() == 0


@pytest.mark.parametrize("pack_core", ["without-stickers"], indirect=True)
def test_actual_sdk_base_capability_blocks_both_existing_handlers(pack_core):
    core = pack_core; assert "stickers" not in core.initialize()["capabilities"]
    core.start("a", {"api_id": 120}, {"api_hash": "0" * 32}); core.event("status", account_id="a", state="connected")
    for method, params in (("stickers.packs", {"account_id": "a"}), ("stickers.pack", {"account_id": "a", "pack_id": "never-issued"})):
        assert core.error(method, params)["data"] == {"code": "NOT_SUPPORTED", "capability": "stickers"}
    assert core.shutdown() == 0
