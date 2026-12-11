"""The locked MAX round-video upload and acknowledgement profile."""
import base64
import json

from contact_hub_sdk import InvalidParams, PluginError


def supported() -> bool:
    try:
        from contact_hub_sdk.round_video import round_video_metadata
        from pymax import VideoNote, __version__
        from pymax.api.uploads.payloads import VideoNoteAttachPayload
    except ImportError:
        return False
    return (__version__ == "2.5.0" and VideoNote.__module__ == "pymax.files.video"
            and VideoNoteAttachPayload.__module__ == "pymax.api.uploads.payloads" and callable(round_video_metadata))


def duration_ms(handle, size: int, seconds: int | None) -> int:
    from contact_hub_sdk.round_video import MAX_ROUND_VIDEO_SECONDS, RoundVideoError, round_video_metadata

    if type(seconds) is not int or not 1 <= seconds <= MAX_ROUND_VIDEO_SECONDS:
        raise InvalidParams("Supply the round video duration in whole seconds", field="duration")
    try:
        actual = round_video_metadata(handle, size)
    except RoundVideoError:
        raise InvalidParams("Select a supported square MP4 recording", field="path") from None
    if actual.duration_seconds != seconds:
        raise InvalidParams("The round video duration changed", field="duration")
    handle.seek(0)
    return actual.duration_ms


def _unique_fields(fields):
    result = {}
    for key, value in fields:
        if key in result:
            raise ValueError("Duplicate receipt field")
        result[key] = value
    return result


def thumbhash(content: bytearray, video_id: int, token: str, response_id) -> bytes | None:
    malformed = PluginError("MAX returned an invalid round-video upload receipt")
    try:
        payload = json.loads(content, object_pairs_hook=_unique_fields)
    except (ValueError, RecursionError):
        raise malformed from None
    if (not isinstance(payload, dict) or payload.get("error") is not None
            or payload.get("videoId") is not None and response_id(payload["videoId"]) != video_id
            or payload.get("token") is not None and payload["token"] != token):
        raise malformed
    encoded = payload.get("thumbhash")
    if encoded is None or encoded == "":
        return None
    if not isinstance(encoded, str) or len(encoded) > 4096:
        raise malformed
    try:
        data = base64.b64decode(encoded + "=" * (-len(encoded) % 4), validate=True)
    except ValueError:
        raise malformed from None
    canonical = base64.b64encode(data).decode("ascii")
    if encoded not in (canonical, canonical.rstrip("=")):
        raise malformed
    return data


def send_payload(payload: dict, protocol) -> dict:
    from pymax.protocol.tcp import TcpProtocol
    from pymax.protocol.ws import WsProtocol

    if "thumbhash" not in payload or type(protocol) is TcpProtocol:
        return payload
    if type(protocol) is WsProtocol:
        # The pinned JSON encoder treats bytes as UTF-8. The vendor attachment
        # accepts an omitted thumbhash; retain all identity and duration fields.
        return {key: value for key, value in payload.items() if key != "thumbhash"}
    raise PluginError("MAX uses an unsupported round-video encoder")


def receipt(part, attachment, response_id) -> int:
    if (not isinstance(part, dict) or part.get("_type") != "VIDEO"
            or type(part.get("videoType")) is not int or part["videoType"] != 1
            or any(name in part for name in ("audioId", "audio_id", "video_id", "video_type"))
            or response_id(part.get("videoId")) != attachment.id
            or part.get("token") != attachment.payload["token"]):
        raise PluginError("MAX did not confirm the requested round video")
    from contact_hub_sdk.round_video import MAX_EDGE

    width, height = part.get("width"), part.get("height")
    if type(width) is not int or type(height) is not int or not 0 < width == height <= MAX_EDGE:
        raise PluginError("MAX did not confirm a square round video")
    expected = attachment.payload["duration"]
    duration = part.get("duration")
    if duration is not None and (type(duration) is not int or duration != expected):
        raise PluginError("MAX returned a different round video duration")
    return (expected + 999) // 1000
