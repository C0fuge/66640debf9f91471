"""ADR0064 original pair, shared seven-family lifetime and exact received transition."""
import asyncio
import copy
import os
import sys
from dataclasses import replace
from datetime import timedelta
from pathlib import Path
from time import monotonic
from types import SimpleNamespace

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.testing import FakeCore, schema_check
from telethon import errors as tg, functions, types as tl

from group_member_ban_native import MemberBanNative, EDIT, USER, MEMBER
from group_metadata_native import FULL, codec
from group_permissions_native import rights
from stub import NOW
from telegram_plugin import chat_flags, group_member_ban as ban, group_member_invite as invite, permissions_wire
from test_group_metadata import fixture as metadata_fixture, read, title, about


def fixture(kind="supergroup", name="a", plugin=None):
    plugin, account, client, _ = metadata_fixture(kind, name, plugin)
    plugin.core_api_version = (1, 5, 0)
    if plugin.init_params is None:
        plugin.init_params = dto.InitializeParams(api_version="1.5.0", core_version="test", plugin_dir=".", locale="en", log_level="error")
    plugin.capabilities.update({"members.ban": True, "members.ban.preview": True, "members.invite.preview": True})
    native = MemberBanNative(kind)
    account.data["chat_settings_self_key"] = (native.owner, native.owner_hash)
    client.side_effect, client.get_me.side_effect, client.get_input_entity.side_effect = native.__call__, native.me, native.resolve
    return plugin, account, client, native


async def preview(plugin, account, native, selected="17"):
    return await plugin.member_preview_ban(account, dto.MembersPreviewBanParams(account_id=account.id, chat_id=native.chat_id, user_id=selected))


async def apply(plugin, account, native, banned=True):
    return await plugin.member_ban(account, dto.MembersBanParams(account_id=account.id, chat_id=native.chat_id, user_id="17", banned=banned))


def writes(native):
    return [request for request in native.calls if type(request) is EDIT]


def unknown(error):
    assert error.data.get("outcome") == "unknown" and error.data.get("retry_safe") is False


@pytest.mark.parametrize("kind", ["supergroup", "forum"])
@pytest.mark.parametrize("banned", [True, False])
@pytest.mark.parametrize("admin", [False, True])
def test_exact_received_transition_one_request_fresh_readback_and_no_cache(kind, banned, admin):
    async def run():
        plugin, account, _, native = fixture(kind)
        native.role = "member" if banned else "banned"
        native.include_service = banned
        if admin:
            native.entity.creator = False
            native.entity.admin_rights = native.self_rights
            native.self_kind = "admin"
        original = (bytes(native.entity), bytes(native.full), bytes(native.user), bytes(native.user_full))
        view = await preview(plugin, account, native)
        assert view.state == ("member" if banned else "permanently_banned") and view.can_set
        assert view.user_label == "Chosen Member" and native.user.contact is False
        before = native.target_reads
        assert await apply(plugin, account, native, banned) == {}
        assert native.target_reads == before + 2 and native.self_reads == 3
        request, = writes(native)
        assert request.channel == tl.InputChannel(8, 1) and request.participant == tl.InputPeerUser(17, 77)
        assert permissions_wire.evidence(request.banned_rights) == (int(banned), 0)
        assert (bytes(native.entity), bytes(native.full), bytes(native.user), bytes(native.user_full)) == original
        account.conversations_upsert.assert_not_awaited()
        assert all(type(request) in (*FULL, USER, MEMBER, EDIT) for request in native.calls)
        with pytest.raises(rpc.Unavailable): await apply(plugin, account, native, banned)
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["finite", "forever-nonzero", "multiflag", "unknown-bit", "restricted", "left", "rank", "subscription", "admin", "missing-provenance", "default-unknown", "no-authority", "self-admin-drift", "public", "linked", "pending", "join-request", "community", "bot", "blank-label"])
def test_unsupported_states_never_issue_mutation_authority(defect):
    async def run():
        plugin, account, _, native = fixture()
        if defect in ("finite", "forever-nonzero", "multiflag", "unknown-bit", "missing-provenance"):
            native.role = "banned"
            if defect == "finite": native.target_until = 100000
            elif defect == "forever-nonzero": native.target_until = 2**31 - 1
            elif defect == "multiflag": native.target_mask = 3
            elif defect == "unknown-bit": native.target_mask = 1 | (1 << 9)
            else:
                async def copied(result, own):
                    if not own: result.participant.banned_rights = copy.deepcopy(result.participant.banned_rights)
                    return result
                native.member_hook = copied
        elif defect in ("restricted", "left", "admin"): native.role = defect
        elif defect == "rank": native.rank = "Named"
        elif defect == "subscription": native.subscription = NOW
        elif defect == "default-unknown": native.full_mask = 1 << 9
        elif defect == "no-authority": native.entity.creator = False; native.self_kind = "member"
        elif defect == "self-admin-drift": native.entity.creator = False; native.self_kind = "admin"
        elif defect == "public": native.entity.username = "public"
        elif defect == "linked": native.full.linked_chat_id = 9
        elif defect == "pending": native.full.requests_pending, native.full.recent_requesters = 1, []
        elif defect == "join-request": native.entity.join_request = True
        elif defect == "community": native.entity.linked_community_id = 9
        elif defect == "bot": native.user.bot = True; native.user.bot_info_version = 1
        elif defect == "blank-label": native.user.first_name = native.user.last_name = None
        view = await preview(plugin, account, native)
        assert not view.can_set
        assert account.data["chat_settings_work"]["member_ban_view"] is None
        with pytest.raises(rpc.Unavailable): await apply(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["foreign-target", "foreign-peer", "target-user-hash", "self-role-id", "target-date", "target-bool", "user-full-id", "user-duplicate", "group-duplicate", "full-overflow", "counter-bool", "community-id-bool"])
