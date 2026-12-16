"""One original round video, scheduled send, or channel comment on the pinned writer.

Telethon can requeue RequestState after loss even when its waiter is cancelled.
Tag this final through that original queue and gate its physical writer handoff.
"""
import asyncio
import hashlib
import inspect
from collections import deque

from contact_hub_sdk import errors as rpc
from telethon.extensions import BinaryReader
from telethon.extensions.messagepacker import MessagePacker
from telethon.network.connection.connection import Connection
from telethon.network.connection.tcpfull import ConnectionTcpFull, FullPacketCodec
from telethon.network.mtprotosender import MTProtoSender
from telethon.network.mtprotostate import MTProtoState
from telethon.network.requeststate import RequestState
from telethon.tl.functions.messages import (DeleteScheduledMessagesRequest, SendMediaRequest, SendMessageRequest,
                                             SendMultiMediaRequest, SendScheduledMessagesRequest)
from telethon.tl.types import InputPeerChannel, InputReplyToMessage

from . import raw_transport


_PINNED = (
    (MTProtoSender, "_send_loop", "b70f0748e0c204c6dcbaf9ac27ce6c98281dfc21b5b65c3625668861742a11e7"),
    (MTProtoSender, "_start_reconnect", "4374687c4ead9a2739e32dccc7479459a3d00f024e3f3bcecc75274a5f0cb505"),
    (MTProtoSender, "_reconnect", "51d41edb33502c3919e067acecf148373bbcbee35e28d7f6d57cdcde31f13395"),
    (MTProtoSender, "_disconnect", "ea4d72ee562d49eef1e21797a8f6b22b07446cfd9b935fe825de536551bb27fa"),
    (Connection, "_send_loop", "a367a3e435e7f1a94961441506ca115c156f35444c149dba8768d5bdea99afeb"),
    (Connection, "_send", "667bec037ea785f8784b46355c59003808ccc508acf359d7b53c97132714f022"),
    (Connection, "send", "91522cfdba5dea930dfe8849739ba00abaedc5ebc854287aff8c9317edfd0aad"),
    (Connection, "disconnect", "90d7187aee0e45651d0808d6309f250b819e00b67c0467af60857aa97db0f219"),
    (MessagePacker, "get", "3884ce6a7f4fa39c6663473658ea394d4e1473ccf5d762f17a8a659df8296185"),
    (RequestState, "__init__", "69080b90dcd33fc5e8db09c82cd647c6c2aed083a77949c526ae59b0ca5d75f1"),
    (MTProtoState, "write_data_as_message", "db3cd4d079ccc421805c84be872baa5372da8db870465e46ef4d08bba43cf0a0"),
    (MTProtoState, "encrypt_message_data", "66180398b117fbb536aaca962793950950aa665f47af24e09b13ec45473d777b"),
    (FullPacketCodec, "encode_packet", "08022731fceac724973e070791cbf8eca9fc92b9380820b2fbab6e62d3ce74e1"),
)
_FUNCTIONS = {(cls, name): getattr(cls, name) for cls, name, _ in _PINNED}
_CODES = {fn: fn.__code__ for fn in _FUNCTIONS.values()}
try:
    _SOURCES = all(hashlib.sha256(inspect.getsource(_FUNCTIONS[cls, name]).encode()).hexdigest() == digest
                   for cls, name, digest in _PINNED)
except (OSError, TypeError):
    _SOURCES = False


def supported():
    return (_SOURCES and raw_transport.pinned()
            and all(getattr(cls, name) is fn and fn.__code__ is _CODES[fn]
                    for (cls, name), fn in _FUNCTIONS.items()))


def _original(owner, cls, name):
    return getattr(getattr(owner, name, None), "__func__", None) is _FUNCTIONS[cls, name]


def _unavailable():
    return rpc.Unavailable("The original Telegram sender is unavailable.")


class _Final:
    def __init__(self, check):
        self.check = check
        self.state = None
        self.attempted = False
        self.written = False
        self.received = None

    def reject(self, state):
        if not state.future.done():
            state.future.set_exception(_unavailable())


def _final(state):
    return getattr(state.request, "_ch_original_send_final", None)


