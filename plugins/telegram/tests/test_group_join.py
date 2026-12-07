"""ADR0070 synthetic actual SDK/raw receive regressions; cloud execution only."""
import asyncio
import copy
import json
from dataclasses import replace
from datetime import UTC, datetime, timedelta
from time import monotonic
from unittest.mock import Mock
import pytest
from contact_hub_sdk import errors as rpc
from contact_hub_sdk.group_join import match_refusal_response
from contact_hub_sdk.transport import encode_frame
from telethon import functions, types as tl
from group_join_native import Harness, SELF, CHECK, FULL, PARTICIPANT, IMPORT, LINK
from group_metadata_native import codec
from telegram_plugin import group_join as join_module, group_join_wire as wire, group_join_boundary as boundary
from telegram_plugin import group_create as creation, group_member_invite as pairs, group_photo_upload


def run(coro):
    asyncio.run(asyncio.wait_for(coro, 12))


def unknown(msg):
    assert "result" not in msg
    assert msg["error"]["message"] == "Joining may have occurred or a request may have been sent. This action is not retried."
    data = msg["error"]["data"]
    assert data["outcome"] == "unknown" and data["retry_safe"] is False and "group_join" not in data


def refused(msg, basis):
    parsed = match_refusal_response(msg)
    assert parsed is not None and parsed.error.data.group_join.basis == basis
    assert set(msg["error"]["data"]) == {"code", "group_join"}


