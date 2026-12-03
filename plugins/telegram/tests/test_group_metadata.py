"""Whole peer metadata: exact full snapshots, one attempt, shared actual lifetime."""
import asyncio
import copy
import os
import sys
from dataclasses import replace
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.testing import FakeCore, schema_check
from contact_hub_sdk.wire import to_wire
from telethon import errors as tg, functions, types as tl

from group_metadata_native import Native, FULL, TITLE, ABOUT, READ, codec
from stub import NOW
from telegram_plugin import chat_flags, group_metadata
from telegram_plugin.plugin import TelegramPlugin


def fixture(kind="supergroup", name="a", plugin=None):
    native = Native(kind)
    client = AsyncMock(side_effect=native.__call__)
    client.get_me.side_effect = native.me
    client.get_input_entity.side_effect = native.resolve
    client.session = SimpleNamespace(close=lambda: None)
    account = SimpleNamespace(id=name, running=True, state="connected", data={"client": client, "sync_lock": asyncio.Lock()},
                              conversations_upsert=AsyncMock())
    plugin = plugin or TelegramPlugin()
    plugin.core_api_version = (1, 3, 0)
    plugin.accounts[name] = account
    return plugin, account, client, native


async def read(plugin, account, native):
    return (await plugin.chats_get(account, dto.ChatsGetParams(account_id=account.id, chat_id=native.chat_id))).conversation


async def title(plugin, account, native, value="Changed"):
    return await plugin.group_edit_title(account, dto.GroupEditTitleParams(account_id=account.id, chat_id=native.chat_id, title=value))


async def about(plugin, account, native, value=""):
    return await plugin.group_edit_about(account, dto.GroupEditAboutParams(account_id=account.id, chat_id=native.chat_id, about=value))


def writes(native):
    return [request for request in native.calls if type(request) in TITLE or type(request) is ABOUT]


@pytest.mark.parametrize("kind", ["basicGroup", "supergroup", "broadcast"])
def test_actual_full_read_and_two_independent_writes_preserve_settings_and_untouched_field(kind):
    async def run():
        plugin, account, client, native = fixture(kind)
        observed = await read(plugin, account, native)
        assert observed.title == "Original" and observed.about == "Description"
        assert observed.ext["telegram"]["group_metadata"] == {"kind": kind, "can_edit_title": True, "can_edit_about": True}
        assert observed.ext["telegram"]["chat_settings"]["mute_state"] == "inherited" and observed.pinned is False
        assert to_wire(await title(plugin, account, native)) == {}
        assert native.entity.title == "Changed" and native.full.about == "Description" and native.full_calls == 3
        with pytest.raises(rpc.Unavailable): await about(plugin, account, native)
        await read(plugin, account, native)
        assert to_wire(await about(plugin, account, native)) == {}
        assert native.full.about == "" and native.entity.title == "Changed" and len(writes(native)) == 2
        account.conversations_upsert.assert_not_awaited()
        assert all(not call.kwargs.get("input_peer") for call in client.get_me.await_args_list)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("kind", ["basicGroup", "supergroup", "broadcast"])
@pytest.mark.parametrize("rights,allowed", [("creator", True), ("change_info", True), ("other", False), ("member", False), ("default-unrestricted", False)])
def test_only_fresh_creator_or_explicit_admin_change_info_grants_editing(kind, rights, allowed):
    async def run():
        plugin, account, _, native = fixture(kind)
        native.entity.creator = rights == "creator"
        native.entity.admin_rights = tl.ChatAdminRights(change_info=True) if rights == "change_info" else tl.ChatAdminRights(other=True) if rights == "other" else None
        if rights == "default-unrestricted": native.entity.default_banned_rights = tl.ChatBannedRights(NOW, change_info=False)
        observed = await read(plugin, account, native)
        assert observed.ext["telegram"]["group_metadata"]["can_edit_title"] is allowed
        assert observed.title == "Original" and observed.about == "Description"
        if allowed: await title(plugin, account, native)
        else:
            with pytest.raises(rpc.Forbidden): await title(plugin, account, native)
        assert len(writes(native)) == int(allowed)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["full-constructor", "full-id", "full-bool-id", "missing", "duplicate", "forbidden", "min", "left", "gigagroup", "monoforum", "classification", "hash", "admin-type", "admin-flag", "title", "about", "users", "chats", "size"])
