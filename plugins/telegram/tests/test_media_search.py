import asyncio
from dataclasses import replace
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from telethon import functions, types as tl
from telethon.extensions import BinaryReader

from stub import NOW, document, photo, row
from telegram_plugin import media_search
from telegram_plugin.plugin import TelegramPlugin

CHAT = "-1000000000008"


def params(**changes):
    return replace(dto.MediaSearchParams(account_id="a", chat_id=CHAT, kind="photo", limit=2), **changes)


def hit(mid=90, kind="photo", topic=None, peer=None):
    attributes = {
        "video": [tl.DocumentAttributeVideo(3, 40, 30)],
        "music": [tl.DocumentAttributeAudio(3, title="Literal <music>", performer="Artist")],
        "voice": [tl.DocumentAttributeAudio(3, voice=True)],
        "document": [tl.DocumentAttributeFilename("../../remote.bin")],
        "gif": [tl.DocumentAttributeAnimated(), tl.DocumentAttributeVideo(3, 40, 30)],
        "round": [tl.DocumentAttributeVideo(3, 40, 30, round_message=True)],
    }
    media = (tl.MessageMediaPhoto(photo=photo()) if kind == "photo" else
             None if kind == "link" else tl.MessageMediaDocument(document=document(*attributes[kind])))
    header = tl.MessageReplyHeader(reply_to_msg_id=topic, forum_topic=True) if topic is not None else None
    value = row(mid, peer or tl.PeerChannel(8), media=media, reply_to=header)
    if kind == "link":
        value.message = "Literal https://example.invalid/<link>"
        value.entities = [tl.MessageEntityUrl(8, len(value.message) - 8)]
    return value


def sliced(messages, count=500):
    return tl.messages.MessagesSlice(count, messages, [], [], [], inexact=True)


def fixture(responses):
    calls = []
    async def respond(request):
        decoded = BinaryReader(bytes(request)).tgread_object()
        calls.append(decoded)
        if isinstance(decoded, functions.channels.GetChannelsRequest):
            return tl.messages.Chats([tl.Channel(8, "Forum", tl.ChatPhotoEmpty(), NOW, megagroup=True, forum=True)])
        response = responses.pop(0)
        if isinstance(response, BaseException):
            raise response
        return response
    client = AsyncMock(side_effect=respond)
    client.get_input_entity.return_value = tl.InputPeerChannel(8, 0)
    owner = SimpleNamespace(data={"client": client}, running=True, state="connected")
    return owner, client, calls


@pytest.mark.parametrize("kind,filter_type,view_kind", [
    ("photo", tl.InputMessagesFilterPhotos, "photo"),
    ("video", tl.InputMessagesFilterVideo, "video"),
    ("music", tl.InputMessagesFilterMusic, "music"),
    ("voice", tl.InputMessagesFilterVoice, "voice"),
    ("document", tl.InputMessagesFilterDocument, "document"),
    ("link", tl.InputMessagesFilterUrl, None),
    ("gif", tl.InputMessagesFilterGif, "gif"),
    ("round", tl.InputMessagesFilterRoundVideo, "video_note"),
])
def test_all_eight_locked_filters_are_real_serialized_requests_with_literal_query(kind, filter_type, view_kind):
    async def exercise():
        owner, client, calls = fixture([sliced([hit(kind=kind)])])
        value = await media_search.search(owner, client, params(kind=kind, query="  literal <😀> /query  "))
        assert value.next_cursor and len(value.messages) == 1
        item = value.messages[0]
        assert (item.media.kind if item.media else None) == view_kind
        if kind == "link":
            assert item.text == "Literal https://example.invalid/<link>" and item.entities[0].type == "url"
        request = calls[0]
        assert isinstance(request, functions.messages.SearchRequest) and isinstance(request.filter, filter_type)
        assert request.q == "  literal <😀> /query  "
        assert (request.offset_id, request.limit, request.add_offset, request.hash, request.min_id, request.max_id) == (0, 2, 0, 0, 0, 0)
        assert request.peer == tl.InputPeerChannel(8, 0)
        assert request.from_id is None and request.saved_peer_id is None and request.top_msg_id is None
        assert len(calls) == 1 and owner.data["media_pages"]["active"] == 0
    asyncio.run(asyncio.wait_for(exercise(), 5))


def test_short_and_count_equal_slices_continue_exclusively_and_empty_page_ends():
    async def exercise():
        owner, client, calls = fixture([sliced([hit(90)], count=1), sliced([hit(70), hit(40)]), sliced([])])
        first = await media_search.search(owner, client, params())
        assert first.next_cursor
        second = await media_search.search(owner, client, params(cursor=first.next_cursor))
        assert calls[1].offset_id == 90 and [m.id for m in second.messages] == ["70", "40"]
        final = await media_search.search(owner, client, params(cursor=second.next_cursor))
        assert calls[2].offset_id == 40 and final.messages == [] and final.next_cursor is None
    asyncio.run(asyncio.wait_for(exercise(), 5))


