"""ADR0065 native source regressions; execution belongs to combined cloud CI."""
import asyncio
import copy
import os
import struct
import sys
from dataclasses import replace
from datetime import timedelta
from pathlib import Path
from time import monotonic
from types import SimpleNamespace

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.testing import FakeCore, schema_check
from contact_hub_sdk.wire import to_wire
from telethon import errors as tg, types as tl

from group_member_admin_native import MemberAdminNative, EDIT, USER, MEMBER, BASE, admin_rights
from group_metadata_native import FULL, codec
from stub import NOW
from telegram_plugin import chat_flags, group_member_admin as admin, group_member_invite as invite, permissions_wire as wire
from test_group_metadata import fixture as metadata_fixture, read, title, about


def fixture(kind="supergroup", name="a", plugin=None):
    plugin, account, client, _ = metadata_fixture(kind, name, plugin)
    plugin.core_api_version = (1, 6, 0)
    if plugin.init_params is None:
        plugin.init_params = dto.InitializeParams(api_version="1.6.0", core_version="test", plugin_dir=".", locale="en", log_level="error")
    plugin.capabilities.update({"members.admin": True, "members.admin.preview": True,
        "members.ban": True, "members.ban.preview": True, "members.invite.preview": True})
    native = MemberAdminNative(kind)
    account.data["chat_settings_self_key"] = (native.owner, native.owner_hash)
    account.data["chat_settings_ready"] = True
    client.side_effect, client.get_me.side_effect, client.get_input_entity.side_effect = native.__call__, native.me, native.resolve
    return plugin, account, client, native


async def preview(plugin, account, native, selected="17"):
    return await plugin.member_preview_admin(account, dto.MembersPreviewAdminParams(account_id=account.id, chat_id=native.chat_id, user_id=selected))


def promotion(**changes):
    return {**dict.fromkeys(admin.KEYS, False), "other": True, **changes}


async def apply(plugin, account, native, operation="promote", rights=None):
    values = {"account_id": account.id, "chat_id": native.chat_id, "user_id": "17", "admin": operation != "demote"}
    if operation != "demote":
        values["rights"] = rights if rights is not None else promotion(change_info=True) if operation == "promote" else {"change_info": False}
    return await plugin.member_set_admin(account, dto.MembersSetAdminParams(**values))


def writes(native):
    return [request for request in native.calls if type(request) is EDIT]


def unknown(error):
    assert error.data.get("outcome") == "unknown" and error.data.get("retry_safe") is False


@pytest.mark.parametrize("kind", ["supergroup", "forum"])
@pytest.mark.parametrize("operation", ["promote", "edit", "demote"])
@pytest.mark.parametrize("actor", ["creator", "admin"])
def test_one_exact_raw_transition_rank_omission_received_ack_and_genuine_readback(kind, operation, actor):
    async def run():
        plugin, account, client, native = fixture(kind)
        native.role = "member" if operation == "promote" else "admin"
        if actor == "admin":
            native.entity.creator, native.self_kind = False, "admin"
            native.entity.admin_rights = native.self_rights
        # Administrator operations have no hidden chat.get/contact dependency.
        plugin.capabilities["chat.get"] = plugin.capabilities["contacts.list"] = False
        original = (bytes(native.entity), bytes(native.full), bytes(native.user), bytes(native.user_full))
        view = await preview(plugin, account, native)
        assert view.state == ("member" if operation == "promote" else "admin") and view.can_set
        assert view.can_demote is (operation != "promote") and view.rank is None
        assert view.user_label == "Chosen Member" and native.user.contact is False
        assert to_wire(view.grantable) == {key: key != "manage_topics" or kind == "forum" for key in admin.KEYS}
        before = native.target_reads
        assert await apply(plugin, account, native, operation) == {}
        assert native.target_reads == before + 2 and native.self_reads == 3
        request, = writes(native)
        assert request.channel == tl.InputChannel(8, 1) and request.user_id == tl.InputUser(17, 77)
        assert request.rank is None and struct.unpack_from("<I", native.raw_requests[0], 4)[0] == 0
        mask = wire.admin_evidence(request.admin_rights)
        assert mask == (BASE | 1 if operation == "promote" else BASE if operation == "edit" else 0)
        assert native.participant_date == (NOW if operation == "edit" else native.transition_date)
        assert (bytes(native.entity), bytes(native.full), bytes(native.user), bytes(native.user_full)) == original
        account.conversations_upsert.assert_not_awaited()
        assert all(type(request) in (*FULL, USER, MEMBER, EDIT) for request in native.calls)
        assert all(not call.kwargs.get("input_peer") for call in client.get_me.await_args_list)
        with pytest.raises(rpc.Unavailable):
            await apply(plugin, account, native, operation)
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("key", admin.KEYS)
@pytest.mark.parametrize("value", [True, False])
def test_all_eight_positive_bit_mappings_preserve_every_unsubmitted_flag(key, value):
    async def run():
        plugin, account, _, native = fixture("forum")
        native.role = "admin"
        native.target_mask = BASE | (0 if value else 1 << wire.ADMIN_FIELDS[key])
        await preview(plugin, account, native)
        assert await apply(plugin, account, native, "edit", {key: value}) == {}
        request, = writes(native)
        assert wire.admin_evidence(request.admin_rights) == BASE | ((1 << wire.ADMIN_FIELDS[key]) if value else 0)
        assert request.admin_rights.other is True
        assert all(getattr(request.admin_rights, field) is False for field in wire.ADMIN_FIELDS if field not in (key, "other"))
    asyncio.run(asyncio.wait_for(run(), 5))


