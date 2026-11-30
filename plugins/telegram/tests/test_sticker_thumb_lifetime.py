"""Actual owned thumbnail jobs, native queue/network and real FS settlement."""
import asyncio
import os
import stat
import threading
from dataclasses import replace
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from telethon import types as tl
from telethon.extensions import BinaryReader

from sticker_stub import JPEG, sticker
from telegram_plugin import cache as cache_files, sticker_thumbs as thumbs, stickers
from telegram_plugin.plugin import TelegramPlugin


def fixture(tmp_path, *, plugin=None, name="a", cached=False):
    if plugin is None:
        plugin = TelegramPlugin()
        plugin.capabilities = {**plugin.capabilities}
    root = tmp_path / name
    root.mkdir(exist_ok=True)
    state = {"me": 100, "self_calls": 0, "locations": []}
    client = AsyncMock()
    async def me(**kwargs):
        assert kwargs == {"input_peer": True}
        state["self_calls"] += 1
        return BinaryReader(bytes(tl.InputPeerUser(state["me"], 0))).tgread_object()
    async def download(location, *, file, file_size, dc_id, progress_callback):
        actual = BinaryReader(bytes(location)).tgread_object()
        assert type(actual) is tl.InputDocumentFileLocation
        assert (actual.id, actual.access_hash, actual.thumb_size, file_size, dc_id) == (80, 81, "s", len(JPEG), 2)
        state["locations"].append(actual)
        file.write(JPEG)
        await progress_callback(len(JPEG), len(JPEG))
        return None  # Actual pinned custom-stream convention.
    client.get_me.side_effect = me
    client.download_file.side_effect = download
    client.session = SimpleNamespace(close=lambda: None)
    account = SimpleNamespace(id=name, running=True, state="connected", data={"client": client},
        cache_dir=root / "cache", progress=AsyncMock())
    plugin.accounts[name] = account
    catalog = stickers.catalog(account)
    catalog.me = 100  # Actual connected-owner fixture observation before receipt issuance.
    batch = stickers.Batch(catalog)
    source = sticker(cached=cached)
    token = stickers.sticker_info(source, batch).id
    batch.commit({})
    return plugin, account, client, state, token


async def read(plugin, account, token):
    return await plugin.sticker_thumb(account, dto.StickerParams(account_id=account.id, sticker_id=token))


async def turn():
    event = asyncio.Event()
    asyncio.get_running_loop().call_soon(event.set)
    await event.wait()


def test_owned_receipt_does_not_wait_catalog_network_lock_and_self_is_checked_pre_post(tmp_path):
    async def run():
        plugin, account, client, state, token = fixture(tmp_path)
        catalog = stickers.catalog(account)
        original = catalog.resolve(token, "d")
        async with catalog.lock:
            result = await read(plugin, account, token)
        assert result.path and state["self_calls"] == 2 and len(state["locations"]) == 1
        assert state["locations"][0].file_reference == original.file_reference
        assert catalog.waiters == 0 and not account.data["download_queue"].active
        assert plugin._sticker_thumb_pool["accounts"] == set()
        client.assert_not_awaited()  # No reference refresh or arbitrary peer/document lookup.
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("change", ["owner", "client", "caps", "cap-off", "work", "catalog", "ready", "running", "self"])
def test_held_actual_download_cannot_adopt_after_original_control_or_self_changes(tmp_path, change):
    async def run():
        plugin, account, client, state, token = fixture(tmp_path)
        original = client.download_file.side_effect
        async def changed(*args, **kwargs):
            await original(*args, **kwargs)
            if change == "owner": plugin.accounts[account.id] = SimpleNamespace(id=account.id)
            elif change == "client": account.data["client"] = AsyncMock()
            elif change == "caps": plugin.capabilities = {**plugin.capabilities}
            elif change == "cap-off": plugin.capabilities["stickers"] = False
            elif change == "work": thumbs.invalidate(account)
            elif change == "catalog": stickers.revoke(account); stickers.catalog(account).me = 100
            elif change == "ready": account.data["sticker_thumb_ready"] = False
            elif change == "running": account.running = False
            else: state["me"] = 101
        client.download_file.side_effect = changed
        with pytest.raises(rpc.PluginError) as caught: await read(plugin, account, token)
        assert not caught.value.data.get("outcome")
        assert plugin._sticker_thumb_pool["accounts"] == set()
        if account.cache_dir.exists(): assert not list(account.cache_dir.rglob("*.part"))
        if change != "self": assert not account.cache_dir.exists()
        # A changed final native self may be noticed after actual publication;
        # no Path is adopted and no physical rollback/deletion is invented.
    asyncio.run(asyncio.wait_for(run(), 5))


