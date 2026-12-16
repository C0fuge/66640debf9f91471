"""One original grouped queue member, exercised through the pinned TL writer."""
import asyncio
import copy
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.wire import to_wire
from telethon import functions as fn, types as tl

from scheduled_native import NOW, PLANNED, photo, row
from stub import document
from telegram_plugin import scheduled
from telegram_plugin.scheduled_create import ALBUM_CAPABILITY, ATTACHMENT_APIS, observe_native_api
from test_scheduled import CHAT
from test_scheduled_create import harness
from test_scheduled_file import NativeClient, respond
from test_wire import ROOT


CAP = "scheduled"
PEER = tl.PeerChannel(8)
GROUP = -901


def fixture(tmp_path, *, negotiated=True):
    value = harness(tmp_path)
    value.client = NativeClient(**vars(value.client),
                                get_me=AsyncMock(return_value=tl.User(100, is_self=True, access_hash=1000)))
    value.account.data["client"] = value.client
    value.plugin._load_manifest(ROOT)
    value.plugin.init_params = dto.InitializeParams(
        api_version="1.20.0" if negotiated else "1.19.0", core_version="fixture",
        plugin_dir=str(ROOT), locale="en-US", log_level="debug")
    value.plugin.core_api_version = (1, 20 if negotiated else 19, 0)
    api = observe_native_api(value.plugin, ATTACHMENT_APIS[ALBUM_CAPABILITY])
    if api is not None:
        value.plugin._scheduled_attachment_apis[ALBUM_CAPABILITY] = api
    return value


def members():
    return [row(30, grouped_id=GROUP, media=photo()),
            row(31, grouped_id=GROUP, message="", media=tl.MessageMediaDocument(document=document()))]


async def read_wire(current, wire, index, request_type):
    mid, request = current.read_packet(await wire.packet(index))
    assert type(request) is request_type and request.peer == tl.InputPeerChannel(8, 765)
    return mid, request


async def list_at(current, wire, raws, index=0):
    params = dto.ChatParams(account_id=current.account.id, chat_id=CHAT)
    task = asyncio.create_task(current.plugin.scheduled_list(current.account, params))
    try:
        mid, request = await read_wire(current, wire, index, fn.messages.GetScheduledHistoryRequest)
        assert request.hash == 0
        await respond(current, mid, tl.messages.Messages(raws, [], [], []))
        return to_wire(await asyncio.wait_for(task, 1))["messages"]
    finally:
        if not task.done():
            task.cancel()
            await asyncio.gather(task, return_exceptions=True)


def mutate(current, kind, message_id="30"):
    params = dto.ChatMessagesParams(account_id=current.account.id, chat_id=CHAT, message_ids=[message_id])
    method = current.plugin.scheduled_send_now if kind == "send_now" else current.plugin.scheduled_delete
    return method(current.account, params)


async def selected_read(current, wire):
    mid, request = await read_wire(current, wire, 1, fn.messages.GetScheduledMessagesRequest)
    assert request.id == [30]
    return mid


async def unknown(task):
    with pytest.raises(rpc.NetworkError) as error:
        await asyncio.wait_for(task, 1)
    assert error.value.data["outcome"] == "unknown" and error.value.data["retry_safe"] is False


@pytest.mark.parametrize("kind", ["delete", "send_now"])
@pytest.mark.parametrize("damage", ["matched", "short-receipt", "absent", "sibling", "other-removal", "foreign", "restored",
                                    "wrong-delivery", "trailing", "lost"])
