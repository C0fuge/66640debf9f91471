"""ADR0071 actual SDK/raw receive regressions; SOURCE ONLY until Actions."""
import asyncio
import copy
import json
import struct
from dataclasses import replace
from time import monotonic
from types import SimpleNamespace

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.transport import encode_frame
from telethon import functions, types as tl
from clear_history_native import Harness, SELF, DIALOG, DELETE, NOTIFY, FULL
from telegram_plugin import clear_history as clear, clear_history_boundary as boundary, chat_flags
from telegram_plugin import group_member_invite as pairs, group_create as creation, group_join as joining
from group_metadata_native import codec
from stub import NOW


def run(coro):
    asyncio.run(asyncio.wait_for(coro, 12))


def metadata(msg):
    return msg["result"]["conversation"]["ext"]["telegram"]["clear_history"]


def unknown(msg):
    assert "result" not in msg
    assert msg["error"]["data"]["outcome"] == "unknown"
    assert msg["error"]["data"]["retry_safe"] is False


@pytest.mark.parametrize("kind", ["dm", "basicGroup"])
@pytest.mark.parametrize("offsets", [[0], [7, 3, 1, 0], list(range(127, -1, -1))])
def test_original_tuple_exact_finite_bytes_and_genuine_decreasing_completion(kind, offsets):
    async def case():
        h = await Harness.create(kind)
        n = h.native
        view = await h.call()
        original = copy.deepcopy(h.review_tuple)
        meta = metadata(view)
        assert meta == {"version": 1, "can_clear": True, "kind": kind, "boundary_id": "31",
            "peer_label": "Chosen Contact" if kind == "dm" else n.title, **original}
        assert meta["read_id"] == view["id"] and len(meta["proof_id"]) == 64
        assert sum(type(r) is DIALOG for r in n.calls) == 1 and not n.deletes
        saved = h.account.data["clear_history_authority"]
        assert saved is h.account.data["chat_settings_work"][clear.FAMILY]
        assert saved["published"] and saved["expires"] == saved["started"] + 60
        assert saved["owner"].get("create_owner") is None and saved["owner"].get("join_owner") is None
        n.offsets = offsets[:]
        result = await h.call(clear.METHOD)
        assert result["result"] == {"clear_history": {"version": 1, **original}}
        assert len(n.deletes) == len(offsets) and len(set(n.raw_deletes)) == 1
        peer_bytes = bytes(n.target())
        expected = struct.pack("<II", 0xb08f922a, 1) + peer_bytes + struct.pack("<i", 31)
        assert n.raw_deletes == [expected] * len(offsets)
        assert all(type(codec(request)) is DELETE for request in n.deletes)
        assert sum(type(r) is DIALOG for r in n.calls) == 2
        assert all(type(r) in (SELF, DIALOG, DELETE, NOTIFY, FULL) for r in n.calls)
        assert sum(type(r) is NOTIFY for r in n.calls) == 1
        assert sum(type(r) is FULL for r in n.calls) == (kind == "basicGroup")
        assert not n.ordinary_calls
        h.client.get_me.assert_not_awaited()
        h.client.get_input_entity.assert_not_awaited()
        assert h.sender._updates_queue.empty()
        h.account.conversations_upsert.assert_not_awaited()
        assert not h.plugin._chat_settings_pool["accounts"] and not h.account.data["sync_lock"].locked()
        assert next(iter(h.account.data["clear_history_receipts"].values()))["status"] == "acknowledged"
        assert "error" in await h.call(clear.METHOD)
        assert len(n.deletes) == len(offsets)
        await h.close()
    run(case())


