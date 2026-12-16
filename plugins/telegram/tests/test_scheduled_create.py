"""One real pinned Telegram scheduled text send and its original TL receipt."""
import asyncio
from dataclasses import replace
from datetime import UTC, datetime, timedelta, timezone
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.wire import to_wire
from telethon import functions as fn, types as tl
from telethon._updates.session import Entity, EntityType
from telethon.tl.core.rpcresult import RpcResult

from telegram_plugin import scheduled
from test_round_video_transport import Harness

CHAT = "-1000000000008"
WHEN = datetime.now(UTC).replace(microsecond=0) + timedelta(days=1)


def harness(tmp_path):
    value = Harness(tmp_path / "unused.mp4")
    value.account.messages_upsert = AsyncMock()
    value.client.get_input_entity.return_value = tl.InputPeerChannel(8, 765)
    return value


def intent(**changes):
    original = dto.MessagesSendParams(account_id="owner", chat_id=CHAT, topic_id="42",
        reply_to=dto.ReplyTarget(message_id="7"), text="😀literal",
        entities=[dto.Entity(type="bold", offset=2, length=7)], silent=True, no_webpage=True,
        schedule_at=WHEN.astimezone(timezone(timedelta(hours=3))), client_id="synthetic-schedule")
    return replace(original, **changes)


def acknowledge(request, damage=None):
    raw = tl.Message(id=71, peer_id=tl.PeerChannel(8), out=True, message=request.message,
        date=WHEN, silent=request.silent, entities=request.entities,
        reply_to=tl.MessageReplyHeader(reply_to_msg_id=request.reply_to.reply_to_msg_id,
                                       forum_topic=True, reply_to_top_id=request.reply_to.top_msg_id))
    scheduled_row = tl.UpdateNewScheduledMessage(raw)
    mapping = tl.UpdateMessageID(71, request.random_id)
    values = [mapping, scheduled_row]
    if damage == "short":
        return tl.UpdateShort(scheduled_row, WHEN)
    if damage == "ordinary":
        values = [mapping, tl.UpdateNewChannelMessage(raw, 1, 1)]
    if damage == "short-immediate":
        return tl.UpdateShortSentMessage(71, 1, 1, WHEN, out=True)
    if damage == "mixed":
        values.append(tl.UpdateNewChannelMessage(raw, 1, 1))
    if damage == "duplicate":
        values.append(scheduled_row)
    if damage in ("full-no-map", "combined-no-map"):
        values.pop(0)
    if damage == "duplicate-map":
        values.append(tl.UpdateMessageID(71, request.random_id))
    if damage == "wrong-random":
        mapping.random_id += 1
    if damage == "wrong-map-id":
        mapping.id += 1
    if damage == "wrong-date":
        raw.date += timedelta(seconds=1)
    if damage == "foreign":
        raw.peer_id = tl.PeerChannel(9)
    if damage == "wrong-topic":
        raw.reply_to.reply_to_top_id = 43
    if damage == "wrong-reply":
        raw.reply_to.reply_to_msg_id = 8
    if damage == "wrong-entity":
        raw.entities = [tl.MessageEntityItalic(2, 7)]
    if damage in ("linked-mention", "wrong-mention-user"):
        raw.entities = [tl.MessageEntityMentionName(2, 7, 18 if damage == "linked-mention" else 19)]
    if damage == "wrong-silent":
        raw.silent = False
    if damage == "already-sent":
        raw.from_scheduled = True
    if damage == "combined-no-map":
        return tl.UpdatesCombined(values, [], [], WHEN, 0, 0)
    return tl.Updates(values, [], [], WHEN, 0)


@pytest.mark.parametrize("damage", [None, "short", "no-reply", "ordinary", "short-immediate",
    "mixed", "duplicate", "full-no-map", "combined-no-map", "duplicate-map", "wrong-random", "wrong-map-id",
    "wrong-date", "foreign", "wrong-topic", "wrong-reply", "wrong-entity", "wrong-silent", "already-sent",
    "trailing", "lost", "linked-mention", "wrong-mention-user"])
def test_one_exact_scheduled_text_frame_and_only_scheduled_confirmation(tmp_path, damage):
    async def scenario():
        current = harness(tmp_path)
        sender = current.sender
        wire = current.connect()
        p = intent(reply_to=None) if damage == "no-reply" else intent()
        has_mention = damage in ("linked-mention", "wrong-mention-user")
        if has_mention:
            p = replace(p, entities=[dto.Entity(type="mention_name", offset=2, length=7, user_id="18")])
            current.client._mb_entity_cache = {18: Entity(EntityType.USER, 18, 77)}
        task = asyncio.create_task(current.plugin.send(current.account, p))
        try:
            mid, original = current.read_packet(await wire.packet(0))
            assert type(original) is fn.messages.SendMessageRequest
            assert original.peer == tl.InputPeerChannel(8, 765)
            assert original.schedule_date == WHEN and original.message == p.text
            expected = tl.InputMessageEntityMentionName(2, 7, tl.InputUser(18, 77)) if has_mention else tl.MessageEntityBold(2, 7)
            assert original.entities == [expected]
            assert original.silent and original.no_webpage
            assert original.reply_to.top_msg_id == 42
            assert original.reply_to.reply_to_msg_id == (42 if damage == "no-reply" else 7)
            assert sender._pending_state[mid].request.random_id == original.random_id
            if damage == "lost":
                await sender._disconnect()
            else:
                result = bytes(acknowledge(original, damage))
                if damage == "trailing":
                    result += b"x"
                await sender._handle_rpc_result(SimpleNamespace(obj=RpcResult(mid, result, None)))
                if damage != "trailing":
                    # Original sender processes these Updates for state only.
                    # Ordinary-looking replies are never emitted as live echo.
                    assert sender._updates_queue.get_nowait()._self_outgoing is True
            if damage in (None, "short", "no-reply", "full-no-map", "combined-no-map", "linked-mention"):
                item = to_wire(await asyncio.wait_for(task, 1))["message"]
                assert item["id"] == "71" and item["chat_id"] == CHAT and item["topic_id"] == "42"
                assert item["is_scheduled"] is True and item["sent_at"] == WHEN.strftime("%Y-%m-%dT%H:%M:%S.000Z")
                assert item["direction"] == "out" and item["text"] == p.text
                assert item["entities"] == to_wire(p.entities)
                if damage == "no-reply":
                    assert "reply_to" not in item
                else:
                    assert item["reply_to"] == {"message_id": "7"}
            else:
                with pytest.raises(rpc.NetworkError) as error:
                    await asyncio.wait_for(task, 1)
                assert error.value.data["outcome"] == "unknown" and error.value.data["retry_safe"] is False
            assert len(wire.packets) == 1
            current.account.messages_upsert.assert_not_awaited()
            current.client.get_messages.assert_not_awaited()
            if damage == "lost":
                after = current.connect()
                sender.send(fn.help.GetConfigRequest())
                _, next_request = current.read_packet(await after.packet(0))
                assert type(next_request) is fn.help.GetConfigRequest and len(after.packets) == 1
        finally:
            await sender._disconnect()
            await asyncio.gather(task, return_exceptions=True)

    asyncio.run(scenario())