class _Packer:
    def __init__(self, sender):
        self.packer = sender._send_queue
        self.original_get = self.packer.get
        self.handoff = self.get

    async def get(self):
        queue = self.packer._deque
        if not queue:
            self.packer._ready.clear()
            await self.packer._ready.wait()
        if not queue:
            return None, None
        for index, state in enumerate(queue):
            final = _final(state)
            if final is not None:
                break
        else:
            return await self.original_get()
        if index:
            # The pinned get cannot suspend with a nonempty deque. Keep tagged
            # states out of ordinary batches, including any Telethon requeue.
            tail = [queue.pop() for _ in range(len(queue) - index)]
            try:
                return await self.original_get()
            finally:
                queue.extend(reversed(tail))

        try:
            if final.state is not state or state.future.done() or final.attempted or final.check is None:
                raise _unavailable()
            wire = final.check()
            # Preserve predecessor order. The pinned Connection writes each
            # popped entry synchronously, before its first drain await.
            while not wire.queue.empty():
                await asyncio.sleep(.005)
                wire = final.check()
            if not queue or queue[0] is not state:
                raise _unavailable()
            queue.popleft()
            self.packer._deque = deque((state,))
            try:
                try:
                    batch, data = await self.original_get()
                finally:
                    self.packer._deque = queue
                if batch != [state] or not data or state.msg_id in wire.pending:
                    raise _unavailable()
                data = wire.state.encrypt_message_data(data)
                final.check()
                wire.pending[state.msg_id] = state
                final.attempted = True
                # The original physical writer handoff. No await or reusable
                # encrypted Connection queue entry after the last owner check.
                wire.connection._send(data)
            except Exception as error:
                if wire.pending.get(state.msg_id) is state:
                    wire.pending.pop(state.msg_id)
                # Packing may already have consumed an MTProto sequence, and
                # encoding may have consumed a TCP sequence. Fence the original
                # writer before ordinary dequeue even if no bytes were written.
                if (wire.sender._connection is wire.connection and wire.sender._state is wire.state
                        and wire.sender._send_loop_handle is wire.tasks[0]):
                    wire.sender._start_reconnect(error)  # Native close, without auto-reconnect.
                raise
            final.written = True
        except asyncio.CancelledError:
            final.reject(state)
            raise
        except Exception:
            if queue and queue[0] is state:
                queue.popleft()
            final.reject(state)
        return None, None


def install(client):
    sender = getattr(client, "_sender", None)
    if type(sender) is not MTProtoSender or not supported():
        return
    packer = sender._send_queue
    if type(packer) is MessagePacker and _original(packer, MessagePacker, "get"):
        holder = _Packer(sender)
        packer.get = holder.handoff
        sender._ch_round_video_packer = holder


