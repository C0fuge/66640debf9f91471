"""ADR0061: actual raw receive evidence, strict inverse patches, original lane."""
import asyncio
import copy
import os
import sys
from pathlib import Path
import struct
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.wire import to_wire
from contact_hub_sdk.testing import FakeCore, schema_check
from telethon import errors as tg, functions, types as tl
from telethon.extensions import BinaryReader

from group_permissions_native import PermissionsNative, EDIT, rights, receive
from group_metadata_native import FULL, codec
from stub import NOW
from telegram_plugin import chat_flags, group_permissions as permissions, permissions_wire as wire
from test_group_metadata import fixture as metadata_fixture, read, title, about


def fixture(kind="supergroup", name="a", plugin=None):
    plugin, account, client, _ = metadata_fixture(kind, name, plugin)
    native = PermissionsNative(kind)
    client.side_effect = native.__call__
    client.get_me.side_effect = native.me
    client.get_input_entity.side_effect = native.resolve
    return plugin, account, client, native


async def save(plugin, account, native, patch=None):
    return await plugin.group_set_permissions(account, dto.GroupSetPermissionsParams(
        account_id=account.id, chat_id=native.chat_id, permissions={"invite_users": False} if patch is None else patch))


def writes(native):
    return [request for request in native.calls if type(request) is EDIT]


