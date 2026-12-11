"""MAX attachment upload and correlation before final message dispatch."""
from __future__ import annotations

import asyncio
import json
import os
import stat
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path
from typing import BinaryIO, NamedTuple
from urllib.parse import parse_qs, quote, urlsplit

from contact_hub_sdk import InvalidParams, NotSupported, PluginError

from . import media, video_note, voice

MAX_UPLOAD_BYTES = 2 * 1024**3


@dataclass(frozen=True)
class Uploaded:
    kind: str
    id: int
    payload: dict


class Opened(NamedTuple):
    handle: BinaryIO
    info: os.stat_result
    name: str
    kind: str
    image: str | None
    duration_ms: int | None


def require_recording_response(frame, opcode) -> None:
    from pymax.protocol import Command, InboundFrame

    # The pinned pending resolver matches command and sequence, but not opcode.
    if (type(frame) is not InboundFrame or frame.opcode != opcode
            or frame.cmd != Command.RESPONSE or frame.seq is None):
        raise PluginError("MAX returned an unrelated recording response")


def same_source(handle, original):
    info = os.fstat(handle.fileno())
    return (info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns) == (
        original.st_dev, original.st_ino, original.st_size, original.st_mtime_ns, original.st_ctime_ns)


@contextmanager
def upload_source(params, *, album=False):
    path = Path(params.path)
    if not path.is_absolute() or ".." in path.parts:
        raise InvalidParams("Select an absolute local file", field="path")
    try:
        parent = media.directory_fd(path.parent)
        try:
            fd = os.open(path.name, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW, dir_fd=parent)
        finally:
            os.close(parent)
    except (OSError, ValueError):
        raise InvalidParams("The selected file cannot be opened", field="path") from None
    with os.fdopen(fd, "rb") as handle:
        info = os.fstat(handle.fileno())
        if not stat.S_ISREG(info.st_mode) or info.st_size <= 0:
            raise InvalidParams("Select a nonempty regular file", field="path")
        if info.st_size > MAX_UPLOAD_BYTES:
            raise NotSupported("The selected file exceeds the MAX upload size limit")
        name = path.name if params.filename is None else params.filename
        if (not name or name in {".", ".."} or len(name.encode()) > 255
                or any(c in "/\\" or ord(c) < 32 or ord(c) == 127 for c in name)):
            raise InvalidParams("Enter a plain file name", field="filename")
        prefix = handle.read(16)
        handle.seek(0)
        image = ("image/jpeg" if prefix.startswith(b"\xff\xd8\xff") else
                 "image/png" if prefix.startswith(b"\x89PNG\r\n\x1a\n") else None)
        kind = params.kind or "auto"
        if kind not in {"auto", "photo", "document", "video", "voice", "video_note"}:
            raise NotSupported("MAX upload supports photos, videos, recordings and documents")
        if kind in {"voice", "video_note"} and params.as_file:
            raise InvalidParams("A recording cannot be sent as a document", field="as_file")
        if params.as_file or kind == "auto":
            if album and not params.as_file and prefix[4:8] == b"ftyp":
                kind = "video"
            else:
                kind = "photo" if image and not params.as_file and info.st_size <= media.MAX_IMAGE_BYTES else "document"
        if album and kind not in {"photo", "video"}:
            raise InvalidParams("Select JPEG or PNG photos and MP4 videos for a MAX album", field="items")
        if kind == "photo" and (image is None or info.st_size > media.MAX_IMAGE_BYTES):
            raise InvalidParams("Select a JPEG or PNG of at most 16 MiB", field="path")
        if kind == "video" and prefix[4:8] != b"ftyp":
            raise InvalidParams("Select an MP4 video", field="path")
        duration = None
        if kind in {"voice", "video_note"}:
            recording = voice if kind == "voice" else video_note
            duration = recording.duration_ms(handle, info.st_size, params.duration)
        if duration is not None and not same_source(handle, info):
            raise InvalidParams("The selected file changed before upload", field="path")
        yield Opened(handle, info, name, kind, image, duration)


async def bounded_receipt(response, check, upload_kind: str) -> bytearray:
    content = bytearray()
    async for part in response.content.iter_chunked(8192):
        check()
        content.extend(part)
        if len(content) > 65536:
            raise PluginError(f"MAX did not return a bounded {upload_kind} upload receipt")
    return content


