"""Scheduled album staging, original MTProto request and ordered queue receipt."""
import asyncio
import os
from contextlib import contextmanager
from dataclasses import replace
from datetime import timedelta
from pathlib import Path
from types import SimpleNamespace

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.wire import to_wire
from telethon import functions as fn, types as tl

from stub import document, photo
from telegram_plugin import scheduled, uploads
from telegram_plugin.scheduled_create import ALBUM_CAPABILITY, ATTACHMENT_APIS, FILE_CAPABILITY, observe_native_api
from test_scheduled_create import CHAT, WHEN, harness
from test_scheduled_file import NativeClient, respond
from test_uploads import fixture_mp4
from test_wire import ROOT, core, start


def fixture(tmp_path):
    value = harness(tmp_path)
    paths = [tmp_path / "image.jpg", tmp_path / "clip.mp4"]
    sources = [b"\xff\xd8\xffimage", fixture_mp4()]
    for path, content in zip(paths, sources, strict=True):
        path.write_bytes(content)

    async def upload(stream, *, file_size, file_name, progress_callback):
        index = len(value.held)
        assert stream.read() == sources[index] and file_size == len(sources[index])
        assert file_name == paths[index].name
        value.held.append(stream)
        await progress_callback(file_size, file_size)
        return tl.InputFile(100 + index, 1, file_name, "fixture")

    value.client = NativeClient(**vars(value.client))
    value.client.upload_file = upload
    value.account.data["client"] = value.client
    value.plugin._load_manifest(ROOT)
    value.plugin.init_params = dto.InitializeParams(
        api_version="1.20.0", core_version="fixture", plugin_dir=str(ROOT), locale="en-US", log_level="debug")
    value.plugin.core_api_version = (1, 20, 0)
    value.plugin._scheduled_attachment_apis[ALBUM_CAPABILITY] = observe_native_api(value.plugin, ATTACHMENT_APIS[ALBUM_CAPABILITY])
    value.plugin.capabilities[ALBUM_CAPABILITY] = True
    params = dto.MessagesSendAlbumParams(
        account_id=value.account.id, chat_id=CHAT, topic_id="42",
        reply_to=dto.ReplyTarget(message_id="7"), caption="😀album",
        entities=[dto.Entity(type="bold", offset=2, length=5)], silent=True, schedule_at=WHEN,
        items=[dto.AlbumItem(path=str(paths[0]), kind="photo", spoiler=True),
               dto.AlbumItem(path=str(paths[1]), kind="video")])
    return value, params


async def upload_packet(current, wire, index):
    mid, original = current.read_packet(await wire.packet(index))
    assert type(original) is fn.messages.UploadMediaRequest and original.peer == tl.InputPeerChannel(8, 765)
    uploaded = original.media
    assert uploaded.file.id == 100 + index and not uploaded.ttl_seconds
    assert len(current.held) == index + 1 and not any(stream.closed for stream in current.held)
    if index == 0:
        assert type(uploaded) is tl.InputMediaUploadedPhoto and uploaded.spoiler
        stored = tl.MessageMediaPhoto(photo=photo())
    else:
        assert type(uploaded) is tl.InputMediaUploadedDocument and uploaded.mime_type == "video/mp4"
        assert not uploaded.spoiler and not uploaded.force_file
        assert uploaded.attributes[0] == tl.DocumentAttributeFilename("clip.mp4")
        stored = tl.MessageMediaDocument(document=document(*uploaded.attributes, mime=uploaded.mime_type,
                                                            size=len(fixture_mp4())))
    return mid, stored


