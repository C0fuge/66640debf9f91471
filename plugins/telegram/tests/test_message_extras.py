"""Seen/translation source ownership, real pinned codecs and SDK stdio wire."""
import asyncio
from dataclasses import replace
from datetime import timedelta
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.wire import to_wire
from telethon import errors as tg, functions, types as tl

from message_extras_native import Native, NOW
from telegram_plugin import message_extras as reads
from telegram_plugin.plugin import TelegramPlugin
from test_wire import core, start

GROUP, POST = "-1000000000008", "-1000000000009"


def fixture():
    native = Native()
    client = AsyncMock(side_effect=native.__call__)
    client.get_input_entity.side_effect = native.entity
    client.get_me.side_effect = native.get_me
    client.session = SimpleNamespace(close=lambda: None)
    owner = SimpleNamespace(id="a", running=True, state="connected", data={"client": client})
    plugin = TelegramPlugin()
    plugin.capabilities = {**plugin.capabilities}
    plugin.accounts["a"] = owner
    return plugin, owner, client, native


def seen(chat=GROUP, mid="30", **changes):
    return replace(dto.ChatMessageParams(account_id="a", chat_id=chat, message_id=mid), **changes)


def translation(chat=GROUP, mid="30", **changes):
    return replace(dto.MessagesTranslateParams(account_id="a", chat_id=chat, message_id=mid, to_language="ru"), **changes)


def forbidden_requests(native):
    return [request for request in native.calls if any(name in type(request).__name__ for name in
        ("ReadHistory", "ReadMessageContents", "ReadDiscussion", "Received", "Send", "Toggle", "Transcribe", "Compose", "SetGlobalPrivacy"))]


def test_original_voice_transcription_observes_matching_update_without_second_transcription():
    async def run():
        plugin, owner, client, native = fixture()
        voice = tl.Document(50, 60, b"fixture", NOW, "audio/ogg", 100, 2,
                            [tl.DocumentAttributeAudio(5, voice=True)])
        native.rows[30].media = tl.MessageMediaDocument(voice=True, document=voice)
        initial = await plugin.transcribe_message(owner, seen())
        assert to_wire(initial) == {"text": "Starting…", "pending": True}
        reads.transcription_update(owner, client, tl.UpdateTranscribedAudio(tl.PeerChannel(8), 30, 78, "Wrong"))
        assert to_wire(await plugin.transcribe_message(owner, seen())) == to_wire(initial)
        reads.transcription_update(owner, client, tl.UpdateTranscribedAudio(tl.PeerChannel(8), 30, 77, "Final"))
        assert to_wire(await plugin.transcribe_message(owner, seen())) == {"text": "Final", "pending": False}
        assert sum(isinstance(req, functions.messages.TranscribeAudioRequest) for req in native.calls) == 1
        native.rows[30].media = None
        with pytest.raises(rpc.NotSupported):
            await plugin.transcribe_message(owner, seen())
    asyncio.run(asyncio.wait_for(run(), 5))


def test_original_inline_callback_forwards_only_fresh_passwordless_button():
    async def run():
        plugin, owner, _, native = fixture()
        native.rows[30].reply_markup = tl.ReplyInlineMarkup([tl.KeyboardInlineButtonRow([
            tl.KeyboardInlineButton("Run", tl.InlineButtonTypeCallback(b"original")),
            tl.KeyboardInlineButton("Password", tl.InlineButtonTypeCallback(b"private", requires_password=True)),
        ])])
        mapped = reads.inline_buttons(native.rows[30])[0]
        params = dto.BotsPressButtonParams(account_id="a", chat_id=GROUP, message_id="30", button=mapped[0], row=0, column=0)
        assert to_wire(await plugin.press_button(owner, params)) == {"text": "Accepted", "url": "https://example.invalid/result"}
        request = next(req for req in native.calls if isinstance(req, functions.messages.GetBotCallbackAnswerRequest))
        assert request.msg_id == 30 and request.data == b"original" and request.password is None
        for rejected in (replace(params, button=replace(params.button, data="ZGlmZmVyZW50")),
                         replace(params, column=1, button=mapped[1])):
            with pytest.raises(rpc.InvalidParams):
                await plugin.press_button(owner, rejected)
        assert sum(isinstance(req, functions.messages.GetBotCallbackAnswerRequest) for req in native.calls) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("chat,mid", [("-7", "20"), (GROUP, "30")])
