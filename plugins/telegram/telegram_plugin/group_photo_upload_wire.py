"""Pinned receive/SDK admission for original photo jobs; no filesystem access."""
import asyncio
import hashlib
import inspect
import json
from dataclasses import dataclass

from contact_hub_sdk import errors as rpc
from contact_hub_sdk._photo_wire import members
from contact_hub_sdk.group_photo import validate_wire
from contact_hub_sdk.transport import Connection
from telethon import __version__, functions, types as tl
from telethon.network.mtprotosender import MTProtoSender
from telethon.tl.alltlobjects import LAYER, tlobjects
from .raw_transport import contains_dispatch

CAPABILITY = {"source": "host_bytes_v1", "image": "png_rgb8_square_v1", "max_bytes": 1048576}
_SEND = MTProtoSender.send
_RECEIVE = MTProtoSender._handle_rpc_result
_STORE = MTProtoSender._store_own_updates
_STORE_SHA = "63005f679a566625da3351596e2cf0925493dbface33b17951b69cda32aaad8e"
_SEND_SHA = "874d578d625efe36ac143a3a67a93c1a2158ec3806321fb261dfb9ab1f99e56f"
_RECEIVE_SHA = "42f56ff93df9edbbaadfa355befb91b2d44c3b1fb411d94ef397b11b66e88f9e"


def pinned():
    try:
        return (__version__ == "1.46.0" and LAYER == 233
            and MTProtoSender.send is _SEND and MTProtoSender._handle_rpc_result is _RECEIVE
            and MTProtoSender._store_own_updates is _STORE
            and hashlib.sha256(inspect.getsource(_STORE).encode()).hexdigest() == _STORE_SHA
            and hashlib.sha256(inspect.getsource(_SEND).encode()).hexdigest() == _SEND_SHA
            and hashlib.sha256(inspect.getsource(_RECEIVE).encode()).hexdigest() == _RECEIVE_SHA
            and all(cls.CONSTRUCTOR_ID == cid and tlobjects.get(cid) is cls for cls, cid in (
                (tl.InputFile, 0xf52ff27f), (tl.InputChatUploadedPhoto, 0xbdcdaec0),
                (tl.MessageActionChatEditPhoto, 0x7fcb13a8),
                (functions.upload.SaveFilePartRequest, 0xb304a621),
                (functions.channels.EditPhotoRequest, 0xf12e57c9))))
    except (OSError, TypeError):
        return False


def capability(value):
    return (type(value) is dict and set(value) == set(CAPABILITY)
        and all(type(value[key]) is type(expected) and value[key] == expected for key, expected in CAPABILITY.items()))


def closed_json(text):
    def pairs(rows):
        out = {}
        for key, value in rows:
            if key in out:
                raise ValueError("duplicate photo field")
            out[key] = value
        return out
    return json.loads(text, object_pairs_hook=pairs, parse_constant=lambda value: (_ for _ in ()).throw(ValueError()))


