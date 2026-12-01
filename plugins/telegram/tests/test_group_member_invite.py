"""ADR0063: bounded pure pair proof, exact pinned receipt and one attempt."""
import asyncio
import copy
import os
import sys
from dataclasses import replace
from pathlib import Path
from time import monotonic
from types import SimpleNamespace

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.testing import FakeCore, schema_check
from contact_hub_sdk.wire import to_wire
from telethon import errors as tg, functions, types as tl

from group_member_invite_native import MemberInviteNative, WRITES, ADD, INVITE, USER, MEMBER, PENDING, CONTACTS
from group_permissions_native import receive, wire_mask
from group_metadata_native import FULL, codec
from group_invite_native import exported
from stub import NOW
from telegram_plugin import chat_flags, group_member_invite as invite, permissions_wire
from test_group_metadata import fixture as metadata_fixture, read, title, about


def fixture(kind="supergroup", name="a", plugin=None):
    plugin, account, client, _ = metadata_fixture(kind, name, plugin)
    plugin.core_api_version = (1, 4, 0)
    plugin.capabilities["members.invite.preview"] = True
    if plugin.init_params is None:
        plugin.init_params = dto.InitializeParams(api_version="1.4.0", core_version="test", plugin_dir=".", locale="en", log_level="error")
    native = MemberInviteNative(kind)
    client.side_effect = native.__call__
    client.get_me.side_effect = native.me
    client.get_input_entity.side_effect = native.resolve
    return plugin, account, client, native


async def preview(plugin, account, native, selected="17"):
    return await plugin.member_preview_invite(account, dto.MembersPreviewInviteParams(account_id=account.id, chat_id=native.chat_id, user_id=selected))


async def add(plugin, account, native, selected="17"):
    return await plugin.member_invite(account, dto.MembersInviteParams(account_id=account.id, chat_id=native.chat_id, user_ids=[selected]))


def writes(native):
    return [request for request in native.calls if type(request) in WRITES]


def unknown(error):
    assert error.data.get("outcome") == "unknown" and error.data.get("retry_safe") is False


@pytest.mark.parametrize("kind", ["basicGroup", "supergroup", "forum"])
@pytest.mark.parametrize("absence", ["left", "not_participant"])
def test_pure_preview_one_pinned_attempt_and_genuine_readback(kind, absence):
    async def run():
        plugin, account, client, native = fixture("supergroup" if kind == "forum" else kind)
        if kind == "forum": native.entity.forum = True
        native.absence_error = absence == "not_participant"
        native.full.exported_invite = exported()
        view = await preview(plugin, account, native)
        assert to_wire(view) == {"chat_id": native.chat_id, "user_id": "17", "title": "Original", "user_label": "Chosen Contact",
            "kind": native.kind, "eligibility": "eligible", "can_invite": True}
        assert not writes(native) and native.full_calls == 1
        original = account.data["chat_settings_work"]["member_invite_view"]["snapshot"]
        assert original.metadata.raw_full.exported_invite is None and original.metadata.default_rights_wire == (0, 0)
        assert to_wire(await add(plugin, account, native)) == {"failed": []}
        assert len(writes(native)) == 1 and native.full_calls == 3
        assert writes(native)[0].CONSTRUCTOR_ID == (0xcbc6d107 if kind == "basicGroup" else 0xc9e33d54)
        assert sum(type(request) is USER for request in native.calls) == 3
        assert sum(type(request) is PENDING for request in native.calls) == 3
        assert sum(type(request) is MEMBER for request in native.calls) == (0 if kind == "basicGroup" else 3)
        assert type(await receive(bytes(tl.messages.InvitedUsers(tl.Updates([], [], [], NOW, 1), [])), writes(native)[0])) is tl.messages.InvitedUsers
        assert all(not call.kwargs.get("input_peer") for call in client.get_me.await_args_list)
        assert not any("Edit" in type(request).__name__ or "Export" in type(request).__name__ for request in native.calls)
        account.conversations_upsert.assert_not_awaited()
        with pytest.raises(rpc.Unavailable): await add(plugin, account, native)
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("flags", [{}, {"premium_would_allow_invite": True}, {"premium_required_for_pm": True},
    {"premium_would_allow_invite": True, "premium_required_for_pm": True}])
