"""Original SDK Context/settlement/cross-feature collisions; combined cloud only."""
import asyncio
import json
from time import monotonic
from types import SimpleNamespace
import pytest
from contact_hub_sdk.transport import encode_frame
from group_join_native import Harness, SELF, FULL, IMPORT, LINK
from group_create_native import Harness as CreationHarness, CREATE
from group_photo_upload_native import Harness as PhotoHarness, SAVE
from telegram_plugin import group_join as join_module, group_create as creation, group_photo_upload as upload
from telegram_plugin import group_photo_upload_wire
from test_group_join import run, unknown


@pytest.mark.parametrize("variant", ["exact", "duplicate_account", "duplicate_params", "invalid_account", "unknown_account", "invalid_id"])
def test_raw_sibling_admission_preserves_foreign_proofs_only_for_exact_account(variant):
    async def case():
        h = await Harness.create()
        await h.call()
        work = h.account.data["chat_settings_work"]
        held = {"expires": monotonic() + 60}
        h.plugin.accounts["foreign"] = SimpleNamespace(id="foreign", data={"chat_settings_work": {"join_view": held}})
        h.plugin.capabilities["contacts.list"] = False
        aid = json.dumps(h.account.id)
        params = '{"account_id":%s}' % aid
        if variant == "duplicate_account": params = '{"account_id":%s,"account_id":%s}' % (aid, aid)
        if variant == "invalid_account": params = '{"account_id":true}'
        if variant == "unknown_account": params = '{"account_id":"missing"}'
        raw = '{"jsonrpc":"2.0","id":99,"method":"contacts.list","params":%s}' % params
        if variant == "duplicate_params": raw = raw[:-1] + ',"params":' + params + '}'
        if variant == "invalid_id": raw = raw.replace('"id":99', '"id":99.0')
        before = len(h.native.calls)
        await h.conn._dispatch(raw.encode())
        assert work["join_view"] is None
        assert h.plugin.accounts["foreign"].data["chat_settings_work"]["join_view"] is (held if variant == "exact" else None)
        await h.close()
        assert len(h.native.calls) == before and not h.native.imports
    run(case())


def collision(rid, variant):
    if variant == "invalid_utf8":
        return ('{"id":%d,"method":null,"params":"' % rid).encode() + b'\xff"}'
    if variant == "truncated":
        return ('{"id":%d,"method":null,"params":{' % rid).encode()
    if variant == "duplicate":
        return ('{"jsonrpc":"2.0","id":999,"id":%d,"method":null,"params":{}}' % rid).encode()
    if variant == "duplicate_method":
        return ('{"jsonrpc":"2.0","id":%d,"method":null,"method":"ping","params":{}}' % rid).encode()
    method = (creation.PREVIEW if variant == "create" else upload.PREVIEW if variant == "photo" else
        join_module.METHOD if variant == "join" else "unknown.method")
    return encode_frame({"jsonrpc": "2.0", "id": float(rid) if variant == "float" else True if variant == "bool" else rid,
        "method": method, "params": {"account_id": "foreign", "unexpected": LINK}})


@pytest.mark.parametrize("phase", ["preview", "preflight", "import", "postread"])
@pytest.mark.parametrize("variant", ["duplicate", "duplicate_method", "truncated", "invalid_utf8", "float", "bool", "create", "photo", "join", "invalid"])
def test_every_raw_id_alias_revokes_without_early_reply_context_replacement_or_sender_cancel(phase, variant):
    async def case():
        h = await Harness.create()
        if phase != "preview": await h.call()
        h.next_id = 1
        entered, release = asyncio.Event(), asyncio.Event()
        target = SELF if phase in ("preview", "preflight") else IMPORT if phase == "import" else FULL
        held = False
        async def hold(request):
            nonlocal held
            if type(request) is target and not held and (phase != "postread" or h.native.joined):
                held = True
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin(join_module.PREVIEW if phase == "preview" else join_module.METHOD)
        await entered.wait()
        original = h.conn._inflight[rid]
        task, ctx = original
        actual = h.sent_states[-1].future
        pool = h.plugin._chat_settings_pool
        jobs = frozenset(pool["tasks"])
        before = len(h.frames), len(h.native.calls)
        try:
            await h.conn._dispatch(collision(rid, variant))
            await asyncio.sleep(0)
            assert h.conn._inflight[rid] is original and ctx.cancelled and ctx.account is h.account
            assert not task.done() and task.cancelling() == 0 and not actual.done() and not actual.cancelled()
            assert before == (len(h.frames), len(h.native.calls)) and rid not in h.responses
            assert pool["accounts"] == {h.account.id} and frozenset(pool["tasks"]) == jobs
            assert h.account.data["sync_lock"].locked()
        finally:
            release.set()
        msg = await h.wait(rid)
        assert "error" in msg and "group_join" not in msg["error"]["data"]
        if phase in ("import", "postread"): unknown(msg)
        assert len(h.native.imports) == (1 if phase in ("import", "postread") else 0)
        await task
        assert sum(frame.get("id") == rid for frame in h.frames) == 1 and rid not in h.conn._inflight
        await h.close()
    run(case())