def album_reply(request, params, stored, damage):
    rows, mapping = [], []
    for index, (sent, media) in enumerate(zip(request.multi_media, stored, strict=True)):
        header = None if request.reply_to is None else tl.MessageReplyHeader(
            reply_to_msg_id=request.reply_to.reply_to_msg_id, forum_topic=params.topic_id is not None,
            reply_to_top_id=request.reply_to.top_msg_id)
        raw = tl.Message(
            id=70 + index, peer_id=tl.PeerChannel(8), date=WHEN, message=sent.message, out=True,
            silent=True, media=media, entities=sent.entities, grouped_id=-901, reply_to=header)
        rows.append(tl.UpdateNewScheduledMessage(raw))
        mapping.append(tl.UpdateMessageID(raw.id, sent.random_id))
    raw = rows[1].message
    extra = []
    if damage == "missing-mapping":
        mapping.pop()
    elif damage == "duplicate-mapping":
        mapping[1].random_id = mapping[0].random_id
    elif damage == "alien-mapping":
        mapping[1].random_id = next(value for value in (1, 2, 3) if value not in {row.random_id for row in mapping})
    elif damage == "swapped-mapping":
        mapping[0].id, mapping[1].id = mapping[1].id, mapping[0].id
    elif damage == "duplicate-id":
        raw.id = rows[0].message.id
    elif damage == "missing-member":
        rows.pop()
    elif damage == "extra-member":
        rows.append(tl.UpdateNewScheduledMessage(replace_message(raw, 99)))
    elif damage == "mixed":
        extra.append(tl.UpdateNewChannelMessage(raw, 1, 1))
    elif damage == "wrong-date":
        raw.date += timedelta(seconds=1)
    elif damage == "foreign-peer":
        raw.peer_id = tl.PeerChannel(9)
    elif damage == "wrong-topic":
        raw.reply_to.reply_to_top_id = 43
    elif damage == "wrong-reply":
        raw.reply_to.reply_to_msg_id = 6
    elif damage == "wrong-group":
        raw.grouped_id = 901
    elif damage == "zero-group":
        raw.grouped_id = 0
    elif damage == "wrong-media":
        raw.media.document.id += 1
    elif damage == "wrong-spoiler":
        rows[0].message.media.spoiler = False
    elif damage == "wrong-entities":
        rows[0].message.entities = [tl.MessageEntityItalic(2, 5)]
    elif damage == "rich":
        raw.rich_message = tl.RichMessage([tl.PageBlockParagraph(tl.TextPlain("Extra content"))], [], [])
    elif damage == "removed":
        extra.append(tl.UpdateDeleteScheduledMessages(tl.PeerChannel(8), [raw.id]))
    return tl.UpdatesCombined([*reversed(rows), *reversed(mapping), *extra], [], [], WHEN, 0, 0)


def replace_message(raw, message_id):
    return tl.Message(message_id, raw.peer_id, date=raw.date, message=raw.message, out=True,
                      media=raw.media, grouped_id=raw.grouped_id)


async def unknown(task, held):
    with pytest.raises(rpc.NetworkError) as error:
        await asyncio.wait_for(task, 1)
    assert error.value.data["outcome"] == "unknown" and error.value.data["retry_safe"] is False
    assert len(held) == 2 and all(stream.closed for stream in held)