def test_seen_groups_return_exact_ids_unknown_date_and_no_names_totals_or_receipts(chat, mid):
    async def run():
        plugin, owner, _, native = fixture()
        result = to_wire(await plugin.message_readers(owner, seen(chat, mid)))
        assert result == {"users": [{"user_id": "9007199254740993", "at": "2025-01-01T00:01:40.000Z"}, {"user_id": "18"}]}
        actual = next(req for req in native.calls if isinstance(req, functions.messages.GetMessageReadParticipantsRequest))
        assert actual.CONSTRUCTOR_ID == 0x31c1c44f and actual.msg_id == int(mid)
        assert native.calls[0].CONSTRUCTOR_ID == (0x63c66506 if chat == "-7" else 0xad8c9a23)
        assert sum(isinstance(req, (functions.messages.GetMessagesRequest, functions.channels.GetMessagesRequest)) for req in native.calls) == 2
        assert not forbidden_requests(native) and owner.data["message_extras_pool"]["active"] == 0
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("point", ["initial-self", "lookup", "source", "full-peer", "reply", "post-source", "final-self", "account", "client", "caps", "run", "running", "me"])
@pytest.mark.parametrize("method", ["messages.seen_by", "messages.translate"])
def test_original_account_client_run_caps_and_self_are_checked_after_each_real_await(point, method):
    async def run():
        plugin, owner, client, native = fixture()
        me_calls, source_calls = 0, 0
        async def me(**kw):
            nonlocal me_calls
            me_calls += 1
            if (point == "initial-self" and me_calls == 1) or (point == "final-self" and me_calls == 2): reads.invalidate(owner)
            return await native.get_me(**kw)
        client.get_me.side_effect = me
        if point == "lookup":
            async def lookup(peer):
                reads.invalidate(owner)
                return await native.entity(peer)
            client.get_input_entity.side_effect = lookup
        async def change(request, result):
            nonlocal source_calls
            if isinstance(request, functions.channels.GetMessagesRequest):
                source_calls += 1
                if point == "source" or point == "post-source" and source_calls == 2: reads.invalidate(owner)
            if point == "full-peer" and isinstance(request, functions.channels.GetFullChannelRequest): reads.invalidate(owner)
            if isinstance(request, (functions.messages.GetMessageReadParticipantsRequest, functions.messages.TranslateTextRequest)):
                if point == "reply": reads.invalidate(owner)
                elif point == "account": plugin.accounts["a"] = SimpleNamespace(id="a")
                elif point == "client": owner.data["client"] = AsyncMock()
                elif point == "caps": plugin.capabilities = {**plugin.capabilities}
                elif point == "run": reads.invalidate(owner); owner.data["message_extras_ready"] = True
                elif point == "running": owner.running = False
                elif point == "me": native.me = 101
            return result
        native.hook = change
        if method == "messages.translate" and point == "full-peer":
            # Translation does not issue a speculative full-profile/group read.
            assert (await plugin.translate_message(owner, translation())).text
            assert not any(isinstance(req, functions.channels.GetFullChannelRequest) for req in native.calls)
        else:
            with pytest.raises(rpc.PluginError) as caught:
                await reads.invoke(plugin, owner, client, seen() if method == "messages.seen_by" else translation(), method)
            assert not caught.value.data.get("outcome")
        assert owner.data["message_extras_pool"]["active"] == 0
    asyncio.run(asyncio.wait_for(run(), 5))


