"""Locked MessageBox socket/difference provenance without network or sessions."""
import asyncio
import logging
from datetime import UTC, datetime
from types import SimpleNamespace

from telethon import types as tl
from telethon._updates.entitycache import EntityCache
from telethon._updates.messagebox import MessageBox, ENTRY_ACCOUNT
from telethon._updates.session import SessionState, ChannelState
from telegram_plugin import live_updates

NOW = datetime(2026, 1, 1, tzinfo=UTC)


def box():
    original = MessageBox(logging.getLogger("synthetic-messagebox"))
    original.load(SessionState(1, 1, False, 1, 0, int(NOW.timestamp()), 0, None), [ChannelState(8, 1)])
    return live_updates.NotificationMessageBox(original), EntityCache()


def test_real_messagebox_distinguishes_socket_account_and_channel_differences():
    async def run():
        owner = SimpleNamespace(state="connected", data={})
        live_updates.activate(owner)
        updates, cache = box()
        direct = tl.UpdateMessageReactions(tl.PeerUser(2), 1, tl.MessageReactions([]))
        result = []
        updates.process_updates(tl.UpdateShort(direct, NOW), cache, result)
        assert result == [direct]
        assert live_updates.observation(owner, direct) is not None
        updates.try_begin_get_diff(ENTRY_ACCOUNT, "synthetic catch-up")
        recovered = tl.UpdateMessageReactions(tl.PeerUser(2), 1, tl.MessageReactions([]))
        message = tl.Message(2, tl.PeerUser(2), NOW, "Synthetic")
        diff = tl.updates.Difference([message], [], [recovered], [], [], tl.updates.State(2, 0, NOW, 0, 0))
        result, _, _ = updates.apply_difference(diff, cache)
        assert recovered in result and any(isinstance(item, tl.UpdateNewMessage) for item in result)
        assert all(live_updates.observation(owner, item) is None for item in result)
        updates.try_begin_get_diff(8, "synthetic channel catch-up")
        recovered_channel = tl.UpdateMessageReactions(tl.PeerChannel(8), 3, tl.MessageReactions([]))
        channel_message = tl.Message(3, tl.PeerChannel(8), NOW, "Synthetic")
        diff = tl.updates.ChannelDifference(2, [channel_message], [recovered_channel], [], [], final=True)
        request = SimpleNamespace(channel=SimpleNamespace(channel_id=8))
        result, _, _ = updates.apply_channel_difference(request, diff, cache)
        assert recovered_channel in result and any(isinstance(item, tl.UpdateNewChannelMessage) for item in result)
        assert all(live_updates.observation(owner, item) is None for item in result)
        # Pausing and reactivating a connection cannot resurrect a captured hint.
        original = live_updates.observation(owner, direct)
        live_updates.pause(owner)
        live_updates.activate(owner)
        assert not live_updates.is_current(owner, original)
    asyncio.run(run())


def test_recovered_gap_keeps_historical_tag_when_socket_processing_later_flushes_it():
    async def run():
        updates, cache = box()
        updates.try_begin_get_diff(ENTRY_ACCOUNT, "synthetic catch-up")
        recovered = tl.UpdateNewChannelMessage(tl.Message(3, tl.PeerChannel(8), NOW, "Synthetic"), 3, 1)
        diff = tl.updates.Difference([], [], [recovered], [], [], tl.updates.State(2, 0, NOW, 0, 0))
        updates.apply_difference(diff, cache)
        assert 8 in updates.possible_gaps
        direct = tl.UpdateNewChannelMessage(tl.Message(2, tl.PeerChannel(8), NOW, "Synthetic"), 2, 1)
        result = []
        updates.process_updates(tl.UpdateShort(direct, NOW), cache, result)
        assert recovered in result and direct in result
        owner = SimpleNamespace(state="connected", data={})
        live_updates.activate(owner)
        assert live_updates.observation(owner, direct) is not None
        assert live_updates.observation(owner, recovered) is None
    asyncio.run(run())


