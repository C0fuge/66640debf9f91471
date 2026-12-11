import asyncio
import errno
import os
from struct import pack
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from telethon import functions, types as tl
from telethon.extensions import BinaryReader

from stub import NOW, document, photo, row
from telegram_plugin import uploads
from telegram_plugin.media_info import waveform
from telegram_plugin.session import disconnect, make_client, session_path


def client():
    value = AsyncMock()
    value.get_input_entity.return_value = tl.InputPeerUser(17, 0)
    async def upload(stream, *, file_size, file_name, progress_callback):
        assert len(stream.read()) == file_size
        await progress_callback(file_size, file_size)
        return tl.InputFile(1, 1, file_name, "fixture")
    value.upload_file.side_effect = upload
    return value


def test_voice_upload_preserves_flags_caption_and_descriptor(tmp_path):
    selected = tmp_path / "fixture.ogg"
    selected.write_bytes(b"fixture")
    value, owner = client(), SimpleNamespace(progress=AsyncMock())
    held = []
    async def response(request):
        assert isinstance(request, functions.messages.SendMediaRequest)
        assert request.message == "**😀x**" and (request.entities[0].offset, request.entities[0].length) == (2, 3)
        assert request.silent is False and request.reply_to.top_msg_id == 42 and request.reply_to.reply_to_msg_id == 7
        media = request.media
        assert media.mime_type == "audio/ogg" and media.ttl_seconds == 8 and media.spoiler is False
        filename, audio = media.attributes
        assert filename.file_name == "note.ogg" and audio.duration == 7 and audio.voice
        assert waveform(audio.waveform) == [0, 31, 5]
        raw = row(20, out=True, media=tl.MessageMediaDocument(document=document(*media.attributes, mime=media.mime_type), ttl_seconds=8))
        raw.message = request.message
        return tl.Updates([tl.UpdateMessageID(20, request.random_id), tl.UpdateNewMessage(raw, 1, 1)], [], [], NOW, 1)
    value.side_effect = response
    original = value.upload_file.side_effect
    async def capture(stream, **kwargs):
        held.append(stream)
        return await original(stream, **kwargs)
    value.upload_file.side_effect = capture
    p = dto.MessagesSendFileParams(account_id="a", chat_id="17", path=str(selected), kind="voice", duration=7,
           waveform=[0, 31, 5], mime="audio/ogg", filename="note.ogg", caption="**😀x**",
           entities=[dto.Entity(type="bold", offset=2, length=3)], silent=False, spoiler=False, ttl_seconds=8,
           topic_id="42", reply_to=dto.ReplyTarget(message_id="7"))
    result = asyncio.run(uploads.send_file(owner, value, p)).message
    assert result.id == "20" and result.media.kind == "voice" and result.ttl_seconds == 8
    assert result.media.path is None and held[0].closed
    assert owner.progress.await_args.args == (7, 7)


def test_file_and_album_preflight_rejects_unsafe_paths_before_network(tmp_path, monkeypatch):
    selected = tmp_path / "fixture.bin"
    selected.write_bytes(b"fixture")
    alias = tmp_path / "alias"
    alias.symlink_to(selected)
    fifo = tmp_path / "pipe"
    import os
    os.mkfifo(fifo)
    value, owner = client(), SimpleNamespace(progress=AsyncMock())
    for path in ("https://example.invalid/file", "relative", str(alias), str(fifo), str(tmp_path)):
        with pytest.raises(rpc.InvalidParams):
            asyncio.run(uploads.send_file(owner, value, dto.MessagesSendFileParams(account_id="a", chat_id="17", path=path)))
    p = dto.MessagesSendAlbumParams(account_id="a", chat_id="17", items=[dto.AlbumItem(path=str(selected)), dto.AlbumItem(path=str(alias))])
    with pytest.raises(rpc.InvalidParams):
        asyncio.run(uploads.send_album(owner, value, p))
    p.items = [dto.AlbumItem(path=str(selected)), dto.AlbumItem(path=str(selected))]
    p.schedule_at = NOW
    with pytest.raises(rpc.NotSupported, match="Scheduled Telegram albums"):
        asyncio.run(uploads.send_album(owner, value, p))
    monkeypatch.setattr(uploads, "MAX_BYTES", 3)
    with pytest.raises(rpc.NotSupported):
        asyncio.run(uploads.send_file(owner, value, dto.MessagesSendFileParams(account_id="a", chat_id="17", path=str(selected))))
    value.get_input_entity.assert_not_awaited()
    value.upload_file.assert_not_awaited()
    value.assert_not_awaited()