def test_failed_metadata_subread_preserves_independent_flags_without_empty_description_or_proof(defect):
    async def run():
        plugin, account, _, native = fixture()
        async def changed(value):
            entity = value.chats[0]
            if defect == "full-constructor": value.full_chat = tl.ChatFull(8, "Wrong", tl.ChatParticipants(8, [], 1), tl.PeerNotifySettings())
            elif defect == "full-id": value.full_chat.id = 9
            elif defect == "full-bool-id": value.full_chat.id = True
            elif defect == "missing": value.chats = []
            elif defect == "duplicate": value.chats *= 2
            elif defect == "forbidden": value.chats = [tl.ChannelForbidden(8, 1, "Unavailable", megagroup=True)]
            elif defect in ("min", "left", "gigagroup", "monoforum"): setattr(entity, defect, True)
            elif defect == "classification": entity.broadcast = True
            elif defect == "hash": entity.access_hash = 2
            elif defect == "admin-type": entity.admin_rights = tl.ChatBannedRights(NOW)
            elif defect == "admin-flag": entity.admin_rights = tl.ChatAdminRights(change_info=1)
            elif defect == "title": entity.title = "\ud800"
            elif defect == "about": value.full_chat.about = None
            elif defect == "users": value.users = [tl.User(i + 1) for i in range(257)]
            elif defect == "chats": value.chats.extend([tl.ChatEmpty(i + 10) for i in range(256)])
            else: value.full_chat.pending_suggestions = ["x" * (1024 * 1024)]
            return value
        native.full_hook = changed
        observed = await read(plugin, account, native)
        assert observed.ext["telegram"]["chat_settings"]["mute_state"] == "inherited"
        assert observed.pinned is False and observed.marked_unread is False
        assert "group_metadata" not in observed.ext["telegram"] and observed.title is None and observed.about is None
        assert account.data["chat_settings_work"]["group_view"] is None
        with pytest.raises(rpc.Unavailable): await title(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("drift", ["title", "about", "rights", "hash", "kind"])
def test_original_metadata_and_permission_signature_drift_refuses_before_write(drift):
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        if drift == "title": native.entity.title = "Other"
        elif drift == "about": native.full.about = "Other"
        elif drift == "rights": native.entity.admin_rights = tl.ChatAdminRights(change_info=True)
        elif drift == "hash": native.entity.access_hash = 2
        else: native.entity.megagroup = False; native.entity.broadcast = True
        with pytest.raises(rpc.PluginError) as caught: await title(plugin, account, native)
        assert not caught.value.data.get("outcome") and not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("evidence", ["full", "update", "service", "combined"])
def test_title_requires_actual_rich_target_evidence_then_full_readback(evidence):
    async def run():
        plugin, account, _, native = fixture()
        def reply(value):
            if evidence == "full": value.updates = []
            elif evidence == "update": value.chats = []
            elif evidence == "service":
                value.chats = []
                # Telethon patches MessageService with custom.Message's ctor:
                # its fourth positional argument is message, not service action.
                service = tl.MessageService(id=17, peer_id=tl.PeerChannel(8), date=NOW,
                                            action=tl.MessageActionChatEditTitle("Changed"))
                value.updates = [tl.UpdateNewChannelMessage(service, 1, 1)]
                return codec(value)
            else: return tl.UpdatesCombined(value.updates, value.users, value.chats, NOW, 1, 1)
            return value
        native.reply_hook = reply
        await read(plugin, account, native)
        await title(plugin, account, native)
        assert len(writes(native)) == 1 and native.full_calls == 3
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["bool", "truthy", "short", "dict", "foreign", "wrong-title", "duplicate", "seq", "date", "bounds", "counterpart", "readback-id", "lost-readback", "service-wrong-title", "service-foreign"])
def test_title_ambiguous_ack_or_readback_is_unknown_and_cannot_replay(defect):
    async def run():
        plugin, account, _, native = fixture()
        def reply(value):
            if defect == "bool": return True
            if defect == "truthy": return 1
            if defect == "short": return tl.UpdatesTooLong()
            if defect == "dict": return {"updates": []}
            if defect == "foreign": return tl.Updates([tl.UpdateChannel(9)], [], [], NOW, 1)
            if defect in ("service-wrong-title", "service-foreign"):
                service = tl.MessageService(id=17, peer_id=tl.PeerChannel(9 if defect == "service-foreign" else 8), date=NOW,
                    action=tl.MessageActionChatEditTitle("Foreign" if defect == "service-wrong-title" else "Changed"))
                return codec(tl.Updates([tl.UpdateNewChannelMessage(service, 1, 1)], [], [], NOW, 1))
            if defect == "wrong-title": value.chats[0].title = "Foreign"
            elif defect == "duplicate": value.chats *= 2
            elif defect == "seq": value.seq = True
            elif defect == "date": value.date = None
            elif defect == "bounds": value.updates = [tl.UpdateChannel(8)] * 513
            return value
        native.reply_hook = reply
        if defect == "counterpart": native.after_write = lambda server: setattr(server.full, "about", "Other")
        if defect in ("readback-id", "lost-readback"):
            async def post(value):
                if native.full_calls == 3:
                    if defect == "lost-readback": raise OSError("synthetic loss")
                    value.full_chat.id = 9
                return value
            native.full_hook = post
        await read(plugin, account, native)
        with pytest.raises(rpc.PluginError) as caught: await title(plugin, account, native)
        assert caught.value.data["outcome"] == "unknown" and caught.value.data["retry_safe"] is False
        with pytest.raises(rpc.Unavailable): await title(plugin, account, native, "Again")
        assert len(writes(native)) == 1
        account.conversations_upsert.assert_not_awaited()
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("reply", [False, 1, {}, None])
def test_about_requires_literal_true_and_does_not_infer_clear_from_malformed_reply(reply):
    async def run():
        plugin, account, _, native = fixture()
        native.reply_hook = lambda _: reply
        await read(plugin, account, native)
        with pytest.raises(rpc.PluginError) as caught: await about(plugin, account, native)
        assert caught.value.data["outcome"] == "unknown" and len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("error", [rpc.Forbidden(), tg.ChatNotModifiedError(None), tg.ChatAboutNotModifiedError(None)])