def test_unknown_telethon_version_preserves_ingestion_without_live_authority(monkeypatch):
    async def run():
        updates, _ = box()
        original = updates._original
        client = SimpleNamespace(_message_box=original)
        monkeypatch.setattr(live_updates, "__version__", "unknown")
        live_updates.install(client)
        assert client._message_box is original
        owner = SimpleNamespace(state="connected", data={})
        live_updates.activate(owner)
        unmarked = tl.UpdateMessageReactions(tl.PeerUser(2), 1, tl.MessageReactions([]))
        assert live_updates.observation(owner, unmarked) is None
    asyncio.run(run())


def test_typing_uses_original_socket_scope_and_never_adopts_another_ready_interval(monkeypatch):
    from datetime import timedelta
    from unittest.mock import AsyncMock

    from telethon import events
    from telegram_plugin import sync

    class Clock(datetime):
        observed = NOW

        @classmethod
        def now(cls, tz=None):
            return cls.observed

    monkeypatch.setattr(live_updates, "datetime", Clock)

    async def run():
        updates, cache = box()
        attached = {}
        client = SimpleNamespace(
            _message_box=updates, is_connected=lambda: True,
            add_event_handler=lambda handler, event: attached.update({type(event): handler}),
        )
        owner = SimpleNamespace(
            id="fixture", running=True, state="connected",
            data={"client": client, "chat_settings_self_key": (1, 0)},
            plugin=SimpleNamespace(accounts={}), presence=AsyncMock(),
        )
        owner.plugin.accounts[owner.id] = owner
        live_updates.activate(owner)
        sync.bind_updates(owner, client)

        def observed(update):
            result = []
            updates.process_updates(tl.UpdateShort(update, NOW), cache, result)
            assert result == [update]
            return update

        async def receive(update):
            await attached[events.Raw](observed(update))

        cases = [
            (tl.UpdateUserTyping(17, tl.SendMessageTypingAction()), ("17", "17", None, "typing")),
            (tl.UpdateUserTyping(17, tl.SendMessageCancelAction(), 6), ("17", "17", "6", "cancel")),
            (tl.UpdateChatUserTyping(8, tl.PeerUser(17), tl.SendMessageRecordAudioAction()),
             ("17", "-8", None, "recording_voice")),
            (tl.UpdateChannelUserTyping(8, tl.PeerUser(17), tl.SendMessageRecordRoundAction(), 13),
             ("17", "-1000000000008", "13", "recording_video")),
            (tl.UpdateChannelUserTyping(8, tl.PeerUser(17), tl.SendMessageUploadPhotoAction(20), 13),
             ("17", "-1000000000008", "13", "uploading")),
            (tl.UpdateChannelUserTyping(8, tl.PeerUser(17), tl.SendMessageChooseStickerAction(), 13),
             ("17", "-1000000000008", "13", "choosing_sticker")),
            (tl.UpdateChatUserTyping(8, tl.PeerUser(17), tl.SendMessageGamePlayAction()),
             ("17", "-8", None, "playing")),
            (tl.UpdateChatUserTyping(8, tl.PeerUser(17), tl.SpeakingInGroupCallAction()),
             ("17", "-8", None, "speaking")),
        ]
        for update, (sender, chat, topic, action) in cases:
            await receive(update)
            owner.presence.assert_awaited_with(
                sender, chat_id=chat, topic_id=topic, action=action, expires_at=NOW + timedelta(seconds=6), live=True
            )
        owner.presence.reset_mock()
        for update in [
            tl.UpdateUserTyping(1, tl.SendMessageTypingAction()),
            tl.UpdateUserTyping(True, tl.SendMessageTypingAction()),
            tl.UpdateUserTyping(17, tl.SendMessageTypingAction(), -1),
            tl.UpdateUserTyping(17, tl.SendMessageChooseContactAction()),
            tl.UpdateChatUserTyping(-8, tl.PeerUser(17), tl.SendMessageTypingAction()),
            tl.UpdateChannelUserTyping(8, tl.PeerChannel(17), tl.SendMessageTypingAction()),
            tl.UpdateChannelUserTyping(8, tl.PeerUser(17), tl.SendMessageUploadPhotoAction(-1)),
        ]:
            await receive(update)
        unsourced = tl.UpdateUserTyping(17, tl.SendMessageTypingAction())
        await attached[events.Raw](unsourced)
        rejected = observed(tl.UpdateUserTyping(17, tl.SendMessageTypingAction()))
        live_updates.pause(owner)
        live_updates.activate(owner)
        await attached[events.Raw](rejected)
        expired = observed(tl.UpdateUserTyping(17, tl.SendMessageTypingAction()))
        Clock.observed = NOW + timedelta(seconds=7)
        await attached[events.Raw](expired)
        Clock.observed = NOW
        client.is_connected = lambda: False
        await receive(tl.UpdateUserTyping(17, tl.SendMessageTypingAction()))
        client.is_connected = lambda: True
        owner.data["sign_out_retiring"] = object()
        retired = observed(tl.UpdateUserTyping(17, tl.SendMessageTypingAction()))
        owner.data.pop("sign_out_retiring")
        await attached[events.Raw](retired)
        owner.plugin.accounts[owner.id] = object()
        await receive(tl.UpdateUserTyping(17, tl.SendMessageTypingAction()))
        owner.presence.assert_not_awaited()

    asyncio.run(run())


