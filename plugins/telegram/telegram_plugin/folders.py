"""Complete ordinary folder definitions, never hydrated/dynamic membership."""
import asyncio
import copy
import json
from time import monotonic

from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.wire import to_wire
from telethon import functions, types as tl, utils

from .session import translated
from . import folder_writes

MAX_FOLDERS, MAX_PEERS, MAX_TOTAL_PEERS = 128, 4096, 16384
MAX_RESULT_BYTES = 1024 * 1024
CATEGORIES = (("contacts", "contacts"), ("non_contacts", "non_contacts"),
              ("groups", "groups"), ("broadcasts", "channels"), ("bots", "bots"))
CAPS = ("folders", "folders.matching", "folders.manage", "folders.edit", "folders.rules")


def version_supported(plugin):
    version = plugin.core_api_version
    return (isinstance(version, tuple) and len(version) == 3
            and all(type(part) is int and part >= 0 for part in version)
            and version[0] == 1 and version[1] >= 3)


def invalidate(account):
    account.data.pop("folder_read_work", None)
    account.data["folder_read_ready"] = False


async def drain(account):
    pool = account.data.get("folder_read_pool")
    if pool is not None and pool["tasks"]:
        await asyncio.shield(asyncio.gather(*tuple(pool["tasks"]), return_exceptions=True))


def invalid():
    return rpc.Internal("Telegram returned an incomplete or contradictory folder definition.")


def integer(value, *, minimum=1, bits=64):
    if type(value) is not int or not minimum <= value < 2**(bits - 1):
        raise invalid()
    return value


def text(value, limit):
    try:
        valid = isinstance(value, str) and len(value) <= limit and len(value.encode()) <= limit
    except UnicodeError:
        valid = False
    if not valid:
        raise invalid()
    return value


def flag(value):
    if value is not None and type(value) is not bool:
        raise invalid()
    return value is True


class Guard:
    def __init__(self, plugin, account, client, work, state, method):
        self.plugin, self.account, self.client, self.work, self.state = plugin, account, client, work, state
        self.method = method
        self.me = None
        self.self_peer = None
        self.premium = None

    def check(self):
        if (not version_supported(self.plugin) or self.plugin.accounts.get(self.account.id) is not self.account
                or not self.account.running or self.account.state != "connected"
                or self.account.data.get("client") is not self.client
                or self.account.data.get("folder_read_work") is not self.work
                or self.account.data.get("folder_read_ready", True) is not True
                or self.plugin.capabilities is not self.work["caps"]
                or tuple(self.plugin.capabilities.get(key) for key in CAPS) != self.work["cap_values"]
                or any(self.plugin.capabilities.get(key) is not True for key in ("folders", "folders.matching"))):
            raise rpc.Unavailable("This folder operation belongs to an unavailable account run.")
        capability = METHODS[self.method].capability
        if self.plugin.capabilities.get(capability) is not True:
            raise rpc.NotSupported(capability=capability)
        if self.state["cancelled"]:
            raise rpc.Cancelled()
        if monotonic() >= self.state["deadline"]:
            raise rpc.RpcTimeout()

    async def self_identity(self):
        self.check()
        try:
            me = await self.client.get_me()
        finally:
            self.check()
        if type(me) is not tl.User or me.is_self is not True or me.min is not None and me.min is not False or flag(me.deleted):
            raise rpc.AuthRequired()
        uid = integer(me.id)
        try:
            peer = utils.get_input_peer(me, allow_self=False)
        except (TypeError, ValueError):
            raise rpc.AuthRequired() from None
        if type(peer) is not tl.InputPeerUser or peer.user_id != uid:
            raise rpc.AuthRequired()
        integer(peer.access_hash, minimum=-(2**63))
        premium = flag(me.premium)
        if (self.me is not None and self.me != uid
                or self.work["me"] is not None and self.work["me"] != uid
                or self.premium is not None and self.premium != premium):
            raise rpc.Unavailable("The original Telegram folder identity changed.")
        self.me = self.work["me"] = uid
        self.self_peer, self.premium = peer, premium

    async def call(self, request=None):
        self.check()
        try:
            return await self.client(request if request is not None else functions.messages.GetDialogFiltersRequest())
        finally:
            self.check()

    async def input_peer(self, peer):
        self.check()
        try:
            return await self.client.get_input_entity(peer)
        finally:
            self.check()

    async def read(self):
        raw = await self.call()
        await self.self_identity()
        result = project(raw, self.me)
        # A detached pinned TL snapshot retains the native partition, hashes,
        # presentation flags and unrelated definitions lost by the public DTO.
        raw = copy.deepcopy(raw)
        fingerprint = bytes(raw)
        if len(fingerprint) > MAX_RESULT_BYTES:
            raise rpc.NotSupported("Folder native definitions exceed the local bound.", capability="folders")
        self.check()
        return raw, result, fingerprint


