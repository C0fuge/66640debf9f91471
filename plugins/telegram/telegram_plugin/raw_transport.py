"""Pinned request-local receive holder; no update ingestion or feature authority.

Only actual sender futures settle work. Cancellation of a waiter cannot release
its original account lane. A cancelled sender future has lost its completion
channel and remains draining until the owning process exits.
"""
import asyncio
import hashlib
import inspect
import struct
from dataclasses import dataclass

from contact_hub_sdk import errors as rpc
from telethon import __version__, types as tl, errors as tg
from telethon.network import mtprotosender as sender_module
from telethon.network.mtprotosender import MTProtoSender
from telethon.tl.alltlobjects import LAYER
from telethon.tl.tlobject import TLRequest
from telethon.extensions import BinaryReader

SEND = MTProtoSender.send
RECEIVE = MTProtoSender._handle_rpc_result
STORE = MTProtoSender._store_own_updates
_DIGESTS = ((SEND, "874d578d625efe36ac143a3a67a93c1a2158ec3806321fb261dfb9ab1f99e56f"),
    (RECEIVE, "42f56ff93df9edbbaadfa355befb91b2d44c3b1fb411d94ef397b11b66e88f9e"),
    (STORE, "63005f679a566625da3351596e2cf0925493dbface33b17951b69cda32aaad8e"))


_RPC_ORIGINAL = sender_module.rpc_message_to_error
_RPC_SHA = '6a8739b0a7d0c6817c8ac55f3e0e8c518dece882800a66c861586dce9f93d4fb'
_ERROR_TOKEN = object()
# inspect.getsource includes the class's trailing indented # endregion comment.
# An AST end_lineno slice omits it and cannot pin this runtime source check.
_READER_SHA = 'f6571be47f2b2712d8d6bdb3d6d9a34f32163d76413f068d966b23a8a566eaf9'
_REQUEST_READER = TLRequest.read_result
_REQUEST_READER_SHA = 'eecb54066775555170550175aab64b2a566b9f20de42c9b696e8e3b365bfb0f2'


class ErrorSlot:
    def __init__(self, request):
        self.request = request
        self.received = None


def _translate(rpc_error, request):
    error = _RPC_ORIGINAL(rpc_error, request)
    slot = getattr(request, "_ch_raw_error_slot", None)
    if (type(slot) is ErrorSlot and slot.request is request and slot.received is None
            and type(rpc_error) is tl.RpcError and type(rpc_error.error_code) is int
            and type(rpc_error.error_message) is str and len(rpc_error.error_message) <= 128):
        slot.received = (_ERROR_TOKEN, id(request), rpc_error.error_code, rpc_error.error_message, error)
    return error


# Transparent for other methods. Only this module's exact request-local slot can
# retain raw error identity before the pinned translator uppercases/discards it.
try:
    if hashlib.sha256(inspect.getsource(_RPC_ORIGINAL).encode()).hexdigest() == _RPC_SHA:
        sender_module.rpc_message_to_error = _translate
except (OSError, TypeError):
    pass


def received_error(request, error):
    slot = getattr(request, "_ch_raw_error_slot", None)
    proof = slot.received if type(slot) is ErrorSlot and slot.request is request else None
    if (type(proof) is tuple and len(proof) == 5 and proof[0] is _ERROR_TOKEN
            and proof[1] == id(request) and proof[4] is error):
        return proof[2:4]
    return None


_READER_METHODS = tuple((name, value, value.__code__) for name, value in vars(BinaryReader).items()
    if inspect.isfunction(value))
_FUNCTION_CODES = tuple((fn, fn.__code__) for fn in (SEND, RECEIVE, STORE, _RPC_ORIGINAL, _REQUEST_READER))
try:
    _SOURCES_VALID = (hashlib.sha256(inspect.getsource(_REQUEST_READER).encode()).hexdigest() == _REQUEST_READER_SHA
        and hashlib.sha256(inspect.getsource(_RPC_ORIGINAL).encode()).hexdigest() == _RPC_SHA
        and hashlib.sha256(inspect.getsource(BinaryReader).encode()).hexdigest() == _READER_SHA
        and all(hashlib.sha256(inspect.getsource(fn).encode()).hexdigest() == sha for fn, sha in _DIGESTS))
