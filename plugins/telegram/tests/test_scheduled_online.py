"""An observed when-online queue member uses one original, exact native write."""
import asyncio
import copy
from datetime import UTC, datetime

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.wire import to_wire
from telethon import functions as fn, types as tl, utils

from scheduled_native import NOW, PLANNED, photo, row
from telegram_plugin import scheduled
from test_scheduled_file import respond
from test_scheduled_group_member import fixture, unknown

ONLINE = datetime.fromtimestamp(scheduled.ONLINE, UTC)
PEER = tl.PeerUser(120)


async def packet(current, wire, index, request_type):
    mid, request = current.read_packet(await wire.packet(index))
    assert type(request) is request_type
    assert request.peer == current.client.get_input_entity.return_value
    return mid, request


def params(current, peer):
    if isinstance(peer, tl.PeerChat):
        target = tl.InputPeerChat(peer.chat_id)
    elif isinstance(peer, tl.PeerUser):
        target = tl.InputPeerUser(peer.user_id, 765)
    else:
        target = tl.InputPeerChannel(peer.channel_id, 765)
    current.client.get_input_entity.return_value = target
    return {"account_id": current.account.id, "chat_id": str(utils.get_peer_id(peer))}


async def list_at(current, wire, scope, raws):
    task = asyncio.create_task(current.plugin.scheduled_list(current.account, dto.ChatParams(**scope)))
    try:
        mid, query = await packet(current, wire, 0, fn.messages.GetScheduledHistoryRequest)
        assert query.hash == 0
        await respond(current, mid, tl.messages.Messages(raws, [], [], []))
        return to_wire(await asyncio.wait_for(task, 1))["messages"]
    finally:
        if not task.done():
            task.cancel()
            await asyncio.gather(task, return_exceptions=True)


@pytest.mark.parametrize(("kind", "damage"), [("delete", None), ("send_now", None), ("delete", "absent"),
                                                  ("send_now", "other-id"), ("send_now", "changed")])
def test_original_online_selection_requires_exact_physical_write_and_ack(tmp_path, kind, damage):
    async def scenario():
        current = fixture(tmp_path)
        wire = current.connect()
        wire.flush.set()
        scope = params(current, PEER)
        original = row(peer=PEER, date=ONLINE, media=photo() if kind == "send_now" else None)
        sibling = row(31, peer=PEER, date=ONLINE)
        task = None
        try:
            items = await list_at(current, wire, scope, [original, sibling])
            assert all(item["ext"]["telegram"] == {"scheduled_manageable": True, "scheduled_editable": False}
                       for item in items)
            method = current.plugin.scheduled_delete if kind == "delete" else current.plugin.scheduled_send_now
            selection = dto.ChatMessagesParams(**scope, message_ids=["30"])
            task = asyncio.create_task(method(current.account, selection))
            mid, query = await packet(current, wire, 1, fn.messages.GetScheduledMessagesRequest)
            assert query.id == [30]
            checked = copy.copy(original)
            if damage == "changed":
                checked.date = PLANNED
            await respond(current, mid, tl.messages.Messages([checked], [], [], []))
            if damage == "changed":
                with pytest.raises(rpc.Unavailable):
                    await asyncio.wait_for(task, 1)
                assert len(wire.packets) == 2
                return
            request_type = fn.messages.DeleteScheduledMessagesRequest if kind == "delete" else fn.messages.SendScheduledMessagesRequest
            mid, request = await packet(current, wire, 2, request_type)
            assert request.id == [30]
            values = [tl.UpdateDeleteScheduledMessages(PEER, [31 if damage == "other-id" else 30],
                                                       sent_messages=[930] if kind == "send_now" else None)]
            if damage is None and kind == "send_now":
                delivered = copy.copy(original)
                delivered.id, delivered.date, delivered.from_scheduled = 930, NOW, True
                values.append(tl.UpdateNewMessage(delivered, 1, 1))
            await respond(current, mid, tl.Updates([] if damage == "absent" else values, [], [], NOW, 1))
            if damage is None:
                assert to_wire(await asyncio.wait_for(task, 1)) == {}
            else:
                await unknown(task)
            with pytest.raises(rpc.Unavailable):
                await method(current.account, selection)
            assert len(wire.packets) == 3
            current.client.get_messages.assert_not_awaited()
            current.account.messages_upsert.assert_not_awaited()
        finally:
            await current.sender._disconnect()
            if task is not None:
                await asyncio.gather(task, return_exceptions=True)

    asyncio.run(scenario())


@pytest.mark.parametrize("peer,negotiated", [(PEER, True), (PEER, False), (tl.PeerUser(100), True),
                                             (tl.PeerChannel(8), True), (tl.PeerChat(8), True)])
def test_online_read_only_for_other_scopes_or_special_shapes(tmp_path, peer, negotiated):
    async def scenario():
        current = fixture(tmp_path, negotiated=negotiated)
        wire = current.connect()
        wire.flush.set()
        scope = params(current, peer)
        raws = [row(peer=peer, date=ONLINE), row(31, peer=peer, date=ONLINE, out=False),
                row(32, peer=peer, date=ONLINE, grouped_id=9, media=photo()),
                row(33, peer=peer, date=ONLINE, from_id=tl.PeerUser(101)),
                row(34, peer=peer, date=ONLINE, schedule_repeat_period=86400),
                row(35, peer=peer, date=ONLINE, paid_message_stars=10),
                row(36, peer=peer, date=ONLINE, via_business_bot_id=105),
                row(37, peer=peer, date=ONLINE, media=tl.MessageMediaUnsupported()),
                row(38, peer=peer, date=PLANNED)]
        try:
            items = await list_at(current, wire, scope, raws)
            permissions = [item["ext"]["telegram"] for item in items]
            assert permissions[0] == {"scheduled_manageable": peer == PEER and negotiated, "scheduled_editable": False}
            assert permissions[1:-1] == [{"scheduled_manageable": False, "scheduled_editable": False}] * 7
            assert permissions[-1] == {"scheduled_manageable": True, "scheduled_editable": True}
            with pytest.raises(rpc.InvalidParams):
                await current.plugin.scheduled_edit(current.account,
                    dto.ScheduledEditParams(**scope, message_id="30", text="replacement", schedule_at=ONLINE))
            if permissions[0]["scheduled_manageable"]:
                with pytest.raises(rpc.NotSupported):
                    await current.plugin.scheduled_edit(current.account,
                        dto.ScheduledEditParams(**scope, message_id="30", text="replacement"))
            assert len(wire.packets) == 1
        finally:
            await current.sender._disconnect()

    asyncio.run(scenario())
