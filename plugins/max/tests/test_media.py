"""Synthetic native media and file transfer checks with no real network."""
import asyncio
from contextlib import asynccontextmanager
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import PluginError
from contact_hub_sdk import types as T
from pymax.protocol import Opcode

from max_plugin import media, uploads
from max_plugin.adapter import PyMaxAdapter
from max_plugin.plugin import MaxPlugin, Runtime
from max_plugin.settings import Settings


FILE = {"_type": "FILE", "fileId": 44, "name": "fixture.bin", "size": 3, "token": "synthetic"}
ROW = {"id": 20, "chatId": 10, "sender": 1, "time": 1767225600123, "type": "USER", "text": "literal",
       "attaches": [FILE]}
PHOTO = {"_type": "PHOTO", "photoId": 44, "photoToken": "synthetic-photo", "width": 32, "height": 16,
         "baseUrl": "https://cdn.example.invalid/photo?token=synthetic"}
VIDEO = {"_type": "VIDEO", "videoId": 44, "token": "synthetic-video", "videoType": 0, "width": 16, "height": 32,
         "thumbnail": "https://cdn.example.invalid/preview?token=synthetic"}


def adapter(invoke, store=None):
    owner = PyMaxAdapter(None, store, Settings(30, None), None)
    owner.client = SimpleNamespace(_app=SimpleNamespace(invoke=invoke))
    owner.me = 1
    owner._profile_active = True
    return owner


@pytest.mark.parametrize("unsafe", [None, "false", True, False])
def test_media_uses_exact_fresh_message_and_scoped_file_url(unsafe):
    async def run():
        calls = []

        async def invoke(opcode, payload):
            calls.append((opcode, payload))
            if opcode == Opcode.MSG_GET:
                return SimpleNamespace(payload={"messages": [ROW]})
            if opcode == Opcode.MSG_GET_REACTIONS:
                return SimpleNamespace(payload={"messagesReactions": {}})
            return SimpleNamespace(payload={"url": "https://cdn.example.invalid/file", "unsafe": unsafe})

        owner = adapter(invoke)
        result = await owner.get_message(10, 20)
        assert (result.media.kind, result.media.filename, result.media.bytes) == ("document", "fixture.bin", 3)
        if unsafe is not False:
            with pytest.raises(PluginError, match="marked this file safe"):
                await owner.media_source(10, 20, "full")
        else:
            source = await owner.media_source(10, 20, "full")
            assert source == media.Source("https://cdn.example.invalid/file", "file", 3)
        assert calls == [(Opcode.MSG_GET, {"chatId": 10, "messageIds": [20]}),
                         (Opcode.MSG_GET_REACTIONS, {"chatId": 10, "messageIds": [20]}),
                         (Opcode.MSG_GET, {"chatId": 10, "messageIds": [20]}),
                         (Opcode.FILE_DOWNLOAD, {"chatId": 10, "messageId": 20, "fileId": 44, "itemType": "REGULAR"})]

    asyncio.run(run())


@pytest.mark.parametrize("envelope", [{}, {"messages": None}, {"messages": [dict(ROW, chatId=11)]},
                                       {"messages": [ROW, dict(ROW, text="changed")]}, {"messages": []}])
def test_newest_history_requires_a_bounded_authoritative_list(envelope):
    async def run():
        async def invoke(opcode, payload):
            assert opcode == Opcode.CHAT_HISTORY and payload["chatId"] == 10
            return SimpleNamespace(payload=envelope)

        owner = adapter(invoke)
        if envelope == {"messages": []}:
            assert await owner.recent(10, 2) == []
        else:
            with pytest.raises(PluginError):
                await owner.recent(10, 2)

    asyncio.run(run())


@pytest.mark.parametrize("variant", ["ok", "wrong-file", "wrong-chat", "wrong-caption"])
def test_send_requires_exact_attachment_receipt_and_one_write(variant):
    async def run():
        calls = []

        async def invoke(opcode, payload):
            calls.append((opcode, payload))
            row = dict(ROW, cid=payload["message"]["cid"])
            if variant == "wrong-file":
                row["attaches"] = [dict(FILE, fileId=45)]
            if variant == "wrong-caption":
                row["text"] = "foreign"
            return SimpleNamespace(payload={"chatId": 11 if variant == "wrong-chat" else 10, "message": row})

        owner = adapter(invoke, SimpleNamespace(identity={}, save_identity=lambda: None))
        attachment = uploads.Uploaded("FILE", 44, {"_type": "FILE", "fileId": 44})
        args = (10, "literal", None, attachment)
        if variant == "ok":
            assert (await owner.send_attachment(*args)).media.filename == "fixture.bin"
        else:
            with pytest.raises(PluginError):
                await owner.send_attachment(*args)
        assert len(calls) == 1 and calls[0][0] == Opcode.MSG_SEND
        assert calls[0][1]["message"]["attaches"] == [attachment.payload]

    asyncio.run(run())


