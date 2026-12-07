"""Read Telegram's saved MP4 animations and their explicitly requested media."""
import asyncio
import io
import math
import secrets
from dataclasses import dataclass, field
from time import monotonic

from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from telethon import types as tl, utils
from telethon.tl.alltlobjects import tlobjects
from telethon.tl.functions.messages import GetSavedGifsRequest

from .cache import LimitedWriter
from .downloads import DownloadQueue
from .group_create import transport_refs
from .self_identity import fresh_self_peer
from .session import translated
from .sticker_thumbs import STATIC_TYPES, THUMB_LIMIT, _publish, static_format

CLIP_LIMIT = 16 * 1024**2
LIST_LIMIT = 100
NATIVE_LIMIT = 512
CACHED_THUMB_LIMIT = 64 * 1024
PLAYABLE_BRANDS = {b"isom", b"iso2", b"iso4", b"iso5", b"iso6", b"mp41", b"mp42", b"avc1", b"M4V ", b"dash"}


def supported():
    return (tlobjects.get(0x5CF09635) is GetSavedGifsRequest
            and tlobjects.get(0x84A02A0D) is tl.messages.SavedGifs
            and tlobjects.get(0xE8025CA2) is tl.messages.SavedGifsNotModified)


@dataclass(frozen=True)
class Thumbnail:
    kind: str
    size: int
    data: bytes | None = None


@dataclass(frozen=True)
class Reference:
    id: int
    access_hash: int
    file_reference: bytes
    dc_id: int
    size: int
    thumb: Thumbnail | None


@dataclass
class Catalog:
    references: dict[str, Reference] = field(default_factory=dict)


def activate(account):
    account.data["saved_gif_catalog"] = Catalog()


def invalidate(account):
    account.data.pop("saved_gif_catalog", None)


async def drain(account):
    tasks = account.data.get("saved_gif_tasks")
    if tasks:
        await asyncio.shield(asyncio.gather(*tuple(tasks), return_exceptions=True))


def bounded(value, low, high):
    return type(value) is int and low <= value <= high


def thumbnail(document):
    if type(document.thumbs) is not list or len(document.thumbs) > 16:
        return None
    candidates, stripped = [], None
    for item in document.thumbs:
        if type(item) is tl.PhotoStrippedSize and item.type == "i" and type(item.bytes) is bytes:
            if 3 < len(item.bytes) <= CACHED_THUMB_LIMIT and item.bytes[0] == 1:
                stripped = Thumbnail("i", 0, utils.stripped_photo_to_jpg(item.bytes))
        elif (type(item) in (tl.PhotoSize, tl.PhotoCachedSize, tl.PhotoSizeProgressive)
                and type(item.type) is str and item.type in STATIC_TYPES
                and bounded(item.w, 1, 4096) and bounded(item.h, 1, 4096)):
            if type(item) is tl.PhotoCachedSize:
                if type(item.bytes) is not bytes or not 0 < len(item.bytes) <= CACHED_THUMB_LIMIT:
                    continue
                choice = Thumbnail(item.type, len(item.bytes), item.bytes)
            elif type(item) is tl.PhotoSize:
                if not bounded(item.size, 1, THUMB_LIMIT):
                    continue
                choice = Thumbnail(item.type, item.size)
            else:
                if (type(item.sizes) is not list or not 0 < len(item.sizes) <= 16
                        or not all(bounded(size, 1, THUMB_LIMIT) for size in item.sizes)):
                    continue
                choice = Thumbnail(item.type, max(item.sizes))
            candidates.append((item.w * item.h, choice))
    return min(candidates, key=lambda pair: pair[0])[1] if candidates else stripped