@pytest.mark.parametrize("change", ["B", "self", "hash", "label", "bot", "support", "min", "deleted", "special", "peer", "missing_top", "duplicate_top", "empty_top", "bad_top", "huge_top", "unsafe_label", "duplicate_user", "foreign_message", "partial_user", "unknown_flags", "oversized", "aux_self", "aux_foreign_self", "too_many_users"])
def test_unsupported_or_contradictory_read_never_issues_destructive_authority(change):
    async def case():
        h = await Harness.create()
        n = h.native
        def changed(result):
            user = result.users[0]
            if change == "B": result.dialogs[0].top_message = 32
            elif change == "self": user.is_self = True
            elif change == "hash": user.access_hash += 1
            elif change == "label": user.first_name = user.last_name = ""
            elif change in ("bot", "support", "min", "deleted"): setattr(user, change, True)
            elif change == "special":
                user.id = 777000
                result.dialogs[0].peer = result.messages[0].peer_id = tl.PeerUser(777000)
            elif change == "peer": result.dialogs[0].peer = tl.PeerUser(18)
            elif change == "missing_top": result.messages = []
            elif change == "duplicate_top": result.messages.append(copy.deepcopy(result.messages[0]))
            elif change == "empty_top": result.messages = [tl.MessageEmpty(31, tl.PeerUser(17))]
            elif change == "bad_top": result.dialogs[0].top_message = 0
            elif change == "huge_top": result.dialogs[0].top_message = 2147483647; result.messages[0].id = 31
            elif change == "unsafe_label": user.first_name = "unsafe\u2066label"
            elif change == "duplicate_user": result.users.append(copy.deepcopy(user))
            elif change == "foreign_message": result.messages[0].peer_id = tl.PeerUser(18)
            elif change == "partial_user": result.users[0] = tl.UserEmpty(17)
            elif change == "oversized": result.messages[0].message = "x" * (1024 * 1024)
            elif change == "aux_self": result.users.append(tl.User(100, is_self=True, access_hash=2, first_name="Changed"))
            elif change == "aux_foreign_self": result.users.append(tl.User(101, is_self=True, access_hash=1, first_name="Foreign"))
            elif change == "too_many_users": result.users.extend(tl.UserEmpty(1000 + i) for i in range(256))
            if change == "unknown_flags":
                raw = bytearray(bytes(result))
                # PeerDialogs, vectors, Dialog constructor; flip an unknown bit
                # directly in its genuine received flags (not a synthetic DTO).
                offset = bytes(result).find(struct.pack("<I", tl.Dialog.CONSTRUCTOR_ID)) + 4
                flags, = struct.unpack_from("<I", raw, offset)
                struct.pack_into("<I", raw, offset, flags | (1 << 30))
                return bytes(raw)
            return result
        n.dialog_hook = changed
        result = await h.call()
        if "result" in result:
            assert metadata(result) == clear.unavailable_metadata()
        assert h.account.data["chat_settings_work"].get(clear.FAMILY) is None
        h.review_tuple = {"proof_id": "a" * 64, "read_id": result["id"], "boundary_id": "31"}
        assert "error" in await h.call(clear.METHOD)
        assert not n.deletes
        await h.close()
    run(case())


@pytest.mark.parametrize("kind", ["supergroup", "forum"])
def test_all_channels_remain_ordinary_readonly_observations_without_clear_proofs(kind):
    async def case():
        h = await Harness.create(kind)
        result = await h.call()
        assert metadata(result) == clear.unavailable_metadata()
        assert not h.native.deletes
        await h.close()
    run(case())


@pytest.mark.parametrize("field,value", [("left", True), ("deactivated", True), ("migrated_to", tl.InputChannel(90, 1))])
def test_basic_group_requires_active_joined_unmigrated_exact_chat(field, value):
    async def case():
        h = await Harness.create("basicGroup")
        original = h.native.entity
        def entity():
            row = original()
            setattr(row, field, value)
            return row
        h.native.entity = entity
        result = await h.call()
        assert metadata(result) == clear.unavailable_metadata()
        assert not h.native.deletes
        await h.close()
    run(case())


