"""Original pinned discussion lookups and one physical comment send."""
import asyncio
from dataclasses import replace
from datetime import timedelta
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.wire import to_wire
from telethon import functions as fn, types as tl
from telethon.tl.core.rpcresult import RpcResult

from bot_reply_native import NOW, Native
from test_round_video_transport import Harness

POST = "-1000000000009"
DISCUSSION = "-1000000000008"


def intent(**changes):
    p = dto.MessagesSendParams(account_id="owner", chat_id=POST, text="😀literal", comment_to="30",
        comment_review=dto.CommentReview(thread_chat_id=DISCUSSION, root_message_id="50"),
        entities=[dto.Entity(type="bold", offset=2, length=7)])
    return replace(p, **changes)


def harness(tmp_path, *, forum=False):
    value = Harness(tmp_path / "unused.mp4")
    value.account.messages_upsert = AsyncMock()
    native = Native(forum=forum)
    client = AsyncMock(side_effect=native.__call__)
    client._sender = value.sender
    client.get_input_entity.side_effect = native.entity
    client.get_me.side_effect = native.get_me
    value.client = value.account.data["client"] = client
    return value, native


def acknowledged(request, damage=None):
    raw = tl.Message(71, tl.PeerChannel(8), NOW, request.message, out=True,
        entities=request.entities, from_id=tl.PeerUser(100),
        reply_to=tl.MessageReplyHeader(reply_to_msg_id=request.reply_to.reply_to_msg_id))
    mapping = tl.UpdateMessageID(raw.id, request.random_id)
    addition = tl.UpdateNewChannelMessage(raw, 1, 1)
    updates = [mapping, addition]
    if damage in {"short", "short-no-readback", "short-wrong-date", "short-incoming"}:
        return tl.UpdateShortSentMessage(raw.id, 1, 1, NOW, out=damage != "short-incoming")
    if damage in {"short-update", "short-update-wrong-date"}:
        return tl.UpdateShort(addition, NOW)
    if damage == "mapping-only":
        return tl.Updates([mapping], [], [], NOW, 1)
    if damage == "duplicate":
        updates.append(addition)
    elif damage == "scheduled":
        updates[1] = tl.UpdateNewScheduledMessage(raw)
    elif damage == "wrong-link-chat":
        raw.reply_to.reply_to_peer_id = tl.PeerChannel(9)
    elif damage == "wrong-discussion":
        raw.peer_id = tl.PeerChannel(10)
    elif damage == "wrong-root":
        raw.reply_to.reply_to_msg_id = 30
    elif damage == "wrong-header":
        raw.reply_to.reply_to_scheduled = True
    elif damage == "wrong-random":
        mapping.random_id += 1
    elif damage == "wrong-map-id":
        mapping.id += 1
    elif damage == "wrong-text":
        raw.message = "other"
    elif damage == "wrong-entities":
        raw.entities = [tl.MessageEntityItalic(2, 7)]
    elif damage == "wrong-top":
        raw.reply_to.reply_to_top_id = 49
    elif damage == "incoming":
        raw.out = False
    elif damage == "same-root-id":
        raw.id = mapping.id = 50
    if damage == "combined":
        return tl.UpdatesCombined(updates, [], [], NOW, 0, 0)
    return tl.Updates(updates, [], [], NOW, 1)


@pytest.mark.parametrize("damage", [None, "combined", "short", "mapping-only", "short-no-readback", "short-wrong-date",
    "short-incoming", "short-update", "short-update-wrong-date", "duplicate", "scheduled", "wrong-link-chat", "wrong-discussion", "wrong-root", "wrong-header",
    "wrong-random", "wrong-map-id", "wrong-text", "wrong-entities", "wrong-top", "incoming", "same-root-id", "trailing",
    "connection-lost", "cancelled-after-write", "owner-replaced"])