def test_file_mutation_or_cancel_does_not_send_media(tmp_path):
    async def exercise():
        selected = tmp_path / "fixture.bin"
        selected.write_bytes(b"fixture")
        value, owner, held = client(), SimpleNamespace(progress=AsyncMock()), []
        async def mutated(stream, **kwargs):
            held.append(stream)
            selected.write_bytes(b"changed-file")
            return tl.InputFile(1, 1, "fixture.bin", "fixture")
        value.upload_file.side_effect = mutated
        p = dto.MessagesSendFileParams(account_id="a", chat_id="17", path=str(selected))
        with pytest.raises(rpc.InvalidParams):
            await uploads.send_file(owner, value, p)
        value.assert_not_awaited()
        assert held[-1].closed
        async def cancelled(stream, **kwargs):
            held.append(stream)
            raise asyncio.CancelledError()
        value.upload_file.side_effect = cancelled
        with pytest.raises(asyncio.CancelledError):
            await uploads.send_file(owner, value, p)
        assert held[-1].closed
        value.assert_not_awaited()
    asyncio.run(exercise())


def test_real_telethon_upload_stream_interface_offline(tmp_path):
    async def exercise():
        value = make_client(session_path(tmp_path / "state"), 1, "0" * 32, None)
        value._call = AsyncMock(return_value=True)
        selected = tmp_path / "fixture.bin"
        selected.write_bytes(b"fixture")
        progress = AsyncMock()
        try:
            with uploads.local_file(str(selected)) as (stream, size, filename):
                result = await value.upload_file(stream, file_size=size, file_name=filename, progress_callback=progress)
            assert stream.closed
            assert result.name == "fixture.bin"
            request = value._call.await_args.args[1]
            assert isinstance(request, functions.upload.SaveFilePartRequest) and request.bytes == b"fixture"
            progress.assert_awaited_with(7, 7)
        finally:
            await disconnect(value)
    asyncio.run(exercise())


def test_extensionless_document_preserves_display_name(tmp_path):
    async def exercise():
        selected = tmp_path / "README"
        selected.write_bytes(b"fixture")
        value, owner = client(), SimpleNamespace(progress=AsyncMock())
        p = dto.MessagesSendFileParams(account_id="a", chat_id="17", path=str(selected), filename="README")
        with uploads.local_file(p.path) as (stream, size, filename):
            spec = uploads.specification(stream, size, filename, p)
            media = await uploads.upload_media(owner, value, spec)
        assert value.upload_file.await_args.kwargs["file_name"] == "README.bin"
        assert media.attributes[0].file_name == "README"
    asyncio.run(exercise())


def test_local_file_closes_rejected_and_unwrapped_descriptors(tmp_path, monkeypatch):
    selected = tmp_path / "fixture.bin"
    selected.write_bytes(b"fixture")
    opened = []
    original_open = os.open
    def track_open(*args, **kwargs):
        fd = original_open(*args, **kwargs)
        opened.append(fd)
        return fd
    monkeypatch.setattr(uploads.os, "open", track_open)
    for path in (tmp_path, tmp_path / "empty"):
        if path != tmp_path:
            path.touch()
        with pytest.raises(rpc.InvalidParams):
            with uploads.local_file(str(path)):
                pytest.fail("Rejected path reached the caller.")
        with pytest.raises(OSError) as closed:
            os.fstat(opened[-1])
        assert closed.value.errno == errno.EBADF
    def wrapping_failure(*args, **kwargs):
        raise OSError(errno.EIO, "synthetic-private-path")
    monkeypatch.setattr(uploads.os, "fdopen", wrapping_failure)
    with pytest.raises(rpc.InvalidParams) as invalid:
        with uploads.local_file(str(selected)):
            pytest.fail("Failed stream reached the caller.")
    assert "synthetic-private-path" not in str(invalid.value)
    with pytest.raises(OSError) as closed:
        os.fstat(opened[-1])
    assert closed.value.errno == errno.EBADF


def fixture_mp4():
    def box(kind, data):
        return pack(">I4s", len(data) + 8, kind) + data

    track = box(b"tkhd", bytes(76) + pack(">II", 640 << 16, 360 << 16))
    duration = box(b"mdhd", bytes(12) + pack(">II", 1000, 2500))
    handler = box(b"hdlr", bytes(8) + b"vide")
    return box(b"ftyp", b"mp42" + bytes(4)) + box(b"moov", box(b"trak", track + box(b"mdia", duration + handler)))