@pytest.mark.parametrize("change", ["B", "self", "target_hash", "label", "self_hash", "run", "self_key", "sender", "lock", "request_retries", "connection_retries", "auto_reconnect", "flood", "capability", "method", "account", "work", "read_owner", "proof_clone"])
def test_fresh_original_owner_target_and_B_match_required_before_first_delete(change):
    async def case():
        h = await Harness.create()
        await h.call()
        n = h.native
        saved = h.account.data["clear_history_authority"]
        if change == "B": n.boundary += 1
        elif change == "self": n.own.id += 1
        elif change == "target_hash": n.user.access_hash += 1
        elif change == "label": n.user.first_name = "Changed"
        elif change == "self_hash": n.own.access_hash += 1
        elif change == "run": h.account.data["chat_settings_ready"] = False
        elif change == "self_key": h.account.data["chat_settings_self_key"] = (100, 2)
        elif change == "sender": h.client._sender = copy.copy(h.sender)
        elif change == "lock": h.account.data["sync_lock"] = asyncio.Lock()
        elif change == "request_retries": h.client._request_retries = 1
        elif change == "connection_retries": h.client._connection_retries = 1
        elif change == "auto_reconnect": h.client._auto_reconnect = True
        elif change == "flood": h.client.flood_sleep_threshold = 1
        elif change == "capability": h.plugin.capabilities["chat.clear"] = {"revoke": False, "review_profile": True}
        elif change == "method": h.plugin._handlers[clear.METHOD] = "chats_get"
        elif change == "account": h.plugin.accounts[h.account.id] = copy.copy(h.account)
        elif change == "work": h.account.data["chat_settings_work"] = dict(h.account.data["chat_settings_work"])
        elif change == "read_owner": saved["read_ctx"] = copy.copy(saved["read_ctx"])
        elif change == "proof_clone": h.account.data["clear_history_authority"] = dict(saved)
        result = await h.call(clear.METHOD)
        assert "error" in result and not n.deletes
        await h.close()
    run(case())


@pytest.mark.parametrize("variant", ["missing_revoke", "null_revoke", "true_revoke", "topic", "missing_topic", "extra", "missing_review", "null_review", "wrong_proof", "wrong_read", "wrong_boundary", "bool_read", "local_id", "leading_zero", "uppercase", "extra_review", "duplicate_revoke", "duplicate_review", "duplicate_proof", "duplicate_account", "duplicate_params"])
def test_closed_original_final_profile_rejects_every_override_and_duplicate_before_remote_work(variant):
    async def case():
        h = await Harness.create()
        await h.call()
        p = h.intent(clear.METHOD)
        if variant == "missing_revoke": p.pop("revoke")
        elif variant == "null_revoke": p["revoke"] = None
        elif variant == "true_revoke": p["revoke"] = True
        elif variant == "topic": p["topic_id"] = "1"
        elif variant == "missing_topic": p.pop("topic_id")
        elif variant == "extra": p["force"] = True
        elif variant == "missing_review": p.pop("review")
        elif variant == "null_review": p["review"] = None
        elif variant == "wrong_proof": p["review"]["proof_id"] = "a" * 64
        elif variant == "wrong_read": p["review"]["read_id"] += 1
        elif variant == "wrong_boundary": p["review"]["boundary_id"] = "32"
        elif variant == "bool_read": p["review"]["read_id"] = True
        elif variant == "local_id": p["chat_id"] = "local-17"
        elif variant == "leading_zero": p["review"]["boundary_id"] = "031"
        elif variant == "uppercase": p["review"]["proof_id"] = "A" * 64
        elif variant == "extra_review": p["review"]["revoke"] = False
        raw = json.dumps({"jsonrpc": "2.0", "id": h.next_id, "method": clear.METHOD, "params": p})
        if variant == "duplicate_revoke": raw = raw.replace('"revoke": false', '"revoke": false, "revoke": false')
        elif variant == "duplicate_review": raw = raw[:-2] + ', "review":' + json.dumps(p["review"]) + '}}'
        elif variant == "duplicate_proof": raw = raw.replace('"proof_id":', '"proof_id":"' + 'b' * 64 + '", "proof_id":')
        elif variant == "duplicate_account": raw = raw.replace('"account_id":', '"account_id":"other", "account_id":')
        elif variant == "duplicate_params": raw = raw[:-1] + ', "params":' + json.dumps(p) + '}'
        before = len(h.native.calls)
        result = await h.wait(await h.begin(clear.METHOD, raw=raw.encode()))
        assert "error" in result and len(h.native.calls) == before and not h.native.deletes
        await h.close()
    run(case())


