"""Fresh ordinary favorites, addressed only by an original Catalog receipt."""
import asyncio
import re
from time import monotonic

from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from telethon import errors as tg, functions, types as tl

from .self_identity import fresh_self_peer

from . import stickers, sticker_writes
from .session import translated
from .user_lists import unknown_marker


def invalidate(account):
    stickers.revoke(account)
    account.data.pop("sticker_favorite_work", None)
    account.data["sticker_favorite_ready"] = False
    # Neither the actual tasks nor their write lane are released by revocation.


async def drain(account):
    pool = account.data.get("sticker_favorite_pool")
    if pool is not None and pool["tasks"]:
        await asyncio.shield(asyncio.gather(*tuple(pool["tasks"]), return_exceptions=True))


def unknown(error=None):
    data = {"reason": "outcome_unknown", "outcome": "unknown", "retry_safe": False}
    message = "Favorites may have changed. Read favorites before another action."
    if isinstance(error, rpc.FloodWait):
        return rpc.PluginError(message, code=error.code, seconds=error.seconds, **data)
    if isinstance(error, (rpc.RpcTimeout, TimeoutError)):
        return rpc.RpcTimeout(message, **data)
    return rpc.NetworkError(message, **data)


class Guard:
    def __init__(self, plugin, account, client, work, state):
        self.plugin, self.account, self.client, self.work, self.state = plugin, account, client, work, state
        self.catalog, self.me = work["catalog"], None

    def check(self):
        if (self.plugin.accounts.get(self.account.id) is not self.account
                or not self.account.running or self.account.state != "connected"
                or self.account.data.get("client") is not self.client
                or self.account.data.get("sticker_favorite_work") is not self.work
                or self.account.data.get("sticker_favorite_ready", True) is not True
                or self.account.data.get("sticker_catalog") is not self.catalog
                or self.plugin.capabilities is not self.work["caps"]
                or self.plugin.capabilities.get("stickers.favorites") is not True):
            raise rpc.Unavailable("This sticker operation belongs to an unavailable account run.")
        self.catalog.check()
        if self.state.get("writer") is not None:
            self.state["writer"].check()
        else:
            self.catalog.check_public(self.state["epoch"])
        if monotonic() >= self.state["deadline"]:
            raise rpc.RpcTimeout()
        if self.state["cancelled"] and not self.state["dispatched"]:
            raise rpc.Cancelled()

    async def call(self, request):
        self.check()
        try:
            return await self.client(request)
        finally:
            self.check()

    async def self_identity(self):
        self.check()
        try:
            me = await fresh_self_peer(self.client)
        finally:
            self.check()
        if not isinstance(me, tl.InputPeerUser) or type(me.user_id) is not int or not 0 < me.user_id < 2**63:
            raise rpc.AuthRequired()
        if (self.me is not None and self.me != me.user_id
                or self.work["me"] is not None and self.work["me"] != me.user_id
                or self.catalog.me is not None and self.catalog.me != me.user_id):
            raise rpc.Unavailable("The original Telegram sticker identity changed.")
        self.me = self.work["me"] = me.user_id
        self.catalog.me = me.user_id


def identity(document):
    if not isinstance(document, tl.Document):
        raise rpc.Internal("Telegram returned an unavailable favorite document.")
    return stickers.signed(document.id), stickers.signed(document.access_hash)


def project(response, state, *, epoch=None):
    if not isinstance(response, tl.messages.FavedStickers):
        raise rpc.Internal("Telegram did not return a fresh favorite-sticker collection.")
    stickers.signed(response.hash)
    rows = stickers.vector(response.stickers)
    known = {}
    for raw in rows:
        key = identity(raw)
        if key[0] in known:
            raise rpc.Internal("Telegram returned duplicate favorite sticker identities.")
        known[key[0]] = key[1]
    # These are emoji-to-document associations, not installable StickerSets.
    # Bound their aggregate work as well as each native vector; never filter.
    association_bytes = 0
    for group in stickers.vector(response.packs):
        if not isinstance(group, tl.StickerPack):
            raise rpc.Internal("Telegram returned invalid favorite emoji associations.")
        stickers.text(group.emoticon, 4096)
        mids = stickers.vector(group.documents)
        association_bytes += len(group.emoticon.encode()) + len(mids) * 8
        if association_bytes > stickers.MAX_RESULT_BYTES:
            raise rpc.NotSupported("Favorite emoji associations exceed the local size limit.")
        if len(set(mids)) != len(mids) or any(stickers.signed(mid) not in known for mid in mids):
            raise rpc.Internal("Favorite emoji associations refer to another document.")
    batch = stickers.Batch(state, epoch=epoch)
    result = dto.StickersResult(stickers=[stickers.sticker_info(raw, batch) for raw in rows])
    return batch, result, known


async def snapshot(guard, *, publish=False):
    response = await guard.call(functions.messages.GetFavedStickersRequest(hash=0))
    await guard.self_identity()
    # Mutation pre/post reads validate the whole collection using the same
    # projection budgets but issue no public references or catalog evictions.
    state = guard.catalog if publish else stickers.Catalog()
    batch, result, known = project(response, state, epoch=guard.state["epoch"] if publish else None)
    guard.check()
    batch.commit(result)  # Synchronous bounded staging/commit, no network lock.
    return result, known