def test_explicit_base_only_promotion_and_clear_optional_privileges_remain_admin():
    async def run():
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        assert await apply(plugin, account, native, "promote", promotion()) == {}
        assert native.role == "admin" and native.target_mask == BASE
        native.target_mask |= 1
        await preview(plugin, account, native)
        assert await apply(plugin, account, native, "edit", dict.fromkeys(admin.KEYS, False)) == {}
        assert native.role == "admin" and native.target_mask == BASE
    asyncio.run(asyncio.wait_for(run(), 5))


def test_validated_member_admin_online_usage_counters_do_not_become_cas_predicates():
    async def run():
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        native.entity.participants_count = 30
        for key in ("participants_count", "admins_count", "kicked_count", "banned_count", "online_count"):
            setattr(native.full, key, 20)
        assert await apply(plugin, account, native) == {}
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("rank", ["", "Literal <rank> 😀"])
def test_rank_is_literal_preserved_on_edit_and_any_presence_refuses_demotion(rank):
    async def run():
        plugin, account, _, native = fixture()
        native.role, native.rank = "admin", rank
        view = await preview(plugin, account, native)
        assert view.can_set and not view.can_demote and view.rank == rank
        with pytest.raises(rpc.Forbidden):
            await apply(plugin, account, native, "demote")
        assert not writes(native)
        await preview(plugin, account, native)
        assert await apply(plugin, account, native, "edit") == {}
        assert native.rank == rank and writes(native)[0].rank is None
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", [*set(wire.ADMIN_FIELDS) - {*admin.KEYS, "other"}, "other-false", "nonforum-topics",
    "target-unknown", "target-copied", "self-unknown", "self-copied", "group-unknown", "group-copied",
    "self-no-other", "self-no-add-admins", "self-role-mismatch", "target-exceeds-actor", "uneditable",
    "target-self", "inviter", "creator", "self", "restricted", "banned", "left", "member-rank", "subscription",
    "public", "linked", "community", "mono", "giga", "pending", "pending-omitted", "join-request", "migrated",
    "bot", "blank-label", "no-authority", "self-banned", "default-unknown"])
