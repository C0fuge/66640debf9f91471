"""Bounded HTTP transfers for message-scoped MAX media and avatars."""
from __future__ import annotations

import ipaddress
import os
import re
import socket
import uuid
from collections.abc import Callable
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path
from urllib.parse import urljoin, urlsplit

from contact_hub_sdk import NotFound, NotSupported, PluginError
from contact_hub_sdk import types as T, to_wire

MAX_DOWNLOAD_BYTES = 2 * 1024**3
BOUNDED_CAPABILITY = "media.download_bounded"
HTTP_BOUNDED_CAPABILITY = "media.download_bounded_http"
MAX_IMAGE_BYTES = 16 * 1024**2
MAX_ALBUM_ITEMS = 10
ALBUM_FIELDS = {"PHOTO": ("photo_id", "photoId"), "VIDEO": ("video_id", "videoId")}
CHUNK_BYTES = 256 * 1024
IMAGE_TYPES = {"image/jpeg": ".jpg", "image/png": ".png", "image/webp": ".webp", "image/gif": ".gif"}
AUDIO_TYPES = {"audio/ogg": ".ogg", "audio/opus": ".ogg", "audio/mpeg": ".mp3", "audio/mp4": ".m4a", "audio/x-m4a": ".m4a"}


@dataclass(frozen=True)
class Source:
    url: str
    kind: str
    expected: int | None = None
    # The original authenticated message/attachment connection, available only
    # for Native media with no integer wire size.
    http_check: Callable[[], None] | None = None


def selected_attachment(message):
    if len(message.attaches) != 1:
        return None
    attachment = message.attaches[0]
    return attachment if attachment.type in {"PHOTO", "FILE", "VIDEO", "AUDIO"} else None


def project(message) -> T.Media | None:
    att = selected_attachment(message)
    return project_attachment(att) if att is not None else None


def project_attachment(att) -> T.Media:
    if att.type == "FILE":
        return T.Media(kind="document", filename=att.name, bytes=max(0, att.size))
    if att.type == "AUDIO":
        return T.Media(kind="voice")
    kind = "photo" if att.type == "PHOTO" else "video_note" if att.video_type == 1 else "video"
    return T.Media(kind=kind, width=att.width if att.width > 0 else None,
                   height=att.height if att.height > 0 else None)


def album_items(message):
    if not 2 <= len(message.attaches) <= MAX_ALBUM_ITEMS:
        return []
    items = []
    seen = set()
    for attachment in message.attaches:
        fields = ALBUM_FIELDS.get(attachment.type)
        if fields is None or attachment.type == "VIDEO" and attachment.video_type != 0:
            return []
        ident = getattr(attachment, fields[0])
        if type(ident) is not int or not -(2**63) <= ident < 2**63 or ident == 0:
            return []
        key = f"{attachment.type.lower()}:{ident}"
        if key in seen:
            return []
        seen.add(key)
        items.append((key, attachment))
    return items


def project_album(message):
    return [{"id": key, "media": to_wire(project_attachment(attachment))}
            for key, attachment in album_items(message)]


def raw_album_ids(parts, read_id, *, strict=False):
    if not isinstance(parts, list) or not 2 <= len(parts) <= MAX_ALBUM_ITEMS:
        raise PluginError("MAX did not return a bounded attachment album")
    keys = []
    for part in parts:
        kind = part.get("_type") if isinstance(part, dict) else None
        fields = ALBUM_FIELDS.get(kind) if isinstance(kind, str) else None
        if fields is None or kind == "VIDEO" and (type(part.get("videoType")) is not int or part["videoType"] != 0):
            raise PluginError("MAX returned an unsupported album item")
        if strict and any(key in part for key in ("photo_id", "video_id", "video_type", "audio_id", "audioId")):
            raise PluginError("MAX returned a contradictory album item identity")
        ident = read_id(part.get(fields[1]))
        if ident == 0:
            raise PluginError("MAX returned an invalid album item ID")
        keys.append(f"{kind.lower()}:{ident}")
    if len(set(keys)) != len(keys):
        raise PluginError("MAX returned duplicate album attachments")
    return keys