def test_trusted_server_refusal_is_not_success_and_consumes_original(error):
    async def run():
        plugin, account, _, native = fixture()
        native.reject = error
        await read(plugin, account, native)
        with pytest.raises(rpc.PluginError) as caught: await title(plugin, account, native)
        assert not caught.value.data.get("outcome") and len(writes(native)) == 1
        with pytest.raises(rpc.Unavailable): await title(plugin, account, native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("field,value", [("title", ""), ("title", " "), ("title", "x" * 129), ("title", "😀" * 65), ("title", "\ud800"), ("title", "x\0y"), ("about", None), ("about", "x" * 256), ("about", "x\0y")])
def test_all_input_combinations_are_rejected_before_io(field, value):
    async def run():
        plugin, account, _, native = fixture()
        with pytest.raises(rpc.InvalidParams):
            await (title(plugin, account, native, value) if field == "title" else about(plugin, account, native, value))
        assert native.calls == []
    asyncio.run(asyncio.wait_for(run(), 5))


def test_local_utf16_boundaries_and_exact_text_are_not_silently_normalized():
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        await title(plugin, account, native, "😀" * 64)
        assert writes(native)[0].title == "😀" * 64
        await read(plugin, account, native)
        await about(plugin, account, native, "😀" * 127 + "x")
        assert writes(native)[1].about == "😀" * 127 + "x"
        await read(plugin, account, native)
        await title(plugin, account, native, "  Exact  ")
        assert native.entity.title == "  Exact  "
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("kind", ["basicGroup", "supergroup", "broadcast"])
def test_exact_full_constructor_is_required_even_when_id_and_title_match(kind):
    async def run():
        plugin, account, _, native = fixture(kind)
        async def wrong(value):
            value.full_chat = copy.deepcopy(Native("supergroup" if kind == "basicGroup" else "basicGroup").full)
            return value
        native.full_hook = wrong
        observed = await read(plugin, account, native)
        assert "group_metadata" not in observed.ext["telegram"]
        with pytest.raises(rpc.Unavailable): await title(plugin, account, native)
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_migrated_basic_group_and_topic_scope_never_retarget_metadata():
    async def run():
        plugin, account, _, native = fixture("basicGroup")
        native.entity.migrated_to = tl.InputChannel(9, 2)
        observed = await read(plugin, account, native)
        assert "group_metadata" not in observed.ext["telegram"]
        with pytest.raises(rpc.Unavailable): await title(plugin, account, native)
        count = len(native.calls)
        params = SimpleNamespace(account_id="a", chat_id=native.chat_id, title="Topic", topic_id="1")
        with pytest.raises(rpc.InvalidParams): await plugin.group_edit_title(account, params)
        assert len(native.calls) == count and not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_shared_existing_setting_admission_revokes_metadata_and_failed_replacement_never_revives_it():
    async def run():
        plugin, account, _, native = fixture()
        observed = await read(plugin, account, native)
        observed.title = "Forged cache"
        await title(plugin, account, native)  # DTO mutation is not private native authority.
        await read(plugin, account, native)
        await plugin.chats_set_flags(account, dto.ChatsSetFlagsParams(account_id="a", chat_id=native.chat_id, pinned=True))
        with pytest.raises(rpc.Unavailable): await about(plugin, account, native)
        async def failed(value): raise OSError("synthetic failed replacement")
        native.full_hook = failed
        assert "group_metadata" not in (await read(plugin, account, native)).ext["telegram"]
        native.full_hook = None
        with pytest.raises(rpc.Unavailable): await title(plugin, account, native)
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("point", ["before", "after"])
@pytest.mark.parametrize("change", ["self-id", "self-hash", "caps", "cap-value", "client", "version", "run", "owner"])
def test_original_fullself_and_control_identity_are_fenced_before_or_after_dispatch(point, change):
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account, native)
        def changed(server):
            if change == "self-id": server.owner = 101
            elif change == "self-hash": server.owner_hash = 2  # Same User ID is not original full-self authority.
            elif change == "caps": plugin.capabilities = dict(plugin.capabilities)
            elif change == "cap-value": plugin.capabilities["group.edit"] = False
            elif change == "client": account.data["client"] = AsyncMock()
            elif change == "version": plugin.core_api_version = (1, 2, 0)
            elif change == "run": chat_flags.invalidate(account)
            # A replacement SDK account has its own data, never the original's authority.
            else: plugin.accounts["a"] = SimpleNamespace(id="a", data={})
        if point == "before": changed(native)
        else: native.after_write = changed
        with pytest.raises(rpc.PluginError) as caught: await title(plugin, account, native)
        if point == "after": assert caught.value.data["outcome"] == "unknown" and len(writes(native)) == 1
        else: assert not caught.value.data.get("outcome") and not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_original_read_start_expiry_and_lock_wait_are_finite(monkeypatch):
    async def run():
        plugin, account, _, native = fixture()
        clock = [100.0]
        monkeypatch.setattr(chat_flags, "monotonic", lambda: clock[0])
        monkeypatch.setattr(group_metadata, "monotonic", lambda: clock[0])
        async def late(value): clock[0] += 59; return value
        native.full_hook = late
        await read(plugin, account, native)
        assert account.data["chat_settings_work"]["group_view"]["expires"] == 160
        clock[0] += 2
        with pytest.raises(rpc.PluginError): await title(plugin, account, native)
        assert not writes(native)
        monkeypatch.setitem(METHODS, "chats.get", replace(METHODS["chats.get"], timeout_seconds=.02))
        lock = account.data["sync_lock"]
        await lock.acquire()
        before = len(native.calls)
        try:
            with pytest.raises(rpc.RpcTimeout): await read(plugin, account, native)
        finally: lock.release()
        assert len(native.calls) == before and not plugin._chat_settings_pool["accounts"]
    asyncio.run(asyncio.wait_for(run(), 5))