@pytest.mark.parametrize("combined", [False, True])
@pytest.mark.parametrize("link", [LINK, LINK.replace("/+", "/joinchat/")])
def test_original_peek_full_one_import_wrapped_rich_ack_and_new_confirmation(combined, link, tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    async def case():
        h = await Harness.create()
        n = h.native
        n.combined = combined
        assert h.plugin.manifest.api_version == h.plugin.api_version == "1.17.0"
        assert wire.pinned() and group_photo_upload.supported(h.plugin)
        params = {"account_id": h.account.id, "link": link}
        view = (await h.call(params=params))["result"]
        assert view == {"chat_id": "-1000000000081", "title": n.title, "about": n.about,
            "kind": "supergroup", "state": "eligible", "can_join": True}
        assert [type(r) for r in n.calls] == [SELF, CHECK, FULL] and not n.imports
        saved = h.account.data["chat_settings_work"][join_module.FAMILY]
        assert saved["expires"] <= monotonic() + 60 and saved["absolute"] == n.expires.timestamp()
        result = await h.call(join_module.METHOD, params)
        assert "result" in result, repr(result)
        assert result["result"] == {"chat_id": "-1000000000081", "pending": False}
        assert [type(r) for r in n.calls] == [SELF, CHECK, FULL, SELF, CHECK, FULL, IMPORT, SELF, CHECK, FULL, PARTICIPANT]
        assert len(n.imports) == 1 and codec(n.imports[0]).hash == "Synthetic_Only-123"
        assert all(state.future.done() for state in h.sent_states)
        assert h.sender._updates_queue.empty() and h.account.conversations_upsert.await_count == 0
        assert h.account.data["chat_settings_work"][join_module.FAMILY] is None
        assert list(h.account.data["group_join_receipts"].values())[0]["status"] == "succeeded"
        refused(await h.call(join_module.METHOD, params), "not_dispatched")
        assert len(n.imports) == 1
        await h.close()
    run(case())


@pytest.mark.parametrize("form", ["ordinary", "already", "forum", "public", "request", "broadcast", "basic"])
def test_idless_already_and_unsupported_are_pure_observations_without_join_proof(form):
    async def case():
        h = await Harness.create()
        n = h.native
        if form in ("ordinary", "already"):
            n.form = form
        elif form == "basic":
            n.check_hook = lambda result: tl.ChatInvitePeek(tl.Chat(81, n.title, tl.ChatPhotoEmpty(), 2,
                datetime.now(UTC).replace(microsecond=0), 1, left=True), n.expires)
        else:
            def changed(row):
                if form == "forum": row.forum = True
                elif form == "public": row.username = "public_group"
                elif form == "request": row.join_request = True
                elif form == "broadcast": row.megagroup, row.broadcast = False, True
                return row
            n.entity_hook = changed
        view = (await h.call())["result"]
        if form == "already":
            assert view["state"] == "already_member" and view["chat_id"] == "-1000000000081"
            assert [type(r) for r in n.calls] == [SELF, CHECK, FULL, PARTICIPANT]
        else:
            assert view["state"] == "unavailable" and view["chat_id"] is None and view["kind"] is None
        assert view["can_join"] is False and h.account.data["chat_settings_work"][join_module.FAMILY] is None
        refused(await h.call(join_module.METHOD), "not_dispatched")
        assert not n.imports
        await h.close()
    run(case())


@pytest.mark.parametrize("defect", ["missing_witness", "legacy_bare", "webview", "foreign", "post_drift", "request", "already_error", "server", "post_read_failure"])
def test_possible_dispatch_without_original_exact_ack_and_new_membership_is_unknown(defect):
    async def case():
        h = await Harness.create()
        n = h.native
        await h.call()
        if defect == "missing_witness":
            def no_witness(reply): reply.updates.updates = []; return reply
            n.ack_hook = no_witness
        elif defect == "legacy_bare": n.ack_hook = lambda reply: reply.updates
        elif defect == "webview": n.ack_hook = lambda reply: tl.messages.ChatInviteJoinResultWebView(7, 9, [])
        elif defect == "foreign":
            def foreign(reply): reply.updates.chats[0].id = 82; return reply
            n.ack_hook = foreign
        elif defect == "post_drift": n.after_write = lambda server: setattr(server, "about", "Changed after import")
        elif defect == "request": n.reject = (400, "INVITE_REQUEST_SENT")
        elif defect == "already_error": n.reject = (400, "USER_ALREADY_PARTICIPANT")
        elif defect == "server": n.reject = (500, "RPC_CALL_FAIL")
        else:
            async def fail(request):
                if type(request) is FULL and n.joined:
                    raise RuntimeError(LINK + " raw secret failure")
            n.before = fail
        unknown(await h.call(join_module.METHOD))
        assert len(n.imports) == 1
        assert list(h.account.data["group_join_receipts"].values())[0]["status"] == "unknown"
        assert not h.plugin._chat_settings_pool["accounts"] and all(s.future.done() for s in h.sent_states)
        await h.close()
    run(case())


@pytest.mark.parametrize("name", ["INVITE_HASH_EMPTY", "INVITE_HASH_INVALID", "INVITE_HASH_EXPIRED", "CHANNELS_TOO_MUCH"])
def test_only_allowlisted_original_raw_rejection_after_settlement_has_closed_refusal(name):
    async def case():
        h = await Harness.create()
        await h.call()
        h.native.reject = (400, name)
        refused(await h.call(join_module.METHOD), "telegram_rejected")
        assert len(h.native.imports) == 1 and all(s.future.done() for s in h.sent_states)
        await h.close()
    run(case())


@pytest.mark.parametrize("defect", ["title", "about", "self", "hash", "expired", "already", "full_failed"])
def test_preflight_freezes_original_scalar_facts_and_absolute_deadline_without_import(defect):
    async def case():
        h = await Harness.create()
        n = h.native
        await h.call()
        if defect == "title": n.title = "Changed title"
        elif defect == "about": n.about = "Changed about"
        elif defect == "self": n.own.access_hash = 2
        elif defect == "hash": n.access_hash = 2
        elif defect == "already": n.form = "already"
        elif defect == "expired": n.expires = datetime.now(UTC).replace(microsecond=0) - timedelta(seconds=1)
        else:
            # A request-local original receive/decode failure, with the original
            # transport still live, supports the pre-dispatch refusal control.
            n.full_hook = lambda result: b"\x00\x00\x00\x00"
        msg = await h.call(join_module.METHOD)
        assert "error" in msg and not n.imports
        if defect not in ("self",): refused(msg, "not_dispatched")
        assert h.account.data["chat_settings_work"][join_module.FAMILY] is None
        await h.close()
    run(case())


@pytest.mark.parametrize("method", [join_module.PREVIEW, join_module.METHOD])
@pytest.mark.parametrize("bad", ["extra", "null", "space", "query", "unicode", "duplicate", "false_id"])
def test_raw_closed_intent_and_literal_link_reject_before_reads_without_echo(method, bad, caplog):
    async def case():
        h = await Harness.create()
        p = h.intent()
        if bad == "extra": p["chat_id"] = "-1000000000081"
        elif bad == "null": p["link"] = None
        elif bad == "space": p["link"] += " "
        elif bad == "query": p["link"] += "?x=1"
        elif bad == "unicode": p["link"] = "https://t.me/+секрет"
        raw = None
        if bad == "duplicate":
            raw = ('{"jsonrpc":"2.0","id":10,"method":%s,"params":{"account_id":%s,"link":%s,"link":%s}}' %
                (json.dumps(method), json.dumps(h.account.id), json.dumps(LINK), json.dumps(LINK))).encode()
        elif bad == "false_id":
            raw = encode_frame({"jsonrpc": "2.0", "id": False, "method": method, "params": p})
        rid = await h.begin(method, p, raw=raw)
        msg = h.frames[-1] if bad == "false_id" else await h.wait(rid)
        assert "error" in msg and LINK not in json.dumps(msg)
        assert not h.native.calls
        assert LINK not in caplog.text and "Synthetic_Only-123" not in caplog.text
        await h.close()
    run(case())


@pytest.mark.parametrize("loss", ["cap", "handler", "api", "initialize", "sender"])
def test_genuine_negotiation_and_identities_reject_replacement_and_consume_proof(loss):
    async def case():
        h = await Harness.create()
        await h.call()
        work = h.account.data["chat_settings_work"]
        original = (copy.deepcopy(h.plugin.capabilities), dict(h.plugin._handlers), h.plugin.api_version,
            h.plugin.init_params, h.client._sender)
        if loss == "cap": h.plugin.capabilities["group.join_by_link"] = False
        elif loss == "handler": h.plugin._handlers[join_module.METHOD] = "group_create"
        elif loss == "api": h.plugin.api_version = "1.9.0"
        elif loss == "initialize": h.plugin.init_params = replace(h.plugin.init_params)
        else: h.client._sender = Mock()
        assert "error" in await h.call(join_module.METHOD)
        assert work[join_module.FAMILY] is None and "group_join_timer" not in work
        h.plugin.capabilities.clear(); h.plugin.capabilities.update(original[0])
        h.plugin._handlers.clear(); h.plugin._handlers.update(original[1])
        h.plugin.api_version, h.plugin.init_params, h.client._sender = original[2:]
        assert "error" in await h.call(join_module.METHOD)
        assert not h.native.imports
        await h.close()
    run(case())


def test_twelve_families_one_combined64_receipts_tokens_and_reciprocal_admission():
    async def case():
        h = await Harness.create()
        await h.call()
        work = h.account.data["chat_settings_work"]
        assert len(pairs.FAMILIES) == 17 and "folder_rules_view" in pairs.FAMILIES and "pinned_order_view" in pairs.FAMILIES and "chat_leave_view" in pairs.FAMILIES and "clear_view" in pairs.FAMILIES and pairs.proof_count(h.plugin) == 1
        # All sibling variants are revoked even by a failed new join preview.
        for family in pairs.FAMILIES:
            work[family] = {"expires": monotonic() + 60, "token": family}
        h.native.form = "ordinary"
        assert (await h.call())["result"]["state"] == "unavailable"
        assert all(work[family] is None for family in pairs.FAMILIES)
        h.native.form = "peek"
        await h.call()
        h.plugin.capabilities["contacts.list"] = False
        assert "error" in await h.call("contacts.list", {"account_id": h.account.id})
        assert work[join_module.FAMILY] is None
        h.plugin.capabilities["contacts.list"] = True
        h.account.data["group_create_receipts"] = {"held": {"status": "unknown", "expires": None}}
        h.account.data["group_join_receipts"] = {str(i): {"status": "unknown", "expires": None} for i in range(63)}
        assert pairs.proof_count(h.plugin) == 64 and pairs.token_live(h.plugin, "held") and pairs.token_live(h.plugin, "62")
        assert (await h.call())["result"]["state"] == "unavailable"
        assert not h.native.imports
        await h.close()
    run(case())


@pytest.mark.parametrize("defect", ["duplicate_chats", "oversized_users", "oversized_about", "unsafe_title", "foreign_participant", "subscription", "requested_self"])
def test_complete_bounded_original_full_and_participant_envelopes_cannot_be_partial_proofs(defect):
    async def case():
        h = await Harness.create()
        n = h.native
        if defect == "duplicate_chats":
            def duplicate(result): result.chats += copy.deepcopy(result.chats); return result
            n.full_hook = duplicate
        elif defect == "oversized_users":
            def oversized(result): result.users = [tl.User(i + 1000, access_hash=1) for i in range(257)]; return result
            n.full_hook = oversized
        elif defect == "oversized_about": n.about = "x" * (32768 + 1)
        elif defect == "unsafe_title": n.title = "Unsafe\u202eTitle"
        else:
            n.form = "already"
            original = n.body
            async def body(request):
                if type(request) is PARTICIPANT:
                    n.calls.append(request)
                    participant = tl.ChannelParticipantSelf(101 if defect == "foreign_participant" else 100, 17,
                        datetime.now(UTC).replace(microsecond=0), via_request=defect == "requested_self",
                        subscription_until_date=(datetime.now(UTC).replace(microsecond=0) + timedelta(days=1)) if defect == "subscription" else None)
                    return bytes(tl.channels.ChannelParticipant(participant, [n.entity()], []))
                return await original(request)
            n.body = body
        result = await h.call()
        assert "error" in result or result["result"]["state"] == "unavailable"
        assert h.account.data["chat_settings_work"][join_module.FAMILY] is None and not n.imports
        await h.close()
    run(case())


def test_malformed_secret_bearing_original_rpc_error_and_receipt_never_echo_bearer(caplog):
    async def case():
        h = await Harness.create()
        await h.call()
        h.native.reject = (500, LINK)
        unknown(await h.call(join_module.METHOD))
        public = json.dumps(h.frames, ensure_ascii=False) + json.dumps(h.account.data["group_join_receipts"])
        assert LINK not in public and "Synthetic_Only-123" not in public
        assert LINK not in caplog.text and "Synthetic_Only-123" not in caplog.text
        await h.close()
    run(case())


@pytest.mark.parametrize("fresh_admin", [False, True])
def test_original_new_target_canonical_get_uses_native_private_read_reference_without_cache_adoption(fresh_admin, monkeypatch):
    async def case():
        h = await Harness.create()
        await h.call()
        assert "result" in await h.call(join_module.METHOD)
        from telegram_plugin import chat_flags, group_metadata, group_slow_mode, group_permissions, group_photo
        from group_member_admin_native import admin_rights
        from group_permissions_native import rights
        from group_photo_native import sizes
        from stub import NOW
        work = h.account.data["chat_settings_work"]
        assert len(pairs.FAMILIES) == 17 and "folder_rules_view" in pairs.FAMILIES and "pinned_order_view" in pairs.FAMILIES and "chat_leave_view" in pairs.FAMILIES and "clear_view" in pairs.FAMILIES and all(work.get(key) is None for key in pairs.FAMILIES)
        issues, states = {}, []
        original_get = chat_flags.get
        async def observed_get(guard, chat_id):
            result = await original_get(guard, chat_id)
            if guard.state.get("canonical_join"):
                states.append(guard.state)
                assert all(key not in guard.state for key in
                    ("group_issue", "slow_issue", "invite_issue", "permissions_issue", "photo_issue"))
                assert all(guard.state.get(key) is None for key in pairs.FAMILIES)
            return result
        monkeypatch.setattr(chat_flags, "get", observed_get)
        # Observe genuine supported rights only after join confirmation. The
        # received layer233 body must remain coherent, including self's role.
        if fresh_admin:
            admin = admin_rights((1 << 0) | (1 << 4) | (1 << 5) | (1 << 7))
            def eligible(row):
                row.admin_rights, row.default_banned_rights = admin, rights()
                row.photo = tl.ChatPhoto(91, 4, stripped_thumb=b"")
                return row
            h.native.entity_hook = eligible
            def full(result):
                result.full_chat.chat_photo = tl.Photo(91, -900, b"original-reference", NOW, sizes(), 4)
                result.full_chat.requests_pending, result.full_chat.recent_requesters = 0, []
                return result
            h.native.full_hook = full
            body = h.native.body
            async def with_role(request):
                if type(request) is PARTICIPANT:
                    assert request.channel == tl.InputChannel(81, -77) and request.participant == tl.InputPeerUser(100, 1)
                    h.native.calls.append(codec(request))
                    # Layer233 couples is_self and inviter_id on the same flag.
                    row = tl.ChannelParticipantAdmin(100, 17, NOW, admin, is_self=True, inviter_id=17)
                    return bytes(tl.channels.ChannelParticipant(row, [h.native.entity()], [h.native.own]))
                return await body(request)
            h.native.body = with_role
            # These observers run on real decoded metadata. Prove the fixture
            # actually offered all four writable settings families, rather than
            # passing because unsupported subreads silently discarded them.
            for name, module in (("metadata", group_metadata), ("slow", group_slow_mode),
                                 ("permissions", group_permissions), ("photo", group_photo)):
                attr = "finish" if name == "photo" else "observe"
                original = getattr(module, attr)
                if name in ("metadata", "photo"):
                    async def observed(*args, _fn=original, _name=name, **kwargs):
                        value = await _fn(*args, **kwargs)
                        issues[_name] = value
                        return value
                else:
                    def observed(*args, _fn=original, _name=name, **kwargs):
                        value = _fn(*args, **kwargs)
                        issues[_name] = value
                        return value
                monkeypatch.setattr(module, attr, observed)
        private = h.account.data["group_join_canonical"]
        assert set(private) == {"peer", "owner", "expires"} and "parent" not in private["owner"]
        assert private["peer"] == (81, -77)
        h.client.get_input_entity.side_effect = AssertionError("No high-level/cache target resolution")
        before = len(h.native.calls)
        result = await h.call("chats.get", {"account_id": h.account.id, "chat_id": "-1000000000081"})
        conversation = result["result"]["conversation"]
        assert conversation["kind"] == "group" and conversation["title"] == h.native.title and conversation["about"] == h.native.about
        assert conversation["is_forum"] is False and conversation["is_scam"] is False and conversation["is_restricted"] is False
        assert conversation.get("username") is None and "group_invite_link" not in conversation["ext"]["telegram"]
        ns = conversation["ext"]["telegram"]
        assert ns["group_metadata"]["kind"] == "supergroup"
        assert ns["group_metadata"]["can_edit_title"] is ns["group_metadata"]["can_edit_about"] is False
        for key in ("can_set_mute", "can_set_auto_delete"):
            assert ns["chat_settings"][key] is False
        for name, flag in (("group_slow_mode", "can_set"), ("group_permissions", "can_set"), ("group_photo", "can_remove")):
            if name in ns:
                assert ns[name][flag] is False
        if "writable_keys" in ns.get("group_permissions", {}):
            assert ns["group_permissions"]["writable_keys"] == []
        assert states and all(work.get(key) is None for key in pairs.FAMILIES)
        if fresh_admin:
            assert issues["metadata"][0].can_edit and issues["slow"].can_set and issues["permissions"].can_set
            assert issues["photo"].state == "present" and issues["photo"].base.eligible
        # No separate settings authority read: every otherwise supported change
        # must fail at its missing observation, before any mutation request.
        for method, patch, message in (
                ("group.edit_title", {"title": "Changed"}, "Read fresh group metadata"),
                ("group.edit_about", {"about": "Changed"}, "Read fresh group metadata"),
                ("group.set_slow_mode", {"seconds": 10}, "Read fresh supergroup slow mode"),
                ("group.set_permissions", {"permissions": {"invite_users": False}}, "Read fresh group permissions"),
                ("group.edit_photo", {}, "Check the current group photo")):
            denied = await h.call(method, {"account_id": h.account.id, "chat_id": "-1000000000081", **patch})
            assert message in denied["error"]["message"]
            assert all(work.get(key) is None for key in pairs.FAMILIES)
        assert "group_join_canonical" not in h.account.data and "group_join_canonical_timer" not in h.account.data
        assert len(h.native.calls) > before and len(h.native.imports) == 1
        assert all(state.future.done() for state in h.sent_states) and h.account.conversations_upsert.await_count == 0
        assert LINK not in json.dumps(result) and "Synthetic_Only-123" not in json.dumps(result)
        if fresh_admin:
            # A separate ordinary settings read still issues the normal proofs.
            from group_permissions_native import receive
            async def ordinary(request):
                return await receive(await h.native.body(request), request)
            h.client.side_effect = ordinary
            h.client.get_input_entity.side_effect = lambda peer: tl.InputPeerChannel(81, -77)
            h.client.get_me.side_effect = lambda **kwargs: codec(h.native.own)
            fresh = (await h.call("chats.get", {"account_id": h.account.id, "chat_id": "-1000000000081"}))["result"]
            assert fresh["conversation"]["ext"]["telegram"]["group_metadata"]["can_edit_title"] is True
            assert all(work.get(key) is not None for key in ("group_view", "slow_view", "permissions_view", "photo_view"))
        await h.close()
    run(case())


def test_genuine_old_initialize_never_advertises_join_while_creation_remains_available():
    async def case():
        from contact_hub_sdk.wire import to_wire
        h = await Harness.create()
        params = replace(h.plugin.init_params, api_version="1.9.0")
        h.plugin._initialized = False
        h.waiters[7] = asyncio.Event()
        await h.conn._dispatch(encode_frame({"jsonrpc": "2.0", "id": 7, "method": "initialize", "params": to_wire(params)}))
        caps = (await h.wait(7))["result"]["capabilities"]
        assert "group.join_by_link" not in caps and "group.join_by_link.preview" not in caps
        assert caps["group.create"] is True
        assert "error" in await h.call() and not h.native.calls
        await h.close()
    run(case())