def test_native_album_requires_original_attachment_kind_and_id():
    async def run():
        calls = []
        row = dict(ROW, attaches=[PHOTO, VIDEO])

        async def invoke(opcode, payload):
            calls.append((opcode, payload))
            if opcode == Opcode.MSG_GET:
                return SimpleNamespace(payload={"messages": [row]})
            if opcode == Opcode.MSG_GET_REACTIONS:
                return SimpleNamespace(payload={"messagesReactions": {}})
            assert opcode == Opcode.VIDEO_PLAY
            return SimpleNamespace(payload={"MP4_720": "https://cdn.example.invalid/video"})

        owner = adapter(invoke)
        result = await owner.get_message(10, 20)
        assert result.media is None
        assert result.ext["max"]["attachments"] == [
            {"id": "photo:44", "media": {"kind": "photo", "width": 32, "height": 16, "has_spoiler": False}},
            {"id": "video:44", "media": {"kind": "video", "width": 16, "height": 32, "has_spoiler": False}},
        ]
        calls.clear()
        with pytest.raises(PluginError, match="Select an attachment"):
            await owner.media_source(10, 20, "full")
        with pytest.raises(PluginError):
            await owner.media_source(10, 20, "full", attachment_id="video:999")
        assert all(method == Opcode.MSG_GET for method, _ in calls)
        assert (await owner.media_source(10, 20, "full", attachment_id="photo:44")).url == PHOTO["baseUrl"]
        assert (await owner.media_source(10, 20, "full", attachment_id="video:44")).url.endswith("/video")
        assert calls[-1] == (Opcode.VIDEO_PLAY, {"chatId": 10, "messageId": 20, "videoId": 44, "token": VIDEO["token"]})
        for unsupported in (FILE, dict(VIDEO, videoId=0)):
            row["attaches"] = [PHOTO, unsupported]
            result = await owner.get_message(10, 20)
            assert result.ext["max"]["attachment_count"] == 2
            assert "attachments" not in result.ext["max"]
            with pytest.raises(PluginError):
                await owner.media_source(10, 20, "full", attachment_id="photo:44")

    asyncio.run(run())


def test_selected_download_echoes_identity_and_preserves_distinct_cache_files(tmp_path, monkeypatch):
    async def run():
        notices = []
        row = dict(ROW, attaches=[PHOTO, VIDEO])

        async def invoke(opcode, payload):
            assert opcode == Opcode.MSG_GET and payload == {"chatId": 10, "messageIds": [20]}
            return SimpleNamespace(payload={"messages": [row]})

        async def ready(*args, **kwargs):
            notices.append((args, kwargs))

        async def progress(done, total, **kwargs):
            assert done == total == 3 and kwargs == {"direction": "download"}

        class Content:
            def __init__(self, value):
                self.value = value

            async def iter_chunked(self, size):
                yield self.value

        @asynccontextmanager
        async def get(url, allow_redirects):
            photos = PHOTO["baseUrl"] + "&fn=w_320"
            values = {photos: b"pic", VIDEO["thumbnail"]: b"vid"}
            assert not allow_redirects and url in values
            yield SimpleNamespace(status=200, headers={}, content_type="image/jpeg",
                                  content_length=3, content=Content(values[url]))

        @asynccontextmanager
        async def session():
            yield SimpleNamespace(get=get)

        monkeypatch.setattr(media, "session", session)
        owner = adapter(invoke)
        plugin = MaxPlugin()
        plugin.manifest = SimpleNamespace(id="max", api_version=plugin.api_version)
        plugin.core_api_version = (1, 18, 0)
        state = Runtime(owner.store, Settings(30, None), adapter=owner, ready=True)
        account = SimpleNamespace(running=True, state="connected", data={"max": state}, cache_dir=tmp_path,
                                  progress=progress, media_ready=ready)
        target = {"account_id": "max", "chat_id": "10", "message_id": "20", "what": "thumb"}
        first = await plugin.download(account, T.MediaDownloadParams(**target, attachment_id="photo:44"))
        second = await plugin.download(account, T.MediaDownloadParams(**target, attachment_id="video:44"))
        assert first.attachment_id == "photo:44" and second.attachment_id == "video:44"
        assert first.path != second.path and not notices
        assert Path(first.path).read_bytes() == b"pic" and Path(second.path).read_bytes() == b"vid"
        with monkeypatch.context() as collision:
            collision.setattr(media.uuid, "uuid4", lambda: SimpleNamespace(hex=Path(first.path).stem))
            with pytest.raises(PluginError, match="MAX connection unavailable"):
                await plugin.download(account, T.MediaDownloadParams(**target, attachment_id="video:44"))
        assert Path(first.path).read_bytes() == b"pic" and not notices

        row["attaches"] = [PHOTO]
        legacy = await plugin.download(account, T.MediaDownloadParams(**target))
        assert legacy.attachment_id is None
        assert notices == [(("10", "20"), {"thumb_path": legacy.path})]

    asyncio.run(run())


