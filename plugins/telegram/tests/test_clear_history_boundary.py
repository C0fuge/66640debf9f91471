"""CLR001/002 admission, original deadline, raw collision and actual-drain source."""
import asyncio
import copy
import json
from time import monotonic
from types import SimpleNamespace
from unittest.mock import Mock

import pytest
from contact_hub_sdk import errors as rpc
from contact_hub_sdk.transport import encode_frame
from telethon import types as tl
from clear_history_native import Harness, SELF, DIALOG, DELETE, NOTIFY, FULL
from telegram_plugin import clear_history as clear, clear_history_boundary as boundary, chat_flags
from telegram_plugin import group_member_invite as pairs, group_create as creation, group_join as joining
from test_clear_history import run, metadata, unknown


def test_initial_original_getter_survives_nested_collision_scans_before_retaining_its_id():
    async def case():
        h = await Harness.create()
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is SELF:
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin()
        # Assert BEFORE waiting for native I/O: dropping the initial frame must
        # report the admission failure, rather than waiting on an unset Event.
        task, ctx = h.conn._inflight[rid]
        saved = h.plugin._clear_boundary.reads[rid]
        assert saved is h.account.data["clear_history_authority"]
        assert saved["read_ctx"] is saved["parent"] is ctx
        assert ctx._native_clear_admission is saved and saved["valid"]
        assert saved["expires"] == saved["started"] + 60
        await entered.wait()
        assert not task.done() and not h.sent_states[-1].future.done()
        assert h.account.data["sync_lock"].locked()
        assert h.plugin._chat_settings_pool["accounts"] == {h.account.id}
        release.set()
        assert metadata(await h.wait(rid))["can_clear"] is True
        assert not h.native.deletes
        await h.close()
    run(case())


@pytest.mark.parametrize("variant", ["raw_equal_B", "raw_B2", "failed_validation", "failed_capability", "omitted_topic", "direct_handler", "direct_invoke", "sibling", "admin_raw", "admin_direct", "ambiguous_account", "duplicate_params"])
def test_every_same_account_getter_admission_revokes_original_tuple_even_equal_B_and_failures(variant):
    async def case():
        h = await Harness.create()
        await h.call()
        original = copy.deepcopy(h.review_tuple)
        saved = h.account.data["clear_history_authority"]
        generation = saved["generation"]
        if variant == "raw_B2": h.native.boundary = 32
        params = h.intent()
        if variant == "failed_validation": params["topic_id"] = "1"
        if variant == "failed_capability": h.plugin.capabilities["chat.get"] = False
        if variant == "omitted_topic": params.pop("topic_id")
        if variant in ("direct_handler", "direct_invoke"):
            h.account.data["chat_settings_ready"] = False
            try:
                if variant == "direct_handler": await h.plugin.chats_get(h.account, SimpleNamespace(**params))
                else: await chat_flags.invoke(h.plugin, h.account, h.client, SimpleNamespace(**params), clear.READ)
            except BaseException:
                pass
        elif variant == "sibling":
            h.plugin.capabilities["contacts.list"] = False
            await h.call("contacts.list", {"account_id": h.account.id})
        elif variant in ("admin_raw", "admin_direct"):
            # Use a genuine registered clear authority. Failed admin validation
            # must revoke its generation before any native work can begin.
            params = {"account_id": h.account.id, "chat_id": h.native.chat_id, "user_id": False}
            before = len(h.native.calls)
            if variant == "admin_raw":
                assert "error" in await h.call("members.preview_admin", params)
            else:
                with pytest.raises(rpc.PluginError):
                    await h.plugin.member_preview_admin(h.account, SimpleNamespace(**params))
            assert len(h.native.calls) == before
        elif variant in ("ambiguous_account", "duplicate_params"):
            raw = json.dumps({"jsonrpc": "2.0", "id": h.next_id, "method": clear.READ, "params": params})
            if variant == "ambiguous_account": raw = raw.replace('"account_id":', '"account_id":true, "account_id":')
            else: raw = raw[:-1] + ', "params":' + json.dumps(params) + '}'
            rid = await h.begin(raw=raw.encode())
            await h.wait(rid)
        else:
            await h.call(params=params)
        assert h.account.data["clear_history_generation"] > generation and saved["valid"] is False
        h.plugin.capabilities["chat.get"] = True
        h.account.data["chat_settings_ready"] = True
        h.review_tuple = original
        assert "error" in await h.call(clear.METHOD)
        assert not h.native.deletes
        await h.close()
    run(case())