def test_unsupported_profiles_roles_scope_or_missing_receive_evidence_are_readonly(defect):
    async def run():
        plugin, account, _, native = fixture()
        native.role = "admin"
        unsupported = set(wire.ADMIN_FIELDS) - {*admin.KEYS, "other"}
        if defect in unsupported:
            native.target_mask |= 1 << wire.ADMIN_FIELDS[defect]
        elif defect == "other-false": native.target_mask &= ~BASE
        elif defect == "nonforum-topics": native.target_mask |= 1 << wire.ADMIN_FIELDS["manage_topics"]
        elif defect == "target-unknown": native.target_raw_mask = native.target_mask | (1 << 8)
        elif defect == "self-unknown": native.self_raw_mask = wire.ADMIN_MASK | (1 << 8)
        elif defect == "group-unknown":
            native.entity.admin_rights = native.self_rights
            native.group_raw_mask = wire.ADMIN_MASK | (1 << 8)
        elif defect in ("target-copied", "self-copied"):
            async def copied(result, own):
                if own is (defect == "self-copied"):
                    result.participant.admin_rights = copy.deepcopy(result.participant.admin_rights)
                return result
            native.member_hook = copied
        elif defect == "group-copied":
            native.entity.admin_rights = native.self_rights
            async def copied_full(result):
                result.chats[0].admin_rights = copy.deepcopy(result.chats[0].admin_rights)
                return result
            native.full_hook = copied_full
        elif defect in ("self-no-other", "self-no-add-admins", "target-exceeds-actor"):
            mask = wire.ADMIN_MASK & ~(BASE if defect == "self-no-other" else 1 << wire.ADMIN_FIELDS["add_admins"] if defect == "self-no-add-admins" else 1)
            native.self_rights = admin_rights(mask)
            native.entity.creator, native.self_kind, native.entity.admin_rights = False, "admin", native.self_rights
        elif defect == "self-role-mismatch": native.entity.creator = False
        elif defect == "uneditable": native.editable = False
        elif defect == "target-self":
            # Pinned ChannelParticipantAdmin couples self and inviter_id on
            # flags.1; exercise the unsupported received role, not a bad body.
            native.target_self, native.inviter = True, 99
            row = codec(native.participant())
            assert row.is_self is True and row.inviter_id == 99
        elif defect == "inviter": native.inviter = 99
        elif defect in ("creator", "self", "restricted", "banned", "left"): native.role = defect
        elif defect == "member-rank": native.role, native.rank = "member", ""
        elif defect == "subscription": native.role, native.subscription = "member", NOW
        elif defect == "public": native.entity.username = "public"
        elif defect == "linked": native.full.linked_chat_id = 9
        elif defect == "community": native.entity.linked_community_id = 9
        elif defect == "mono": native.entity.monoforum = True
        elif defect == "giga": native.entity.gigagroup = True
        elif defect == "pending": native.full.requests_pending = 1
        elif defect == "pending-omitted": native.full.requests_pending, native.full.recent_requesters = None, None
        elif defect == "join-request": native.entity.join_request = True
        elif defect == "migrated": native.full.migrated_from_chat_id, native.full.migrated_from_max_id = 9, 1
        elif defect == "bot": native.user.bot, native.user.bot_info_version = True, 1
        elif defect == "blank-label": native.user.first_name = native.user.last_name = None
        elif defect == "no-authority": native.entity.creator, native.self_kind = False, "member"
        elif defect == "self-banned": native.entity.banned_rights = tl.ChatBannedRights(NOW, view_messages=True)
        elif defect == "default-unknown":
            async def defaults(result):
                from telethon.extensions import BinaryReader
                result.chats[0].default_banned_rights = BinaryReader(struct.pack("<IIi", 0x9f120418, 1 << 9, 0)).tgread_object()
                return result
            native.full_hook = defaults
        view = await preview(plugin, account, native)
        assert not view.can_set and not view.can_demote and view.grantable is None
        if defect in unsupported | {"other-false", "nonforum-topics", "target-unknown", "target-copied"}:
            assert view.state == "admin" and view.rights is None
        assert account.data["chat_settings_work"]["member_admin_view"] is None
        with pytest.raises(rpc.Unavailable):
            await apply(plugin, account, native, "demote")
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("kind", ["basicGroup", "broadcast"])
def test_only_whole_private_unlinked_supergroup_or_forum_parent(kind):
    async def run():
        plugin, account, _, native = fixture(kind)
        view = await preview(plugin, account, native)
        assert view.state == "unavailable" and view.kind is None and not view.can_set
        assert to_wire(view) == {"chat_id": native.chat_id, "user_id": "17", "title": None, "user_label": None,
            "kind": None, "state": "unavailable", "rights": None, "grantable": None, "rank": None,
            "can_set": False, "can_demote": False}
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_genuine_user_not_participant_is_never_promotion_authority_or_demotion_success():
    async def run():
        plugin, account, _, native = fixture()
        native.role, native.absence_error = "left", True
        view = await preview(plugin, account, native)
        assert view.state == "unavailable" and not view.can_set
        with pytest.raises(rpc.Unavailable): await apply(plugin, account, native)
        native.role = "admin"
        await preview(plugin, account, native)
        native.after_write = lambda state: setattr(state, "role", "left")
        with pytest.raises(rpc.PluginError) as caught: await apply(plugin, account, native, "demote")
        unknown(caught.value)
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["foreign-target", "foreign-peer", "target-date", "target-bool", "target-promoter",
    "target-rank", "target-flag", "target-rights-flag", "self-role-id", "user-full-id", "user-duplicate",
    "target-hash", "group-duplicate", "group-hash", "group-bool", "community-bool", "counter-bool", "oversize"])
def test_malformed_or_foreign_reads_are_errors_not_synthetic_unavailable(defect):
    async def run():
        plugin, account, _, native = fixture()
        native.role = "admin"
        async def member(result, own):
            row = result.participant
            if defect == "self-role-id" and own: row.user_id = 99
            if not own:
                if defect == "foreign-target": row.user_id = 18
                elif defect == "foreign-peer": result.participant = tl.ChannelParticipantLeft(tl.PeerChannel(17))
                elif defect == "target-date": row.date = NOW.replace(tzinfo=None)
                elif defect == "target-bool": row.user_id = True
                elif defect == "target-promoter": row.promoted_by = 0
                elif defect == "target-rank": row.rank = 1
                elif defect == "target-flag": row.can_edit = 1
                elif defect == "target-rights-flag": row.admin_rights.other = None
                elif defect == "target-hash": result.users[0].access_hash = 9
            return result
        async def user(result):
            if defect == "user-full-id": result.full_user.id = 18
            elif defect == "user-duplicate": result.users.append(copy.deepcopy(result.users[0]))
            return result
        async def full(result):
            if defect == "group-duplicate": result.chats.append(copy.deepcopy(result.chats[0]))
            elif defect == "group-hash": result.chats[0].access_hash = 9
            elif defect == "group-bool": result.chats[0].forum = 1
            elif defect == "community-bool": result.chats[0].linked_community_id = True
            elif defect == "counter-bool": result.full_chat.pts = True
            elif defect == "oversize": result.full_chat.about = "x" * (1024**2)
            return result
        native.member_hook, native.user_hook, native.full_hook = member, user, full
        with pytest.raises(rpc.PluginError):
            await preview(plugin, account, native)
        assert not writes(native) and account.data["chat_settings_work"]["member_admin_view"] is None
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("operation", ["promote", "edit", "demote"])
@pytest.mark.parametrize("defect", ["empty", "short", "foreign-actor", "foreign-user", "foreign-channel", "missing-prev",
    "missing-new", "duplicate", "prev-date", "constructed-prev", "constructed-new", "normalized", "new-date",
    "new-rank", "new-promoter", "new-editability", "new-self", "new-inviter", "unknown-prev", "unknown-new",
    "seq-bool", "seq-order", "date-naive", "qts-bool", "invite", "via-chatlist", "group-aux", "user-aux",
    "target-ttl", "readback-role", "readback-title", "readback-hash", "readback-date", "readback-rank", "readback-self-role",
    "readback-pending", "readback-pending-omitted",
    "readback-target-mask", "readback-self-mask"])