@pytest.mark.parametrize("method", [join_module.PREVIEW, join_module.METHOD])
@pytest.mark.parametrize("phase", ["queued", "response_write"])
def test_queued_and_response_writing_context_lifetimes_keep_single_original_reply(method, phase):
    async def case():
        h = await Harness.create()
        if method == join_module.METHOD: await h.call()
        h.next_id = 1
        entered, release = asyncio.Event(), asyncio.Event()
        original_write = h.conn._write
        if phase == "response_write":
            async def hold(data):
                if json.loads(data).get("id") == 1:
                    entered.set()
                    await release.wait()
                await original_write(data)
            h.conn._write = hold
        rid = await h.begin(method)
        if phase == "response_write": await entered.wait()
        original = h.conn._inflight[rid]
        task, ctx = original
        before = len(h.frames), len(h.native.calls)
        try:
            await h.conn._dispatch(collision(rid, "photo"))
            assert ctx.cancelled and h.conn._inflight[rid] is original and task.cancelling() == 0
            assert before == (len(h.frames), len(h.native.calls)) and rid not in h.responses
            work = h.account.data.get("chat_settings_work") or {}
            assert work.get(join_module.FAMILY) is None
        finally:
            release.set()
        assert ("error" in await h.wait(rid)) if phase == "queued" else True
        await task
        assert sum(frame.get("id") == rid for frame in h.frames) == 1
        assert rid not in h.conn._inflight
        await h.close()
    run(case())


@pytest.mark.parametrize("phase", ["preview", "import", "postread"])
def test_lost_actual_sdk_caller_drains_original_sender_and_reads_before_response(phase):
    async def case():
        h = await Harness.create()
        if phase != "preview": await h.call()
        entered, release = asyncio.Event(), asyncio.Event()
        target = SELF if phase == "preview" else IMPORT if phase == "import" else FULL
        async def hold(request):
            if type(request) is target and (phase != "postread" or h.native.joined):
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin(join_module.PREVIEW if phase == "preview" else join_module.METHOD)
        await entered.wait()
        task, ctx = h.conn._inflight[rid]
        actual = h.sent_states[-1].future
        await h.conn._dispatch(encode_frame({"jsonrpc": "2.0", "method": "$/cancelRequest", "params": {"id": rid}}))
        await asyncio.sleep(0)
        try:
            assert not actual.done() and not actual.cancelled() and not task.done() and rid not in h.responses
            assert h.plugin._chat_settings_pool["accounts"] == {h.account.id} and h.account.data["sync_lock"].locked()
        finally:
            release.set()
        msg = await h.wait(rid)
        if phase != "preview": unknown(msg)
        assert all(state.future.done() for state in h.sent_states)
        assert len(h.native.imports) == (0 if phase == "preview" else 1)
        await h.close()
    run(case())


@pytest.mark.parametrize("family", ["create", "photo"])
def test_join_arrival_reaches_other_original_feature_collision_before_its_own_validation(family):
    async def case():
        h = await (CreationHarness.create() if family == "create" else PhotoHarness.create())
        await h.call()
        entered, release = asyncio.Event(), asyncio.Event()
        target = CREATE if family == "create" else SAVE
        async def hold(request):
            if type(request) is target:
                entered.set()
                await release.wait()
        if family == "create": h.native.before = hold
        else: h.native.hook = hold
        rid = await h.begin(creation.METHOD if family == "create" else "group.edit_photo")
        await entered.wait()
        original = h.conn._inflight[rid]
        before = len(h.frames), len(h.native.calls)
        try:
            # Old-core photo fixture has no join wrapper: its original scanner
            # must still recognize a join request collision before SDK decoding.
            await h.conn._dispatch(encode_frame({"jsonrpc": "2.0", "id": float(rid),
                "method": join_module.METHOD, "params": {"account_id": "foreign", "link": LINK}}))
            assert h.conn._inflight[rid] is original and original[1].cancelled
            assert not original[0].done() and before == (len(h.frames), len(h.native.calls))
        finally:
            release.set()
        assert "error" in await h.wait(rid)
        await h.close()
    run(case())


