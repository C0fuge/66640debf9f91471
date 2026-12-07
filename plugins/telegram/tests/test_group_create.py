"""ADR0069 synthetic regressions; execution belongs to the combined cloud gate."""
import asyncio
import copy
import hashlib
import inspect
import json
import struct
from dataclasses import replace
from time import monotonic
from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.group_create import match_refusal_response
from contact_hub_sdk.transport import encode_frame
from telethon import TelegramClient, functions, types as tl
from telethon.sessions import MemorySession

from group_create_native import Harness, CREATE, SELF, USER, TTL, FULL, DIALOG
from group_metadata_native import codec
from stub import NOW
from telegram_plugin import chat_flags, group_create as create, group_create_wire as wire, raw_transport
from telegram_plugin import group_member_invite as pairs, group_photo_upload, group_photo_upload_wire


def run(coro):
    asyncio.run(asyncio.wait_for(coro, 12))


def unknown(msg):
    assert "result" not in msg
    data = msg["error"]["data"]
    assert data["outcome"] == "unknown" and data["retry_safe"] is False and "group_create" not in data


def refused(msg, basis):
    parsed = match_refusal_response(msg, create.REFUSAL_MESSAGE)
    assert parsed is not None and parsed.error.data.group_create.basis == basis
    assert set(msg["error"]["data"]) == {"code", "group_create"}


def test_pinned_transport_reader_hash_matches_runtime_source_extraction():
    # Class source includes trailing indented comments beyond AST end_lineno.
    source = inspect.getsource(raw_transport.BinaryReader)
    assert hashlib.sha256(source.encode()).hexdigest() == raw_transport._READER_SHA
    assert raw_transport.pinned() and wire.pinned()