@pytest.mark.parametrize("damage", [
    None, "topic-only", "chat-only", "missing-mapping", "duplicate-mapping", "alien-mapping",
    "swapped-mapping", "duplicate-id", "missing-member", "extra-member", "mixed", "wrong-date",
    "foreign-peer", "wrong-topic", "wrong-reply", "wrong-group", "zero-group", "wrong-media",
    "wrong-spoiler", "wrong-entities", "rich", "removed", "lost", "trailing",
])
def test_original_scheduled_album_confirms_exact_members_in_submission_order(tmp_path, damage):
    async def scenario():
        current, params = fixture(tmp_path)
        if damage == "topic-only":
            params = replace(params, reply_to=None)
        elif damage == "chat-only":
            params = replace(params, reply_to=None, topic_id=None)
        sender = current.sender
        wire = current.connect()
        wire.flush.set()
        task = asyncio.create_task(current.plugin.send_album(current.account, params))
        try:
            stored = []
            for index in range(2):
                upload_id, media = await upload_packet(current, wire, index)
                await respond(current, upload_id, media)
                media.spoiler = index == 0
                stored.append(media)
            mid, original = current.read_packet(await wire.packet(2))
            assert type(original) is fn.messages.SendMultiMediaRequest
            assert original.peer == tl.InputPeerChannel(8, 765) and original.schedule_date == WHEN and original.silent
            ids = [sent.random_id for sent in original.multi_media]
            assert len(ids) == len(set(ids)) == 2
            assert [sent.message for sent in original.multi_media] == [params.caption, ""]
            assert original.multi_media[0].entities == [tl.MessageEntityBold(2, 5)]
            assert not original.multi_media[1].entities
            assert [sent.media.id.id for sent in original.multi_media] == [stored[0].photo.id, stored[1].document.id]
            assert [bool(sent.media.spoiler) for sent in original.multi_media] == [True, False]
            if params.topic_id:
                assert original.reply_to.top_msg_id == 42
                assert original.reply_to.reply_to_msg_id == (7 if params.reply_to else 42)
            else:
                assert original.reply_to is None
            state = sender._pending_state[mid]
            assert [sent.random_id for sent in state.request.multi_media] == ids

            if damage == "lost":
                await sender._handle_bad_server_salt(SimpleNamespace(obj=tl.BadServerSalt(mid, 1, 48, 123)))
                assert state in sender._send_queue._deque
                await sender._disconnect()
            else:
                ack = album_reply(original, params, stored, damage)
                await respond(current, mid, ack, trailing=damage == "trailing")
                if damage != "trailing":
                    assert sender._updates_queue.get_nowait()._self_outgoing is True
            if damage in (None, "topic-only", "chat-only"):
                items = to_wire(await asyncio.wait_for(task, 1))["messages"]
                assert [item["id"] for item in items] == ["70", "71"]
                assert [item["text"] for item in items] == [params.caption, ""]
                assert [item["media"]["kind"] for item in items] == ["photo", "video"]
                assert items[0]["entities"] == to_wire(params.entities) and items[0]["media"]["has_spoiler"]
                for item in items:
                    assert item["is_scheduled"] is True and item["grouped_id"] == "-901"
                    assert item["chat_id"] == CHAT and item.get("topic_id") == params.topic_id
                    assert item["direction"] == "out" and item["silent"] is True
                    assert item["sent_at"] == WHEN.strftime("%Y-%m-%dT%H:%M:%S.000Z")
                    assert item.get("reply_to") == ({"message_id": "7"} if params.reply_to else None)
                assert len(current.held) == 2 and all(stream.closed for stream in current.held)
            else:
                await unknown(task, current.held)
            current.client.get_messages.assert_not_awaited()
            current.account.messages_upsert.assert_not_awaited()
            assert len(wire.packets) == 3
            if damage == "lost":
                replacement = current.connect()
                sender.send(fn.help.GetConfigRequest())
                _, following = current.read_packet(await replacement.packet(0))
                assert type(following) is fn.help.GetConfigRequest and len(replacement.packets) == 1
                assert state not in sender._pending_state.values()
        finally:
            await sender._disconnect()
            await asyncio.gather(task, return_exceptions=True)

    asyncio.run(scenario())


