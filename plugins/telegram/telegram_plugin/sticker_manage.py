"""One original-issued ordinary pack desired-state attempt, target-only Empty."""
import asyncio
from datetime import datetime
from time import monotonic

from contact_hub_sdk import errors as rpc
from contact_hub_sdk.registry import METHODS
from telethon import functions, types as tl, errors as tg

from . import stickers, sticker_writes
from .self_identity import fresh_self_peer
from .session import translated
from .user_lists import unknown_marker


def unknown(error=None):
    data = {"reason": "outcome_unknown", "outcome": "unknown", "retry_safe": False}
    text = "Sticker packs may have changed. Read installed packs before another change."
    if isinstance(error, rpc.FloodWait):
        return rpc.PluginError(text, code=error.code, seconds=error.seconds, **data)
    if isinstance(error, (rpc.RpcTimeout, TimeoutError)):
        return rpc.RpcTimeout(text, **data)
    return rpc.NetworkError(text, **data)


def invalidate(account):
    work = account.data.pop("sticker_manage_work", None)
    if work is not None:
        work["state"]["cancelled"] = True
    account.data["sticker_manage_ready"] = False


async def drain(account):
    tasks = account.data.get("sticker_manage_tasks")
    if tasks:
        await asyncio.shield(asyncio.gather(*tuple(tasks), return_exceptions=True))


class Guard:
    def __init__(self, plugin, account, client, work):
        self.plugin, self.account, self.client, self.work = plugin, account, client, work
        self.account_id, self.catalog, self.state = account.id, work["catalog"], work["state"]

    def check(self):
        record = self.state.get("writer")
        if (self.account.data.get("sticker_manage_work") is not self.work
                or self.account.data.get("sticker_manage_ready", True) is not True
                or self.plugin.capabilities is not self.work["caps"]
                or self.work["caps"].get("stickers.manage") is not True):
            raise rpc.Unavailable("The original sticker pack writer is unavailable.")
        if record is not None:
            record.check()
        elif (self.plugin.accounts.get(self.account_id) is not self.account or not self.account.running
                or self.account.state != "connected" or self.account.data.get("client") is not self.client
                or self.account.data.get("sticker_catalog") is not self.catalog
                or self.catalog.me != self.work["me"]):
            raise rpc.Unavailable("The original sticker pack writer is unavailable.")
        self.catalog.check()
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
            peer = await fresh_self_peer(self.client)
        finally:
            self.check()
        if peer.user_id != self.work["me"]:
            raise rpc.Unavailable("The original Telegram pack identity changed.")


def archived(value):
    if value is None:
        return False
    if type(value) is not bool:
        raise rpc.Internal("Telegram returned an invalid archive flag.")
    return value


async def observe(guard, reference):
    response = await guard.call(functions.messages.GetStickerSetRequest(stickerset=reference, hash=0))
    await guard.self_identity()
    # Full existing count/document/association/ordinary validation, but only a
    # private bounded staging map. This cannot publish/revive any public receipt.
    batch = stickers.Batch(stickers.Catalog())
    result = stickers.project_pack(response, reference, batch)
    batch.commit(result)
    date = response.set.installed_date
    if date is not None and (not isinstance(date, datetime) or date.tzinfo is None or date.utcoffset() is None):
        raise rpc.Internal("Telegram returned an invalid installation observation.")
    guard.check()
    return date is not None, archived(response.set.archived)


def install_result(result):
    if type(result) is tl.messages.StickerSetInstallResultSuccess:
        return
    if type(result) is not tl.messages.StickerSetInstallResultArchive:
        raise rpc.Internal("Telegram did not confirm sticker pack installation.")
    # Archive is SUCCESS with other packs displaced. Bound and validate its real
    # typed observations, but do not claim or emit an affected list in Empty.
    batch = stickers.Batch(stickers.Catalog())
    seen, work = set(), 0
    def charge(count):
        nonlocal work
        work += count
        if work > stickers.MAX_REFS:
            raise rpc.NotSupported("Displaced pack metadata exceeds the local work limit.")
    for covered in stickers.vector(result.sets):
        if not isinstance(covered, (tl.StickerSetCovered, tl.StickerSetMultiCovered,
                                    tl.StickerSetFullCovered, tl.StickerSetNoCovered)):
            raise rpc.Internal("Telegram returned invalid displaced pack metadata.")
        pack = covered.set
        stickers.pack_info(pack, batch)
        if pack.id in seen:
            raise rpc.Internal("Telegram returned duplicate displaced packs.")
        seen.add(pack.id)
        documents = [covered.cover] if isinstance(covered, tl.StickerSetCovered) else getattr(covered, "covers", getattr(covered, "documents", []))
        documents = stickers.vector(documents)
        charge(len(documents) + 1)
        for raw in documents:
            stickers.sticker_info(raw, batch, pack)
        for key in ("packs", "keywords"):
            values = stickers.vector(getattr(covered, key, []))
            charge(len(values))
            for value in values:
                if key == "packs":
                    if not isinstance(value, tl.StickerPack):
                        raise rpc.Internal("Telegram returned invalid displaced emoji metadata.")
                    stickers.text(value.emoticon, 4096)
                    charge(len(stickers.vector(value.documents)))
                else:
                    if not isinstance(value, tl.StickerKeyword):
                        raise rpc.Internal("Telegram returned invalid displaced keyword metadata.")
                    stickers.signed(value.document_id)
                    words = stickers.vector(value.keyword)
                    charge(len(words))
                    for word in words:
                        stickers.text(word, 4096)
    if len(bytes(result)) > stickers.MAX_RESULT_BYTES:
        raise rpc.NotSupported("Displaced pack metadata exceeds the local response limit.")