@pytest.mark.parametrize("kind", ["basicGroup", "supergroup"])
def test_rich_missing_is_exact_failure_without_readback_or_fallback(kind, flags):
    async def run():
        plugin, account, _, native = fixture(kind)
        await preview(plugin, account, native)
        native.missing = flags
        assert to_wire(await add(plugin, account, native)) == {"failed": ["17"]}
        assert len(writes(native)) == 1 and native.full_calls == 2
        assert native.role == "left"
        with pytest.raises(rpc.Unavailable): await add(plugin, account, native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("kind", ["basicGroup", "supergroup"])
@pytest.mark.parametrize("right,allowed", [("creator", True), ("invite_users", True), ("change_info", False),
    ("ban_users", False), ("member", False), ("default", False)])
def test_fresh_creator_or_invite_users_only(kind, right, allowed):
    async def run():
        plugin, account, _, native = fixture(kind)
        native.entity.creator = right == "creator"
        native.entity.admin_rights = tl.ChatAdminRights(**{right: True}) if right in ("invite_users", "change_info", "ban_users") else None
        view = await preview(plugin, account, native)
        assert view.can_invite is allowed
        if allowed: await add(plugin, account, native)
        else:
            assert view.eligibility == "unavailable"
            with pytest.raises(rpc.Unavailable): await add(plugin, account, native)
        assert len(writes(native)) == int(allowed)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("kind", ["basicGroup", "supergroup"])
@pytest.mark.parametrize("role", ["ordinary", "admin", "restricted", "banned"])
def test_already_present_or_banned_never_issues_proof(kind, role):
    async def run():
        plugin, account, _, native = fixture(kind)
        native.role = role
        if kind == "basicGroup":
            if role in ("restricted", "banned"): return
            native.full.participants.participants = [tl.ChatParticipant(17, 100, NOW) if role == "ordinary" else tl.ChatParticipantAdmin(17, 100, NOW)]
        view = await preview(plugin, account, native)
        assert view.eligibility == ("unavailable" if role == "banned" else "already_member") and not view.can_invite
        assert account.data["chat_settings_work"]["member_invite_view"] is None
        with pytest.raises(rpc.Unavailable): await add(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["bot", "deleted", "min", "self", "not-contact", "blocked", "nameless", "pending", "full-pending", "join-request", "public", "linked", "default-unknown"])
def test_known_exclusions_have_no_actionable_proof(defect):
    async def run():
        plugin, account, _, native = fixture()
        if defect in ("bot", "deleted", "min"):
            setattr(native.user, defect, True)
            if defect == "bot": native.user.bot_info_version = 1
        elif defect == "self": native.user.is_self = True
        elif defect == "not-contact": native.user.contact = False
        elif defect == "blocked": native.user_full.blocked = True
        elif defect == "nameless": native.user.first_name = native.user.last_name = None
        elif defect == "pending": native.pending_count = 1
        elif defect == "full-pending":
            # The pinned Full constructor shares one flag for both fields.
            native.full.requests_pending, native.full.recent_requesters = 1, []
        elif defect == "join-request": native.entity.join_request = True
        elif defect == "public": native.entity.username = "public"
        elif defect == "linked": native.full.linked_chat_id = 9
        elif defect == "default-unknown": native.full_mask = 1 << 9
        view = await preview(plugin, account, native)
        assert not view.can_invite and view.eligibility == "unavailable"
        assert account.data["chat_settings_work"]["member_invite_view"] is None
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["hash", "user-id", "user-full-id", "user-empty", "user-duplicate", "user-flag", "user-name", "user-size", "pending-zero-row", "pending-type", "member-foreign", "member-no-user", "member-duplicate-user", "basic-duplicate", "basic-forbidden", "basic-foreign", "basic-partial-family"])
def test_foreign_malformed_or_partial_native_evidence_cannot_be_absence(defect):
    async def run():
        plugin, account, _, native = fixture("basicGroup" if defect.startswith("basic") else "supergroup")
        async def change_user(result):
            if defect == "hash": result.users[0].access_hash += 1
            elif defect == "user-id": result.users[0].id = 18
            elif defect == "user-full-id": result.full_user.id = 18
            elif defect == "user-empty": result.users[0] = tl.UserEmpty(17)
            elif defect == "user-duplicate": result.users.append(copy.deepcopy(result.users[0]))
            elif defect == "user-flag": result.users[0].contact = 1
            elif defect == "user-name": result.users[0].first_name = "bad\0name"
            elif defect == "user-size": result.full_user.about = "x" * (1024**2)
            return result
        native.user_hook = change_user
        async def change_pending(result):
            if defect == "pending-zero-row": result.users = [codec(native.user)]
            return False if defect == "pending-type" else result
        native.pending_hook = change_pending
        async def change_member(result):
            if defect == "member-foreign": result.participant.peer = tl.PeerUser(18)
            elif defect == "member-no-user": result.users = []
            elif defect == "member-duplicate-user": result.users.append(copy.deepcopy(result.users[0]))
            return result
        native.member_hook = change_member
        if defect == "basic-duplicate": native.full.participants.participants = [tl.ChatParticipant(18, 100, NOW)] * 2
        elif defect == "basic-forbidden": native.full.participants = tl.ChatParticipantsForbidden(8)
        elif defect == "basic-foreign": native.full.participants.chat_id = 9
        elif defect == "basic-partial-family": native.full.participants.participants = [tl.ChannelParticipant(18, NOW)]
        if defect == "basic-forbidden":
            assert not (await preview(plugin, account, native)).can_invite
        else:
            with pytest.raises(rpc.PluginError): await preview(plugin, account, native)
        assert account.data["chat_settings_work"]["member_invite_view"] is None and not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["title", "about", "hash", "user-hash", "user-name", "contact", "blocked", "premium", "default", "ttl", "slow", "notify", "admin", "self-hash", "absence", "joined"])
