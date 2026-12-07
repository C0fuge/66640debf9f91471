"""Explicit bounded static previews; never fetch a sticker's main/animated file."""
import asyncio
import io
import os
import stat
import struct
import zlib
from time import monotonic

from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from telethon import types as tl, utils

from . import sticker_writes
from .cache import atomic_file
from .downloads import DownloadQueue
from .stickers import integer
from .session import translated

THUMB_LIMIT = 2 * 1024**2
STATIC_TYPES = frozenset("smxywabcd")


class Sink:
    def __init__(self):
        self.buffer = io.BytesIO()

    def write(self, data):
        if self.tell() + len(data) > THUMB_LIMIT:
            raise rpc.NotSupported("Sticker thumbnail exceeds the local size limit.", capability="stickers")
        return self.buffer.write(data)

    def tell(self):
        return self.buffer.tell()

    def flush(self):
        pass


def static_format(data, *, capability="stickers"):
    """Allow static image containers, without executing or decoding their content."""
    if data.startswith(b"\xff\xd8\xff") and data.endswith(b"\xff\xd9"):
        return ".jpg"
    if data.startswith(b"\x89PNG\r\n\x1a\n"):
        offset, count, image = 8, 0, False
        while offset + 12 <= len(data) and count < 1024:
            size = int.from_bytes(data[offset:offset + 4], "big")
            kind = data[offset + 4:offset + 8]
            end = offset + 12 + size
            if end > len(data) or kind == b"acTL":
                break
            body = data[offset + 4:end - 4]
            if zlib.crc32(body) != int.from_bytes(data[end - 4:end], "big"):
                break
            if count == 0 and (kind != b"IHDR" or size != 13):
                break
            if kind == b"IHDR":
                if count != 0 or size != 13:
                    break
                width, height = struct.unpack(">II", data[offset + 8:offset + 16])
                if not 0 < width <= 4096 or not 0 < height <= 4096:
                    break
            image |= kind == b"IDAT" and size > 0
            if kind == b"IEND":
                if size == 0 and end == len(data) and image:
                    return ".png"
                break
            offset, count = end, count + 1
    if len(data) >= 20 and data[:4] == b"RIFF" and data[8:12] == b"WEBP" and int.from_bytes(data[4:8], "little") == len(data) - 8:
        offset, count, image = 12, 0, False
        while offset + 8 <= len(data) and count < 1024:
            kind, size = data[offset:offset + 4], int.from_bytes(data[offset + 4:offset + 8], "little")
            end = offset + 8 + size
            if end > len(data) or kind in {b"ANIM", b"ANMF"}:
                break
            if kind == b"VP8X" and (size != 10 or data[offset + 8] & 2):
                break
            image |= kind in {b"VP8 ", b"VP8L"} and size > 0
            offset, count = end + size % 2, count + 1
            if offset == len(data) and image:
                return ".webp"
    raise rpc.NotSupported("Telegram did not return a supported static thumbnail.", capability=capability)


def choose(document):
    choices, stripped = [], []
    for size in document.thumbs or []:
        if isinstance(size, tl.PhotoStrippedSize) and size.type == "i":
            stripped.append(size)
        elif isinstance(size, (tl.PhotoSize, tl.PhotoCachedSize, tl.PhotoSizeProgressive)) and size.type in STATIC_TYPES:
            integer(size.w, minimum=1)
            integer(size.h, minimum=1)
            choices.append(size)
    # Prefer a real static preview to the extremely low-resolution stripped JPEG.
    return min(choices, key=lambda s: (s.w * s.h, s.type), default=None) or next(iter(stripped), None)


def invalidate(account):
    work = account.data.pop("sticker_thumb_work", None)
    if work is not None and "state" in work:
        work["state"]["cancelled"] = True
    account.data["sticker_thumb_ready"] = False


async def drain(account):
    tasks = account.data.get("sticker_thumb_tasks")
    if tasks:
        await asyncio.shield(asyncio.gather(*tuple(tasks), return_exceptions=True))