def test_one_exact_grouped_member_uses_original_physical_write(tmp_path, kind, damage):
    async def scenario():
        current = fixture(tmp_path)
        sender = current.sender
        wire = current.connect()
        wire.flush.set()
        original, sibling = members()
        task = None
        try:
            listed = await list_at(current, wire, [original, sibling])
            assert [item["grouped_id"] for item in listed] == [str(GROUP)] * 2
            assert [item["media"]["kind"] for item in listed] == ["photo", "document"]
            assert all(item["ext"]["telegram"] == {"scheduled_manageable": True, "scheduled_editable": False}
                       for item in listed)
            task = asyncio.create_task(mutate(current, kind))
            query_id = await selected_read(current, wire)
            await respond(current, query_id, tl.messages.Messages([original], [], [], []))
            request_type = (fn.messages.SendScheduledMessagesRequest if kind == "send_now"
                            else fn.messages.DeleteScheduledMessagesRequest)
            mid, sent = await read_wire(current, wire, 2, request_type)
            assert sent.id == [30]
            state = sender._pending_state[mid]
            assert state.request.id == [30]

            now_id = [930] if kind == "send_now" else None
            removal = tl.UpdateDeleteScheduledMessages(PEER, [30], sent_messages=now_id)
            values = [removal]
            if damage == "absent":
                values = []
            if damage == "sibling":
                removal.messages = [30, 31]
                if now_id:
                    removal.sent_messages = [930, 931]
            elif damage == "other-removal":
                values.append(tl.UpdateDeleteScheduledMessages(PEER, [31]))
            elif damage == "foreign":
                removal.peer = tl.PeerChannel(9)
            elif damage == "restored":
                values.append(tl.UpdateNewScheduledMessage(original))
            elif damage == "wrong-delivery":
                if now_id:
                    values.append(tl.UpdateNewChannelMessage(row(931, date=NOW, from_scheduled=True), 1, 1))
                else:
                    removal.sent_messages = [930]
            elif damage == "matched" and now_id:
                delivered = copy.copy(original)
                delivered.id, delivered.date, delivered.from_scheduled = 930, NOW, True
                delivered.grouped_id = None
                values.append(tl.UpdateNewChannelMessage(delivered, 1, 1))
            if damage == "lost":
                await sender._handle_bad_server_salt(SimpleNamespace(obj=tl.BadServerSalt(mid, 1, 48, 123)))
                assert state in sender._send_queue._deque
                await sender._disconnect()
            else:
                response = tl.UpdateShort(removal, NOW) if damage == "short-receipt" else tl.Updates(values, [], [], NOW, 1)
                await respond(current, mid, response, trailing=damage == "trailing")
                if damage != "trailing":
                    assert sender._updates_queue.get_nowait()._self_outgoing is True
            if damage in ("matched", "short-receipt"):
                assert to_wire(await asyncio.wait_for(task, 1)) == {}
            else:
                await unknown(task)
            assert len(wire.packets) == 3
            if damage == "lost":
                replacement = current.connect()
                sender.send(fn.help.GetConfigRequest())
                _, following = current.read_packet(await replacement.packet(0))
                assert type(following) is fn.help.GetConfigRequest and len(replacement.packets) == 1
                assert state not in sender._pending_state.values()
            with pytest.raises(rpc.Unavailable):
                await mutate(current, kind)
            assert len(wire.packets) == 3
            current.client.get_messages.assert_not_awaited()
            current.account.messages_upsert.assert_not_awaited()
        finally:
            await sender._disconnect()
            if task is not None:
                await asyncio.gather(task, return_exceptions=True)

    asyncio.run(scenario())


@pytest.mark.parametrize("change", ["peer", "authorship", "group", "caption", "media", "missing"])
def test_grouped_row_must_equal_the_entire_original_scheduled_snapshot(tmp_path, change):
    async def scenario():
        current = fixture(tmp_path)
        wire = current.connect()
        wire.flush.set()
        original, sibling = members()
        task = None
        try:
            await list_at(current, wire, [original, sibling])
            task = asyncio.create_task(mutate(current, "delete"))
            mid = await selected_read(current, wire)
            replacement = copy.deepcopy(original)
            if change == "peer":
                replacement.peer_id = tl.PeerChannel(9)
            elif change == "authorship":
                replacement.from_id = tl.PeerUser(101)
            elif change == "group":
                replacement.grouped_id += 1
            elif change == "caption":
                replacement.message += " edited"
            elif change == "media":
                replacement.media.photo.file_reference = b"changed"
            await respond(current, mid, tl.messages.Messages([] if change == "missing" else [replacement], [], [], []))
            with pytest.raises(rpc.PluginError) as error:
                await asyncio.wait_for(task, 1)
            assert "outcome" not in error.value.data
            assert len(wire.packets) == 2 and current.account.data["scheduled_work"]["view"] is None
        finally:
            await current.sender._disconnect()
            if task is not None:
                await asyncio.gather(task, return_exceptions=True)
    asyncio.run(scenario())