def test_insufficient_ack_or_readback_is_permanent_nonretry_unknown(operation, defect):
    async def run():
        plugin, account, _, native = fixture()
        native.role = "member" if operation == "promote" else "admin"
        await preview(plugin, account, native)
        # Raw unknown-bit fixtures cross MTProtoSender's separate production
        # receive task, so reconstructed TL objects cannot conceal unknown bits.
        if defect == "unknown-prev" and operation != "promote":
            native.ack_prev_mask = native.target_mask | (1 << 8)
        if defect == "unknown-new" and operation != "demote":
            native.ack_new_mask = (BASE | (1 if operation == "promote" else 0)) | (1 << 8)
        def changed(reply):
            event = reply.updates[0]
            row = event.new_participant
            if defect == "empty": reply.updates = []
            elif defect == "short": return codec(tl.UpdateShort(tl.UpdateChannel(8), NOW))
            elif defect == "foreign-actor": event.actor_id = 99
            elif defect == "foreign-user": event.user_id = 18; event.prev_participant.user_id = 18; row.user_id = 18
            elif defect == "foreign-channel": event.channel_id = 9
            elif defect == "missing-prev": event.prev_participant = None
            elif defect == "missing-new": event.new_participant = None
            elif defect == "duplicate": reply.updates.append(event)
            elif defect == "prev-date": event.prev_participant.date += timedelta(seconds=1)
            elif defect == "constructed-prev" and operation != "promote": event.prev_participant.admin_rights = copy.deepcopy(event.prev_participant.admin_rights)
            elif defect == "constructed-new" and operation != "demote": row.admin_rights = copy.deepcopy(row.admin_rights)
            elif defect in ("normalized", "unknown-new") and operation == "demote": event.new_participant = codec(tl.ChannelParticipantLeft(tl.PeerUser(17)))
            elif defect == "normalized": row.admin_rights.other = False
            elif defect in ("new-date", "unknown-prev"):
                # An edit must preserve date. For a constructor transition ACK
                # date is retained and independently compared in readback.
                row.date += timedelta(seconds=1)
            elif defect == "new-rank": row.rank = "Normalized"
            elif defect == "new-promoter":
                if operation == "demote": event.new_participant = codec(tl.ChannelParticipantSelf(user_id=17, inviter_id=100, date=NOW))
                else: row.promoted_by = 88
            elif defect == "new-editability":
                if operation == "demote": row.subscription_until_date = NOW
                else: row.can_edit = False
            elif defect == "new-self":
                if operation == "demote": row.rank = ""
                else: row.is_self = True
            elif defect == "new-inviter":
                if operation == "demote": row.subscription_until_date = NOW
                else: row.inviter_id = 100
            elif defect == "seq-bool": reply.seq = True
            elif defect == "seq-order": return tl.UpdatesCombined(reply.updates, reply.users, reply.chats, NOW, 2, 1)
            elif defect == "date-naive": reply.date = NOW.replace(tzinfo=None)
            elif defect == "qts-bool": event.qts = True
            elif defect == "invite": event.invite = tl.ChatInvitePublicJoinRequests()
            elif defect == "via-chatlist": event.via_chatlist = True
            elif defect == "group-aux": reply.chats[0].title = "Foreign"
            elif defect == "user-aux": reply.users[0].first_name = "Foreign"
            elif defect == "target-ttl": reply.updates.append(tl.UpdatePeerHistoryTTL(tl.PeerChannel(8), 60))
            if defect == "constructed-prev" and operation == "promote": event.prev_participant.rank = ""
            if defect == "constructed-new" and operation == "demote": row.rank = ""
            return reply
        native.reply_hook = changed
        def after(state):
            if defect == "readback-role": state.role = "left"
            elif defect == "readback-title": state.entity.title = "Changed"
            elif defect == "readback-hash": state.user.access_hash = 9
            elif defect == "readback-date": state.participant_date += timedelta(seconds=1)
            elif defect == "readback-rank": state.rank = "Changed"
            elif defect == "readback-self-role": state.self_kind = "member"
            elif defect == "readback-pending": state.full.requests_pending = 1
            elif defect == "readback-pending-omitted": state.full.requests_pending = None
            elif defect == "readback-target-mask":
                if operation == "demote": state.role = "admin"
                state.target_raw_mask = BASE | (1 << 8)
            elif defect == "readback-self-mask": state.self_raw_mask = wire.ADMIN_MASK | (1 << 8)
        native.after_write = after
        with pytest.raises(rpc.PluginError) as caught:
            await apply(plugin, account, native, operation)
        unknown(caught.value)
        assert len(writes(native)) == 1
        with pytest.raises(rpc.Unavailable):
            await apply(plugin, account, native, operation)
        account.conversations_upsert.assert_not_awaited()
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("operation", ["promote", "edit", "demote"])
@pytest.mark.parametrize("defect", ["group-title", "group-about", "group-hash", "user-name", "user-hash", "privacy",
    "target-date", "target-rank", "target-role", "target-rights", "self-hash", "self-name", "self-rights", "defaults", "ttl", "notify",
    "pending", "pending-omitted"])