@pytest.mark.parametrize("offsets", [[7, 7], [7, 8], [1] * 130, list(range(129, 0, -1))])
def test_nondecreasing_or_exhausted_continuation_is_unknown_and_never_uses_offset_as_max(offsets):
    async def case():
        h = await Harness.create()
        await h.call()
        h.native.offsets = offsets[:]
        unknown(await h.call(clear.METHOD))
        expected = min(len(offsets), 128) if len(set(offsets)) == len(offsets) else 2
        assert len(h.native.deletes) == expected
        assert len(set(h.native.raw_deletes)) == 1 and all(r.max_id == 31 for r in h.native.deletes)
        receipt = next(iter(h.account.data["clear_history_receipts"].values()))
        assert receipt["status"] == "unknown" and receipt["expires"] is None
        await h.close()
    run(case())


@pytest.mark.parametrize("reply", ["wrong_constructor", "negative_pts", "negative_count", "negative_offset", "trailing", "bare_empty", "refusal_after_positive"])
def test_only_genuine_exact_nonnegative_affected_history_can_continue_or_acknowledge(reply):
    async def case():
        h = await Harness.create()
        await h.call()
        def changed(value):
            if reply == "wrong_constructor": return tl.messages.AffectedMessages(1, 1)
            if reply == "negative_pts": value.pts = -1
            elif reply == "negative_count": value.pts_count = -1
            elif reply == "negative_offset": value.offset = -1
            elif reply == "trailing": return bytes(value) + b"\x00\x00\x00\x00"
            elif reply == "bare_empty": return b"{}"
            return value
        h.native.reply_hook = changed
        if reply == "refusal_after_positive":
            h.native.offsets = [2, 0]
            h.native.after_round = lambda n: setattr(n, "reject", (400, "PEER_ID_INVALID"))
        unknown(await h.call(clear.METHOD))
        assert len(h.native.deletes) == (2 if reply == "refusal_after_positive" else 1)
        assert next(iter(h.account.data["clear_history_receipts"].values()))["status"] == "unknown"
        await h.close()
    run(case())


def test_proof_fields_are_stripped_only_at_explicit_ordinary_persistence_seam():
    conv = dto.Conversation(id="17", kind="dm", ext={"other": {"kept": 1}, "telegram": {
        "chat_settings": {"can_set_mute": True}, "clear_history": {"proof_id": "a" * 64, "read_id": 9}}})
    result = clear.strip_metadata(conv)
    assert result.ext == {"other": {"kept": 1}, "telegram": {"chat_settings": {"can_set_mute": True}}}
    assert "clear_history" in conv.ext["telegram"]


def test_exact_service_top_message_is_a_boundary_witness_without_history_scan():
    async def case():
        h = await Harness.create("basicGroup")
        def service(result):
            result.messages = [tl.MessageService(id=31, peer_id=tl.PeerChat(81), date=NOW,
                action=tl.MessageActionChatCreate(h.native.title, [17]), from_id=tl.PeerUser(100), out=True)]
            return result
        h.native.dialog_hook = service
        assert metadata(await h.call())["can_clear"] is True
        assert (await h.call(clear.METHOD))["result"]["clear_history"]["boundary_id"] == "31"
        assert len(h.native.deletes) == 1
        await h.close()
    run(case())


@pytest.mark.parametrize("value", [True, {}, {"revoke": False}, {"revoke": False, "review_profile": True}, {"revoke": False, "review_profile": 1, "extra": 1}, {"revoke": True, "review_profile": 1}])
def test_truthy_old_or_inexact_capability_cannot_authorize_profile(value):
    async def case():
        h = await Harness.create()
        await h.call()
        h.plugin.capabilities["chat.clear"] = value
        assert clear.supported(h.plugin) is False
        assert "error" in await h.call(clear.METHOD)
        assert not h.native.deletes
        await h.close()
    run(case())