def animation(document):
    if type(document) is not tl.Document or document.mime_type != "video/mp4":
        return None
    if (not bounded(document.id, 1, 2**63 - 1) or not bounded(document.access_hash, -2**63, 2**63 - 1)
            or document.access_hash == 0 or type(document.file_reference) is not bytes
            or not 0 < len(document.file_reference) <= 4096 or not bounded(document.dc_id, 1, 1000)
            or not bounded(document.size, 1, CLIP_LIMIT)
            or type(document.attributes) is not list or len(document.attributes) > 16):
        return None
    kinds = [type(attribute) for attribute in document.attributes]
    if (kinds.count(tl.DocumentAttributeAnimated) != 1 or kinds.count(tl.DocumentAttributeVideo) != 1
            or any(kind not in (tl.DocumentAttributeAnimated, tl.DocumentAttributeVideo,
                                tl.DocumentAttributeFilename) for kind in kinds)):
        return None
    video = next(attribute for attribute in document.attributes if type(attribute) is tl.DocumentAttributeVideo)
    if (video.round_message not in (False, None) or not bounded(video.w, 1, 4096)
            or not bounded(video.h, 1, 4096) or type(video.duration) not in (int, float)
            or not 0 <= video.duration <= 3600):
        return None
    return Reference(document.id, document.access_hash, document.file_reference, document.dc_id,
                     document.size, thumbnail(document)), video


def mp4(data):
    """Check a complete bounded MP4 container before giving it a playback path."""
    offset, found = 0, set()
    for _ in range(512):
        if offset == len(data):
            return {b"ftyp", b"moov", b"mdat"} <= found
        if offset + 8 > len(data):
            break
        size = int.from_bytes(data[offset:offset + 4], "big")
        kind = data[offset + 4:offset + 8]
        if size < 8 or offset + size > len(data):
            break
        if kind == b"ftyp":
            if kind in found or not 16 <= size <= 4096 or size % 4:
                break
            major = data[offset + 8:offset + 12]
            compatible = {data[pos:pos + 4] for pos in range(offset + 16, offset + size, 4)}
            if not PLAYABLE_BRANDS.intersection(compatible | {major}):
                break
        elif b"ftyp" not in found and kind not in {b"free", b"skip", b"wide"}:
            break
        if kind in {b"moov", b"mdat"} and size == 8:
            break
        found.add(kind)
        offset += size
    return False


class Guard:
    def __init__(self, plugin, account, client, catalog, method):
        self.plugin, self.account, self.client, self.catalog = plugin, account, client, catalog
        self.account_id, self.data, self.cache_dir = account.id, account.data, account.cache_dir
        self.caps, self.connection = plugin.capabilities, plugin._conn
        self.sender, self.transport = getattr(client, "_sender", None), transport_refs(client)
        self.me = self.data.get("chat_settings_self_key")
        self.state = {"cancelled": False}
        self.deadline = monotonic() + METHODS[method].timeout_seconds

    def check(self):
        if (self.plugin.accounts.get(self.account_id) is not self.account or self.account.id != self.account_id
                or self.account.data is not self.data or self.account.cache_dir != self.cache_dir
                or not self.account.running or self.account.state != "connected"
                or self.data.get("client") is not self.client or self.data.get("saved_gif_catalog") is not self.catalog
                or self.data.get("sign_out_retiring") is not None
                or self.data.get("chat_settings_self_key") != self.me or self.me is None
                or self.plugin._conn is not self.connection or self.plugin.capabilities is not self.caps
                or self.caps.get("gifs") is not True or getattr(self.client, "_sender", None) is not self.sender
                or not all(current is original for current, original in zip(transport_refs(self.client), self.transport))):
            raise rpc.Unavailable("The original Telegram GIF account run is unavailable.")
        if self.state["cancelled"]:
            raise rpc.Cancelled()
        if monotonic() >= self.deadline:
            raise rpc.RpcTimeout()

    async def self_identity(self):
        self.check()
        peer = await fresh_self_peer(self.client)
        self.check()
        if (peer.user_id, peer.access_hash) != self.me:
            raise rpc.Unavailable("The original Telegram GIF account identity changed.")