@pytest.mark.parametrize("response", [tl.messages.Messages([hit()], [], [], []), sliced([hit(1)]),
                                     tl.messages.ChannelMessages(1, 1, [hit()], [], [], [])])
def test_full_or_id_one_ends_but_channel_slice_does_not(response):
    async def exercise():
        owner, client, _ = fixture([response])
        result = await media_search.search(owner, client, params())
        assert bool(result.next_cursor) == isinstance(response, tl.messages.ChannelMessages)
    asyncio.run(asyncio.wait_for(exercise(), 5))


@pytest.mark.parametrize("messages", [[hit(90), hit(90)], [hit(80), hit(90)], [hit(90), hit(80), hit(70)],
    [hit(peer=tl.PeerChannel(9))], [tl.MessageEmpty(id=90, peer_id=None)], [row(90, tl.PeerChannel(8))], [hit(0)],
    [row(90, tl.PeerChannel(8), media=tl.MessageMediaPhoto(photo=tl.PhotoEmpty(1)))]])
def test_foreign_duplicate_unordered_or_unavailable_hits_fail_whole_page(messages):
    async def exercise():
        owner, client, _ = fixture([sliced(messages)])
        with pytest.raises(rpc.Internal): await media_search.search(owner, client, params())
    asyncio.run(asyncio.wait_for(exercise(), 5))


@pytest.mark.parametrize("change", ["not-modified", "bad-count", "bad-messages", "too-many-peers", "bad-peers", "too-large"])
def test_malformed_or_excessive_results_never_become_successful_empty_or_partial_page(change, monkeypatch):
    async def exercise():
        value = sliced([hit()])
        if change == "not-modified": value = tl.messages.MessagesNotModified(1)
        elif change == "bad-count": value.count = True
        elif change == "bad-messages": value.messages = None
        elif change == "too-many-peers": value.users = [tl.User(1)] * 1025
        elif change == "bad-peers": value.chats = None
        else: monkeypatch.setattr(media_search, "MAX_RESULT_BYTES", 1)
        owner, client, _ = fixture([value])
        with pytest.raises(rpc.Internal): await media_search.search(owner, client, params())
    asyncio.run(asyncio.wait_for(exercise(), 5))


def test_document_filter_retains_native_document_family_hits_without_local_refilter():
    async def exercise():
        owner, client, _ = fixture([sliced([hit(kind="gif")])])
        value = await media_search.search(owner, client, params(kind="document"))
        assert value.messages[0].media.kind == "gif" and value.next_cursor
    asyncio.run(asyncio.wait_for(exercise(), 5))


def test_cursor_binds_exact_scope_literal_query_and_actual_run_and_cannot_be_tampered():
    async def exercise():
        owner, client, calls = fixture([sliced([hit()])])
        first = await media_search.search(owner, client, params())
        for changed in [params(account_id="b"), params(chat_id="-1000000000009"), params(topic_id="1"),
                        params(kind="gif"), params(query=""), params(query="literal")]:
            with pytest.raises(rpc.InvalidParams):
                await media_search.search(owner, client, replace(changed, cursor=first.next_cursor))
        for bad in ["invalid", first.next_cursor[:-2] + "AA", first.next_cursor + "=", True]:
            with pytest.raises(rpc.InvalidParams): await media_search.search(owner, client, params(cursor=bad))
        owner.data.pop("media_pages")
        with pytest.raises(rpc.InvalidParams): await media_search.search(owner, client, params(cursor=first.next_cursor))
        assert len(calls) == 1
    asyncio.run(asyncio.wait_for(exercise(), 5))


@pytest.mark.parametrize("topic", [1, 50])
def test_verified_forum_general_and_exact_topic_are_preserved_and_foreign_topic_refused(topic):
    async def exercise():
        owner, client, calls = fixture([sliced([hit(topic=topic if topic != 1 else None)]), sliced([hit(topic=60)])])
        value = await media_search.search(owner, client, params(topic_id=str(topic)))
        assert value.messages[0].topic_id == str(topic)
        assert isinstance(calls[0], functions.channels.GetChannelsRequest) and calls[1].top_msg_id == topic
        with pytest.raises(rpc.Internal): await media_search.search(owner, client, params(topic_id=str(topic)))
    asyncio.run(asyncio.wait_for(exercise(), 5))


def test_actual_four_held_reads_fifth_refusal_cancellation_release_and_new_admission():
    async def exercise():
        owner, client, _ = fixture([]); reached, release = asyncio.Event(), asyncio.Event(); entered = 0
        async def held(request):
            nonlocal entered
            assert isinstance(BinaryReader(bytes(request)).tgread_object(), functions.messages.SearchRequest)
            entered += 1
            if entered >= 4: reached.set()
            await release.wait(); return sliced([hit()])
        client.side_effect = held
        requests = [asyncio.create_task(media_search.search(owner, client, params())) for _ in range(4)]
        await reached.wait()
        with pytest.raises(rpc.Unavailable): await media_search.search(owner, client, params())
        assert entered == 4 and client.get_input_entity.await_count == 4
        requests[0].cancel()
        with pytest.raises(asyncio.CancelledError): await requests[0]
        fifth = asyncio.create_task(media_search.search(owner, client, params()))
        while entered != 5: await asyncio.sleep(0)
        release.set(); await asyncio.gather(*requests[1:], fifth)
        assert owner.data["media_pages"]["active"] == 0
    asyncio.run(asyncio.wait_for(exercise(), 5))