def test_malformed_or_foreign_reads_are_errors_not_unavailable_success(defect):
    async def run():
        plugin, account, _, native = fixture()
        async def member(result, own):
            if defect == "self-role-id" and own: result.participant.user_id = 99
            if not own:
                if defect == "foreign-target": result.participant.user_id = 18
                elif defect == "foreign-peer": result.participant = codec(tl.ChannelParticipantBanned(tl.PeerChannel(17), 99, NOW, rights(1), left=True))
                elif defect == "target-user-hash": result.users[0].access_hash = 9
                elif defect == "target-date": result.participant.date = NOW.replace(tzinfo=None)
                elif defect == "target-bool": result.participant.user_id = True
            return result
        async def user(result):
            if defect == "user-full-id": result.full_user.id = 18
            elif defect == "user-duplicate": result.users.append(copy.deepcopy(result.users[0]))
            return result
        async def full(result):
            if defect == "group-duplicate": result.chats.append(copy.deepcopy(result.chats[0]))
            elif defect == "full-overflow": result.full_chat.about = "x" * (1024**2)
            elif defect == "counter-bool": result.full_chat.pts = True
            elif defect == "community-id-bool": result.chats[0].linked_community_id = True
            return result
        native.member_hook, native.user_hook, native.full_hook = member, user, full
        with pytest.raises(rpc.PluginError): await preview(plugin, account, native)
        assert not writes(native) and account.data["chat_settings_work"]["member_ban_view"] is None
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("banned", [True, False])
@pytest.mark.parametrize("defect", ["empty", "short", "foreign-actor", "foreign-user", "foreign-channel", "missing-prev", "missing-new", "duplicate", "prev-date", "normalized", "unknown-rights", "constructed-rights", "seq-bool", "date-naive", "qts-bool", "invite", "via-chatlist", "group-aux", "user-aux", "target-ttl", "target-notify", "readback-role", "readback-title", "readback-hash", "readback-date", "readback-self-role"])
def test_insufficient_ack_or_readback_is_permanent_nonretry_unknown(banned, defect):
    async def run():
        plugin, account, _, native = fixture()
        native.role = "member" if banned else "banned"
        await preview(plugin, account, native)
        # Native TL dates preserve whole seconds. A year replacement matching
        # NOW would not change the fixture or exercise the counterpart check.
        changed_date = NOW + timedelta(seconds=1)
        if defect in ("normalized", "unknown-rights"):
            if banned: native.ack_mask = 3 if defect == "normalized" else 1 | (1 << 9)
            else: native.prev_mask = 3 if defect == "normalized" else 1 | (1 << 9)
        def changed(reply):
            event = reply.updates[0]
            if defect == "empty": reply.updates = []
            elif defect == "short": return tl.UpdatesTooLong()
            elif defect == "foreign-actor": event.actor_id = 99
            elif defect == "foreign-user": event.user_id = 18
            elif defect == "foreign-channel": event.channel_id = 9
            elif defect == "missing-prev": event.prev_participant = None
            elif defect == "missing-new": event.new_participant = None
            elif defect == "duplicate": reply.updates.append(event)
            elif defect == "prev-date":
                assert event.prev_participant.date != changed_date
                event.prev_participant.date = changed_date
            elif defect == "constructed-rights":
                row = event.new_participant if banned else event.prev_participant
                row.banned_rights = copy.deepcopy(row.banned_rights)
            elif defect == "seq-bool": reply.seq = True
            elif defect == "date-naive": reply.date = NOW.replace(tzinfo=None)
            elif defect == "qts-bool": event.qts = True
            elif defect == "invite": event.invite = tl.ChatInvitePublicJoinRequests()
            elif defect == "via-chatlist": event.via_chatlist = True
            elif defect == "group-aux": reply.chats[0].title = "Foreign"
            elif defect == "user-aux": reply.users[0].first_name = "Foreign"
            elif defect == "target-ttl": reply.updates.append(tl.UpdatePeerHistoryTTL(peer=tl.PeerChannel(8), ttl_period=60))
            elif defect == "target-notify": reply.updates.append(tl.UpdateNotifySettings(peer=tl.NotifyPeer(tl.PeerChannel(8)), notify_settings=tl.PeerNotifySettings()))
            return reply
        native.reply_hook = changed
        def after(state):
            if defect == "readback-role": state.role = "member" if banned else "banned"
            elif defect == "readback-title": state.entity.title = "Changed"
            elif defect == "readback-hash": state.user.access_hash = 9
            elif defect == "readback-date" and banned:
                state.participant_date = changed_date
                assert codec(state.participant()).date == changed_date != NOW
            elif defect == "readback-date": state.role = "restricted"
            elif defect == "readback-self-role": state.self_kind = "member"
        native.after_write = after
        with pytest.raises(rpc.PluginError) as caught: await apply(plugin, account, native, banned)
        unknown(caught.value)
        assert len(writes(native)) == 1
        with pytest.raises(rpc.Unavailable): await apply(plugin, account, native, banned)
        account.conversations_upsert.assert_not_awaited()
    asyncio.run(asyncio.wait_for(run(), 5))


