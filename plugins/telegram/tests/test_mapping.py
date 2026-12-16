import asyncio
from datetime import UTC, datetime
from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock

import pytest
from contact_hub_sdk import errors as rpc
from contact_hub_sdk import types as dto
from contact_hub_sdk.wire import to_wire
from telethon import events, types as tl
from telethon._updates.session import Entity, EntityType
from telethon.sessions import SQLiteSession

from stub import NOW, row
from telegram_plugin.auth import qr_login
from telegram_plugin.mapping import conversation, entities_from_tl, entities_to_tl, message, resolve_chat
from telegram_plugin.send import random_id, send
from telegram_plugin.session import disconnect, make_client, options, session_path
from telegram_plugin.sync import bind_updates, raw_update
from telegram_plugin import live_updates
from telegram_plugin.plugin import TelegramPlugin


def test_real_telethon_session_without_connect(tmp_path):
    async def check():
        path = session_path(tmp_path / "state")
        client = make_client(path, 1, "0" * 32, None)
        assert isinstance(client.session, SQLiteSession) and not client.is_connected()
        assert isinstance(client._message_box, live_updates.NotificationMessageBox)
        assert client._catch_up is True
        assert client.session.auth_key is None
        await disconnect(client)
        assert path.read_bytes().startswith(b"SQLite format 3")
    asyncio.run(check())


def test_session_refuses_symlink(tmp_path):
    directory = tmp_path / "state"
    directory.mkdir()
    other = tmp_path / "fixture"
    other.write_text("untouched")
    (directory / "telegram.session").symlink_to(other)
    with pytest.raises(OSError):
        session_path(directory)
    assert other.read_text() == "untouched"


def test_proxy_credentials_use_configuration_and_fall_back_only_for_missing_keys():
    settings = {"api_id": 1, "proxy_host": "localhost", "proxy_username": "configured-user"}
    runtime = {"api_hash": "a" * 32, "proxy_username": "legacy-user", "proxy_password": "legacy-pass"}
    account = SimpleNamespace(settings=settings, secrets=dict(runtime), setting=settings.get)

    assert options(account)[2][-2:] == ("configured-user", "legacy-pass")
    settings["proxy_password"] = "configured-pass"
    assert options(account)[2][-2:] == ("configured-user", "configured-pass")
    assert account.secrets == runtime


def test_threads_entities_and_sparse_updates():
    header = tl.MessageReplyHeader(reply_to_msg_id=71, reply_to_top_id=42, forum_topic=True)
    sample = row(87, tl.PeerChannel(8), reply_to=header)
    sample.message = "🍍jump"
    sample.entities = [tl.MessageEntityBold(2, 4), tl.MessageEntityTextUrl(2, 4, "https://example.org"),
                       tl.MessageEntityPre(2, 4, "bash"), tl.MessageEntityBlockquote(0, 6, collapsed=True)]
    mapped = message(sample)
    assert (mapped.chat_id, mapped.topic_id, mapped.reply_to.message_id) == ("-1000000000008", "42", "71")
    outgoing = asyncio.run(entities_to_tl(None, mapped.text, mapped.entities))
    assert [entity.to_dict() for entity in outgoing] == [entity.to_dict() for entity in sample.entities]
    assert "media" not in to_wire(mapped) and "reactions" not in to_wire(mapped)
    assert message(row(1, tl.PeerChat(8))).chat_id == "-8"
    assert message(row(2, reply_to=tl.MessageReplyHeader(forum_topic=True))).topic_id == "1"
    assert message(row(2, reply_to=tl.MessageReplyHeader(reply_to_msg_id=1))).topic_id is None
    assert entities_from_tl([tl.MessageEntityMentionName(0, 2, 17)])[0].user_id == "17"
    with pytest.raises(rpc.InvalidParams):
        asyncio.run(entities_to_tl(None, "🌷", [dto.Entity(type="bold", offset=0, length=1)]))