@pytest.mark.parametrize("damage", [None, "mapping", "scope", "group", "media", "missing", "extra"])
def test_original_mixed_album_matches_every_native_update_in_submission_order(tmp_path, damage):
    image = tmp_path / "image.jpg"
    video = tmp_path / "video.mp4"
    image.write_bytes(b"\xff\xd8\xfftest")
    video.write_bytes(fixture_mp4())
    value, owner = client(), SimpleNamespace(progress=AsyncMock())
    peer = tl.PeerChannel(8)
    value.get_input_entity.return_value = tl.InputPeerChannel(8, 1)
    stored = []

    async def response(request):
        if isinstance(request, functions.messages.UploadMediaRequest):
            uploaded = request.media
            if isinstance(uploaded, tl.InputMediaUploadedDocument):
                assert uploaded.mime_type == "video/mp4"
                assert any(isinstance(attr, tl.DocumentAttributeFilename) and attr.file_name == "Original clip.mp4"
                           for attr in uploaded.attributes)
                attributes = [attr for attr in uploaded.attributes if isinstance(attr, tl.DocumentAttributeVideo)]
                assert [(a.duration, a.w, a.h) for a in attributes] == [(2.5, 640, 360)]
                stored.append(tl.MessageMediaDocument(document=document(*uploaded.attributes, mime=uploaded.mime_type)))
            else:
                stored.append(tl.MessageMediaPhoto(photo=photo()))
            return stored[-1]
        assert isinstance(request, functions.messages.SendMultiMediaRequest)
        assert request.reply_to.top_msg_id == 42 and request.reply_to.reply_to_msg_id == 42
        assert request.silent is True
        assert [item.message for item in request.multi_media] == [" Album ", ""]
        header = tl.MessageReplyHeader(reply_to_msg_id=42, reply_to_top_id=42, forum_topic=True)
        messages = [row(210 + i, peer, out=True, media=media, reply_to=header, grouped_id=900)
                    for i, media in enumerate(stored)]
        for raw, item in zip(messages, request.multi_media, strict=True):
            raw.message = item.message
        if damage == "scope":
            messages[1].reply_to = tl.MessageReplyHeader(reply_to_msg_id=43, reply_to_top_id=43, forum_topic=True)
        elif damage == "group":
            messages[1].grouped_id = 901
        elif damage == "media":
            messages[1].media = stored[0]
        mappings = [tl.UpdateMessageID(raw.id, item.random_id)
                    for raw, item in zip(messages, request.multi_media, strict=True)]
        if damage == "mapping":
            mappings.append(mappings[0])
        if damage == "missing":
            messages.pop()
        elif damage == "extra":
            messages.append(row(300, peer, out=True, media=stored[0], reply_to=header, grouped_id=900))
        updates = [*(tl.UpdateNewChannelMessage(raw, 1, 1) for raw in reversed(messages)), *reversed(mappings)]
        return tl.Updates(updates, [], [], NOW, 1)

    value.side_effect = response
    params = dto.MessagesSendAlbumParams(account_id="a", chat_id="-1000000000008", topic_id="42",
                                        silent=True, caption=" Album ",
                                        items=[dto.AlbumItem(path=str(video), kind="video", filename="Original clip.mp4"),
                                               dto.AlbumItem(path=str(image), kind="photo")])
    if damage is None:
        result = asyncio.run(uploads.send_album(owner, value, params)).messages
        assert [(item.id, item.topic_id, item.grouped_id, item.media.kind, item.text)
                for item in result] == [("210", "42", "900", "video", " Album "),
                                        ("211", "42", "900", "photo", "")]
    else:
        with pytest.raises(rpc.Internal):
            asyncio.run(uploads.send_album(owner, value, params))
    assert sum(isinstance(call.args[0], functions.messages.SendMultiMediaRequest)
               for call in value.await_args_list) == 1


def final_response(client):
    async def send(request, check_file):
        check_file()
        return await client(request)
    return send


ROUND_FIXTURE = Path(__file__).resolve().parents[3] / "sdk/python/tests/fixtures/webkitgtk-round-video.mp4"