async def set_favorite(guard, p, document):
    _, before = await snapshot(guard)
    mid, access = identity(document)
    if mid in before and before[mid] != access:
        raise rpc.Internal("Favorite metadata contradicts the original document identity.")
    request = functions.messages.FaveStickerRequest(
        id=tl.InputDocument(mid, access, document.file_reference), unfave=not p.favorite)
    guard.check()
    guard.state["dispatched"] = True
    try:
        confirmed = await guard.call(request)
    except Exception as error:
        failure = translated(error)
        if (isinstance(error, tg.RPCError) and not unknown_marker(error) and not unknown_marker(failure)
                and isinstance(failure, (rpc.Forbidden, rpc.InvalidParams, rpc.NotFound, rpc.AuthRequired, rpc.FloodWait))):
            guard.state["rejected"] = True
        raise failure from None
    if confirmed is not True:
        raise rpc.Internal("Telegram did not confirm the requested favorite operation.")
    _, after = await snapshot(guard)
    if (mid in after and after[mid] != access) or ((mid in after) is not p.favorite):
        raise rpc.Internal("Telegram did not confirm the requested final favorite state.")


async def perform(plugin, account, client, work, pool, state, p, method, document):
    guard = Guard(plugin, account, client, work, state)
    try:
        async with asyncio.timeout(METHODS[method].timeout_seconds):
            guard.check()
            await guard.self_identity()
            if method == "stickers.favorites":
                result, _ = await snapshot(guard, publish=True)
            else:
                result = await set_favorite(guard, p, document)
            guard.check()
            return result
    except (Exception, asyncio.CancelledError) as error:
        failure = translated(error) if isinstance(error, Exception) else rpc.Cancelled()
        if state["dispatched"] and not state.get("rejected"):
            raise unknown(failure) from None
        if isinstance(error, TimeoutError):
            raise rpc.RpcTimeout() from None
        raise failure from None
    finally:
        pool["active"] -= 1
        if method == "stickers.set_favorite":
            pool["writing"] = False
            state["writer"].release()


async def invoke(plugin, account, client, p, method):
    from . import sign_out
    sign_out.handler_admission(plugin,account,method if "method" in locals() else "native.direct")
    if p.account_id != account.id:
        raise rpc.InvalidParams(field="account_id")
    writing = method == "stickers.set_favorite"
    if writing and (type(p.favorite) is not bool or not isinstance(p.sticker_id, str)
                    or len(p.sticker_id) > 128 or re.fullmatch(r"tgs1\.[a-f0-9]{32}\.d\.[1-9a-f][a-f0-9]{0,15}", p.sticker_id) is None):
        raise rpc.InvalidParams(field="sticker_id" if type(p.favorite) is bool else "favorite")
    if writing:
        sticker_writes.available(plugin, account)
    else:
        sticker_writes.readable(plugin, account)
    catalog = stickers.catalog(account)
    pool = account.data.setdefault("sticker_favorite_pool", {"active": 0, "tasks": set(), "writing": False})
    work = account.data.get("sticker_favorite_work")
    if work is None or work["client"] is not client or work["caps"] is not plugin.capabilities or work["catalog"] is not catalog:
        work = {"client": client, "caps": plugin.capabilities, "catalog": catalog, "me": None}
        account.data["sticker_favorite_work"] = work
    state = {"epoch": catalog.public_epoch(), "cancelled": False, "dispatched": False, "deadline": monotonic() + METHODS[method].timeout_seconds}
    Guard(plugin, account, client, work, state).check()
    if pool["active"] >= 4 or writing and pool["writing"]:
        raise rpc.Unavailable("Too many sticker favorite operations are active.")
    if writing and (type(catalog.me) is not int or not 0 < catalog.me < 2**63):
        raise rpc.Unavailable("The original sticker identity is not established. Read favorites first.")
    document = catalog.resolve(p.sticker_id, "d") if writing else None
    if writing:
        identity(document)
    record = None
    if writing:
        record = sticker_writes.Record(plugin, account, client, catalog, plugin.capabilities, method, state)
        record.reserve()
        state["writer"] = record
    pool["active"] += 1
    if writing:
        pool["writing"] = True
    try:
        task = asyncio.create_task(perform(plugin, account, client, work, pool, state, p, method, document))
    except BaseException:
        pool["active"] -= 1
        if writing:
            pool["writing"] = False
            record.release()
        raise
    if record is not None:
        record.task = task
    pool["tasks"].add(task)
    def completed(task):
        pool["tasks"].discard(task)
        if not task.cancelled():
            task.exception()
    task.add_done_callback(completed)
    try:
        return await asyncio.shield(task)
    except asyncio.CancelledError:
        state["cancelled"] = True
        if state["dispatched"]:
            raise unknown() from None
        raise rpc.Cancelled() from None