@pytest.mark.parametrize("variant", ["ok", "reordered", "partial", "duplicate", "bad-source"])
def test_album_sends_one_ordered_message_after_all_sources_close(tmp_path, variant):
    async def run():
        held = []
        writes = []
        events = []
        uploaded = (uploads.Uploaded("PHOTO", 44, {"_type": "PHOTO", "photoToken": PHOTO["photoToken"]}),
                    uploads.Uploaded("VIDEO", 44, {"_type": "VIDEO", "videoId": 44, "token": VIDEO["token"], "videoType": 0}))

        async def invoke(opcode, payload):
            assert opcode == Opcode.MSG_SEND and all(handle.closed for handle in held)
            writes.append(payload)
            row = dict(ROW, cid=payload["message"]["cid"])
            row["attaches"] = {"reordered": [VIDEO, PHOTO], "partial": [PHOTO],
                               "duplicate": [PHOTO, PHOTO]}.get(variant, [PHOTO, VIDEO])
            return SimpleNamespace(payload={"chatId": 10, "message": row})

        owner = adapter(invoke, SimpleNamespace(identity={}, save_identity=lambda: None))

        async def upload(source, progress, current):
            index = len(held)
            held.append(source[0])
            assert source[3] == ("photo", "video")[index]
            current()
            await progress(source[1].st_size, source[1].st_size)
            return uploaded[index]

        async def progress(done, total, **_):
            assert 0 < done <= total

        async def upsert(rows):
            events.extend(rows)

        owner.upload = upload
        plugin = MaxPlugin()
        plugin.manifest = SimpleNamespace(id="max", api_version=plugin.api_version)
        plugin.core_api_version = (1, 17, 0)
        assert "send.album" not in plugin.get_capabilities()
        assert "media.attachments" not in plugin.get_capabilities()
        plugin.core_api_version = (1, 18, 0)
        assert plugin.get_capabilities()["send.album"] == {"max": 10, "layout": "single_message"}
        assert plugin.get_capabilities()["media.attachments"] is True
        state = Runtime(owner.store, Settings(30, None), adapter=owner, ready=True)
        account = SimpleNamespace(running=True, state="connected", data={"max": state},
                                  progress=progress, messages_upsert=upsert)
        photo = tmp_path / "photo"
        photo.write_bytes(b"\xff\xd8\xffx")
        video = tmp_path / "video"
        video.write_bytes(b"bad" if variant == "bad-source" else b"\x00\x00\x00\x18ftypisom")
        params = T.MessagesSendAlbumParams(account_id="max", chat_id="10", caption="literal",
                                          items=[T.AlbumItem(path=str(photo)), T.AlbumItem(path=str(video))])
        if variant == "ok":
            result = await plugin.send_album(account, params)
            assert [message.id for message in result["messages"]] == ["20"]
            assert events == result["messages"]
        else:
            with pytest.raises(PluginError) as error:
                await plugin.send_album(account, params)
            assert not events
            if variant == "bad-source":
                assert error.value.code == "INVALID_PARAMS" and not held and not writes
                return
            assert error.value.code == "NETWORK" and error.value.data == {"outcome": "unknown", "retry_safe": False}
        assert len(writes) == 1
        assert writes[0]["message"]["attaches"] == [item.payload for item in uploaded]

    asyncio.run(run())


