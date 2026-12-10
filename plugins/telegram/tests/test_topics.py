"""Actual locked forum TL constructors; synthetic reads only, no account/network."""
import asyncio
from dataclasses import replace
from datetime import timedelta
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.wire import to_wire
from telethon import functions, types as tl
from telethon.extensions import BinaryReader

from stub import NOW, row
from telegram_plugin import topics
from telegram_plugin.plugin import TelegramPlugin

CHAT = "-1000000000008"
PEER = tl.PeerChannel(8)


def params(**changes):
    return replace(dto.TopicsListParams(account_id="a", chat_id=CHAT), **changes)


def topic(tid=50, mid=90, **changes):
    value = tl.ForumTopic(tid, NOW + timedelta(seconds=tid), PEER, "Literal <topic> 😀", 0x123456,
        mid, 0, 0, 0, 0, 0, 0, tl.PeerUser(17), tl.PeerNotifySettings())
    for key, item in changes.items():
        setattr(value, key, item)
    return value


def top(tid=50, mid=90, **changes):
    value = row(mid, PEER, reply_to=tl.MessageReplyHeader(reply_to_msg_id=tid, forum_topic=True) if tid != 1 else None)
    for key, item in changes.items():
        setattr(value, key, item)
    return value


def page(rows=None, messages=None, *, count=500, mode=False):
    return tl.messages.ForumTopics(count, rows if rows is not None else [topic()],
        messages if messages is not None else [top()], [], [], 1, order_by_create_date=mode)


def fixture(responses, *, channel=None):
    calls = []
    async def respond(request):
        decoded = BinaryReader(bytes(request)).tgread_object()
        calls.append(decoded)
        if isinstance(decoded, functions.channels.GetChannelsRequest):
            return tl.messages.Chats([channel or tl.Channel(8, "Forum", tl.ChatPhotoEmpty(), NOW, megagroup=True, forum=True)])
        response = responses.pop(0)
        if isinstance(response, BaseException):
            raise response
        return response
    client = AsyncMock(side_effect=respond)
    client.get_input_entity.return_value = tl.InputPeerChannel(8, 0)
    owner = SimpleNamespace(data={"client": client}, running=True, state="connected")
    return owner, client, calls


def test_exact_locked_constructor_full_general_zero_flags_and_literal_draft_projection():
    async def run():
        raw = topic(1, 90, title="", icon_emoji_id=123456789012345, pinned=True, hidden=True,
            draft=tl.DraftMessage("Literal <draft> 😀", NOW, reply_to=tl.InputReplyToMessage(70, top_msg_id=1),
                entities=[tl.MessageEntityBold(0, 7)]))
        raw = BinaryReader(bytes(raw)).tgread_object()
        owner, client, calls = fixture([page([raw], [top(1)], count=1)])
        result = to_wire(await topics.list_topics(owner, client, params()))
        assert result == {"topics": [{"id":"1", "chat_id":CHAT, "title":"", "icon_color":0x123456,
            "icon_custom_emoji_id":"123456789012345", "is_general":True, "unread_count":0,
            "unread_mentions":0, "unread_reactions":0, "pinned":True, "closed":False, "hidden":True,
            "last_message_at":"2025-01-01T00:01:30.000Z", "last_message_preview":"Row 90",
            "draft":{"text":"Literal <draft> 😀", "entities":[{"type":"bold", "offset":0, "length":7}],
                "reply_to":"70", "updated_at":"2025-01-01T00:00:00.000Z"}}]}
        assert len(calls) == 2 and isinstance(calls[0], functions.channels.GetChannelsRequest)
        request = calls[1]
        assert isinstance(request, functions.messages.GetForumTopicsRequest)
        assert request.CONSTRUCTOR_ID == 0x3ba47bff and request.peer == tl.InputPeerChannel(8, 0)
        assert request.offset_id == request.offset_topic == 0 and request.limit == 32 and request.q is None
        assert owner.data["topic_pages"]["active"] == 0
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("mode", [False, True])
def test_native_order_pinned_topics_and_triple_cursor_continue_short_pages_in_each_date_mode(mode):
    async def run():
        first = page([topic(50, 90, pinned=True), topic(1, 70)], [top(50, 90), top(1, 70)], mode=mode)
        second = page([topic(60, 40)], [top(60, 40)], mode=mode, count=1)
        owner, client, calls = fixture([first, second, page([], [], mode=mode, count=0)])
        result = await topics.list_topics(owner, client, params(limit=2))
        assert [value.id for value in result.topics] == ["50", "1"] and result.next_cursor
        result = await topics.list_topics(owner, client, params(limit=200, cursor=result.next_cursor))
        request = calls[3]
        assert (request.offset_id, request.offset_topic, request.limit) == (70, 1, 100)
        assert request.offset_date == (NOW + timedelta(seconds=1 if mode else 70))
        assert result.next_cursor, "continuation count equality is not initial-page completion"
        result = await topics.list_topics(owner, client, params(cursor=result.next_cursor))
        assert result.topics == [] and result.next_cursor is None
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("changes", [{"short":True}, {"title_missing":True}, {"id":True}, {"id":0},
    {"peer":tl.PeerChannel(9)}, {"icon_color":0x1000000}, {"icon_emoji_id":0}, {"pinned":1}, {"closed":"false"},
    {"unread_count":True}, {"unread_mentions_count":-1}, {"read_inbox_max_id":None}, {"hidden":True},
    {"title":"😀"*8193}])