@pytest.mark.parametrize("when", [WHEN.replace(microsecond=1), datetime(2020, 1, 1, tzinfo=UTC),
                                  datetime.fromtimestamp(scheduled.ONLINE, UTC)])
def test_bad_schedule_never_resolves_or_writes(tmp_path, when):
    async def scenario():
        current = harness(tmp_path)
        with pytest.raises(rpc.InvalidParams) as error:
            await current.plugin.send(current.account, intent(schedule_at=when))
        assert error.value.data["field"] == "schedule_at"
        current.client.get_input_entity.assert_not_awaited()
        current.account.messages_upsert.assert_not_awaited()

    asyncio.run(scenario())


def test_schedule_expiring_in_real_native_queue_never_reaches_physical_writer(tmp_path, monkeypatch):
    async def scenario():
        current = harness(tmp_path)
        sender = current.sender
        wire = current.connect()
        valid_date = scheduled.date_for_write
        expired = False

        def check_date(value):
            if expired:
                raise rpc.InvalidParams(field="schedule_at")
            return valid_date(value)

        monkeypatch.setattr(scheduled, "date_for_write", check_date)
        task = None
        try:
            sender.send(fn.help.GetConfigRequest())
            assert type(current.read_packet(await wire.packet(0))[1]) is fn.help.GetConfigRequest
            sender.send(fn.help.GetNearestDcRequest())
            await current.until(lambda: sender._connection._send_queue.full())
            task = asyncio.create_task(current.plugin.send(current.account, intent()))
            state = await current.until(lambda: next((state for state in sender._send_queue._deque
                                      if type(state.request) is fn.messages.SendMessageRequest), None))
            expired = True
            wire.flush.set()
            with pytest.raises(rpc.NetworkError) as error:
                await asyncio.wait_for(task, 1)
            assert error.value.data["outcome"] == "unknown" and error.value.data["retry_safe"] is False
            assert type(current.read_packet(await wire.packet(1))[1]) is fn.help.GetNearestDcRequest
            assert state.msg_id is None and state not in sender._pending_state.values()
            assert state not in sender._send_queue._deque and len(wire.packets) == 2
            current.account.messages_upsert.assert_not_awaited()
        finally:
            await sender._disconnect()
            if task is not None:
                await asyncio.gather(task, return_exceptions=True)

    asyncio.run(scenario())


def test_schedule_expiring_after_real_packing_retires_original_sequence(tmp_path, monkeypatch):
    async def scenario():
        current = harness(tmp_path)
        sender = current.sender
        original = current.connect()
        connection = sender._connection
        valid_date = scheduled.date_for_write
        ordinary = None

        def check_date(value):
            nonlocal ordinary
            if sender._state._sequence:
                # The real packer has consumed content sequence 1, but the
                # deadline has now expired before any original socket write.
                assert sender._state._sequence == 1 and not original.packets
                ordinary = sender.send(fn.help.GetConfigRequest())
                raise rpc.InvalidParams(field="schedule_at")
            return valid_date(value)

        monkeypatch.setattr(scheduled, "date_for_write", check_date)
        task = asyncio.create_task(current.plugin.send(current.account, intent()))
        try:
            with pytest.raises(rpc.NetworkError) as error:
                await asyncio.wait_for(task, 1)
            assert error.value.data["outcome"] == "unknown" and error.value.data["retry_safe"] is False
            assert sender._reconnect_task is not None
            await asyncio.wait_for(sender._reconnect_task, 1)
            assert sender._connection is None and original.closed
            assert connection._codec._send_counter == 0 and not original.packets
            assert ordinary is not None and not ordinary.done()
            assert len(sender._send_queue._deque) == 1
            assert sender._send_queue._deque[0].future is ordinary

            replacement = current.connect()
            _, request = current.read_packet(await replacement.packet(0), expected_sequence=1)
            assert type(request) is fn.help.GetConfigRequest
            assert len(replacement.packets) == 1 and not sender._send_queue._deque
            current.account.messages_upsert.assert_not_awaited()
        finally:
            await sender._disconnect()
            await asyncio.gather(task, return_exceptions=True)

    asyncio.run(scenario())