@pytest.mark.parametrize("variant", ["duplicate_account", "duplicate_params", "unknown_account", "invalid_account", "duplicate_id", "malformed_tail", "exact"])
def test_all_original_account_candidates_are_scanned_and_only_unambiguous_scope_preserves_foreign_proofs(variant):
    async def case():
        h = await Harness.create()
        await h.call()
        # The real raw boundary owns these synthetic account-bound admissions.
        foreign = SimpleNamespace(id="foreign", data={})
        h.plugin.accounts[foreign.id] = foreign
        foreign.data["clear_history_generation"] = 1
        held = clear.admit(h.plugin, foreign, monotonic())
        held["read_id"] = 500
        h.plugin._clear_boundary.reads[500] = held
        h.plugin.capabilities["chat.get"] = False
        p = json.dumps(h.intent())
        raw = '{"jsonrpc":"2.0","id":99,"method":"chats.get","params":' + p + '}'
        if variant == "duplicate_account": raw = raw.replace('"account_id":', '"account_id":"foreign", "account_id":')
        elif variant == "duplicate_params": raw = raw[:-1] + ', "params":' + p + '}'
        elif variant == "unknown_account": raw = raw.replace(json.dumps(h.account.id), '"missing"')
        elif variant == "invalid_account": raw = raw.replace(json.dumps(h.account.id), 'true')
        elif variant == "duplicate_id": raw = raw.replace('"id":99', '"id":99,"id":100')
        elif variant == "malformed_tail": raw = raw[:-1]
        await h.conn._dispatch(raw.encode())
        for _ in range(4): await asyncio.sleep(0)
        assert held["valid"] is (variant == "exact")
        assert h.account.data.get("clear_history_authority") is None
        clear.expire(held)
        h.plugin.accounts.pop("foreign")
        await h.close()
    run(case())


@pytest.mark.parametrize("newer", ["valid", "failed", "equal_B"])
def test_delayed_older_read_cannot_issue_authority_after_newer_admission(newer):
    async def case():
        h = await Harness.create()
        entered, release = asyncio.Event(), asyncio.Event()
        held = False
        async def hold(request):
            nonlocal held
            if type(request) is DIALOG and not held:
                held = True
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin()
        await entered.wait()
        saved = h.plugin._clear_boundary.reads[rid]
        old_task = h.conn._inflight[rid]
        if newer == "valid": h.native.boundary = 32
        params = h.intent()
        if newer == "failed": params["topic_id"] = "1"
        second = await h.begin(params=params)
        assert not saved["valid"] and h.conn._inflight[rid] is old_task
        assert h.plugin._chat_settings_pool["accounts"] == {h.account.id}
        release.set()
        first = await h.wait(rid)
        if "result" in first: assert metadata(first)["can_clear"] is False
        await h.wait(second)
        assert not h.native.deletes
        await h.close()
    run(case())


