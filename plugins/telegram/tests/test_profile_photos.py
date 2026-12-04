"""ADR0072 regression source. Real SDK/raw sender fixture runs only in Actions."""
import asyncio
import copy
import json
import os
import stat
import struct
import threading
from dataclasses import replace
from pathlib import Path

import pytest
from contact_hub_sdk.transport import encode_frame
from telethon import types as tl
from native_case import run
from profile_photos_native import Harness, SELF, PHOTOS, FILE, JPEG
from telegram_plugin import profile_photos as photo, cache
from telegram_plugin import clear_history as clear, group_create, group_join


async def turns():
    for _ in range(8):
        await asyncio.sleep(0)


def failed(msg):
    assert "result" not in msg and msg["error"]["data"]["code"] in {
        "INVALID_PARAMS", "NOT_SUPPORTED", "UNAVAILABLE", "INTERNAL", "CANCELLED", "TIMEOUT", "RPC_TIMEOUT", "AUTH_REQUIRED"}
    assert "outcome" not in msg["error"]["data"]


@pytest.mark.parametrize("uid", ["17", "100"])
@pytest.mark.parametrize("limit", ["omitted", None, 1])
def test_original_account_exact_raw_requests_and_actual_atomic_path(tmp_path, uid, limit):
    async def case():
        h = await Harness.create(tmp_path)
        p = {"account_id": h.account.id, "user_id": uid}
        if limit != "omitted": p["limit"] = limit
        result = await h.call(params=p)
        path, = result["result"]["paths"]
        actual = Path(path)
        assert actual.parent == tmp_path / "telegram-media" and actual.read_bytes() == JPEG
        info = actual.stat()
        assert stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and stat.S_IMODE(info.st_mode) == 0o600
        assert info.st_uid == os.geteuid()
        calls = h.native.calls
        assert sum(type(r) is PHOTOS for r in calls) == 1
        assert sum(type(r) is SELF for r in calls) == (2 if uid == "100" else 3)
        assert sum(type(r) is FILE for r in calls) == 1
        request = next(r for r in calls if type(r) is PHOTOS)
        assert request.user_id == (tl.InputUserSelf() if uid == "100" else tl.InputUser(17, 77))
        assert request.offset == request.max_id == 0 and request.limit == 1
        file = h.native.files[0]
        assert file.offset == 0 and file.limit == photo.CHUNK and file.precise and not file.cdn_supported
        h.client.get_me.assert_not_awaited()
        h.client.get_input_entity.assert_not_awaited()
        h.client.download_file.assert_not_awaited()
        h.account.conversations_upsert.assert_not_awaited()
        assert h.sender._updates_queue.empty()
        assert not h.plugin._profile_photo_pool["accounts"] and not h.account.data["sync_lock"].locked()
        # The additional wrapper preserves all older writer/dispatch gates.
        assert clear.supported(h.plugin) and group_create.supported(h.plugin) and group_join.supported(h.plugin)
        await h.close()
    run(case())


@pytest.mark.parametrize("slice_count", [None, 0, 7])
def test_only_coherent_empty_success_and_nonempty_slice_has_no_count_projection(tmp_path, slice_count):
    async def case():
        h = await Harness.create(tmp_path)
        n = h.native
        n.envelope = (tl.photos.Photos([], []) if slice_count is None else
            tl.photos.PhotosSlice(slice_count, [] if slice_count == 0 else [n.photo], []))
        result = await h.call()
        if slice_count == 7:
            assert set(result["result"]) == {"paths"} and len(result["result"]["paths"]) == 1
        else:
            assert result["result"] == {"paths": []} and not n.files
            assert not (tmp_path / "telegram-media").exists()
        await h.close()
    run(case())


