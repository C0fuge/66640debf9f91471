"""Finite whole-chat settings: exact TL requests, observations and actual owners."""
import asyncio
import copy
from datetime import UTC, datetime
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.wire import to_wire
from telethon import errors as tg, functions, types as tl
from telethon.extensions import BinaryReader

from telegram_plugin import chat_flags
from telegram_plugin.plugin import TelegramPlugin
from test_chat_flags import snapshot

CHAT = "-1000000000008"
READ = functions.messages.GetPeerDialogsRequest
NOTIFY = functions.account.GetNotifySettingsRequest
MUTE = functions.account.UpdateNotifySettingsRequest
TTL = functions.messages.SetHistoryTTLRequest
WRITES = (MUTE, TTL, functions.messages.ToggleDialogPinRequest,
          functions.messages.MarkDialogUnreadRequest, functions.folders.EditPeerFoldersRequest)
FUTURE = datetime(2030, 1, 1, tzinfo=UTC)


class Native:
    def __init__(self):
        self.calls = []
        self.entity = tl.Channel(8, "Sample", tl.ChatPhotoEmpty(), FUTURE, megagroup=True, creator=True)
        self.notify = tl.PeerNotifySettings(show_previews=False, silent=True, stories_muted=False,
            stories_hide_sender=True, ios_sound=tl.NotificationSoundLocal("Title", "payload"),
            android_sound=tl.NotificationSoundLocal("Title", "payload"), other_sound=tl.NotificationSoundLocal("Title", "payload"),
            stories_ios_sound=tl.NotificationSoundRingtone(123), stories_android_sound=tl.NotificationSoundRingtone(123),
            stories_other_sound=tl.NotificationSoundRingtone(123))
        self.ttl = 86400
        self.owner = 1
        self.self_min = False
        self.hook = None

    async def me(self, **kwargs):
        assert not kwargs.get("input_peer"), "cached self cannot establish original identity"
        return tl.User(self.owner, access_hash=0, is_self=True, min=self.self_min)

    async def resolve(self, peer):
        assert peer == tl.PeerChannel(8)
        return tl.InputPeerChannel(8, 0)

    async def __call__(self, request):
        request = BinaryReader(bytes(request)).tgread_object()
        self.calls.append(request)
        if self.hook:
            override = await self.hook(request)
            if override is not None:
                return override
        if isinstance(request, READ):
            assert request.peers == [tl.InputDialogPeer(tl.InputPeerChannel(8, 0))]
            result = snapshot(tl.PeerChannel(8), copy.deepcopy(self.entity), pinned=True, marked=True)
            result.dialogs[0].ttl_period = self.ttl
            return result
        if isinstance(request, NOTIFY):
            assert request.peer == tl.InputNotifyPeer(tl.InputPeerChannel(8, 0))
            return copy.deepcopy(self.notify)
        if isinstance(request, MUTE):
            assert request.peer == tl.InputNotifyPeer(tl.InputPeerChannel(8, 0))
            self.notify.mute_until = request.settings.mute_until
            return True
        if isinstance(request, TTL):
            assert request.peer == tl.InputPeerChannel(8, 0)
            self.ttl = request.period or None
            return tl.UpdatesTooLong()
        raise AssertionError(type(request))


def fixture(name="a", plugin=None):
    native = Native()
    client = AsyncMock(side_effect=native.__call__)
    client.get_me.side_effect = native.me
    client.get_input_entity.side_effect = native.resolve
    owner = SimpleNamespace(id=name, running=True, state="connected",
        data={"client": client, "sync_lock": asyncio.Lock()}, conversations_upsert=AsyncMock())
    plugin = plugin or TelegramPlugin()
    plugin.accounts[name] = owner
    return plugin, owner, client, native


async def read(plugin, owner):
    return to_wire(await plugin.chats_get(owner, dto.ChatsGetParams(account_id=owner.id, chat_id=CHAT)))["conversation"]


async def mute(plugin, owner, **fields):
    return await plugin.chats_set_flags(owner, dto.ChatsSetFlagsParams(account_id=owner.id, chat_id=CHAT, **fields))


async def timer(plugin, owner, seconds):
    return await plugin.chats_set_auto_delete(owner, dto.ChatsSetAutoDeleteParams(account_id=owner.id, chat_id=CHAT, seconds=seconds))


def mutations(native):
    return [request for request in native.calls if isinstance(request, WRITES)]


def observed(owner):
    args, kwargs = owner.conversations_upsert.await_args
    assert kwargs == {"ack": True}
    return to_wire(args[0][0])


def test_fresh_inherited_explicit_and_mixed_read_only_settings():
    async def run():
        plugin, owner, client, native = fixture()
        result = await read(plugin, owner)
        assert result["auto_delete_seconds"] == 86400
        assert result["ext"]["telegram"]["chat_settings"] == {
            "mute_state": "inherited", "can_set_mute": True, "can_set_auto_delete": True}
        assert "muted" not in result and "mute_until" not in result
        native.notify.mute_until = FUTURE
        native.notify.other_sound = tl.NotificationSoundNone()
        result = await read(plugin, owner)
        assert result["muted"] is True and result["mute_until"] == "2030-01-01T00:00:00.000Z"
        assert result["ext"]["telegram"]["chat_settings"]["can_set_mute"] is False
        assert result["pinned"] is True and result["marked_unread"] is True
        assert client.get_me.await_count == 4 and not mutations(native)
        owner.conversations_upsert.assert_not_awaited()
        with pytest.raises(rpc.NotSupported): await mute(plugin, owner, muted=False, pinned=False)
        assert not mutations(native)
    asyncio.run(run())