except (OSError, TypeError):
    _SOURCES_VALID = False


def pinned():
    return (__version__ == "1.46.0" and LAYER == 233 and _SOURCES_VALID
        and sender_module.rpc_message_to_error is _translate and tg.rpc_message_to_error is _RPC_ORIGINAL
        and TLRequest.read_result is _REQUEST_READER and sender_module.BinaryReader is BinaryReader
        and MTProtoSender.send is SEND and MTProtoSender._handle_rpc_result is RECEIVE
        and MTProtoSender._store_own_updates is STORE
        and all(fn.__code__ is code for fn, code in _FUNCTION_CODES)
        and all(getattr(BinaryReader, name) is fn and fn.__code__ is code for name, fn, code in _READER_METHODS))


async def settle(awaitable, state):
    task = asyncio.ensure_future(awaitable)
    while True:
        try:
            return await asyncio.shield(task)
        except asyncio.CancelledError:
            state["cancelled"] = True
            if task.cancelled():
                # There is no sender completion signal left. Neither cancellation
                # nor connection loss proves Telegram has stopped processing it.
                lost = asyncio.get_running_loop().create_future()
                while True:
                    try:
                        await asyncio.shield(lost)
                    except asyncio.CancelledError:
                        state["cancelled"] = True


@dataclass(frozen=True, repr=False)
class Received:
    value: object


async def raw(guard, request, *, mutation=False):
    guard.check()
    sender = guard.state["create_owner"]["sender"]
    if (not pinned() or type(sender) is not MTProtoSender
            or getattr(sender.send, "__func__", None) is not SEND
            or getattr(sender._handle_rpc_result, "__func__", None) is not RECEIVE
            or getattr(sender._store_own_updates, "__func__", None) is not STORE):
        raise rpc.NotSupported("The original creation transport is unavailable.")
    reader = request.read_result
    def received(stream):
        if (type(stream) is not BinaryReader or type(stream.stream) is not bytes
                or stream.tell_position() != 0 or len(stream.stream) > 1024 * 1024):
            raise rpc.Internal("Invalid original creation receive envelope.")
        value = reader(stream)
        if stream.tell_position() != len(stream.stream):
            raise rpc.Internal("Invalid original creation receive envelope.")
        # Full request-local losslessness check also rejects unknown received
        # flag bits that a generated constructor would otherwise silently drop.
        encoded = (struct.pack("<Ii", 0x1cb5c415, len(value)) + b"".join(bytes(row) for row in value)
            if type(value) is list else bytes(value))
        if encoded != stream.stream:
            raise rpc.Internal("Unsupported original creation receive flags.")
        return Received(value)
    request.read_result = received
    request._ch_raw_error_slot = ErrorSlot(request)
    guard.check()
    if mutation:
        # Set BEFORE send: even a local send/serialization exception cannot be
        # guessed to mean that publication did not happen.
        guard.state["dispatched"] = True
    future = sender.send(request)
    try:
        result = await settle(future, guard.state)
    except Exception as exc:
        if mutation:
            # Classify the actual original raw result before any translation.
            from .group_create import raw_denial
            guard.state["create_denial"] = raw_denial(exc, request)
        raise
    guard.check()
    if type(result) is not Received:
        raise rpc.Internal("Invalid original creation transport result.")
    return result.value


def contains_dispatch(conn, dispatch):
    """Identity-only composition of Native raw admission wrappers.

    This checks callback installation, never a feature capability or authority.
    """
    current, seen = conn._dispatch, set()
    for _ in range(4):
        if current is dispatch:
            return True
        owner = getattr(current, "__self__", None)
        if owner is None or id(owner) in seen:
            return False
        seen.add(id(owner))
        current = getattr(owner, "original", None)
    return False