@pytest.mark.parametrize("phase", ["before_read", "held_read", "held_result", "human_wait", "preflight", "positive_round"])
@pytest.mark.parametrize("timer_delayed", [False, True])
def test_original_raw_N0_plus60_is_never_renewed_by_read_final_or_offset(phase, timer_delayed, monkeypatch):
    async def case():
        h = await Harness.create()
        clock = [1000.0]
        for module in (clear, boundary, chat_flags, pairs): monkeypatch.setattr(module, "monotonic", lambda: clock[0])
        if phase in ("preflight", "positive_round", "human_wait"):
            await h.call()
        original = h.account.data.get("clear_history_authority")
        entered, release = asyncio.Event(), asyncio.Event()
        held = False
        target = SELF if phase in ("before_read", "preflight") else DELETE if phase == "positive_round" else DIALOG
        async def hold(request):
            nonlocal held
            if type(request) is target and not held:
                held = True
                entered.set()
                await release.wait()
        if phase == "human_wait":
            clock[0] = 1060.0
            if not timer_delayed: clear.expire(original)
            result = await h.call(clear.METHOD)
            assert "error" in result and not h.native.deletes
        elif phase == "held_result":
            # Hold the SDK writer after result construction and task completion.
            await h.conn._wlock.acquire()
            rid = await h.begin()
            for _ in range(30):
                await asyncio.sleep(0)
                original = h.plugin._clear_boundary.reads.get(rid)
                if original and original.get("proof_id"): break
            assert original and original.get("proof_id") and not original.get("published")
            clock[0] = 1060.0
            if not timer_delayed: clear.expire(original)
            h.conn._wlock.release()
            assert metadata(await h.wait(rid))["can_clear"] is False
            assert not h.native.deletes
        else:
            h.native.before = hold
            if phase == "positive_round": h.native.offsets = [2, 0]
            rid = await h.begin(clear.METHOD if phase in ("preflight", "positive_round") else clear.READ)
            await entered.wait()
            original = original or h.plugin._clear_boundary.reads[rid]
            assert original["started"] == 1000.0 and original["expires"] == 1060.0
            clock[0] = 1060.0
            if not timer_delayed: clear.expire(original)
            # Actual sender future, lane, native4 task and lock are retained.
            assert h.plugin._chat_settings_pool["accounts"] == {h.account.id}
            assert h.account.data["sync_lock"].locked()
            assert not h.sent_states[-1].future.done() and rid not in h.responses
            release.set()
            result = await h.wait(rid)
            if phase == "positive_round":
                unknown(result)
                assert len(h.native.deletes) == 1
            else:
                assert "error" in result or metadata(result)["can_clear"] is False
                assert not h.native.deletes
        assert original["expires"] == 1060.0
        assert not h.plugin._chat_settings_pool["accounts"]
        await h.close()
    run(case())


@pytest.mark.parametrize("veto", ["cancel", "getter", "sibling", "support", "self", "run"])
def test_between_positive_offsets_original_cancellation_generation_or_support_loss_forbids_next_round(veto):
    async def case():
        h = await Harness.create()
        await h.call()
        h.native.offsets = [2, 0]
        original = h.account.data["clear_history_authority"]
        def stop(n):
            if veto == "cancel": original["parent"]._cancel.set()
            elif veto == "getter": clear.revoke(h.plugin, h.account.id)
            elif veto == "sibling": h.plugin._clear_boundary.dispatch  # raw sibling tested below
            elif veto == "support": h.plugin.capabilities["chat.clear"] = False
            elif veto == "self": h.account.data["chat_settings_self_key"] = (100, 2)
            elif veto == "run": h.account.data["chat_settings_ready"] = False
        if veto == "sibling":
            async def hold(request):
                if type(request) is DELETE:
                    h.plugin.capabilities["contacts.list"] = False
                    await h.conn._dispatch(encode_frame({"jsonrpc": "2.0", "id": 800, "method": "contacts.list", "params": {"account_id": h.account.id}}))
            h.native.before = hold
        else:
            h.native.after_round = stop
        unknown(await h.call(clear.METHOD))
        assert len(h.native.deletes) == 1
        assert next(iter(h.account.data["clear_history_receipts"].values()))["status"] == "unknown"
        await h.close()
    run(case())