def test_only_an_original_outgoing_direct_root_ack_completes_comment(tmp_path, damage):
    async def scenario():
        current, native = harness(tmp_path)
        wire = current.connect()
        p = intent()
        original = None

        async def hook(request, result):
            if isinstance(request, fn.channels.GetMessagesRequest) and request.id[0].id == 71:
                assert request.channel.channel_id == 8
                if damage == "short-no-readback":
                    result.messages = [tl.MessageEmpty(71)]
                else:
                    date = NOW + timedelta(seconds=1) if damage in {"short-wrong-date", "short-update-wrong-date"} else NOW
                    result.messages = [tl.Message(71, tl.PeerChannel(8), date, p.text, out=True,
                        entities=original.entities, reply_to=tl.MessageReplyHeader(reply_to_msg_id=50))]
            return result

        native.hook = hook
        task = asyncio.create_task(current.plugin.send(current.account, p))
        try:
            mid, original = current.read_packet(await wire.packet(0))
            assert type(original) is fn.messages.SendMessageRequest
            assert original.peer == tl.InputPeerChannel(8, 800)
            assert original.reply_to == tl.InputReplyToMessage(reply_to_msg_id=50)
            assert original.entities == [tl.MessageEntityBold(2, 7)] and original.message == p.text
            assert original.schedule_date is None and not original.silent and original.send_as is None
            assert not original.clear_draft and original.effect is None
            assert [type(row) for row in native.calls] == [fn.channels.GetFullChannelRequest, fn.channels.GetMessagesRequest,
                fn.messages.GetDiscussionMessageRequest, fn.channels.GetFullChannelRequest, fn.channels.GetMessagesRequest]
            assert native.calls[2].peer.channel_id == 9 and native.calls[2].msg_id == 30
            assert current.sender._pending_state[mid].request.random_id == original.random_id
            if damage == "connection-lost":
                await current.sender._disconnect()
            else:
                if damage == "cancelled-after-write":
                    task.cancel()
                    await asyncio.wait([task])
                if damage == "owner-replaced":
                    current.plugin.accounts["owner"] = SimpleNamespace(id="owner")
                payload = bytes(acknowledged(original, damage))
                if damage == "trailing":
                    payload += b"x"
                await current.sender._handle_rpc_result(SimpleNamespace(obj=RpcResult(mid, payload, None)))
                if damage not in {"trailing", "short", "short-no-readback", "short-wrong-date", "short-incoming"}:
                    assert current.sender._updates_queue.get_nowait()._self_outgoing is True
            if damage in {None, "combined", "short", "short-update", "mapping-only"}:
                result = to_wire(await asyncio.wait_for(task, 1))["message"]
                assert result["id"] == "71" and result["text"] == p.text and result["direction"] == "out"
                assert result["chat_id"] == DISCUSSION and "topic_id" not in result and "ext" not in result
                assert result["reply_to"] == {"chat_id": DISCUSSION, "message_id": "50"}
                assert result["entities"] == [{"type": "bold", "offset": 2, "length": 7}]
                assert len(native.calls) == (6 if damage in {"short", "short-update", "mapping-only"} else 5)
            else:
                with pytest.raises(rpc.NetworkError) as error:
                    await asyncio.wait_for(task, 1)
                assert error.value.data == {"outcome": "unknown", "retry_safe": False}
            assert len(wire.packets) == 1
            current.account.messages_upsert.assert_not_awaited()
            if damage == "connection-lost":
                after = current.connect()
                current.sender.send(fn.help.GetConfigRequest())
                assert type(current.read_packet(await after.packet(0))[1]) is fn.help.GetConfigRequest
                assert len(after.packets) == 1
        finally:
            await current.sender._disconnect()
            await asyncio.gather(task, return_exceptions=True)

    asyncio.run(scenario())


@pytest.mark.parametrize("change", ["missing-review", "missing-source", "wrong-discussion", "wrong-root", "same-chat",
    "wrong-account", "reply-option", "silent-option", "client-id", "schedule", "topic-option", "effect-option",
    "not-broadcast", "forum-discussion", "wrong-forward", "changed-root", "account-replaced-during-read"])