def test_short_foreign_or_malformed_full_topics_fail_whole_page_without_hydration(changes):
    async def run():
        owner, client, calls = fixture([page([topic(**changes)])])
        with pytest.raises(rpc.Internal):
            await topics.list_topics(owner, client, params())
        assert len(calls) == 2
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("rows", [[tl.ForumTopicDeleted(50)], [topic(), topic()]])
def test_deleted_and_duplicate_topics_are_not_dropped_or_fabricated(rows):
    async def run():
        owner, client, calls = fixture([page(rows)])
        with pytest.raises(rpc.Internal): await topics.list_topics(owner, client, params())
        assert len(calls) == 2
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("messages", [[top(peer_id=tl.PeerChannel(9))], [top(60)], [top(), top()]])
def test_ambiguous_foreign_or_wrong_topic_top_messages_never_supply_previews_or_boundaries(messages):
    async def run():
        owner, client, _ = fixture([page(messages=messages)])
        with pytest.raises(rpc.Internal): await topics.list_topics(owner, client, params())
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("mode", [False, True])
def test_missing_preview_is_unknown_and_never_invented_for_pagination(mode):
    async def run():
        owner, client, _ = fixture([page(messages=[], count=1, mode=mode), page(messages=[], mode=mode),
            page([topic(mid=0)], [], count=1, mode=mode), page([topic(mid=0)], [], mode=mode)])
        initial = await topics.list_topics(owner, client, params())
        assert initial.topics[0].last_message_at is None and initial.topics[0].last_message_preview is None and initial.next_cursor is None
        if mode:
            assert (await topics.list_topics(owner, client, params())).next_cursor
        else:
            with pytest.raises(rpc.Internal): await topics.list_topics(owner, client, params())
        assert (await topics.list_topics(owner, client, params())).topics[0].last_message_at is None
        with pytest.raises(rpc.Internal): await topics.list_topics(owner, client, params())
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("raw", [tl.DraftMessage("text", NOW, media=tl.InputMediaEmpty()),
    tl.DraftMessage("text", NOW, effect=1), tl.DraftMessage("text", NOW, reply_to=tl.InputReplyToStory(tl.InputPeerUser(17, 0), 1)),
    tl.DraftMessage("text", NOW, reply_to=tl.InputReplyToMessage(4, reply_to_peer_id=tl.InputPeerChannel(9, 0))),
    tl.DraftMessage("text", NOW, reply_to=tl.InputReplyToMessage(4, top_msg_id=60)),
    tl.DraftMessage("text", NOW, reply_to=tl.InputReplyToMessage(4, quote_text="quoted")),
    tl.DraftMessage("text", NOW, reply_to=tl.InputReplyToMessage(4, reply_to_peer_id=tl.InputPeerSelf()))])
def test_unrepresentable_optional_draft_is_omitted_instead_of_rewritten_or_cleared(raw):
    async def run():
        owner, client, _ = fixture([page([topic(draft=raw)], count=1)])
        value = to_wire(await topics.list_topics(owner, client, params()))
        assert "draft" not in value["topics"][0]
    asyncio.run(asyncio.wait_for(run(), 5))


