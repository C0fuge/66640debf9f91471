"""Synthetic native media and file transfer checks with no real network."""
import asyncio
from contextlib import asynccontextmanager
from types import SimpleNamespace

import pytest
from contact_hub_sdk import PluginError
from contact_hub_sdk import types as T
from pymax.protocol import Opcode

from max_plugin import media, uploads
from max_plugin.adapter import PyMaxAdapter
from max_plugin.settings import Settings


FILE = {"_type": "FILE", "fileId": 44, "name": "fixture.bin", "size": 3, "token": "synthetic"}
ROW = {"id": 20, "chatId": 10, "sender": 1, "time": 1767225600123, "type": "USER", "text": "literal",
       "attaches": [FILE]}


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
    with uploads.upload_source(params) as (handle, info, filename, kind, _):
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