def test_one_malformed_frame_revokes_multiple_families_and_genuine_opposite_direction_response_passes():
    async def case():
        h = await Harness.create()
        # Two queued original contexts require no remote work or extra pool.
        first = await h.begin(join_module.PREVIEW)
        second = await h.begin(creation.PREVIEW, {"account_id": h.account.id, "title": "Synthetic", "user_id": "17"})
        entries = [h.conn._inflight[first], h.conn._inflight[second]]
        await h.conn._dispatch(('{"jsonrpc":"2.0","id":%d,"id":%d,"method":null,"params":{}}' % (first, second)).encode())
        assert all(entry[1].cancelled for entry in entries)
        assert h.conn._inflight[first] is entries[0] and h.conn._inflight[second] is entries[1]
        assert "error" in await h.wait(first) and "error" in await h.wait(second)
        assert not h.native.calls
        rid = await h.begin(join_module.PREVIEW)
        original = h.conn._inflight[rid]
        await h.conn._dispatch(encode_frame({"jsonrpc": "2.0", "id": rid, "result": {}}))
        assert h.conn._inflight[rid] is original and not original[1].cancelled
        assert (await h.wait(rid))["result"]["state"] == "eligible"
        await h.close()
    run(case())


def test_cancelled_original_raw_future_retains_work_until_genuine_owned_process_exit():
    async def case():
        h = await Harness.create()
        await h.call()
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is IMPORT:
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin(join_module.METHOD)
        await entered.wait()
        original = h.conn._inflight[rid]
        state = h.sent_states[-1]
        state.future.cancel()
        await asyncio.sleep(0)
        await asyncio.sleep(0)
        release.set()
        await asyncio.sleep(0)
        assert h.conn._inflight[rid] is original and rid not in h.responses
        assert h.account.data["sync_lock"].locked() and h.plugin._chat_settings_pool["accounts"] == {h.account.id}
        assert next(iter(h.account.data["group_join_receipts"].values()))["status"] == "pending"
    import multiprocessing
    def isolated():
        loop = asyncio.new_event_loop()
        loop.run_until_complete(case())
        import os
        os._exit(0)
    process = multiprocessing.get_context("fork").Process(target=isolated)
    process.start()
    try:
        process.join(8)
        assert process.exitcode == 0
    finally:
        if process.is_alive():
            process.terminate()
            process.join(2)