@pytest.mark.parametrize("bytes_returned, expected, success", [(b"abc", 3, True), (b"ab", 3, False), (b"abcd", 3, False)])
def test_download_publishes_only_complete_files(tmp_path, monkeypatch, bytes_returned, expected, success):
    async def run():
        class Content:
            async def iter_chunked(self, size):
                yield bytes_returned

        @asynccontextmanager
        async def get(url, allow_redirects):
            assert url == "https://cdn.example.invalid/file" and not allow_redirects
            yield SimpleNamespace(status=200, headers={}, content_type="application/octet-stream",
                                  content_length=None, content=Content())

        @asynccontextmanager
        async def session():
            yield SimpleNamespace(get=get)

        monkeypatch.setattr(media, "session", session)
        operation = media.download(tmp_path, media.Source("https://cdn.example.invalid/file", "file", expected), lambda: None)
        if success:
            result = await operation
            assert result.bytes == expected
            assert (tmp_path / "max-media").joinpath(result.path.split("/")[-1]).read_bytes() == bytes_returned
        else:
            with pytest.raises(PluginError):
                await operation
            assert list((tmp_path / "max-media").iterdir()) == []

    asyncio.run(run())


def bounded_plugin(core_version="1.19.0"):
    plugin = MaxPlugin()
    root = Path(__file__).resolve().parents[1]
    plugin._load_manifest(root)
    plugin.init_params = T.InitializeParams(api_version=core_version, core_version="fixture",
                                           plugin_dir=str(root), locale="en-US", log_level="debug")
    plugin.core_api_version = tuple(map(int, core_version.split("+")[0].split("-")[0].split(".")))
    return plugin


@pytest.mark.parametrize("version,enabled", [
    ("1.18.0", False), ("1.19.0-rc.1", False), ("1.20.0-alpha", False), ("1.19.0+build", True),
])
def test_bounded_media_requires_stable_core_and_own_manifest(version, enabled):
    plugin = bounded_plugin(version)
    assert (plugin.get_capabilities().get(media.BOUNDED_CAPABILITY) is True) == enabled
    plugin.api_version = plugin.manifest.api_version = "1.18.0"
    assert media.BOUNDED_CAPABILITY not in plugin.get_capabilities()


@pytest.mark.parametrize("variant", ["oversize", "zero", "coerced", "unknown", "wrong-row", "album", "thumb"])
def test_bounded_max_rejects_unverified_native_size_before_opening_http(tmp_path, monkeypatch, variant):
    async def exercise():
        calls = []
        sizes = {"oversize": 4, "zero": 0, "coerced": "3"}
        part = dict(FILE, size=sizes.get(variant, 3)) if variant != "unknown" else PHOTO
        message = dict(ROW, attaches=[part], id=21 if variant == "wrong-row" else 20)

        async def invoke(opcode, payload):
            calls.append(opcode)
            assert opcode == Opcode.MSG_GET
            return SimpleNamespace(payload={"messages": [message]})

        def unexpected_http():
            pytest.fail("The bounded request opened HTTP without a known allowed size")

        monkeypatch.setattr(media, "session", unexpected_http)
        owner = adapter(invoke)
        state = Runtime(owner.store, Settings(30, None), adapter=owner, ready=True)
        account = SimpleNamespace(running=True, state="connected", data={"max": state}, cache_dir=tmp_path,
                                  progress=AsyncMock(), media_ready=AsyncMock())
        params = T.MediaDownloadParams(account_id="max", chat_id="10", message_id="20", max_bytes=3,
                                      what="thumb" if variant == "thumb" else "full",
                                      attachment_id="photo:44" if variant == "album" else None)
        with pytest.raises(PluginError):
            await bounded_plugin().download(account, params)
        assert calls == ([] if variant in ("album", "thumb") else [Opcode.MSG_GET])
        assert not list(tmp_path.iterdir())
        account.progress.assert_not_awaited()
        account.media_ready.assert_not_awaited()

    asyncio.run(exercise())