@pytest.mark.parametrize("variant", ["duplicate", "duplicate_method", "truncated", "invalid_utf8", "float", "create", "photo", "join", "no_method"])
@pytest.mark.parametrize("phase", ["read", "preflight", "delete", "retained_read"])
def test_raw_id_candidates_and_late_retained_read_collisions_revoke_without_replacing_actual_owner(variant, phase):
    async def case():
        h = await Harness.create()
        if phase != "read": await h.call()
        original_read = copy.deepcopy(h.review_tuple)
        entered, release = asyncio.Event(), asyncio.Event()
        target = DIALOG if phase == "read" else DELETE if phase in ("delete", "retained_read") else SELF
        held = False
        async def hold(request):
            nonlocal held
            if type(request) is target and not held:
                held = True
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin(clear.READ if phase == "read" else clear.METHOD)
        await entered.wait()
        original_entry = h.conn._inflight[rid]
        original_jobs = frozenset(h.plugin._chat_settings_pool["tasks"])
        actual = h.sent_states[-1].future
        collision_id = original_read["read_id"] if phase == "retained_read" else rid
        method = creation.PREVIEW if variant == "create" else "group.preview_photo" if variant == "photo" else joining.METHOD if variant == "join" else "ping"
        raw = json.dumps({"jsonrpc": "2.0", "id": float(collision_id) if variant == "float" else collision_id,
            "method": method, "params": {"account_id": "foreign"}})
        if variant == "duplicate": raw = raw.replace('"id":', '"id":999, "id":')
        elif variant == "duplicate_method": raw = raw.replace('"method":', '"method":null, "method":')
        elif variant == "truncated": raw = '{"id":%d,"method":null,"params":{' % collision_id
        elif variant == "invalid_utf8": raw = ('{"id":%d,"params":"' % collision_id).encode() + b'\xff"}'
        elif variant == "no_method": raw = '{"id":%d}' % collision_id
        await h.conn._dispatch(raw if type(raw) is bytes else raw.encode())
        assert h.conn._inflight[rid] is original_entry and not actual.done()
        assert frozenset(h.plugin._chat_settings_pool["tasks"]) == original_jobs
        assert h.plugin._chat_settings_pool["accounts"] == {h.account.id} and h.account.data["sync_lock"].locked()
        assert rid not in h.responses
        release.set()
        result = await h.wait(rid)
        if phase in ("delete", "retained_read"):
            unknown(result)
            assert len(h.native.deletes) == 1
        else:
            assert "error" in result or metadata(result)["can_clear"] is False
            assert not h.native.deletes
        assert not h.plugin._chat_settings_pool["accounts"]
        await h.close()
    run(case())


def test_original_timer_cleanup_needs_no_next_request_and_never_evicts_unknown_receipt():
    async def case():
        h = await Harness.create()
        await h.call()
        saved = h.account.data["clear_history_authority"]
        assert saved["timer"] is not None
        saved["timer"]._callback(*saved["timer"]._args)
        assert not saved["valid"] and "timer" not in saved
        assert h.account.data.get("clear_history_authority") is None
        await h.call()
        h.native.offsets = [2, 2]
        unknown(await h.call(clear.METHOD))
        receipt = next(iter(h.account.data["clear_history_receipts"].values()))
        clear.invalidate(h.account)
        pairs.proof_count(h.plugin)
        assert receipt in h.account.data["clear_history_receipts"].values() and receipt["status"] == "unknown"
        await h.close()
    run(case())


def test_shared64_twelfth_family_and_native4_account_lane_are_real_shared_resources():
    async def case():
        h = await Harness.create()
        assert len(pairs.FAMILIES) == 17 and "folder_rules_view" in pairs.FAMILIES and "pinned_order_view" in pairs.FAMILIES and "chat_leave_view" in pairs.FAMILIES and clear.FAMILY in pairs.FAMILIES and pairs.FAMILIES[-5:] == ("profile_update_view", "chat_leave_view", "pinned_order_view", "folder_rules_view", "sign_out_view")
        held = {str(i): {"status": "unknown", "expires": None} for i in range(64)}
        h.account.data["group_join_receipts"] = held
        result = await h.call()
        assert "clear_history" not in result["result"]["conversation"]["ext"]["telegram"] or not metadata(result)["can_clear"]
        assert len(held) == 64 and not h.native.deletes
        h.account.data["group_join_receipts"] = {}
        await h.call()
        pool = h.plugin._chat_settings_pool
        pool["accounts"].update(("foreign1", "foreign2", "foreign3", "foreign4"))
        before = len(h.native.calls)
        assert "error" in await h.call(clear.METHOD)
        assert len(h.native.calls) == before
        pool["accounts"].clear()
        await h.close()
    run(case())


