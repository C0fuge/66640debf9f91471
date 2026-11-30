"""Full original TL/SDK retrieval and retained actual queue/network/FS lifetime."""
import asyncio
import os
import stat
import sys
import threading
from dataclasses import replace
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.testing import FakeCore, schema_check
from telethon import TelegramClient, functions, types as tl
from telethon.sessions import MemorySession

from sticker_clip_native import TGS, WEBM, codec
from sticker_manage_native import Native
from sticker_stub import sticker
from telegram_plugin import cache as cache_files, sticker_clips as clips, stickers
from telegram_plugin.plugin import TelegramPlugin


def fixture(tmp_path, *, plugin=None, name="a", mime="video/webm", declared=None):
    plugin = plugin or TelegramPlugin()
    native = Native()
    payload = TGS if mime == "application/x-tgsticker" else WEBM
    state = {"me": 100, "self_calls": 0, "locations": [], "payload": payload, "native": native}
    client = AsyncMock(side_effect=native.__call__)
    async def me(**kwargs):
        assert kwargs == {}
        state["self_calls"] += 1
        return codec(tl.User(state["me"], is_self=True, access_hash=777))
    async def download(location, *, file, file_size, dc_id, progress_callback):
        actual = codec(location)
        assert type(actual) is tl.InputDocumentFileLocation
        assert (actual.id, actual.access_hash, actual.file_reference, actual.thumb_size, dc_id,
                file_size) == (80, 81, b"synthetic-sticker-reference", "", 2, len(payload) if declared is None else declared)
        state["locations"].append(actual)
        file.write(state["payload"])
        await progress_callback(len(state["payload"]), file_size)
        return None
    client.get_me.side_effect, client.download_file.side_effect = me, download
    client.session = SimpleNamespace(close=lambda: None)
    account = SimpleNamespace(id=name, running=True, state="connected", data={"client": client},
        cache_dir=tmp_path / name / "cache", progress=AsyncMock())
    account.cache_dir.parent.mkdir(exist_ok=True)
    plugin.accounts[name] = account
    catalog = stickers.catalog(account)
    catalog.me = 100
    batch = stickers.Batch(catalog)
    doc = sticker(mime=mime)
    doc.size = len(payload) if declared is None else declared
    # A premium effect is never retained or chosen as the main document.
    doc.video_thumbs = [tl.VideoSize("f", 512, 512, 7)]
    token = stickers.sticker_info(doc, batch).id
    batch.commit({})
    return plugin, account, client, state, token


async def read(fix):
    plugin, account, _, _, token = fix
    return await plugin.sticker_clip(account, dto.StickerParams(account_id=account.id, sticker_id=token))


async def turn():
    ready = asyncio.Event()
    asyncio.get_running_loop().call_soon(ready.set)
    await ready.wait()


class CachedClient(TelegramClient):
    def __init__(self):
        super().__init__(MemorySession(), 1, "0" * 32, request_retries=0, flood_sleep_threshold=0)
        self._mb_entity_cache.set_self_user(100, False, 123)
        self.queries = []

    async def __call__(self, request, **kwargs):
        request = codec(request)
        self.queries.append(request)
        assert type(request) is functions.users.GetUsersRequest
        assert len(request.id) == 1 and type(request.id[0]) is tl.InputUserSelf
        return [codec(tl.User(100, is_self=True, access_hash=777))]


@pytest.mark.parametrize("mime,payload,suffix", [("application/x-tgsticker", TGS, ".tgs"), ("video/webm", WEBM, ".webm")])
def test_real_telethon_full_main_custom_stream_and_fresh_full_self_with_cached_input_self(tmp_path, mime, payload, suffix):
    async def run():
        fix = fixture(tmp_path, mime=mime)
        plugin, account, _, _, token = fix
        client = CachedClient()
        account.data["client"] = client
        locations = []
        async def chunks(location, **kwargs):
            locations.append(codec(location))
            yield payload[:3]
            yield payload[3:]
        client._iter_download = chunks
        try:
            assert (await client.get_me(input_peer=True)).user_id == 100 and not client.queries
            async with stickers.catalog(account).lock:
                result = await plugin.sticker_clip(account, dto.StickerParams(account_id="a", sticker_id=token))
            path = Path(result.path)
            assert path.suffix == suffix and path.read_bytes() == payload
            assert stat.S_IMODE(path.stat().st_mode) == 0o600 and path.stat().st_nlink == 1
            location, = locations
            assert (location.id, location.access_hash, location.file_reference, location.thumb_size) == (80, 81, b"synthetic-sticker-reference", "")
            assert len(client.queries) == 2  # Actual GetUsers, despite cached input self.
            assert stickers.catalog(account).waiters == 0 and not account.data["download_queue"].active
            assert plugin._sticker_clip_pool["accounts"] == set()
        finally:
            client.session.close()
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("mime,declared", [("image/webp", None), ("application/x-tgsticker", 0),
    ("application/x-tgsticker", 256 * 1024 + 1), ("video/webm", 8 * 1024**2 + 1)])