def test_preflight_drift_refuses_before_one_mutation(defect):
    async def run():
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        if defect == "title": native.entity.title = "Renamed"
        elif defect == "about": native.full.about = "Changed"
        elif defect == "hash": native.entity.access_hash = 2
        elif defect == "user-hash": native.user.access_hash = 78
        elif defect == "user-name": native.user.first_name = "Changed"
        elif defect == "contact": native.user.contact = False
        elif defect == "blocked": native.user_full.blocked = True
        elif defect == "premium": native.user.premium = True
        elif defect == "default": native.full_mask = 1 << 15
        elif defect == "ttl": native.full.ttl_period = 60
        elif defect == "slow": native.full.slowmode_seconds = 5
        elif defect == "notify": native.full.notify_settings.silent = True
        elif defect == "admin": native.entity.admin_rights = tl.ChatAdminRights(invite_users=True)
        elif defect == "self-hash": native.owner_hash = 2
        elif defect == "absence": native.absence_error = True
        elif defect == "joined": native.role = "ordinary"
        with pytest.raises(rpc.PluginError) as caught: await add(plugin, account, native)
        assert not caught.value.data.get("outcome") and not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["bare", "short", "empty", "foreign", "sender", "multi", "duplicate", "reply", "action", "seq", "missing-foreign", "missing-flag", "missing-duplicate", "missing-contradiction", "target-row", "user-row", "delete", "readback-left", "readback-admin", "readback-title", "readback-pending"])