@pytest.mark.parametrize("phase", ["read", "preflight", "delete"])
def test_lost_sdk_caller_retains_actual_sender_lane_sync_lock_and_pending_receipt_until_settlement(phase):
    async def case():
        h = await Harness.create()
        if phase != "read": await h.call()
        entered, release = asyncio.Event(), asyncio.Event()
        target = DIALOG if phase == "read" else SELF if phase == "preflight" else DELETE
        async def hold(request):
            if type(request) is target:
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin(clear.READ if phase == "read" else clear.METHOD)
        await entered.wait()
        task, ctx = h.conn._inflight[rid]
        actual = h.sent_states[-1].future
        jobs = frozenset(h.plugin._chat_settings_pool["tasks"])
        await h.conn._dispatch(encode_frame({"jsonrpc": "2.0", "method": "$/cancelRequest", "params": {"id": rid}}))
        for _ in range(3): await asyncio.sleep(0)
        assert ctx.cancelled and not task.done() and not actual.done() and not actual.cancelled()
        assert rid not in h.responses and h.account.data["sync_lock"].locked()
        assert h.plugin._chat_settings_pool["accounts"] == {h.account.id}
        assert frozenset(h.plugin._chat_settings_pool["tasks"]) == jobs
        if phase != "read": assert next(iter(h.account.data["clear_history_receipts"].values()))["status"] == "pending"
        release.set()
        result = await h.wait(rid)
        if phase == "delete": unknown(result)
        else: assert "error" in result
        assert all(state.future.done() for state in h.sent_states)
        assert not h.plugin._chat_settings_pool["accounts"]
        await h.close()
    run(case())


@pytest.mark.parametrize("replace_handles", [False, True])
def test_original_receive_disconnect_retains_all_actual_workers_through_cleanup_and_ignores_replacement_handles(replace_handles):
    async def case():
        from telethon.errors import InvalidBufferError
        import struct
        h = await Harness.create()
        await h.call()
        entered, release_body = asyncio.Event(), asyncio.Event()
        cleanup_entered, release_cleanup = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is DELETE:
                entered.set()
                await release_body.wait()
        async def cleanup():
            cleanup_entered.set()
            await release_cleanup.wait()
        h.native.before, h.cleanup_hook = hold, cleanup
        rid = await h.begin(clear.METHOD)
        await entered.wait()
        original = h.conn._inflight[rid]
        state, loops = h.sent_states[-1], h.transport_tasks
        jobs = frozenset(h.plugin._chat_settings_pool["tasks"])
        error = InvalidBufferError(struct.pack("<i", -429))
        h.local_connection.incoming.put_nowait(error)
        await cleanup_entered.wait()
        assert state.future.done() and state.future.exception() is error
        assert not loops[0].done() and not loops[1].done()
        replacements = ()
        if replace_handles:
            from group_create_native import Connection
            replacement = Connection(h)
            h.sender._connection = replacement
            h.sender._user_connected = True
            async def idle(): await asyncio.get_running_loop().create_future()
            replacements = h.spawn(idle()), h.spawn(h.sender._recv_loop())
            h.sender._send_loop_handle, h.sender._recv_loop_handle = replacements
        for _ in range(4): await asyncio.sleep(0)
        assert h.conn._inflight[rid] is original and rid not in h.responses
        assert frozenset(h.plugin._chat_settings_pool["tasks"]) == jobs
        assert h.plugin._chat_settings_pool["accounts"] == {h.account.id} and h.account.data["sync_lock"].locked()
        assert next(iter(h.account.data["clear_history_receipts"].values()))["status"] == "pending"
        release_cleanup.set()
        unknown(await h.wait(rid))
        assert all(task.done() for task in loops)
        if replacements:
            assert all(not task.done() for task in replacements)
            for task in replacements: task.cancel()
            await asyncio.gather(*replacements, return_exceptions=True)
            await replacement.disconnect()
        assert not h.plugin._chat_settings_pool["accounts"]
        assert next(iter(h.account.data["clear_history_receipts"].values()))["status"] == "unknown"
        await h.close()
    run(case())


def test_cancelled_original_raw_completion_channel_and_bare_EOF_cannot_release_work_before_owned_process_exit():
    # Deliberately uses a synthetic child process: there is no replacement future
    # or cancellation shortcut that can settle a lost original sender channel.
    async def case():
        h = await Harness.create()
        await h.call()
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is DELETE:
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin(clear.METHOD)
        await entered.wait()
        original = h.conn._inflight[rid]
        h.sent_states[-1].future.cancel()
        h.conn._done_reading = True
        for _ in range(3): await asyncio.sleep(0)
        release.set()
        for _ in range(3): await asyncio.sleep(0)
        assert h.conn._inflight[rid] is original and rid not in h.responses
        assert h.account.data["sync_lock"].locked() and h.plugin._chat_settings_pool["accounts"] == {h.account.id}
        assert next(iter(h.account.data["clear_history_receipts"].values()))["status"] == "pending"
    run(case())


