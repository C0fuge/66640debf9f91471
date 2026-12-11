"""Original MAX voice response and recording checks."""
from contact_hub_sdk import InvalidParams, NotSupported, PluginError

MAX_BYTES = 32 * 1024**2
MAX_SECONDS = 900
SAMPLES_PER_SECOND = 48_000
_MAX_PAGE = 27 + 255 + 255 * 255


def supported() -> bool:
    # Voice upload and its AUDIO serializer are known for this locked client.
    try:
        from pymax import Voice, __version__
        from pymax.api.uploads.payloads import VoiceAttachPayload
    except ImportError:
        return False
    return (__version__ == "2.5.0" and Voice.__module__ == "pymax.files.voice"
            and VoiceAttachPayload.__module__ == "pymax.api.uploads.payloads")


def require_response(frame, opcode) -> None:
    from pymax.protocol import Command, InboundFrame

    # The pinned pending resolver matches command and sequence, but not opcode.
    if (type(frame) is not InboundFrame or frame.opcode != opcode
            or frame.cmd != Command.RESPONSE or frame.seq is None):
        raise PluginError("MAX returned an unrelated voice response")


def duration_ms(handle, size: int, seconds: int | None) -> int:
    if size > MAX_BYTES:
        raise NotSupported("The selected recording exceeds the MAX voice size limit")
    if type(seconds) is not int or not 1 <= seconds <= MAX_SECONDS:
        raise InvalidParams("Supply the recording duration in whole seconds", field="duration")
    bad = InvalidParams("Select a single-stream Ogg Opus recording", field="path")
    header = handle.read(27)
    if (len(header) != 27 or header[:6] != b"OggS\x00\x02"
            or header[6:14] != bytes(8) or header[18:22] != bytes(4)
            or header[26] != 1 or handle.read(1) != b"\x13"):
        raise bad
    head = handle.read(19)
    if len(head) != 19 or head[:9] != b"OpusHead\x01" or head[9] not in {1, 2} or head[18] != 0:
        raise bad
    preskip = int.from_bytes(head[10:12], "little")
    serial = header[14:18]

    # The last complete Ogg page gives the 48 kHz sample position of the final
    # packet. Bound the probe to one maximum-sized page, and bind it to the
    # same stream and exact EOF. The normal App recording gate verifies the
    # stream before staging; this checks the duration again on the owned FD.
    length = min(size, _MAX_PAGE)
    handle.seek(size - length)
    tail = handle.read(length)
    handle.seek(0)
    if len(tail) != length:
        raise bad
    offset = tail.rfind(b"OggS")
    while offset >= 0:
        page = tail[offset:offset + 27]
        if (len(page) == 27 and page[4] == 0 and page[5] in {4, 5} and page[14:18] == serial
                and int.from_bytes(page[18:22], "little") >= 2 and page[26] > 0):
            end = offset + 27 + page[26]
            lacing = tail[offset + 27:end]
            if end <= length and lacing[-1] < 255 and end + sum(lacing) == length:
                samples = int.from_bytes(page[6:14], "little") - preskip
                if not 0 < samples <= MAX_SECONDS * SAMPLES_PER_SECOND:
                    raise bad
                if (samples + SAMPLES_PER_SECOND - 1) // SAMPLES_PER_SECOND != seconds:
                    raise InvalidParams("The recording duration changed", field="duration")
                return (samples + 47) // 48
        offset = tail.rfind(b"OggS", 0, offset)
    raise bad
