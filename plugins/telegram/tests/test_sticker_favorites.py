"""Ordinary favorites: genuine TL/SDK wire and actual owned coroutine fences."""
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
from telethon import errors as tg, functions, types as tl

from sticker_favorites_native import Native
from sticker_stub import sticker
from telegram_plugin import sticker_favorites as favorites, stickers
from telegram_plugin.plugin import TelegramPlugin


def fixture():
    native = Native()
    client = AsyncMock(side_effect=native.__call__)
    client.get_me.side_effect = native.get_me
    client.session = SimpleNamespace(close=lambda: None)
    owner = SimpleNamespace(id="a", running=True, state="connected", data={"client": client})
    plugin = TelegramPlugin()
    plugin.capabilities = {**plugin.capabilities}
    plugin.accounts["a"] = owner
    return plugin, owner, client, native


def write(token, favorite=False, **kwargs):
    return dto.StickersSetFavoriteParams(account_id="a", sticker_id=token, favorite=favorite, **kwargs)


def mutations(native):
    return [request for request in native.calls if isinstance(request, functions.messages.FaveStickerRequest)]


async def issued(plugin, owner):
    return (await plugin.sticker_favorites(owner, dto.AccountParams(account_id="a"))).stickers[0].id


def test_fresh_full_favorites_preserve_order_formats_premium_and_no_native_paths_or_membership_field():
    async def run():
        plugin, owner, _, native = fixture()
        native.rows.extend([sticker(81, mime="application/x-tgsticker"), sticker(82, mime="video/webm", dimensions=False)])
        result = to_wire(await plugin.sticker_favorites(owner, dto.AccountParams(account_id="a")))
        assert [row["format"] for row in result["stickers"]] == ["static", "animated", "video"]
        assert result["stickers"][0]["premium"] is True
        assert result["stickers"][-1].get("width") is None
        assert all(not any(key in row for key in ("path", "thumb_path", "access_hash", "file_reference", "favorite", "ext")) for row in result["stickers"])
        assert native.calls[0].CONSTRUCTOR_ID == 0x04f1aaa9 and native.calls[0].hash == 0
        state = stickers.catalog(owner)
        original = state.resolve(result["stickers"][0]["id"], "d")
        native.rows[0].id = 999
        assert original.id == 80 and state.me == 100
        assert owner.data["sticker_favorite_pool"]["active"] == 0 and not mutations(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["not-modified", "type", "duplicate", "association", "association-type", "mask", "emoji", "format", "large", "text", "reference", "dimensions", "bool-id"])