def test_zero_offset_result_held_at_sdk_writer_cannot_renew_original_deadline_or_publish_success(monkeypatch):
    async def case():
        h = await Harness.create()
        clock = [1000.0]
        for module in (clear, boundary, chat_flags, pairs): monkeypatch.setattr(module, "monotonic", lambda: clock[0])
        await h.call()
        saved = h.account.data["clear_history_authority"]
        await h.conn._wlock.acquire()
        rid = await h.begin(clear.METHOD)
        for _ in range(40):
            await asyncio.sleep(0)
            if saved.get("receipt", {}).get("status") == "acknowledged": break
        assert len(h.native.deletes) == 1 and saved["receipt"]["status"] == "acknowledged"
        clock[0] = 1060.0
        h.conn._wlock.release()
        unknown(await h.wait(rid))
        assert saved["receipt"]["status"] == "unknown" and saved["receipt"]["expires"] is None
        assert len(h.native.deletes) == 1
        await h.close()
    run(case())


def test_unknown_clear_receipt_retains_combined64_charge_after_original_account_replacement():
    async def case():
        h = await Harness.create()
        await h.call()
        h.native.offsets = [2, 2]
        unknown(await h.call(clear.METHOD))
        original = h.account
        receipt = next(iter(original.data["clear_history_receipts"].values()))
        before = pairs.proof_count(h.plugin)
        h.plugin.accounts[original.id] = SimpleNamespace(id=original.id, data={})
        assert pairs.proof_count(h.plugin) == before
        assert receipt in h.plugin._clear_receipts.values()
        assert not any(key in receipt for key in ("admission", "snapshot", "owner", "self_key", "hash", "error"))
        h.plugin.accounts[original.id] = original
        await h.close()
    run(case())


@pytest.mark.parametrize("kind,target", [("dm", NOTIFY), ("basicGroup", FULL), ("dm", SELF)])
@pytest.mark.parametrize("loss", ["deadline", "cancel", "eof"])
def test_every_original_getter_support_read_retains_real_sender_and_all_charges_until_receive(kind, target, loss, monkeypatch):
    async def case():
        h = await Harness.create(kind)
        clock = [1000.0]
        for module in (clear, boundary, chat_flags, pairs):
            monkeypatch.setattr(module, "monotonic", lambda: clock[0])
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is target:
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin()
        await entered.wait()
        saved = h.plugin._clear_boundary.reads[rid]
        original = h.conn._inflight[rid]
        task, ctx = original
        state = h.sent_states[-1]
        jobs = frozenset(h.plugin._chat_settings_pool["tasks"])
        owned = frozenset(h.account.data["chat_settings_tasks"])
        if target is not SELF:
            assert any(type(row) is DIALOG for row in h.native.calls)
        assert type(state.request) is target and not h.native.ordinary_calls
        if loss == "cancel":
            await h.conn._dispatch(encode_frame({"jsonrpc": "2.0", "method": "$/cancelRequest", "params": {"id": rid}}))
        elif loss == "eof":
            h.conn._done_reading = True
            task.cancel()
        clock[0] = saved["started"] + 60
        clear.expire(saved)
        for _ in range(4): await asyncio.sleep(0)
        assert not saved["valid"] and saved["proof_id"] is None and not saved.get("published")
        assert h.conn._inflight[rid] is original and not task.done()
        assert not state.future.done() and not state.future.cancelled()
        assert h.account.data["sync_lock"].locked()
        assert h.plugin._chat_settings_pool["accounts"] == {h.account.id}
        assert frozenset(h.plugin._chat_settings_pool["tasks"]) == jobs
        assert frozenset(h.account.data["chat_settings_tasks"]) == owned
        assert all(not worker.done() for worker in h.transport_tasks)
        assert rid not in h.responses and not h.native.deletes
        # A fresh same-account request cannot obtain another native4/account job
        # while this ORIGINAL auxiliary RequestState is still held.
        if loss != "eof":
            count = len(h.sent_states)
            blocked = await h.call(params=h.intent())
            assert "error" in blocked and len(h.sent_states) == count
            assert frozenset(h.plugin._chat_settings_pool["tasks"]) == jobs
        release.set()
        await asyncio.gather(task, return_exceptions=True)
        if loss != "eof": assert "error" in h.responses[rid]
        else: assert rid not in h.responses or "error" in h.responses[rid]
        for _ in range(3): await asyncio.sleep(0)
        assert state.future.done() and not state.future.cancelled()
        assert not saved.get("published") and saved["proof_id"] is None
        assert not h.plugin._chat_settings_pool["accounts"]
        assert not h.account.data["chat_settings_tasks"] and not h.account.data["sync_lock"].locked()
        assert not h.native.ordinary_calls and not h.native.deletes
        await h.close()
    run(case())