@pytest.mark.parametrize("damage", [None, "mapping", "duplicate", "foreign", "wrong_kind", "shape", "size", "reply", "duration", "fraction", "partial"])
def test_original_video_note_owns_upload_send_and_exact_reply(tmp_path, damage):
    source = ROUND_FIXTURE.read_bytes()
    selected = tmp_path / "bytes"
    selected.write_bytes(source)
    value, owner = client(), SimpleNamespace(progress=AsyncMock())
    value.get_input_entity.return_value = tl.InputPeerChannel(8, 1)
    held = []
    original = value.upload_file.side_effect

    async def open_original(stream, **kwargs):
        assert stream.read() == source
        stream.seek(0)
        assert kwargs["file_name"] == "recording.mp4"
        held.append(stream)
        return await original(stream, **kwargs)

    async def response(request):
        assert isinstance(request, functions.messages.SendMediaRequest)
        assert request.peer.channel_id == 8 and request.silent is True
        assert request.reply_to.reply_to_msg_id == 9 and request.reply_to.top_msg_id == 42
        assert request.message == "" and not request.entities and not request.schedule_date
        assert not request.media.force_file and not request.media.spoiler
        assert request.media.mime_type == "video/mp4" and held and not held[0].closed
        name, sent = request.media.attributes
        assert name.file_name == "recording.mp4"
        assert (sent.round_message, sent.w, sent.h, sent.duration, sent.video_codec) == (True, 360, 360, 1, "h264")
        received = tl.DocumentAttributeVideo(0.709, 360, 360, round_message=True, video_codec="h264")
        if damage == "wrong_kind":
            received.round_message = False
        elif damage == "shape":
            received.w = 352
        elif damage == "duration":
            received.duration = 2
        elif damage == "fraction":
            received.duration = 0.5
        peer = tl.PeerChannel(9 if damage == "foreign" else 8)
        header = tl.MessageReplyHeader(reply_to_msg_id=10 if damage == "reply" else 9,
                                       reply_to_top_id=42, forum_topic=True)
        body = document(name, received, mime=request.media.mime_type,
                        size=len(source) - (damage == "size"))
        raw = row(213, peer, out=True, media=tl.MessageMediaDocument(
            round=True, document=None if damage == "partial" else body), reply_to=header)
        raw.message = ""
        mapping = tl.UpdateMessageID(213, request.random_id + (damage == "mapping"))
        updates = [mapping, tl.UpdateNewChannelMessage(raw, 1, 1)]
        if damage == "duplicate":
            updates.append(mapping)
        return tl.Updates(updates, [], [], NOW, 1)

    value.upload_file.side_effect = open_original
    value.side_effect = response
    params = dto.MessagesSendFileParams(account_id="a", chat_id="-1000000000008", path=str(selected),
                                        kind="video_note", mime="video/mp4", filename="recording.mp4", duration=1,
                                        silent=True, topic_id="42", reply_to=dto.ReplyTarget(message_id="9"))
    if damage is None:
        result = asyncio.run(uploads.send_file(owner, value, params, current=lambda: None, send_final=final_response(value))).message
        assert (result.id, result.topic_id, result.reply_to.message_id) == ("213", "42", "9")
        assert (result.media.kind, result.media.width, result.media.height, result.media.bytes, result.media.duration) == (
            "video_note", 360, 360, len(source), 1)
        assert result.media.path is None
    else:
        with pytest.raises(rpc.NetworkError) as failure:
            asyncio.run(uploads.send_file(owner, value, params, current=lambda: None, send_final=final_response(value)))
        assert failure.value.data == {"outcome": "unknown", "retry_safe": False}
    assert held[0].closed
    assert value.await_count == 1
    assert value.get_messages.await_count == 0