def test_possible_dispatch_with_bad_ack_or_readback_is_persistent_unknown(defect):
    async def run():
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        def changed(reply):
            if defect == "bare": return reply.updates
            if defect == "short": reply.updates = tl.UpdateShort(reply.updates.updates[0], NOW)
            elif defect == "empty": reply.updates.updates = []
            elif defect == "foreign": reply.updates.updates[0].message.peer_id = tl.PeerChannel(9)
            elif defect == "sender": reply.updates.updates[0].message.from_id = tl.PeerUser(101)
            elif defect == "multi": reply.updates.updates[0].message.action.users = [17, 18]
            elif defect == "duplicate": reply.updates.updates *= 2
            elif defect == "reply": reply.updates.updates[0].message.reply_to = tl.MessageReplyHeader(1, forum_topic=True)
            elif defect == "action": reply.updates.updates[0].message.action = tl.MessageActionChatDeleteUser(17)
            elif defect == "seq": reply.updates.seq = True
            elif defect == "missing-foreign": reply.missing_invitees = [codec(tl.MissingInvitee(18))]
            elif defect == "missing-flag": reply.missing_invitees = [tl.MissingInvitee(17, premium_would_allow_invite=1)]
            elif defect == "missing-duplicate": reply.missing_invitees = [codec(tl.MissingInvitee(17))] * 2
            elif defect == "missing-contradiction": reply.missing_invitees = [codec(tl.MissingInvitee(17))]
            elif defect == "target-row": reply.updates.chats[0].username = "became_public"
            elif defect == "user-row": reply.updates.users[0].first_name = "Other"
            elif defect == "delete": reply.updates.updates.append(tl.UpdateDeleteChannelMessages(8, [33], 1, 1))
            return reply
        native.reply_hook = changed
        def after(state):
            if defect == "readback-left": state.role = "left"
            elif defect == "readback-admin": state.role = "admin"
            elif defect == "readback-title": state.entity.title = "Changed"
            elif defect == "readback-pending": state.pending_count = 1
        native.after_write = after
        with pytest.raises(rpc.PluginError) as caught: await add(plugin, account, native)
        unknown(caught.value)
        assert len(writes(native)) == 1
        with pytest.raises(rpc.Unavailable): await add(plugin, account, native)
        assert len(writes(native)) == 1
        account.conversations_upsert.assert_not_awaited()
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("error", [tg.UserPrivacyRestrictedError, tg.UserNotMutualContactError, tg.UserKickedError,
    tg.UserAlreadyParticipantError, tg.InviteRequestSentError, rpc.Forbidden, OSError])