def test_unban_genuine_targeted_absence_only_after_rich_ack_and_independent_reads():
    async def run():
        plugin, account, _, native = fixture()
        native.role, native.absence_error = "banned", True
        assert (await preview(plugin, account, native)).can_set
        assert await apply(plugin, account, native, False) == {}
        assert native.target_reads == 3 and native.self_reads == 3
        assert (await preview(plugin, account, native)).state == "unavailable"
        with pytest.raises(rpc.Unavailable): await apply(plugin, account, native, False)
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("operation", ["wrong-operation", "changed-role", "changed-name", "changed-self-hash", "changed-default", "changed-user-privacy"])
def test_preflight_drift_refuses_before_mutation(operation):
    async def run():
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        if operation == "changed-role": native.role = "admin"
        elif operation == "changed-name": native.user.first_name = "Changed"
        elif operation == "changed-self-hash": native.owner_hash = 9
        elif operation == "changed-default": native.full_mask = 2
        elif operation == "changed-user-privacy": native.user_full.blocked = True
        with pytest.raises(rpc.PluginError): await apply(plugin, account, native, operation != "wrong-operation")
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("error", [tg.ChatAdminRequiredError, tg.UserAdminInvalidError, tg.UserNotParticipantError, tg.ChatNotModifiedError, rpc.Forbidden, OSError])
def test_only_genuine_exact_request_denials_are_definite(error):
    async def run():
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        native.reject = error if issubclass(error, tg.RPCError) else error()
        with pytest.raises(rpc.PluginError) as caught: await apply(plugin, account, native)
        if issubclass(error, tg.RPCError): assert caught.value.code == "FORBIDDEN" and not caught.value.data.get("outcome")
        else: unknown(caught.value)
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("version", [None, "1.4.0", "2.5.0", "1.05.0"])
def test_actual_initialize_and_all_three_boolean_capabilities_gate(version):
    async def run():
        plugin, account, _, native = fixture()
        if version is None: plugin.init_params = None
        else: plugin.init_params = replace(plugin.init_params, api_version=version)
        with pytest.raises(rpc.NotSupported): await preview(plugin, account, native)
        with pytest.raises(rpc.NotSupported): await apply(plugin, account, native)
        assert not native.calls
        for key in ban.CAPS:
            for invalid in (False, None, {}, 1):
                plugin, account, _, native = fixture()
                plugin.capabilities[key] = invalid
                with pytest.raises(rpc.NotSupported): await preview(plugin, account, native)
                assert not native.calls
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("banned", [None, 0, 1, "true", [], {}])
def test_literal_boolean_and_no_implicit_preview(banned):
    async def run():
        plugin, account, _, native = fixture()
        with pytest.raises(rpc.InvalidParams): await apply(plugin, account, native, banned)
        with pytest.raises(rpc.Unavailable): await apply(plugin, account, native, True)
        assert not native.calls
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("extra", ["rights", "user_ids", "topic_id", "rank", "dry_run", "history", "revoke", "context", "access_hash"])
def test_direct_extras_and_all_nonnull_until_refuse_before_lane(extra):
    async def run():
        plugin, account, _, native = fixture()
        for method, fields in ((plugin.member_ban, {"banned": True}), (plugin.member_preview_ban, {})):
            with pytest.raises(rpc.InvalidParams):
                await method(account, SimpleNamespace(account_id="a", chat_id=native.chat_id, user_id="17", **fields, **{extra: None}))
        for until in (NOW, ban.EPOCH, 0, False, "1970-01-01T00:00:00Z"):
            with pytest.raises(rpc.InvalidParams):
                await plugin.member_ban(account, SimpleNamespace(account_id="a", chat_id=native.chat_id, user_id="17", banned=True, until=until))
        assert not native.calls
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("operation", ["read", "failed-read", "flags", "ttl", "title", "about", "slow", "link", "permissions", "contacts", "failed-contacts", "ban-preview", "invite-preview", "invite-write"])
def test_every_shared_admission_invalidates_sixth_pair_proof(operation):
    async def run():
        plugin, account, client, native = fixture()
        await preview(plugin, account, native)
        old = account.data["chat_settings_work"]["member_ban_view"]
        try:
            if operation in ("read", "failed-read"):
                if operation == "failed-read":
                    async def failed(value): raise OSError()
                    native.full_hook = failed
                await read(plugin, account, native)
            elif operation == "flags": await plugin.chats_set_flags(account, dto.ChatsSetFlagsParams(account_id="a", chat_id=native.chat_id, pinned=True))
            elif operation == "ttl": await plugin.chats_set_auto_delete(account, dto.ChatsSetAutoDeleteParams(account_id="a", chat_id=native.chat_id, seconds=60))
            elif operation == "title": await title(plugin, account, native)
            elif operation == "about": await about(plugin, account, native)
            elif operation == "slow": await plugin.group_set_slow_mode(account, dto.GroupSetSlowModeParams(account_id="a", chat_id=native.chat_id, seconds=5))
            elif operation == "link": await plugin.group_invite_link(account, dto.GroupInviteLinkParams(account_id="a", chat_id=native.chat_id))
            elif operation == "permissions": await plugin.group_set_permissions(account, dto.GroupSetPermissionsParams(account_id="a", chat_id=native.chat_id, permissions={"invite_users": False}))
            elif operation in ("contacts", "failed-contacts"):
                async def contacts(request):
                    if operation == "failed-contacts": raise OSError()
                    return codec(tl.contacts.Contacts([], 0, []))
                client.side_effect = contacts
                await plugin.contacts_list(account, dto.AccountParams(account_id="a"))
            elif operation == "ban-preview": await preview(plugin, account, native)
            elif operation == "invite-preview":
                await plugin.member_preview_invite(account, dto.MembersPreviewInviteParams(account_id="a", chat_id=native.chat_id, user_id="17"))
            else: await plugin.member_invite(account, dto.MembersInviteParams(account_id="a", chat_id=native.chat_id, user_ids=["17"]))
        except rpc.PluginError: pass
        assert account.data["chat_settings_work"]["member_ban_view"] is not old
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_twelve_family_combined_capacity_retains_live_evidence_and_readonly_state():
    async def run():
        plugin, account, _, native = fixture()
        for index in range(63):
            plugin.accounts[f"held-{index}"] = SimpleNamespace(id=f"held-{index}", data={"chat_settings_work": {
                invite.FAMILIES[index % len(invite.FAMILIES)]: {"expires": monotonic() + 60}}})
        assert len(invite.FAMILIES) == 16 and "folder_rules_view" in invite.FAMILIES and "pinned_order_view" in invite.FAMILIES and "chat_leave_view" in invite.FAMILIES and "clear_view" in invite.FAMILIES and (await preview(plugin, account, native)).can_set
        assert invite.proof_count(plugin) == 64
        held = account.data["chat_settings_work"]["member_ban_view"]
        plugin, other, _, second = fixture(name="overflow", plugin=plugin)
        view = await preview(plugin, other, second)
        assert view.state == "member" and not view.can_set and invite.proof_count(plugin) == 64
        assert account.data["chat_settings_work"]["member_ban_view"] is held
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("stage", ["preview", "preflight", "dispatch"])
def test_caller_loss_holds_actual_slot_lane_lock_and_shutdown_drain(stage):
    async def run():
        plugin, account, _, native = fixture()
        if stage != "preview": await preview(plugin, account, native)
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is (EDIT if stage == "dispatch" else USER): entered.set(); await release.wait()
        native.request_hook = hold
        task = asyncio.create_task(preview(plugin, account, native) if stage == "preview" else apply(plugin, account, native))
        await entered.wait(); task.cancel()
        with pytest.raises(rpc.PluginError) as caught: await task
        if stage == "dispatch": unknown(caught.value)
        assert plugin._chat_settings_pool["accounts"] == {"a"} and account.data["sync_lock"].locked()
        with pytest.raises(rpc.Unavailable): await preview(plugin, account, native)
        draining = asyncio.create_task(chat_flags.drain(account)); await asyncio.sleep(0)
        assert not draining.done()
        release.set(); await draining; await asyncio.sleep(0)
        assert not plugin._chat_settings_pool["accounts"] and not account.data["sync_lock"].locked()
        assert len(writes(native)) == int(stage == "dispatch")
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["stop", "client", "account", "self", "caps", "caps-value", "api", "handshake"])
@pytest.mark.parametrize("dispatched", [False, True])
def test_original_run_replacement_never_adopted(defect, dispatched):
    async def run():
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is (EDIT if dispatched else USER): entered.set(); await release.wait()
        native.request_hook = hold
        task = asyncio.create_task(apply(plugin, account, native)); await entered.wait()
        if defect == "stop": chat_flags.invalidate(account); account.running = False
        elif defect == "client": account.data["client"] = object()
        elif defect == "account": plugin.accounts[account.id] = SimpleNamespace(id=account.id, data={})
        elif defect == "self": native.owner_hash = 9
        elif defect == "caps": plugin.capabilities = copy.deepcopy(plugin.capabilities)
        elif defect == "caps-value": plugin.capabilities["members.ban"] = False
        elif defect == "api": plugin.core_api_version = (1, 6, 0)
        elif defect == "handshake": plugin.init_params = replace(plugin.init_params)
        release.set()
        with pytest.raises(rpc.PluginError) as caught: await task
        if dispatched: unknown(caught.value)
        assert len(writes(native)) == int(dispatched)
        await chat_flags.drain(account)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_original_admission_expiry_includes_lock_and_preflight(monkeypatch):
    async def run():
        clock = [100.0]
        monkeypatch.setattr(chat_flags, "monotonic", lambda: clock[0])
        monkeypatch.setattr(ban, "monotonic", lambda: clock[0])
        monkeypatch.setattr(invite, "monotonic", lambda: clock[0])
        plugin, account, _, native = fixture()
        async def elapsed(request):
            if type(request) is USER: clock[0] = 125.0
        native.request_hook = elapsed
        assert (await preview(plugin, account, native)).can_set
        assert account.data["chat_settings_work"]["member_ban_view"]["expires"] == 160
        before = len(native.calls)
        clock[0] = 161
        with pytest.raises(rpc.PluginError): await apply(plugin, account, native)
        assert len(native.calls) == before and not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("version", ["1.4.0", "1.5.0"])