def test_whole_collection_refusal_never_adopts_partial_references(defect):
    async def run():
        plugin, owner, _, native = fixture()
        state = stickers.catalog(owner)
        async def alter(request, value):
            if defect == "not-modified": return tl.messages.FavedStickersNotModified()
            if defect == "type": value.stickers[0] = tl.DocumentEmpty(80)
            elif defect == "duplicate": value.stickers.append(copy.deepcopy(value.stickers[0]))
            elif defect == "association": value.packs[0].documents = [999]
            elif defect == "association-type": value.packs[0] = tl.User(80)
            elif defect == "mask": value.stickers[0].attributes[0].mask = True
            elif defect == "emoji": value.stickers[0].attributes.append(tl.DocumentAttributeCustomEmoji("🙂", tl.InputStickerSetID(70, 71)))
            elif defect == "format": value.stickers[0].mime_type = "application/unknown"
            elif defect == "large": value.stickers *= 4097
            elif defect == "text": value.stickers[0].attributes[0].alt = "x" * 4097
            elif defect == "reference": value.stickers[0].file_reference = b"x" * 4097
            elif defect == "dimensions": value.stickers[0].attributes.append(tl.DocumentAttributeImageSize(1, 2))
            elif defect == "bool-id": value.stickers[0].id = True
            return value
        native.hook = alter
        with pytest.raises(rpc.PluginError) as caught:
            await plugin.sticker_favorites(owner, dto.AccountParams(account_id="a"))
        assert state.entries == {} and state.bytes == 0 and not mutations(native)
        assert not caught.value.data.get("outcome") and "synthetic" not in str(caught.value)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_real_empty_is_empty_and_result_budget_is_whole_refusal(monkeypatch):
    async def run():
        plugin, owner, _, native = fixture()
        native.rows = []
        assert to_wire(await plugin.sticker_favorites(owner, dto.AccountParams(account_id="a"))) == {"stickers": []}
        native.rows = [sticker()]
        monkeypatch.setattr(stickers, "MAX_RESULT_BYTES", 100)
        with pytest.raises(rpc.NotSupported): await issued(plugin, owner)
        assert stickers.catalog(owner).entries == {}
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("desired,already", [(True, True), (True, False), (False, True), (False, False)])
def test_exact_issued_document_native_bool_and_postread_even_observed_noop(desired, already):
    async def run():
        plugin, owner, _, native = fixture()
        token = await issued(plugin, owner)
        original = stickers.catalog(owner).resolve(token, "d")
        native.rows = [sticker()] if already else []
        native.refresh_references = True
        reads = native.reads
        assert await plugin.sticker_set_favorite(owner, write(token, desired)) is None
        actual, = mutations(native)
        assert actual.CONSTRUCTOR_ID == 0xb9ffc55b and actual.unfave is not desired
        assert (actual.id.id, actual.id.access_hash, actual.id.file_reference) == (original.id, original.access_hash, original.file_reference)
        assert native.reads == reads + 2 and (any(row.id == 80 for row in native.rows) is desired)
        assert stickers.catalog(owner).entries == {}  # Admission revokes all old public receipts.
        assert stickers.catalog(owner).live and stickers.catalog(owner).me == 100
        with pytest.raises(rpc.NotFound): stickers.catalog(owner).resolve(token, "d")
        assert not owner.data["sticker_favorite_pool"]["writing"]
    asyncio.run(asyncio.wait_for(run(), 5))


