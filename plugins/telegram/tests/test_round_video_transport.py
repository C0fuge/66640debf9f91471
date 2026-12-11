"""Original 1.46 sender, packer and socket write API with an offline stream."""
import asyncio
import logging
from collections import defaultdict
from dataclasses import replace
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from contact_hub_sdk import errors as rpc, types as dto
from telethon import functions as fn, types as tl
from telethon.crypto import AES, AuthKey
from telethon.extensions import BinaryReader
from telethon.network.connection.tcpfull import ConnectionTcpFull, FullPacketCodec
from telethon.network.mtprotosender import MTProtoSender
from telethon.tl.core import GzipPacked
from telethon.tl.core.rpcresult import RpcResult

from stub import NOW, document, row
from telegram_plugin import round_video_transport
from telegram_plugin.plugin import TelegramPlugin

ROUND_FIXTURE = Path(__file__).resolve().parents[3] / "sdk/python/tests/fixtures/webkitgtk-round-video.mp4"


class Writer:
    def __init__(self):
        self.packets = []
        self.ready = asyncio.Event()
        self.flush = asyncio.Event()
        self.closed = False

    def write(self, data):
        assert not self.closed
        self.packets.append(data)
        self.ready.set()

    async def drain(self):
        await self.flush.wait()

    def is_closing(self):
        return self.closed

    def close(self):
        self.closed = True

    async def wait_closed(self):
        assert self.closed

    async def packet(self, index):
        async with asyncio.timeout(1):
            while len(self.packets) <= index:
                self.ready.clear()
                await self.ready.wait()
        return self.packets[index]


class Harness:
    def __init__(self, path):
        self.path = path
        self.loggers = defaultdict(lambda: logging.getLogger("test.round_video"))
        self.sender = MTProtoSender(AuthKey(bytes(range(256))), loggers=self.loggers,
                                    auto_reconnect=False, updates_queue=asyncio.Queue())
        self.held = []
        self.client = SimpleNamespace(_sender=self.sender, upload_file=self.upload_file,
                                      get_input_entity=AsyncMock(return_value=tl.InputPeerUser(17, 0)),
                                      get_messages=AsyncMock())
        round_video_transport.install(self.client)
        assert self.sender._ch_round_video_packer.packer is self.sender._send_queue
        self.plugin = TelegramPlugin()
        self.account = SimpleNamespace(id="owner", state="connected", running=True,
                                       data={"client": self.client}, progress=AsyncMock())
        self.plugin.accounts["owner"] = self.account
        self.intent = dto.MessagesSendFileParams(account_id="owner", chat_id="17", path=str(path),
                                                kind="video_note", mime="video/mp4", duration=1)

    def connect(self, writer=None):
        connection = ConnectionTcpFull("127.0.0.1", 1, 1, loggers=self.loggers)
        connection._reader = asyncio.StreamReader()
        writer = connection._writer = writer if writer is not None else Writer()
        connection._connected = True
        connection._codec = FullPacketCodec(connection)
        sender = self.sender
        sender._connection = connection
        sender._user_connected = True
        connection._send_task = asyncio.create_task(connection._send_loop())
        connection._recv_task = asyncio.create_task(connection._recv_loop())
        sender._send_loop_handle = asyncio.create_task(sender._send_loop())
        sender._recv_loop_handle = asyncio.create_task(sender._recv_loop())
        return writer

    async def upload_file(self, stream, *, file_size, file_name, progress_callback):
        assert stream.read() == self.path.read_bytes() and file_size == self.path.stat().st_size
        self.held.append(stream)
        await progress_callback(file_size, file_size)
        return tl.InputFile(1, 1, file_name, "fixture")

    def read_packet(self, packet, *, expected_sequence=None):
        encrypted = packet[8:-4]  # Original FullPacketCodec header and CRC.
        key, iv = self.sender._state._calc_key(self.sender.auth_key.key, encrypted[8:24], True)
        with BinaryReader(AES.decrypt_ige(encrypted[24:], key, iv)) as reader:
            reader.read_long()  # server salt
            reader.read_long()  # session ID
            msg_id = reader.read_long()
            sequence = reader.read_int()
            if expected_sequence is not None:
                assert sequence == expected_sequence
            size = reader.read_int()
            with BinaryReader(reader.read(size)) as body:
                # The original packer may gzip any request that gets smaller.
                value = body.tgread_object()
                if type(value) is GzipPacked:
                    with BinaryReader(value.data) as inner:
                        value = inner.tgread_object()
                return msg_id, value

    async def until(self, condition):
        async with asyncio.timeout(1):
            while not (value := condition()):
                await asyncio.sleep(.001)
        return value