def test_every_original_counterpart_drift_refuses_before_mutation(operation, defect):
    async def run():
        plugin, account, _, native = fixture()
        native.role = "member" if operation == "promote" else "admin"
        await preview(plugin, account, native)
        if defect == "group-title": native.entity.title = "Changed"
        elif defect == "group-about": native.full.about = "Changed"
        elif defect == "group-hash": native.peer.access_hash = native.entity.access_hash = 9
        elif defect == "user-name": native.user.first_name = "Changed"
        elif defect == "user-hash": native.user.access_hash = 9
        elif defect == "privacy": native.user_full.blocked = True
        elif defect == "target-date": native.participant_date += timedelta(seconds=1)
        elif defect == "target-rank": native.rank = ""
        elif defect == "target-role": native.role = "left"
        elif defect == "target-rights":
            if operation == "promote": native.subscription = NOW
            else: native.target_mask |= 1 << wire.ADMIN_FIELDS["delete_messages"]
        elif defect == "self-hash": native.owner_hash = 9
        elif defect == "self-name":
            async def changed(user): user.first_name = "Changed"; return user
            native.me_hook = changed
        elif defect == "self-rights": native.self_rights = admin_rights(BASE)
        elif defect == "defaults": native.entity.default_banned_rights = tl.ChatBannedRights(admin.ban.EPOCH, send_plain=True)
        elif defect == "ttl": native.full.ttl_period = 60
        elif defect == "notify": native.full.notify_settings.silent = True
        elif defect == "pending": native.full.requests_pending = 1
        elif defect == "pending-omitted": native.full.requests_pending = None
        with pytest.raises(rpc.PluginError):
            await apply(plugin, account, native, operation)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("error", [tg.ChatAdminRequiredError, tg.UserAdminInvalidError, tg.UserNotParticipantError,
    tg.ChatNotModifiedError, rpc.Forbidden, OSError])
def test_only_genuine_exact_mutation_denials_are_definite(error):
    async def run():
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        native.reject = error if issubclass(error, tg.RPCError) else error()
        with pytest.raises(rpc.PluginError) as caught:
            await apply(plugin, account, native)
        if issubclass(error, tg.RPCError):
            assert caught.value.code == "FORBIDDEN" and not caught.value.data.get("outcome")
        else:
            unknown(caught.value)
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("version", [None, "1.5.0", "2.6.0", "1.06.0"])
def test_actual_initialize_and_all_three_literal_boolean_caps_gate(version):
    async def run():
        plugin, account, _, native = fixture()
        plugin.init_params = None if version is None else replace(plugin.init_params, api_version=version)
        with pytest.raises(rpc.NotSupported): await preview(plugin, account, native)
        with pytest.raises(rpc.NotSupported): await apply(plugin, account, native)
        assert not native.calls
        for key in admin.CAPS:
            for invalid in (False, None, {}, 1):
                plugin, account, _, native = fixture()
                plugin.capabilities[key] = invalid
                with pytest.raises(rpc.NotSupported): await preview(plugin, account, native)
                assert not native.calls
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("method", [admin.PREVIEW, admin.METHOD])
def test_both_actual_registered_methods_are_required_for_either_entry(method):
    async def run():
        plugin, account, _, native = fixture()
        plugin._handlers = {key: value for key, value in plugin._handlers.items() if key != method}
        with pytest.raises(rpc.NotSupported): await preview(plugin, account, native)
        with pytest.raises(rpc.NotSupported): await apply(plugin, account, native)
        assert not native.calls
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("operation,rights", [("promote", {}), ("promote", {"other": True}),
    ("promote", dict.fromkeys(admin.KEYS, False)), ("promote", promotion(other=False)),
    ("promote", promotion(manage_topics=True)), ("edit", {}), ("edit", {"other": True}),
    ("edit", {"change_info": True}), ("edit", {"anonymous": False}), ("edit", {"change_info": None}),
    ("edit", {"change_info": 1}), ("edit", {"change_info": "true"})])