@pytest.mark.parametrize("change", ["slice_missing", "negative_count", "small_count", "photo_empty", "too_many_photos", "unknown_photo", "duplicate_user", "zero_user", "foreign_self", "too_many_users", "video", "dc", "reference", "empty_reference", "id", "hash", "too_many_sizes", "duplicate_size", "no_size", "stripped", "cached", "progressive", "too_big", "pixels", "zero_dimensions", "unsupported_type", "unknown_flags", "trailing", "unknown_constructor", "excess_envelope"])
def test_complete_photo_envelope_and_selection_fail_closed_before_file_work(tmp_path, change):
    async def case():
        h = await Harness.create(tmp_path)
        def changed(value):
            p = value.photos[0]
            if change == "slice_missing": return tl.photos.PhotosSlice(1, [], [])
            if change == "negative_count": return tl.photos.PhotosSlice(-1, [p], [])
            if change == "small_count": return tl.photos.PhotosSlice(0, [p], [])
            if change == "photo_empty": value.photos = [tl.PhotoEmpty(91)]
            elif change == "too_many_photos": value.photos *= 2
            elif change == "unknown_photo": value.photos = [tl.UserEmpty(91)]
            elif change == "duplicate_user": value.users = [h.native.user, h.native.user]
            elif change == "zero_user": value.users = [tl.UserEmpty(0)]
            elif change == "foreign_self": value.users = [tl.User(123, is_self=True, access_hash=9)]
            elif change == "too_many_users": value.users = [tl.UserEmpty(i + 1) for i in range(257)]
            elif change == "video": p.video_sizes = [tl.VideoSize("u", 2, 2, 4)]
            elif change == "dc": p.dc_id = 5
            elif change == "reference": p.file_reference = b"x" * 8193
            elif change == "empty_reference": p.file_reference = b""
            elif change == "id": p.id = 0
            elif change == "hash": p.access_hash = 0
            elif change == "too_many_sizes": p.sizes = [tl.PhotoSize(chr(33 + i), 1, 1, 1) for i in range(65)]
            elif change == "duplicate_size": p.sizes *= 2
            elif change == "no_size": p.sizes = []
            elif change == "stripped": p.sizes = [tl.PhotoStrippedSize("i", b"abc")]
            elif change == "cached": p.sizes = [tl.PhotoCachedSize("m", 2, 2, JPEG)]
            elif change == "progressive": p.sizes = [tl.PhotoSizeProgressive("m", 2, 2, [len(JPEG)])]
            elif change == "too_big": p.sizes[0].size = photo.LIMIT + 1
            elif change == "pixels": p.sizes[0].w = p.sizes[0].h = 6000
            elif change == "zero_dimensions": p.sizes[0].w = 0
            elif change == "unsupported_type": p.sizes[0].type = "z"
            elif change == "unknown_flags":
                raw = bytearray(bytes(value)); pos = bytes(value).find(struct.pack("<I", tl.Photo.CONSTRUCTOR_ID)) + 4
                struct.pack_into("<I", raw, pos, 1 << 30)
                return bytes(raw)
            elif change == "trailing": return bytes(value) + b"tail"
            elif change == "unknown_constructor": return struct.pack("<I", 0x12345678)
            elif change == "excess_envelope": p.file_reference = b"x" * (1024 * 1024)
            return value
        h.native.list_hook = changed
        result = await h.call()
        failed(result)
        assert not h.native.files and not (tmp_path / "telegram-media").exists()
        await h.close()
    run(case())