async def unknown(task, held):
    with pytest.raises(rpc.NetworkError) as raised:
        await asyncio.wait_for(task, 1)
    assert raised.value.data["outcome"] == "unknown"
    assert raised.value.data["retry_safe"] is False
    assert len(held) == 1 and held[0].closed


@pytest.mark.parametrize("phase", ["queued", "changed-file", "written", "success"])
def test_original_video_note_has_one_physical_write_or_no_stale_write(tmp_path, phase):
    source = tmp_path / "note.mp4"
    source.write_bytes(ROUND_FIXTURE.read_bytes())

    async def scenario():
        harness = Harness(source)
        sender = harness.sender
        original = harness.connect()
        task = None
        try:
            if phase in ("queued", "changed-file"):
                first = sender.send(fn.help.GetConfigRequest())
                assert type(harness.read_packet(await original.packet(0))[1]) is fn.help.GetConfigRequest
                second = sender.send(fn.help.GetNearestDcRequest())
                await harness.until(lambda: sender._connection._send_queue.full())
            task = asyncio.create_task(harness.plugin.send_file(harness.account, harness.intent))

            if phase in ("queued", "changed-file"):
                # A physically written ordinary predecessor is held in its
                # native drain, with a second pending in the native wire queue.
                # The actual round RequestState is still in the original packer.
                state = await harness.until(lambda: next((state for state in sender._send_queue._deque
                    if type(state.request) is fn.messages.SendMediaRequest), None))
                assert state.msg_id is None and not state.future.done()
                assert len(original.packets) == 1 and not harness.held[0].closed
                if phase == "changed-file":
                    with source.open("ab") as file:
                        file.write(b"x")
                    original.flush.set()
                    await unknown(task, harness.held)
                    assert type(harness.read_packet(await original.packet(1))[1]) is fn.help.GetNearestDcRequest
                    sender.send(fn.help.GetConfigRequest())
                    assert type(harness.read_packet(await original.packet(2))[1]) is fn.help.GetConfigRequest
                    assert len(original.packets) == 3 and not first.done() and not second.done()
                    return
                await sender._disconnect()
                assert first.cancelled() and second.cancelled()
                await unknown(task, harness.held)
                assert any(entry is state for entry in sender._send_queue._deque)
                assert len(original.packets) == 1
            else:
                msg_id, request = harness.read_packet(await original.packet(0))
                assert type(request) is fn.messages.SendMediaRequest
                assert request.peer.user_id == 17 and request.media.attributes[1].round_message
                assert request.media.attributes[1].w == request.media.attributes[1].h == 360
                assert not harness.held[0].closed
                state = sender._pending_state[msg_id]
                assert state.request.random_id == request.random_id
                if phase == "success":
                    ack = tl.UpdateShortSentMessage(21, 100, 1, NOW, out=True,
                                                    media=tl.MessageMediaDocument(round=True, document=tl.DocumentEmpty(42)))
                    data = document(*request.media.attributes, mime="video/mp4", size=source.stat().st_size)
                    data.id = 42
                    fetched = row(21, tl.PeerUser(17), out=True, media=tl.MessageMediaDocument(round=True, document=data))
                    fetched.message = ""
                    harness.client.get_messages.return_value = fetched
                    await sender._handle_rpc_result(SimpleNamespace(obj=RpcResult(msg_id, bytes(ack), None)))
                    message = (await asyncio.wait_for(task, 1)).message
                    assert (message.chat_id, message.id, message.media.kind, message.media.width,
                            message.media.height, message.media.duration, message.media.bytes) == (
                                "17", "21", "video_note", 360, 360, 1, source.stat().st_size)
                    harness.client.get_messages.assert_awaited_once()
                    assert len(original.packets) == 1 and harness.held[0].closed
                    return
                # The genuine bad-salt handler requeues this very RequestState.
                # Drop the connection before the replacement sender loop runs.
                await sender._handle_bad_server_salt(SimpleNamespace(obj=tl.BadServerSalt(msg_id, 1, 48, 123)))
                assert any(entry is state for entry in sender._send_queue._deque)
                await sender._disconnect()
                await unknown(task, harness.held)
                assert len(original.packets) == 1

            replacement = harness.connect()
            normal = sender.send(fn.help.GetConfigRequest())
            _, sent = harness.read_packet(await replacement.packet(0))
            assert type(sent) is fn.help.GetConfigRequest
            assert len(replacement.packets) == 1 and not normal.done()
            assert state not in sender._pending_state.values()
            assert all(entry is not state for entry in sender._send_queue._deque)
            harness.client.get_messages.assert_not_awaited()
        finally:
            await sender._disconnect()
            if task is not None:
                await asyncio.gather(task, return_exceptions=True)

    asyncio.run(scenario())