@pytest.mark.parametrize("version", ["1.19.0", "1.20.0"])
@pytest.mark.parametrize("variant", ["manual", "bounded", "header", "partial", "body"])
def test_bounded_max_checks_headers_and_writes_only_the_exact_native_size(tmp_path, monkeypatch, variant, version):
    async def exercise():
        calls, reads = [], []

        async def invoke(opcode, payload):
            calls.append(opcode)
            if opcode == Opcode.MSG_GET:
                return SimpleNamespace(payload={"messages": [ROW]})
            assert opcode == Opcode.FILE_DOWNLOAD
            return SimpleNamespace(payload={"url": "https://cdn.example.invalid/file", "unsafe": False})

        class Content:
            async def iter_chunked(self, size):
                reads.append(size)
                yield b"abc"
                if variant == "body":
                    yield b"x"

        @asynccontextmanager
        async def get(url, allow_redirects):
            assert not allow_redirects and url == "https://cdn.example.invalid/file"
            headers = {"Content-Range": "bytes 0-2/9"} if variant == "partial" else {}
            yield SimpleNamespace(status=200, headers=headers, content_type="application/octet-stream",
                                  content_length=4 if variant == "header" else None, content=Content())

        @asynccontextmanager
        async def session():
            yield SimpleNamespace(get=get)

        monkeypatch.setattr(media, "session", session)
        owner = adapter(invoke)
        state = Runtime(owner.store, Settings(30, None), adapter=owner, ready=True)
        account = SimpleNamespace(running=True, state="connected", data={"max": state}, cache_dir=tmp_path,
                                  progress=AsyncMock(), media_ready=AsyncMock())
        params = T.MediaDownloadParams(account_id="max", chat_id="10", message_id="20", what="full",
                                      max_bytes=None if variant == "manual" else 3)
        plugin = bounded_plugin(version)
        if variant in ("manual", "bounded"):
            result = await plugin.download(account, params)
            assert result.bytes == 3 and Path(result.path).read_bytes() == b"abc"
            account.progress.assert_awaited_once_with(3, 3, direction="download")
        else:
            with pytest.raises(PluginError):
                await plugin.download(account, params)
            assert not list(tmp_path.glob("max-media/*"))
            if variant != "body":
                account.progress.assert_not_awaited()
        assert reads == ([] if variant in ("header", "partial") else [media.CHUNK_BYTES])
        assert calls == [Opcode.MSG_GET, Opcode.FILE_DOWNLOAD]
        account.media_ready.assert_not_awaited()

    asyncio.run(exercise())


@pytest.mark.parametrize("version,enabled", [
    ("1.19.0", False), ("1.20.0", True), ("1.20.0+build", True),
    ("1.20.0-rc.1", False), ("1.21.0", True), ("2.0.0", False),
])
def test_bounded_http_requires_stable_core_and_genuine_max(version, enabled):
    plugin = bounded_plugin(version)
    assert (plugin.get_capabilities().get(media.HTTP_BOUNDED_CAPABILITY) is True) == enabled
    if enabled:
        assert plugin.get_capabilities()[media.BOUNDED_CAPABILITY] is True
    plugin.adapter_factory = lambda *args: None
    assert media.HTTP_BOUNDED_CAPABILITY not in plugin.get_capabilities()
    plugin.adapter_factory = PyMaxAdapter
    plugin.manifest.id = "synthetic"
    assert media.HTTP_BOUNDED_CAPABILITY not in plugin.get_capabilities()
    plugin.manifest.id = "max"
    plugin.api_version = plugin.manifest.api_version = "1.19.0"
    assert media.HTTP_BOUNDED_CAPABILITY not in plugin.get_capabilities()


AUDIO = {"_type": "AUDIO", "audioId": 45, "duration": 375, "token": "synthetic-audio"}


def bounded_http_fixture(tmp_path, row, source_response=None, version="1.20.0"):
    calls = []

    async def invoke(opcode, payload):
        calls.append((opcode, payload))
        if opcode == Opcode.MSG_GET:
            assert payload == {"chatId": 10, "messageIds": [20]}
            return SimpleNamespace(payload={"messages": [row]})
        assert source_response is not None
        return SimpleNamespace(payload=source_response)

    owner = adapter(invoke)
    state = Runtime(owner.store, Settings(30, None), adapter=owner, ready=True)
    account = SimpleNamespace(running=True, state="connected", data={"max": state}, cache_dir=tmp_path,
                              progress=AsyncMock(), media_ready=AsyncMock())
    return bounded_plugin(version), owner, account, calls


def mock_http(monkeypatch, get):
    @asynccontextmanager
    async def opened():
        yield SimpleNamespace(get=get)

    monkeypatch.setattr(media, "session", opened)