@pytest.mark.parametrize("point", ["lookup", "self", "forum", "search"])
def test_every_actual_lookup_and_search_await_refuses_replaced_original_run(point):
    async def exercise():
        owner, client, calls = fixture([sliced([hit()])])
        if point in ("lookup", "self"):
            async def changed(*args, **kwargs):
                owner.data.pop("media_pages")
                return tl.InputPeerChannel(8, 0)
            if point == "self":
                client.get_input_entity.return_value = tl.InputPeerSelf()
                client.get_me.side_effect = changed
            else: client.get_input_entity.side_effect = changed
        else:
            async def changed(request):
                calls.append(BinaryReader(bytes(request)).tgread_object())
                owner.data.pop("media_pages")
                return (tl.messages.Chats([tl.Channel(8, "Forum", tl.ChatPhotoEmpty(), NOW, megagroup=True, forum=True)])
                        if point == "forum" else sliced([hit()]))
            client.side_effect = changed
        with pytest.raises(rpc.Unavailable):
            await media_search.search(owner, client, params(topic_id="1" if point == "forum" else None))
        assert len(calls) == (0 if point in ("lookup", "self") else 1)
    asyncio.run(asyncio.wait_for(exercise(), 5))


def test_old_read_cannot_adopt_same_client_or_foreign_account_state_after_restart():
    async def exercise():
        owner, client, _ = fixture([]); reached, release = asyncio.Event(), asyncio.Event()
        async def held(_): reached.set(); await release.wait(); return sliced([hit()])
        client.side_effect = held
        pending = asyncio.create_task(media_search.search(owner, client, params()))
        await reached.wait(); original = owner.data.pop("media_pages")
        release.set()
        with pytest.raises(rpc.Unavailable): await pending
        assert original["active"] == 0
        other = SimpleNamespace(data={"client": client}, running=True, state="connected")
        client.side_effect = None; client.return_value = sliced([hit()])
        first = await media_search.search(owner, client, params())
        with pytest.raises(rpc.InvalidParams): await media_search.search(other, client, params(cursor=first.next_cursor))
    asyncio.run(asyncio.wait_for(exercise(), 5))


@pytest.mark.parametrize("point", ["lookup", "search"])
def test_registry_deadline_covers_all_work_and_releases_admission(monkeypatch, point):
    async def exercise():
        monkeypatch.setitem(METHODS, "media.search", replace(METHODS["media.search"], timeout_seconds=0))
        owner, client, _ = fixture([])
        async def held(*args, **kwargs): await asyncio.Future()
        if point == "lookup": client.get_input_entity.side_effect = held
        else: client.side_effect = held
        with pytest.raises(rpc.RpcTimeout): await TelegramPlugin().search_media(owner, params())
        assert owner.data["media_pages"]["active"] == 0
    asyncio.run(asyncio.wait_for(exercise(), 5))


@pytest.mark.parametrize("changes", [{"limit": True}, {"limit": 201}, {"query": True}, {"query": "x" * 8193},
                                      {"query": "😀" * 2049}])
def test_invalid_limits_or_query_do_not_reach_native_lookup(changes):
    async def exercise():
        owner, client, calls = fixture([])
        with pytest.raises(rpc.InvalidParams): await media_search.search(owner, client, params(**changes))
        assert not calls and client.get_input_entity.await_count == 0
    asyncio.run(asyncio.wait_for(exercise(), 5))


def test_repeated_exclusive_boundary_is_rejected_and_large_requested_page_stays_bounded():
    async def exercise():
        owner, client, calls = fixture([sliced([hit()]), sliced([hit()]), sliced([])])
        first = await media_search.search(owner, client, params())
        with pytest.raises(rpc.Internal): await media_search.search(owner, client, params(cursor=first.next_cursor))
        await media_search.search(owner, client, params(limit=200))
        assert calls[-1].limit == 100
    asyncio.run(asyncio.wait_for(exercise(), 5))


def test_unknown_native_filter_is_not_fabricated_and_ordinary_chat_cannot_accept_topic():
    async def exercise():
        owner, client, calls = fixture([])
        with pytest.raises(rpc.NotSupported): await media_search.search(owner, client, params(kind="future-filter"))
        assert not calls and client.get_input_entity.await_count == 0
        client.get_input_entity.return_value = tl.InputPeerChat(8)
        with pytest.raises(rpc.InvalidParams): await media_search.search(owner, client, params(chat_id="-8", topic_id="1"))
        assert not calls
    asyncio.run(asyncio.wait_for(exercise(), 5))