@pytest.mark.parametrize("failure", ["network", "shape", "invalid_bool", "invalid_sound", "invalid_date"])
def test_failed_settings_subread_preserves_flags_and_timer_but_grants_no_mute(failure):
    async def run():
        plugin, owner, _, native = fixture()
        async def hook(request):
            if isinstance(request, NOTIFY):
                if failure == "network": raise OSError("private detail")
                if failure == "shape": return False
        native.hook = hook
        if failure == "invalid_bool": native.notify.silent = 1
        if failure == "invalid_sound": native.notify.other_sound = tl.PeerUser(3)
        if failure == "invalid_date": native.notify.mute_until = datetime(2000, 1, 1)
        result = await read(plugin, owner)
        assert result["pinned"] is True and result["auto_delete_seconds"] == 86400
        assert result["ext"]["telegram"]["chat_settings"] == {
            "mute_state": "unknown", "can_set_mute": False, "can_set_auto_delete": True}
        with pytest.raises(rpc.NotSupported): await mute(plugin, owner, muted=False, archived=True)
        assert not mutations(native)
    asyncio.run(run())


@pytest.mark.parametrize("desired", [True, False])
def test_one_finite_mute_or_epoch_unmute_preserves_full_representable_snapshot(desired):
    async def run():
        plugin, owner, _, native = fixture()
        if not desired: native.notify.mute_until = FUTURE
        await mute(plugin, owner, muted=desired, **({"mute_until": FUTURE} if desired else {}))
        assert len(mutations(native)) == 1
        request = mutations(native)[0]
        assert isinstance(request, MUTE)
        assert request.settings.show_previews is False and request.settings.silent is True
        assert request.settings.stories_muted is False and request.settings.stories_hide_sender is True
        assert request.settings.sound == tl.NotificationSoundLocal("Title", "payload")
        assert request.settings.stories_sound == tl.NotificationSoundRingtone(123)
        assert request.settings.mute_until == (FUTURE if desired else datetime.fromtimestamp(0, UTC))
        result = observed(owner)
        assert result["muted"] is desired and result["mute_until"] == ("2030-01-01T00:00:00.000Z" if desired else "1970-01-01T00:00:00.000Z")
        assert [type(request) for request in native.calls] == [READ, NOTIFY, READ, NOTIFY, MUTE, READ, NOTIFY]
    asyncio.run(run())


@pytest.mark.parametrize("fields", [{"muted": True}, {"muted": False, "mute_until": FUTURE},
    {"mute_until": FUTURE}, {"muted": 1}, {"archived": "yes"},
    {"muted": True, "mute_until": datetime(2000, 1, 1, tzinfo=UTC)},
    {"muted": True, "mute_until": FUTURE.replace(tzinfo=None)},
    {"muted": True, "mute_until": FUTURE.replace(microsecond=1)},
    {"muted": True, "mute_until": datetime(2040, 1, 1, tzinfo=UTC)}])
def test_invalid_combination_rejected_before_any_constituent_flag_write(fields):
    async def run():
        plugin, owner, _, native = fixture()
        with pytest.raises(rpc.PluginError): await mute(plugin, owner, pinned=False, **fields)
        assert not native.calls and not mutations(native)
        owner.conversations_upsert.assert_not_awaited()
    asyncio.run(run())


@pytest.mark.parametrize("seconds", [0, 12345, 2147483647])
def test_timer_actual_updates_ack_exact_confirmation_and_off_absence(seconds):
    async def run():
        plugin, owner, _, native = fixture()
        await timer(plugin, owner, seconds)
        assert len(mutations(native)) == 1 and mutations(native)[0].period == seconds
        assert observed(owner)["auto_delete_seconds"] == seconds
        assert [type(request) for request in native.calls] == [READ, NOTIFY, READ, TTL, READ, NOTIFY]
    asyncio.run(run())


@pytest.mark.parametrize("mode", ["member", "admin_without_change", "left", "min", "unknown_creator"])
def test_current_full_entity_rights_are_required_for_timer(mode):
    async def run():
        plugin, owner, _, native = fixture()
        native.entity.creator = False
        if mode == "admin_without_change": native.entity.admin_rights = tl.ChatAdminRights(delete_messages=True)
        if mode == "left": native.entity.creator, native.entity.left = True, True
        if mode == "min": native.entity.creator, native.entity.min = True, True
        if mode == "unknown_creator": native.entity.creator = 1
        with pytest.raises(rpc.PluginError): await timer(plugin, owner, 0)
        assert not mutations(native)
    asyncio.run(run())