def test_exact_typed_request_denials_refuse_but_pending_and_translated_errors_stay_unknown(error):
    async def run():
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        native.reject = error if issubclass(error, tg.RPCError) else error()
        with pytest.raises(rpc.PluginError) as caught: await add(plugin, account, native)
        if error in (tg.UserPrivacyRestrictedError, tg.UserNotMutualContactError, tg.UserKickedError, tg.UserAlreadyParticipantError):
            assert caught.value.code == "FORBIDDEN" and not caught.value.data.get("outcome")
        else: unknown(caught.value)
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("version", [None, "1.3.0", "2.4.0", "invalid", "1.04.0"])
def test_actual_initialize_api_gate_preserves_other_features_and_never_uses_invite_only(version):
    async def run():
        plugin, account, _, native = fixture()
        if version is None: plugin.init_params = None
        else: plugin.init_params = replace(plugin.init_params, api_version=version)
        with pytest.raises(rpc.NotSupported): await preview(plugin, account, native)
        with pytest.raises(rpc.NotSupported): await add(plugin, account, native)
        assert not native.calls
        assert (await read(plugin, account, native)).title == "Original"
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("capability", invite.CAPS)
@pytest.mark.parametrize("value", [False, {}, None, 1])
def test_all_invitation_caps_are_exact_boolean_and_original(capability, value):
    async def run():
        plugin, account, _, native = fixture()
        plugin.capabilities[capability] = value
        with pytest.raises(rpc.NotSupported): await preview(plugin, account, native)
        assert not native.calls
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("users", [[], ["17", "18"], ["17", "17"], [17], [True], ["017"], ["0"], ["-17"], [None], None])
def test_single_canonical_raw_subset_before_network(users):
    async def run():
        plugin, account, _, native = fixture()
        with pytest.raises(rpc.InvalidParams):
            await plugin.member_invite(account, SimpleNamespace(account_id="a", chat_id=native.chat_id, user_ids=users))
        assert not native.calls
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("extra", ["fwd_limit", "history", "rights", "banned", "until", "topic_id", "dry_run", "context", "access_hash"])
def test_direct_object_extras_never_enter_lane(extra):
    async def run():
        plugin, account, _, native = fixture()
        for method, fields in ((plugin.member_invite, {"user_ids": ["17"]}), (plugin.member_preview_invite, {"user_id": "17"})):
            with pytest.raises(rpc.InvalidParams):
                await method(account, SimpleNamespace(account_id="a", chat_id=native.chat_id, **fields, **{extra: None}))
        assert not native.calls
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("operation", ["read", "failed-read", "flags", "ttl", "title", "about", "slow", "link", "permissions", "contacts", "failed-contacts", "preview"])
def test_every_shared_admission_invalidates_pair_before_replacement(operation):
    async def run():
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        old = account.data["chat_settings_work"]["member_invite_view"]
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
                if operation == "failed-contacts":
                    async def fail_contacts(request):
                        if type(request) is CONTACTS: raise OSError()
                    native.request_hook = fail_contacts
                await plugin.contacts_list(account, dto.AccountParams(account_id="a"))
            else: await preview(plugin, account, native)
        except rpc.PluginError: pass
        assert account.data["chat_settings_work"]["member_invite_view"] is not old
        if operation != "preview":
            with pytest.raises(rpc.Unavailable): await add(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_fifth_family_shares_capacity_without_live_eviction():
    async def run():
        plugin = None
        retained = []
        for index in range(64):
            plugin, account, _, native = fixture(name=f"isolated-{index}", plugin=plugin)
            assert (await preview(plugin, account, native)).can_invite
            retained.append(account.data["chat_settings_work"]["member_invite_view"])
        assert invite.proof_count(plugin) == 64
        plugin, account, _, native = fixture(name="overflow", plugin=plugin)
        view = await preview(plugin, account, native)
        assert not view.can_invite and view.title == "Original" and invite.proof_count(plugin) == 64
        # A normal settings read must count the fifth family before issuing its
        # own title/slow/default proofs.
        view = await read(plugin, account, native)
        assert view.ext["telegram"]["group_metadata"]["can_edit_title"] is False
        assert all(plugin.accounts[f"isolated-{index}"].data["chat_settings_work"]["member_invite_view"] is proof for index, proof in enumerate(retained))
    asyncio.run(asyncio.wait_for(run(), 10))


@pytest.mark.parametrize("stage", ["preview", "preflight", "dispatch"])
def test_caller_loss_holds_actual_slot_account_lane_and_sync_lock_until_settlement(stage):
    async def run():
        plugin, account, _, native = fixture()
        if stage != "preview": await preview(plugin, account, native)
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            expected = USER if stage == "preview" else FULL[1] if stage == "preflight" else INVITE
            if type(request) is expected:
                entered.set(); await release.wait()
        native.request_hook = hold
        task = asyncio.create_task(preview(plugin, account, native) if stage == "preview" else add(plugin, account, native))
        await entered.wait(); task.cancel()
        with pytest.raises(rpc.PluginError) as caught: await task
        if stage == "dispatch": unknown(caught.value)
        else: assert not caught.value.data.get("outcome")
        assert plugin._chat_settings_pool["accounts"] == {"a"} and account.data["sync_lock"].locked()
        with pytest.raises(rpc.Unavailable): await plugin.contacts_list(account, dto.AccountParams(account_id="a"))
        assert account.data["chat_settings_tasks"]
        draining = asyncio.create_task(chat_flags.drain(account))
        await asyncio.sleep(0); assert not draining.done()
        release.set(); await draining; await asyncio.sleep(0)
        assert not plugin._chat_settings_pool["accounts"] and not account.data["sync_lock"].locked()
        assert not account.data["chat_settings_work"]["member_invite_view"]
        assert len(writes(native)) == int(stage == "dispatch")
    asyncio.run(asyncio.wait_for(run(), 5))


def test_actual_four_plugin_slots_include_contact_reads_and_drain_lost_callers():
    async def run():
        plugin = None
        jobs, releases, owners = [], [], []
        for index in range(4):
            plugin, account, _, native = fixture(name=f"isolated-{index}", plugin=plugin)
            entered, release = asyncio.Event(), asyncio.Event()
            async def hold(request, entered=entered, release=release):
                if type(request) is CONTACTS: entered.set(); await release.wait()
            native.request_hook = hold
            task = asyncio.create_task(plugin.contacts_list(account, dto.AccountParams(account_id=account.id)))
            await entered.wait(); task.cancel()
            with pytest.raises(rpc.PluginError): await task
            jobs.append(task); releases.append(release); owners.append(account)
        plugin, account, _, native = fixture(name="overflow", plugin=plugin)
        with pytest.raises(rpc.Unavailable): await preview(plugin, account, native)
        assert len(plugin._chat_settings_pool["accounts"]) == 4
        for release in releases: release.set()
        await asyncio.gather(*(chat_flags.drain(owner) for owner in owners))
        assert not plugin._chat_settings_pool["accounts"]
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["stop", "client", "account", "self", "caps", "caps-value", "api", "handshake"])
@pytest.mark.parametrize("dispatched", [False, True])
def test_original_run_loss_surrounds_await_and_never_adopts_replacement(defect, dispatched):
    async def run():
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        entered, release = asyncio.Event(), asyncio.Event()
        async def hold(request):
            if type(request) is (INVITE if dispatched else USER): entered.set(); await release.wait()
        native.request_hook = hold
        task = asyncio.create_task(add(plugin, account, native)); await entered.wait()
        if defect == "stop": chat_flags.invalidate(account); account.running = False
        elif defect == "client": account.data["client"] = object()
        elif defect == "account": plugin.accounts[account.id] = SimpleNamespace(id=account.id, data={})
        elif defect == "self": native.owner_hash = 9
        elif defect == "caps": plugin.capabilities = copy.deepcopy(plugin.capabilities)
        elif defect == "caps-value": plugin.capabilities["members.invite"] = False
        elif defect == "api": plugin.core_api_version = (1, 5, 0)
        elif defect == "handshake": plugin.init_params = replace(plugin.init_params)
        draining = asyncio.create_task(chat_flags.drain(account)); await asyncio.sleep(0)
        assert not draining.done()
        release.set()
        with pytest.raises(rpc.PluginError) as caught: await task
        if dispatched: unknown(caught.value)
        else: assert not caught.value.data.get("outcome")
        await draining
        assert len(writes(native)) == int(dispatched) and not plugin._chat_settings_pool["accounts"]
    asyncio.run(asyncio.wait_for(run(), 5))


