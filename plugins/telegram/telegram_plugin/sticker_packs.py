"""Original-owned installed pack reads; no new native or document authority."""
import asyncio
from time import monotonic

from contact_hub_sdk import errors as rpc
from contact_hub_sdk.registry import METHODS
from telethon import types as tl

from . import stickers, sticker_writes, sticker_search
from .self_identity import fresh_self_peer
from .session import translated


def invalidate(account):
    work = account.data.pop("sticker_pack_work", None)
    if work is not None:
        work["state"]["cancelled"] = True
    account.data["sticker_pack_ready"] = False


async def drain(account):
    tasks = account.data.get("sticker_pack_tasks")
    if tasks:
        await asyncio.shield(asyncio.gather(*tuple(tasks), return_exceptions=True))


class Guard:
    def __init__(self, plugin, account, client, work):
        self.plugin, self.account, self.client, self.work = plugin, account, client, work
        self.account_id = account.id
        self.catalog, self.me, self.caps, self.state = work["catalog"], work["me"], work["caps"], work["state"]

    def check(self):
        if (self.account.id != self.account_id or self.plugin.accounts.get(self.account_id) is not self.account
                or not self.account.running or self.account.state != "connected"
                or self.account.data.get("client") is not self.client
                or self.account.data.get("sticker_pack_work") is not self.work
                or self.account.data.get("sticker_pack_ready", True) is not True
                or self.account.data.get("sticker_catalog") is not self.catalog or self.catalog.me != self.me
                or self.plugin.capabilities is not self.caps or self.caps.get(METHODS[self.work["method"]].capability) is not True):
            raise rpc.Unavailable("This sticker pack belongs to an unavailable account run.")
        self.catalog.check_public(self.work["epoch"])
        if monotonic() >= self.state["deadline"]:
            raise rpc.RpcTimeout()
        if self.state["cancelled"]:
            raise rpc.Cancelled()

    async def self_identity(self):
        self.check()
        try:
            peer = await fresh_self_peer(self.client)
        finally:
            self.check()
        if peer.user_id != self.me:
            raise rpc.Unavailable("The original Telegram sticker identity changed.")

    async def __call__(self, request):
        self.check()
        try:
            response = await self.client(request)
        finally:
            self.check()
        # The synchronous projection/Batch.commit below is reached only after
        # an actual full GetMe, never input-peer cache or supervisor label data.
        await self.self_identity()
        self.check()
        return response


async def perform(guard, pool, method, reference):
    try:
        async with asyncio.timeout(METHODS[method].timeout_seconds):
            await guard.self_identity()
            if method == "stickers.search":
                result = await sticker_search.search(guard)
            elif reference is None:
                result = await stickers.packs(guard.account, guard, state=guard.catalog, check=guard.check, epoch=guard.work["epoch"])
            else:
                result = await stickers.pack_reference(guard.catalog, guard, reference, check=guard.check, epoch=guard.work["epoch"])
            guard.check()
            return result
    except (Exception, asyncio.CancelledError) as error:
        if isinstance(error, TimeoutError):
            raise rpc.RpcTimeout() from None
        raise (translated(error) if isinstance(error, Exception) else rpc.Cancelled()) from None
    finally:
        pool["accounts"].discard(guard.account_id)


async def invoke(plugin, account, client, params, method):
    from . import sign_out
    sign_out.handler_admission(plugin,account,method if "method" in locals() else "native.direct")
    if params.account_id != account.id:
        raise rpc.InvalidParams(field="account_id")
    query, limit = sticker_search.params(params.query, params.limit) if method == "stickers.search" else (None, None)
    sticker_writes.readable(plugin, account)
    catalog = account.data.get("sticker_catalog")
    if catalog is None or type(catalog.me) is not int or not 0 < catalog.me < 2**63:
        raise rpc.Unavailable("The original sticker identity is unknown.")
    pool = getattr(plugin, "_sticker_pack_pool", None)
    if pool is None:
        pool = {"accounts": set(), "tasks": set()}
        plugin._sticker_pack_pool = pool
    if account.id in pool["accounts"] or len(pool["accounts"]) >= 4:
        raise rpc.Unavailable("Too many sticker pack reads are active.")
    reference = None
    if method == "stickers.pack":
        if not isinstance(params.pack_id, str) or not 1 <= len(params.pack_id) <= 256:
            raise rpc.InvalidParams(field="pack_id")
        # Resolve exactly once, synchronously BEFORE GetMe, Catalog slot or RPC.
        reference = catalog.resolve(params.pack_id, "p")
        if not isinstance(reference, tl.InputStickerSetID):
            raise rpc.Internal("The sticker pack reference is invalid.")
    state = {"cancelled": False, "deadline": monotonic() + METHODS[method].timeout_seconds}
    work = {"client": client, "catalog": catalog, "caps": plugin.capabilities, "me": catalog.me, "state": state, "epoch": catalog.public_epoch(),
            "method": method, "query": query, "limit": limit}
    account.data["sticker_pack_work"] = work
    guard = Guard(plugin, account, client, work)
    guard.check()
    owned = account.data.setdefault("sticker_pack_tasks", set())
    pool["accounts"].add(account.id)
    task = asyncio.create_task(perform(guard, pool, method, reference))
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