def test_linked_mentions_use_exact_cached_64_bit_user(tmp_path):
    async def exercise():
        client = make_client(session_path(tmp_path / "mention-state"), 1, "0" * 32, None)
        client.get_input_entity = AsyncMock(side_effect=AssertionError("Unexpected peer lookup"))
        user_id, access_hash = 2**53 + 1, -(2**63)
        mention = dto.Entity(type="mention_name", offset=2, length=3, user_id=str(user_id))
        expected = [tl.InputMessageEntityMentionName(2, 3, tl.InputUser(user_id, access_hash))]
        try:
            client._mb_entity_cache.put(Entity(EntityType.USER, user_id, access_hash))
            assert await entities_to_tl(client, "😀Ada", [mention]) == expected

            # A different peer kind sharing the raw memory cache key cannot
            # supply the hash. Resolve the exact user from the session instead.
            client._mb_entity_cache.put(Entity(EntityType.CHANNEL, user_id, 77))
            with pytest.raises(rpc.InvalidParams, match="selected mention user"):
                await entities_to_tl(client, "😀Ada", [mention])
            client.session.process_entities([tl.User(user_id, access_hash=access_hash)])
            assert await entities_to_tl(client, "😀Ada", [mention]) == expected

            client._mb_entity_cache.put(Entity(EntityType.USER, 18, 0))
            for invalid in (None, "-18", "018", "18", str(2**63)):
                span = dto.Entity(type="mention_name", offset=2, length=3, user_id=invalid)
                with pytest.raises(rpc.InvalidParams):
                    await entities_to_tl(client, "😀Ada", [span])
            with pytest.raises(rpc.InvalidParams, match="UTF-16"):
                await entities_to_tl(client, "😀Ada", [dto.Entity(
                    type="mention_name", offset=1, length=3, user_id=str(user_id))])
            client.get_input_entity.assert_not_awaited()
        finally:
            await disconnect(client)

    asyncio.run(exercise())


def test_undated_dialog_absence_is_not_an_explicit_live_draft_clear():
    async def exercise():
        empty = tl.DraftMessageEmpty()
        raw = SimpleNamespace(draft=empty, read_inbox_max_id=0, read_outbox_max_id=0, unread_mark=False)
        dialog = SimpleNamespace(id=17, entity=tl.User(17), dialog=raw, is_user=True, is_group=False, title="fixture",
                                 pinned=False, unread_count=0, unread_mentions_count=0, unread_reactions_count=0, date=NOW)
        assert "draft" not in to_wire(conversation(dialog))
        raw.draft = tl.DraftMessageEmpty(NOW)
        assert conversation(dialog).draft.updated_at == NOW
        account = AsyncMock()
        account.data = {}
        await raw_update(account, tl.UpdateDraftMessage(tl.PeerUser(17), empty))
        assert to_wire(account.draft_changed.await_args.args[1]) == {"text": ""}

    asyncio.run(exercise())


def test_live_updates_and_partial_payloads():
    async def exercise():
        account = AsyncMock()
        account.data = {}
        account.state = "connected"
        live_updates.activate(account)
        attached = []
        client = SimpleNamespace(add_event_handler=lambda handler, event: attached.append((handler, type(event))))
        bind_updates(account, client)
        handlers = {event: handler for handler, event in attached}
        update = tl.UpdateNewMessage(row(1), 1, 1)
        live_updates._mark([update], True)
        await handlers[events.NewMessage](SimpleNamespace(message=update.message, original_update=update))
        await handlers[events.MessageEdited](SimpleNamespace(message=row(1, edit_date=NOW)))
        assert account.messages_upsert.await_args.args[0][0].id == "1"
        assert account.messages_upsert.await_args.kwargs["live"] is True
        live_updates._mark([update], False)
        await handlers[events.NewMessage](SimpleNamespace(message=update.message, original_update=update))
        assert account.messages_upsert.await_args.kwargs["live"] is False
        live_updates._mark([update], True)
        live_updates.pause(account)
        await handlers[events.NewMessage](SimpleNamespace(message=update.message, original_update=update))
        assert account.messages_upsert.await_args.kwargs["live"] is False
        assert account.message_edited.await_args.args[0].edited is True
        await raw_update(account, tl.UpdateDeleteMessages([1, 4], 1, 1))
        account.messages_deleted.assert_awaited_with(["1", "4"], chat_id=None)
        await raw_update(account, tl.UpdateDeleteChannelMessages(8, [1], 1, 1))
        account.messages_deleted.assert_awaited_with(["1"], chat_id="-1000000000008")
        await raw_update(account, tl.UpdateReadHistoryInbox(tl.PeerUser(17), 22, 3, 1, 1))
        account.read_inbox.assert_awaited_with("17", "22", topic_id=None, unread_count=3)
        await raw_update(account, tl.UpdateReadChannelDiscussionOutbox(8, 10, 25))
        account.read_outbox.assert_awaited_with("-1000000000008", "25", topic_id="10", live=False)
        await raw_update(account, tl.UpdateDraftMessage(tl.PeerUser(17), tl.DraftMessageEmpty(NOW)))
        assert account.draft_changed.await_args.args[1].text == ""
        await raw_update(account, tl.UpdateDraftMessage(tl.PeerChannel(8), tl.DraftMessage("ok", NOW), top_msg_id=18))
        assert account.draft_changed.await_args.kwargs == {"topic_id": "18"}
    asyncio.run(exercise())