def test_failed_original_encoded_write_closes_connection_before_the_next_request(tmp_path):
    source = tmp_path / "note.mp4"
    source.write_bytes(ROUND_FIXTURE.read_bytes())

    async def scenario():
        harness = Harness(source)
        sender = harness.sender

        class FailedWrite(Writer):
            def __init__(self):
                super().__init__()
                self.attempted = []
                self.ordinary = None

            def write(self, data):
                self.attempted.append(data)
                if self.ordinary is None:
                    # The real FullPacketCodec has already encoded the round
                    # packet. Queue an ordinary request before the write fails.
                    self.ordinary = sender.send(fn.help.GetConfigRequest())
                    raise ConnectionResetError("synthetic original write failure")
                super().write(data)

        writer = harness.connect(FailedWrite())
        connection = sender._connection
        task = asyncio.create_task(harness.plugin.send_file(harness.account, harness.intent))
        try:
            await unknown(task, harness.held)
            assert sender._reconnect_task is not None
            await asyncio.wait_for(sender._reconnect_task, 1)
            assert sender._connection is None and not sender._user_connected
            assert writer.closed and not connection._connected
            assert connection._codec._send_counter == 1
            assert len(writer.attempted) == 1 and not writer.packets
            _, request = harness.read_packet(writer.attempted[0])
            assert type(request) is fn.messages.SendMediaRequest
            assert writer.ordinary is not None and not writer.ordinary.done()
            assert len(sender._send_queue._deque) == 1
            assert sender._send_queue._deque[0].future is writer.ordinary
            harness.client.get_messages.assert_not_awaited()

            # An independently restarted owner still gets the ordinary RPC,
            # while the failed round attempt has no replayable queue entry.
            replacement = harness.connect()
            _, sent = harness.read_packet(await replacement.packet(0))
            assert type(sent) is fn.help.GetConfigRequest
            assert len(replacement.packets) == 1 and not sender._send_queue._deque
        finally:
            await sender._disconnect()
            await asyncio.gather(task, return_exceptions=True)

    asyncio.run(scenario())


def test_round_direct_handler_rejects_another_account_before_file_or_native_work(tmp_path):
    async def scenario():
        harness = Harness(tmp_path / "absent.mp4")
        with pytest.raises(rpc.InvalidParams) as raised:
            await harness.plugin.send_file(harness.account, replace(harness.intent, account_id="another"))
        assert raised.value.data["field"] == "account_id"
        assert not harness.held and not harness.sender._send_queue._deque
        harness.client.get_input_entity.assert_not_awaited()

    asyncio.run(scenario())