def test_wrong_profile_no_change_or_nonstrict_patch_refuses_without_dispatch(operation, rights):
    async def run():
        plugin, account, _, native = fixture()
        native.role = "member" if operation == "promote" else "admin"
        await preview(plugin, account, native)
        with pytest.raises(rpc.PluginError): await apply(plugin, account, native, operation, rights)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("extra", ["rank", "topic_id", "context", "access_hash", "user_ids", "dry_run"])
def test_direct_extra_properties_even_null_refuse_before_lane(extra):
    async def run():
        plugin, account, _, native = fixture()
        for method, fields in ((plugin.member_preview_admin, {}), (plugin.member_set_admin, {"admin": True, "rights": promotion()})):
            with pytest.raises(rpc.InvalidParams):
                await method(account, SimpleNamespace(account_id="a", chat_id=native.chat_id, user_id="17", **fields, **{extra: None}))
        assert not native.calls
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("value", [None, 0, 1, "true", [], {}])
def test_admin_is_a_literal_boolean_and_setter_never_issues_implicit_pair_evidence(value):
    async def run():
        plugin, account, _, native = fixture()
        with pytest.raises(rpc.InvalidParams):
            await plugin.member_set_admin(account, dto.MembersSetAdminParams(account_id="a", chat_id=native.chat_id,
                user_id="17", admin=value, rights=promotion()))
        with pytest.raises(rpc.Unavailable): await apply(plugin, account, native)
        assert not native.calls and not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("operation", ["read", "failed-read", "flags", "ttl", "title", "about", "slow", "link", "permissions",
    "contacts", "failed-contacts", "invite-preview", "invite-write", "ban-preview", "ban-write", "admin-preview", "admin-write"])
