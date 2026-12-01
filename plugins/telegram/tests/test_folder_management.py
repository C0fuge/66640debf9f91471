"""Original raw folder authority, one mutation, and preservation at the actual TL seam."""
import asyncio
import copy
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.wire import to_wire
from telethon import functions, types as tl

from folders_native import Native, codec
from telegram_plugin import folders
from telegram_plugin.plugin import TelegramPlugin


def manual(mid=7, name="Folder"):
    return tl.DialogFilter(mid, tl.TextWithEntities(name, [tl.MessageEntityCustomEmoji(0, 1, 13)]),
        [tl.InputPeerSelf()], [tl.InputPeerChat(7)], [tl.InputPeerChat(9)],
        emoticon="🙂", title_noanimate=True, color=3)


class MutableNative(Native):
    def __init__(self):
        super().__init__()
        self.filters = [manual(), tl.DialogFilterDefault(), manual(3, "Other")]
        self.reads, self.reply, self.after_write, self.write_hook = 0, True, None, None
        self.config = tl.help.AppConfig(1, tl.JsonObject([
            tl.JsonObjectValue("dialog_filters_limit_default", tl.JsonNumber(10)),
            tl.JsonObjectValue("dialog_filters_chats_limit_default", tl.JsonNumber(100))]))

    async def input(self, peer):
        if type(peer) is tl.PeerChat:
            return tl.InputPeerChat(peer.chat_id)
        if type(peer) is tl.PeerUser:
            return tl.InputPeerUser(peer.user_id, 321)
        if type(peer) is tl.PeerChannel:
            return tl.InputPeerChannel(peer.channel_id, 654)
        raise AssertionError(type(peer))

    async def __call__(self, request):
        request = codec(request)
        self.calls.append(request)
        if type(request) is functions.messages.GetDialogFiltersRequest:
            self.reads += 1
            value = codec(tl.messages.DialogFilters(copy.deepcopy(self.filters), tags_enabled=True))
            return await self.hook(value) if self.hook is not None else value
        if type(request) is functions.help.GetAppConfigRequest:
            assert request.hash == 0
            return copy.deepcopy(self.config)
        assert type(request) is functions.messages.UpdateDialogFilterRequest
        if self.write_hook is not None:
            await self.write_hook(request)
        if isinstance(self.reply, Exception):
            raise self.reply
        found = next((i for i, row in enumerate(self.filters) if getattr(row, "id", 0) == request.id), None)
        if request.filter is None:
            if found is not None:
                self.filters.pop(found)
        elif found is None:
            self.filters.append(request.filter)
        else:
            self.filters[found] = request.filter
        if self.after_write is not None:
            self.after_write(self)
        return self.reply


def fixture():
    native = MutableNative()
    client = AsyncMock(side_effect=native.__call__)
    client.get_me.side_effect = native.get_me
    client.get_input_entity.side_effect = native.input
    client.session = SimpleNamespace(close=lambda: None)
    account = SimpleNamespace(id="a", running=True, state="connected", data={"client": client})
    plugin = TelegramPlugin()
    plugin.core_api_version = (1, 3, 0)
    plugin.capabilities.update({"folders": True, "folders.matching": True, "folders.manage": True, "folders.edit": True})
    plugin.accounts[account.id] = account
    return plugin, account, client, native


async def read(plugin, account):
    return await plugin.folder_list(account, dto.AccountParams(account_id=account.id))


def writes(native):
    return [request for request in native.calls if type(request) is functions.messages.UpdateDialogFilterRequest]


def rename_params(name="Changed"):
    return dto.FoldersRenameParams(account_id="a", folder_id="7", title=name)


def test_rename_copies_full_raw_title_edit_only_and_consumes_view_without_cache_or_events():
    async def run():
        plugin, account, client, native = fixture()
        original = copy.deepcopy(native.filters)
        await read(plugin, account)
        assert to_wire(await plugin.folder_rename(account, rename_params())) == {}
        assert len(writes(native)) == 1 and native.reads == 3
        expected = copy.deepcopy(original[0])
        expected.title = tl.TextWithEntities("Changed", [])
        assert bytes(native.filters[0]) == bytes(expected)
        assert [bytes(row) for row in native.filters[1:]] == [bytes(row) for row in original[1:]]
        assert account.data["folder_read_work"]["view"] is None
        client.get_input_entity.assert_not_awaited()
        with pytest.raises(rpc.Unavailable): await plugin.folder_rename(account, rename_params("Again"))
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