def test_real_initialize_loads_package_manifest_from_unrelated_working_directory(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    assert not (tmp_path / "plugin.json").exists()
    async def case():
        h = await Harness.create()
        assert h.plugin.manifest.id == "telegram"
        assert h.plugin.manifest.api_version == h.plugin.api_version == "1.17.0"
        assert h.plugin.version == h.plugin.manifest.version
        negotiated = h.plugin._create_initialize
        assert negotiated[0] is h.plugin.init_params and negotiated[6] is h.plugin.manifest
        assert h.plugin.capabilities["group.create"] is True
        assert h.plugin.capabilities["group.create.preview"] is True
        assert (await h.call())["result"]["can_create"] is True
        assert not h.native.creates
        await h.close()
    run(case())


@pytest.mark.parametrize("ttl", [0, 60, 2147483647])
@pytest.mark.parametrize("combined", [False, True])
@pytest.mark.parametrize("with_creator", [False, True])
def test_original_pure_preview_one_real_raw_create_and_fresh_full_two_person_confirmation(ttl, combined, with_creator):
    async def case():
        h = await Harness.create()
        n = h.native
        n.ttl, n.combined, n.with_creator = ttl, combined, with_creator
        view = (await h.call())["result"]
        assert view == {"title": n.title, "user_id": "17", "user_label": "Chosen Contact", "kind": "basicGroup",
            "auto_delete_seconds": ttl, "can_create": True}
        assert [type(r) for r in n.calls] == [SELF, USER, TTL] and not n.creates
        assert not h.account.data["sync_lock"].locked() and not h.plugin._chat_settings_pool["accounts"]
        assert await h.call(create.METHOD) == {"jsonrpc": "2.0", "id": 11, "result": {"chat_id": "-81"}}
        assert len(n.creates) == 1
        raw = next(raw for raw in n.raw_requests if struct.unpack_from("<I", raw)[0] == CREATE.CONSTRUCTOR_ID)
        assert struct.unpack_from("<I", raw, 4)[0] & 1  # int0 explicitly sets the TTL flag
        assert type(codec(CREATE([tl.InputUser(17, 77)], n.title, ttl)).ttl_period) is int
        assert sum(type(r) is FULL for r in n.calls) == 1 and sum(type(r) is DIALOG for r in n.calls) == 1
        assert sum(type(r) is SELF for r in n.calls) == 4
        assert h.account.conversations_upsert.await_count == 0
        assert not h.source_frames and h.sender._updates_queue.empty()
        refused(await h.call(create.METHOD), "not_dispatched")
        assert len(n.creates) == 1
        await h.close()
    run(case())


@pytest.mark.parametrize("patch", [{"kind": None}, {"kind": "channel"}, {"about": None}, {"about": ""},
    {"user_ids": []}, {"user_ids": ["17", "17"]}, {"user_ids": ["17", "18"]}, {"user_ids": [17]},
    {"user_ids": [17.0]}, {"user_ids": [True]}, {"user_ids": ["017"]}, {"user_ids": ["9223372036854775808"]},
    {"ttl_period": 0}, {"photo": None}, {"chat_id": "-81"}, {"title": " "}, {"title": "a\u200e"},
    {"title": "a\u061c"}, {"title": "a\n"}, {"title": "🦊" * 65}, {"title": "\ud800"}])
def test_exact_raw_four_members_before_optional_sdk_decoding(patch):
    async def case():
        h = await Harness.create()
        await h.call()
        p = h.intent(create.METHOD)
        p.update(patch)
        msg = await h.call(create.METHOD, p)
        assert "error" in msg and not h.native.creates
        assert "group_create" not in msg["error"]["data"]  # raw syntax cannot attest actual settlement
        await h.close()
    run(case())


@pytest.mark.parametrize("body", ['"account_id":"a","title":"X","user_ids":["17"],"kind":"group","kind":"group"',
    '"account_id":"a","title":"X","user_ids":["17"],"kind":"group","about":null',
    '"account_id":"a","title":"X","user_ids":["17"]'])
def test_raw_duplicate_and_missing_presence_never_reach_optional_defaults(body):
    async def case():
        h = await Harness.create()
        raw = ('{"jsonrpc":"2.0","id":10,"method":"group.create","params":{' + body + '}}').encode()
        msg = await h.wait(await h.begin(create.METHOD, raw=raw))
        assert "error" in msg and not h.native.calls
        await h.close()
    run(case())


@pytest.mark.parametrize("field,value", [("is_self", True), ("contact", False), ("bot", True), ("deleted", True), ("min", True)])
def test_fresh_contact_classification_never_mints_ineligible_proof(field, value):
    async def case():
        h = await Harness.create()
        setattr(h.native.user, field, value)
        if field == "bot": h.native.user.bot_info_version = 1
        view = (await h.call())["result"]
        assert view["can_create"] is False and view["kind"] is None
        refused(await h.call(create.METHOD), "not_dispatched")
        assert not h.native.creates
        await h.close()
    run(case())


@pytest.mark.parametrize("change", ["self_hash", "contact_hash", "label", "privacy", "ttl", "sender", "client", "lock", "conn", "caps", "methods", "initialize"])
def test_original_interval_and_review_facts_drift_refuses_without_repair(change):
    async def case():
        h = await Harness.create()
        await h.call()
        timer = h.account.data["chat_settings_work"]["create_timer"]
        n = h.native
        if change == "self_hash": n.own.access_hash = 9
        elif change == "contact_hash": n.user.access_hash = 9
        elif change == "label": n.user.first_name = "Different"
        elif change == "privacy": n.full_user.blocked = True
        elif change == "ttl": n.ttl = 60
        elif change == "sender": h.client._sender = object()
        elif change == "client": h.account.data["client"] = object()
        elif change == "lock": h.account.data["sync_lock"] = asyncio.Lock()
        elif change == "conn": h.plugin._conn = object()
        elif change == "caps": h.plugin.capabilities["group.create"] = 1
        elif change == "methods": h.plugin._handlers[create.METHOD] = "group_preview_create"
        elif change == "initialize": h.plugin.init_params = replace(h.plugin.init_params)
        msg = await h.call(create.METHOD)
        assert "error" in msg and not n.creates
        assert h.account.data.get("chat_settings_work", {}).get(create.FAMILY) is None
        if change == "caps":
            assert timer.cancelled()
            h.plugin.capabilities["group.create"] = True
            refused(await h.call(create.METHOD), "not_dispatched")
            assert not n.creates
        # Restore only for fixture cleanup; equal new state cannot revive proof.
        h.client._sender = h.sender
        h.account.data["client"] = h.client
        h.plugin._conn = h.conn
        await h.close()
    run(case())


@pytest.mark.parametrize("denial", ["CHAT_TITLE_EMPTY", "INPUT_USER_DEACTIVATED", "TTL_PERIOD_INVALID", "USERS_TOO_FEW", "USER_RESTRICTED"])
def test_allowlisted_original_raw_rpc_denial_is_classified_before_translation(denial):
    async def case():
        h = await Harness.create()
        await h.call()
        h.native.reject = (403 if denial == "USER_RESTRICTED" else 400, denial)
        refused(await h.call(create.METHOD), "telegram_rejected")
        assert len(h.native.creates) == 1 and not h.sender._pending_state
        await h.close()
    run(case())


@pytest.mark.parametrize("error", [(400, "CHAT_MEMBER_ADD_FAILED"), (500, "CHAT_ID_GENERATE_FAILED"),
    (500, "INTERNAL"), (400, "INVITE_REQUEST_SENT"), (303, "NETWORK_MIGRATE_2"), (420, "FLOOD_WAIT_2")])
def test_ambiguous_raw_errors_are_permanent_unknown_without_detail_or_second_attempt(error):
    async def case():
        h = await Harness.create()
        await h.call()
        h.native.reject = error
        unknown(await h.call(create.METHOD))
        assert len(h.native.creates) == 1
        receipt = next(iter(h.account.data["group_create_receipts"].values()))
        assert receipt["status"] == "unknown" and receipt["expires"] is None
        refused(await h.call(create.METHOD), "not_dispatched")
        assert receipt["status"] == "unknown" and len(h.native.creates) == 1
        await h.close()
    run(case())


@pytest.mark.parametrize("missing", [[tl.MissingInvitee(17)], [tl.MissingInvitee(17, premium_would_allow_invite=True)],
    [tl.MissingInvitee(17, premium_required_for_pm=True)], [tl.MissingInvitee(19)], [tl.MissingInvitee(17), tl.MissingInvitee(17)]])
def test_all_missing_invitee_shapes_mean_creation_possible(missing):
    async def case():
        h = await Harness.create()
        await h.call()
        h.native.missing = missing
        unknown(await h.call(create.METHOD))
        assert len(h.native.creates) == 1 and not any(type(r) is FULL for r in h.native.calls)
        await h.close()
    run(case())


@pytest.mark.parametrize("fault", ["bare", "short", "nochat", "twochat", "channel", "wrongtitle", "nowitness", "foreignsender", "wrongaction", "outsider", "duplicate", "reply"])
def test_rich_ack_requires_one_new_basic_identity_and_actual_service_create_witness(fault):
    async def case():
        h = await Harness.create()
        await h.call()
        def corrupt(result):
            rich = result.updates
            msg = rich.updates[0].message
            if fault == "bare": return rich
            if fault == "short": result.updates = tl.UpdatesTooLong()
            elif fault == "nochat": rich.chats = []
            elif fault == "twochat": rich.chats.append(copy.deepcopy(rich.chats[0]))
            elif fault == "channel": rich.chats = [tl.Channel(81, h.native.title, tl.ChatPhotoEmpty(), NOW, megagroup=True, creator=True)]
            elif fault == "wrongtitle": rich.chats[0].title = "Other"
            elif fault == "nowitness": rich.updates = []
            elif fault == "foreignsender": msg.from_id = tl.PeerUser(99)
            elif fault == "wrongaction": msg.action = tl.MessageActionChatEditTitle(h.native.title)
            elif fault == "outsider": msg.action.users = [17, 99]
            elif fault == "duplicate": rich.updates.append(copy.deepcopy(rich.updates[0]))
            elif fault == "reply": msg.reply_to = tl.MessageReplyHeader(reply_to_msg_id=1)
            return result
        h.native.ack_hook = corrupt
        unknown(await h.call(create.METHOD))
        assert len(h.native.creates) == 1
        await h.close()
    run(case())


@pytest.mark.parametrize("fault", ["third", "inviter", "creator", "forbidden", "rank", "photo", "ttl", "about", "title", "dialogttl", "postself", "postcontact"])
def test_new_genuine_full_exact_roster_and_poststate_are_mandatory(fault):
    async def case():
        h = await Harness.create()
        await h.call()
        def corrupt(result):
            full = result.full_chat
            rows = full.participants.participants
            if fault == "third": rows.append(tl.ChatParticipant(99, 100, NOW))
            elif fault == "inviter": rows[1].inviter_id = 99
            elif fault == "creator": rows[0] = tl.ChatParticipant(100, 99, NOW)
            elif fault == "forbidden": full.participants = tl.ChatParticipantsForbidden(81)
            elif fault == "rank": rows[1].rank = "Unexpected"
            elif fault == "photo": full.chat_photo = tl.Photo(1, 2, b"ref", NOW, [], 4)
            elif fault == "ttl": full.ttl_period = 60
            elif fault == "about": full.about = "Unexpected"
            elif fault == "title": result.chats[0].title = "Other"
            return result
        h.native.full_hook = corrupt
        if fault == "dialogttl": h.native.dialog_hook = lambda result: (setattr(result.dialogs[0], "ttl_period", 60), result)[1]
        if fault == "postself": h.native.after_write = lambda n: setattr(n.own, "first_name", "Other")
        if fault == "postcontact": h.native.after_write = lambda n: setattr(n.full_user, "blocked", True)
        unknown(await h.call(create.METHOD))
        assert len(h.native.creates) == 1 and h.account.conversations_upsert.await_count == 0
        await h.close()
    run(case())


@pytest.mark.parametrize("phase", ["preflight", "create", "postread"])
@pytest.mark.parametrize("loss", ["caller", "deadline", "owner"])
def test_actual_sender_and_sdk_request_lane_remain_owned_until_worker_settles(phase, loss):
    async def case():
        h = await Harness.create()
        await h.call()
        entered, release = asyncio.Event(), asyncio.Event()
        target = SELF if phase == "preflight" else CREATE if phase == "create" else FULL
        held = False
        async def hold(request):
            nonlocal held
            if type(request) is target and not held:
                held = True
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin(create.METHOD)
        await entered.wait()
        original_work = h.account.data["chat_settings_work"]
        if loss == "caller":
            await h.conn._dispatch(encode_frame({"jsonrpc": "2.0", "method": "$/cancelRequest", "params": {"id": rid}}))
        elif loss == "deadline":
            # Original Native proof expiry, never a new final-admission lifetime.
            # State belongs to the actual tracked task, not a caller attestation.
            pending = next(iter(h.plugin._chat_settings_pool["tasks"]))
            saved = original_work  # Keep the original retained work identity.
            for task in tuple(h.account.data["chat_settings_tasks"]):
                assert task is pending
            # Expire via the immutable proof's original bound before next send.
            # Setting the clock is the only test-only injection.
            from unittest.mock import patch
            clock = patch("telegram_plugin.chat_flags.monotonic", return_value=monotonic() + 120)
            clock.start()
        else:
            h.account.data["chat_settings_work"] = dict(original_work)
        await asyncio.sleep(0)
        assert rid not in h.responses
        assert h.account.id in h.plugin._chat_settings_pool["accounts"]
        assert h.account.data["sync_lock"].locked()
        assert h.conn._inflight[rid][1].account is h.account
        receipt = next(iter(h.account.data["group_create_receipts"].values()))
        assert receipt["status"] == "pending"
        release.set()
        msg = await h.wait(rid)
        if loss == "deadline": clock.stop()
        assert "error" in msg and "group_create" not in msg["error"]["data"]
        if phase != "preflight": unknown(msg)
        assert len(h.native.creates) == (0 if phase == "preflight" else 1)
        assert not h.plugin._chat_settings_pool["accounts"] and not h.account.data["sync_lock"].locked()
        await h.close()
    run(case())


def test_cancelled_raw_future_never_manufactures_settlement_or_error_completion():
    async def case():
        h = await Harness.create()
        await h.call()
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is CREATE:
                entered.set()
                await release.wait()
        h.native.before = hold
        rid = await h.begin(create.METHOD)
        await entered.wait()
        state = h.sent_states[-1]
        state.future.cancel()  # Loss of completion channel, not actual RPC stop.
        await asyncio.sleep(0)
        await asyncio.sleep(0)
        release.set()
        await asyncio.sleep(0)
        assert rid not in h.responses and h.account.id in h.plugin._chat_settings_pool["accounts"]
        assert h.account.data["sync_lock"].locked()
        assert next(iter(h.account.data["group_create_receipts"].values()))["status"] == "pending"
        # This state intentionally cannot be cancelled cleanly in-process. The
        # subprocess is the genuine lifetime boundary, exercised by parent test.
    # Run only in a dedicated subprocess so this deliberately lost future cannot
    # be mistaken for a settled task by asyncio.run shutdown cancellation.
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


@pytest.mark.parametrize("version", ["1.8.0", "1.7.0"])
def test_real_old_initialize_cannot_advertise_or_enter_creation_but_keeps_existing_photo(version):
    async def case():
        h = await Harness.create()
        h.plugin.init_params = replace(h.plugin.init_params, api_version=version)
        h.plugin.core_api_version = tuple(map(int, version.split(".")))
        await h.plugin.on_initialize(h.plugin.init_params)
        assert "group.create" not in h.plugin.get_capabilities()
        assert "group.create.preview" not in h.plugin.get_capabilities()
        assert "error" in await h.call() and not h.native.calls
        assert h.plugin.capabilities["group.photo"] is True
        assert group_photo_upload.supported(h.plugin) is (version == "1.8.0")
        await h.close()
    run(case())


@pytest.mark.parametrize("family", pairs.FAMILIES)
def test_creation_admission_revokes_each_family_and_combined64_receipts_are_not_evicted(family):
    async def case():
        h = await Harness.create()
        await h.call()
        work = h.account.data["chat_settings_work"]
        work[family] = {"expires": monotonic() + 60}
        view = (await h.call())["result"]
        assert view["can_create"] is True
        assert all(work.get(k) is None for k in pairs.FAMILIES if k != create.FAMILY)
        for index in range(63):
            h.plugin.accounts[f"synthetic-{index}"] = SimpleNamespace(id=f"synthetic-{index}", data={"group_create_receipts": {
                str(index): {"status": "unknown", "expires": None}}})
        assert pairs.proof_count(h.plugin) == 64
        assert (await h.call())["result"]["can_create"] is True  # revoke one, retain same shared slot
        h.plugin.accounts["last"] = SimpleNamespace(id="last", data={"group_create_receipts": {"held": {"status": "pending", "expires": None}}})
        assert (await h.call())["result"]["can_create"] is False
        assert all(a.data["group_create_receipts"] for key, a in h.plugin.accounts.items() if key != h.account.id)
        assert len(pairs.FAMILIES) == 17 and "folder_rules_view" in pairs.FAMILIES and "pinned_order_view" in pairs.FAMILIES and "chat_leave_view" in pairs.FAMILIES and "clear_view" in pairs.FAMILIES and not h.native.creates
        await h.close()
    run(case())


@pytest.mark.parametrize("method", ["chats.get", "chats.set_flags", "chats.set_auto_delete", "group.edit_title", "group.edit_about",
    "group.edit_photo", "group.preview_photo", "group.set_slow_mode", "group.invite_link", "group.set_permissions",
    "contacts.list", "members.preview_invite", "members.invite", "members.preview_ban", "members.ban",
    "members.preview_admin", "members.set_admin", "join_requests.list", "join_requests.preview_answer", "join_requests.answer"])
def test_each_settings_admission_revokes_creation_even_on_validation_failure(method):
    async def case():
        h = await Harness.create()
        await h.call()
        work = h.account.data["chat_settings_work"]
        try:
            # Test the actual shared admission, with deliberately invalid later
            # parameters. No private create proof can survive a failed refresh.
            await chat_flags.invoke(h.plugin, h.account, h.client, SimpleNamespace(account_id="other"), method)
        except rpc.PluginError:
            pass
        assert work[create.FAMILY] is None
        refused(await h.call(create.METHOD), "not_dispatched")
        assert not h.native.creates
        await h.close()
    run(case())


def test_raw_denial_requires_exact_original_name_and_numeric_code_not_generated_type_only():
    async def case():
        for code, name in [(500, "CHAT_TITLE_EMPTY"), (400, "chat_title_empty"), (403, "CHAT_TITLE_EMPTY")]:
            h = await Harness.create()
            await h.call()
            h.native.reject = code, name
            unknown(await h.call(create.METHOD))
            await h.close()
    run(case())


def test_explicit_int_zero_differs_from_literal_false_in_pinned_create_serializer():
    zero = bytes(CREATE([tl.InputUser(17, 77)], "Title", ttl_period=0))
    false = bytes(CREATE([tl.InputUser(17, 77)], "Title", ttl_period=False))
    assert struct.unpack_from("<I", zero, 4)[0] == 1 and struct.unpack_from("<I", false, 4)[0] == 0
    assert len(zero) == len(false) + 4
    assert codec(CREATE([tl.InputUser(17, 77)], "Title", ttl_period=0)).ttl_period == 0


def test_real_pinned_client_creation_never_calls_high_level_entity_or_network_helpers(monkeypatch):
    async def case():
        h = await Harness.create()
        client = TelegramClient(MemorySession(), 1, "0" * 32, request_retries=0,
            connection_retries=0, auto_reconnect=False, flood_sleep_threshold=0)
        client._sender = h.sender
        h.client = h.account.data["client"] = client
        client._mb_entity_cache.extend([h.native.user], [])
        forbidden = []
        for owner, name, async_method in ((client, "__call__", True), (client, "get_me", True),
            (client, "get_input_entity", True), (client, "_call", True), (client, "_switch_dc", True),
            (client, "connect", True), (client, "disconnect", True), (client.session, "process_entities", False),
            (client._mb_entity_cache, "extend", False), (client._mb_entity_cache, "put", False)):
            poison = (AsyncMock if async_method else Mock)(side_effect=AssertionError(name))
            monkeypatch.setattr(owner, name, poison)
            forbidden.append(poison)
        assert (await h.call())["result"]["can_create"] is True
        assert (await h.call(create.METHOD))["result"] == {"chat_id": "-81"}
        assert all(value.call_count == 0 for value in forbidden)
        await h.close()
    run(case())