@pytest.mark.parametrize("event_type", [events.NewMessage, events.MessageEdited])
@pytest.mark.parametrize("retiring", [False, True])
def test_bound_message_updates_ingest_only_while_account_active(event_type, retiring):
    async def exercise():
        account = AsyncMock()
        account.state = "connected"
        marker = object()
        account.data = {"sign_out_retiring": marker} if retiring else {}
        attached = []
        client = Mock()
        client.add_event_handler.side_effect = lambda handler, event: attached.append((handler, type(event)))
        bind_updates(account, client)
        handlers = {event: handler for handler, event in attached}
        assert set(handlers) == {events.NewMessage, events.MessageEdited, events.Raw}
        assert client.add_event_handler.call_count == 3
        client.reset_mock()  # Observe fanout separately from the required handler registration.
        event = SimpleNamespace(message=row(1, edit_date=NOW if event_type is events.MessageEdited else None))
        await handlers[event_type](event)
        if retiring:
            assert account.data["sign_out_retiring"] is marker
            assert not account.mock_calls
        elif event_type is events.NewMessage:
            account.messages_upsert.assert_awaited_once()
            assert account.messages_upsert.await_args.args[0][0].id == "1"
            assert account.messages_upsert.await_args.kwargs == {"live": False}
            assert len(account.mock_calls) == 1
        else:
            account.message_edited.assert_awaited_once()
            assert account.message_edited.await_args.args[0].id == "1"
            assert account.message_edited.await_args.args[0].edited is True
            assert len(account.mock_calls) == 1
        assert not client.mock_calls
    asyncio.run(exercise())


def test_send_selects_only_correlated_update():
    params = dto.MessagesSendParams(account_id="a", chat_id="-1000000000008", text="fixture", client_id="key",
                                    topic_id="4", reply_to=dto.ReplyTarget(message_id="7"),
                                    entities=[dto.Entity(type="mention_name", offset=0, length=7, user_id="18")])
    async def rpc_call(request):
        assert request.reply_to.reply_to_msg_id == 7 and request.reply_to.top_msg_id == 4
        assert request.random_id == random_id(params)
        assert request.entities == [tl.InputMessageEntityMentionName(0, 7, tl.InputUser(18, 77))]
        return tl.Updates([tl.UpdateMessageID(52, request.random_id), tl.UpdateNewMessage(row(51), 1, 1),
                           tl.UpdateNewMessage(row(52, tl.PeerChannel(4)), 1, 1),
                           tl.UpdateNewChannelMessage(row(52, tl.PeerChannel(8), out=True,
                               entities=[tl.MessageEntityMentionName(0, 7, 18)],
                               reply_to=tl.MessageReplyHeader(reply_to_msg_id=7, reply_to_top_id=4, forum_topic=True)), 1, 1)], [], [], datetime.now(UTC), 1)
    client = AsyncMock(side_effect=rpc_call)
    client.get_input_entity.return_value = tl.InputPeerChannel(8, 0)
    client._mb_entity_cache.get = Mock(return_value=Entity(EntityType.USER, 18, 77))
    result = asyncio.run(send(client, params))
    assert (result.message.id, result.message.chat_id, result.message.ext) == ("52", "-1000000000008", {"telegram": {"client_id": "key"}})
    assert result.message.entities == params.entities