async def execute(guard, reference, desired):
    await guard.self_identity()
    installed, is_archived = await observe(guard, reference)
    if installed is desired and (not desired or not is_archived):
        return  # Genuine fresh exact no-op, never a cached login/list inference.
    request = functions.messages.InstallStickerSetRequest(reference, archived=False) if desired else functions.messages.UninstallStickerSetRequest(reference)
    guard.check()
    guard.state["dispatched"] = True
    try:
        result = await guard.call(request)
    except Exception as error:
        failure = translated(error)
        if (isinstance(error, tg.RPCError) and not unknown_marker(error) and not unknown_marker(failure)
                and isinstance(failure, (rpc.Forbidden, rpc.InvalidParams, rpc.NotFound, rpc.AuthRequired, rpc.FloodWait))):
            guard.state["rejected"] = True
        raise failure from None
    if desired:
        install_result(result)
    elif result is not True:
        raise rpc.Internal("Telegram did not confirm sticker pack removal.")
    after, is_archived = await observe(guard, reference)
    if after is not desired or desired and is_archived:
        raise rpc.Internal("Telegram did not confirm the requested pack state.")
    guard.check()


async def perform(guard, pool, reference, desired):
    try:
        async with asyncio.timeout(METHODS["stickers.install"].timeout_seconds):
            await execute(guard, reference, desired)
            guard.check()
    except (Exception, asyncio.CancelledError) as error:
        failure = translated(error) if isinstance(error, Exception) else rpc.Cancelled()
        if guard.state["dispatched"] and not guard.state.get("rejected"):
            raise unknown(failure) from None
        if isinstance(error, TimeoutError):
            raise rpc.RpcTimeout() from None
        raise failure from None
    finally:
        pool["accounts"].discard(guard.account_id)
        guard.state["writer"].release()


async def invoke(plugin, account, client, params):
    from . import sign_out
    sign_out.handler_admission(plugin,account,method if "method" in locals() else "native.direct")
    if params.account_id != account.id:
        raise rpc.InvalidParams(field="account_id")
    if type(params.installed) is not bool or not isinstance(params.pack_id, str) or not 1 <= len(params.pack_id) <= 256:
        raise rpc.InvalidParams(field="installed" if type(params.installed) is not bool else "pack_id")
    catalog = account.data.get("sticker_catalog")
    if catalog is None or type(catalog.me) is not int or not 0 < catalog.me < 2**63:
        raise rpc.Unavailable("The original sticker identity is unknown.")
    pool = getattr(plugin, "_sticker_manage_pool", None)
    if pool is None:
        pool = {"accounts": set(), "tasks": set()}
        plugin._sticker_manage_pool = pool
    if account.id in pool["accounts"] or len(pool["accounts"]) >= 4:
        raise rpc.Unavailable("Too many sticker pack operations are active.")
    sticker_writes.available(plugin, account)
    reference = catalog.resolve(params.pack_id, "p")
    if not isinstance(reference, tl.InputStickerSetID):
        raise rpc.Internal("The original pack reference is invalid.")
    state = {"cancelled": False, "dispatched": False, "deadline": monotonic() + METHODS["stickers.install"].timeout_seconds}
    work = {"catalog": catalog, "caps": plugin.capabilities, "me": catalog.me, "state": state}
    account.data["sticker_manage_work"] = work
    guard = Guard(plugin, account, client, work)
    guard.check()
    record = sticker_writes.Record(plugin, account, client, catalog, plugin.capabilities, "stickers.install", state)
    owned = account.data.setdefault("sticker_manage_tasks", set())
    record.reserve()
    state["writer"] = record
    pool["accounts"].add(account.id)
    try:
        task = asyncio.create_task(perform(guard, pool, reference, params.installed))
    except BaseException:
        pool["accounts"].discard(account.id)
        record.release()
        raise
    record.task = task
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
        if state["dispatched"]:
            raise unknown() from None
        raise rpc.Cancelled() from None