def test_four_actual_mixed_reads_hold_admission_after_caller_cancel_and_lost_drain_waiter():
    async def run():
        plugin, owner, _, native = fixture()
        entered, cancelled, release = asyncio.Queue(), asyncio.Queue(), asyncio.Event()
        async def hold(request, result):
            if isinstance(request, (functions.messages.GetMessageReadParticipantsRequest, functions.messages.TranslateTextRequest)):
                await entered.put(None)
                try: await release.wait()
                except asyncio.CancelledError:
                    await cancelled.put(None)
                    await release.wait()  # Actual peer ignores the first native cancellation.
            return result
        native.hook = hold
        callers = [asyncio.create_task(plugin.message_readers(owner, seen())) for _ in range(2)]
        callers += [asyncio.create_task(plugin.translate_message(owner, translation())) for _ in range(2)]
        try:
            for _ in range(4): await entered.get()
            for caller in callers:
                caller.cancel()
                with pytest.raises(rpc.Cancelled): await caller
            pool = owner.data["message_extras_pool"]
            assert pool["active"] == 4
            before = len(native.calls)
            for method, p in [("messages.seen_by", seen()), ("messages.translate", translation())]:
                with pytest.raises(rpc.Unavailable): await reads.invoke(plugin, owner, owner.data["client"], p, method)
            assert len(native.calls) == before
            for actual in tuple(pool["tasks"]): actual.cancel()
            for _ in range(4): await cancelled.get()
            reads.invalidate(owner)
            draining = asyncio.create_task(reads.drain(owner))
            await asyncio.sleep(0)
            draining.cancel()
            with pytest.raises(asyncio.CancelledError): await draining
            assert pool["active"] == 4
        finally:
            release.set()
            await reads.drain(owner)
        assert pool["active"] == 0 and not forbidden_requests(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("method", ["messages.seen_by", "messages.translate"])
def test_actual_stop_waits_for_original_native_settlement_then_new_run_cannot_adopt_old_reply(method):
    async def run():
        plugin, owner, client, native = fixture()
        entered, released, disconnected = asyncio.Event(), asyncio.Event(), asyncio.Event()
        async def hold(request, result):
            if isinstance(request, (functions.messages.GetMessageReadParticipantsRequest, functions.messages.TranslateTextRequest)):
                entered.set()
                await released.wait()
            return result
        async def disconnect(): disconnected.set()
        client.disconnect.side_effect = disconnect
        native.hook = hold
        caller = asyncio.create_task(reads.invoke(plugin, owner, client, seen() if method == "messages.seen_by" else translation(), method))
        stopping = None
        try:
            await entered.wait()
            stopping = asyncio.create_task(plugin.on_account_stop(owner))
            await disconnected.wait()
            assert owner.data["message_extras_pool"]["active"] == 1 and not stopping.done()
            # Merely rearming ready does not restore an invalidated work marker.
            owner.data["message_extras_ready"] = True
        finally:
            released.set()
            if stopping is not None: await stopping
        with pytest.raises(rpc.PluginError): await caller
        assert owner.data["message_extras_pool"]["active"] == 0
        native.hook = None
        assert await reads.invoke(plugin, owner, client, seen() if method == "messages.seen_by" else translation(), method)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("method", ["messages.seen_by", "messages.translate"])
def test_actual_deadline_cancel_does_not_release_native_slot_or_accept_late_success(monkeypatch, method):
    async def run():
        plugin, owner, client, native = fixture()
        cancelled, release = asyncio.Event(), asyncio.Event()
        async def hold(request, result):
            if isinstance(request, (functions.messages.GetMessageReadParticipantsRequest, functions.messages.TranslateTextRequest)):
                try: await asyncio.Future()
                except asyncio.CancelledError: cancelled.set(); await release.wait()
            return result
        native.hook = hold
        monkeypatch.setitem(METHODS, method, replace(METHODS[method], timeout_seconds=0.02))
        caller = asyncio.create_task(reads.invoke(plugin, owner, client, seen() if method == "messages.seen_by" else translation(), method))
        try:
            await cancelled.wait()
            assert owner.data["message_extras_pool"]["active"] == 1 and not caller.done()
        finally:
            release.set()
        with pytest.raises(rpc.RpcTimeout) as caught: await caller
        assert not caught.value.data.get("outcome") and owner.data["message_extras_pool"]["active"] == 0
        assert sum(isinstance(req, (functions.messages.GetMessageReadParticipantsRequest, functions.messages.TranslateTextRequest)) for req in native.calls) == 1
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("sender", ["self", "absent"])
def test_private_outgoing_read_uses_only_actual_recipient_and_existing_privacy(sender):
    async def run():
        plugin, owner, _, native = fixture()
        if sender == "absent": native.rows[10].from_id = None
        result = to_wire(await plugin.message_readers(owner, seen("17", "10")))
        assert result == {"users": [{"user_id": "17", "at": "2025-01-01T00:01:40.000Z"}]}
        request = next(req for req in native.calls if isinstance(req, functions.messages.GetOutboxReadDateRequest))
        assert request.CONSTRUCTOR_ID == 0x8c4bfe5d and request.peer.user_id == 17 and request.msg_id == 10
        native.private_date = None  # Actual TL zero roundtrip, not invented now/epoch display.
        assert to_wire(await plugin.message_readers(owner, seen("17", "10"))) == {"users": [{"user_id": "17"}]}
        assert not forbidden_requests(native)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("change", ["incoming", "foreign-sender", "channel-sender", "chat-sender", "wrong-peer", "empty", "service", "saved", "quick", "broadcast", "monoforum", "hidden", "foreign-full", "bot", "self", "min", "private-dates"])
def test_ineligible_native_scope_never_dispatches_read_participant_or_private_date(change):
    async def run():
        plugin, owner, _, native = fixture()
        p = seen("17", "10") if change in ("bot", "self", "min", "private-dates") else seen(POST, "40") if change == "broadcast" else seen()
        mid = int(p.message_id)
        if change == "incoming": native.rows[mid].out = False
        if change == "foreign-sender": native.rows[mid].from_id = tl.PeerUser(17)
        if change == "channel-sender": native.rows[mid].from_id = tl.PeerChannel(8)
        if change == "chat-sender": native.rows[mid].from_id = tl.PeerChat(7)
        if change == "wrong-peer": native.rows[mid].peer_id = tl.PeerChannel(9)
        if change == "empty": native.rows[mid] = tl.MessageEmpty(mid, peer_id=None)
        if change == "service": native.rows[mid] = tl.MessageService(mid, tl.PeerChannel(8), NOW, action=tl.MessageActionEmpty(), out=True)
        if change == "saved": native.rows[mid].saved_peer_id = tl.PeerUser(18)
        if change == "quick": native.rows[mid].quick_reply_shortcut_id = 1
        if change == "self": native.me = 17; native.rows[mid].from_id = tl.PeerUser(17)
        async def alter(request, result):
            if isinstance(request, functions.channels.GetFullChannelRequest):
                if change == "monoforum": result.chats[0].monoforum = True
                if change == "hidden": result.full_chat.participants_hidden = True
                if change == "foreign-full": result.full_chat.id = 9
            if isinstance(request, functions.users.GetFullUserRequest):
                if change == "bot": result.users[0].bot = True
                if change == "min": result.users[0].min = True
                if change == "private-dates": result.full_user.read_dates_private = True
            return result
        native.hook = alter
        with pytest.raises(rpc.PluginError): await plugin.message_readers(owner, p)
        assert not any(isinstance(req, (functions.messages.GetMessageReadParticipantsRequest, functions.messages.GetOutboxReadDateRequest)) for req in native.calls)
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("error", [lambda: tg.MsgTooOldError(None), lambda: tg.ChatTooBigError(None),
    lambda: tg.UserPrivacyRestrictedError(None), lambda: tg.BadRequestError(None, "MESSAGE_NOT_READ_YET")])
def test_server_age_size_privacy_and_not_read_refusal_never_becomes_an_empty_success(error):
    async def run():
        plugin, owner, _, native = fixture()
        async def denied(request, result):
            if isinstance(request, (functions.messages.GetMessageReadParticipantsRequest, functions.messages.GetOutboxReadDateRequest)):
                raise error()
            return result
        native.hook = denied
        for p in (seen(), seen("17", "10")):
            with pytest.raises(rpc.PluginError) as caught: await plugin.message_readers(owner, p)
            assert not caught.value.data.get("outcome")
        assert not forbidden_requests(native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_genuine_empty_readers_is_success_but_bad_ids_dates_and_duplicate_lists_fail_whole():
    async def run():
        plugin, owner, _, native = fixture()
        native.readers = []
        assert to_wire(await plugin.message_readers(owner, seen())) == {"users": []}
        for rows in [[tl.ReadParticipantDate(18, NOW)] * 2, [tl.ReadParticipantDate(0, NOW)],
                     [tl.ReadParticipantDate(-1, NOW)], [tl.ReadParticipantDate(18, NOW)] * 4097]:
            native.readers = rows
            with pytest.raises(rpc.PluginError): await plugin.message_readers(owner, seen())
        async def bad_date(request, result):
            if isinstance(request, functions.messages.GetMessageReadParticipantsRequest): return [tl.ReadParticipantDate(18, NOW.replace(tzinfo=None))]
            return result
        native.hook = bad_date
        with pytest.raises(rpc.Internal): await plugin.message_readers(owner, seen())
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("chat,mid", [("17", "10"), ("-7", "20"), (GROUP, "30"), (POST, "40")])
def test_translation_addresses_one_real_message_and_preserves_literal_utf16_result(chat, mid):
    async def run():
        plugin, owner, _, native = fixture()
        native.rows[int(mid)].out = False  # Reading translations does not need own-author authority.
        result = to_wire(await plugin.translate_message(owner, translation(chat, mid)))
        assert result["text"] == "😀 <translated> & literal" and "from_language" not in result
        assert result["entities"] == [{"type": "bold", "offset": 0, "length": 2},
            {"type": "text_url", "offset": 3, "length": 12, "url": "https://example.invalid/literal"}]
        actual = next(req for req in native.calls if isinstance(req, functions.messages.TranslateTextRequest))
        assert actual.CONSTRUCTOR_ID == 0xa5eec345 and actual.id == [int(mid)] and actual.to_lang == "ru"
        assert actual.text is actual.tone is None and not forbidden_requests(native)
        assert sum(isinstance(req, (functions.messages.GetMessagesRequest, functions.channels.GetMessagesRequest)) for req in native.calls) == 2
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("language", ["ru-RU", "en_US", "RU", "eng", "中文", " r", "en\x00", "x" * 100000])
def test_unsupported_language_tags_are_never_coerced_or_sent_to_any_native_rpc(language):
    async def run():
        plugin, owner, client, native = fixture()
        with pytest.raises(rpc.NotSupported): await plugin.translate_message(owner, translation(to_language=language))
        assert not native.calls and client.get_me.call_count == client.get_input_entity.call_count == 0
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("change", ["none", "empty-vector", "many", "wrong-type", "surrogate", "beyond", "negative", "unknown-entity", "bad-link", "many-entities", "too-large", "plain", "empty-text"])
def test_translation_entire_observation_is_strict_without_text_or_style_fallback(change):
    async def run():
        plugin, owner, _, native = fixture()
        if change == "none": native.translated = tl.messages.MessagesNotModified(1)
        elif change == "empty-vector": native.translated.result = []
        elif change == "many": native.translated.result *= 2
        elif change == "wrong-type": native.translated.result = [tl.TextEmpty()]  # Real unexpected constructor.
        elif change == "surrogate": native.translated.result[0].entities[0].offset = 1
        elif change == "beyond": native.translated.result[0].entities[0].length = 999
        elif change == "negative": native.translated.result[0].entities[0].offset = -1
        elif change == "unknown-entity": native.translated.result[0].entities = [tl.MessageEntityUnknown(0, 1)]
        elif change == "bad-link": native.translated.result[0].entities[1].url = "x" * 4097
        elif change == "many-entities": native.translated.result[0].entities *= 513
        elif change == "too-large": native.translated.result[0].text = "x" * (reads.TEXT_BYTES + 1)
        elif change == "plain": native.translated.result[0].entities = []
        elif change == "empty-text": native.translated.result = [tl.TextWithEntities("", [])]
        if change in ("plain", "empty-text"):
            value = to_wire(await plugin.translate_message(owner, translation()))
            assert value["entities"] == [] and value["text"] == ("" if change == "empty-text" else "😀 <translated> & literal")
        else:
            with pytest.raises(rpc.PluginError): await plugin.translate_message(owner, translation())
        assert not forbidden_requests(native) and owner.data["message_extras_pool"]["active"] == 0
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("change", ["source-bytes", "source-entity", "result-bytes", "auxiliary"])
def test_actual_source_and_result_budgets_refuse_whole_before_unbounded_projection(change):
    async def run():
        plugin, owner, _, native = fixture()
        if change == "source-bytes": native.rows[30].message = "😀" * (reads.TEXT_BYTES // 4 + 1)
        if change == "source-entity": native.rows[30].entities = [tl.MessageEntityUnknown(0, 2)]
        if change == "result-bytes": native.translated.result[0].entities = [tl.MessageEntityTextUrl(0, 2, "x" * 4096)] * reads.MAX_ENTITIES
        async def excessive(request, result):
            if change == "auxiliary" and isinstance(request, functions.channels.GetFullChannelRequest): result.users *= 1025
            return result
        native.hook = excessive
        with pytest.raises(rpc.PluginError):
            if change == "auxiliary": await plugin.message_readers(owner, seen())
            else: await plugin.translate_message(owner, translation())
        if change in ("source-bytes", "source-entity"):
            assert not any(isinstance(req, functions.messages.TranslateTextRequest) for req in native.calls)
        assert owner.data["message_extras_pool"]["active"] == 0
    asyncio.run(asyncio.wait_for(run(), 5))


def test_foreign_account_or_noncanonical_native_target_ids_fail_before_any_read():
    async def run():
        plugin, owner, client, native = fixture()
        for p in (seen(account_id="other"), seen(mid="01"), seen(mid="0"), seen(mid="2147483648"), seen(chat="local:chat")):
            with pytest.raises(rpc.InvalidParams): await plugin.message_readers(owner, p)
        assert not native.calls and client.get_me.call_count == client.get_input_entity.call_count == 0
    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("change", ["date", "sender", "topic", "text", "entities", "deleted", "peer"])
@pytest.mark.parametrize("method", ["messages.seen_by", "messages.translate"])
def test_final_addressed_source_refuses_replacement_or_newer_translated_content(change, method):
    async def run():
        plugin, owner, client, native = fixture()
        async def alter(request, result):
            if isinstance(request, (functions.messages.GetMessageReadParticipantsRequest, functions.messages.TranslateTextRequest)):
                row = native.rows[30]
                if change == "date": row.date += timedelta(seconds=1)
                elif change == "sender": row.from_id = tl.PeerUser(17)
                elif change == "topic": row.reply_to = tl.MessageReplyHeader(reply_to_msg_id=29, forum_topic=True)
                elif change == "text": row.message = "New canonical text"
                elif change == "entities": row.entities = []
                elif change == "deleted": native.rows[30] = tl.MessageEmpty(30, peer_id=None)
                elif change == "peer": row.peer_id = tl.PeerChannel(9)
            return result
        native.hook = alter
        if method == "messages.seen_by" and change in ("text", "entities"):
            assert (await reads.invoke(plugin, owner, client, seen(), method)).users
        else:
            with pytest.raises(rpc.PluginError): await reads.invoke(plugin, owner, client, seen() if method == "messages.seen_by" else translation(), method)
        assert not forbidden_requests(native)
    asyncio.run(asyncio.wait_for(run(), 5))


def test_actual_sdk_ndjson_schema_wire_exact_readers_and_literal_translations_without_events(core):
    capabilities = core.initialize()["capabilities"]
    assert capabilities["seen_by"] is capabilities["translate"] is True
    start(core, mode=80)
    before = len(core.all_events)
    for chat, mid in [("17", "10"), ("-7", "20"), (GROUP, "30")]:
        result = core.call("messages.seen_by", {"account_id": "a", "chat_id": chat, "message_id": mid})
        assert result["users"][0]["user_id"] == ("17" if chat == "17" else "9007199254740993")
        assert all("name" not in row for row in result["users"])
    for chat, mid in [("17", "10"), ("-7", "20"), (GROUP, "30"), (POST, "40")]:
        result = core.call("messages.translate", {"account_id": "a", "chat_id": chat, "message_id": mid, "to_language": "ru"})
        assert result["text"] == "😀 <translated> & literal" and "from_language" not in result
        assert result["entities"][0] == {"type": "bold", "offset": 0, "length": 2}
    assert len(core.all_events) == before  # No read receipt, cache ingestion or hidden mutation.
    assert core.error("messages.seen_by", {"account_id": "a", "chat_id": "17", "message_id": "20"})["data"]["code"] == "NOT_FOUND"
    for language in ("ru-RU", "RU", "eng"):
        assert core.error("messages.translate", {"account_id": "a", "chat_id": GROUP, "message_id": "30", "to_language": language})["data"]["code"] == "NOT_SUPPORTED"
    assert core.shutdown() == 0


def test_actual_sdk_genuine_empty_reader_list_and_nonpremium_plain_entities_are_preserved(core):
    start(core, mode=81)
    params = {"account_id": "a", "chat_id": GROUP, "message_id": "30"}
    assert core.call("messages.seen_by", params) == {"users": []}
    value = core.call("messages.translate", {**params, "to_language": "en"})
    assert value == {"text": "😀 <translated> & literal", "entities": []}
    assert core.shutdown() == 0


@pytest.mark.parametrize("mode,method,chat,mid", [(82, "messages.seen_by", GROUP, "30"),
    (83, "messages.seen_by", GROUP, "30"), (84, "messages.seen_by", "17", "10"),
    (85, "messages.translate", GROUP, "30"), (86, "messages.translate", GROUP, "30"),
    (88, "messages.translate", GROUP, "30"), (89, "messages.seen_by", GROUP, "30")])
def test_actual_sdk_refuses_foreign_private_malformed_or_changed_results_without_payload_leaks(core, mode, method, chat, mid):
    start(core, mode=mode)
    params = {"account_id": "a", "chat_id": chat, "message_id": mid}
    if method == "messages.translate": params["to_language"] = "ru"
    result = core.error(method, params)
    assert result["data"]["code"] in ("NOT_FOUND", "INTERNAL", "FORBIDDEN", "NOT_SUPPORTED", "INVALID_PARAMS", "UNAVAILABLE")
    assert not result["data"].get("outcome") and not result["data"].get("retry_safe")
    for private in ("<source>", "<translated>", "access_hash", "QUOTA_EXCEEDED", "New canonical"):
        assert private not in str(result)
    assert core.shutdown() == 0


@pytest.mark.parametrize("core", ["without-message-extras"], indirect=True)
def test_both_actual_sdk_methods_require_their_frozen_capabilities(core):
    start(core, mode=80)
    params = {"account_id": "a", "chat_id": GROUP, "message_id": "30"}
    assert core.error("messages.seen_by", params)["data"]["code"] == "NOT_SUPPORTED"
    assert core.error("messages.translate", {**params, "to_language": "ru"})["data"]["code"] == "NOT_SUPPORTED"
    assert core.shutdown() == 0