def test_qr_refresh_subscribes_before_display():
    async def exercise():
        started = []
        active = SimpleNamespace(url="first", expires=NOW)
        async def wait():
            started.append(active.url)
            if active.url == "first":
                raise TimeoutError()
        async def renew():
            active.url = "second"
        async def show(url, **fields):
            assert started[-1] == url
        active.wait, active.recreate = wait, renew
        client = SimpleNamespace(qr_login=AsyncMock(return_value=active))
        flow = SimpleNamespace(qr=AsyncMock(side_effect=show))
        await qr_login(client, flow)
        assert started == ["first", "second"]
    asyncio.run(exercise())


def test_overlapping_peer_ids_use_typed_session_lookup():
    cached = tl.InputPeerUser(8, 123)
    exact = tl.InputPeerChannel(8, 456)
    lookup = SimpleNamespace(get_input_entity=lambda peer: exact if peer == tl.PeerChannel(8) else cached)
    client = SimpleNamespace(get_input_entity=AsyncMock(return_value=cached), session=lookup)
    assert asyncio.run(resolve_chat(client, "-1000000000008")) == exact


def test_failed_start_closes_session(tmp_path, monkeypatch):
    client = SimpleNamespace(session=SimpleNamespace(close=lambda: closed.append(True)), disconnect=AsyncMock())
    closed = []
    account = SimpleNamespace(state_dir=tmp_path / "state", data={}, settings={}, secrets={"api_hash": "0" * 32},
                              setting=lambda key, default=None: 1 if key == "api_id" else default)
    plugin = TelegramPlugin(factory=lambda *args: client)
    monkeypatch.setattr("telegram_plugin.plugin.sync.bind_updates", lambda *args: (_ for _ in ()).throw(ValueError()))
    with pytest.raises(rpc.PluginError):
        asyncio.run(plugin.on_account_start(account))
    client.disconnect.assert_awaited_once()
    assert closed == [True]


def test_send_rejects_wrong_fallback_confirmation():
    async def response(request):
        return tl.Updates([tl.UpdateMessageID(52, request.random_id)], [], [], NOW, 1)
    client = AsyncMock(side_effect=response)
    client.get_input_entity.return_value = tl.InputPeerUser(17, 0)
    client.get_messages.return_value = row(53)
    with pytest.raises(rpc.Internal):
        asyncio.run(send(client, dto.MessagesSendParams(account_id="a", chat_id="17", text="x", client_id="key")))


def test_service_events_forward_headers_and_sparse_metadata():
    header = tl.MessageReplyHeader(reply_to_msg_id=4, quote_text="Row", quote_entities=[tl.MessageEntityBold(0, 3)], quote_offset=0)
    service = tl.MessageService(id=8, peer_id=tl.PeerChannel(9), date=NOW, from_id=tl.PeerUser(17),
                                action=tl.MessageActionPinMessage(), reply_to=header)
    mapped = message(service)
    assert mapped.action.kind == "pinned" and mapped.action.message_id == "4"
    assert mapped.action.actor_id == "17"
    assert mapped.reply_to.quote_offset == 0 and mapped.reply_to.quote_entities[0].type == "bold"
    service.action = tl.MessageActionTopicCreate("Topic", 0)
    mapped = message(service)
    assert mapped.topic_id == "8" and mapped.action.title == "Topic"
    service.action = tl.MessageActionCustomAction("Sample custom event")
    assert message(service).action.text == "Sample custom event"
    forwarded = row(8, fwd_from=tl.MessageFwdHeader(NOW, from_id=tl.PeerChannel(9), channel_post=4, post_author="Author"),
                    pinned=True, silent=True, via_bot_id=21, effect=25, ttl_period=60)
    mapped = message(forwarded)
    assert (mapped.forward_from.chat_id, mapped.forward_from.message_id, mapped.forward_from.signature) == ("-1000000000009", "4", "Author")
    assert mapped.is_pinned and mapped.silent and mapped.via_bot_id == "21" and mapped.effect_id == "25" and mapped.ttl_seconds == 60