def https_url(url: str) -> str:
    if not isinstance(url, str) or not url or len(url) > 16384 or any(ord(c) <= 32 or ord(c) == 127 for c in url):
        raise PluginError("MAX returned an invalid media URL")
    parsed = urlsplit(url)
    if (parsed.scheme != "https" or not parsed.hostname or parsed.username is not None
            or parsed.password is not None or parsed.port not in (None, 443) or parsed.fragment
            or "\\" in parsed.netloc):
        raise PluginError("MAX returned an invalid media URL")
    try:
        ipaddress.ip_address(parsed.hostname)
    except ValueError:
        # Reject IP literals, including cases aiohttp would bypass the resolver.
        if re.fullmatch(r"(?:[a-zA-Z0-9](?:[a-zA-Z0-9-]*[a-zA-Z0-9])?\.)+[a-zA-Z][a-zA-Z0-9-]*", parsed.hostname):
            return url
    raise PluginError("MAX returned an invalid media host")


def public_address(address: str) -> bool:
    value = ipaddress.ip_address(address)
    if isinstance(value, ipaddress.IPv6Address) and value.ipv4_mapped is not None:
        value = value.ipv4_mapped
    return value.is_global and not value.is_multicast and not value.is_reserved


def session(*, timeout=300):
    # URLs used by the first-party client can be supplied dynamically. Pin the
    # public addresses resolved for the actual HTTPS connection, including each
    # redirect. Use no ambient proxies/cookies and send no MAX protocol credentials.
    import aiohttp
    from aiohttp.abc import AbstractResolver

    class PublicResolver(AbstractResolver):
        async def resolve(self, host, port=0, family=socket.AF_INET):
            import asyncio
            resolved = await asyncio.get_running_loop().getaddrinfo(host, port, family=family,
                                                                    type=socket.SOCK_STREAM)
            if not resolved or any(not public_address(row[4][0]) for row in resolved):
                raise OSError("MAX media host does not resolve exclusively to public addresses")
            return [{"hostname": host, "host": sockaddr[0], "port": sockaddr[1], "family": fam,
                     "proto": proto, "flags": socket.AI_NUMERICHOST}
                    for fam, _, proto, _, sockaddr in resolved]

        async def close(self):
            pass

    return aiohttp.ClientSession(connector=aiohttp.TCPConnector(resolver=PublicResolver()),
                                 cookie_jar=aiohttp.DummyCookieJar(), auto_decompress=False,
                                 timeout=aiohttp.ClientTimeout(total=timeout, sock_connect=30, sock_read=30))


def directory_fd(path: Path, *, create=False) -> int:
    if not path.is_absolute() or ".." in path.parts:
        raise PluginError("MAX media cache is invalid")
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
    parent = os.open("/", flags)
    try:
        for index, name in enumerate(path.parts[1:]):
            try:
                child = os.open(name, flags, dir_fd=parent)
            except FileNotFoundError:
                if not create or index != len(path.parts) - 2:
                    raise
                try:
                    os.mkdir(name, mode=0o700, dir_fd=parent)
                except FileExistsError:
                    pass
                child = os.open(name, flags, dir_fd=parent)
            os.close(parent)
            parent = child
        return parent
    except BaseException:
        os.close(parent)
        raise


@contextmanager
def cache_file(root: Path, suffix: str):
    directory = root / "max-media"
    root_fd = directory_fd(root, create=True)
    try:
        try:
            os.mkdir(directory.name, mode=0o700, dir_fd=root_fd)
        except FileExistsError:
            pass
        parent = os.open(directory.name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=root_fd)
    finally:
        os.close(root_fd)
    token = uuid.uuid4().hex
    temporary, final = f".{token}.part", token + suffix
    try:
        fd = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600, dir_fd=parent)
        with os.fdopen(fd, "wb") as handle:
            def publish(check):
                handle.flush()
                os.fsync(handle.fileno())
                current = directory_fd(directory)
                try:
                    old, new = os.fstat(parent), os.fstat(current)
                    if (old.st_dev, old.st_ino) != (new.st_dev, new.st_ino):
                        raise PluginError("MAX media cache changed during download")
                finally:
                    os.close(current)
                check()
                os.link(temporary, final, src_dir_fd=parent, dst_dir_fd=parent, follow_symlinks=False)
                os.unlink(temporary, dir_fd=parent)
                os.fsync(parent)
                return str(directory / final)

            yield handle, publish
    finally:
        try:
            os.unlink(temporary, dir_fd=parent)
        except FileNotFoundError:
            pass
        os.close(parent)