def test_static_and_invalid_declared_bounds_refuse_before_self_queue_or_fs(tmp_path, mime, declared):
    async def run():
        fix = fixture(tmp_path, mime=mime, declared=declared)
        with pytest.raises(rpc.NotSupported): await read(fix)
        fix[2].get_me.assert_not_awaited()
        fix[2].download_file.assert_not_awaited()
        fix[2].assert_not_awaited()
        assert "download_queue" not in fix[1].data and not fix[1].cache_dir.exists()
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("mime,limit", [("application/x-tgsticker", 256 * 1024), ("video/webm", 8 * 1024**2)])
def test_exact_local_maximum_main_bytes_publish_without_thumbnail_limit(tmp_path, mime, limit):
    async def run():
        fix = fixture(tmp_path, mime=mime, declared=limit)
        payload = b"x" * limit
        fix[3]["payload"] = payload
        result = await read(fix)
        assert Path(result.path).read_bytes() == payload
        assert fix[2].download_file.await_count == 1 and fix[3]["self_calls"] == 2
        assert not fix[0]._sticker_clip_pool["accounts"]
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("payload", [TGS[:-1], TGS + b"extra", b"x" * (256 * 1024 + 1)])
def test_declared_actual_mismatch_and_stream_overflow_never_publish_or_retry(tmp_path, payload):
    async def run():
        fix = fixture(tmp_path, mime="application/x-tgsticker")
        fix[3]["payload"] = payload
        with pytest.raises(rpc.PluginError) as caught: await read(fix)
        assert not caught.value.data.get("outcome")
        assert fix[2].download_file.await_count == 1 and not fix[1].cache_dir.exists()
        fix[2].assert_not_awaited()
        assert fix[0]._sticker_clip_pool["accounts"] == set()
    asyncio.run(asyncio.wait_for(run(), 5))


def test_raw_foreign_and_unknown_self_cannot_start_io_or_refresh_reference(tmp_path):
    async def run():
        fix = fixture(tmp_path)
        plugin, account, client, state, token = fix
        other = fixture(tmp_path, plugin=plugin, name="b")
        with pytest.raises(rpc.NotFound): await read((plugin, account, client, state, "80"))
        with pytest.raises(rpc.NotFound): await read((*other[:4], token))
        stickers.catalog(account).me = None
        with pytest.raises(rpc.Unavailable): await read(fix)
        assert state["self_calls"] == 0
        stickers.catalog(account).me = 100
        state["me"] = 101
        with pytest.raises(rpc.Unavailable): await read(fix)
        client.download_file.assert_not_awaited()
        other[2].get_me.assert_not_awaited()
        client.assert_not_awaited()
        assert not account.cache_dir.exists()
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("change", ["caps", "self"])
def test_original_controls_and_final_full_self_defeat_download_adoption(tmp_path, change):
    async def run():
        fix = fixture(tmp_path)
        original = fix[2].download_file.side_effect
        async def changed(*args, **kwargs):
            await original(*args, **kwargs)
            if change == "caps": fix[0].capabilities = {**fix[0].capabilities}
            else: fix[3]["me"] = 101
        fix[2].download_file.side_effect = changed
        with pytest.raises(rpc.Unavailable): await read(fix)
        assert fix[0]._sticker_clip_pool["accounts"] == set()
        if change == "caps": assert not fix[1].cache_dir.exists()
        # A changed post-download self refuses Path adoption even if the private
        # file has already been published; no physical rollback is invented.
        assert not list(fix[1].cache_dir.rglob("*.part"))
    asyncio.run(asyncio.wait_for(run(), 5))