def test_read_start_expiry_and_no_implicit_authority_renewal(monkeypatch):
    async def run():
        clock = [100.0]
        monkeypatch.setattr(chat_flags, "monotonic", lambda: clock[0])
        monkeypatch.setattr(invite, "monotonic", lambda: clock[0])
        plugin, account, _, native = fixture()
        async def elapsed(request):
            if type(request) is USER: clock[0] = 125.0
        native.request_hook = elapsed
        assert (await preview(plugin, account, native)).can_invite
        assert account.data["chat_settings_work"]["member_invite_view"]["expires"] == 160
        before = len(native.calls)
        clock[0] = 161.0
        with pytest.raises(rpc.PluginError): await add(plugin, account, native)
        assert len(native.calls) == before and not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_existing_receive_provenance_required_without_normalizing_legacy_defaults():
    async def run():
        for mask in (1 << 2, 1 << 3, 1 << 25, permissions_wire.MASK & ~1):
            plugin, account, _, native = fixture()
            native.full_mask = mask
            view = await preview(plugin, account, native)
            assert view.can_invite
            before = bytes(native.entity.default_banned_rights)
            # Full's raw mask is injected independently of the synthetic entity;
            # omit optional ACK chats rather than report that entity's zero mask.
            native.return_ack_chats = False
            def without_chats(reply):
                assert reply.updates.chats == []
                assert [user.id for user in reply.updates.users] == [17]
                return reply
            native.reply_hook = without_chats
            assert to_wire(await add(plugin, account, native)) == {"failed": []}
            assert bytes(native.entity.default_banned_rights) == before
        plugin, account, _, native = fixture()
        async def copied(result):
            result.chats[0].default_banned_rights = copy.deepcopy(result.chats[0].default_banned_rights)
            return result
        native.full_hook = copied
        assert not (await preview(plugin, account, native)).can_invite
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("version", ["1.3.0", "1.4.0"])
def test_actual_sdk_api_gate_raw_extra_validation_and_exact_result_without_events(tmp_path, version):
    root = Path(__file__).resolve().parents[1]
    bootstrap = """
import sys
sys.path.insert(0, 'tests')
from group_member_invite_native import GroupMemberInviteStub
from telegram_plugin.plugin import TelegramPlugin
TelegramPlugin(factory=GroupMemberInviteStub).run()
"""
    with FakeCore([sys.executable, "-c", bootstrap], plugin_dir=root, tmp=tmp_path,
                  env={**os.environ, "HOME": str(tmp_path / "home")}, check=schema_check(root.parents[1] / "schemas")) as core:
        caps = core.initialize(api_version=version)["capabilities"]
        assert caps.get("members.invite.preview") is (True if version == "1.4.0" else None)
        core.start("a", {"api_id": 261}, {"api_hash": "fedcba98765432100123456789abcdef"})
        core.event("status", account_id="a", state="connected")
        before = len(core.all_events)
        pair = {"account_id": "a", "chat_id": "-8", "user_id": "17"}
        p = {"account_id": "a", "chat_id": "-8", "user_ids": ["17"]}
        if version == "1.3.0":
            assert core.error(invite.PREVIEW, pair)["data"]["code"] == "NOT_SUPPORTED"
            assert core.error(invite.METHOD, p)["data"]["code"] == "NOT_SUPPORTED"
        else:
            assert core.call(invite.PREVIEW, pair)["can_invite"] is True
            for key in ("context", "topic_id", "fwd_limit", "dry_run"):
                assert core.error(invite.METHOD, {**p, key: None})["data"]["code"] == "INVALID_PARAMS"
            assert core.call(invite.METHOD, p) == {"failed": []}
            assert core.error(invite.METHOD, p)["data"]["code"] == "UNAVAILABLE"
        assert len(core.all_events) == before
        assert core.shutdown() == 0