class Guard:
    def __init__(self, plugin, account, client, work, state, document):
        self.plugin, self.account, self.client, self.work, self.state = plugin, account, client, work, state
        self.account_id = account.id
        self.task = asyncio.current_task()
        self.document, self.catalog, self.me, self.caps = document, work["catalog"], work["me"], work["caps"]

    def check(self):
        if (self.account.id != self.account_id or self.plugin.accounts.get(self.account_id) is not self.account
                or not self.account.running or self.account.state != "connected"
                or self.account.data.get("client") is not self.client
                or self.account.data.get("sticker_thumb_work") is not self.work
                or self.account.data.get("sticker_thumb_ready", True) is not True
                or self.account.data.get("sticker_catalog") is not self.catalog
                or self.catalog.me != self.me
                or self.plugin.capabilities is not self.caps or self.caps.get("stickers") is not True):
            raise rpc.Unavailable("This thumbnail belongs to an unavailable account run.")
        self.catalog.check_public(self.state["epoch"])
        if monotonic() >= self.state["deadline"]:
            raise rpc.RpcTimeout()
        if self.state["cancelled"] or self.task.cancelling():
            raise rpc.Cancelled()

    async def self_identity(self):
        self.check()
        try:
            me = await self.client.get_me()
        finally:
            self.check()
        if (not isinstance(me, tl.User) or me.is_self is not True or me.min is not None and me.min is not False
                or type(me.id) is not int or me.id != self.me):
            raise rpc.Unavailable("The original Telegram thumbnail identity changed.")
        peer = utils.get_input_peer(me, allow_self=False)
        if not isinstance(peer, tl.InputPeerUser) or peer.user_id != self.me:
            raise rpc.Unavailable("The original Telegram thumbnail identity changed.")


async def invoke(plugin, account, client, params):
    from . import sign_out
    sign_out.handler_admission(plugin,account,method if "method" in locals() else "native.direct")
    if params.account_id != account.id:
        raise rpc.InvalidParams(field="account_id")
    if not isinstance(params.sticker_id, str) or not 1 <= len(params.sticker_id) <= 256:
        raise rpc.InvalidParams(field="sticker_id")
    sticker_writes.readable(plugin, account)
    catalog = account.data.get("sticker_catalog")
    if catalog is None or type(catalog.me) is not int or not 0 < catalog.me < 2**63:
        raise rpc.Unavailable("Read the original sticker catalog before requesting a thumbnail.")
    pool = getattr(plugin, "_sticker_thumb_pool", None)
    if pool is None:
        pool = {"accounts": set(), "tasks": set()}
        plugin._sticker_thumb_pool = pool
    if account.id in pool["accounts"] or len(pool["accounts"]) >= 4:
        raise rpc.Unavailable("Too many sticker thumbnail operations are active.")
    # Resolve synchronously once. No catalog lock/waiter, raw-ID interpretation,
    # refreshed reference, or replacement lookup can heal this exact snapshot.
    document = catalog.resolve(params.sticker_id, "d")
    if not isinstance(document, tl.Document):
        raise rpc.Internal("The sticker reference is invalid.")
    work = account.data.get("sticker_thumb_work")
    if (work is None or work["client"] is not client or work["catalog"] is not catalog
            or work["caps"] is not plugin.capabilities or work["me"] != catalog.me):
        work = {"client": client, "catalog": catalog, "caps": plugin.capabilities, "me": catalog.me}
        account.data["sticker_thumb_work"] = work
    state = {"epoch": catalog.public_epoch(), "cancelled": False, "deadline": monotonic() + METHODS["stickers.thumb"].timeout_seconds}
    work["state"] = state
    guard = Guard(plugin, account, client, work, state, document)
    guard.check()
    owned = account.data.setdefault("sticker_thumb_tasks", set())
    pool["accounts"].add(account.id)
    task = asyncio.create_task(perform(guard, pool))
    pool["tasks"].add(task)
    owned.add(task)
    def completed(task):
        pool["tasks"].discard(task)
        owned.discard(task)
        if not task.cancelled():
            task.exception()
    task.add_done_callback(completed)
    try:
        return await asyncio.shield(task)
    except asyncio.CancelledError:
        state["cancelled"] = True
        raise rpc.Cancelled() from None