@pytest.mark.parametrize("change", ["source", "expired", "replaced"])
def test_album_original_writer_rechecks_every_held_source_and_scope(tmp_path, monkeypatch, change):
    async def scenario():
        current, params = fixture(tmp_path)
        sender = current.sender
        wire = current.connect()
        wire.flush.set()
        expired = False
        valid_date = scheduled.date_for_write

        def date_for_write(value):
            if expired:
                raise rpc.InvalidParams(field="schedule_at")
            return valid_date(value)

        monkeypatch.setattr(scheduled, "date_for_write", date_for_write)
        task = asyncio.create_task(current.plugin.send_album(current.account, params))
        try:
            upload_id, media = await upload_packet(current, wire, 0)
            wire.flush.clear()
            await respond(current, upload_id, media)
            upload_id, media = await upload_packet(current, wire, 1)
            # Keep an original ordinary predecessor waiting in the connection
            # queue so the scheduled state has to wait in the native packer.
            sender.send(fn.help.GetConfigRequest())
            await current.until(lambda: sender._connection._send_queue.full())
            await respond(current, upload_id, media)
            state = await current.until(lambda: next((state for state in sender._send_queue._deque
                                      if type(state.request) is fn.messages.SendMultiMediaRequest), None))
            if change == "expired":
                expired = True
            elif change == "replaced":
                current.plugin.accounts[current.account.id] = SimpleNamespace(id=current.account.id)
            else:
                first = Path(params.items[0].path)
                old = first.stat()
                first.write_bytes(b"\xff\xd8\xffother")
                os.utime(first, ns=(old.st_atime_ns, old.st_mtime_ns))
                changed = first.stat()
                assert old.st_size == changed.st_size and old.st_mtime_ns == changed.st_mtime_ns
                assert old.st_ctime_ns != changed.st_ctime_ns
            wire.flush.set()
            await unknown(task, current.held)
            assert type(current.read_packet(await wire.packet(2))[1]) is fn.help.GetConfigRequest
            assert len(wire.packets) == 3 and state.msg_id is None and state not in sender._pending_state.values()
            current.account.messages_upsert.assert_not_awaited()
        finally:
            await sender._disconnect()
            await asyncio.gather(task, return_exceptions=True)
    asyncio.run(scenario())


@pytest.mark.parametrize("change", ["bad-file", "voices", "quote", "time"])
def test_scheduled_album_preflight_rejects_all_before_upload(tmp_path, monkeypatch, change):
    async def scenario():
        current, params = fixture(tmp_path)
        wire = current.connect()
        if change == "bad-file":
            params.items[1].path = str(tmp_path / "missing.mp4")
        elif change == "voices":
            params.items[1].kind = "voice"
        elif change == "quote":
            params.reply_to.quote_text = "quote"
        else:
            params.schedule_at = WHEN.replace(microsecond=1)
        opened = []
        local_file = uploads.local_file

        @contextmanager
        def capture(path):
            with local_file(path) as source:
                opened.append(source[0])
                yield source

        monkeypatch.setattr(uploads, "local_file", capture)
        try:
            with pytest.raises((rpc.InvalidParams, rpc.NotSupported)):
                await current.plugin.send_album(current.account, params)
            assert not wire.packets and not current.held
            assert len(opened) == {"bad-file": 1, "voices": 2}.get(change, 0)
            assert all(stream.closed for stream in opened)
            current.account.progress.assert_not_awaited()
        finally:
            await current.sender._disconnect()
    asyncio.run(scenario())


@pytest.mark.parametrize("core,api,enabled", [
    ("default", "1.19.0", False), ("default", "1.20.0-rc.1", False),
    ("legacy", "1.20.0", False), ("default", "1.20.0+build", True),
], indirect=["core"])
def test_only_compatible_core_and_plugin_advertise_scheduled_album(core, tmp_path, api, enabled):
    caps = core.initialize(api_version=api)["capabilities"]
    assert caps["send.schedule"] is True and (caps.get(ALBUM_CAPABILITY) is True) == enabled
    if api == "1.19.0":
        assert caps[FILE_CAPABILITY] is True
    start(core)
    target = {"account_id": "a", "chat_id": "17", "schedule_at": WHEN.isoformat(),
              "items": [{"path": str(tmp_path / name)} for name in ("one", "two")]}
    error = core.error("messages.send_album", target)["data"]
    if enabled:
        # This SDK stdio fixture has no original native writer.
        assert error["code"] == "UNAVAILABLE"
    else:
        assert error == {"code": "NOT_SUPPORTED", "capability": ALBUM_CAPABILITY}