@pytest.mark.parametrize("bit", [9, 11, 14, 16, 29, 30, 31])
def test_actual_production_receive_catches_unknown_bits_before_loss(bit):
    async def run():
        body = struct.pack("<IIi", 0x9f120418, (1 << bit) | (1 << 10), 0)
        result = await receive(body, functions.messages.GetFullChatRequest(8))
        assert type(result) is tl.ChatBannedRights and result.change_info is True
        assert bytes(result) != body  # Pinned decoder really loses the unknown bit.
        assert wire.evidence(result) is None
        plugin, account, _, native = fixture()
        native.full_mask = (1 << bit) | (1 << 10)
        view = await read(plugin, account, native)
        assert view.permissions == {"invite_users": True, "pin_messages": True, "change_info": False}
        assert view.ext["telegram"]["group_permissions"]["can_set"] is False
        with pytest.raises(rpc.PluginError): await save(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_zero_date_exact_object_provenance_copy_mutation_missing_and_decoder_loss_fail_closed(monkeypatch):
    async def run():
        mask = wire.MASK & ~1
        value = await receive(struct.pack("<IIi", 0x9f120418, mask, 0), functions.messages.GetFullChatRequest(8))
        assert wire.evidence(value) == (mask, 0) and value.until_date == permissions.EPOCH
        assert wire.evidence(copy.deepcopy(value)) is None
        value.invite_users = False
        assert wire.evidence(value) is None
        assert wire.evidence(tl.ChatBannedRights(permissions.EPOCH)) is None
        monkeypatch.setattr(wire, "_INSTALLED", None)
        plugin, account, _, native = fixture()
        view = await read(plugin, account, native)
        assert view.permissions == dict.fromkeys(permissions.KEYS, True)
        assert not view.ext["telegram"]["group_permissions"]["can_set"]
        with pytest.raises(rpc.PluginError): await save(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("kind", ["basicGroup", "supergroup"])
@pytest.mark.parametrize("patch", [{"invite_users": False}, {"pin_messages": True}, {"change_info": False},
    {"invite_users": True, "pin_messages": False, "change_info": True}, {"invite_users": True}])
def test_partial_inverse_patches_preserve_every_counterpart_and_equal_still_writes(kind, patch):
    async def run():
        plugin, account, _, native = fixture(kind)
        mask = wire.MASK & ~(1 | 1 << 15 | 1 << 10)
        native.entity.default_banned_rights = rights(mask)
        view = await read(plugin, account, native)
        assert native.full_calls == 1 and view.permissions == {"invite_users": True, "pin_messages": False, "change_info": True}
        expected = mask
        for key, allowed in patch.items():
            bit = 1 << wire.FIELDS[key]
            expected = expected & ~bit if allowed else expected | bit
        assert to_wire(await save(plugin, account, native, patch)) == {}
        assert len(writes(native)) == 1 and native.full_calls == 3
        assert bytes(writes(native)[0].banned_rights) == struct.pack("<IIi", 0x9f120418, expected, 0)
        account.conversations_upsert.assert_not_awaited()
        with pytest.raises(rpc.Unavailable): await save(plugin, account, native, patch)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("patch", [{}, {"send_messages": True}, {"send_plain": False}, {"view_messages": False},
    {"invite_users": 1}, {"pin_messages": None}, {"change_info": "true"}, [], None])
def test_bad_input_never_enters_lane(patch):
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        before = len(native.calls)
        p = SimpleNamespace(account_id="a", chat_id=native.chat_id, permissions=patch)
        with pytest.raises(rpc.InvalidParams): await plugin.group_set_permissions(account, p)
        assert len(native.calls) == before
        p.permissions = {"invite_users": False}; p.until_date = 0
        with pytest.raises(rpc.InvalidParams): await plugin.group_set_permissions(account, p)
        assert len(native.calls) == before
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["missing", "nonzero", "negative", "far", "view", "unreceived", "bad-bool", "bad-date"])
def test_unknown_defaults_or_unwritable_forms_fail_closed_without_harming_siblings(defect):
    async def run():
        plugin, account, _, native = fixture()
        if defect == "missing": native.entity.default_banned_rights = None
        elif defect in ("nonzero", "negative", "far"):
            native.entity.default_banned_rights = rights(0, {"nonzero": 1, "negative": -1, "far": 2**31-1}[defect])
        elif defect == "view": native.entity.default_banned_rights = rights(1)
        else:
            async def changed(result):
                value = result.chats[0].default_banned_rights
                if defect == "unreceived": result.chats[0].default_banned_rights = copy.deepcopy(value)
                elif defect == "bad-bool": value.invite_users = 1
                else: value.until_date = 0
                return result
            native.full_hook = changed
        view = await read(plugin, account, native)
        known = defect in ("view", "unreceived")
        assert (view.permissions is not None) is known
        assert ("group_permissions" in view.ext["telegram"]) is known
        if known: assert not view.ext["telegram"]["group_permissions"]["can_set"]
        if defect not in ("bad-bool", "bad-date"):
            assert view.title == "Original" and view.about == "Description"
        assert view.ext["telegram"]["chat_settings"]["mute_state"] == "inherited"
        with pytest.raises(rpc.PluginError): await save(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("authority,allowed", [("creator", True), ("all", True), ("ban_users", False),
    ("invite_users", False), ("pin_messages", False), ("change_info", False), ("member", False)])
def test_only_creator_or_all_four_admin_bits(authority, allowed):
    async def run():
        plugin, account, _, native = fixture()
        native.entity.creator = authority == "creator"
        native.entity.admin_rights = tl.ChatAdminRights(**dict.fromkeys(("ban_users", *permissions.KEYS), True)) if authority == "all" else (
            tl.ChatAdminRights(**{authority: True}) if authority not in ("creator", "member") else None)
        view = await read(plugin, account, native)
        assert view.ext["telegram"]["group_permissions"]["can_set"] is allowed
        if allowed: await save(plugin, account, native)
        else:
            with pytest.raises(rpc.PluginError): await save(plugin, account, native)
        assert len(writes(native)) == int(allowed)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["public", "active-name", "linked-flag", "linked-full", "forum", "giga", "mono", "community", "broadcast", "left", "min", "migrated", "duplicate", "wrong-full"])
def test_peer_subset_public_linked_readonly_forum_parent_supported(defect):
    async def run():
        plugin, account, _, native = fixture("broadcast" if defect == "broadcast" else "basicGroup" if defect == "migrated" else "supergroup")
        if defect == "public": native.entity.username = "synthetic_group"
        elif defect == "active-name": native.entity.usernames = [tl.Username("synthetic_group", active=True)]
        elif defect == "linked-flag": native.entity.has_link = True
        elif defect == "linked-full": native.full.linked_chat_id = 9
        elif defect == "community": native.entity.linked_community_id = 9
        elif defect == "migrated": native.entity.migrated_to = tl.InputChannel(9, 1)
        elif defect == "duplicate":
            async def changed(result): result.chats *= 2; return result
            native.full_hook = changed
        elif defect == "wrong-full": native.full.id = 9
        elif defect != "broadcast": setattr(native.entity, {"giga": "gigagroup", "mono": "monoforum"}.get(defect, defect), True)
        if defect in ("mono", "min"):
            # The shared dialog reader rejects these peers before permissions projection.
            with pytest.raises(rpc.NotSupported if defect == "mono" else rpc.Internal):
                await read(plugin, account, native)
            with pytest.raises(rpc.PluginError):
                await save(plugin, account, native)
            assert not writes(native)
            return
        view = await read(plugin, account, native)
        if defect == "forum":
            assert view.ext["telegram"]["group_permissions"]["can_set"] is True
            await save(plugin, account, native)
        else:
            if defect in ("public", "active-name", "linked-flag", "linked-full"):
                assert view.permissions == dict.fromkeys(permissions.KEYS, True)
                assert view.ext["telegram"]["group_permissions"]["can_set"] is False
            else: assert "group_permissions" not in view.ext["telegram"]
            with pytest.raises(rpc.PluginError): await save(plugin, account, native)
        assert len(writes(native)) == int(defect == "forum")
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("drift", ["counterpart", "title", "about", "admin", "restriction", "hash", "self-hash", "public", "linked", "ttl", "slow", "notify", "cap-keys", "run"])
def test_original_drift_refuses_before_mutation(drift):
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        if drift == "counterpart": native.entity.default_banned_rights = rights(1 << 28)
        elif drift == "title": native.entity.title = "Other"
        elif drift == "about": native.full.about = "Other"
        elif drift == "admin": native.entity.admin_rights = tl.ChatAdminRights(ban_users=True)
        elif drift == "restriction": native.entity.banned_rights = rights(1 << 25)
        elif drift == "hash": native.entity.access_hash = 2
        elif drift == "self-hash": native.owner_hash = 2
        elif drift == "public": native.entity.username = "synthetic_group"
        elif drift == "linked": native.full.linked_chat_id = 9
        elif drift == "ttl": native.full.ttl_period = 5
        elif drift == "slow": native.full.slowmode_seconds = 5
        elif drift == "notify": native.full.notify_settings.silent = True
        elif drift == "cap-keys": plugin.capabilities["group.permissions"]["keys"].reverse()
        else: chat_flags.invalidate(account)
        with pytest.raises(rpc.PluginError) as caught: await save(plugin, account, native)
        assert not caught.value.data.get("outcome") and not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["true", "dict", "short", "bare", "too-long", "foreign", "duplicate", "wrong-kind", "unknown-mask", "missing-evidence", "different-rights", "date", "seq", "version", "bound", "duplicate-row", "row-rights"])