def peer_id(peer, me):
    if type(peer) is tl.InputPeerSelf:
        return str(integer(me))
    if type(peer) in (tl.InputPeerUser, tl.InputPeerChannel):
        integer(peer.access_hash, minimum=-(2**63))
        integer(peer.user_id if type(peer) is tl.InputPeerUser else peer.channel_id)
    elif type(peer) is tl.InputPeerChat:
        integer(peer.chat_id)
    else:
        raise rpc.NotSupported("This folder peer scope is unsupported.", capability="folders")
    return str(utils.get_peer_id(peer))


def peers(value, me, budget):
    if not isinstance(value, list) or len(value) > MAX_PEERS:
        raise invalid()
    budget[0] += len(value)
    if budget[0] > MAX_TOTAL_PEERS:
        raise rpc.NotSupported("Folder peer references exceed the local bound.", capability="folders")
    result = [peer_id(peer, me) for peer in value]
    if len(set(result)) != len(result):
        raise invalid()
    return result


def title(raw):
    if type(raw) is not tl.TextWithEntities or not isinstance(raw.entities, list) or len(raw.entities) > 1024:
        raise invalid()
    value = text(raw.text, 4096)
    # Only display-neutral custom-emoji entities are representable as literal
    # text. In particular, never strip spoiler formatting to expose its title.
    wire = value.encode("utf-16-le")
    end = len(wire) // 2
    for entity in raw.entities:
        if type(entity) is not tl.MessageEntityCustomEmoji:
            raise rpc.NotSupported("This folder title formatting cannot be shown safely.", capability="folders")
        start, length = integer(entity.offset, minimum=0, bits=32), integer(entity.length, bits=32)
        integer(entity.document_id)
        if start + length > end:
            raise invalid()
        try:
            wire[:start * 2].decode("utf-16-le")
            wire[:(start + length) * 2].decode("utf-16-le")
        except UnicodeError:
            raise invalid() from None
    return value


def project(response, me):
    if type(response) is not tl.messages.DialogFilters or not isinstance(response.filters, list) or len(response.filters) > MAX_FOLDERS:
        raise invalid()
    flag(response.tags_enabled)  # Presentation only, not a membership predicate.
    result, seen, budget = [], set(), [0]
    for position, raw in enumerate(response.filters):
        if type(raw) is tl.DialogFilterDefault:
            row = dto.Folder(id="0", title="", kind="default", matching="telegram",
                             position=position, chat_ids=[], is_shared=False)
        elif type(raw) in (tl.DialogFilter, tl.DialogFilterChatlist):
            mid = integer(raw.id, bits=32)
            literal = title(raw.title)
            emoticon = None if raw.emoticon is None else text(raw.emoticon, 256)
            flag(raw.title_noanimate)
            if raw.color is not None:
                integer(raw.color, minimum=-(2**31), bits=32)
            pinned = peers(raw.pinned_peers, me, budget)
            included = peers(raw.include_peers, me, budget)
            if type(raw) is tl.DialogFilter:
                excluded = peers(raw.exclude_peers, me, budget)
                categories = [name for field, name in CATEGORIES if flag(getattr(raw, field))]
                muted, read, archived = flag(raw.exclude_muted), flag(raw.exclude_read), flag(raw.exclude_archived)
                kind, shared = "custom", False
            else:
                flag(raw.has_my_invites)  # Exported links do not prove joined/read-only status.
                excluded, categories, muted, read, archived = [], [], False, False, False
                kind, shared = "chatlist", None
            # Keep all actual explicit evidence and the separate native pin order.
            # The accepted Telegram matcher gives exclusions precedence.
            combined = list(dict.fromkeys(included + pinned))
            if len(combined) > MAX_PEERS:
                raise rpc.NotSupported("Folder explicit peers exceed the local vector bound.", capability="folders")
            row = dto.Folder(id=str(mid), title=literal, kind=kind, matching="telegram", emoticon=emoticon,
                position=position, chat_ids=combined, is_shared=shared,
                rules=dto.FolderRules(include_kinds=categories, exclude_muted=muted, exclude_read=read,
                    exclude_archived=archived, exclude_chat_ids=excluded, pinned_chat_ids=pinned))
        else:
            raise rpc.NotSupported("This Telegram folder constructor is unsupported.", capability="folders")
        if row.id in seen:
            raise invalid()
        seen.add(row.id)
        result.append(row)
    value = dto.FoldersListResult(folders=result)
    if len(json.dumps(to_wire(value), ensure_ascii=False, separators=(",", ":")).encode()) > MAX_RESULT_BYTES:
        raise rpc.NotSupported("Folder definitions exceed the local response bound.", capability="folders")
    return value