def media_type(kind, mime):
    if kind == "image":
        suffix = IMAGE_TYPES.get(mime)
    elif kind == "video":
        suffix = ".mp4" if mime == "video/mp4" else None
    elif kind == "audio":
        suffix = AUDIO_TYPES.get(mime)
    else:
        return "application/octet-stream", ".bin"
    if suffix is None:
        raise NotSupported("MAX returned an unsupported media format")
    return mime, suffix


def require_bounded_size(expected, limit):
    if type(expected) is not int or not 1 <= expected <= limit:
        raise NotSupported("MAX could not confirm a full attachment within the download limit",
                           capability=BOUNDED_CAPABILITY)


def bounded_http_size(response, limit):
    lengths = []
    encodings = []
    for name, value in response.raw_headers:
        name = name.lower()
        if name == b"content-length":
            lengths.append(value)
        elif name == b"content-encoding":
            encodings.append(value.lower())
        elif name in (b"content-range", b"transfer-encoding"):
            raise PluginError("MAX did not return a complete media object")
    if len(lengths) != 1 or not re.fullmatch(rb"[1-9][0-9]{0,9}", lengths[0]) or encodings not in ([], [b"identity"]):
        raise PluginError("MAX did not return one exact media size")
    total = int(lengths[0])
    if type(response.content_length) is not int or response.content_length != total:
        raise PluginError("MAX returned conflicting media sizes")
    if total > limit:
        raise NotSupported("The MAX attachment exceeds the download size limit",
                           capability=HTTP_BOUNDED_CAPABILITY)
    return total


async def download(cache, source, check, progress=None, *, max_bytes=None):
    limit = MAX_IMAGE_BYTES if source.kind == "image" else MAX_DOWNLOAD_BYTES
    native_check = source.http_check if (max_bytes is not None and source.expected is None
                                         and source.kind in {"image", "video", "audio"}) else None
    http_bound = native_check is not None
    if max_bytes is not None:
        limit = min(limit, max_bytes)
        if not http_bound:
            require_bounded_size(source.expected, limit)
    elif source.expected is not None and not 0 <= source.expected <= limit:
        raise NotSupported("The MAX attachment exceeds the download size limit")

    def current():
        check()
        if native_check is not None:
            native_check()

    request = {"headers": {"Accept-Encoding": "identity"}} if http_bound else {}
    url = source.url
    current()
    async with session() as http:
        for _ in range(5):
            current()
            async with http.get(https_url(url), allow_redirects=False, **request) as response:
                current()
                if response.status in {301, 302, 303, 307, 308} and response.headers.get("Location"):
                    url = urljoin(url, response.headers["Location"])
                    continue
                if response.status in {404, 410}:
                    raise NotFound(kind="media")
                if response.status != 200 or response.headers.get("Content-Encoding", "identity").lower() != "identity":
                    raise PluginError("MAX did not return a complete media object")
                mime, suffix = media_type(source.kind, response.content_type)
                total = bounded_http_size(response, limit) if http_bound else response.content_length
                if max_bytes is not None and not http_bound and (response.headers.get("Content-Range") is not None
                        or total is not None and (type(total) is not int or total <= 0)):
                    raise PluginError("MAX did not return a complete media object")
                if total is not None and total > limit:
                    raise NotSupported("The MAX attachment exceeds the download size limit")
                if source.expected is not None:
                    if total is not None and total != source.expected:
                        raise PluginError("MAX attachment size differs from the message")
                    total = source.expected
                received = 0
                with cache_file(cache, suffix) as (handle, publish):
                    async for chunk in response.content.iter_chunked(CHUNK_BYTES):
                        current()
                        received += len(chunk)
                        if received > limit or total is not None and received > total:
                            raise PluginError("MAX attachment exceeded its declared size")
                        handle.write(chunk)
                        if progress is not None:
                            await progress(received, total)
                    if (total is not None and received != total) or received == 0 and total != 0:
                        raise PluginError("MAX returned an incomplete attachment")
                    return T.MediaDownloadResult(path=publish(current), mime=mime, bytes=received)
    raise PluginError("MAX media redirected too many times")