def test_strict_rich_ack_bad_evidence_is_unknown_no_readback_no_retry(defect):
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        if defect == "unknown-mask": native.ack_mask = (1 << 15) | (1 << 29)
        elif defect in ("duplicate-row", "row-rights"): native.omit_ack_chats = False
        def changed(value):
            if defect == "true": return True
            if defect == "dict": return {}
            if defect == "short": return tl.UpdateShort(value.updates[0], NOW)
            if defect == "too-long": return tl.UpdatesTooLong()
            if defect == "bare": value.updates = [tl.UpdateChannel(8)]
            elif defect == "foreign": value.updates[0].peer = tl.PeerChannel(9)
            elif defect == "duplicate": value.updates *= 2
            elif defect == "wrong-kind": value.updates[0].peer = tl.PeerChat(8)
            elif defect == "missing-evidence": value.updates[0].default_banned_rights = copy.deepcopy(value.updates[0].default_banned_rights)
            elif defect == "different-rights": value.updates[0].default_banned_rights = rights(1 << 10)
            elif defect == "date": value.date = None
            elif defect == "seq": value.seq = True
            elif defect == "version": value.updates[0].version = -1
            elif defect == "bound": value.updates *= 513
            elif defect == "duplicate-row": value.chats *= 2
            elif defect == "row-rights": value.chats[0].default_banned_rights = rights()
            return value
        native.reply_hook = changed
        with pytest.raises(rpc.PluginError) as caught: await save(plugin, account, native)
        assert caught.value.data["outcome"] == "unknown" and caught.value.data["retry_safe"] is False
        assert len(writes(native)) == 1 and native.full_calls == 2
        with pytest.raises(rpc.Unavailable): await save(plugin, account, native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["rights", "counterpart", "title", "about", "admin", "ttl", "slow", "notify", "self-hash", "raw-unknown", "lost-readback", "run"])
