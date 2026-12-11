"""Locked native MAX voice wire and source proof, with synthetic network frames."""
import asyncio
import io
from contextlib import asynccontextmanager, contextmanager
from struct import pack
from types import SimpleNamespace
from urllib.parse import quote

import pytest
from contact_hub_sdk import InvalidParams, PluginError, types as T
from pymax import Voice
from pymax.exceptions import ApiError
from pymax.protocol import Command, InboundFrame, Opcode

from max_plugin import media, uploads, voice
from max_plugin.adapter import PyMaxAdapter
from max_plugin.plugin import MaxPlugin, Runtime
from max_plugin.settings import Settings

PRESKIP = 312
SAMPLES = 69_601
NATIVE_MS = 1451
STAMP = 1767225600123
TOKEN = "synthetic-voice-token"


def ogg_page(flags, granule, sequence, packets, serial=7):
    page = bytearray(b"OggS" + pack("<BBQIIIB", 0, flags, granule, serial, sequence, 0, len(packets))
                     + bytes(map(len, packets)) + b"".join(packets))
    checksum = 0
    for byte in page:
        checksum ^= byte << 24
        for _ in range(8):
            checksum = ((checksum << 1) ^ (0x04C11DB7 if checksum & 0x80000000 else 0)) & 0xffffffff
    page[22:26] = pack("<I", checksum)
    return bytes(page)


def recording(*, serial=7, samples=SAMPLES):
    head = b"OpusHead" + pack("<BBHIhB", 1, 1, PRESKIP, 48_000, 0, 0)
    tags = b"OpusTags" + pack("<I", 9) + b"Synthetic" + pack("<I", 0)
    return (ogg_page(2, 0, 0, [head]) + ogg_page(0, 0, 1, [tags])
            + ogg_page(4, PRESKIP + samples, 2, [b"\xf8\xff\xfe"] * 73, serial=serial))


def test_original_voice_duration_uses_end_granule_and_preskip():
    original = recording()
    handle = io.BytesIO(original)
    assert voice.duration_ms(handle, len(original), 2) == NATIVE_MS and handle.tell() == 0
    for bad in (original[:-1], recording(serial=8), recording(samples=0), original + b"trailing"):
        with pytest.raises(InvalidParams):
            voice.duration_ms(io.BytesIO(bad), len(bad), 2)
    with pytest.raises(InvalidParams, match="duration changed"):
        voice.duration_ms(io.BytesIO(original), len(original), 1)


def configured_plugin():
    plugin = MaxPlugin()
    plugin.manifest = SimpleNamespace(id="max", api_version=plugin.api_version)
    plugin.core_api_version = (1, 18, 0)
    return plugin


def test_voice_capability_requires_original_pinned_library_and_manifest(monkeypatch):
    import pymax

    plugin = configured_plugin()
    assert Voice.__module__ == "pymax.files.voice"
    assert plugin.get_capabilities()["send.voice"] is True
    monkeypatch.setattr(pymax, "__version__", "synthetic-other-version")
    assert "send.voice" not in plugin.get_capabilities()


@pytest.mark.parametrize("variant", ["id", "token", "reply", "flat-scoped", "wrapped", "flat-null", "wrapped-null", "reply-null",
                                     "wrong-chat", "wrong-cid", "wrong-wrapped-chat", "wrong-wrapped-cid",
                                     "wrong-sender", "wrong-opcode", "wrong-upload-opcode", "wrong-upload-command", "missing-upload-sequence",
                                     "wrong-kind", "wrong-id", "wrong-token", "wrong-duration", "missing-identity",
                                     "wrong-reply", "not-ready", "negative-upload", "http-error", "bad-destination",
                                     "bad-duration", "as-file", "changed-source", "disconnect"])
