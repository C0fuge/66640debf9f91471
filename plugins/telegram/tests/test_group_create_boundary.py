"""Focused create-boundary-1 regressions; combined cloud execution only."""
import asyncio
import json

import pytest
from contact_hub_sdk.transport import encode_frame

from group_create_native import Harness, CREATE, SELF, FULL
from telegram_plugin import group_create as create
from test_group_create import run, unknown, refused


COLLISIONS = ("kind_null", "valid_create", "preview", "ping", "float", "bool", "duplicate_first", "duplicate_last", "duplicate_method")


def collision(h, rid, variant):
    method = create.METHOD if variant in ("kind_null", "valid_create") else create.PREVIEW if variant == "preview" else "ping"
    params = h.intent(method) if method in (create.METHOD, create.PREVIEW) else {}
    if variant == "kind_null":
        params["kind"] = None
    frame = {"jsonrpc": "2.0", "id": float(rid) if variant == "float" else True if variant == "bool" else rid,
        "method": method, "params": params}
    if variant in ("duplicate_first", "duplicate_last"):
        ids = (rid, 999) if variant == "duplicate_first" else (999, rid)
        return ('{"jsonrpc":"2.0","id":%d,"id":%d,"method":"ping","params":{}}' % ids).encode()
    if variant == "duplicate_method":
        return ('{"jsonrpc":"2.0","id":%d,"method":null,"method":"ping","params":{}}' % rid).encode()
    return encode_frame(frame)


@pytest.mark.parametrize("phase", ["preview", "preflight", "create", "postread"])
@pytest.mark.parametrize("variant", COLLISIONS)
def test_all_raw_id_candidates_cannot_replace_or_reply_for_original_held_sdk_context(phase, variant):
    async def case():
        h = await Harness.create()
        if phase != "preview":
            await h.call()
        h.next_id = 1  # True and 1.0 really alias this original SDK dictionary ID.
        entered, release = asyncio.Event(), asyncio.Event()
        target = SELF if phase in ("preview", "preflight") else CREATE if phase == "create" else FULL
        held = False
        async def hold(request):
            nonlocal held
            if type(request) is target and not held:
                held = True
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin(create.PREVIEW if phase == "preview" else create.METHOD)
        await entered.wait()
        original = h.conn._inflight[rid]
        task, ctx = original
        work = h.account.data["chat_settings_work"]
        pool = h.plugin._chat_settings_pool
        jobs = frozenset(pool["tasks"])
        actual = h.sent_states[-1].future
        before = len(h.frames), len(h.native.calls)
        try:
            await h.conn._dispatch(collision(h, rid, variant))
            await asyncio.sleep(0)
            assert h.conn._inflight[rid] is original and ctx.account is h.account
            assert ctx.cancelled and not task.done() and not task.cancelled() and task.cancelling() == 0
            assert not actual.done() and not actual.cancelled()
            assert rid not in h.responses and before == (len(h.frames), len(h.native.calls))
            assert h.plugin._chat_settings_pool is pool and frozenset(pool["tasks"]) == jobs
            assert pool["accounts"] == {h.account.id}
            assert h.account.data["chat_settings_work"] is work and work[create.FAMILY] is None
            assert h.account.data["sync_lock"].locked()
            assert frozenset(h.account.data["chat_settings_tasks"]) == jobs
        finally:
            release.set()
        msg = await h.wait(rid)
        assert "error" in msg and "group_create" not in msg["error"]["data"]
        if phase in ("create", "postread"):
            unknown(msg)
        assert len(h.native.creates) == (1 if phase in ("create", "postread") else 0)
        assert sum(frame.get("id") == rid for frame in h.frames) == 1
        await task
        assert rid not in h.conn._inflight and not pool["accounts"]
        assert not h.account.data["sync_lock"].locked()
        await h.close()
    run(case())


