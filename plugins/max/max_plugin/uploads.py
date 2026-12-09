"""MAX attachment upload and correlation before final message dispatch."""
from __future__ import annotations

import asyncio
import json
import os
import stat
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path
from urllib.parse import parse_qs, quote, urlsplit

from contact_hub_sdk import InvalidParams, NotSupported, PluginError

from . import media

MAX_UPLOAD_BYTES = 2 * 1024**3


@dataclass(frozen=True)
class Uploaded:
    kind: str
    id: int
    payload: dict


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
        if kind not in {"auto", "photo", "document", "video"}:
            raise NotSupported("MAX upload supports photos, videos and documents")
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
        yield handle, info, name, kind, image


async def upload(adapter, invoke, check, source, progress, response_id):
    import aiohttp
    from pymax.api.response import require_payload_dict
    from pymax.api.uploads.payloads import UploadPayload
    from pymax.protocol import Opcode

    handle, info, name, kind, image = source
    opcode = {"photo": Opcode.PHOTO_UPLOAD, "video": Opcode.VIDEO_UPLOAD, "document": Opcode.FILE_UPLOAD}[kind]
    envelope = require_payload_dict(await invoke(opcode, UploadPayload().to_payload()))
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
                content = bytearray()
                async for part in response.content.iter_chunked(8192):
                    check()
                    content.extend(part)
                    if len(content) > 65536:
                        raise PluginError("MAX did not return a bounded photo upload receipt")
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
    native_kind = "VIDEO" if kind == "video" else "FILE"
    identity = "videoId" if kind == "video" else "fileId"
    ident = response_id(row.get(identity))
    url = media.https_url(row.get("url"))
    attachment = {"_type": native_kind, identity: ident}
    if kind == "video":
        token = row.get("token")
        if not isinstance(token, str) or not token:
            raise PluginError("MAX did not return a video upload token")
        attachment.update(token=token, videoType=0)

    # The pinned file/video uploader waits for notification 136 as well as
    # the HTTP receipt. Its callback models discard the optional error field.
    # The raw adapter listener preserves it and resolves only an exact ID/type.
    waiter = asyncio.get_running_loop().create_future()
    key = (identity, ident)
    if key in adapter._upload_ready:
        raise PluginError("MAX returned an upload identity already in use")
    adapter._upload_ready[key] = waiter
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
               "Content-Range": f"{'bytes ' if kind == 'video' else ''}0-{info.st_size - 1}/{info.st_size}",
               "Content-Type": "application/octet-stream"}
    try:
        async with media.session(timeout=420) as http:
            async with http.post(url, data=chunks(), headers=headers, ssl=tls, allow_redirects=False) as response:
                if response.status != 200:
                    raise PluginError("MAX rejected the media upload")
                await response.wait_for_close()
        check()
        if sent != info.st_size or not same_source(handle, info):
            raise InvalidParams("The selected file changed during upload", field="path")
        if await asyncio.wait_for(waiter, timeout=60) is not True:
            raise PluginError("MAX could not process the uploaded media")
        check()
    finally:
        adapter._upload_ready.pop(key, None)
    return Uploaded(native_kind, ident, attachment)