def test_unknown_original_self_foreign_receipt_and_changed_first_self_refuse_without_download(tmp_path):
    async def run():
        plugin, account, client, state, token = fixture(tmp_path)
        catalog = stickers.catalog(account)
        catalog.me = None
        with pytest.raises(rpc.Unavailable): await read(plugin, account, token)
        assert state["self_calls"] == 0
        catalog.me = 100
        state["me"] = 101
        with pytest.raises(rpc.Unavailable): await read(plugin, account, token)
        client.download_file.assert_not_awaited()
        assert not account.cache_dir.exists()
        state["me"] = 100
        _, other, other_client, _, _ = fixture(tmp_path, plugin=plugin, name="b")
        with pytest.raises(rpc.NotFound): await read(plugin, other, token)
        other_client.get_me.assert_not_awaited()
        client.assert_not_awaited()
    asyncio.run(asyncio.wait_for(run(), 5))


def test_four_global_actual_jobs_and_one_account_lane_survive_lost_callers_native_cancel_and_stop(tmp_path):
    async def run():
        plugin = TelegramPlugin()
        plugin.capabilities = {**plugin.capabilities}
        fixtures = [fixture(tmp_path, plugin=plugin, name=name) for name in "abcde"]
        entered, cancelled, release, disconnected = asyncio.Queue(), asyncio.Queue(), asyncio.Event(), asyncio.Event()
        async def held(location, *, file, **kwargs):
            file.write(JPEG)
            await entered.put(None)
            try: await release.wait()
            except asyncio.CancelledError:
                await cancelled.put(None)
                await release.wait()  # The actual native peer ignores cancel until explicit release.
        for _, _, client, _, _ in fixtures[:4]: client.download_file.side_effect = held
        callers = [asyncio.create_task(read(plugin, account, token)) for _, account, _, _, token in fixtures[:4]]
        stopping, waiting = None, None
        try:
            for _ in range(4): await entered.get()
            pool = plugin._sticker_thumb_pool
            assert len(pool["accounts"]) == len(pool["tasks"]) == 4
            _, first, first_client, _, first_token = fixtures[0]
            with pytest.raises(rpc.Unavailable): await read(plugin, first, first_token)
            _, fifth, fifth_client, fifth_state, fifth_token = fixtures[4]
            with pytest.raises(rpc.Unavailable): await read(plugin, fifth, fifth_token)
            assert fifth_state["self_calls"] == 0
            fifth_client.download_file.assert_not_awaited()
            for caller in callers:
                caller.cancel()
                with pytest.raises(rpc.Cancelled): await caller
            assert len(pool["accounts"]) == 4
            begun = asyncio.Event()
            async def draining():
                begun.set()
                await thumbs.drain(first)
            waiting = asyncio.create_task(draining())
            await begun.wait()
            waiting.cancel()
            with pytest.raises(asyncio.CancelledError): await waiting
            assert len(pool["accounts"]) == 4
            for actual in tuple(pool["tasks"]): actual.cancel()
            for _ in range(4): await cancelled.get()
            first_client.disconnect.side_effect = lambda: disconnected.set()
            stopping = asyncio.create_task(plugin.on_account_stop(first))
            await disconnected.wait()
            assert not stopping.done() and len(pool["accounts"]) == 4
            release.set()
            await stopping
            for _, account, _, _, _ in fixtures[:4]: await thumbs.drain(account)
            assert pool["accounts"] == set()
            assert all(not account.cache_dir.exists() for _, account, _, _, _ in fixtures)
            _, account, client, _, token = fixtures[4]
            assert (await read(plugin, account, token)).path
        finally:
            release.set()
            await asyncio.gather(*callers, return_exceptions=True)
            for _, account, _, _, _ in fixtures: await thumbs.drain(account)
            for task in (stopping, waiting):
                if task is not None: await asyncio.gather(task, return_exceptions=True)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_cancelled_real_queue_waiter_retains_lane_until_actual_queue_release(tmp_path):
    async def run():
        plugin, account, client, _, token = fixture(tmp_path)
        queue = account.data.setdefault("download_queue", thumbs.DownloadQueue())
        entered, wake = asyncio.Event(), queue.wake
        def observed():
            wake()
            if queue.waiting: entered.set()
        queue.wake = observed
        caller = None
        try:
            async with queue.slot():
                caller = asyncio.create_task(read(plugin, account, token))
                await entered.wait()
                caller.cancel()
                with pytest.raises(rpc.Cancelled): await caller
                assert plugin._sticker_thumb_pool["accounts"] == {account.id}
                with pytest.raises(rpc.Unavailable): await read(plugin, account, token)
                assert len(queue.waiting) == 1
            await thumbs.drain(account)
            client.download_file.assert_not_awaited()
            assert not queue.active and plugin._sticker_thumb_pool["accounts"] == set()
            assert not account.cache_dir.exists()
        finally:
            if caller is not None: await asyncio.gather(caller, return_exceptions=True)
            await thumbs.drain(account)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_real_held_file_fsync_keeps_actual_job_and_guard_through_lost_shutdown_waiter(tmp_path, monkeypatch):
    async def run():
        plugin, account, client, _, token = fixture(tmp_path, cached=True)
        entered, disconnected, release = asyncio.Event(), asyncio.Event(), threading.Event()
        loop, fsync = asyncio.get_running_loop(), os.fsync
        def held(fd):
            fsync(fd)
            if stat.S_ISREG(os.fstat(fd).st_mode):
                loop.call_soon_threadsafe(entered.set)
                release.wait()  # Real publication worker is held before replace.
        monkeypatch.setattr(cache_files.os, "fsync", held)
        client.disconnect.side_effect = lambda: disconnected.set()
        caller = asyncio.create_task(read(plugin, account, token))
        stopping = None
        try:
            await entered.wait()
            caller.cancel()
            with pytest.raises(rpc.Cancelled): await caller
            pool = plugin._sticker_thumb_pool
            assert pool["accounts"] == {account.id} and account.data["download_queue"].active
            actual, = tuple(pool["tasks"])
            actual.cancel()
            await turn()
            actual.cancel()
            await turn()
            assert not actual.done() and pool["accounts"] == {account.id}, "repeated cancellation cannot detach the real FS future"
            stopping = asyncio.create_task(plugin.on_account_stop(account))
            await disconnected.wait()
            assert not stopping.done()
            stopping.cancel()
            with pytest.raises(asyncio.CancelledError): await stopping
            assert pool["accounts"] == {account.id}
            assert list(account.cache_dir.rglob("*.part")), "actual private stream remains owned until worker settlement"
            release.set()
            await thumbs.drain(account)
            assert pool["accounts"] == set() and not account.data["download_queue"].active
            assert not list((account.cache_dir / "telegram-media").iterdir())
        finally:
            release.set()
            await asyncio.gather(caller, return_exceptions=True)
            await thumbs.drain(account)
            if stopping is not None: await asyncio.gather(stopping, return_exceptions=True)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_real_timeout_keeps_cancellation_resistant_download_until_actual_settlement(tmp_path, monkeypatch):
    async def run():
        plugin, account, client, _, token = fixture(tmp_path)
        monkeypatch.setitem(METHODS, "stickers.thumb", replace(METHODS["stickers.thumb"], timeout_seconds=0.02))
        entered, cancelled, release = asyncio.Event(), asyncio.Event(), asyncio.Event()
        async def held(location, *, file, **kwargs):
            file.write(JPEG)
            entered.set()
            try: await release.wait()
            except asyncio.CancelledError:
                cancelled.set()
                await release.wait()
        client.download_file.side_effect = held
        caller = asyncio.create_task(read(plugin, account, token))
        try:
            await entered.wait()
            await cancelled.wait()
            assert not caller.done() and plugin._sticker_thumb_pool["accounts"] == {account.id}
            release.set()
            with pytest.raises(rpc.RpcTimeout) as caught: await caller
            assert not caught.value.data.get("outcome") and not account.cache_dir.exists()
            assert plugin._sticker_thumb_pool["accounts"] == set()
        finally:
            release.set()
            await asyncio.gather(caller, return_exceptions=True)
            await thumbs.drain(account)
    asyncio.run(asyncio.wait_for(run(), 5))
