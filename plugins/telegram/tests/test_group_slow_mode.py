"""Pinned native/SDK slow mode: original FullChannel, one request, exact readback."""
import asyncio
import copy
from types import SimpleNamespace

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.wire import to_wire
from telethon import errors as tg, functions, types as tl

from group_metadata_native import SLOW, codec
from stub import NOW
from telegram_plugin import chat_flags, group_slow_mode
from test_group_metadata import fixture, read, title, about, metadata_core


async def slow(plugin, account, native, seconds=5):
    return await plugin.group_set_slow_mode(account, dto.GroupSetSlowModeParams(
        account_id=account.id, chat_id=native.chat_id, seconds=seconds))


def writes(native):
    return [request for request in native.calls if type(request) is SLOW]


@pytest.mark.parametrize("seconds", group_slow_mode.CHOICES)
def test_all_eight_pinned_choices_one_request_and_normalized_off_readback(seconds):
    async def run():
        plugin, account, _, native = fixture()
        native.full.slowmode_seconds = 10 if seconds == 0 else None
        view = await read(plugin, account, native)
        assert native.full_calls == 1  # Same FullChannel as title/about.
        assert view.slow_mode_seconds == (10 if seconds == 0 else 0)
        assert view.ext["telegram"]["group_slow_mode"] == {"kind": "supergroup", "can_set": True}
        assert to_wire(await slow(plugin, account, native, seconds)) == {}
        assert native.full_calls == 3 and len(writes(native)) == 1
        request = writes(native)[0]
        assert type(request) is SLOW and request.channel == tl.InputChannel(8, 1) and request.seconds == seconds
        assert native.entity.title == "Original" and native.full.about == "Description"
        account.conversations_upsert.assert_not_awaited()
        with pytest.raises(rpc.Unavailable): await slow(plugin, account, native, 30)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("value", [True, False, -1, 2**31, 1, 6, 2.0, "5", None])
def test_invalid_or_nonadvertised_values_never_reach_native(value):
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        before = len(native.calls)
        with pytest.raises(rpc.InvalidParams):
            await plugin.group_set_slow_mode(account, SimpleNamespace(account_id="a", chat_id=native.chat_id, seconds=value))
        assert len(native.calls) == before
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("value,expected", [(None, 0), (0, 0), (5, 5), (17, 17), (2**31-1, 2**31-1), (True, None), (-1, None), (2**31, None), ("5", None)])
def test_known_interval_is_independent_of_flag_countdown_and_metadata(value, expected):
    async def run():
        plugin, account, _, native = fixture()
        async def changed(result):
            result.full_chat.slowmode_seconds = value
            result.chats[0].slowmode_enabled = False
            result.full_chat.slowmode_next_send_date = NOW
            return result
        native.full_hook = changed
        view = await read(plugin, account, native)
        assert view.title == "Original" and view.about == "Description" and view.pinned is False
        assert view.ext["telegram"]["chat_settings"]["mute_state"] == "inherited"
        assert view.ext["telegram"]["group_metadata"]["can_edit_title"] is True
        assert view.slow_mode_seconds == expected
        assert ("group_slow_mode" in view.ext["telegram"]) == (expected is not None)
        if expected is None:
            assert account.data["chat_settings_work"]["slow_view"] is None
            with pytest.raises(rpc.Unavailable): await slow(plugin, account, native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("rights,allowed", [("creator", True), ("ban_users", True), ("change_info", False), ("manage_topics", False), ("other", False), ("member", False), ("default", False)])
def test_ban_users_is_independent_of_metadata_change_info(rights, allowed):
    async def run():
        plugin, account, _, native = fixture()
        native.entity.creator = rights == "creator"
        native.entity.admin_rights = tl.ChatAdminRights(**{rights: True}) if rights in ("ban_users", "change_info", "manage_topics", "other") else None
        if rights == "default": native.entity.default_banned_rights = tl.ChatBannedRights(NOW)
        view = await read(plugin, account, native)
        assert view.ext["telegram"]["group_slow_mode"]["can_set"] is allowed and view.slow_mode_seconds == 0
        assert view.ext["telegram"]["group_metadata"]["can_edit_title"] is (rights in ("creator", "change_info"))
        if allowed: await slow(plugin, account, native)
        else:
            with pytest.raises(rpc.PluginError): await slow(plugin, account, native)
        assert len(writes(native)) == int(allowed)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["basicGroup", "broadcast", "giga", "mono", "left", "min", "hash", "full-id", "full-constructor", "duplicate", "missing", "malformed-flag", "malformed-rights", "failed"])