async def perform(guard, pool, owned, p):
    try:
        async with asyncio.timeout(max(0, guard.state["deadline"] - monotonic())):
            async with guard.account.data.setdefault("sync_lock", asyncio.Lock()):
                await guard.self_identity()
                if guard.method == "folders.list":
                    raw, result, fingerprint = await guard.read()
                    guard.work["view"] = {"raw": raw, "fingerprint": fingerprint, "me": guard.me,
                                          "expires": guard.state["started"] + 60}
                    return result
                return await folder_writes.execute(guard, p)
    except (Exception, asyncio.CancelledError) as error:
        failure = translated(error) if isinstance(error, Exception) else rpc.Cancelled()
        if guard.state["dispatched"] and not guard.state["rejected"]:
            raise folder_writes.unknown(failure) from None
        if isinstance(error, TimeoutError):
            raise rpc.RpcTimeout() from None
        raise failure from None
    finally:
        pool["accounts"].discard(guard.account.id)
        owned["active"] -= 1


async def invoke(plugin, account, client, p, method="folders.list"):
    # Direct/manual admissions fence original rule authority before validation.
    from . import sign_out
    sign_out.handler_admission(plugin,account,method if "method" in locals() else "native.direct")
    from . import folder_rules, pinned_order
    folder_rules.handler_admission(plugin,account,method)
    pinned_order.handler_admission(plugin,account,method)
    if not version_supported(plugin) or any(plugin.capabilities.get(key) is not True for key in ("folders", "folders.matching")):
        raise rpc.NotSupported("Folder matching requires API 1.3.", capability="folders")
    if p.account_id != account.id:
        raise rpc.InvalidParams(field="account_id")
    if method != "folders.list":
        folder_writes.validate(p, method)
    pool = getattr(plugin, "_folder_pool", None)
    if pool is None:
        pool = {"accounts": set(), "tasks": set()}
        plugin._folder_pool = pool
    if account.id in pool["accounts"] or len(pool["accounts"]) >= 4:
        raise rpc.Unavailable("Folder operations are already busy.")
    owned = account.data.setdefault("folder_read_pool", {"active": 0, "tasks": set()})
    work = account.data.get("folder_read_work")
    values = tuple(copy.deepcopy(plugin.capabilities.get(key)) for key in CAPS)
    if work is None or work["client"] is not client or work["caps"] is not plugin.capabilities or work["cap_values"] != values:
        work = {"client": client, "caps": plugin.capabilities, "cap_values": values, "me": None, "view": None}
        account.data["folder_read_work"] = work
    started = monotonic()
    state = {"cancelled": False, "deadline": started + METHODS[method].timeout_seconds, "started": started,
             "dispatched": False, "acknowledged": False, "rejected": False, "view": None}
    guard = Guard(plugin, account, client, work, state, method)
    guard.check()
    state["view"], work["view"] = work["view"], None  # Any admitted read or write revokes the old view.
    if method != "folders.list" and state["view"] is not None:
        state["deadline"] = min(state["deadline"], state["view"]["expires"])
    pool["accounts"].add(account.id)
    owned["active"] += 1
    try:
        task = asyncio.create_task(perform(guard, pool, owned, p))
    except BaseException:
        pool["accounts"].discard(account.id)
        owned["active"] -= 1
        raise
    pool["tasks"].add(task)
    owned["tasks"].add(task)
    def completed(task):
        pool["tasks"].discard(task)
        owned["tasks"].discard(task)
        if not task.cancelled():
            task.exception()
    task.add_done_callback(completed)
    try:
        return await asyncio.shield(task)
    except asyncio.CancelledError:
        state["cancelled"] = True
        if state["dispatched"]:
            raise folder_writes.unknown() from None
        raise rpc.Cancelled() from None