def test_round_preflight_and_original_sender_loss_never_dispatch_media(tmp_path):
    selected = tmp_path / "fixture.mp4"
    source = ROUND_FIXTURE.read_bytes()
    selected.write_bytes(source)
    value, owner = client(), SimpleNamespace(progress=AsyncMock())
    current = lambda: None
    for extra, field in [
        ({"duration": 2}, "duration"), ({"caption": "text"}, "caption"), ({"as_file": True}, "as_file"),
        ({"spoiler": True}, "spoiler"), ({"mime": "video/webm"}, "mime"), ({"schedule_at": NOW}, "schedule_at"),
    ]:
        p = dto.MessagesSendFileParams(account_id="a", chat_id="17", path=str(selected), kind="video_note", **extra)
        with pytest.raises(rpc.InvalidParams) as failure:
            asyncio.run(uploads.send_file(owner, value, p, current=current, send_final=final_response(value)))
        assert failure.value.data["field"] == field
    p = dto.MessagesSendFileParams(account_id="a", chat_id="17", path=str(selected), kind="video_note")
    album = dto.MessagesSendAlbumParams(account_id="a", chat_id="17",
                                         items=[dto.AlbumItem(path=str(selected), kind="video_note")] * 2)
    with pytest.raises(rpc.NotSupported):
        asyncio.run(uploads.send_album(owner, value, album))
    selected.write_bytes(source[:-1])
    with pytest.raises(rpc.InvalidParams, match="square AVC/AAC"):
        asyncio.run(uploads.send_file(owner, value, p, current=current, send_final=final_response(value)))
    selected.write_bytes(source)
    alias = tmp_path / "linked.mp4"
    os.link(selected, alias)
    with pytest.raises(rpc.InvalidParams, match="additional file links"):
        asyncio.run(uploads.send_file(owner, value, p, current=current, send_final=final_response(value)))
    alias.unlink()
    value.get_input_entity.assert_not_awaited()
    value.upload_file.assert_not_awaited()

    original = value.upload_file.side_effect
    ownership = True

    async def lose_original(stream, **options):
        nonlocal ownership
        result = await original(stream, **options)
        ownership = False
        return result

    def protected_current():
        if not ownership:
            raise rpc.Unavailable()

    value.upload_file.side_effect = lose_original
    with pytest.raises(rpc.Unavailable):
        asyncio.run(uploads.send_file(owner, value, p, current=protected_current, send_final=final_response(value)))
    value.assert_not_awaited()


@pytest.mark.parametrize(("shape", "replaced_document", "refused", "reads"), [
    ("complete", False, False, 1),
    ("complete", True, True, 1),
    ("round-only", False, False, 1),
    ("empty-doc", False, False, 1),
    ("empty-doc", True, True, 1),
    ("missing-round", False, True, 0),
    ("nonpositive-doc-id", False, True, 0),
    ("voice-contradiction", False, True, 0),
    ("malformed-complete", False, True, 0),
])
def test_short_video_note_ack_reads_the_exact_original_round_row(tmp_path, shape, replaced_document, refused, reads):
    source = ROUND_FIXTURE.read_bytes()
    selected = tmp_path / "round.mp4"
    selected.write_bytes(source)
    given, owner = client(), SimpleNamespace(progress=AsyncMock())

    async def send(request):
        assert isinstance(request, functions.messages.SendMediaRequest)
        original = document(*request.media.attributes, mime="video/mp4", size=len(source))
        fetched = document(*request.media.attributes, mime="video/mp4", size=len(source))
        fetched.id += replaced_document
        actual = row(213, out=True, media=tl.MessageMediaDocument(document=fetched))
        actual.message = ""
        given.get_messages.return_value = actual
        if shape == "complete":
            media = tl.MessageMediaDocument(document=original)
        elif shape == "round-only":
            media = tl.MessageMediaDocument(round=True)
        elif shape == "empty-doc":
            media = tl.MessageMediaDocument(document=tl.DocumentEmpty(original.id))
        elif shape == "missing-round":
            media = tl.MessageMediaDocument()
        elif shape == "nonpositive-doc-id":
            media = tl.MessageMediaDocument(round=True, document=tl.DocumentEmpty(-1))
        elif shape == "voice-contradiction":
            media = tl.MessageMediaDocument(round=True, voice=True)
        else:
            original.size += 1
            media = tl.MessageMediaDocument(round=True, document=original)
        short = tl.UpdateShortSentMessage(213, 1, 1, NOW, out=True, media=media)
        payload = bytes(short)
        with BinaryReader(payload) as reader:
            observed = reader.tgread_object()
            assert isinstance(observed, tl.UpdateShortSentMessage) and bytes(observed) == payload
            assert reader.tell_position() == len(payload)
            return observed

    given.side_effect = send
    params = dto.MessagesSendFileParams(account_id="a", chat_id="17", path=str(selected), kind="video_note")
    if refused:
        with pytest.raises(rpc.NetworkError) as failure:
            asyncio.run(uploads.send_file(owner, given, params, current=lambda: None, send_final=final_response(given)))
        assert failure.value.data == {"outcome": "unknown", "retry_safe": False}
    else:
        sent = asyncio.run(uploads.send_file(owner, given, params, current=lambda: None, send_final=final_response(given))).message
        assert sent.id == "213" and sent.media.kind == "video_note"
    if reads:
        given.get_messages.assert_awaited_once_with(tl.InputPeerUser(17, 0), ids=213)
    else:
        given.get_messages.assert_not_awaited()
    given.assert_awaited_once()
