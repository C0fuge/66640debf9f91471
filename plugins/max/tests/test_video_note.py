"""Original pinned round-video upload and single-write receipt, without network."""
import asyncio
from contextlib import asynccontextmanager, contextmanager
from pathlib import Path
from types import SimpleNamespace

import pytest
from contact_hub_sdk import PluginError, types as T
from pymax import VideoNote
from pymax.connection import ConnectionManager
from pymax.exceptions import ApiError
from pymax.protocol import Command, InboundFrame, Opcode, OutboundFrame
from pymax.protocol.tcp import TcpProtocol
from pymax.protocol.ws import WsProtocol

from max_plugin import media, uploads
from max_plugin.adapter import PyMaxAdapter
from max_plugin.plugin import MaxPlugin, Runtime
from max_plugin.settings import Settings

TOKEN = "synthetic-round-video-token"
STAMP = 1767225600123


def configured_plugin():
    plugin = MaxPlugin()
    plugin.manifest = SimpleNamespace(id="max", api_version=plugin.api_version)
    plugin.core_api_version = (1, 18, 0)
    return plugin


def test_round_video_capability_requires_original_pinned_library_and_manifest(monkeypatch):
    import pymax

    plugin = configured_plugin()
    assert VideoNote.__module__ == "pymax.files.video"
    assert plugin.get_capabilities()["send.video_note"] is True
    monkeypatch.setattr(pymax, "__version__", "synthetic-other-version")
    assert "send.video_note" not in plugin.get_capabilities()


@pytest.mark.parametrize("variant", ["ok", "reply", "optional-thumbhash", "optional-duration", "tcp-binary-thumbhash", "ws-binary-thumbhash",
                                     "wrong-upload-opcode", "wrong-send-opcode",
                                     "bad-thumbhash", "duplicate-thumbhash", "oversized-receipt", "bad-http-shape",
                                     "wrong-http-identity", "http-error", "negative-upload", "changed-source", "disconnect",
                                     "wrong-kind", "wrong-id", "wrong-token", "wrong-shape", "wrong-chat", "wrong-reply",
                                     "wrong-duration", "not-ready", "invalid-mp4", "as-file", "bad-duration"])