def test_unsupported_or_partial_full_never_proves_off(defect):
    async def run():
        plugin, account, _, native = fixture(defect if defect in ("basicGroup", "broadcast") else "supergroup")
        async def changed(result):
            if defect in ("giga", "mono", "left", "min"): setattr(result.chats[0], {"giga": "gigagroup", "mono": "monoforum"}.get(defect, defect), True)
            elif defect == "hash": result.chats[0].access_hash = 2
            elif defect == "full-id": result.full_chat.id = 9
            elif defect == "full-constructor": result.full_chat = tl.ChannelForbidden(8, 1, "Unavailable")
            elif defect == "duplicate": result.chats *= 2
            elif defect == "missing": result.chats = []
            elif defect == "malformed-flag": result.chats[0].slowmode_enabled = 1
            elif defect == "malformed-rights": result.chats[0].admin_rights = tl.ChatAdminRights(ban_users=1)
            elif defect == "failed": raise OSError()
            return result
        native.full_hook = changed
        view = await read(plugin, account, native)
        assert view.slow_mode_seconds is None and "group_slow_mode" not in view.ext["telegram"]
        assert view.ext["telegram"]["chat_settings"]["mute_state"] == "inherited"
        if defect == "malformed-flag": assert view.title == "Original" and view.about == "Description"
        with pytest.raises(rpc.PluginError): await slow(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_whole_forum_parent_historical_migration_allowed_but_topic_cannot_retarget():
    async def run():
        plugin, account, _, native = fixture()
        native.entity.forum = True
        native.full.migrated_from_chat_id = 9
        native.full.migrated_from_max_id = 10
        assert (await read(plugin, account, native)).slow_mode_seconds == 0
        with pytest.raises(rpc.InvalidParams):
            await plugin.group_set_slow_mode(account, SimpleNamespace(account_id="a", chat_id=native.chat_id, topic_id="10", seconds=5))
        await slow(plugin, account, native)
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("drift", ["interval", "title", "about", "rights", "hash", "kind", "self-hash"])
def test_original_interval_metadata_permission_identity_drift_refuses_before_write(drift):
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        if drift == "interval": native.full.slowmode_seconds = 10
        elif drift == "title": native.entity.title = "Other"
        elif drift == "about": native.full.about = "Other"
        elif drift == "rights": native.entity.admin_rights = tl.ChatAdminRights(ban_users=True)
        elif drift == "hash": native.entity.access_hash = 2
        elif drift == "kind": native.entity.megagroup = False; native.entity.broadcast = True
        else: native.owner_hash = 2
        with pytest.raises(rpc.PluginError) as caught: await slow(plugin, account, native)
        assert not caught.value.data.get("outcome") and not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("evidence", ["full", "update", "combined"])
def test_rich_exact_target_acknowledgement(evidence):
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        def reply(value):
            if evidence == "full": value.updates = []
            elif evidence == "update": value.chats = []
            else: value = tl.UpdatesCombined(value.updates, value.users, value.chats, NOW, 1, 1)
            return codec(value)
        native.reply_hook = reply
        await slow(plugin, account, native)
        assert len(writes(native)) == 1 and native.full_calls == 3
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["true", "dict", "short", "too-long", "foreign", "duplicate-row", "duplicate-event", "wrong-title", "bad-event-id", "bad-date", "bad-seq", "updates-bound", "chats-bound", "size"])
def test_possible_dispatch_unsupported_ack_is_unknown_without_retry_or_readback(defect):
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        def reply(value):
            if defect == "true": return True
            if defect == "dict": return {"updates": []}
            if defect == "short": return tl.UpdateShort(tl.UpdateChannel(8), NOW)
            if defect == "too-long": return tl.UpdatesTooLong()
            if defect == "foreign": value.chats = []; value.updates = [tl.UpdateChannel(9)]
            elif defect == "duplicate-row": value.chats *= 2
            elif defect == "duplicate-event": value.updates *= 2
            elif defect == "wrong-title": value.chats[0].title = "Other"
            elif defect == "bad-event-id": value.updates[0].channel_id = True
            elif defect == "bad-date": value.date = None
            elif defect == "bad-seq": value.seq = True
            elif defect == "updates-bound": value.updates *= 513
            elif defect == "chats-bound": value.chats.extend([tl.ChatEmpty(i + 10) for i in range(256)])
            elif defect == "size": value.chats[0].restriction_reason = [tl.RestrictionReason("all", "test", "x" * (1024*1024))]
            return value
        native.reply_hook = reply
        with pytest.raises(rpc.PluginError) as caught: await slow(plugin, account, native)
        assert caught.value.data["outcome"] == "unknown" and caught.value.data["retry_safe"] is False
        assert len(writes(native)) == 1 and native.full_calls == 2
        with pytest.raises(rpc.Unavailable): await slow(plugin, account, native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["interval", "title", "about", "full", "self-hash", "run", "caps"])