def test_ack_then_readback_loss_or_drift_is_still_unknown(defect):
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        def changed(server):
            if defect == "rights": server.entity.default_banned_rights = rights()
            elif defect == "counterpart": server.entity.default_banned_rights = rights((1 << 15) | (1 << 27))
            elif defect == "title": server.entity.title = "Other"
            elif defect == "about": server.full.about = "Other"
            elif defect == "admin": server.entity.admin_rights = tl.ChatAdminRights(ban_users=True)
            elif defect == "ttl": server.full.ttl_period = 5
            elif defect == "slow": server.full.slowmode_seconds = 5
            elif defect == "notify": server.full.notify_settings.silent = True
            elif defect == "self-hash": server.owner_hash = 2
            elif defect == "raw-unknown": server.full_mask = (1 << 15) | (1 << 31)
            elif defect == "lost-readback":
                async def failed(value): raise OSError()
                server.full_hook = failed
            else: chat_flags.invalidate(account)
        native.after_write = changed
        with pytest.raises(rpc.PluginError) as caught: await save(plugin, account, native)
        assert caught.value.data["outcome"] == "unknown" and caught.value.data["retry_safe"] is False
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("error", [tg.ChatAdminRequiredError, tg.ChatWriteForbiddenError, tg.ChannelPrivateError,
    tg.PeerIdInvalidError, tg.BannedRightsInvalidError, tg.UntilDateInvalidError, tg.ChatNotModifiedError])