@pytest.mark.parametrize("seconds", [True, -1, 2**31, 1.5, "60"])
def test_invalid_timer_seconds_never_dispatch(seconds):
    async def run():
        plugin, owner, _, native = fixture()
        with pytest.raises(rpc.InvalidParams): await timer(plugin, owner, seconds)
        assert not native.calls
    asyncio.run(run())


@pytest.mark.parametrize("failure", [False, {}, OSError(), TimeoutError(), "mismatch", "ack_lost"])
def test_dispatched_timer_failure_is_unknown_without_replay(failure):
    async def run():
        plugin, owner, _, native = fixture()
        async def hook(request):
            if isinstance(request, TTL):
                if isinstance(failure, BaseException): raise failure
                if failure == "mismatch": return tl.UpdatesTooLong()
                if failure != "ack_lost": return failure
        native.hook = hook
        if failure == "ack_lost": owner.conversations_upsert.side_effect = TimeoutError()
        with pytest.raises(rpc.PluginError) as error: await timer(plugin, owner, 0)
        assert error.value.data["outcome"] == "unknown" and error.value.data["retry_safe"] is False
        assert len(mutations(native)) == 1
    asyncio.run(run())


def test_not_modified_requires_new_matching_timer_and_server_denial_is_definite():
    async def run():
        for outcome in ("matching", "wrong", "forbidden"):
            plugin, owner, _, native = fixture()
            async def hook(request):
                if isinstance(request, TTL):
                    if outcome == "forbidden": raise tg.ChatAdminRequiredError(request)
                    if outcome == "matching": native.ttl = None
                    raise tg.ChatNotModifiedError(request)
            native.hook = hook
            if outcome == "matching":
                await timer(plugin, owner, 0)
                assert observed(owner)["auto_delete_seconds"] == 0
            else:
                with pytest.raises(rpc.PluginError) as error: await timer(plugin, owner, 0)
                assert (error.value.data.get("outcome") == "unknown") is (outcome == "wrong")
            assert len(mutations(native)) == 1
    asyncio.run(run())


@pytest.mark.parametrize("change", ["owner", "client", "run", "capability", "self", "partial_self"])
def test_original_owner_run_capability_and_full_self_are_rechecked_before_write(change):
    async def run():
        plugin, owner, _, native = fixture()
        count = 0
        async def hook(request):
            nonlocal count
            if isinstance(request, READ):
                count += 1
                if count == 2:
                    if change == "owner": plugin.accounts[owner.id] = SimpleNamespace(id=owner.id)
                    elif change == "client": owner.data["client"] = object()
                    elif change == "run": chat_flags.invalidate(owner)
                    elif change == "capability": plugin.capabilities["auto_delete"] = False
                    elif change == "self": native.owner = 2
                    else: native.self_min = True
        native.hook = hook
        with pytest.raises(rpc.PluginError): await timer(plugin, owner, 0)
        assert not mutations(native)
        owner.conversations_upsert.assert_not_awaited()
    asyncio.run(run())


def test_cancelled_caller_retains_actual_admission_until_mutation_settles():
    async def run():
        plugin, owner, _, native = fixture()
        entered, release = asyncio.Event(), asyncio.Event()
        async def hook(request):
            if isinstance(request, TTL):
                entered.set()
                await release.wait()
        native.hook = hook
        task = asyncio.create_task(timer(plugin, owner, 0))
        await entered.wait()
        task.cancel()
        with pytest.raises(rpc.PluginError) as error: await task
        assert error.value.data["outcome"] == "unknown"
        with pytest.raises(rpc.Unavailable): await timer(plugin, owner, 0)
        assert owner.id in plugin._chat_settings_pool["accounts"]
        release.set()
        await chat_flags.drain(owner)
        assert not plugin._chat_settings_pool["accounts"] and not owner.data["chat_settings_tasks"]
        assert len(mutations(native)) == 1
        owner.conversations_upsert.assert_not_awaited()
    asyncio.run(asyncio.wait_for(run(), 5))


def test_object_capability_is_enabled_and_postwrite_self_change_cannot_ingest():
    async def run():
        plugin, owner, _, native = fixture()
        plugin.capabilities["chat.get"] = {}
        assert (await read(plugin, owner))["pinned"] is True
        async def hook(request):
            if isinstance(request, TTL): native.owner = 2
        native.hook = hook
        with pytest.raises(rpc.PluginError) as error: await timer(plugin, owner, 0)
        assert error.value.data["outcome"] == "unknown" and len(mutations(native)) == 1
        owner.conversations_upsert.assert_not_awaited()
    asyncio.run(run())


def test_deadline_bounds_the_actual_job_and_releases_admission(monkeypatch):
    async def run():
        plugin, owner, _, native = fixture()
        monkeypatch.setitem(chat_flags.METHODS, "chats.set_auto_delete", SimpleNamespace(timeout_seconds=0.01))
        async def hook(request):
            if isinstance(request, TTL): await asyncio.Event().wait()
        native.hook = hook
        with pytest.raises(rpc.PluginError) as error: await timer(plugin, owner, 0)
        assert error.value.data["outcome"] == "unknown"
        await chat_flags.drain(owner)
        assert not plugin._chat_settings_pool["accounts"] and len(mutations(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))