def test_delta_preserves_unavailable_members_exclusion_and_pin_order_and_resolves_true_self():
    async def run():
        plugin, account, client, native = fixture()
        native.filters[0].pinned_peers = [tl.InputPeerUser(42, 87), tl.InputPeerChannel(8, 765)]
        native.filters[0].include_peers = [tl.InputPeerChat(7), tl.InputPeerUser(9007199254740993, -23)]
        original = copy.deepcopy(native.filters[0])
        await read(plugin, account)
        params = dto.FoldersSetChatsParams(account_id="a", folder_id="7", add=["100"], remove=["42", "-7"])
        assert to_wire(await plugin.folder_set_chats(account, params)) == {}
        expected = copy.deepcopy(original)
        expected.pinned_peers = [original.pinned_peers[1]]
        expected.include_peers = [original.include_peers[1], tl.InputPeerUser(100, 1)]
        assert bytes(native.filters[0]) == bytes(expected)
        assert len(writes(native)) == 1
        assert sum(type(call) is functions.help.GetAppConfigRequest for call in native.calls) == 1
        client.get_input_entity.assert_not_awaited()
    asyncio.run(asyncio.wait_for(run(), 5))


def test_create_first_unused_id_across_chatlist_and_default_and_returns_observed_position():
    async def run():
        plugin, account, client, native = fixture()
        native.filters.insert(0, tl.DialogFilterChatlist(2, tl.TextWithEntities("Shared", []), [], [tl.InputPeerChat(8)]))
        prior = [bytes(row) for row in native.filters]
        await read(plugin, account)
        result = await plugin.folder_create(account, dto.FoldersCreateParams(account_id="a", title="New", chat_ids=["-11"]))
        assert result.folder.id == "4" and result.folder.position == len(prior)
        assert result.folder.chat_ids == ["-11"] and result.folder.is_shared is False
        request, = writes(native)
        assert request.id == request.filter.id == 4
        assert request.filter.title.entities == [] and request.filter.exclude_peers == request.filter.pinned_peers == []
        assert [bytes(row) for row in native.filters[:-1]] == prior
        client.get_input_entity.assert_awaited_once()
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("method", ["rename", "delete", "remove"])
def test_missing_growth_config_does_not_block_nongrowth_operations(method):
    async def run():
        plugin, account, _, native = fixture()
        native.config = tl.help.AppConfigNotModified()
        prior = [bytes(row) for row in native.filters]
        await read(plugin, account)
        if method == "rename":
            await plugin.folder_rename(account, rename_params())
        elif method == "delete":
            await plugin.folder_delete(account, dto.FoldersDeleteParams(account_id="a", folder_id="7"))
            assert writes(native)[0].filter is None and [bytes(row) for row in native.filters] == prior[1:]
        else:
            await plugin.folder_set_chats(account, dto.FoldersSetChatsParams(account_id="a", folder_id="7", add=[], remove=["-7"]))
            assert native.filters[0].include_peers == [] and type(native.filters[0].pinned_peers[0]) is tl.InputPeerSelf
        assert not any(type(call) is functions.help.GetAppConfigRequest for call in native.calls)
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["missing", "not-modified", "duplicate", "fractional", "zero", "huge", "nan", "bound", "tier", "folder-limit", "member-limit"])
def test_create_growth_requires_actual_finite_current_limits_before_any_write(defect):
    async def run():
        plugin, account, _, native = fixture()
        if defect == "not-modified": native.config = tl.help.AppConfigNotModified()
        elif defect == "missing": native.config.config.value.pop()
        elif defect == "duplicate": native.config.config.value.append(copy.deepcopy(native.config.config.value[0]))
        elif defect == "bound": native.config.config.value.extend([tl.JsonObjectValue("ignored", tl.JsonNull())] * 4097)
        elif defect == "tier":
            async def premium(me): me.premium = True; return me
            native.self_hook = premium
        elif defect == "folder-limit": native.config.config.value[0].value.value = 2
        elif defect == "member-limit": native.config.config.value[1].value.value = 1
        else: native.config.config.value[1].value.value = {"fractional": 1.5, "zero": 0, "huge": 2**31, "nan": float("nan")}[defect]
        await read(plugin, account)
        with pytest.raises(rpc.PluginError) as caught:
            await plugin.folder_create(account, dto.FoldersCreateParams(account_id="a", title="New", chat_ids=["-11", "-12"]))
        assert not caught.value.data.get("outcome") and writes(native) == []
        assert account.data["folder_read_work"]["view"] is None
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("drift", ["target", "unrelated", "partition", "order", "tags", "title-entities"])
def test_original_whole_native_fingerprint_refuses_hidden_or_unrelated_drift_before_write(drift):
    async def run():
        plugin, account, _, native = fixture()
        await read(plugin, account)
        if drift == "target": native.filters[0].color = 4
        elif drift == "unrelated": native.filters[-1].title_noanimate = False
        elif drift == "partition":
            peer = native.filters[0].include_peers.pop()
            native.filters[0].pinned_peers.append(peer)
        elif drift == "order": native.filters.reverse()
        elif drift == "title-entities": native.filters[0].title.entities = []
        else:
            async def changed(value): value.tags_enabled = False; return value
            native.hook = changed
        with pytest.raises(rpc.Unavailable): await plugin.folder_rename(account, rename_params())
        assert not writes(native) and account.data["folder_read_work"]["view"] is None
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("defect", ["default", "reserved", "chatlist", "dynamic", "duplicate", "overlap", "excluded"])
def test_manual_target_protection_and_no_exclusion_or_implicit_membership_edits(defect):
    async def run():
        plugin, account, _, native = fixture()
        folder_id = "7"
        if defect == "default": folder_id = "0"
        elif defect == "reserved": native.filters[0].id = 1; folder_id = "1"
        elif defect == "chatlist": native.filters[0] = tl.DialogFilterChatlist(7, tl.TextWithEntities("Shared", []), [], [tl.InputPeerChat(7)])
        elif defect == "dynamic": native.filters[0].exclude_read = True
        elif defect == "duplicate": native.filters[0].include_peers *= 2
        elif defect == "overlap": native.filters[0].include_peers.append(tl.InputPeerSelf())
        if defect == "duplicate":
            with pytest.raises(rpc.PluginError): await read(plugin, account)
        else:
            await read(plugin, account)
            with pytest.raises(rpc.PluginError):
                if defect == "excluded":
                    await plugin.folder_set_chats(account, dto.FoldersSetChatsParams(account_id="a", folder_id="7", add=[], remove=["-9"]))
                else:
                    await plugin.folder_delete(account, dto.FoldersDeleteParams(account_id="a", folder_id=folder_id))
        assert not writes(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("point", ["false", "truthy", "malformed", "target", "unrelated", "order", "lost", "refused"])
def test_one_attempt_exact_ack_and_targeted_confirmation_unknown_are_never_replayed(point):
    async def run():
        plugin, account, _, native = fixture()
        if point in ("false", "truthy", "malformed"):
            native.reply = {"false": False, "truthy": 1, "malformed": {}}[point]
        elif point == "target": native.after_write = lambda server: setattr(server.filters[0], "color", 4)
        elif point == "unrelated": native.after_write = lambda server: setattr(server.filters[-1], "emoticon", "❌")
        elif point == "order": native.after_write = lambda server: server.filters.reverse()
        elif point == "lost":
            async def lost(value):
                if native.reads == 3: raise OSError("synthetic lost readback")
                return value
            native.hook = lost
        else: native.reply = rpc.Forbidden()
        await read(plugin, account)
        with pytest.raises(rpc.PluginError) as caught: await plugin.folder_rename(account, rename_params())
        assert len(writes(native)) == 1
        if point == "refused": assert not caught.value.data.get("outcome")
        else: assert caught.value.data["outcome"] == "unknown" and caught.value.data["retry_safe"] is False
        with pytest.raises(rpc.Unavailable): await plugin.folder_rename(account, rename_params("Again"))
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


def test_failed_replacement_read_and_local_view_mutation_cannot_reuse_old_raw_proof():
    async def run():
        plugin, account, _, native = fixture()
        page = await read(plugin, account)
        page.folders[0].title = "Forged cache"
        await plugin.folder_rename(account, rename_params())  # DTO mutation is not native authority.
        await read(plugin, account)
        async def fail(value): raise OSError("synthetic read loss")
        native.hook = fail
        with pytest.raises(rpc.PluginError): await read(plugin, account)
        native.hook = None
        with pytest.raises(rpc.Unavailable): await plugin.folder_delete(account, dto.FoldersDeleteParams(account_id="a", folder_id="7"))
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("change", ["owner", "caps", "cap-values", "client", "run", "self", "version"])
def test_original_control_loss_after_native_dispatch_is_unknown_and_one_attempt(change):
    async def run():
        plugin, account, _, native = fixture()
        def changed(server):
            if change == "owner": plugin.accounts["a"] = SimpleNamespace(id="a")
            elif change == "caps": plugin.capabilities = dict(plugin.capabilities)
            elif change == "cap-values": plugin.capabilities["folders.edit"] = False
            elif change == "client": account.data["client"] = AsyncMock()
            elif change == "run": folders.invalidate(account)
            elif change == "self": server.me = 101
            else: plugin.core_api_version = (1, 2, 0)
        native.after_write = changed
        await read(plugin, account)
        with pytest.raises(rpc.PluginError) as caught: await plugin.folder_rename(account, rename_params())
        assert caught.value.data["outcome"] == "unknown" and len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


def test_lost_caller_and_ignored_native_cancel_keep_account_lane_until_real_drain():
    async def run():
        plugin, account, _, native = fixture()
        entered, cancelled, release = asyncio.Event(), asyncio.Event(), asyncio.Event()
        async def held(request):
            entered.set()
            try: await release.wait()
            except asyncio.CancelledError:
                cancelled.set()
                await release.wait()
        native.write_hook = held
        await read(plugin, account)
        caller = asyncio.create_task(plugin.folder_rename(account, rename_params()))
        draining = None
        try:
            await entered.wait()
            caller.cancel()
            with pytest.raises(rpc.PluginError) as caught: await caller
            assert caught.value.data["outcome"] == "unknown"
            with pytest.raises(rpc.Unavailable): await read(plugin, account)
            actual, = tuple(account.data["folder_read_pool"]["tasks"])
            actual.cancel()
            await cancelled.wait()
            folders.invalidate(account)
            draining = asyncio.create_task(folders.drain(account))
            await asyncio.sleep(0)
            assert not draining.done() and account.data["folder_read_pool"]["active"] == 1
            release.set()
            await draining
            assert account.data["folder_read_pool"]["active"] == 0 and len(writes(native)) == 1
        finally:
            release.set()
            await asyncio.gather(caller, return_exceptions=True)
            if draining is not None: await draining
    asyncio.run(asyncio.wait_for(run(), 5))


def test_native_original_expiry_is_not_extended_by_write_or_fresh_dto_cache(monkeypatch):
    async def run():
        plugin, account, _, native = fixture()
        clock = [100.0]
        monkeypatch.setattr(folders, "monotonic", lambda: clock[0])
        from telegram_plugin import folder_writes
        monkeypatch.setattr(folder_writes, "monotonic", lambda: clock[0])
        await read(plugin, account)
        clock[0] += 61
        with pytest.raises(rpc.PluginError): await plugin.folder_rename(account, rename_params())
        assert not writes(native)
        # A fresh complete read creates a new original; no implicit read in write.
        await read(plugin, account)
        await plugin.folder_rename(account, rename_params())
        assert len(writes(native)) == 1
    asyncio.run(asyncio.wait_for(run(), 5))