@pytest.mark.parametrize("method", [create.PREVIEW, create.METHOD])
@pytest.mark.parametrize("variant", ["kind_null", "valid_create", "ping", "float", "bool", "duplicate_first"])
def test_queued_sdk_context_is_revoked_without_replacement_task_cancellation_or_stale_proof(method, variant):
    async def case():
        h = await Harness.create()
        await h.call()
        work = h.account.data["chat_settings_work"]
        assert work[create.FAMILY] is not None
        before = len(h.native.calls), len(h.frames)
        h.next_id = 1
        rid = await h.begin(method)
        original = h.conn._inflight[rid]
        task, ctx = original
        # No event-loop yield has run _serve or assigned its genuine account yet.
        assert ctx.account is None and not task.done()
        await h.conn._dispatch(collision(h, rid, variant))
        assert h.conn._inflight[rid] is original and ctx.cancelled
        assert not task.cancelled() and task.cancelling() == 0
        assert work[create.FAMILY] is None and rid not in h.responses
        assert before == (len(h.native.calls), len(h.frames))
        assert "error" in await h.wait(rid)
        await task
        assert before[0] == len(h.native.calls) and not h.native.creates
        assert sum(frame.get("id") == rid for frame in h.frames) == 1
        assert rid not in h.conn._inflight
        await h.close()
    run(case())


@pytest.mark.parametrize("method", [create.PREVIEW, create.METHOD])
@pytest.mark.parametrize("variant", ["kind_null", "valid_create", "ping", "float", "bool", "duplicate_last"])
def test_original_context_survives_response_write_and_finally_cleanup_without_second_reply(method, variant):
    async def case():
        h = await Harness.create()
        if method == create.METHOD:
            await h.call()
        h.next_id = 1
        entered, release = asyncio.Event(), asyncio.Event()
        original_write = h.conn._write
        async def held_write(data):
            if json.loads(data).get("id") == 1:
                entered.set()
                await release.wait()
            await original_write(data)
        h.conn._write = held_write
        rid = await h.begin(method)
        await entered.wait()
        original = h.conn._inflight[rid]
        task, ctx = original
        assert all(state.future.done() for state in h.sent_states)
        assert ctx._timeout is None  # The actual handler settled; writer still owns Context.
        before = len(h.frames), len(h.native.calls)
        try:
            await h.conn._dispatch(collision(h, rid, variant))
            await asyncio.sleep(0)
            assert h.conn._inflight[rid] is original and ctx.cancelled
            assert not task.done() and task.cancelling() == 0 and rid not in h.responses
            assert before == (len(h.frames), len(h.native.calls))
            assert h.account.data["chat_settings_work"][create.FAMILY] is None
        finally:
            release.set()
        assert "result" in await h.wait(rid)  # Only the already-settled original reply.
        await task
        assert rid not in h.conn._inflight and sum(frame.get("id") == rid for frame in h.frames) == 1
        if method == create.PREVIEW:
            refused(await h.call(create.METHOD), "not_dispatched")
            assert not h.native.creates
        await h.close()
    run(case())


def test_opposite_direction_original_sdk_response_traffic_does_not_revoke_held_creation():
    async def case():
        h = await Harness.create()
        await h.call()
        entered, release, sent = asyncio.Event(), asyncio.Event(), asyncio.Event()
        outbound = []
        async def hold(request):
            if type(request) is CREATE:
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin(create.METHOD)
        await entered.wait()
        original = h.conn._inflight[rid]
        original_write = h.conn._write
        async def capture_control(data):
            msg = json.loads(data)
            if msg.get("method") == "x-boundary.control":
                outbound.append(msg)
                sent.set()
            else:
                await original_write(data)
        h.conn._write = capture_control
        peer = asyncio.create_task(h.conn.request("x-boundary.control", {}, timeout=5))
        await sent.wait()
        try:
            await h.conn._dispatch(encode_frame({"jsonrpc": "2.0", "id": outbound[0]["id"], "result": {"observed": True}}))
            assert await peer == {"observed": True}
            # Even an opposite-direction unknown response with the same numeric
            # ID is not a request collision and cannot cancel the inbound Context.
            await h.conn._dispatch(encode_frame({"jsonrpc": "2.0", "id": rid, "result": {"observed": True}}))
            assert h.conn._inflight[rid] is original and not original[1].cancelled
            assert rid not in h.responses and not h.sent_states[-1].future.done()
        finally:
            release.set()
        assert (await h.wait(rid))["result"] == {"chat_id": "-81"}
        await original[0]
        await h.close()
    run(case())