async def upload(adapter, invoke, check, source, progress, response_id):
    import aiohttp
    from pymax.api.response import require_payload_dict
    from pymax.api.uploads.payloads import UploadPayload, VideoNoteAttachPayload, VoiceAttachPayload
    from pymax.protocol import Opcode

    handle, info, name, kind, image, duration_ms = source
    opcode = {"photo": Opcode.PHOTO_UPLOAD, "video": Opcode.VIDEO_UPLOAD, "video_note": Opcode.VIDEO_UPLOAD,
              "voice": Opcode.VIDEO_UPLOAD, "document": Opcode.FILE_UPLOAD}[kind]
    recording_type = {"video_note": 1, "voice": 2}.get(kind)
    request = UploadPayload(type=recording_type, uploader_type=1) if recording_type is not None else UploadPayload()
    response = await invoke(opcode, request.to_payload())
    if recording_type is not None:
        require_recording_response(response, Opcode.VIDEO_UPLOAD)
    envelope = require_payload_dict(response)
    check()
    tls = adapter.client._app.api.uploads.ssl_ctx
    if kind == "photo":
        url = media.https_url(envelope.get("url"))
        declared = parse_qs(urlsplit(url).query)
        ids = declared.get("photos") or declared.get("photoIds")
        body = handle.read(info.st_size + 1)
        if len(body) != info.st_size or not same_source(handle, info):
            raise InvalidParams("The selected file changed during upload", field="path")
        fields = aiohttp.FormData()
        fields.add_field("file", body, filename="image" + media.IMAGE_TYPES[image], content_type=image)
        async with media.session(timeout=120) as http:
            async with http.post(url, data=fields, ssl=tls, allow_redirects=False) as response:
                check()
                if response.status != 200:
                    raise PluginError("MAX rejected the photo upload")
                content = await bounded_receipt(response, check, "photo")
                await response.wait_for_close()
                check()
        receipt = json.loads(content)
        photos = receipt.get("photos") if isinstance(receipt, dict) else None
        if not isinstance(photos, dict) or len(photos) != 1:
            raise PluginError("MAX did not confirm one uploaded photo")
        key, row = next(iter(photos.items()))
        ident = response_id(key)
        token = row.get("token") if isinstance(row, dict) else None
        if (ids is not None and ids != [key]) or not isinstance(token, str) or not token:
            raise PluginError("MAX photo upload receipt contradicts the request")
        await progress(info.st_size, info.st_size)
        check()
        return Uploaded("PHOTO", ident, {"_type": "PHOTO", "photoToken": token})

    rows = envelope.get("info")
    if not isinstance(rows, list) or len(rows) != 1 or not isinstance(rows[0], dict):
        raise PluginError("MAX did not return one upload destination")
    row = rows[0]
    native_kind, identity = {"video": ("VIDEO", "videoId"), "video_note": ("VIDEO", "videoId"),
                             "voice": ("AUDIO", "videoId"), "document": ("FILE", "fileId")}[kind]
    ident = response_id(row.get(identity))
    url = media.https_url(row.get("url"))
    attachment = {"_type": native_kind, identity: ident}
    token = row.get("token")
    if kind == "video":
        if not isinstance(token, str) or not token:
            raise PluginError("MAX did not return a video upload token")
        attachment.update(token=token, videoType=0)
    if recording_type is not None:
        if ident == 0 or not isinstance(token, str) or not 0 < len(token) <= 4096 or duration_ms is None:
            raise PluginError("MAX did not return a valid recording upload destination")
        if kind == "voice":
            # Pinned VoiceAttachPayload uses AUDIO and the upload token, not videoId.
            attachment = VoiceAttachPayload(video_id=ident, token=token, duration=duration_ms,
                                            wave=bytes(80)).to_payload()

    # The pinned file/video uploader waits for notification 136 as well as
    # the HTTP receipt. Its callback models discard the optional error field.
    # The raw adapter listener preserves it and resolves only an exact ID/type.
    waiter = asyncio.get_running_loop().create_future()
    key = ("audioId" if kind == "voice" else identity, ident)
    sent = 0

    async def chunks():
        nonlocal sent
        while sent < info.st_size:
            check()
            part = handle.read(min(media.CHUNK_BYTES, info.st_size - sent))
            if not part:
                raise InvalidParams("The selected file changed during upload", field="path")
            sent += len(part)
            await progress(sent, info.st_size)
            check()
            yield part

    headers = {"Content-Disposition": f"attachment; filename={quote(name)}", "Content-Length": str(info.st_size),
               "Content-Range": f"{'bytes ' if kind != 'document' else ''}0-{info.st_size - 1}/{info.st_size}",
               "Content-Type": "application/octet-stream"}
    if kind == "voice":
        config = adapter.client._app.config
        agent = config.device.user_agent
        headers["User-Agent"] = quote(f"OKMessages/{config.app_version} ({agent.os_version};"
                                      f" {agent.device_name}; {agent.screen})")
    if recording_type is not None:
        headers["Connection"] = "keep-alive"
    if key in adapter._upload_ready:
        raise PluginError("MAX returned an upload identity already in use")
    adapter._upload_ready[key] = waiter
    try:
        async with media.session(timeout=420) as http:
            async with http.post(url, data=chunks(), headers=headers, ssl=tls, allow_redirects=False) as response:
                if response.status != 200:
                    raise PluginError("MAX rejected the media upload")
                if kind == "video_note":
                    content = await bounded_receipt(response, check, "round-video")
                    thumbhash = video_note.thumbhash(content, ident, token, response_id)
                    attachment = VideoNoteAttachPayload(video_id=ident, token=token, duration=duration_ms,
                                                        thumbhash=thumbhash).to_payload()
                await response.wait_for_close()
        check()
        if sent != info.st_size or not same_source(handle, info):
            raise InvalidParams("The selected file changed during upload", field="path")
        # The pinned recording profiles go from successful HTTP to one send.
        # An observed matching rejection vetoes it. Neither HTTP nor an
        # optional readiness notification confirms the message itself.
        if recording_type is None or waiter.done():
            if await asyncio.wait_for(waiter, timeout=60) is not True:
                raise PluginError("MAX could not process the uploaded media")
        check()
    finally:
        adapter._upload_ready.pop(key, None)
    return Uploaded(native_kind, ident, attachment)


def voice_receipt(part, attachment: Uploaded, response_id) -> int:
    if not isinstance(part, dict) or part.get("_type") != "AUDIO" or any(
            name in part for name in ("audio_id", "videoId", "video_id")):
        raise PluginError("MAX did not confirm the requested voice attachment")
    audio_id, token = part.get("audioId"), part.get("token")
    if ((audio_id is None and token is None) or audio_id is not None and response_id(audio_id) != attachment.id
            or token is not None and (not isinstance(token, str) or token != attachment.payload["token"])):
        raise PluginError("MAX did not confirm the requested voice identity")
    duration = part.get("duration")
    expected = attachment.payload["duration"]
    if duration is not None and (type(duration) is not int or duration != expected):
        raise PluginError("MAX returned a different voice duration")
    return (expected + 999) // 1000
