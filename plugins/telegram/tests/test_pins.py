import asyncio
from dataclasses import replace
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from telethon import functions, types as tl
from telethon.extensions import BinaryReader

from stub import NOW, row
from telegram_plugin import pins

CHAT = "-1000000000008"


def params(**changes):
    return replace(dto.ChatTopicPagedParams(account_id="a", chat_id=CHAT, limit=2), **changes)


def fixture(responses):
    calls = []
    async def respond(request):
        request = BinaryReader(bytes(request)).tgread_object()
        calls.append(request)
        if isinstance(request, functions.channels.GetChannelsRequest):
            return tl.messages.Chats([tl.Channel(8, "Forum", tl.ChatPhotoEmpty(), NOW, megagroup=True, forum=True)])
        response = responses.pop(0)
        if isinstance(response, BaseException):
            raise response
        return response
    client = AsyncMock(side_effect=respond)
    client.get_input_entity.return_value = tl.InputPeerChannel(8, 0)
    owner = SimpleNamespace(data={"client": client}, running=True, state="connected")
    return owner, client, calls


def rows(*ids, topic=None):
    header = tl.MessageReplyHeader(reply_to_msg_id=topic, forum_topic=True) if topic is not None else None
    return [row(mid, tl.PeerChannel(8), pinned=True, reply_to=header) for mid in ids]


def sliced(messages, count=500):
    return tl.messages.MessagesSlice(count, messages, [], [], [], inexact=True)


def test_actual_search_filter_and_short_inexact_page_continue_exclusively():
    async def exercise():
        owner, client, calls = fixture([sliced(rows(90)), sliced(rows(70, 40)), sliced([])])
        first = await pins.list_pinned(owner, client, params())
        assert [m.id for m in first.messages] == ["90"]
        assert first.messages[0].is_pinned is True
        assert first.next_cursor
        request = calls[0]
        assert isinstance(request, functions.messages.SearchRequest)
        assert isinstance(request.filter, tl.InputMessagesFilterPinned)
        assert request.peer == tl.InputPeerChannel(8, 0)
        assert (request.q, request.offset_id, request.add_offset, request.limit, request.hash) == ("", 0, 0, 2, 0)
        assert request.top_msg_id is None and request.from_id is None and request.saved_peer_id is None
        second = await pins.list_pinned(owner, client, params(cursor=first.next_cursor))
        assert calls[1].offset_id == 90
        assert [m.id for m in second.messages] == ["70", "40"] and second.next_cursor
        final = await pins.list_pinned(owner, client, params(cursor=second.next_cursor))
        assert calls[2].offset_id == 40
        assert final.messages == [] and final.next_cursor is None
        assert len(calls) == 3
    asyncio.run(exercise())


@pytest.mark.parametrize("response", [tl.messages.Messages(rows(90), [], [], []), sliced(rows(1)), sliced([])])
def test_terminal_results_do_not_invent_continuation(response):
    async def exercise():
        owner, client, calls = fixture([response])
        result = await pins.list_pinned(owner, client, params())
        assert result.next_cursor is None and len(calls) == 1
    asyncio.run(exercise())


@pytest.mark.parametrize("messages", [rows(90, 90), rows(80, 90), rows(90, 80, 70),
    [row(90, tl.PeerChannel(9))], [tl.MessageEmpty(id=90, peer_id=None)], rows(0)])
def test_invalid_or_unavailable_rows_never_become_empty_success(messages):
    async def exercise():
        owner, client, calls = fixture([sliced(messages)])
        with pytest.raises(rpc.Internal):
            await pins.list_pinned(owner, client, params())
        assert len(calls) == 1
    asyncio.run(exercise())


def test_cursor_cannot_cross_account_thread_topic_or_actual_client_run():
    async def exercise():
        owner, client, calls = fixture([sliced(rows(90))])
        first = await pins.list_pinned(owner, client, params())
        for changed in [replace(params(), account_id="b"), replace(params(), chat_id="-1000000000009"),
                        params(topic_id="1")]:
            with pytest.raises(rpc.InvalidParams):
                await pins.list_pinned(owner, client, replace(changed, cursor=first.next_cursor))
        owner.data.pop("pin_pages")  # Actual start hook resets even a reused client.
        with pytest.raises(rpc.InvalidParams):
            await pins.list_pinned(owner, client, params(cursor=first.next_cursor))
        assert len(calls) == 1
    asyncio.run(exercise())


@pytest.mark.parametrize("topic", [1, 50])
def test_verified_general_and_other_topics_keep_exact_topic_identity(topic):
    async def exercise():
        owner, client, calls = fixture([sliced(rows(90, topic=topic if topic != 1 else None))])
        result = await pins.list_pinned(owner, client, params(topic_id=str(topic)))
        assert result.messages[0].topic_id == str(topic)
        assert isinstance(calls[0], functions.channels.GetChannelsRequest)
        assert calls[1].top_msg_id == topic
    asyncio.run(exercise())


def test_old_run_result_is_refused_and_actual_cancel_releases_admission():
    async def exercise():
        owner, client, _ = fixture([])
        reached, release = asyncio.Event(), asyncio.Event()
        entered = 0
        async def held(_request):
            nonlocal entered
            entered += 1
            if entered == 4:
                reached.set()
            await release.wait()
            return sliced(rows(90))
        client.side_effect = held
        requests = [asyncio.create_task(pins.list_pinned(owner, client, params())) for _ in range(4)]
        await reached.wait()
        original = owner.data["pin_pages"]
        with pytest.raises(rpc.Unavailable):
            await pins.list_pinned(owner, client, params())
        owner.data.pop("pin_pages")
        release.set()
        results = await asyncio.gather(*requests, return_exceptions=True)
        assert all(isinstance(result, rpc.Unavailable) for result in results)
        assert original["active"] == 0
        reached.clear(); release.clear(); entered = 3
        request = asyncio.create_task(pins.list_pinned(owner, client, params()))
        await reached.wait()
        current = owner.data["pin_pages"]
        request.cancel()
        with pytest.raises(asyncio.CancelledError):
            await request
        assert current["active"] == 0
    asyncio.run(exercise())


def test_exclusive_cursor_refuses_repeated_page_and_large_limit_stays_bounded():
    async def exercise():
        owner, client, calls = fixture([sliced(rows(90)), sliced(rows(90)), sliced([])])
        first = await pins.list_pinned(owner, client, params())
        with pytest.raises(rpc.Internal):
            await pins.list_pinned(owner, client, params(cursor=first.next_cursor))
        await pins.list_pinned(owner, client, params(limit=200))
        assert calls[-1].limit == 100 and len(calls) == 3
    asyncio.run(exercise())