def test_fresh_file_references_issue_different_receipts_without_changing_document_membership():
    async def run():
        plugin, owner, _, native = fixture()
        native.refresh_references = True
        first, second = await issued(plugin, owner), await issued(plugin, owner)
        assert first != second
        assert await plugin.sticker_set_favorite(owner, write(first, True)) is None
        assert mutations(native)[0].id.file_reference == b"observed-reference-1"
        assert len(mutations(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


def test_favorite_write_does_not_wait_in_legacy_catalog_network_lock():
    async def run():
        plugin, owner, _, native = fixture()
        token = await issued(plugin, owner)
        state = stickers.catalog(owner)
        async with state.lock:
            assert await plugin.sticker_set_favorite(owner, write(token)) is None
            assert state.waiters == 0 and len(mutations(native)) == 1
        assert not owner.data["sticker_favorite_pool"]["writing"]
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["false", "integer-true", "none", "mismatch", "hash", "post-broken", "lost", "cancel", "marked-refusal", "definite-refusal", "flood"])
def test_postdispatch_failures_are_unknown_with_marker_priority_and_sanitized_definite_rejection(defect):
    async def run():
        plugin, owner, _, native = fixture()
        token = await issued(plugin, owner)
        if defect == "false": native.confirmed = False
        if defect == "mismatch": native.keep = True
        if defect in ("lost", "definite-refusal", "marked-refusal", "flood"):
            native.write_error = (ConnectionError("private-favorite-payload") if defect == "lost" else tg.FloodWaitError(None, 19)
                                  if defect == "flood" else tg.StickerIdInvalidError(None))
            if defect == "marked-refusal": native.write_error.data = {"outcome": "unknown"}
        async def alter(request, value):
            if isinstance(request, functions.messages.FaveStickerRequest):
                if defect == "integer-true": return 1
                if defect == "none": return None
                if defect == "cancel": raise asyncio.CancelledError()
            if native.reads == 3 and isinstance(request, functions.messages.GetFavedStickersRequest):
                if defect == "post-broken": return tl.messages.FavedStickersNotModified()
                if defect == "hash":
                    value.stickers = [sticker()]
                    value.stickers[0].access_hash += 1
                    value.packs[0].documents = [80]
            return value
        native.hook = alter
        with pytest.raises(rpc.PluginError) as caught: await plugin.sticker_set_favorite(owner, write(token))
        expected_unknown = defect not in ("definite-refusal", "flood")
        assert (caught.value.data.get("outcome") == "unknown") is expected_unknown
        if expected_unknown: assert caught.value.data["retry_safe"] is False
        assert "private-favorite-payload" not in str(caught.value) and len(mutations(native)) == 1
        assert owner.data["sticker_favorite_pool"]["active"] == 0 and not owner.data["sticker_favorite_pool"]["writing"]
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("token", ["80", "https://example.invalid/document", "tgs1." + "a" * 32 + ".p.1", "tgs1." + "a" * 32 + ".d.01", "", 1])
def test_arbitrary_ids_paths_wrong_kind_and_malformed_tokens_never_issue_native_rpc(token):
    async def run():
        plugin, owner, client, native = fixture()
        with pytest.raises(rpc.InvalidParams): await plugin.sticker_set_favorite(owner, write(token))
        assert native.calls == [] and client.get_me.await_count == 0
    asyncio.run(asyncio.wait_for(run(), 5))


def test_other_owner_evicted_and_reconnected_receipts_are_not_raw_document_authority(monkeypatch):
    async def run():
        plugin, owner, _, native = fixture()
        token = await issued(plugin, owner)
        other = SimpleNamespace(id="b", running=True, state="connected", data={"client": owner.data["client"]})
        plugin.accounts["b"] = other
        await plugin.sticker_favorites(other, dto.AccountParams(account_id="b"))
        with pytest.raises(rpc.NotFound):
            await plugin.sticker_set_favorite(other, dto.StickersSetFavoriteParams(account_id="b", sticker_id=token, favorite=True))
        monkeypatch.setattr(stickers, "MAX_REFS", 2)
        native.rows = [sticker(81)]
        await issued(plugin, owner)  # Actual bounded Batch commit evicts old d receipt.
        with pytest.raises(rpc.NotFound): await plugin.sticker_set_favorite(owner, write(token))
        native.rows = [sticker()]
        token = await issued(plugin, owner)
        favorites.invalidate(owner)
        owner.data["sticker_favorite_ready"] = True
        await issued(plugin, owner)
        before = len(native.calls)
        with pytest.raises(rpc.NotFound): await plugin.sticker_set_favorite(owner, write(token))
        assert len(native.calls) == before and not mutations(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("change", ["owner", "client", "run", "caps", "self", "catalog", "running", "ready"])
@pytest.mark.parametrize("writing", [False, True])
def test_each_actual_native_await_rechecks_original_owner_run_catalog_caps_and_self(change, writing):
    async def run():
        plugin, owner, _, native = fixture()
        token = await issued(plugin, owner)
        async def replace_original(request, value):
            if writing != isinstance(request, functions.messages.FaveStickerRequest): return value
            if change == "owner": plugin.accounts["a"] = SimpleNamespace(id="a")
            elif change == "client": owner.data["client"] = AsyncMock()
            elif change == "run": favorites.invalidate(owner); owner.data["sticker_favorite_ready"] = True
            elif change == "caps": plugin.capabilities = {**plugin.capabilities}
            elif change == "self": native.me = 101
            elif change == "catalog": stickers.revoke(owner); stickers.catalog(owner).me = 100
            elif change == "running": owner.running = False
            elif change == "ready": owner.data["sticker_favorite_ready"] = False
            return value
        native.hook = replace_original
        with pytest.raises(rpc.PluginError) as caught:
            if writing: await plugin.sticker_set_favorite(owner, write(token))
            else: await issued(plugin, owner)
        assert (caught.value.data.get("outcome") == "unknown") is writing
        assert len(mutations(native)) == int(writing)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_original_self_change_before_dispatch_refuses_without_a_write():
    async def run():
        plugin, owner, client, native = fixture()
        token = await issued(plugin, owner)
        native.me = 101
        with pytest.raises(rpc.Unavailable): await plugin.sticker_set_favorite(owner, write(token))
        assert not mutations(native)
        native.me = 100
        token = await issued(plugin, owner)  # The refused admitted write revoked its old receipt.
        original = client.get_me.side_effect
        async def revoked(**kwargs):
            result = await original(**kwargs)
            favorites.invalidate(owner)
            return result
        client.get_me.side_effect = revoked
        before = len(native.calls)
        with pytest.raises(rpc.Unavailable): await plugin.sticker_set_favorite(owner, write(token))
        assert len(native.calls) == before
    asyncio.run(asyncio.wait_for(run(), 5))


def test_incomplete_fresh_preflight_is_an_ordinary_error_and_never_dispatches():
    async def run():
        plugin, owner, _, native = fixture()
        token = await issued(plugin, owner)
        async def missing(request, value):
            assert isinstance(request, functions.messages.GetFavedStickersRequest)
            return tl.messages.FavedStickersNotModified()
        native.hook = missing
        with pytest.raises(rpc.Internal) as caught: await plugin.sticker_set_favorite(owner, write(token))
        assert not caught.value.data.get("outcome") and not mutations(native)
        assert not owner.data["sticker_favorite_pool"]["writing"]
    asyncio.run(asyncio.wait_for(run(), 5))


def test_four_actual_mixed_jobs_survive_lost_callers_and_lost_drain_until_real_settlement():
    async def run():
        plugin, owner, _, native = fixture()
        token = await issued(plugin, owner)
        original_entries = stickers.catalog(owner).entries.copy()
        entered, release = asyncio.Queue(), asyncio.Event()
        async def held(request, value):
            if (isinstance(request, functions.messages.FaveStickerRequest)
                    or isinstance(request, functions.messages.GetFavedStickersRequest) and 2 <= native.reads <= 4):
                await entered.put(None)
                await release.wait()
            return value
        native.hook = held
        # Capture three original reads FIRST; the admitted writer then revokes
        # their public epoch while retaining all four real native operations.
        callers = [asyncio.create_task(issued(plugin, owner)) for _ in range(3)]
        waiting = None
        try:
            for _ in range(3): await entered.get()
            callers.append(asyncio.create_task(plugin.sticker_set_favorite(owner, write(token))))
            await entered.get()
            pool = owner.data["sticker_favorite_pool"]
            for index, caller in enumerate(callers):
                caller.cancel()
                with pytest.raises(rpc.PluginError) as caught: await caller
                assert (caught.value.data.get("outcome") == "unknown") is (index == 3)
            assert pool["active"] == 4
            before = len(native.calls)
            with pytest.raises(rpc.Unavailable): await issued(plugin, owner)
            assert len(native.calls) == before
            started = asyncio.Event()
            async def waiting_drain():
                started.set()
                await favorites.drain(owner)
            waiting = asyncio.create_task(waiting_drain())
            await started.wait()
            assert not waiting.done()
            waiting.cancel()
            with pytest.raises(asyncio.CancelledError): await waiting
            assert pool["active"] == 4
            old = stickers.catalog(owner)
            favorites.invalidate(owner)
            release.set()
            await favorites.drain(owner)
            assert pool["active"] == 0 and old.entries == {} and not old.live
            assert original_entries, "the genuine pre-mutation public receipts were present"
        finally:
            release.set()
            await asyncio.gather(*callers, return_exceptions=True)
            await favorites.drain(owner)
            if waiting is not None: await asyncio.gather(waiting, return_exceptions=True)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_write_caller_and_native_cancel_keep_actual_lane_through_real_stop_drain():
    async def run():
        plugin, owner, client, native = fixture()
        token = await issued(plugin, owner)
        entered, cancelled, release, disconnected = asyncio.Event(), asyncio.Event(), asyncio.Event(), asyncio.Event()
        async def held(request, value):
            if isinstance(request, functions.messages.FaveStickerRequest):
                entered.set()
                try: await release.wait()
                except asyncio.CancelledError:
                    cancelled.set()
                    await release.wait()  # Actual native peer ignores cancellation until release.
            return value
        async def disconnect(): disconnected.set()
        client.disconnect.side_effect = disconnect
        native.hook = held
        caller = asyncio.create_task(plugin.sticker_set_favorite(owner, write(token)))
        stopping = None
        try:
            await entered.wait()
            caller.cancel()
            with pytest.raises(rpc.PluginError) as caught: await caller
            assert caught.value.data["outcome"] == "unknown"
            pool = owner.data["sticker_favorite_pool"]
            with pytest.raises(rpc.Unavailable): await plugin.sticker_set_favorite(owner, write(token, True))
            actual, = tuple(pool["tasks"])
            actual.cancel()
            await cancelled.wait()
            assert pool["active"] == 1 and pool["writing"] and len(mutations(native)) == 1
            stopping = asyncio.create_task(plugin.on_account_stop(owner))
            await disconnected.wait()
            assert not stopping.done() and pool["active"] == 1 and pool["writing"]
            release.set()
            await stopping
            assert pool["active"] == 0 and not pool["writing"]
            assert "sticker_catalog" not in owner.data
        finally:
            release.set()
            await asyncio.gather(caller, return_exceptions=True)
            await favorites.drain(owner)
            if stopping is not None: await asyncio.gather(stopping, return_exceptions=True)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("writing", [False, True])
def test_actual_deadline_maps_read_failure_and_possible_write_unknown_without_replay(monkeypatch, writing):
    async def run():
        plugin, owner, _, native = fixture()
        token = await issued(plugin, owner)
        method = "stickers.set_favorite" if writing else "stickers.favorites"
        monkeypatch.setitem(METHODS, method, replace(METHODS[method], timeout_seconds=0.02))
        async def held(request, value):
            if writing == isinstance(request, functions.messages.FaveStickerRequest): await asyncio.Future()
            return value
        native.hook = held
        with pytest.raises(rpc.RpcTimeout) as caught:
            if writing: await plugin.sticker_set_favorite(owner, write(token))
            else: await issued(plugin, owner)
        assert (caught.value.data.get("outcome") == "unknown") is writing
        assert len(mutations(native)) == int(writing)
        assert owner.data["sticker_favorite_pool"]["active"] == 0
    asyncio.run(asyncio.wait_for(run(), 5))


def test_controlled_elapsed_deadline_cannot_adopt_a_late_collection(monkeypatch):
    async def run():
        plugin, owner, _, native = fixture()
        now = [100.0]
        monkeypatch.setattr(favorites, "monotonic", lambda: now[0])
        async def elapsed(request, value):
            now[0] += METHODS["stickers.favorites"].timeout_seconds + 1
            return value
        native.hook = elapsed
        with pytest.raises(rpc.RpcTimeout): await issued(plugin, owner)
        assert stickers.catalog(owner).entries == {}
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.fixture
def favorite_core(tmp_path, request):
    root = Path(__file__).resolve().parents[1]
    bootstrap = """
import os, sys
def no_network(event, args):
    if event == 'socket.connect': raise AssertionError('No network in favorite tests.')
sys.addaudithook(no_network)
os.umask(0o077)
sys.path.insert(0, 'tests')
from sticker_favorites_native import FavoriteStub
from telegram_plugin.plugin import TelegramPlugin
plugin = TelegramPlugin(factory=FavoriteStub)
if sys.argv[1] == 'without-favorites':
    plugin.capabilities = {k:v for k,v in plugin.capabilities.items() if k != 'stickers.favorites'}
plugin.run()
"""
    with FakeCore([sys.executable, "-c", bootstrap, getattr(request, "param", "normal")], plugin_dir=root,
                  tmp=tmp_path, env={**os.environ, "HOME": str(tmp_path / "home")},
                  check=schema_check(root.parents[1] / "schemas")) as core:
        yield core


def start_favorite(core, mode=90, owner="a"):
    core.start(owner, {"api_id": mode}, {"api_hash": "0" * 32})
    core.event("status", account_id=owner, state="connected")


def test_actual_sdk_recent_receipt_add_without_prior_favorites_read_then_remove_and_restart(favorite_core):
    core = favorite_core
    assert core.initialize()["capabilities"]["stickers.favorites"] is True
    start_favorite(core)
    # The actual supervisor establishes Catalog.me before connected; no initial
    # favorites read is necessary to authorize a genuine Recent receipt.
    recent = core.call("stickers.recent", {"account_id": "a", "limit": 2})["stickers"]
    assert len(recent) == 2
    assert core.call("stickers.set_favorite", {"account_id": "a", "sticker_id": recent[1]["id"], "favorite": True}) == {}
    rows = core.call("stickers.favorites", {"account_id": "a"})["stickers"]
    assert [row["format"] for row in rows] == ["static", "video"]
    assert all(not any(key in row for key in ("path", "thumb_path", "file_reference", "access_hash", "favorite", "ext")) for row in rows)
    assert core.call("stickers.set_favorite", {"account_id": "a", "sticker_id": rows[0]["id"], "favorite": False}) == {}
    assert len(core.call("stickers.favorites", {"account_id": "a"})["stickers"]) == 1
    start_favorite(core, owner="b")
    assert core.error("stickers.set_favorite", {"account_id": "b", "sticker_id": rows[1]["id"], "favorite": True})["data"]["code"] == "NOT_FOUND"
    core.stop("a")
    core.event("status", account_id="a", state="disconnected")
    start_favorite(core)
    assert core.error("stickers.set_favorite", {"account_id": "a", "sticker_id": rows[1]["id"], "favorite": True})["data"]["code"] == "NOT_FOUND"
    assert core.shutdown() == 0


@pytest.mark.parametrize("mode", [91, 92, 93, 94])
def test_actual_sdk_empty_is_observed_and_incomplete_favorites_fail_whole(favorite_core, mode):
    core = favorite_core
    core.initialize()
    start_favorite(core, mode)
    if mode == 91:
        assert core.call("stickers.favorites", {"account_id": "a"}) == {"stickers": []}
    else:
        error = core.error("stickers.favorites", {"account_id": "a"})
        assert error["data"]["code"] == "INTERNAL" and not error["data"].get("outcome")
    assert core.shutdown() == 0


@pytest.mark.parametrize("mode,unknown", [(95, True), (96, False), (97, True), (98, True), (99, True)])
def test_actual_sdk_bool_lost_mismatch_and_marker_priority_wire(favorite_core, mode, unknown):
    core = favorite_core
    core.initialize()
    start_favorite(core, mode)
    token = core.call("stickers.favorites", {"account_id": "a"})["stickers"][0]["id"]
    error = core.error("stickers.set_favorite", {"account_id": "a", "sticker_id": token, "favorite": False})
    assert (error["data"].get("outcome") == "unknown") is unknown
    if unknown: assert error["data"]["retry_safe"] is False
    else: assert error["data"]["code"] == "INVALID_PARAMS"
    assert "private-lost-favorite" not in str(error) and "access_hash" not in str(error)
    assert core.shutdown() == 0


@pytest.mark.parametrize("favorite_core", ["without-favorites"], indirect=True)
def test_actual_sdk_both_methods_require_exact_frozen_capability(favorite_core):
    core = favorite_core
    core.initialize()
    start_favorite(core)
    token = core.call("stickers.recent", {"account_id": "a", "limit": 1})["stickers"][0]["id"]
    assert core.error("stickers.favorites", {"account_id": "a"})["data"]["code"] == "NOT_SUPPORTED"
    assert core.error("stickers.set_favorite", {"account_id": "a", "sticker_id": token, "favorite": True})["data"]["code"] == "NOT_SUPPORTED"
    assert core.shutdown() == 0


def test_legacy_catalog_read_and_already_staged_batch_cannot_commit_after_reconnect():
    async def run():
        owner = SimpleNamespace(data={})
        old = stickers.catalog(owner)
        batch = stickers.Batch(old)
        stickers.sticker_info(sticker(), batch)
        entered, release = asyncio.Event(), asyncio.Event()
        async def recent(request):
            assert isinstance(request, functions.messages.GetRecentStickersRequest)
            entered.set()
            await release.wait()
            return tl.messages.RecentStickers(1, [], [sticker()], [1])
        call = asyncio.create_task(stickers.recent(owner, recent, dto.AccountLimitParams(account_id="a")))
        try:
            await entered.wait()
            favorites.invalidate(owner)
            new = stickers.catalog(owner)
            with pytest.raises(rpc.Unavailable): batch.commit({})
            with pytest.raises(rpc.Unavailable): old.resolve("anything", "d")
            release.set()
            with pytest.raises(rpc.Unavailable): await call
            assert new is not old and new.entries == {} and old.entries == {}
        finally:
            release.set()
            await asyncio.gather(call, return_exceptions=True)
    asyncio.run(asyncio.wait_for(run(), 5))