async def list_saved(guard, limit):
    result = await guard.client(GetSavedGifsRequest(hash=0))
    guard.check()
    if (type(result) is not tl.messages.SavedGifs or type(result.gifs) is not list
            or len(result.gifs) > NATIVE_LIMIT):
        raise rpc.Unavailable("Telegram did not return a bounded saved GIF list.")
    refs, rows, observed = {}, [], set()
    for document in result.gifs:
        parsed = animation(document)
        if parsed is None:
            continue
        reference, video = parsed
        if reference.id in observed:
            raise rpc.Unavailable("Telegram returned duplicate saved GIF identities.")
        observed.add(reference.id)
        if len(rows) < limit:
            token = secrets.token_hex(16)
            refs[token] = reference
            rows.append(dto.Gif(id=token, width=video.w, height=video.h,
                                duration=math.ceil(video.duration), mime="video/mp4"))
    await guard.self_identity()
    guard.catalog.references = refs
    return dto.GifsResult(gifs=rows)


async def media(guard, reference, preview):
    thumb = reference.thumb if preview else Thumbnail("", reference.size)
    if thumb is None:
        return dto.PathResult()
    limit = THUMB_LIMIT if preview else CLIP_LIMIT
    queue = guard.data.setdefault("download_queue", DownloadQueue())
    async with queue.slot():
        guard.check()
        data = thumb.data
        if data is None:
            sink = LimitedWriter(io.BytesIO(), thumb.size)
            location = tl.InputDocumentFileLocation(reference.id, reference.access_hash,
                                                    reference.file_reference, thumb.kind)
            await guard.client.download_file(location, file=sink, file_size=thumb.size, dc_id=reference.dc_id)
            guard.check()
            if sink.size != thumb.size:
                raise rpc.Unavailable("Telegram returned incomplete GIF media.")
            data = sink.stream.getvalue()
        if preview:
            suffix = static_format(data, capability="gifs")
        elif mp4(data):
            suffix = ".mp4"
        else:
            raise rpc.NotSupported("Telegram did not return a supported MP4 animation.", capability="gifs")
        await guard.self_identity()
        return dto.PathResult(path=await _publish(guard, data, suffix, limit=limit))


async def invoke(plugin, account, client, params, method):
    if params.account_id != account.id:
        raise rpc.InvalidParams(field="account_id")
    catalog = account.data.get("saved_gif_catalog")
    if catalog is None:
        raise rpc.Unavailable("The original Telegram GIF account run is unavailable.")
    guard = Guard(plugin, account, client, catalog, method)
    guard.check()
    listing = method == "gifs.list"
    if listing:
        limit = 30 if params.limit is None else params.limit
        if not bounded(limit, 1, LIST_LIMIT):
            raise rpc.InvalidParams(field="limit")
    else:
        if type(params.gif_id) is not str:
            raise rpc.InvalidParams(field="gif_id")
        reference = catalog.references.get(params.gif_id)
        if reference is None:
            raise rpc.NotFound(kind="gif")
    pool = plugin._saved_gif_jobs
    if account.id in pool or len(pool) >= 4:
        raise rpc.Unavailable("Too many Telegram GIF operations are active.")
    tasks = account.data.setdefault("saved_gif_tasks", set())

    async def perform():
        try:
            await guard.self_identity()
            if listing:
                return await list_saved(guard, limit)
            return await media(guard, reference, method == "gifs.thumb")
        except Exception as error:
            raise translated(error) from None

    task = asyncio.create_task(perform())
    pool[guard.account_id] = task
    tasks.add(task)

    def settled(task):
        tasks.discard(task)
        if pool.get(guard.account_id) is task:
            pool.pop(guard.account_id)
        if not task.cancelled():
            task.exception()

    task.add_done_callback(settled)
    try:
        # A caller deadline cannot settle the original network or filesystem job.
        async with asyncio.timeout(max(0, guard.deadline - monotonic())):
            return await asyncio.shield(task)
    except TimeoutError:
        guard.state["cancelled"] = True
        raise rpc.RpcTimeout() from None
    except asyncio.CancelledError:
        guard.state["cancelled"] = True
        raise rpc.Cancelled() from None