def test_native_voice_http_then_at_most_one_exact_audio_send(tmp_path, monkeypatch, variant):
    async def run():
        calls, progress, events, sources, posts = [], [], [], [], []
        original = recording()
        selected = tmp_path / "recording.ogg"
        selected.write_bytes(original)
        size = len(original)
        token = "" if variant == "bad-destination" else TOKEN
        reply = variant in {"reply", "reply-null", "wrong-reply"}
        link = {"type": "REPLY", "messageId": 19} if reply else None

        async def invoke(opcode, payload):
            calls.append(opcode)
            if opcode == Opcode.VIDEO_UPLOAD:
                assert payload == {"count": 1, "type": 2, "uploaderType": 1, "profile": False}
                result = {"info": [{"videoId": 44, "token": token, "url": "https://cdn.example.invalid/voice"}]}
            else:
                assert opcode == Opcode.MSG_SEND and sources and all(handle.closed for handle in sources)
                sent = payload["message"]
                assert payload == {"chatId": 10, "notify": True, "message": sent}
                assert set(sent) == {"text", "cid", "elements", "attaches"} | ({"link"} if reply else set())
                assert sent["text"] == "literal" and sent["elements"] == [] and sent.get("link") == link
                assert sent["attaches"] == [{"_type": "AUDIO", "token": TOKEN, "duration": NATIVE_MS, "wave": bytes(80)}]
                if variant == "not-ready":
                    raise ApiError(opcode=opcode.value, error="attachment.not.ready")
                audio = {"_type": "AUDIO", "duration": NATIVE_MS, "audioId": 44}
                if variant == "token":
                    audio.pop("audioId")
                    audio["token"] = TOKEN
                elif variant == "wrong-id":
                    audio["audioId"] = 45
                elif variant == "wrong-token":
                    audio["token"] = "foreign"
                elif variant == "wrong-duration":
                    audio["duration"] = NATIVE_MS + 1
                elif variant == "wrong-kind":
                    audio = {"_type": "FILE", "fileId": 44, "token": TOKEN, "name": "fixture.bin", "size": size}
                elif variant == "missing-identity":
                    audio.pop("audioId")
                row = {"id": 20, "sender": 1, "type": "USER", "time": STAMP, "text": "literal", "attaches": [audio]}
                if variant in {"flat-scoped", "wrapped"}:
                    row.update(chatId=10, cid=sent["cid"])
                elif variant == "wrong-chat":
                    row["chatId"] = 11
                elif variant == "wrong-cid":
                    row["cid"] = -1
                elif variant in {"flat-null", "wrapped-null", "reply-null"}:
                    row.update(chatId=None, cid=None)
                elif variant == "wrong-sender":
                    row["sender"] = 2
                if reply:
                    row["link"] = {"type": "REPLY", "chatId": 10,
                                   "message": {"id": 18 if variant == "wrong-reply" else 19, "sender": 2,
                                               "time": STAMP - 1, "type": "USER", "text": "prior"}}
                if variant in {"wrapped", "wrapped-null", "wrong-wrapped-chat", "wrong-wrapped-cid"}:
                    result = {"chatId": {"wrapped-null": None, "wrong-wrapped-chat": 11}.get(variant, 10),
                              "cid": {"wrapped-null": None, "wrong-wrapped-cid": -1}.get(variant, sent["cid"]),
                              "message": row}
                else:
                    result = row
            wrong_opcode = ((opcode == Opcode.MSG_SEND and variant == "wrong-opcode")
                            or (opcode == Opcode.VIDEO_UPLOAD and variant == "wrong-upload-opcode"))
            command = Command.EVENT if opcode == Opcode.VIDEO_UPLOAD and variant == "wrong-upload-command" else Command.RESPONSE
            sequence = None if opcode == Opcode.VIDEO_UPLOAD and variant == "missing-upload-sequence" else 1
            return InboundFrame(opcode=Opcode.MSG_GET if wrong_opcode else opcode, cmd=command, seq=sequence, payload=result)

        store = SimpleNamespace(identity={}, save_identity=lambda: None)
        owner = PyMaxAdapter(None, store, Settings(30, None), None)
        owner.me = 1
        owner._profile_active = True
        ua = SimpleNamespace(os_version="OS", device_name="Synthetic", screen="Screen")
        config = SimpleNamespace(app_version="1.2", device=SimpleNamespace(user_agent=ua))
        owner.client = SimpleNamespace(_app=SimpleNamespace(invoke=invoke, config=config,
                                      api=SimpleNamespace(uploads=SimpleNamespace(ssl_ctx=None))))

        @asynccontextmanager
        async def post(url, data, headers, ssl, allow_redirects):
            posts.append(url)
            assert url == "https://cdn.example.invalid/voice" and not allow_redirects and ssl is None
            assert headers == {"Content-Disposition": "attachment; filename=recording.ogg",
                               "Content-Length": str(size), "Content-Range": f"bytes 0-{size - 1}/{size}",
                               "Content-Type": "application/octet-stream", "Connection": "keep-alive",
                               "User-Agent": quote("OKMessages/1.2 (OS; Synthetic; Screen)")}
            assert b"".join([part async for part in data]) == original
            owner._observe_upload({"videoId": 44, "error": "synthetic"})
            owner._observe_upload({"audioId": 45, "error": "synthetic"})
            assert not owner._upload_ready[("audioId", 44)].done()
            if variant == "negative-upload":
                owner._observe_upload({"audioId": 44, "error": "synthetic"})

            async def close():
                if variant == "changed-source":
                    selected.write_bytes(original + b"changed")
                if variant == "disconnect":
                    state.ready = False
                    state.generation += 1

            yield SimpleNamespace(status=500 if variant == "http-error" else 200, wait_for_close=close)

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
        params = T.MessagesSendFileParams(account_id="max", chat_id="10", path=str(selected), kind="voice",
                                         duration=1 if variant == "bad-duration" else 2, mime="audio/ogg",
                                         as_file=True if variant == "as-file" else None, caption="literal",
                                         reply_to=T.ReplyTarget(message_id="19") if reply else None)
        if variant in {"id", "token", "reply", "flat-scoped", "wrapped", "flat-null", "wrapped-null", "reply-null"}:
            confirmed = (await plugin.send_file(account, params))["message"]
            assert (confirmed.id, confirmed.chat_id, confirmed.media.kind, confirmed.media.duration) == ("20", "10", "voice", 2)
            if reply:
                assert (confirmed.reply_to.chat_id, confirmed.reply_to.message_id) == ("10", "19")
            assert events == [confirmed]
            assert progress == [(size, size, {"direction": "upload"})]
            expected_calls = [Opcode.VIDEO_UPLOAD, Opcode.MSG_SEND]
        else:
            with pytest.raises(PluginError) as caught:
                await plugin.send_file(account, params)
            assert not events
            if variant in {"bad-duration", "as-file"}:
                assert caught.value.code == "INVALID_PARAMS"
                expected_calls = []
            elif variant in {"wrong-upload-opcode", "wrong-upload-command", "missing-upload-sequence"}:
                assert not posts and not progress and not (caught.value.data or {}).get("outcome")
                expected_calls = [Opcode.VIDEO_UPLOAD]
            elif variant in {"negative-upload", "http-error", "bad-destination", "changed-source", "disconnect"}:
                assert not (caught.value.data or {}).get("outcome")
                expected_calls = [Opcode.VIDEO_UPLOAD]
            else:
                assert caught.value.code == "NETWORK" and caught.value.data == {"outcome": "unknown", "retry_safe": False}
                expected_calls = [Opcode.VIDEO_UPLOAD, Opcode.MSG_SEND]
        assert calls == expected_calls and not owner._upload_ready and all(handle.closed for handle in sources)

    asyncio.run(run())