@pytest.mark.parametrize("phase", ["import", "read"])
@pytest.mark.parametrize("replace_handles", [False, True])
def test_original_transport_429_exception_retains_context_lane_lock_and_jobs_through_cleanup(phase, replace_handles):
    async def case():
        import struct
        from telethon.errors import InvalidBufferError
        h = await Harness.create()
        await h.call()
        entered, cleanup_entered, release = asyncio.Event(), asyncio.Event(), asyncio.Event()
        async def hold(request):
            if (phase == "import" and type(request) is IMPORT
                    or phase == "read" and type(request) is FULL and h.native.joined):
                entered.set()
                await asyncio.get_running_loop().create_future()
        async def cleanup():
            cleanup_entered.set()
            await release.wait()
        h.native.before, h.cleanup_hook = hold, cleanup
        rid = await h.begin(join_module.METHOD)
        await entered.wait()
        original = h.conn._inflight[rid]
        state = h.sent_states[-1]
        assert not state.future.done() and any(state.request is item.request for item in h.sender._pending_state.values())
        jobs = frozenset(h.account.data["chat_settings_tasks"])
        pool_jobs = frozenset(h.plugin._chat_settings_pool["tasks"])
        loops = h.transport_tasks
        # Execute the pinned original _recv_loop -> direct _disconnect(error)
        # path. It makes the request future exceptional BEFORE cancelling and
        # joining the original send/receive loops. The original sender's real
        # cancellation cleanup remains behind this barrier.
        error = InvalidBufferError(struct.pack("<i", -429))
        h.local_connection.incoming.put_nowait(error)
        await cleanup_entered.wait()
        assert state.future.done() and state.future.exception() is error
        assert not loops[0].done() and not loops[1].done()
        assert not h.local_connection._connected
        replacements = ()
        if replace_handles:
            from group_create_native import Connection
            # A live replacement receiver on this very same sender must never
            # replace the captured originals, nor extend their completion scope.
            replacement_connection = Connection(h)
            h.sender._connection = replacement_connection
            h.sender._user_connected = True
            async def replacement_send():
                await asyncio.get_running_loop().create_future()
            replacements = (h.spawn(replacement_send()), h.spawn(h.sender._recv_loop()))
            h.sender._send_loop_handle, h.sender._recv_loop_handle = replacements
            # Ensure the replacement receiver enters recv before the original
            # _disconnect eventually clears the sender's connection attribute.
            await asyncio.sleep(0)
        for _ in range(4):
            await asyncio.sleep(0)
        assert h.conn._inflight[rid] is original and original[1].account is h.account
        assert rid not in h.responses and not any(frame.get("id") == rid for frame in h.frames)
        assert frozenset(h.account.data["chat_settings_tasks"]) == jobs and all(not job.done() for job in jobs)
        assert frozenset(h.plugin._chat_settings_pool["tasks"]) == pool_jobs
        assert h.plugin._chat_settings_pool["accounts"] == {h.account.id}
        assert h.account.data["sync_lock"].locked()
        assert next(iter(h.account.data["group_join_receipts"].values()))["status"] == "pending"
        release.set()
        unknown(await h.wait(rid))
        assert all(task.done() for task in loops)
        if replacements:
            assert all(not task.done() for task in replacements)
            for task in replacements:
                task.cancel()
            await asyncio.gather(*replacements, return_exceptions=True)
            await replacement_connection.disconnect()
        assert not h.plugin._chat_settings_pool["accounts"] and not h.account.data["sync_lock"].locked()
        assert next(iter(h.account.data["group_join_receipts"].values()))["status"] == "unknown"
        await h.close()
    run(case())


@pytest.mark.parametrize("kind", ["rpc_error", "decode_error"])
def test_genuine_original_request_receive_exception_does_not_wait_for_idle_transport_loops(kind):
    async def case():
        h = await Harness.create()
        await h.call()
        if kind == "rpc_error":
            h.native.reject = (400, "INVITE_HASH_INVALID")
        else:
            # Original rpc_result carries a valid outer TL response but the
            # request's result decoder rejects this unsupported constructor.
            h.native.ack_hook = lambda result: b"\x00\x00\x00\x00"
        rid = await h.begin(join_module.METHOD)
        msg = await h.wait(rid)
        if kind == "rpc_error":
            from test_group_join import refused
            refused(msg, "telegram_rejected")
        else:
            unknown(msg)
        from telegram_plugin import raw_transport
        last = h.sent_states[-1]
        assert raw_transport.received_exception(last.request, last.future.exception())
        assert all(not task.done() for task in h.transport_tasks)
        assert rid not in h.conn._inflight
        assert not h.plugin._chat_settings_pool["accounts"] and not h.account.data["sync_lock"].locked()
        await h.close()
    run(case())


@pytest.mark.parametrize("loss", ["deadline", "connection", "owner", "caps"])
def test_owner_or_deadline_loss_during_original_held_read_never_releases_before_settlement(loss, monkeypatch):
    async def case():
        h = await Harness.create()
        await h.call()
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is FULL and h.native.joined:
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin(join_module.METHOD)
        await entered.wait()
        original = h.conn._inflight[rid]
        future = h.sent_states[-1].future
        if loss == "deadline": monkeypatch.setattr("telegram_plugin.chat_flags.monotonic", lambda: monotonic() + 120)
        elif loss == "connection": h.conn._done_reading = True
        elif loss == "owner": h.account.data["chat_settings_self_key"] = (100, 2)
        else: h.plugin.capabilities["group.join_by_link"] = False
        try:
            assert not future.done() and rid not in h.responses and h.conn._inflight[rid] is original
            assert h.plugin._chat_settings_pool["accounts"] == {h.account.id} and h.account.data["sync_lock"].locked()
        finally:
            release.set()
        unknown(await h.wait(rid))
        assert len(h.native.imports) == 1 and not h.plugin._chat_settings_pool["accounts"]
        await h.close()
    run(case())