class Writer:
    def __init__(self, client, current):
        self.client = client
        self.current = current
        self.sender = sender = getattr(client, "_sender", None)
        self.packer = getattr(sender, "_ch_round_video_packer", None)
        self.connection = connection = getattr(sender, "_connection", None)
        if type(self.packer) is not _Packer or type(connection) is not ConnectionTcpFull:
            raise _unavailable()
        self.writer = connection._writer
        self.codec = connection._codec
        self.queue = connection._send_queue
        self.state = sender._state
        self.auth_key = self.state.auth_key
        self.auth_key_id = self.auth_key.key_id if self.auth_key else None
        self.pending = sender._pending_state
        self.tasks = self._tasks()
        self.check()

    def _tasks(self):
        return (self.sender._send_loop_handle, self.sender._recv_loop_handle,
                self.connection._send_task, self.connection._recv_task)

    def check(self):
        self.current()
        sender, connection, packer = self.sender, self.connection, self.packer
        if (not supported() or self.client._sender is not sender
                or sender._connection is not connection or not sender._user_connected
                or sender._reconnecting or sender._auto_reconnect is not False
                or not connection._connected or connection._writer is not self.writer
                or self.writer is None or self.writer.is_closing() or connection._codec is not self.codec
                or type(self.codec) is not FullPacketCodec
                or connection._send_queue is not self.queue or sender._state is not self.state
                or type(self.state) is not MTProtoState or self.state.auth_key is not self.auth_key
                or self.auth_key_id is None or self.auth_key.key_id != self.auth_key_id
                or sender._pending_state is not self.pending or sender._send_queue is not packer.packer
                or packer.packer._state is not self.state or packer.packer.get is not packer.handoff
                or getattr(sender, "_ch_round_video_packer", None) is not packer
                or self._tasks() != self.tasks
                or any(not isinstance(task, asyncio.Task) or task.done() or task.cancelling() for task in self.tasks)
                or getattr(sender.send, "__func__", None) is not raw_transport.SEND
                or getattr(sender._handle_rpc_result, "__func__", None) is not raw_transport.RECEIVE
                or getattr(sender._store_own_updates, "__func__", None) is not raw_transport.STORE
                or not all(_original(owner, cls, name) for owner, cls, name in (
                    (sender, MTProtoSender, "_send_loop"), (sender, MTProtoSender, "_start_reconnect"),
                    (sender, MTProtoSender, "_reconnect"), (sender, MTProtoSender, "_disconnect"),
                    (connection, Connection, "_send_loop"), (connection, Connection, "send"),
                    (connection, Connection, "_send"), (connection, Connection, "disconnect"),
                    (self.state, MTProtoState, "write_data_as_message"),
                    (self.state, MTProtoState, "encrypt_message_data"),
                    (self.codec, FullPacketCodec, "encode_packet")))):
            raise _unavailable()
        return self

    async def send(self, request, check_file):
        if type(request) is not SendMediaRequest:
            raise _unavailable()
        return await self._send(request, check_file, exact_result=False)

    async def send_scheduled_text(self, request, check_date):
        if type(request) is not SendMessageRequest or request.schedule_date is None:
            raise _unavailable()
        return await self._send(request, check_date, exact_result=True)

    async def send_scheduled_file(self, request, check_file_and_date):
        if type(request) is not SendMediaRequest or request.schedule_date is None:
            raise _unavailable()
        return await self._send(request, check_file_and_date, exact_result=True)

    async def send_scheduled_album(self, request, check_files_and_date):
        if type(request) is not SendMultiMediaRequest or request.schedule_date is None:
            raise _unavailable()
        return await self._send(request, check_files_and_date, exact_result=True)

    async def manage_scheduled_member(self, request, check_selection):
        if type(request) not in (DeleteScheduledMessagesRequest, SendScheduledMessagesRequest) or len(request.id) != 1:
            raise _unavailable()
        return await self._send(request, check_selection, exact_result=True)

    async def send_comment(self, request, check_target):
        if (type(request) is not SendMessageRequest or type(request.peer) is not InputPeerChannel
                or type(request.reply_to) is not InputReplyToMessage or request.schedule_date is not None):
            raise _unavailable()
        return await self._send(request, check_target, exact_result=True)

    async def _send(self, request, check_input, *, exact_result):
        self.check()
        if getattr(request, "_ch_original_send_final", None) is not None:
            raise _unavailable()

        def check():
            if final.check is None or final.state is None or final.state.future.done():
                raise _unavailable()
            check_input()
            return self.check()

        final = _Final(check)
        original_decode = request.read_result

        def decode(reader):
            if (not final.written or type(reader) is not BinaryReader or type(reader.stream) is not bytes
                    or reader.tell_position() != 0 or len(reader.stream) > 1024 * 1024):
                raise _unavailable()
            result = original_decode(reader)
            if (reader.tell_position() != len(reader.stream)
                    or exact_result and bytes(result) != reader.stream):
                raise _unavailable()
            final.received = result
            return result

        request._ch_original_send_final = final
        request.read_result = decode
        try:
            future = self.sender.send(request)
            state = self.packer.packer._deque[-1]
            if type(state) is not RequestState or state.future is not future or state.request is not request:
                future.cancel()
                raise _unavailable()
            final.state = state
            result = await future
            self.check()
            if not final.written or final.received is not result:
                raise _unavailable()
            return result
        finally:
            # Keep the inert marker on the request. Telethon may still hold
            # this RequestState in pending/reconnect and must never replay it.
            final.check = None
            final.state = None
            final.received = None