@pytest.mark.parametrize("banned", [True, False])
def test_actual_sdk_raw_boundary_handshake_literal_empty_and_pure_events(tmp_path, version, banned):
    root = Path(__file__).resolve().parents[1]
    bootstrap = """
import sys
sys.path.insert(0, 'tests')
from group_member_ban_native import GroupMemberBanStub
from telegram_plugin.plugin import TelegramPlugin
TelegramPlugin(factory=GroupMemberBanStub).run()
"""
    with FakeCore([sys.executable, "-c", bootstrap], plugin_dir=root, tmp=tmp_path,
                  env={**os.environ, "HOME": str(tmp_path / "home")}, check=schema_check(root.parents[1] / "schemas")) as core:
        caps = core.initialize(api_version=version)["capabilities"]
        assert caps.get("members.ban.preview") is (True if version == "1.5.0" else None)
        assert caps.get("members.ban") is (True if version == "1.5.0" else None)
        core.start("a", {"api_id": 271 if banned else 272}, {"api_hash": "fedcba98765432100123456789abcdef"})
        core.event("status", account_id="a", state="connected")
        before = len(core.all_events)
        pair = {"account_id": "a", "chat_id": "-1000000000008", "user_id": "17"}
        p = {**pair, "banned": banned}
        if version == "1.4.0":
            assert core.error(ban.PREVIEW, pair)["data"]["code"] == "NOT_SUPPORTED"
            assert core.error(ban.METHOD, p)["data"]["code"] == "NOT_SUPPORTED"
        else:
            assert core.error(ban.METHOD, p)["data"]["code"] == "UNAVAILABLE"
            assert core.call(ban.PREVIEW, pair)["can_set"] is True
            # Bypass only outbound validation for intentionally malformed raw
            # requests; FakeCore still validates the handler's error responses.
            for key in ("context", "rights", "user_ids", "topic_id", "dry_run", "revoke"):
                assert core.error(ban.METHOD, {**p, key: None}, check=False)["data"]["code"] == "INVALID_PARAMS"
                assert core.error(ban.PREVIEW, {**pair, key: None}, check=False)["data"]["code"] == "INVALID_PARAMS"
            for until in ("1970-01-01T00:00:00Z", "2030-01-01T00:00:00Z", 0, False):
                assert core.error(ban.METHOD, {**p, "until": until}, check=False)["data"]["code"] == "INVALID_PARAMS"
            assert core.call(ban.METHOD, {**p, "until": None}) == {}
            assert core.error(ban.METHOD, p)["data"]["code"] == "UNAVAILABLE"
        assert len(core.all_events) == before
        assert core.shutdown() == 0