async def perform(guard, pool):
    guard.task = asyncio.current_task()
    try:
        async with asyncio.timeout(METHODS["stickers.thumb"].timeout_seconds):
            await guard.self_identity()
            result = await _thumbnail(guard)
            await guard.self_identity()
            guard.check()
            return result
    except (Exception, asyncio.CancelledError) as error:
        if isinstance(error, TimeoutError):
            raise rpc.RpcTimeout() from None
        raise (translated(error) if isinstance(error, Exception) else rpc.Cancelled()) from None
    finally:
        # Publication or losing any async waiter is not native/FS settlement.
        pool["accounts"].discard(guard.account_id)


async def _thumbnail(guard):
    account, client, document = guard.account, guard.client, guard.document
    selected = choose(document)
    if selected is None:
        guard.check()
        return dto.PathResult()
    queue = account.data.setdefault("download_queue", DownloadQueue())
    async with queue.slot():
        guard.check()
        sink = Sink()
        if isinstance(selected, tl.PhotoCachedSize):
            sink.write(selected.bytes)
        elif isinstance(selected, tl.PhotoStrippedSize):
            sink.write(utils.stripped_photo_to_jpg(selected.bytes))
        else:
            expected = integer(max(selected.sizes) if isinstance(selected, tl.PhotoSizeProgressive) and selected.sizes else
                               selected.size if isinstance(selected, tl.PhotoSize) else 0, minimum=1)
            if expected > THUMB_LIMIT:
                raise rpc.NotSupported("Sticker thumbnail exceeds the local size limit.", capability="stickers")

            async def progress(done, total):
                guard.check()
                await account.progress(int(done), int(total) if total is not None else None, direction="download")
                guard.check()

            location = tl.InputDocumentFileLocation(document.id, document.access_hash,
                                                   document.file_reference, selected.type)
            # Pinned download_file writes to supplied streams and returns None
            # on success. Actual bytes/size, not that return value, confirm it.
            await client.download_file(location, file=sink, file_size=expected,
                                       dc_id=document.dc_id, progress_callback=progress)
            guard.check()
            if sink.tell() != expected:
                raise rpc.Internal("Telegram returned an incomplete sticker thumbnail.")
        data = sink.buffer.getvalue()
        if not data:
            raise rpc.NotFound(kind="thumbnail")
        suffix = static_format(data)
        # The download is bounded before publication; no temporary filesystem
        # artifact exists while the network operation can be cancelled.
        guard.check()
        path = await _publish(guard, data, suffix)
        guard.check()
        return dto.PathResult(path=path)


def _publish_sync(guard, data, suffix, limit):
    guard.check()
    account = guard.account
    with atomic_file(account.cache_dir, suffix, limit=limit) as (stream, publish):
        stream.write(data)
        path = publish(check=guard.check)
        before = os.fstat(stream.stream.fileno())
        fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
        try:
            after = os.fstat(fd)
            if ((before.st_dev, before.st_ino, before.st_size) != (after.st_dev, after.st_ino, after.st_size)
                    or not stat.S_ISREG(after.st_mode) or after.st_nlink != 1
                    or stat.S_IMODE(after.st_mode) != 0o600 or after.st_uid != os.geteuid()):
                raise rpc.Internal("Sticker thumbnail cache identity changed.")
        finally:
            os.close(fd)
    guard.check()
    return path


async def _publish(guard, data, suffix, *, limit=THUMB_LIMIT):
    # One real filesystem future belongs to this already-admitted job. Shield
    # the future itself (not a cancellable to_thread Task) through repeated lost
    # waiters; executor completion means the actual stream/FD work has settled.
    future = asyncio.get_running_loop().run_in_executor(None, _publish_sync, guard, data, suffix, limit)
    while True:
        try:
            path = await asyncio.shield(future)
            break
        except asyncio.CancelledError:
            guard.state["cancelled"] = True
    guard.check()
    return path