def bounded_request(*, attachment=None):
    return T.MediaDownloadParams(account_id="max", chat_id="10", message_id="20", what="full",
                                 max_bytes=3, attachment_id=attachment)


@pytest.mark.parametrize("kind,album", [("photo", False), ("video", False), ("audio", False),
                                       ("photo", True), ("video", True)])
def test_bounded_http_download_uses_authenticated_source_and_exact_body(tmp_path, monkeypatch, kind, album):
    async def exercise():
        part = {"photo": PHOTO, "video": VIDEO, "audio": AUDIO}[kind]
        row = dict(ROW, attaches=[PHOTO, VIDEO] if album else [part])
        source_url = PHOTO["baseUrl"] if kind == "photo" else f"https://cdn.example.invalid/{kind}"
        source_response = None if kind == "photo" else {
            "chatId": 10, "messageId": 20,
            **({"videoId": 44, "MP4_720": source_url} if kind == "video" else {"audioId": 45, "opus": source_url}),
        }
        plugin, _, account, calls = bounded_http_fixture(tmp_path, row, source_response)
        visits = []
        mime = {"photo": "image/jpeg", "video": "video/mp4", "audio": "audio/ogg"}[kind]
        final = "https://redirect.example.invalid/full"

        class Content:
            async def iter_chunked(self, size):
                assert size == media.CHUNK_BYTES
                yield b"a"
                yield b"bc"

        @asynccontextmanager
        async def get(url, allow_redirects, headers):
            assert not allow_redirects and headers == {"Accept-Encoding": "identity"}
            visits.append(url)
            assert not list(tmp_path.iterdir())
            if url == source_url:
                yield SimpleNamespace(status=307, headers={"Location": final})
            else:
                assert url == final
                yield SimpleNamespace(status=200, headers={}, content_type=mime, content_length=3,
                                      raw_headers=((b"Content-Length", b"3"), (b"CoNtEnT-EnCoDiNg", b"IDENTITY")),
                                      content=Content())

        mock_http(monkeypatch, get)
        selected = f"{kind}:44" if album else None
        result = await plugin.download(account, bounded_request(attachment=selected))
        assert result.attachment_id == selected and result.bytes == 3 and result.mime == mime
        assert Path(result.path).read_bytes() == b"abc" and visits == [source_url, final]
        assert list((tmp_path / "max-media").iterdir()) == [Path(result.path)]
        assert calls[0] == (Opcode.MSG_GET, {"chatId": 10, "messageIds": [20]})
        expected = {
            "photo": [],
            "video": [(Opcode.VIDEO_PLAY, {"chatId": 10, "messageId": 20, "videoId": 44, "token": VIDEO["token"]})],
            "audio": [(Opcode.AUDIO_PLAY, {"chatId": 10, "messageId": 20, "audioId": 45, "token": AUDIO["token"]})],
        }
        assert calls[1:] == expected[kind]
        assert [call.args for call in account.progress.await_args_list] == [(1, 3), (3, 3)]
        account.media_ready.assert_not_awaited()

    asyncio.run(exercise())


@pytest.mark.parametrize("status,raw_headers,framed_length", [
    (200, (), None),
    (200, ((b"Content-Length", b"3"), (b"content-length", b"3")), 3),
    (200, ((b"Content-Length", b"3,3"),), 3),
    (200, ((b"Content-Length", b"03"),), 3),
    (200, ((b"Content-Length", b"3 "),), 3),
    (200, ((b"Content-Length", b"+3"),), 3),
    (200, ((b"Content-Length", b"0"),), 0),
    (200, ((b"Content-Length", b"4"),), 4),
    (200, ((b"Content-Length", b"3"),), 2),
    (200, ((b"Content-Length", b"3"), (b"CoNtEnT-RaNgE", b"bytes 0-2/9")), 3),
    (200, ((b"Content-Length", b"3"), (b"Transfer-Encoding", b"identity")), 3),
    (200, ((b"Content-Length", b"3"), (b"Content-Encoding", b"gzip")), 3),
    (200, ((b"Content-Length", b"3"), (b"Content-Encoding", b"identity"), (b"content-encoding", b"identity")), 3),
    (206, ((b"Content-Length", b"3"),), 3),
])
def test_bounded_http_rejects_bad_headers_before_cache(tmp_path, monkeypatch, status, raw_headers, framed_length):
    async def exercise():
        plugin, _, account, _ = bounded_http_fixture(tmp_path, dict(ROW, attaches=[PHOTO]))

        @asynccontextmanager
        async def get(url, allow_redirects, headers):
            assert url == PHOTO["baseUrl"] and not allow_redirects and headers == {"Accept-Encoding": "identity"}
            yield SimpleNamespace(status=status, headers={}, raw_headers=raw_headers,
                                  content_type="image/jpeg", content_length=framed_length)

        mock_http(monkeypatch, get)
        with pytest.raises(PluginError):
            await plugin.download(account, bounded_request())
        assert not list(tmp_path.iterdir())
        account.progress.assert_not_awaited()
        account.media_ready.assert_not_awaited()

    asyncio.run(exercise())