def test_every_shared_admission_invalidates_seventh_pair_proof(operation):
    async def run():
        plugin, account, client, native = fixture()
        await preview(plugin, account, native)
        old = account.data["chat_settings_work"]["member_admin_view"]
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
            elif operation == "invite-preview": await plugin.member_preview_invite(account, dto.MembersPreviewInviteParams(account_id="a", chat_id=native.chat_id, user_id="17"))
            elif operation == "invite-write": await plugin.member_invite(account, dto.MembersInviteParams(account_id="a", chat_id=native.chat_id, user_ids=["17"]))
            elif operation == "ban-preview": await plugin.member_preview_ban(account, dto.MembersPreviewBanParams(account_id="a", chat_id=native.chat_id, user_id="17"))
            elif operation == "ban-write": await plugin.member_ban(account, dto.MembersBanParams(account_id="a", chat_id=native.chat_id, user_id="17", banned=True))
            elif operation == "admin-preview": await preview(plugin, account, native)
            else: await apply(plugin, account, native)
        except rpc.PluginError:
            pass
        assert account.data["chat_settings_work"]["member_admin_view"] is not old
        if operation != "admin-write": assert not writes(native)
        if operation != "admin-preview":
            with pytest.raises(rpc.PluginError): await apply(plugin, account, native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_twelve_families_share_combined64_including_live_invite_choices_without_eviction():
    async def run():
        plugin, account, _, native = fixture()
        assert len(invite.FAMILIES) == 17 and "folder_rules_view" in invite.FAMILIES and "pinned_order_view" in invite.FAMILIES and "chat_leave_view" in invite.FAMILIES and "clear_view" in invite.FAMILIES and "member_admin_view" in invite.FAMILIES and "invite_view" in invite.FAMILIES
        held = []
        for index in range(63):
            view = {"expires": monotonic() + 60}
            held.append(view)
            plugin.accounts[f"held-{index}"] = SimpleNamespace(id=f"held-{index}", data={"chat_settings_work": {invite.FAMILIES[index % len(invite.FAMILIES)]: view}})
        assert (await preview(plugin, account, native)).can_set and invite.proof_count(plugin) == 64
        original = account.data["chat_settings_work"]["member_admin_view"]
        plugin, other, _, second = fixture(name="overflow", plugin=plugin)
        view = await preview(plugin, other, second)
        assert view.state == "member" and not view.can_set and view.grantable is None and invite.proof_count(plugin) == 64
        assert account.data["chat_settings_work"]["member_admin_view"] is original
        assert all(plugin.accounts[f"held-{index}"].data["chat_settings_work"][invite.FAMILIES[index % len(invite.FAMILIES)]] is held[index] for index in range(63))
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("operation", ["preview", "failed-preview", "setter"])
def test_admin_admission_revokes_all_sibling_families_including_clear_authority(operation):
    async def run():
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        work = account.data["chat_settings_work"]
        for key in invite.FAMILIES:
            if key != "member_admin_view": work[key] = {"expires": monotonic() + 60}
        if operation == "failed-preview":
            async def fail(result): raise OSError()
            native.user_hook = fail
            with pytest.raises(rpc.PluginError): await preview(plugin, account, native)
        elif operation == "preview":
            await preview(plugin, account, native)
        else:
            assert await apply(plugin, account, native) == {}
        assert all(work[key] is None for key in invite.FAMILIES if key != "member_admin_view"), [
            key for key in invite.FAMILIES if key != "member_admin_view" and work[key] is not None]
        assert (work["member_admin_view"] is not None) is (operation == "preview")
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("operation", ["invalidate", "replace-work"])
def test_shared_work_retirement_clears_all_families_without_losing_actual_receipts(operation):
    async def run():
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        work = account.data["chat_settings_work"]
        # Slot cleanup is independent of clear's separate raw authority ledger.
        # Keep the old work reference: replacing the account pointer is not revocation.
        for key in invite.FAMILIES:
            work[key] = {"expires": monotonic() + 60}
        timers = {}
        for key in ("invite_timer", "join_requests_timer", "photo_timer", "create_timer", "group_join_timer"):
            timers[key] = work[key] = asyncio.get_running_loop().call_later(60, lambda: None)
        receipts = {}
        for key in ("group_create_receipts", "group_join_receipts", "clear_history_receipts"):
            receipts[key] = account.data[key] = {
                "pending": {"status": "pending", "expires": None},
                "unknown": {"status": "unknown", "expires": None}}
        plugin._clear_receipts = receipts["clear_history_receipts"]
        actual_tasks = account.data["chat_settings_tasks"]
        if operation == "invalidate":
            chat_flags.invalidate(account)
        else:
            plugin.capabilities["chat.mute"] = False
            assert (await preview(plugin, account, native)).can_set
        assert account.data.get("chat_settings_work") is not work
        assert all(work[key] is None for key in invite.FAMILIES), [
            key for key in invite.FAMILIES if work[key] is not None]
        assert all(timer.cancelled() for timer in timers.values())
        assert account.data["chat_settings_tasks"] is actual_tasks
        assert plugin._clear_receipts is receipts["clear_history_receipts"]
        for key, original in receipts.items():
            assert account.data[key] is original and set(original) == {"pending", "unknown"}
        assert invite.proof_count(plugin) == (7 if operation == "replace-work" else 6)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("stage", ["preview", "preflight", "dispatch"])
def test_lost_caller_retains_actual_slot_lane_lock_and_shutdown_drain(stage):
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


@pytest.mark.parametrize("defect", ["stop", "client", "account", "self", "host-self", "ready", "caps", "caps-value", "api", "handshake", "handshake-value", "methods"])
@pytest.mark.parametrize("dispatched", [False, True])
def test_original_run_replacement_before_or_after_dispatch_is_never_adopted(defect, dispatched):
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
        elif defect == "host-self": account.data["chat_settings_self_key"] = (100, 9)
        elif defect == "ready": account.data.pop("chat_settings_ready")
        elif defect == "caps": plugin.capabilities = copy.deepcopy(plugin.capabilities)
        elif defect == "caps-value": plugin.capabilities["members.admin"] = False
        elif defect == "api": plugin.core_api_version = (1, 7, 0)
        elif defect == "handshake": plugin.init_params = replace(plugin.init_params)
        elif defect == "handshake-value": plugin.init_params.core_version = "changed"
        elif defect == "methods": plugin._handlers = {**plugin._handlers, admin.METHOD: "member_ban"}
        release.set()
        with pytest.raises(rpc.PluginError) as caught: await task
        if dispatched: unknown(caught.value)
        assert len(writes(native)) == int(dispatched)
        await chat_flags.drain(account)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_original_preview_admission60s_not_completion_time_and_no_implicit_renewal(monkeypatch):
    async def run():
        clock = [100.0]
        for module in (chat_flags, admin, invite): monkeypatch.setattr(module, "monotonic", lambda: clock[0])
        plugin, account, _, native = fixture()
        async def elapsed(request):
            if type(request) is USER: clock[0] = 125.0
        native.request_hook = elapsed
        assert (await preview(plugin, account, native)).can_set
        assert account.data["chat_settings_work"]["member_admin_view"]["expires"] == 160
        before = len(native.calls)
        clock[0] = 161
        with pytest.raises(rpc.PluginError): await apply(plugin, account, native)
        assert len(native.calls) == before and not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("stage", ["lock", "preflight", "dispatch"])
def test_setter_deadline_is_clamped_to_original_expiry_including_lock_wait(stage, monkeypatch):
    async def run():
        clock = [100.0]
        for module in (chat_flags, admin, invite): monkeypatch.setattr(module, "monotonic", lambda: clock[0])
        plugin, account, _, native = fixture()
        await preview(plugin, account, native)
        clock[0] = 150.0
        if stage == "lock":
            await account.data["sync_lock"].acquire()
            task = asyncio.create_task(apply(plugin, account, native))
            await asyncio.sleep(0)
            assert not task.done() and plugin._chat_settings_pool["accounts"] == {"a"}
            clock[0] = 161.0
            account.data["sync_lock"].release()
        else:
            async def elapsed(request):
                if type(request) is (EDIT if stage == "dispatch" else USER): clock[0] = 161.0
            native.request_hook = elapsed
            task = asyncio.create_task(apply(plugin, account, native))
        with pytest.raises(rpc.PluginError) as caught: await task
        if stage == "dispatch": unknown(caught.value)
        assert len(writes(native)) == int(stage == "dispatch")
        assert not plugin._chat_settings_pool["accounts"] and not account.data["sync_lock"].locked()
    asyncio.run(asyncio.wait_for(run(), 5))


def test_four_actual_native_slots_are_shared_until_lost_preview_callers_settle():
    async def run():
        plugin, owners, releases = None, [], []
        for index in range(4):
            plugin, account, _, native = fixture(name=f"held-{index}", plugin=plugin)
            entered, release = asyncio.Event(), asyncio.Event()
            async def hold(request, entered=entered, release=release):
                if type(request) is USER: entered.set(); await release.wait()
            native.request_hook = hold
            task = asyncio.create_task(preview(plugin, account, native)); await entered.wait(); task.cancel()
            with pytest.raises(rpc.PluginError): await task
            owners.append(account); releases.append(release)
        plugin, account, _, native = fixture(name="overflow", plugin=plugin)
        with pytest.raises(rpc.Unavailable): await preview(plugin, account, native)
        assert len(plugin._chat_settings_pool["accounts"]) == 4 and not native.calls
        for release in releases: release.set()
        await asyncio.gather(*(chat_flags.drain(owner) for owner in owners))
        assert not plugin._chat_settings_pool["accounts"]
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("version", ["1.5.0", "1.6.0"])
@pytest.mark.parametrize("operation,mode", [("promote", 281), ("edit", 282), ("demote", 283)])
def test_actual_sdk_raw_boundary_handshake_required_nulls_literal_empty_and_pure_events(tmp_path, version, operation, mode):
    root = Path(__file__).resolve().parents[1]
    bootstrap = """
import sys
def no_network(event, args):
    if event == 'socket.connect': raise AssertionError('Network is disabled in Telegram tests.')
sys.addaudithook(no_network)
sys.path.insert(0, 'tests')
from group_member_admin_native import GroupMemberAdminStub
from telegram_plugin.plugin import TelegramPlugin
TelegramPlugin(factory=GroupMemberAdminStub).run()
"""
    with FakeCore([sys.executable, "-c", bootstrap], plugin_dir=root, tmp=tmp_path,
                  env={**os.environ, "HOME": str(tmp_path / "home")}, check=schema_check(root.parents[1] / "schemas")) as core:
        caps = core.initialize(api_version=version)["capabilities"]
        assert caps.get("members.admin.preview") is (True if version == "1.6.0" else None)
        assert caps.get("members.admin") is (True if version == "1.6.0" else None)
        core.start("a", {"api_id": mode}, {"api_hash": "fedcba98765432100123456789abcdef"})
        core.event("status", account_id="a", state="connected")
        before = len(core.all_events)
        pair = {"account_id": "a", "chat_id": "-1000000000008", "user_id": "17"}
        params = {**pair, "admin": operation != "demote"}
        if operation != "demote": params["rights"] = promotion(change_info=True) if operation == "promote" else {"change_info": False}
        if version == "1.5.0":
            assert core.error(admin.PREVIEW, pair)["data"]["code"] == "NOT_SUPPORTED"
            assert core.error(admin.METHOD, params)["data"]["code"] == "NOT_SUPPORTED"
        else:
            assert core.error(admin.METHOD, params)["data"]["code"] == "UNAVAILABLE"
            view = core.call(admin.PREVIEW, pair)
            assert set(view) == {"chat_id", "user_id", "title", "user_label", "kind", "state", "rights", "grantable", "rank", "can_set", "can_demote"}
            assert view["can_set"] is True and view["rank"] is None
            assert view["rights"] is None if operation == "promote" else set(view["rights"]) == set(admin.KEYS)
            for key in ("rank", "context", "user_ids", "topic_id", "dry_run", "access_hash"):
                assert core.error(admin.METHOD, {**params, key: None}, check=False)["data"]["code"] == "INVALID_PARAMS"
                assert core.error(admin.PREVIEW, {**pair, key: None}, check=False)["data"]["code"] == "INVALID_PARAMS"
            for rights in (None, {}, {"change_info": None}, {"change_info": 1}, {"change_info": False, "alias": None}):
                assert core.error(admin.METHOD, {**params, "rights": rights}, check=False)["data"]["code"] == "INVALID_PARAMS"
            assert core.call(admin.METHOD, params) == {}
            assert core.error(admin.METHOD, params)["data"]["code"] == "UNAVAILABLE"
        assert len(core.all_events) == before
        assert core.shutdown() == 0
