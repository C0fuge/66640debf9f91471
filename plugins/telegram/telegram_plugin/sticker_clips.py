"""Explicit full ordinary TGS/WebM retrieval; TGS retrieval is not rendering."""
import asyncio
import io
from time import monotonic

from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from telethon import types as tl

from . import sticker_writes
from .downloads import DownloadQueue
from .self_identity import fresh_self_peer
from .session import translated
from .sticker_thumbs import _publish

FORMATS = {"application/x-tgsticker": (256 * 1024, ".tgs"), "video/webm": (8 * 1024**2, ".webm")}


class Sink:
    def __init__(self, limit):
        self.buffer, self.limit = io.BytesIO(), limit

    def write(self, data):
        if self.tell() + len(data) > self.limit:
            raise rpc.NotSupported("Sticker clip exceeds the local size limit.", capability="stickers.play")
        return self.buffer.write(data)

    def tell(self):
        return self.buffer.tell()

    def flush(self):
        pass


def invalidate(account):
    work = account.data.pop("sticker_clip_work", None)
    if work is not None and "state" in work:
        work["state"]["cancelled"] = True
    account.data["sticker_clip_ready"] = False


async def drain(account):
    tasks = account.data.get("sticker_clip_tasks")
    if tasks:
        await asyncio.shield(asyncio.gather(*tuple(tasks), return_exceptions=True))


class Guard:
    def __init__(self, plugin, account, client, work, state, document, limit, suffix):
        self.plugin, self.account, self.client, self.work, self.state = plugin, account, client, work, state
        self.account_id, self.task = account.id, None
        self.catalog, self.me, self.caps = work["catalog"], work["me"], work["caps"]
        self.document, self.limit, self.suffix = document, limit, suffix

    def check(self):
        if (self.account.id != self.account_id or self.plugin.accounts.get(self.account_id) is not self.account
                or not self.account.running or self.account.state != "connected"
                or self.account.data.get("client") is not self.client
                or self.account.data.get("sticker_clip_work") is not self.work
                or self.account.data.get("sticker_clip_ready", True) is not True
                or self.account.data.get("sticker_catalog") is not self.catalog or self.catalog.me != self.me
                or self.plugin.capabilities is not self.caps or self.caps.get("stickers.play") is not True):
            raise rpc.Unavailable("This clip belongs to an unavailable account run.")
        self.catalog.check_public(self.state["epoch"])
        if monotonic() >= self.state["deadline"]:
            raise rpc.RpcTimeout()
        if self.state["cancelled"] or self.task is not None and self.task.cancelling():
            raise rpc.Cancelled()

    async def self_identity(self):
        self.check()
        try:
            peer = await fresh_self_peer(self.client)
        finally:
            self.check()
        if peer.user_id != self.me:
            raise rpc.Unavailable("The original Telegram clip identity changed.")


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
        raise rpc.Unavailable("Read the original sticker catalog before requesting a clip.")
    pool = getattr(plugin, "_sticker_clip_pool", None)
    if pool is None:
        pool = {"accounts": set(), "tasks": set()}
        plugin._sticker_clip_pool = pool
    if account.id in pool["accounts"] or len(pool["accounts"]) >= 4:
        raise rpc.Unavailable("Too many sticker clip operations are active.")
    # One immutable original-issued main Document, before the first await.
    # No ID parsing, reference refresh, thumbnail/effect selection or History.
    document = catalog.resolve(params.sticker_id, "d")
    if not isinstance(document, tl.Document):
        raise rpc.Internal("The sticker reference is invalid.")
    if document.mime_type not in FORMATS:
        raise rpc.NotSupported("Only ordinary TGS and WebM sticker clips are supported.", capability="stickers.play")
    limit, suffix = FORMATS[document.mime_type]
    if type(document.size) is not int or not 0 < document.size <= limit:
        raise rpc.NotSupported("Sticker clip exceeds the local size limit.", capability="stickers.play")
    work = account.data.get("sticker_clip_work")
    if (work is None or work["client"] is not client or work["catalog"] is not catalog
            or work["caps"] is not plugin.capabilities or work["me"] != catalog.me):
        work = {"client": client, "catalog": catalog, "caps": plugin.capabilities, "me": catalog.me}
        account.data["sticker_clip_work"] = work
    state = {"epoch": catalog.public_epoch(), "cancelled": False,
             "deadline": monotonic() + METHODS["stickers.clip"].timeout_seconds}
    work["state"] = state
    guard = Guard(plugin, account, client, work, state, document, limit, suffix)
    guard.check()
    owned = account.data.setdefault("sticker_clip_tasks", set())
    pool["accounts"].add(account.id)
    try:
        task = asyncio.create_task(perform(guard, pool))
    except BaseException:
        pool["accounts"].discard(account.id)
        raise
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
        async with asyncio.timeout(METHODS["stickers.clip"].timeout_seconds):
            await guard.self_identity()
            result = await _clip(guard)
            await guard.self_identity()
            guard.check()
            return result
    except (Exception, asyncio.CancelledError) as error:
        if isinstance(error, TimeoutError):
            raise rpc.RpcTimeout() from None
        raise (translated(error) if isinstance(error, Exception) else rpc.Cancelled()) from None
    finally:
        # A lost caller or cancelled drain cannot release actual native/FS work.
        pool["accounts"].discard(guard.account_id)


async def _clip(guard):
    account, client, document = guard.account, guard.client, guard.document
    queue = account.data.setdefault("download_queue", DownloadQueue())
    async with queue.slot():
        guard.check()
        sink = Sink(guard.limit)

        async def progress(done, total):
            guard.check()
            await account.progress(int(done), int(total) if total is not None else None, direction="download")
            guard.check()

        location = tl.InputDocumentFileLocation(document.id, document.access_hash, document.file_reference, "")
        # Pinned download_file returns None on custom-stream success; the exact
        # positive declared/actual size, not that return value, confirms bytes.
        await client.download_file(location, file=sink, file_size=document.size,
                                   dc_id=document.dc_id, progress_callback=progress)
        guard.check()
        if sink.tell() != document.size:
            raise rpc.Internal("Telegram returned an incomplete sticker clip.")
        path = await _publish(guard, sink.buffer.getvalue(), guard.suffix, limit=guard.limit)
        guard.check()
        if not path:
            raise rpc.Unavailable("The sticker clip path is unavailable.")
        return dto.PathResult(path=path)