@pytest.mark.parametrize("variant", ["truncated", "excess", "source-revoked", "abandoned", "https-redirect"])
def test_bounded_http_never_publishes_partial_or_revoked_media(tmp_path, monkeypatch, variant):
    async def exercise():
        plugin, owner, account, _ = bounded_http_fixture(tmp_path, dict(ROW, attaches=[PHOTO]))
        started = asyncio.Event()

        class Content:
            async def iter_chunked(self, size):
                yield b"ab"
                if variant == "abandoned":
                    started.set()
                    await asyncio.Event().wait()
                elif variant == "source-revoked":
                    owner._profile_epoch += 1
                    yield b"c"
                elif variant == "excess":
                    yield b"cd"

        @asynccontextmanager
        async def get(url, allow_redirects, headers):
            assert url == PHOTO["baseUrl"] and not allow_redirects
            if variant == "https-redirect":
                yield SimpleNamespace(status=302, headers={"Location": "http://cdn.example.invalid/full"})
            else:
                yield SimpleNamespace(status=200, headers={}, raw_headers=((b"Content-Length", b"3"),),
                                      content_type="image/jpeg", content_length=3, content=Content())

        mock_http(monkeypatch, get)
        if variant == "abandoned":
            task = asyncio.create_task(plugin.download(account, bounded_request()))
            await asyncio.wait_for(started.wait(), 2)
            task.cancel()
            with pytest.raises(asyncio.CancelledError):
                await task
            await asyncio.gather(*account.data["max"].media_tasks, return_exceptions=True)
        else:
            with pytest.raises(PluginError):
                await plugin.download(account, bounded_request())
        assert not list(tmp_path.glob("max-media/*"))
        account.media_ready.assert_not_awaited()

    asyncio.run(exercise())


@pytest.mark.parametrize("variant", [
    "wrong-message", "wrong-chat", "wrong-item", "duplicate-item", "unselected-album", "album-alias",
    "coerced-photo-id", "coerced-file-size", "contradictory-video-source", "older-core",
])
def test_bounded_http_refuses_unconfirmed_native_source_before_opening_http(tmp_path, monkeypatch, variant):
    async def exercise():
        row = dict(ROW, attaches=[PHOTO])
        attachment, response = None, None
        if variant == "wrong-message":
            row["id"] = 21
        elif variant == "wrong-chat":
            row["chatId"] = 11
        elif variant in ("wrong-item", "duplicate-item", "unselected-album", "album-alias", "older-core"):
            row["attaches"] = {
                "duplicate-item": [PHOTO, PHOTO],
                "album-alias": [dict(PHOTO, photo_id=45), VIDEO],
            }.get(variant, [PHOTO, VIDEO])
            if variant != "unselected-album":
                attachment = "photo:999" if variant == "wrong-item" else "photo:44"
        elif variant == "coerced-photo-id":
            row["attaches"] = [dict(PHOTO, photoId=True)]
        elif variant == "coerced-file-size":
            row["attaches"] = [dict(FILE, size="3")]
        else:
            row["attaches"] = [VIDEO]
            response = {"videoId": 45, "MP4_720": "https://cdn.example.invalid/video"}
        version = "1.19.0" if variant == "older-core" else "1.20.0"
        plugin, _, account, calls = bounded_http_fixture(tmp_path, row, response, version)

        def unexpected_http():
            pytest.fail("The bounded request opened HTTPS without the original scope")

        monkeypatch.setattr(media, "session", unexpected_http)
        with pytest.raises(PluginError):
            await plugin.download(account, bounded_request(attachment=attachment))
        opcodes = [] if variant == "older-core" else [Opcode.MSG_GET]
        if variant == "contradictory-video-source":
            opcodes.append(Opcode.VIDEO_PLAY)
        assert [opcode for opcode, _ in calls] == opcodes
        assert not list(tmp_path.iterdir())

    asyncio.run(exercise())