def test_native_round_video_http_then_one_exact_video_note(tmp_path, monkeypatch, variant):
    from contact_hub_sdk.round_video import round_video_metadata

    async def run():
        calls, progress, events, sources, posts = [], [], [], [], []
        fixture = Path(__file__).resolve().parents[3] / "sdk/python/tests/fixtures/webkitgtk-round-video.mp4"
        original = fixture.read_bytes()
        selected = tmp_path / "recording.mp4"
        selected.write_bytes(b"not a container" if variant == "invalid-mp4" else original)
        size = len(original)
        with fixture.open("rb") as sample:
            metadata = round_video_metadata(sample, size)
        assert (metadata.width, metadata.height, metadata.duration_ms, metadata.duration_seconds) == (360, 360, 709, 1)
        reply = variant in {"reply", "wrong-reply"}
        link = {"type": "REPLY", "messageId": 19} if reply else None
        protocol = WsProtocol() if variant == "ws-binary-thumbhash" else TcpProtocol()
        connection = ConnectionManager(reader=None, transport=None, protocol=protocol)
        opaque_thumbhash = variant in {"tcp-binary-thumbhash", "ws-binary-thumbhash"}

        async def invoke(opcode, payload):
            calls.append(opcode)
            outbound = OutboundFrame(ver=protocol.version, opcode=opcode, cmd=Command.REQUEST, seq=len(calls), payload=payload)
            serialized = connection.protocol.encode(outbound)
            decoded = connection.protocol.decode(serialized)
            assert (decoded.opcode, decoded.cmd, decoded.seq, decoded.payload) == (opcode, Command.REQUEST, len(calls), payload)
            if opcode == Opcode.VIDEO_UPLOAD:
                assert payload == {"count": 1, "type": 1, "uploaderType": 1, "profile": False}
                result = {"info": [{"videoId": 44, "token": TOKEN, "url": "https://cdn.example.invalid/round"}]}
                physical = Opcode.MSG_GET if variant == "wrong-upload-opcode" else opcode
                return InboundFrame(opcode=physical, cmd=Command.RESPONSE, seq=1, payload=result)

            assert opcode == Opcode.MSG_SEND and sources and all(handle.closed for handle in sources)
            sent = payload["message"]
            assert payload == {"chatId": 10, "notify": True, "message": sent}
            assert sent["text"] == "literal" and sent["elements"] == [] and sent.get("link") == link
            note = {"_type": "VIDEO", "videoType": 1, "duration": metadata.duration_ms, "token": TOKEN}
            if variant not in {"optional-thumbhash", "ws-binary-thumbhash"}:
                note["thumbhash"] = b"\x80\xff\x00" if opaque_thumbhash else b"xy"
            assert sent["attaches"] == [note]
            if variant == "not-ready":
                raise ApiError(opcode=opcode.value, error="attachment.not.ready")
            attachment = {"_type": "VIDEO", "videoType": 1, "videoId": 44, "token": TOKEN,
                          "width": metadata.width, "height": metadata.height, "duration": metadata.duration_ms,
                          "thumbnail": "https://cdn.example.invalid/preview"}
            if variant == "optional-duration":
                attachment.pop("duration")
            elif variant == "wrong-kind":
                attachment["videoType"] = 0
            elif variant == "wrong-id":
                attachment["videoId"] = 45
            elif variant == "wrong-token":
                attachment["token"] = "foreign"
            elif variant == "wrong-duration":
                attachment["duration"] += 1
            elif variant == "wrong-shape":
                attachment["height"] -= 1
            row = {"id": 20, "sender": 1, "type": "USER", "time": STAMP, "text": "literal",
                   "cid": None, "chatId": 11 if variant == "wrong-chat" else None, "attaches": [attachment]}
            if reply:
                row["link"] = {"type": "REPLY", "chatId": 10,
                               "message": {"id": 18 if variant == "wrong-reply" else 19, "sender": 2,
                                           "time": STAMP - 1, "type": "USER", "text": "prior"}}
            physical = Opcode.MSG_GET if variant == "wrong-send-opcode" else opcode
            return InboundFrame(opcode=physical, cmd=Command.RESPONSE, seq=2, payload=row)

        store = SimpleNamespace(identity={}, save_identity=lambda: None)
        owner = PyMaxAdapter(None, store, Settings(30, None), None)
        owner.me = 1
        owner._profile_active = True
        owner.client = SimpleNamespace(_app=SimpleNamespace(invoke=invoke, connection=connection,
                                      api=SimpleNamespace(uploads=SimpleNamespace(ssl_ctx=None))))

        @asynccontextmanager
        async def post(url, data, headers, ssl, allow_redirects):
            posts.append(url)
            assert url == "https://cdn.example.invalid/round" and not allow_redirects and ssl is None
            assert headers == {"Content-Disposition": "attachment; filename=recording.mp4",
                               "Content-Length": str(size), "Content-Range": f"bytes 0-{size - 1}/{size}",
                               "Content-Type": "application/octet-stream", "Connection": "keep-alive"}
            assert b"".join([part async for part in data]) == original
            owner._observe_upload({"videoId": 45, "error": "synthetic"})
            owner._observe_upload({"audioId": 44, "error": "synthetic"})
            assert not owner._upload_ready[("videoId", 44)].done()
            if variant == "negative-upload":
                owner._observe_upload({"videoId": 44, "error": "synthetic"})
            body = {"optional-thumbhash": b"{}", "bad-thumbhash": b'{"thumbhash":"--?"}',
                    "duplicate-thumbhash": b'{"thumbhash":"eHk","thumbhash":null}', "oversized-receipt": b" " * 65537,
                    "bad-http-shape": b"[]", "wrong-http-identity": b'{"videoId":45,"thumbhash":"eHk"}'}.get(
                        variant, b'{"videoId":44,"thumbhash":"gP8A"}' if opaque_thumbhash
                        else b'{"videoId":44,"thumbhash":"eHk"}')

            async def parts(chunk_size):
                for offset in range(0, len(body), chunk_size):
                    yield body[offset:offset + chunk_size]

            async def close():
                if variant == "changed-source":
                    selected.write_bytes(original + b"changed")
                if variant == "disconnect":
                    state.ready = False
                    state.generation += 1

            yield SimpleNamespace(status=500 if variant == "http-error" else 200,
                                  content=SimpleNamespace(iter_chunked=parts), wait_for_close=close)

        @asynccontextmanager
        async def session(*, timeout):
            assert timeout == 420
            yield SimpleNamespace(post=post)

        async def observed(done, total, **kwargs):
            progress.append((done, total, kwargs))

        async def upsert(rows):
            events.extend(rows)

        original_source = uploads.upload_source

        @contextmanager
        def track_source(params):
            with original_source(params) as source:
                sources.append(source.handle)
                yield source

        monkeypatch.setattr(media, "session", session)
        monkeypatch.setattr(uploads, "upload_source", track_source)
        plugin = configured_plugin()
        state = Runtime(store, Settings(30, None), adapter=owner, ready=True)
        account = SimpleNamespace(running=True, state="connected", data={"max": state}, progress=observed,
                                  messages_upsert=upsert)
        params = T.MessagesSendFileParams(account_id="max", chat_id="10", path=str(selected), kind="video_note",
                                         duration=metadata.duration_seconds + (variant == "bad-duration"), mime="video/mp4",
                                         as_file=True if variant == "as-file" else None, caption="literal",
                                         reply_to=T.ReplyTarget(message_id="19") if reply else None)
        if variant in {"ok", "reply", "optional-thumbhash", "optional-duration", "tcp-binary-thumbhash", "ws-binary-thumbhash"}:
            result = (await plugin.send_file(account, params))["message"]
            assert (result.id, result.chat_id, result.media.kind, result.media.duration) == (
                "20", "10", "video_note", metadata.duration_seconds,
            )
            if reply:
                assert (result.reply_to.chat_id, result.reply_to.message_id) == ("10", "19")
            assert events == [result] and progress[-1] == (size, size, {"direction": "upload"})
            expected_calls = [Opcode.VIDEO_UPLOAD, Opcode.MSG_SEND]
        else:
            with pytest.raises(PluginError) as caught:
                await plugin.send_file(account, params)
            assert not events
            if variant in {"invalid-mp4", "as-file", "bad-duration"}:
                assert not posts and caught.value.code == "INVALID_PARAMS"
                expected_calls = []
            elif variant == "wrong-upload-opcode":
                assert not posts and not progress and not (caught.value.data or {}).get("outcome")
                expected_calls = [Opcode.VIDEO_UPLOAD]
            elif variant in {"bad-thumbhash", "duplicate-thumbhash", "oversized-receipt", "bad-http-shape",
                             "wrong-http-identity", "http-error", "negative-upload", "changed-source", "disconnect"}:
                assert len(posts) == 1 and not (caught.value.data or {}).get("outcome")
                expected_calls = [Opcode.VIDEO_UPLOAD]
            else:
                assert len(posts) == 1 and caught.value.code == "NETWORK"
                assert caught.value.data == {"outcome": "unknown", "retry_safe": False}
                expected_calls = [Opcode.VIDEO_UPLOAD, Opcode.MSG_SEND]
        assert calls == expected_calls and not owner._upload_ready and all(handle.closed for handle in sources)

    asyncio.run(run())