def test_native_tracking_updates_keep_their_socket_epoch_and_explicit_empty_status():
    from unittest.mock import AsyncMock

    from telethon import events
    from telegram_plugin import sync

    async def run():
        updates, cache = box()
        attached = {}
        client = SimpleNamespace(
            _message_box=updates, is_connected=lambda: True,
            add_event_handler=lambda handler, event: attached.update({type(event): handler}),
        )
        owner = SimpleNamespace(
            id="fixture", running=True, state="connected", data={"client": client},
            plugin=SimpleNamespace(accounts={}), presence=AsyncMock(),
            read_outbox=AsyncMock(), message_edited=AsyncMock(),
        )
        owner.plugin.accounts[owner.id] = owner
        sync.bind_updates(owner, client)

        def capture(update):
            result = []
            updates.process_updates(tl.UpdateShort(update, NOW), cache, result)
            assert result == [update]
            return update

        def edit(pts):
            message = tl.Message(3, tl.PeerUser(17), NOW, "Synthetic edit", edit_date=NOW)
            return tl.UpdateEditMessage(message, pts, 1)

        async def receive_edit(update):
            await attached[events.MessageEdited](SimpleNamespace(message=update.message, original_update=update))

        early = capture(tl.UpdateUserStatus(17, tl.UserStatusEmpty()))
        live_updates.activate(owner)
        old_status = capture(tl.UpdateUserStatus(17, tl.UserStatusOffline(NOW)))
        old_read = capture(tl.UpdateReadHistoryOutbox(tl.PeerUser(17), 3, 2, 1))
        old_edit = capture(edit(3))
        live_updates.pause(owner)
        live_updates.activate(owner)
        await attached[events.Raw](early)
        await attached[events.Raw](old_status)
        await attached[events.Raw](old_read)
        await receive_edit(old_edit)
        owner.presence.assert_not_awaited()
        owner.read_outbox.assert_awaited_once_with("17", "3", topic_id=None, live=False)
        assert owner.message_edited.await_args.kwargs["live"] is False

        status = capture(tl.UpdateUserStatus(17, tl.UserStatusEmpty()))
        await attached[events.Raw](status)
        assert owner.presence.await_args.args == ("17",)
        assert owner.presence.await_args.kwargs["live"] is True
        online = owner.presence.await_args.kwargs["online"]
        assert online.state == "hidden" and online.last_seen_at is None and online.until is None
        await attached[events.Raw](capture(tl.UpdateReadHistoryOutbox(tl.PeerUser(17), 4, 4, 1)))
        owner.read_outbox.assert_awaited_with("17", "4", topic_id=None, live=True)
        await receive_edit(capture(edit(5)))
        assert owner.message_edited.await_args.kwargs["live"] is True

    asyncio.run(run())