def test_draft_list_omits_undated_absence_and_preserves_a_dated_clear():
    async def run():
        owner, client, _ = fixture([page([topic(draft=tl.DraftMessageEmpty())], count=1),
            page([topic(draft=tl.DraftMessageEmpty(NOW), read_inbox_max_id=7)], count=1)])
        first = to_wire(await topics.list_topics(owner, client, params()))["topics"][0]
        assert "draft" not in first and "read_inbox_max_id" not in first
        second = to_wire(await topics.list_topics(owner, client, params()))["topics"][0]
        assert second["draft"]["text"] == "" and second["draft"]["updated_at"]
        assert second["read_inbox_max_id"] == "7"
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("change", ["mode", "same-triple", "same-page"])
def test_continuation_mode_and_nonprogressing_native_pages_fail(change):
    async def run():
        first = page([topic(50, 90), topic(1, 70)], [top(50, 90), top(1, 70)])
        following = page([topic(50, 90), topic(1, 70)], [top(50, 90), top(1, 70)])
        if change == "mode": following.order_by_create_date = True
        elif change == "same-triple": following.topics = [topic(1, 70)]
        owner, client, _ = fixture([first, following])
        result = await topics.list_topics(owner, client, params())
        with pytest.raises(rpc.Internal): await topics.list_topics(owner, client, params(cursor=result.next_cursor))
    asyncio.run(asyncio.wait_for(run(), 5))


def test_signed_cursor_rejects_cross_chat_account_modified_and_original_run_replacement():
    async def run():
        owner, client, calls = fixture([page()])
        result = await topics.list_topics(owner, client, params())
        for changed in [params(account_id="b"), params(chat_id="-1000000000009")]:
            with pytest.raises(rpc.InvalidParams): await topics.list_topics(owner, client, replace(changed, cursor=result.next_cursor))
        for value in ["invalid", result.next_cursor[:-2]+"AA", result.next_cursor+"=", True]:
            with pytest.raises(rpc.InvalidParams): await topics.list_topics(owner, client, params(cursor=value))
        owner.data.pop("topic_pages")
        with pytest.raises(rpc.InvalidParams): await topics.list_topics(owner, client, params(cursor=result.next_cursor))
        assert len(calls) == 2
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("point", ["lookup", "self", "forum", "topics"])
def test_every_actual_await_checks_original_account_client_and_run(point):
    async def run():
        owner, client, calls = fixture([page()])
        if point in ("lookup", "self"):
            async def changed(*args, **kwargs):
                owner.data.pop("topic_pages")
                return tl.InputPeerChannel(8, 0)
            if point == "lookup": client.get_input_entity.side_effect = changed
            else:
                client.get_input_entity.return_value = tl.InputPeerSelf()
                client.get_me.side_effect = changed
        else:
            async def changed(request):
                calls.append(BinaryReader(bytes(request)).tgread_object())
                if point == "forum" or isinstance(request, functions.messages.GetForumTopicsRequest):
                    owner.data.pop("topic_pages")
                return (tl.messages.Chats([tl.Channel(8, "Forum", tl.ChatPhotoEmpty(), NOW, megagroup=True, forum=True)])
                    if isinstance(request, functions.channels.GetChannelsRequest) else page())
            client.side_effect = changed
        with pytest.raises(rpc.Unavailable): await topics.list_topics(owner, client, params())
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("point", ["lookup", "forum", "topics"])
def test_deadline_cancellation_four_real_held_reads_and_fifth_refusal(point, monkeypatch):
    async def run():
        owner, client, _ = fixture([])
        reached, release = asyncio.Event(), asyncio.Event()
        entered = 0
        async def held(*args, **kwargs):
            nonlocal entered
            entered += 1
            if entered == 4: reached.set()
            await release.wait()
            return tl.InputPeerChannel(8, 0) if point == "lookup" else page(count=1)
        if point == "lookup": client.get_input_entity.side_effect = held
        else:
            async def invoke(request):
                if isinstance(request, functions.channels.GetChannelsRequest) and point != "forum":
                    return tl.messages.Chats([tl.Channel(8, "Forum", tl.ChatPhotoEmpty(), NOW, megagroup=True, forum=True)])
                return await held(request)
            client.side_effect = invoke
        requests = [asyncio.create_task(topics.list_topics(owner, client, params())) for _ in range(4)]
        await reached.wait()
        with pytest.raises(rpc.Unavailable): await topics.list_topics(owner, client, params())
        for request in requests: request.cancel()
        results = await asyncio.gather(*requests, return_exceptions=True)
        assert all(isinstance(value, asyncio.CancelledError) for value in results) and entered == 4
        assert owner.data["topic_pages"]["active"] == 0
        monkeypatch.setitem(METHODS, "topics.list", replace(METHODS["topics.list"], timeout_seconds=0))
        with pytest.raises(rpc.RpcTimeout): await TelegramPlugin().list_topics(owner, params())
        assert owner.data["topic_pages"]["active"] == 0
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("channel", [tl.Channel(8,"plain",tl.ChatPhotoEmpty(),NOW,megagroup=True),
    tl.Channel(8,"broadcast",tl.ChatPhotoEmpty(),NOW,broadcast=True,forum=True),
    tl.Channel(8,"mono",tl.ChatPhotoEmpty(),NOW,megagroup=True,forum=True,monoforum=True)])