def test_four_actual_native_slots_are_shared_and_not_released_by_lost_preview_callers():
    async def run():
        plugin, owners, releases = None, [], []
        for index in range(4):
            plugin, account, _, native = fixture(name=f"held-{index}", plugin=plugin)
            entered, release = asyncio.Event(), asyncio.Event()
            async def hold(request, entered=entered, release=release):
                if type(request) is USER:
                    entered.set(); await release.wait()
            native.request_hook = hold
            task = asyncio.create_task(preview(plugin, account, native))
            await entered.wait(); task.cancel()
            with pytest.raises(rpc.PluginError): await task
            owners.append(account); releases.append(release)
        plugin, account, _, native = fixture(name="overflow", plugin=plugin)
        with pytest.raises(rpc.Unavailable): await preview(plugin, account, native)
        assert len(plugin._chat_settings_pool["accounts"]) == 4 and not native.calls
        for release in releases: release.set()
        await asyncio.gather(*(chat_flags.drain(owner) for owner in owners))
        assert not plugin._chat_settings_pool["accounts"]
    asyncio.run(asyncio.wait_for(run(), 5))


def test_first_fresh_self_cannot_replace_the_original_authenticated_status_identity():
    async def run():
        plugin, account, _, native = fixture()
        native.owner_hash = 9
        with pytest.raises(rpc.Unavailable): await preview(plugin, account, native)
        assert not native.calls
        native.owner_hash = 1
        account.data["chat_settings_self_key"] = None
        with pytest.raises(rpc.Unavailable): await preview(plugin, account, native)
        assert not native.calls
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("kind", ["basicGroup", "broadcast"])
def test_only_whole_supergroups_have_this_editor(kind):
    async def run():
        plugin, account, _, native = fixture(kind)
        view = await preview(plugin, account, native)
        assert view.state == "unavailable" and view.kind is None and not view.can_set
        with pytest.raises(rpc.Unavailable): await apply(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))