def test_acknowledged_but_failed_exact_readback_remains_unknown(defect):
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        def changed(server):
            if defect == "interval": server.full.slowmode_seconds = 10
            elif defect == "title": server.entity.title = "Other"
            elif defect == "about": server.full.about = "Other"
            elif defect == "full": server.full.id = 9
            elif defect == "self-hash": server.owner_hash = 2
            elif defect == "run": chat_flags.invalidate(account)
            else: plugin.capabilities["group.slow_mode"]["choices"][1] = 7
        native.after_write = changed
        with pytest.raises(rpc.PluginError) as caught: await slow(plugin, account, native)
        assert caught.value.data["outcome"] == "unknown" and caught.value.data["retry_safe"] is False
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("error", [tg.ChatAdminRequiredError, tg.ChannelPrivateError, tg.ChannelInvalidError, tg.SecondsInvalidError, tg.ChatNotModifiedError])
def test_trusted_refusals_consume_original_proof(error):
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        native.reject = error(request=None)
        with pytest.raises(rpc.PluginError) as caught: await slow(plugin, account, native)
        assert not caught.value.data.get("outcome") and len(writes(native)) == 1
        with pytest.raises(rpc.Unavailable): await slow(plugin, account, native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("operation", ["read", "failed-read", "flags", "auto-delete", "title", "about", "slow"])
def test_every_admitted_settings_operation_consumes_sibling_views(operation):
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        if operation in ("read", "failed-read"):
            if operation == "failed-read":
                async def bad(value): raise OSError()
                native.full_hook = bad
            await read(plugin, account, native)
            if operation == "read": await slow(plugin, account, native); return
        elif operation == "flags": await plugin.chats_set_flags(account, dto.ChatsSetFlagsParams(account_id="a", chat_id=native.chat_id, pinned=True))
        elif operation == "auto-delete":
            # Admission consumes views even when this independent route refuses.
            with pytest.raises(rpc.PluginError): await plugin.chats_set_auto_delete(account, dto.ChatsSetAutoDeleteParams(account_id="a", chat_id=native.chat_id, seconds=10))
        elif operation == "title": await title(plugin, account, native)
        elif operation == "about": await about(plugin, account, native)
        else: await slow(plugin, account, native)
        with pytest.raises(rpc.Unavailable): await slow(plugin, account, native, 30)
        with pytest.raises(rpc.Unavailable): await title(plugin, account, native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("capability", [True, None, {"choices": [0, 10, 30, 60, 300, 900, 3600]}, {"choices": [0, True, 10, 30, 60, 300, 900, 3600]}, {"choices": [0, 5, 10, 30, 60, 300, 900, 900]}])
def test_malformed_choices_do_not_mint_write_authority(capability):
    async def run():
        plugin, account, _, native = fixture()
        plugin.capabilities["group.slow_mode"] = capability
        view = await read(plugin, account, native)
        assert view.slow_mode_seconds == 0 and view.ext["telegram"]["group_slow_mode"]["can_set"] is False
        assert account.data["chat_settings_work"]["slow_view"] is None
        with pytest.raises(rpc.PluginError): await slow(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_original_read_start_expiry_and_cancelled_actual_work_hold_shared_lane(monkeypatch):
    async def run():
        plugin, account, _, native = fixture()
        clock = [100.0]
        monkeypatch.setattr(chat_flags, "monotonic", lambda: clock[0])
        monkeypatch.setattr(group_slow_mode, "monotonic", lambda: clock[0])
        async def late(value): clock[0] += 59; return value
        native.full_hook = late
        await read(plugin, account, native)
        assert account.data["chat_settings_work"]["slow_view"]["expires"] == 160
        clock[0] += 2
        with pytest.raises(rpc.PluginError): await slow(plugin, account, native)
        assert not writes(native)
        native.full_hook = None
        await read(plugin, account, native)
        entered, release = asyncio.Event(), asyncio.Event()
        async def held(request):
            if type(request) is SLOW:
                entered.set()
                await release.wait()
        native.request_hook = held
        caller = asyncio.create_task(slow(plugin, account, native))
        try:
            await entered.wait(); caller.cancel()
            with pytest.raises(rpc.PluginError) as caught: await caller
            assert caught.value.data["outcome"] == "unknown"
            with pytest.raises(rpc.Unavailable): await read(plugin, account, native)
            with pytest.raises(rpc.Unavailable): await title(plugin, account, native)
            draining = asyncio.create_task(chat_flags.drain(account)); await asyncio.sleep(0)
            assert not draining.done() and plugin._chat_settings_pool["accounts"] == {"a"}
            release.set(); await draining
        finally:
            release.set(); await asyncio.gather(caller, return_exceptions=True); await chat_flags.drain(account)
        assert len(writes(native)) == 1 and not plugin._chat_settings_pool["accounts"]
    asyncio.run(asyncio.wait_for(run(), 5))


def test_sdk_frozen_setter_choices_and_fresh_reads_without_events(metadata_core):
    core = metadata_core
    caps = core.initialize(api_version="1.3.0")["capabilities"]
    assert caps["group.slow_mode"] == {"choices": list(group_slow_mode.CHOICES)}
    core.start("a", {"api_id": 222}, {"api_hash": "0" * 32}); core.event("status", account_id="a", state="connected")
    before = len(core.all_events)
    for seconds in (5, 0, 10, 30, 60, 300, 900, 3600):
        view = core.call("chats.get", {"account_id": "a", "chat_id": "-1000000000008"})["conversation"]
        assert view["ext"]["telegram"]["group_slow_mode"] == {"kind": "supergroup", "can_set": True}
        assert core.call("group.set_slow_mode", {"account_id": "a", "chat_id": "-1000000000008", "seconds": seconds}) == {}
        view = core.call("chats.get", {"account_id": "a", "chat_id": "-1000000000008"})["conversation"]
        assert view["slow_mode_seconds"] == seconds and view["title"] == "Original" and view["about"] == "Description"
    assert len(core.all_events) == before and core.call("ping") == {} and core.shutdown() == 0


def test_combined_native_proof_capacity_is_bounded_without_live_eviction():
    async def run():
        plugin, account, _, native = fixture()
        first = (account, native)
        for index in range(32):
            if index:
                _, account, _, native = fixture(name=f"isolated-{index}", plugin=plugin)
            view = await read(plugin, account, native)
            assert view.ext["telegram"]["group_slow_mode"]["can_set"] is True
        _, overflow, _, remote = fixture(name="overflow", plugin=plugin)
        view = await read(plugin, overflow, remote)
        assert view.slow_mode_seconds == 0 and view.title == "Original"
        assert view.ext["telegram"]["group_slow_mode"]["can_set"] is False
        assert view.ext["telegram"]["group_metadata"]["can_edit_title"] is False
        assert overflow.data["chat_settings_work"]["slow_view"] is None
        await slow(plugin, *first)
        assert len(writes(first[1])) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


def test_noop_consumes_view_without_any_mutation_or_success_synthesis():
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        with pytest.raises(rpc.InvalidParams): await slow(plugin, account, native, 0)
        assert not writes(native) and native.full_calls == 2
        with pytest.raises(rpc.Unavailable): await slow(plugin, account, native)
        with pytest.raises(rpc.Unavailable): await title(plugin, account, native)
    asyncio.run(asyncio.wait_for(run(), 5))