def test_only_full_ordinary_megagroup_forums_are_supported(channel):
    async def run():
        owner, client, calls = fixture([], channel=channel)
        with pytest.raises(rpc.NotSupported): await topics.list_topics(owner, client, params())
        assert len(calls) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("change", ["bad-count", "short-list", "oversized-topics", "metadata", "result-bytes"])
def test_malformed_and_excessive_page_is_failure_not_successful_empty(change, monkeypatch):
    async def run():
        response = page()
        if change == "bad-count": response.count = True
        elif change == "short-list": response.topics = None
        elif change == "oversized-topics": response.topics = [topic(i+1) for i in range(101)]
        elif change == "metadata": response.users = [tl.User(1)] * 1025
        else: monkeypatch.setattr(topics, "MAX_RESULT_BYTES", 1)
        owner, client, _ = fixture([response])
        with pytest.raises(rpc.Internal): await topics.list_topics(owner, client, params())
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("peer,chat", [(tl.InputPeerChat(8), "-8"), (tl.InputPeerUser(18, 0), "18")])
def test_basic_groups_private_and_bot_forums_never_turn_into_ordinary_forum_pages(peer, chat):
    async def run():
        owner, client, calls = fixture([])
        client.get_input_entity.return_value = peer
        with pytest.raises(rpc.NotSupported): await topics.list_topics(owner, client, params(chat_id=chat))
        assert calls == []
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("limit", [True, 0, 201])
def test_invalid_topic_limits_never_reach_peer_lookup(limit):
    async def run():
        owner, client, calls = fixture([])
        with pytest.raises(rpc.InvalidParams): await topics.list_topics(owner, client, params(limit=limit))
        assert calls == [] and client.get_input_entity.await_count == 0
    asyncio.run(asyncio.wait_for(run(), 5))



def test_topic_creation_service_uses_its_actual_topic_id_without_inventing_text():
    async def run():
        service = tl.MessageService(id=50, peer_id=PEER, date=NOW,
            action=tl.MessageActionTopicCreate("Created", 0x123456),
            reply_to=tl.MessageReplyHeader(forum_topic=True))
        owner, client, _ = fixture([page([topic(50, 50)], [service], count=1)])
        value = to_wire(await topics.list_topics(owner, client, params()))["topics"][0]
        assert value["last_message_at"] == "2025-01-01T00:00:00.000Z"
        assert "last_message_preview" not in value
    asyncio.run(asyncio.wait_for(run(), 5))



def test_nonterminal_page_with_any_zero_top_message_is_explicitly_unavailable():
    async def run():
        owner, client, _ = fixture([page([topic(50, 0), topic(1, 70)], [top(1, 70)])])
        with pytest.raises(rpc.Internal): await topics.list_topics(owner, client, params())
    asyncio.run(asyncio.wait_for(run(), 5))



def test_general_top_message_with_native_story_reply_header_remains_exact_general_scope():
    async def run():
        message = top(1, reply_to=tl.MessageReplyStoryHeader(tl.PeerUser(17), 1))
        owner, client, _ = fixture([page([topic(1)], [message], count=1)])
        result = await topics.list_topics(owner, client, params())
        assert result.topics[0].id == "1" and result.topics[0].last_message_preview == "Row 90"
    asyncio.run(asyncio.wait_for(run(), 5))