def test_missing_user_reply_still_requires_original_identity_through_final_settlement():
    async def run():
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        native.missing = {}
        async def changed(user):
            if writes(native): user.access_hash = 9
            return user
        native.me_hook = changed
        with pytest.raises(rpc.PluginError) as caught: await add(plugin, account, native)
        unknown(caught.value)
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("kind", ["basicGroup", "supergroup"])
def test_pinned_liveness_fields_and_patched_service_constructor_reach_native_gates(kind):
    async def run():
        plugin, account, _, native = fixture(kind)
        # A decoded Channel does not have the basic-Chat deactivated field.
        entity = codec(native.entity)
        assert hasattr(entity, "deactivated") is (kind == "basicGroup")
        observed = await preview(plugin, account, native)
        assert observed.can_invite
        assert any(type(request) is USER for request in native.calls)
        # The production patched class has a different positional signature;
        # keyword action must survive the actual pinned receive decoder.
        event = native.join_event()
        assert type(event.message.action) is tl.MessageActionChatAddUser
        assert event.message.message is None
        received = await receive(bytes(tl.messages.InvitedUsers(
            tl.Updates([event], [], [], NOW, 1), [])), ADD(8, tl.InputUser(17, 77), 0))
        assert received.updates.updates[0].message.action.users == [17]
        if kind == "basicGroup":
            native.entity.deactivated = True
            denied = await preview(plugin, account, native)
            assert denied.eligibility == "unavailable" and not denied.can_invite
        else:
            native.entity.left = True
            denied = await preview(plugin, account, native)
            assert denied.eligibility == "unavailable" and not denied.can_invite
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))