class Boundary:
    """Installed on the actual SDK Connection before any upload is advertised.

    Malformed correlated source frames invalidate authority but cannot manufacture
    completion. The original request keeps waiting for a real response or EOF.
    """
    def __init__(self, conn):
        self.conn = conn
        self.original = conn._dispatch
        self.parents = {}
        self.original_send = conn.send
        self.send_hook = self.send
        conn.send = self.send_hook
        self.sources = {}  # callback id -> original job state, only while live
        self.dispatch = self.receive
        conn._dispatch = self.dispatch

    def live(self):
        return (type(self.conn) is Connection and contains_dispatch(self.conn, self.dispatch)
                and self.conn.send is self.send_hook
                and not self.conn.closed and not self.conn._done_reading)

    async def send(self, msg):
        if msg.get("method") == "sources.group_photo":
            state = self.parents.get(msg.get("params", {}).get("parent_request_id"))
            if state is None:
                raise rpc.Unavailable("The original photo callback is unavailable.")
            self.sources[msg["id"]] = state
        return await self.original_send(msg)

    async def receive(self, line):
        try:
            text = line.decode("utf-8").rstrip("\r\n")
            fields = members(text)
            if fields is None:
                return await self.original(line)
            methods = [json.loads(raw) for key, raw in fields if key == "method"]
            ids = [json.loads(raw) for key, raw in fields if key == "id"]
            # The SDK owns the whole lifetime: queued _serve, admitted work,
            # then response write/cleanup. parents covers only the middle.
            active = []
            for rid in ids:
                entry = self.conn._inflight.get(rid) if type(rid) is int else None
                if entry is not None:
                    ctx = entry[1]
                    if (ctx.method == "group.preview_photo" or ctx.method == "group.edit_photo"
                            and "path" in ctx.raw_params):
                        active.append((rid, ctx))
            if methods and active:
                for rid, ctx in active:
                    # Do not cancel the response writer or replace the original
                    # task. Its checks revoke authority and its sole reply drains.
                    ctx._cancel.set()
                    state = self.parents.get(rid)
                    if state is not None:
                        state["cancelled"] = True
                return
            callbacks = [rid for rid in ids if type(rid) in (str, int)
                and self.conn._pending_methods.get(rid) == "sources.group_photo"
                and rid in self.conn._pending and not self.conn._pending[rid].done()]
            photo_request = any(name in ("group.preview_photo", "group.edit_photo") for name in methods)
            if not photo_request and not callbacks:
                return await self.original(line)
            msg = closed_json(text)
            if type(msg) is not dict or msg.get("jsonrpc") != "2.0":
                raise ValueError()
            if callbacks:
                if (set(msg) not in ({"jsonrpc", "id", "result"}, {"jsonrpc", "id", "error"})
                        or type(msg["id"]) not in (str, int) or msg["id"] != callbacks[0]):
                    raise ValueError()
                if "result" in msg:
                    raw = next(raw for key, raw in fields if key == "result")
                    if len(raw.encode("utf-8")) > 1572864:
                        raise ValueError()
                    validate_wire("SourcesGroupPhotoResult", msg["result"])
                else:
                    error = msg["error"]
                    if (type(error) is not dict or not {"code", "message"} <= set(error)
                            or not set(error) <= {"code", "message", "data"}
                            or type(error["code"]) is not int or type(error["message"]) is not str):
                        raise ValueError()
            else:
                if set(msg) != {"jsonrpc", "id", "method", "params"}:
                    raise ValueError()
                upload = msg["method"] == "group.preview_photo" or "path" in msg["params"]
                rid = msg["id"]
                if (upload and (type(rid) is not int or not 1 <= rid < 2**63)
                        or not upload and not (type(rid) is int or type(rid) is str and rid)):
                    raise ValueError()
                raw = next(raw for key, raw in fields if key == "params")
                if len(raw.encode("utf-8")) > 65536:
                    raise ValueError()
                if msg["method"] == "group.preview_photo":
                    validate_wire("GroupPreviewPhotoParams", msg["params"])
                else:
                    from . import group_photo
                    group_photo.raw_params(msg["params"])
        except (ValueError, UnicodeError, RecursionError, KeyError, TypeError, rpc.InvalidParams):
            # DecodeError is ValueError. Never echo the original payload.
            for rid in locals().get("callbacks", ()):
                state = self.sources.get(rid)
                if state is not None:
                    state["source_invalid"] = True
            if locals().get("callbacks"):
                return
            if locals().get("photo_request"):
                ids = locals().get("ids", [])
                rid = ids[-1] if ids and type(ids[-1]) is int and 1 <= ids[-1] < 2**63 else None
                await self.conn._respond(rid, error=rpc.InvalidParams("Invalid original photo request."))
                return
            return await self.original(line)
        return await self.original(line)


async def settle(awaitable, state, *, timeout=None):
    """Keep the actual operation alive through cancellation/deadline loss.

    No cancel()/wait_for on actual source, sender future or read work. A lost
    waiter marks authority lost and drains the SAME task before any response.
    """
    task = asyncio.ensure_future(awaitable)
    if timeout is not None:
        try:
            done, _ = await asyncio.wait((task,), timeout=max(0, timeout))
            if not done:
                state["cancelled"] = True
        except asyncio.CancelledError:
            state["cancelled"] = True
    while True:
        try:
            return await asyncio.shield(task)
        except asyncio.CancelledError:
            state["cancelled"] = True
            if task.cancelled():
                # Cancellation of a high-level task/future does NOT prove its
                # original source/sender work ended. With no genuine completion
                # channel left, remain draining until the owned process exits.
                missing = asyncio.get_running_loop().create_future()
                while True:
                    try:
                        await asyncio.shield(missing)
                    except asyncio.CancelledError:
                        state["cancelled"] = True


@dataclass(frozen=True, repr=False)
class Received:
    value: object


async def raw(guard, request):
    """ONE exact sender invocation, without retries, cache or update ingestion.

    Pinned sender invokes read_result before _store_own_updates. The per-request
    reader returns an opaque holder (no constructor id), so that method cannot
    enqueue the returned Updates. We retain the exact raw request/serializer.
    """
    guard.check()
    sender = guard.client._sender
    if (not pinned() or type(sender) is not MTProtoSender
            or getattr(sender.send, "__func__", None) is not _SEND
            or guard.client._request_retries != 0 or guard.client._connection_retries != 0
            or guard.client._auto_reconnect is not False or guard.client.flood_sleep_threshold != 0):
        raise rpc.NotSupported("The pinned original photo transport is unavailable.", capability="group.photo.upload")
    reader = request.read_result
    def read_result(stream):
        return Received(reader(stream))
    request.read_result = read_result
    # No await between the final check and publication into the original sender.
    guard.check()
    future = sender.send(request)
    result = await settle(future, guard.state)
    guard.check()
    if type(result) is not Received:
        raise rpc.Internal("Invalid original photo transport result.")
    return result.value