def test_original_uncached_numeric_resolution_uses_same_owned_raw_sender(monkeypatch):
    async def case():
        from telethon._updates.entitycache import EntityCache
        h = await Harness.create()
        h.client._mb_entity_cache = EntityCache()
        # The inherited session only has close; model its synchronous cache miss.
        h.client.session.get_input_entity = Mock(side_effect=ValueError())
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is SELF and request.id != [tl.InputUserSelf()]:
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin()
        await entered.wait()
        saved = h.plugin._clear_boundary.reads[rid]
        actual = h.sent_states[-1].future
        clear.expire(saved)
        saved["read_guard"].state["cancelled"] = True
        h.conn._inflight[rid][0].cancel()
        for _ in range(4): await asyncio.sleep(0)
        assert not actual.done() and h.account.data["sync_lock"].locked()
        assert h.plugin._chat_settings_pool["accounts"] == {h.account.id}
        release.set()
        assert "error" in await h.wait(rid)
        assert not saved.get("published") and saved["proof_id"] is None
        h.client.get_input_entity.assert_not_awaited()
        assert not h.native.ordinary_calls
        await h.close()
    run(case())


@pytest.mark.parametrize("kind,target", [("dm", NOTIFY), ("basicGroup", FULL)])
@pytest.mark.parametrize("completion", ["cancelled", "local_result", "local_exception"])
def test_lost_auxiliary_completion_never_releases_original_owner_on_deadline_or_EOF(kind, target, completion, monkeypatch):
    # Cancelled completion has no settlement channel: only this owned child's
    # exit can end it. Other local completions must drain the actual workers.
    async def case():
        from telegram_plugin import raw_transport
        h = await Harness.create(kind)
        clock = [1000.0]
        for module in (clear, boundary, chat_flags, pairs):
            monkeypatch.setattr(module, "monotonic", lambda: clock[0])
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is target:
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin()
        await entered.wait()
        saved = h.plugin._clear_boundary.reads[rid]
        original = h.conn._inflight[rid]
        state = h.sent_states[-1]
        jobs = frozenset(h.plugin._chat_settings_pool["tasks"])
        # Expire the original admitted clock, not a replacement/fresh deadline.
        clock[0] = saved["started"] + 60
        clear.expire(saved)
        h.conn._done_reading = True
        if completion == "cancelled": state.future.cancel()
        elif completion == "local_result": state.future.set_result(raw_transport.Received(object()))
        else: state.future.set_exception(OSError("Synthetic lost completion"))
        original[0].cancel()
        for _ in range(4): await asyncio.sleep(0)
        release.set()
        for _ in range(5): await asyncio.sleep(0)
        assert h.conn._inflight[rid] is original and rid not in h.responses
        assert h.account.data["sync_lock"].locked()
        assert h.plugin._chat_settings_pool["accounts"] == {h.account.id}
        assert frozenset(h.plugin._chat_settings_pool["tasks"]) == jobs
        assert h.account.data["chat_settings_tasks"] == set(jobs)
        assert not saved.get("published") and saved["proof_id"] is None and not h.native.deletes
        if completion != "cancelled":
            for worker in h.transport_tasks: worker.cancel()
            await asyncio.gather(*h.transport_tasks, return_exceptions=True)
            await asyncio.gather(original[0], return_exceptions=True)
            assert not h.plugin._chat_settings_pool["accounts"]
            assert not h.account.data["sync_lock"].locked()
    run(case())