def test_media_targets_disallow_ambient_or_private_destinations():
    for url in ("http://cdn.example.invalid", "https://127.0.0.1/", "https://[::1]/", "https://user@cdn.example.invalid/",
                "https://cdn.example.invalid:42/", "https://cdn.example.invalid/#path"):
        with pytest.raises(PluginError):
            media.https_url(url)
    assert media.https_url("https://cdn.example.invalid/file?secret=signed")
    for address in ("127.0.0.1", "192.168.1.1", "169.254.169.254", "224.0.0.1", "::ffff:127.0.0.1"):
        assert not media.public_address(address)
    assert media.public_address("93.184.216.34")


def test_upload_opens_a_held_regular_file_and_closes_it(tmp_path):
    source = tmp_path / "original"
    source.write_bytes(b"abc")
    other = tmp_path / "link"
    other.symlink_to(source)
    params = T.MessagesSendFileParams(account_id="owner", chat_id="10", path=str(source), filename="original.bin")
    with uploads.upload_source(params) as selected:
        handle, info, filename, kind = selected.handle, selected.info, selected.name, selected.kind
        assert handle.read() == b"abc" and info.st_size == 3 and filename == "original.bin" and kind == "document"
    assert handle.closed
    params.path = str(other)
    with pytest.raises(PluginError):
        with uploads.upload_source(params):
            pytest.fail("the source symlink was followed")


def test_selected_mp4_uses_original_video_upload_and_attachment_receipt(tmp_path, monkeypatch):
    async def run():
        source = tmp_path / "fixture.mp4"
        data = b"\0\0\0\x10ftypmp42\0\0\0\0"
        source.write_bytes(data)
        params = T.MessagesSendFileParams(account_id="owner", chat_id="10", path=str(source), kind="video")
        calls, progress = [], []

        async def invoke(opcode, payload):
            calls.append(opcode)
            if opcode == Opcode.VIDEO_UPLOAD:
                return SimpleNamespace(payload={"info": [{"videoId": 44, "token": "synthetic",
                                                          "url": "https://cdn.example.invalid/video"}]})
            assert opcode == Opcode.MSG_SEND
            native = payload["message"]
            assert native["attaches"] == [{"_type": "VIDEO", "videoId": 44, "token": "synthetic", "videoType": 0}]
            return SimpleNamespace(payload={"chatId": 10, "message": dict(ROW, cid=native["cid"], attaches=[
                {"_type": "VIDEO", "videoId": 44, "videoType": 0, "width": 320, "height": 180,
                 "thumbnail": "https://cdn.example.invalid/preview", "token": "synthetic"}])})

        owner = adapter(invoke, SimpleNamespace(identity={}, save_identity=lambda: None))
        owner.client._app.api = SimpleNamespace(uploads=SimpleNamespace(ssl_ctx=None))

        @asynccontextmanager
        async def post(url, data, headers, ssl, allow_redirects):
            assert url == "https://cdn.example.invalid/video" and not allow_redirects and ssl is None
            assert headers["Content-Range"] == "bytes 0-15/16"
            assert b"".join([part async for part in data]) == source.read_bytes()
            owner._observe_upload({"videoId": 45})
            assert not owner._upload_ready[("videoId", 44)].done()
            owner._observe_upload({"videoId": 44})

            async def close():
                return None

            yield SimpleNamespace(status=200, wait_for_close=close)

        @asynccontextmanager
        async def session(*, timeout):
            assert timeout == 420
            yield SimpleNamespace(post=post)

        async def observed(done, total):
            progress.append((done, total))

        monkeypatch.setattr(media, "session", session)
        with uploads.upload_source(params) as held:
            attachment = await owner.upload(held, observed, lambda: None)
        assert held[0].closed and not owner._upload_ready
        confirmed = await owner.send_attachment(10, "literal", None, attachment)
        assert confirmed.media.kind == "video" and confirmed.media.width == 320
        assert calls == [Opcode.VIDEO_UPLOAD, Opcode.MSG_SEND] and progress == [(16, 16)]

    asyncio.run(run())