@pytest.mark.parametrize("length", [len(JPEG), photo.CHUNK - 1, photo.CHUNK, photo.CHUNK + 1, photo.LIMIT])
def test_exact_bytes_and_aligned_final_full_chunk_requires_empty_probe(tmp_path, length):
    async def case():
        h = await Harness.create(tmp_path)
        n = h.native
        n.data = b"\xff\xd8\xff" + b"x" * (length - 5) + b"\xff\xd9"
        n.photo.sizes[0].size = length
        result = await h.call()
        path, = result["result"]["paths"]
        assert Path(path).read_bytes() == n.data
        assert [r.offset for r in n.files] == [i * photo.CHUNK for i in range(length // photo.CHUNK + 1)]
        assert len(n.files) <= 5
        await h.close()
    run(case())


@pytest.mark.parametrize("change", ["empty", "short", "excess", "oversized_chunk", "fifth_nonempty", "wrong_type", "type_change", "cdn", "migrate", "expired", "flood", "unknown_constructor", "trailing", "not_static", "storage_mismatch"])
def test_file_eof_bytes_redirect_and_error_refusal_never_publish_or_retry(tmp_path, change):
    async def case():
        h = await Harness.create(tmp_path)
        n = h.native
        if change in ("fifth_nonempty", "type_change"):
            n.data = b"\xff\xd8\xff" + b"x" * (photo.LIMIT - 5) + b"\xff\xd9"
            n.photo.sizes[0].size = len(n.data)
        def changed(request, value):
            if change == "empty": value.bytes = b""
            elif change == "short": value.bytes = JPEG[:-1]
            elif change == "excess": value.bytes = JPEG + b"x"
            elif change == "oversized_chunk": value.bytes = b"x" * (photo.CHUNK + 1)
            elif change == "fifth_nonempty" and request.offset == photo.LIMIT: value.bytes = b"x"
            elif change == "wrong_type": value.type = tl.storage.FileUnknown()
            elif change == "type_change" and request.offset: value.type = tl.storage.FilePng()
            elif change == "cdn": return tl.upload.FileCdnRedirect(4, b"token", b"key", b"iv", [])
            elif change == "migrate": return bytes(tl.RpcError(303, "FILE_MIGRATE_5"))
            elif change == "expired": return bytes(tl.RpcError(400, "FILE_REFERENCE_EXPIRED"))
            elif change == "flood": return bytes(tl.RpcError(420, "FLOOD_WAIT_2"))
            elif change == "unknown_constructor": return struct.pack("<I", 0x12345678)
            elif change == "trailing": return bytes(value) + b"tail"
            elif change == "not_static": value.bytes = b"x" * len(JPEG)
            elif change == "storage_mismatch": value.type = tl.storage.FilePng()
            return value
        n.file_hook = changed
        failed(await h.call())
        assert len(n.files) <= 5 and not (tmp_path / "telegram-media").exists()
        assert sum(type(r) is PHOTOS for r in n.calls) == 1
        await h.close()
    run(case())


@pytest.mark.parametrize("change", ["bot", "support", "deleted", "min", "wrong_id", "wrong_hash", "self", "empty", "missing_cache", "wrong_peer", "zero_hash", "global_alias"])
def test_original_numeric_session_target_and_complete_ordinary_user_are_required(tmp_path, change):
    async def case():
        h = await Harness.create(tmp_path)
        n = h.native
        def changed(row):
            if change in ("bot", "support", "deleted", "min"): setattr(row, change, True)
            elif change == "wrong_id": row.id = 18
            elif change == "wrong_hash": row.access_hash = 78
            elif change == "self": row.is_self = True
            elif change == "empty": return tl.UserEmpty(17)
            return row
        n.user_hook = changed
        if change in ("missing_cache", "global_alias"):
            def absent(peer): raise ValueError()
            h.client.session.get_input_entity = absent
        elif change == "wrong_peer": h.client.session.get_input_entity = lambda peer: tl.InputPeerChannel(17, 77)
        elif change == "zero_hash": h.client.session.get_input_entity = lambda peer: tl.InputPeerUser(17, 0)
        failed(await h.call())
        assert not n.files and not any(type(r) is PHOTOS for r in n.calls)
        h.client.get_input_entity.assert_not_awaited()
        await h.close()
    run(case())


@pytest.mark.parametrize("limit", [False, True, 0, -1, 1.0, "1", 201, 2147483648, 2, 100])
def test_exact_default_limit_subset_and_invalid_scalar_types(tmp_path, limit):
    async def case():
        h = await Harness.create(tmp_path)
        p = h.intent(); p["limit"] = limit
        result = await h.call(params=p)
        assert result["error"]["data"]["code"] == ("NOT_SUPPORTED" if type(limit) is int and limit in (2, 100) else "INVALID_PARAMS")
        assert not h.native.calls
        await h.close()
    run(case())


@pytest.mark.parametrize("variant", ["duplicate_user", "duplicate_limit", "duplicate_account", "duplicate_params", "duplicate_id", "extra", "leading_zero", "negative", "bool_user", "huge_user", "foreign_account"])
def test_raw_json_duplicates_ids_and_extensions_never_dispatch(tmp_path, variant):
    async def case():
        h = await Harness.create(tmp_path)
        p = h.intent()
        if variant == "extra": p["cursor"] = "foreign"
        elif variant == "leading_zero": p["user_id"] = "017"
        elif variant == "negative": p["user_id"] = "-17"
        elif variant == "bool_user": p["user_id"] = True
        elif variant == "huge_user": p["user_id"] = str(2**63)
        elif variant == "foreign_account": p["account_id"] = "foreign"
        msg = {"jsonrpc": "2.0", "id": h.next_id, "method": photo.METHOD, "params": p}
        raw = json.dumps(msg)
        if variant == "duplicate_user": raw = raw.replace('"user_id": "17"', '"user_id":"17","user_id":"18"')
        elif variant == "duplicate_limit": raw = raw.replace('"limit": 1', '"limit":1,"limit":1')
        elif variant == "duplicate_account": raw = raw.replace('"account_id":', '"account_id":"foreign","account_id":')
        elif variant == "duplicate_params": raw = raw.replace('"params":', '"params":{},"params":')
        elif variant == "duplicate_id": raw = raw.replace('"id":', '"id":999,"id":')
        rid = await h.begin(raw=(raw + "\n").encode())
        failed(await h.wait(rid))
        assert not h.native.calls
        await h.close()
    run(case())


@pytest.mark.parametrize("phase", ["self", "target", "list", "file", "final_self"])
@pytest.mark.parametrize("loss", ["caller", "cancel_notification", "deadline", "eof"])
def test_each_raw_wait_keeps_actual_lane_lock_and_sender_until_genuine_receive(tmp_path, phase, loss):
    async def case():
        h = await Harness.create(tmp_path)
        entered, release = asyncio.Event(), asyncio.Event()
        count = [0]
        async def hold(request):
            if type(request) is SELF: count[0] += 1
            selected = ((phase == "self" and type(request) is SELF and count[0] == 1)
                or (phase == "target" and type(request) is SELF and count[0] == 2)
                or (phase == "list" and type(request) is PHOTOS)
                or (phase == "file" and type(request) is FILE)
                or (phase == "final_self" and type(request) is SELF and count[0] == 3))
            if selected:
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin()
        await entered.wait()
        caller, ctx = h.conn._inflight[rid]
        state = ctx._native_profile_photo
        actual = state["task"]
        raw = h.sent_states[-1].future
        if loss == "caller": caller.cancel()
        elif loss == "cancel_notification":
            await h.conn._dispatch(encode_frame({"jsonrpc": "2.0", "method": "$/cancelRequest", "params": {"id": rid}}))
        elif loss == "deadline":
            state["deadline"] = 0
            actual.cancel()
        else:
            h.conn._done_reading = True
            caller.cancel()
        await turns()
        assert not caller.done() and not actual.done() and not raw.done() and not raw.cancelled()
        assert rid not in h.responses and h.account.data["sync_lock"].locked()
        assert h.plugin._profile_photo_pool["accounts"] == {h.account.id}
        assert h.account.data["profile_photo_tasks"] == {actual}
        assert h.plugin._profile_photo_pool["tasks"] == {actual}
        assert all(not worker.done() for worker in h.transport_tasks)
        if loss != "eof":
            sent = len(h.sent_states)
            failed(await h.call())
            assert len(h.sent_states) == sent
        release.set()
        await asyncio.gather(caller, return_exceptions=True)
        if rid in h.responses: failed(h.responses[rid])
        assert not h.plugin._profile_photo_pool["accounts"] and not h.account.data["sync_lock"].locked()
        assert not h.account.data["profile_photo_tasks"]
        assert not (tmp_path / "telegram-media").exists()
        await h.close()
    run(case())


def test_original_deadline_actually_expires_during_raw_wait_without_early_sdk_error(tmp_path, monkeypatch):
    async def case():
        from time import monotonic
        from telegram_plugin import profile_photo_boundary
        h = await Harness.create(tmp_path)
        # Model a request already aged in original ingress before SDK admission.
        monkeypatch.setattr(profile_photo_boundary, "monotonic", lambda: monotonic() - 59.95)
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is PHOTOS:
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin()
        await entered.wait()
        caller, ctx = h.conn._inflight[rid]
        state = ctx._native_profile_photo
        assert state["deadline"] == state["started"] + 60
        await asyncio.sleep(0.08)
        assert not caller.done() and not state["task"].done() and not h.sent_states[-1].future.done()
        assert not h.responses.get(rid) and h.account.data["sync_lock"].locked()
        release.set()
        result = await h.wait(rid)
        assert result["error"]["data"]["code"] == "TIMEOUT"
        assert not h.native.files and not h.plugin._profile_photo_pool["accounts"]
        await h.close()
    run(case())


@pytest.mark.parametrize("veto", ["account", "data", "params", "self", "hash", "caps", "caps_copy", "method", "client", "sender", "lock", "request_retries", "connection_retries", "auto_reconnect", "flood", "dc", "run", "invalidate"])
def test_same_original_owner_caps_transport_and_source_are_rechecked_after_every_wait(tmp_path, veto):
    async def case():
        h = await Harness.create(tmp_path)
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is PHOTOS:
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin()
        await entered.wait()
        account, client, plugin = h.account, h.client, h.plugin
        if veto == "account": plugin.accounts[account.id] = copy.copy(account)
        elif veto == "data": account.data = dict(account.data)
        elif veto == "params": account.params = replace(account.params)
        elif veto == "self": account.data["chat_settings_self_key"] = (101, 1)
        elif veto == "hash": account.data["chat_settings_self_key"] = (100, 2)
        elif veto == "caps": plugin.capabilities[photo.METHOD] = False
        elif veto == "caps_copy": plugin.capabilities = copy.deepcopy(plugin.capabilities)
        elif veto == "method": plugin._handlers[photo.METHOD] = "get_profile"
        elif veto == "client": account.data["client"] = copy.copy(client)
        elif veto == "sender": client._sender = copy.copy(h.sender)
        elif veto == "lock": account.data["sync_lock"] = asyncio.Lock()
        elif veto == "request_retries": client._request_retries = 1
        elif veto == "connection_retries": client._connection_retries = 1
        elif veto == "auto_reconnect": client._auto_reconnect = True
        elif veto == "flood": client.flood_sleep_threshold = 1
        elif veto == "dc": client.session.dc_id = 5
        elif veto == "run": account.state = "connecting"
        else: photo.invalidate(account)
        release.set()
        failed(await h.wait(rid))
        assert not h.native.files and not (tmp_path / "telegram-media").exists()
        await h.close()
    run(case())


@pytest.mark.parametrize("wire", ["duplicate_id", "bool_alias", "float_alias", "malformed_tail", "old_family"])
def test_colliding_raw_ids_revoke_original_read_without_replacing_work(tmp_path, wire):
    async def case():
        h = await Harness.create(tmp_path)
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is PHOTOS:
                entered.set()
                await release.wait()
        h.native.before = hold
        if wire == "bool_alias": h.next_id = 1
        rid = await h.begin()
        await entered.wait()
        original = h.conn._inflight[rid]
        state = original[1]._native_profile_photo
        incoming_id = "true" if wire == "bool_alias" else str(rid) + ".0" if wire == "float_alias" else str(rid)
        method = "group.preview_create" if wire == "old_family" else photo.METHOD
        raw = '{"jsonrpc":"2.0","id":' + incoming_id + ',"method":' + json.dumps(method) + ',"params":{}}'
        if wire == "duplicate_id": raw = raw[:-1] + ',"id":999}'
        elif wire == "malformed_tail": raw = raw[:-2] + ',"bad":'
        await h.conn._dispatch((raw + "\n").encode())
        assert state["cancelled"] and original[1].cancelled
        assert h.conn._inflight[rid] is original and not original[0].done()
        assert h.account.data["sync_lock"].locked() and h.plugin._profile_photo_pool["accounts"] == {h.account.id}
        release.set()
        failed(await h.wait(rid))
        assert not h.native.files
        await h.close()
    run(case())


@pytest.mark.parametrize("completion", ["cancelled", "local_result", "local_exception"])
def test_lost_raw_completion_and_bare_eof_retain_original_process_workers_and_lane(tmp_path, completion):
    async def case():
        from telegram_plugin import raw_transport
        h = await Harness.create(tmp_path)
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is FILE:
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin()
        await entered.wait()
        original = h.conn._inflight[rid]
        state, raw = original[1]._native_profile_photo, h.sent_states[-1].future
        if completion == "cancelled": raw.cancel()
        elif completion == "local_result": raw.set_result(raw_transport.Received(object()))
        else: raw.set_exception(OSError("Synthetic lost completion"))
        h.conn._done_reading = True
        original[0].cancel()
        state["deadline"] = 0
        await turns()
        release.set()
        await turns()
        assert h.conn._inflight[rid] is original and rid not in h.responses
        assert h.account.data["sync_lock"].locked() and h.plugin._profile_photo_pool["accounts"] == {h.account.id}
        assert not (tmp_path / "telegram-media").exists()
        if completion != "cancelled":
            for worker in h.transport_tasks: worker.cancel()
            await asyncio.gather(*h.transport_tasks, return_exceptions=True)
            await asyncio.gather(original[0], return_exceptions=True)
            assert not h.plugin._profile_photo_pool["accounts"] and not h.account.data["sync_lock"].locked()
        # A cancelled sender completion deliberately survives until this owned
        # synthetic process exits; neither EOF nor a replacement future settles it.
    run(case())


def test_real_disconnect_retains_original_transport_cleanup_until_actual_drain(tmp_path):
    async def case():
        from telethon.errors import InvalidBufferError
        h = await Harness.create(tmp_path)
        entered, body_release, cleanup_entered, cleanup_release = (asyncio.Event() for _ in range(4))
        async def hold(request):
            if type(request) is FILE:
                entered.set()
                await body_release.wait()
        async def cleanup():
            cleanup_entered.set()
            await cleanup_release.wait()
        h.native.before, h.cleanup_hook = hold, cleanup
        rid = await h.begin()
        await entered.wait()
        original = h.conn._inflight[rid]
        h.local_connection.incoming.put_nowait(InvalidBufferError(struct.pack("<i", -429)))
        await cleanup_entered.wait()
        assert not original[0].done() and rid not in h.responses
        assert h.account.data["sync_lock"].locked() and h.plugin._profile_photo_pool["accounts"] == {h.account.id}
        cleanup_release.set()
        failed(await h.wait(rid))
        assert all(worker.done() for worker in h.transport_tasks)
        assert not h.plugin._profile_photo_pool["accounts"] and not (tmp_path / "telegram-media").exists()
        await h.close()
    run(case())


def test_real_fsync_executor_keeps_lane_lock_and_fd_through_repeated_cancellation_and_stop(tmp_path, monkeypatch):
    async def case():
        h = await Harness.create(tmp_path)
        entered, release = asyncio.Event(), threading.Event()
        loop, original_fsync = asyncio.get_running_loop(), os.fsync
        def held(fd):
            original_fsync(fd)
            if stat.S_ISREG(os.fstat(fd).st_mode):
                loop.call_soon_threadsafe(entered.set)
                release.wait()
        monkeypatch.setattr(cache.os, "fsync", held)
        rid = await h.begin()
        await entered.wait()
        caller, ctx = h.conn._inflight[rid]
        state, actual = ctx._native_profile_photo, ctx._native_profile_photo["task"]
        caller.cancel(); actual.cancel()
        await turns()
        actual.cancel()
        await turns()
        stopping = asyncio.create_task(h.plugin.on_account_stop(h.account))
        await turns()
        stopping.cancel()
        await turns()
        assert not stopping.done() and not caller.done() and not actual.done() and rid not in h.responses
        assert h.account.data["sync_lock"].locked() and h.plugin._profile_photo_pool["accounts"] == {h.account.id}
        assert list((tmp_path / "telegram-media").glob("*.part"))
        release.set()
        await asyncio.gather(stopping, caller, return_exceptions=True)
        await photo.drain(h.account)
        assert not h.plugin._profile_photo_pool["accounts"] and not h.account.data["sync_lock"].locked()
        assert not list((tmp_path / "telegram-media").iterdir())
        failed(h.responses[rid])
        await h.close()
    run(case())


def test_late_refusal_after_actual_atomic_publish_leaves_private_file_without_success_or_rollback(tmp_path, monkeypatch):
    async def case():
        h = await Harness.create(tmp_path)
        entered, release = asyncio.Event(), threading.Event()
        loop, original_fsync = asyncio.get_running_loop(), os.fsync
        def held(fd):
            original_fsync(fd)
            if stat.S_ISDIR(os.fstat(fd).st_mode):
                loop.call_soon_threadsafe(entered.set)
                release.wait()
        monkeypatch.setattr(cache.os, "fsync", held)
        rid = await h.begin()
        await entered.wait()
        caller, ctx = h.conn._inflight[rid]
        state = ctx._native_profile_photo
        caller.cancel()
        await turns()
        files = list((tmp_path / "telegram-media").glob("*.jpg"))
        assert len(files) == 1 and files[0].read_bytes() == JPEG
        assert not caller.done() and not state["task"].done() and h.account.data["sync_lock"].locked()
        release.set()
        failed(await h.wait(rid))
        assert files[0].exists() and files[0].read_bytes() == JPEG
        assert not h.plugin._profile_photo_pool["accounts"]
        await h.close()
    run(case())


@pytest.mark.parametrize("replacement", ["path", "mode", "hardlink"])
def test_actual_publish_fd_verification_refuses_replaced_or_untrusted_file(tmp_path, monkeypatch, replacement):
    async def case():
        h = await Harness.create(tmp_path)
        original_open, touched = photo.os.open, []
        def changed(path, flags, *args, **kwargs):
            if isinstance(path, str) and path.endswith(".jpg") and not touched:
                touched.append(path)
                if replacement == "path":
                    Path(path).unlink()
                    Path(path).write_bytes(JPEG)
                    Path(path).chmod(0o600)
                elif replacement == "mode": Path(path).chmod(0o644)
                else: os.link(path, str(path) + ".alias")
            return original_open(path, flags, *args, **kwargs)
        monkeypatch.setattr(photo.os, "open", changed)
        failed(await h.call())
        assert touched and not h.plugin._profile_photo_pool["accounts"]
        # Publication did happen; refusing the path grants no deletion credit.
        assert Path(touched[0]).exists()
        await h.close()
    run(case())


def test_actual_four_job_global_capacity_and_per_account_lane_survive_lost_callers(tmp_path):
    async def case():
        fixtures = [await Harness.create(tmp_path / str(i)) for i in range(5)]
        root = fixtures[0]
        plugin = root.plugin
        for i, h in enumerate(fixtures):
            h.account.id = str(i + 100)
            h.account.params = replace(h.account.params, account_id=h.account.id)
            h.account.plugin = plugin
        plugin.accounts = {h.account.id: h.account for h in fixtures}
        entered, release = asyncio.Queue(), asyncio.Event()
        for h in fixtures:
            async def hold(request, h=h):
                if type(request) is PHOTOS:
                    entered.put_nowait(h.account.id)
                    await release.wait()
            h.native.before = hold
        requests = []
        for h in fixtures[:4]:
            rid = await root.begin(params={"account_id": h.account.id, "user_id": "17", "limit": 1})
            requests.append((rid, root.conn._inflight[rid]))
            await entered.get()
        for _, (caller, _) in requests: caller.cancel()
        await turns()
        pool = plugin._profile_photo_pool
        assert len(pool["accounts"]) == len(pool["tasks"]) == 4
        failed(await root.call(params={"account_id": fixtures[4].account.id, "user_id": "17", "limit": 1}))
        failed(await root.call(params={"account_id": fixtures[0].account.id, "user_id": "17", "limit": 1}))
        assert not fixtures[4].native.calls
        assert all(not caller.done() for _, (caller, _) in requests)
        release.set()
        for rid, _ in requests: failed(await root.wait(rid))
        assert not pool["accounts"] and not pool["tasks"]
        # The fifth account can enter only after genuine completion of old jobs.
        result = await root.call(params={"account_id": fixtures[4].account.id, "user_id": "17", "limit": 1})
        assert len(result["result"]["paths"]) == 1
        for h in fixtures: await h.close()
    run(case())


def test_cancelled_sync_lock_waiter_keeps_reserved_actual_job_until_real_lock_release(tmp_path):
    async def case():
        h = await Harness.create(tmp_path)
        lock = h.account.data["sync_lock"]
        await lock.acquire()
        rid = await h.begin()
        caller, ctx = h.conn._inflight[rid]
        await turns()
        caller.cancel()
        await turns()
        state = ctx._native_profile_photo
        assert not caller.done() and not state["task"].done() and not h.native.calls
        assert h.plugin._profile_photo_pool["accounts"] == {h.account.id}
        failed(await h.call())
        lock.release()
        failed(await h.wait(rid))
        assert not lock.locked() and not h.plugin._profile_photo_pool["accounts"] and not h.native.calls
        await h.close()
    run(case())


def test_final_sdk_writer_wait_rechecks_original_deadline_after_job_drain(tmp_path):
    async def case():
        h = await Harness.create(tmp_path)
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is FILE:
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin()
        await entered.wait()
        state = h.conn._inflight[rid][1]._native_profile_photo
        await h.conn._wlock.acquire()
        release.set()
        await asyncio.gather(state["task"], return_exceptions=True)
        await turns()
        assert state["settled"] and rid not in h.responses
        assert not h.account.data["sync_lock"].locked()
        state["deadline"] = 0
        h.conn._wlock.release()
        result = await h.wait(rid)
        assert result["error"]["data"]["code"] == "TIMEOUT"
        assert len(list((tmp_path / "telegram-media").glob("*.jpg"))) == 1
        await h.close()
    run(case())


def test_size_selection_validates_all_entries_and_has_deterministic_largest_area_tie(tmp_path):
    async def case():
        h = await Harness.create(tmp_path)
        n = h.native
        n.photo.sizes = [tl.PhotoSize("s", 40, 80, len(JPEG)), tl.PhotoSize("m", 80, 40, len(JPEG)),
            tl.PhotoStrippedSize("i", b"preview"), tl.PhotoSize("w", 20000, 20000, len(JPEG)),
            tl.PhotoSize("z", 900, 900, len(JPEG))]
        # Equal area resolves by width then height then type; m is selected.
        result = await h.call()
        assert len(result["result"]["paths"]) == 1 and n.files[0].location.thumb_size == "m"
        await h.close()
    run(case())


@pytest.mark.parametrize("phase", ["initial", "final"])
@pytest.mark.parametrize("change", ["id", "hash", "bot", "support", "min", "deleted", "empty"])
def test_fresh_original_self_is_required_initially_and_again_before_publication(tmp_path, phase, change):
    async def case():
        h = await Harness.create(tmp_path)
        calls = [0]
        def changed(row):
            calls[0] += 1
            if calls[0] != (1 if phase == "initial" else 2): return row
            if change == "id": row.id += 1
            elif change == "hash": row.access_hash += 1
            elif change == "empty": return tl.UserEmpty(100)
            else: setattr(row, change, True)
            return row
        h.native.self_hook = changed
        failed(await h.call())
        assert not (tmp_path / "telegram-media").exists()
        if phase == "initial": assert len(h.native.calls) == 1
        await h.close()
    run(case())


@pytest.mark.parametrize("constructor", ["request", "photo", "size", "file", "storage", "nested_user", "reader"])
def test_runtime_receive_constructor_or_reader_replacement_revokes_advertised_support(tmp_path, monkeypatch, constructor):
    async def case():
        from telegram_plugin import raw_transport
        h = await Harness.create(tmp_path)
        choices = {"request": PHOTOS, "photo": tl.Photo, "size": tl.PhotoSize,
            "file": tl.upload.File, "storage": tl.storage.FileJpeg, "nested_user": tl.UserProfilePhoto}
        if constructor == "reader":
            monkeypatch.setattr(FILE, "read_result", staticmethod(lambda stream: tl.upload.File(tl.storage.FileJpeg(), 0, JPEG)))
        else:
            cls = choices[constructor]
            original = cls.from_reader
            monkeypatch.setattr(cls, "from_reader", classmethod(lambda cls, reader: original(reader)))
        assert not photo.supported(h.plugin)
        failed(await h.call())
        assert not h.native.calls
        await h.close()
    run(case())