def test_trusted_write_refusal_consumes_proof(error):
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        native.reject = error(request=None)
        with pytest.raises(rpc.PluginError) as caught: await save(plugin, account, native)
        assert not caught.value.data.get("outcome") and len(writes(native)) == 1
        with pytest.raises(rpc.Unavailable): await save(plugin, account, native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("capability", [True, None, {"keys": []}, {"keys": ["invite_users", "pin_messages"]},
    {"keys": ["invite_users", "pin_messages", "pin_messages"]}, {"keys": ["invite_users", "pin_messages", "send_messages"]},
    {"keys": ["invite_users", "pin_messages", "change_info"], "other": True}])
def test_exact_actual_capability_required_but_known_defaults_remain(capability):
    async def run():
        plugin, account, _, native = fixture()
        plugin.capabilities["group.permissions"] = capability
        view = await read(plugin, account, native)
        assert view.permissions == dict.fromkeys(permissions.KEYS, True)
        assert not view.ext["telegram"]["group_permissions"]["can_set"]
        assert account.data["chat_settings_work"]["permissions_view"] is None
        with pytest.raises(rpc.PluginError): await save(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_capability_order_preserved_and_complete_ack_rows_supported():
    async def run():
        plugin, account, _, native = fixture()
        plugin.capabilities["group.permissions"]["keys"].reverse()
        assert permissions.keys(plugin.capabilities["group.permissions"]) == tuple(reversed(permissions.KEYS))
        native.omit_ack_chats = False
        await read(plugin, account, native)
        await save(plugin, account, native)
        assert len(writes(native)) == 1 and native.full_calls == 3
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("operation", ["read", "failed-read", "flags", "ttl", "title", "about", "slow", "invite", "permissions"])
def test_every_admitted_sibling_path_consumes_all_four_families(operation):
    from group_invite_native import exported
    async def run():
        plugin, account, _, native = fixture()
        native.full.exported_invite = exported()
        await read(plugin, account, native)
        work = account.data["chat_settings_work"]
        assert all(work.get(key) is not None for key in ("group_view", "slow_view", "invite_view", "permissions_view"))
        if operation in ("read", "failed-read"):
            if operation == "failed-read":
                async def failed(value): raise OSError()
                native.full_hook = failed
            await read(plugin, account, native)
            if operation == "read":
                await save(plugin, account, native)
                return
        elif operation == "flags": await plugin.chats_set_flags(account, dto.ChatsSetFlagsParams(account_id="a", chat_id=native.chat_id, pinned=True))
        elif operation == "ttl":
            with pytest.raises(rpc.PluginError): await plugin.chats_set_auto_delete(account, dto.ChatsSetAutoDeleteParams(account_id="a", chat_id=native.chat_id, seconds=10))
        elif operation == "title": await title(plugin, account, native)
        elif operation == "about": await about(plugin, account, native)
        elif operation == "slow": await plugin.group_set_slow_mode(account, dto.GroupSetSlowModeParams(account_id="a", chat_id=native.chat_id, seconds=5))
        elif operation == "invite": await plugin.group_invite_link(account, dto.GroupInviteLinkParams(account_id="a", chat_id=native.chat_id))
        else: await save(plugin, account, native)
        assert all(work.get(key) is None for key in ("group_view", "slow_view", "invite_view", "permissions_view"))
        with pytest.raises(rpc.Unavailable): await save(plugin, account, native)
        with pytest.raises(rpc.Unavailable): await title(plugin, account, native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_all_four_families_share_64_capacity_no_live_eviction():
    from group_invite_native import exported
    async def run():
        plugin, account, _, native = fixture()
        first = account, native
        for index in range(16):
            if index: _, account, _, native = fixture(name=f"isolated-{index}", plugin=plugin)
            native.full.exported_invite = exported()
            view = await read(plugin, account, native)
            assert view.ext["telegram"]["group_permissions"]["can_set"]
        _, account, _, native = fixture(name="overflow", plugin=plugin)
        view = await read(plugin, account, native)
        assert view.permissions == dict.fromkeys(permissions.KEYS, True)
        assert not view.ext["telegram"]["group_permissions"]["can_set"]
        assert account.data["chat_settings_work"]["permissions_view"] is None
        await save(plugin, *first)
        assert len(writes(first[1])) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


def test_original_admission_expiry_and_cancelled_actual_work_hold_lane_and_drain(monkeypatch):
    async def run():
        plugin, account, _, native = fixture()
        clock = [100.0]
        monkeypatch.setattr(chat_flags, "monotonic", lambda: clock[0])
        monkeypatch.setattr(permissions, "monotonic", lambda: clock[0])
        async def late(value): clock[0] += 59; return value
        native.full_hook = late
        await read(plugin, account, native)
        assert account.data["chat_settings_work"]["permissions_view"]["expires"] == 160
        clock[0] += 2
        with pytest.raises(rpc.PluginError): await save(plugin, account, native)
        assert not writes(native)
        native.full_hook = None
        await read(plugin, account, native)
        entered, release = asyncio.Event(), asyncio.Event()
        async def held(request):
            if type(request) is EDIT:
                entered.set(); await release.wait()
        native.request_hook = held
        caller = asyncio.create_task(save(plugin, account, native))
        try:
            await entered.wait(); caller.cancel()
            with pytest.raises(rpc.PluginError) as caught: await caller
            assert caught.value.data["outcome"] == "unknown"
            with pytest.raises(rpc.Unavailable): await read(plugin, account, native)
            draining = asyncio.create_task(chat_flags.drain(account)); await asyncio.sleep(0)
            assert not draining.done() and plugin._chat_settings_pool["accounts"] == {"a"}
            release.set(); await draining
        finally:
            release.set(); await asyncio.gather(caller, return_exceptions=True); await chat_flags.drain(account)
        assert len(writes(native)) == 1 and not plugin._chat_settings_pool["accounts"]
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.fixture
def permissions_core(tmp_path):
    root = Path(__file__).resolve().parents[1]
    bootstrap = """
import os,sys
def isolated(event,args):
    if event=='socket.connect': raise AssertionError('No network in permissions fixtures')
sys.addaudithook(isolated)
os.umask(0o077)
sys.path.insert(0,'tests')
from group_permissions_native import GroupPermissionsStub
from telegram_plugin.plugin import TelegramPlugin
TelegramPlugin(factory=GroupPermissionsStub).run()
"""
    with FakeCore([sys.executable, "-c", bootstrap], plugin_dir=root, tmp=tmp_path,
                  env={**os.environ, "HOME": str(tmp_path / "home")}, check=schema_check(root.parents[1] / "schemas")) as core:
        yield core


@pytest.mark.parametrize("mode,chat", [(241, "-8"), (242, "-1000000000008")])
def test_frozen_sdk_actual_raw_patch_validation_and_one_permission_write_without_events(permissions_core, mode, chat):
    core = permissions_core
    caps = core.initialize(api_version="1.3.0")["capabilities"]
    assert caps["group.permissions"] == {"keys": list(permissions.KEYS)}
    core.start("a", {"api_id": mode}, {"api_hash": "0" * 32})
    core.event("status", account_id="a", state="connected")
    before = len(core.all_events)
    target = {"account_id": "a", "chat_id": chat}
    core.call("chats.get", target)
    for params in [{**target, "permissions": {"invite_users": False, "pin_messages": None}},
                   {**target, "permissions": {"invite_users": False}, "until_date": 0},
                   {**target, "permissions": {"invite_users": False}, "topic_id": None},
                   {**target, "permissions": {"invite_users": False, "unknown": None}}]:
        assert core.error("group.set_permissions", params, check=False)["code"] == -32602
    # Invalid wire inputs never consumed the original review or dispatched its
    # valid constituent, so the first genuine patch still uses that proof.
    assert core.call("group.set_permissions", {**target, "permissions": {"invite_users": False}}) == {}
    view = core.call("chats.get", target)["conversation"]
    assert view["permissions"] == {"invite_users": False, "pin_messages": True, "change_info": True}
    assert view["ext"]["telegram"]["group_permissions"]["can_set"] is True
    assert core.call("group.set_permissions", {**target, "permissions": {"invite_users": False}}) == {}
    assert len(core.all_events) == before and core.shutdown() == 0