def test_caller_loss_and_ignored_native_cancel_retain_shared_lane_and_actual_stop_drain():
    async def run():
        plugin, account, _, native = fixture()
        entered, cancelled, release = asyncio.Event(), asyncio.Event(), asyncio.Event()
        async def held(request):
            if type(request) in TITLE:
                entered.set()
                try: await release.wait()
                except asyncio.CancelledError: cancelled.set(); await release.wait()
        native.request_hook = held
        await read(plugin, account, native)
        caller = asyncio.create_task(title(plugin, account, native))
        try:
            await entered.wait(); caller.cancel()
            with pytest.raises(rpc.PluginError) as caught: await caller
            assert caught.value.data["outcome"] == "unknown"
            with pytest.raises(rpc.Unavailable): await read(plugin, account, native)
            with pytest.raises(rpc.Unavailable): await plugin.chats_set_flags(account, dto.ChatsSetFlagsParams(account_id="a", chat_id=native.chat_id, pinned=True))
            actual, = tuple(account.data["chat_settings_tasks"])
            actual.cancel(); await cancelled.wait(); chat_flags.invalidate(account)
            draining = asyncio.create_task(chat_flags.drain(account)); await asyncio.sleep(0)
            assert not draining.done() and plugin._chat_settings_pool["accounts"] == {"a"}
            release.set(); await draining
            assert not plugin._chat_settings_pool["accounts"] and len(writes(native)) == 1
        finally:
            release.set(); await asyncio.gather(caller, return_exceptions=True); await chat_flags.drain(account)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_four_shared_actual_accounts_keep_global_capacity_after_read_caller_loss():
    async def run():
        plugin, account, _, native = fixture()
        entered, release = asyncio.Queue(), asyncio.Event()
        async def held(request):
            if type(request) is READ: await entered.put(None); await release.wait()
        peers = [(account, native)]
        for key in ("b", "c", "d"):
            _, other, _, remote = fixture(name=key, plugin=plugin)
            peers.append((other, remote))
        for _, remote in peers: remote.request_hook = held
        callers = [asyncio.create_task(read(plugin, owner, remote)) for owner, remote in peers]
        try:
            for _ in peers: await entered.get()
            _, fifth, _, remote = fixture(name="e", plugin=plugin)
            with pytest.raises(rpc.Unavailable): await read(plugin, fifth, remote)
            assert not remote.calls and len(plugin._chat_settings_pool["accounts"]) == 4
            for caller in callers:
                caller.cancel()
                with pytest.raises(rpc.Cancelled): await caller
            assert len(plugin._chat_settings_pool["accounts"]) == 4
            with pytest.raises(rpc.Unavailable): await title(plugin, account, native)
        finally:
            release.set(); await asyncio.gather(*callers, return_exceptions=True)
            await asyncio.gather(*(chat_flags.drain(owner) for owner, _ in peers))
        assert not plugin._chat_settings_pool["accounts"] and all(len(remote.calls) == 1 for _, remote in peers)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.fixture