def test_actual_queue_waiter_keeps_lane_and_original_pack_write_epoch_defeats_download(tmp_path):
    async def run():
        fix = fixture(tmp_path)
        plugin, account, client, _, token = fix
        catalog = stickers.catalog(account)
        pack = next(k for k, v in catalog.entries.items() if v[0] == "p")
        epoch = catalog.epoch
        queue = account.data.setdefault("download_queue", clips.DownloadQueue())
        entered, wake = asyncio.Event(), queue.wake
        def observed():
            wake()
            if queue.waiting: entered.set()
        queue.wake = observed
        caller = None
        try:
            async with queue.slot():
                caller = asyncio.create_task(read(fix))
                await entered.wait()
                assert plugin._sticker_clip_pool["accounts"] == {account.id}
                with pytest.raises(rpc.Unavailable): await read(fix)
                await plugin.sticker_install(account, dto.StickersInstallParams(account_id="a", pack_id=pack, installed=True))
                assert catalog.epoch is not epoch and not catalog.entries
                assert not caller.done() and len(queue.waiting) == 1
            with pytest.raises(rpc.Unavailable): await caller
            client.download_file.assert_not_awaited()
            assert not queue.active and not plugin._sticker_clip_pool["accounts"]
            assert not account.cache_dir.exists()
            with pytest.raises(rpc.NotFound): await read(fix)
        finally:
            if caller is not None: await asyncio.gather(caller, return_exceptions=True)
            await clips.drain(account)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_actual_file_fsync_remains_owned_and_original_favorite_epoch_blocks_publication(tmp_path, monkeypatch):
    async def run():
        fix = fixture(tmp_path)
        plugin, account, _, _, token = fix
        catalog = stickers.catalog(account)
        epoch = catalog.epoch
        entered, release = asyncio.Event(), threading.Event()
        loop, fsync = asyncio.get_running_loop(), os.fsync
        def held(fd):
            fsync(fd)
            if stat.S_ISREG(os.fstat(fd).st_mode):
                loop.call_soon_threadsafe(entered.set)
                release.wait()
        monkeypatch.setattr(cache_files.os, "fsync", held)
        caller = asyncio.create_task(read(fix))
        try:
            await entered.wait()
            pool = plugin._sticker_clip_pool
            assert pool["accounts"] == {account.id} and account.data["download_queue"].active
            await plugin.sticker_set_favorite(account, dto.StickersSetFavoriteParams(account_id="a", sticker_id=token, favorite=True))
            assert catalog.epoch is not epoch and not catalog.entries
            assert not caller.done() and len(pool["tasks"]) == 1
            release.set()
            with pytest.raises(rpc.Unavailable): await caller
            await clips.drain(account)
            assert not pool["accounts"] and not account.data["download_queue"].active
            assert not list((account.cache_dir / "telegram-media").iterdir())
        finally:
            release.set()
            await asyncio.gather(caller, return_exceptions=True)
            await clips.drain(account)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_four_actual_jobs_one_account_lane_survive_caller_loss_native_cancel_and_stop_waiter_loss(tmp_path):
    async def run():
        plugin = TelegramPlugin()
        fixes = [fixture(tmp_path, plugin=plugin, name=name) for name in "abcde"]
        entered, cancelled = asyncio.Queue(), asyncio.Queue()
        release, disconnected = asyncio.Event(), asyncio.Event()
        async def held(location, *, file, **kwargs):
            file.write(WEBM)
            await entered.put(None)
            try: await release.wait()
            except asyncio.CancelledError:
                await cancelled.put(None)
                await release.wait()
        for fix in fixes[:4]: fix[2].download_file.side_effect = held
        callers = [asyncio.create_task(read(fix)) for fix in fixes[:4]]
        stopping = None
        try:
            for _ in range(4): await entered.get()
            pool = plugin._sticker_clip_pool
            assert len(pool["accounts"]) == len(pool["tasks"]) == 4
            for fix in (fixes[0], fixes[4]):
                with pytest.raises(rpc.Unavailable): await read(fix)
            fixes[4][2].get_me.assert_not_awaited()
            for caller in callers:
                caller.cancel()
                with pytest.raises(rpc.Cancelled): await caller
            assert len(pool["accounts"]) == 4
            for actual in tuple(pool["tasks"]): actual.cancel()
            for _ in range(4): await cancelled.get()
            fixes[0][2].disconnect.side_effect = lambda: disconnected.set()
            stopping = asyncio.create_task(plugin.on_account_stop(fixes[0][1]))
            await disconnected.wait()
            assert not stopping.done() and len(pool["accounts"]) == 4
            stopping.cancel()
            with pytest.raises(asyncio.CancelledError): await stopping
            assert len(pool["accounts"]) == 4
            release.set()
            for fix in fixes[:4]: await clips.drain(fix[1])
            assert not pool["accounts"] and all(not fix[1].cache_dir.exists() for fix in fixes)
            assert (await read(fixes[4])).path
        finally:
            release.set()
            await asyncio.gather(*callers, return_exceptions=True)
            for fix in fixes: await clips.drain(fix[1])
            if stopping is not None: await asyncio.gather(stopping, return_exceptions=True)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_actual_deadline_retains_cancellation_resistant_native_download_until_settlement(tmp_path, monkeypatch):
    async def run():
        fix = fixture(tmp_path)
        monkeypatch.setitem(METHODS, "stickers.clip", replace(METHODS["stickers.clip"], timeout_seconds=0.02))
        entered, cancelled, release = asyncio.Event(), asyncio.Event(), asyncio.Event()
        async def held(location, *, file, **kwargs):
            file.write(WEBM)
            entered.set()
            try: await release.wait()
            except asyncio.CancelledError:
                cancelled.set()
                await release.wait()
        fix[2].download_file.side_effect = held
        caller = asyncio.create_task(read(fix))
        try:
            await entered.wait()
            await cancelled.wait()
            assert not caller.done() and fix[0]._sticker_clip_pool["accounts"] == {"a"}
            release.set()
            with pytest.raises(rpc.RpcTimeout): await caller
            assert not fix[0]._sticker_clip_pool["accounts"] and not fix[1].cache_dir.exists()
        finally:
            release.set()
            await asyncio.gather(caller, return_exceptions=True)
            await clips.drain(fix[1])
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("mode,payload", [(160, TGS), (161, WEBM), ("without-play", None)])
def test_actual_sdk_clip_capability_path_static_refusal_and_stale_original(tmp_path, mode, payload):
    root = Path(__file__).resolve().parents[1]
    bootstrap = """
import os,sys
def no_network(event,args):
    if event=='socket.connect':raise AssertionError('No network in sticker clip tests.')
sys.addaudithook(no_network)
os.umask(0o077)
sys.path.insert(0,'tests')
from sticker_clip_native import ClipStub
from telegram_plugin.plugin import TelegramPlugin
plugin=TelegramPlugin(factory=ClipStub)
if sys.argv[1]=='without-play':plugin.capabilities.pop('stickers.play')
plugin.run()
"""
    with FakeCore([sys.executable, "-c", bootstrap, str(mode)], plugin_dir=root, tmp=tmp_path,
        env={**os.environ, "HOME":str(tmp_path / "home")}, check=schema_check(root.parents[1] / "schemas")) as core:
        caps = core.initialize()["capabilities"]
        assert caps.get("stickers.play", False) is (mode != "without-play")
        core.start("a", {"api_id":mode if type(mode) is int else 161}, {"api_hash":"0" * 32})
        core.event("status", account_id="a", state="connected")
        recent = core.call("stickers.recent", {"account_id":"a", "limit":2})["stickers"]
        params = {"account_id":"a", "sticker_id":recent[0]["id"]}
        if payload is None:
            assert core.error("stickers.clip", params)["data"] == {"code":"NOT_SUPPORTED", "capability":"stickers.play"}
        else:
            path = core.call("stickers.clip", params)["path"]
            assert path and Path(path).read_bytes() == payload
            assert core.error("stickers.clip", {**params, "sticker_id":recent[1]["id"]})["data"]["code"] == "NOT_SUPPORTED"
            assert core.error("stickers.clip", {**params, "sticker_id":"80"})["data"]["code"] == "NOT_FOUND"
            core.stop("a")
            core.event("status", account_id="a", state="disconnected")
            core.start("a", {"api_id":mode}, {"api_hash":"0" * 32})
            core.event("status", account_id="a", state="connected")
            assert core.error("stickers.clip", params)["data"]["code"] == "NOT_FOUND"
        assert core.shutdown() == 0