def test_grouped_view_invalidation_at_wire_handoff_blocks_the_one_selected_write(tmp_path):
    async def scenario():
        current = fixture(tmp_path)
        sender = current.sender
        wire = current.connect()
        wire.flush.set()
        original, sibling = members()
        task = None
        try:
            await list_at(current, wire, [original, sibling])
            wire.flush.clear()
            task = asyncio.create_task(mutate(current, "send_now"))
            mid = await selected_read(current, wire)
            sender.send(fn.help.GetConfigRequest())
            await current.until(lambda: sender._connection._send_queue.full())
            await respond(current, mid, tl.messages.Messages([original], [], [], []))
            state = await current.until(lambda: next((state for state in sender._send_queue._deque
                                      if type(state.request) is fn.messages.SendScheduledMessagesRequest), None))
            scheduled.changed(current.account)
            wire.flush.set()
            await unknown(task)
            _, request = current.read_packet(await wire.packet(2))
            assert type(request) is fn.help.GetConfigRequest and len(wire.packets) == 3
            assert state.msg_id is None and state not in sender._pending_state.values()
        finally:
            await sender._disconnect()
            if task is not None:
                await asyncio.gather(task, return_exceptions=True)
    asyncio.run(scenario())


@pytest.mark.parametrize("change", ["connection", "session-id"])
def test_grouped_view_cannot_move_to_replacement_native_transport(tmp_path, change):
    async def scenario():
        current = fixture(tmp_path)
        sender = current.sender
        original_wire = current.connect()
        original_wire.flush.set()
        try:
            await list_at(current, original_wire, members())
            if change == "connection":
                await sender._disconnect()
                replacement = current.connect()
            else:
                sender._state.id += 1
                replacement = None
            with pytest.raises(rpc.Unavailable, match="sender changed"):
                await mutate(current, "delete")
            assert len(original_wire.packets) == 1 and (replacement is None or not replacement.packets)
        finally:
            await sender._disconnect()
    asyncio.run(scenario())


@pytest.mark.parametrize("variant", ["old-core", "edit", "author", "incoming", "ttl", "paid", "business",
                                    "repeat", "recording", "rich"])
def test_grouped_album_flags_grant_only_selected_ordinary_outgoing_member_actions(tmp_path, variant):
    async def scenario():
        current = fixture(tmp_path, negotiated=variant != "old-core")
        wire = current.connect()
        wire.flush.set()
        original, sibling = members()
        if variant == "author":
            original.from_id = tl.PeerUser(101)
        elif variant == "incoming":
            original.out = False
        elif variant == "ttl":
            original.media.ttl_seconds = 9
        elif variant == "paid":
            original.paid_message_stars = 4
        elif variant == "business":
            original.via_business_bot_id = 20
        elif variant == "repeat":
            original.schedule_repeat_period = 86400
        elif variant == "recording":
            original.media = tl.MessageMediaDocument(document=document(tl.DocumentAttributeAudio(5, voice=True)))
        elif variant == "rich":
            original.rich_message = tl.RichMessage([tl.PageBlockParagraph(tl.TextPlain("Extra"))], [], [])
        try:
            item, _ = await list_at(current, wire, [original, sibling])
            assert item["grouped_id"] == str(GROUP)
            assert item["ext"]["telegram"] == {
                "scheduled_manageable": variant == "edit", "scheduled_editable": False,
            }
            with pytest.raises(rpc.NotSupported) as error:
                if variant == "edit":
                    await current.plugin.scheduled_edit(current.account, dto.ScheduledEditParams(
                        account_id=current.account.id, chat_id=CHAT, message_id="30", schedule_at=PLANNED))
                else:
                    await mutate(current, "delete")
            assert error.value.data["capability"] == ("scheduled.edit" if variant == "edit" else CAP)
            assert len(wire.packets) == 1
        finally:
            await current.sender._disconnect()
    asyncio.run(scenario())