def metadata_core(tmp_path):
    root = Path(__file__).resolve().parents[1]
    bootstrap = """
import os,sys
def isolated(event,args):
    if event=='socket.connect': raise AssertionError('No network in metadata fixtures')
sys.addaudithook(isolated)
os.umask(0o077)
sys.path.insert(0,'tests')
from group_metadata_native import GroupMetadataStub
from telegram_plugin.plugin import TelegramPlugin
TelegramPlugin(factory=GroupMetadataStub).run()
"""
    with FakeCore([sys.executable, "-c", bootstrap], plugin_dir=root, tmp=tmp_path,
                  env={**os.environ, "HOME": str(tmp_path / "home")}, check=schema_check(root.parents[1] / "schemas")) as core:
        yield core


@pytest.mark.parametrize("mode,kind,chat", [(221, "basicGroup", "-8"), (222, "supergroup", "-1000000000008"), (223, "broadcast", "-1000000000008")])
def test_actual_sdk_full_metadata_and_both_frozen_setters_preserve_empty_about_without_events(metadata_core, mode, kind, chat):
    core = metadata_core
    assert core.initialize(api_version="1.3.0")["capabilities"]["group.edit"] is True
    core.start("a", {"api_id": mode}, {"api_hash": "0" * 32}); core.event("status", account_id="a", state="connected")
    before = len(core.all_events)
    observed = core.call("chats.get", {"account_id": "a", "chat_id": chat})["conversation"]
    assert observed["ext"]["telegram"]["group_metadata"] == {"kind": kind, "can_edit_title": True, "can_edit_about": True}
    assert observed["title"] == "Original" and observed["about"] == "Description"
    assert core.call("group.edit_title", {"account_id": "a", "chat_id": chat, "title": "Changed"}) == {}
    core.call("chats.get", {"account_id": "a", "chat_id": chat})
    assert core.call("group.edit_about", {"account_id": "a", "chat_id": chat, "about": ""}) == {}
    observed = core.call("chats.get", {"account_id": "a", "chat_id": chat})["conversation"]
    assert observed["title"] == "Changed" and observed["about"] == ""
    assert len(core.all_events) == before
    assert core.call("ping") == {} and core.shutdown() == 0