def test_foreign_stale_or_non_direct_intent_never_writes(tmp_path, change):
    async def scenario():
        current, native = harness(tmp_path)
        wire = current.connect()
        p = intent()
        parameters = {
            "missing-review": {"comment_review": None}, "missing-source": {"comment_to": None},
            "wrong-discussion": {"comment_review": replace(p.comment_review, thread_chat_id="-1000000000007")},
            "wrong-root": {"comment_review": replace(p.comment_review, root_message_id="51")},
            "same-chat": {"comment_review": replace(p.comment_review, thread_chat_id=POST)},
            "wrong-account": {"account_id": "other"}, "reply-option": {"reply_to": dto.ReplyTarget(message_id="17")},
            "silent-option": {"silent": False}, "client-id": {"client_id": "old-outbox"}, "schedule": {"schedule_at": NOW},
            "topic-option": {"topic_id": "50"}, "effect-option": {"effect_id": "5"}, "not-broadcast": {"chat_id": DISCUSSION,
                "comment_review": replace(p.comment_review, thread_chat_id=POST)},
        }.get(change, {})
        p = replace(p, **parameters)

        async def hook(request, result):
            if change == "forum-discussion" and type(request) is fn.channels.GetFullChannelRequest and request.channel.channel_id == 8:
                result.chats[0].forum = True
            if change == "wrong-forward" and type(request) is fn.messages.GetDiscussionMessageRequest:
                result.messages[-1].fwd_from.channel_post = 31
            if change == "changed-root" and type(request) is fn.channels.GetMessagesRequest and request.channel.channel_id == 8:
                result.messages[0].date += timedelta(seconds=1)
            if change == "account-replaced-during-read":
                current.plugin.accounts["owner"] = SimpleNamespace(id="owner")
            return result

        native.hook = hook
        try:
            with pytest.raises(rpc.PluginError):
                await current.plugin.send(current.account, p)
            assert not wire.packets
            current.account.messages_upsert.assert_not_awaited()
        finally:
            await current.sender._disconnect()

    asyncio.run(scenario())


@pytest.mark.parametrize("change", ["owner", "peer", "root"])
def test_held_final_cannot_move_to_replacement_owner_peer_or_root(tmp_path, change):
    async def scenario():
        current, _ = harness(tmp_path)
        sender = current.sender
        wire = current.connect()
        task = None
        try:
            sender.send(fn.help.GetConfigRequest())
            assert type(current.read_packet(await wire.packet(0))[1]) is fn.help.GetConfigRequest
            sender.send(fn.help.GetNearestDcRequest())
            await current.until(lambda: sender._connection._send_queue.full())
            task = asyncio.create_task(current.plugin.send(current.account, intent()))
            state = await current.until(lambda: next((state for state in sender._send_queue._deque
                                      if type(state.request) is fn.messages.SendMessageRequest), None))
            if change == "owner":
                current.plugin.accounts["owner"] = SimpleNamespace(id="owner", data=current.account.data)
            elif change == "peer":
                state.request.peer = tl.InputPeerChannel(9, 900)
            else:
                state.request.reply_to.reply_to_msg_id = 51
            wire.flush.set()
            with pytest.raises(rpc.NetworkError) as error:
                await asyncio.wait_for(task, 1)
            assert error.value.data == {"outcome": "unknown", "retry_safe": False}
            assert type(current.read_packet(await wire.packet(1))[1]) is fn.help.GetNearestDcRequest
            assert state.msg_id is None and state not in sender._pending_state.values()
            assert state not in sender._send_queue._deque and len(wire.packets) == 2
        finally:
            await sender._disconnect()
            if task is not None:
                await asyncio.gather(task, return_exceptions=True)

    asyncio.run(scenario())


def test_actual_review_cannot_adopt_a_fresh_replacement_root(tmp_path):
    async def scenario():
        current, native = harness(tmp_path)
        p = intent()
        original = await current.plugin.list_replies(current.account, dto.RepliesListParams(
            account_id=p.account_id, chat_id=p.chat_id, message_id=p.comment_to, limit=1))
        assert (original.thread_chat_id, original.thread_root_message_id) == (DISCUSSION, "50")
        wire = current.connect()

        async def hook(request, result):
            if type(request) is fn.messages.GetDiscussionMessageRequest:
                result.messages[-1].id = 51
            if type(request) is fn.channels.GetMessagesRequest and request.channel.channel_id == 8:
                assert request.id[0].id == 51
                replacement = native.root(True)
                replacement.id = 51
                result.messages = [replacement]
            return result

        native.hook = hook
        try:
            with pytest.raises(rpc.Unavailable, match="original channel discussion changed"):
                await current.plugin.send(current.account, p)
            assert not wire.packets
        finally:
            await current.sender._disconnect()

    asyncio.run(scenario())
