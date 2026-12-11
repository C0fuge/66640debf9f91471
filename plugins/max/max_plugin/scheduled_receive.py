"""Bind scheduled confirmation to complete, unambiguous original PyMax bytes."""
import asyncio
import json
from contextlib import contextmanager

import msgpack
import zstandard
from contact_hub_sdk import PluginError

_MAX_TCP_BODY = 5 * 1024 * 1024  # Locked PyMax decompressed payload bound.


def _unique(pairs, normalize=lambda key: key):
    result = {}
    for key, value in pairs:
        key = normalize(key)
        if key in result:
            raise ValueError("Duplicate MAX response member")
        result[key] = value
    return result


def _invalid_constant(_):
    raise ValueError("Invalid MAX JSON constant")


def _ws_payload(raw, frame):
    row = json.loads(raw, object_pairs_hook=_unique, parse_constant=_invalid_constant)
    if (type(row) is not dict or any(type(row.get(field)) is not int or row[field] != expected
            for field, expected in (("cmd", frame.cmd), ("opcode", frame.opcode), ("seq", frame.seq)))):
        raise ValueError("Invalid MAX response header")
    return row.get("payload")


def _tcp_payload(protocol, raw, frame):
    if isinstance(raw, str):
        raw = raw.encode("utf-8")
    packet = protocol.framer.unpack(raw)
    if packet is None:
        raise ValueError("Incomplete MAX response packet")
    header = packet.header
    if (len(raw) != protocol.framer.HEADER_SIZE + header.payload_len
            or (header.cmd, header.opcode, header.seq) != (frame.cmd, frame.opcode, frame.seq)):
        raise ValueError("Invalid MAX response packet")
    body = packet.payload_bytes
    if header.flags == 0xFF:
        # The native streaming reader accepts a first Zstd frame and leaves
        # concatenated frames or trailing junk unread. Require exact framing.
        if zstandard.frame_content_size(body) > _MAX_TCP_BODY:
            raise ValueError("Oversized MAX response body")
        body = zstandard.ZstdDecompressor().decompress(body, max_output_size=_MAX_TCP_BODY,
                                                       allow_extra_data=False)
    elif header.flags:
        body = protocol.compression.decompress(body)

    def extension(code, data):
        if code == protocol.serializer.WRAPPED_VALUE_EXT_CODE:
            return unpack(data)
        return protocol.serializer._decode_ext(code, data)

    def unpack(data):
        return msgpack.unpackb(data, raw=False, strict_map_key=False, ext_hook=extension,
                              object_pairs_hook=lambda pairs: _unique(pairs, protocol.payload_decoder._normalize_key))

    # unpackb rejects ExtraData. The vendor decoder intentionally accepts the
    # first object and discards trailing bytes, which cannot prove this ACK.
    return unpack(body)


@contextmanager
def original_response(connection, invoke, payload):
    from pymax.app import App
    from pymax.connection import ConnectionManager
    from pymax.protocol import Command, InboundFrame, Opcode
    from pymax.protocol.tcp import TcpProtocol
    from pymax.protocol.ws import WsProtocol

    protocol = connection.protocol
    native_request, native_decode = connection.request, protocol.decode
    app = getattr(invoke, "__self__", None)
    if (type(app) is not App or app.connection is not connection
            or getattr(invoke, "__func__", None) is not App.invoke
            or type(connection) is not ConnectionManager or "request" in vars(connection)
            or type(protocol) not in {TcpProtocol, WsProtocol} or "decode" in vars(protocol)):
        raise PluginError("The original MAX scheduled receive boundary is unavailable")
    owner = asyncio.current_task()
    sequence = None
    verified = None

    async def request(frame, *, timeout=None):
        nonlocal sequence
        if asyncio.current_task() is owner:
            if (sequence is not None or frame.opcode != Opcode.MSG_SEND or frame.cmd != Command.REQUEST
                    or frame.payload != payload or frame.seq in connection.requests._pending):
                raise PluginError("The original MAX scheduled request changed")
            sequence = frame.seq
        return await native_request(frame, timeout=timeout)

    def decode(raw):
        nonlocal verified
        frame = native_decode(raw)
        if (sequence is None or type(frame) is not InboundFrame or frame.seq != sequence
                or frame.cmd != Command.RESPONSE or frame.opcode != Opcode.MSG_SEND
                or frame.seq not in connection.requests._pending):
            return frame
        try:
            body = _tcp_payload(protocol, raw, frame) if type(protocol) is TcpProtocol else _ws_payload(raw, frame)
            if type(body) is dict and body == frame.payload:
                verified = frame
        except (ValueError, TypeError, RecursionError, OverflowError, zstandard.ZstdError):
            pass
        return frame

    def require(frame):
        if (verified is not frame or connection.protocol is not protocol
                or connection.request is not request or protocol.decode is not decode):
            raise PluginError("MAX returned an ambiguous scheduled send response")

    connection.request = request
    protocol.decode = decode
    try:
        yield require
    finally:
        if connection.request is request:
            del connection.request
        if protocol.decode is decode:
            del protocol.decode
