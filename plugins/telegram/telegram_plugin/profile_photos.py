"""One explicit original-account photo observation and finite same-sender bytes.

No profile metadata, avatar events, helper downloads, retries or exported senders.
Cancellation revokes adoption; it cannot detach actual raw/lock/executor work.
"""
import asyncio
import copy
import os
import stat
import struct
import zlib
import re
from time import monotonic

from contact_hub_sdk import Account, current_request, errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.transport import RequestContext
from telethon import functions, types as tl, utils

from . import profile_photo_wire as wire, raw_transport, group_create as facts
from . import group_member_admin as admin, group_member_ban as ban
from .cache import atomic_file

METHOD = "profile.photos"
LIMIT, CHUNK = 2 * 1024**2, 512 * 1024
STATIC_TYPES = frozenset("smxywabcd")
_HANDLER = None
_METHOD = METHODS[METHOD]
_PARAMS, _RESULT = dto.ProfilePhotosParams, dto.ProfilePhotosResult


def bind_handlers(cls):
    global _HANDLER
    fn = cls.profile_photos
    _HANDLER = (fn, fn.__code__)


def method_facts(plugin):
    info = METHODS.get(METHOD)
    return (id(info), None if info is None else (info.name, info.direction, info.capability,
        info.timeout_seconds, info.progress, info.params, info.result), plugin._handlers.get(METHOD))


def initialize(plugin, params):
    ctx, conn = current_request(), plugin._conn
    plugin._profile_photo_initialize = None
    if (type(ctx) is RequestContext and ctx.method == "initialize" and ctx.conn is conn
            and type(ctx.id) is int and 0 < ctx.id < 2**63 and not ctx.cancelled
            and conn is not None and not conn.closed and not conn._done_reading
            and conn._inflight.get(ctx.id, (None, None))[1] is ctx
            and type(params) is dto.InitializeParams and plugin.init_params is params
            and type(plugin.manifest) is dto.Manifest):
        plugin._profile_photo_initialize = (params, conn, plugin.api_version, plugin.version,
            params.api_version, plugin.core_api_version, plugin.manifest,
            (plugin.manifest.id, plugin.manifest.api_version, plugin.manifest.version))


def supported(plugin, *, advertising=False):
    from .profile_photo_boundary import Boundary
    init, negotiated = plugin.init_params, getattr(plugin, "_profile_photo_initialize", None)
    boundary, info = getattr(plugin, "_profile_photo_boundary", None), METHODS.get(METHOD)
    fn = getattr(getattr(plugin, "profile_photos", None), "__func__", None)
    return (type(negotiated) is tuple and len(negotiated) == 8
        and negotiated[0] is init and negotiated[1] is plugin._conn
        and negotiated[2:6] == (plugin.api_version, plugin.version, getattr(init, "api_version", None), plugin.core_api_version)
        and type(init) is dto.InitializeParams and type(plugin.manifest) is dto.Manifest
        and negotiated[6] is plugin.manifest
        and negotiated[7] == (plugin.manifest.id, plugin.manifest.api_version, plugin.manifest.version)
        and plugin.manifest.api_version == plugin.api_version and plugin.manifest.version == plugin.version
        and type(plugin.core_api_version) is tuple and len(plugin.core_api_version) == 3
        and plugin.core_api_version[0] == 1 and plugin.core_api_version[1] >= 11
        and (advertising or plugin.capabilities.get(METHOD) is True)
        and type(boundary) is Boundary and boundary.conn is plugin._conn and boundary.live()
        and info is _METHOD and info.name == METHOD and info.direction == "core_to_plugin"
        and info.capability == METHOD and info.timeout_seconds == 60 and info.progress is False
        and info.params is _PARAMS and info.result is _RESULT
        and dto.ProfilePhotosParams is _PARAMS and dto.ProfilePhotosResult is _RESULT
        and plugin._handlers.get(METHOD) == "profile_photos" and _HANDLER is not None
        and fn is _HANDLER[0] and fn.__code__ is _HANDLER[1] and wire.pinned())


def params(value):
    if type(value) is not dict or not {"account_id", "user_id"} <= set(value):
        raise rpc.InvalidParams()
    if type(value["account_id"]) is not str or not value["account_id"]:
        raise rpc.InvalidParams(field="account_id")
    uid = value["user_id"]
    if type(uid) is not str or not re.fullmatch(r"[1-9][0-9]{0,18}", uid, re.ASCII) or int(uid) >= 2**63:
        raise rpc.InvalidParams(field="user_id")
    limit = value.get("limit")
    if limit is not None and (type(limit) is not int or not 1 <= limit <= 200):
        raise rpc.InvalidParams(field="limit")
    if set(value) - {"account_id", "user_id", "limit"} or limit not in (None, 1):
        raise rpc.NotSupported("Only one bounded profile photo is supported.", capability=METHOD)
    return int(uid)


def invalidate(account):
    account.data["profile_photo_generation"] = account.data.get("profile_photo_generation", 0) + 1
    for state in tuple(account.data.get("profile_photo_jobs", {}).values()):
        state["cancelled"] = True


async def drain(account):
    # The owned drain itself survives lost stop/drain waiters. It never aborts
    # actual jobs or releases their lane/lock before genuine completion.
    tasks = tuple(account.data.get("profile_photo_tasks", ()))
    if tasks:
        await raw_transport.settle(asyncio.gather(*tasks, return_exceptions=True), {"cancelled": False})


class Guard:
    def __init__(self, plugin, account, client, state, decoded):
        self.plugin, self.account, self.client, self.state = plugin, account, client, state
        self.account_id, self.task = account.id, asyncio.current_task()
        ctx = current_request()
        self.work = state
        self.owner = state["profile_photo_owner"] = {
            "parent": ctx, "sender": getattr(client, "_sender", None), "conn": plugin._conn,
            "init": plugin.init_params, "negotiated": plugin._profile_photo_initialize,
            "methods": method_facts(plugin), "handshake": admin.handshake(plugin),
            "caps": plugin.capabilities, "cap_values": facts.cap_facts(plugin.capabilities),
            "boundary": plugin._profile_photo_boundary, "data": account.data, "params": account.params,
            "account_facts": facts.account_facts(account), "lock": account.data.get("sync_lock"),
            "self_key": copy.deepcopy(account.data.get("chat_settings_self_key")),
            "transport": facts.transport_refs(client), "generation": account.data.get("profile_photo_generation", 0),
            "raw_params": copy.deepcopy(ctx.raw_params), "ctx_params": ctx.raw_params, "raw_id": ctx.id,
            "decoded": decoded, "decoded_facts": (decoded.account_id, decoded.user_id, decoded.limit),
            "dc": getattr(client.session, "dc_id", None)}

    def check(self):
        o, p, a, c, s = self.owner, self.plugin, self.account, self.client, self.state
        ctx, sender = o["parent"], o["sender"]
        if monotonic() >= s["deadline"]:
            raise rpc.RpcTimeout()
        if s["cancelled"] or self.task.cancelling() or ctx.cancelled:
            raise rpc.Cancelled()
        if (not supported(p) or p.accounts.get(self.account_id) is not a or a.id != self.account_id
                or type(a) is not Account or a.plugin is not p or a.running is not True or a.state != "connected"
                or a.data is not o["data"] or a.params is not o["params"]
                or type(a.params) is not dto.AccountStartParams or a.params.account_id != self.account_id
                or facts.account_facts(a) != o["account_facts"] or a.data.get("client") is not c
                or a.data.get("profile_photo_jobs", {}).get(o["raw_id"]) is not s
                or a.data.get("profile_photo_generation", 0) != o["generation"]
                or a.data.get("sync_lock") is not o["lock"] or type(o["lock"]) is not asyncio.Lock
                or a.data.get("chat_settings_ready") is not True or a.data.get("chat_settings_self_key") != o["self_key"]
                or p._conn is not o["conn"] or p.init_params is not o["init"]
                or p._profile_photo_initialize is not o["negotiated"] or p._profile_photo_boundary is not o["boundary"]
                or p.capabilities is not o["caps"] or facts.cap_facts(p.capabilities) != o["cap_values"]
                or method_facts(p) != o["methods"] or admin.handshake(p) != o["handshake"]
                or type(ctx) is not RequestContext or ctx.method != METHOD or ctx.account is not a
                or type(ctx.id) is not int or ctx.id != o["raw_id"] or ctx.raw_params is not o["ctx_params"]
                or ctx.raw_params != o["raw_params"]
                or (o["decoded"].account_id, o["decoded"].user_id, o["decoded"].limit) != o["decoded_facts"]
                or ctx.conn is not o["conn"] or ctx.conn.closed or ctx.conn._done_reading
                or ctx.conn._inflight.get(o["raw_id"], (None, None))[1] is not ctx
                or getattr(ctx, "_native_profile_photo", None) is not s
                or getattr(c, "_sender", None) is not sender or type(sender) is not raw_transport.MTProtoSender
                or any(x is None for x in o["transport"])
                or any(x is not y for x, y in zip(facts.transport_refs(c), o["transport"]))
                or sender._user_connected is not True or sender._reconnecting is not False
                or getattr(o["transport"][0], "_connected", None) is not True
                or type(c._request_retries) is not int or c._request_retries != 0
                or type(c._connection_retries) is not int or c._connection_retries != 0
                or c._auto_reconnect is not False or type(c.flood_sleep_threshold) is not int or c.flood_sleep_threshold != 0
                or type(o["dc"]) is not int or not 0 < o["dc"] < 2**31 or c.session.dc_id != o["dc"]):
            raise rpc.Unavailable("The original profile photo interval is unavailable.")
        key = o["self_key"]
        if (type(key) is not tuple or len(key) != 2 or type(key[0]) is not int or not 0 < key[0] < 2**63
                or type(key[1]) is not int or not -(2**63) <= key[1] < 2**63 or key[1] == 0):
            raise rpc.AuthRequired()


def number(value, *, low=0, bits=32, nonzero=False):
    if type(value) is not int or not low <= value < 2**(bits - 1) or nonzero and value == 0:
        raise wire.fail()
    return value


def user(row, uid, access_hash=None, *, own=False):
    wire.validate(row)
    if type(row) is not tl.User or number(row.id, low=1, bits=64) != uid:
        raise wire.fail()
    number(row.access_hash, low=-(2**63), bits=64, nonzero=True)
    if access_hash is not None and row.access_hash != access_hash:
        raise wire.fail()
    if (row.is_self is not own or any(getattr(row, field) is not False for field in ban.USER_FLAGS
            if field in ("min", "deleted", "bot", "support") or field.startswith("bot"))
            or not own and (uid % 1000 == 0 or uid in (1271266957, 708513))
            or any(getattr(row, field) is not None for field in ("bot_info_version", "bot_active_users", "bot_inline_placeholder"))
            or row.linked_community_id is not None):
        raise rpc.NotSupported("This Telegram user cannot supply a profile photo.", capability=METHOD)
    # All fields are detached and immutable; final fresh self must match exactly.
    return (row.id, row.access_hash, tuple(getattr(row, field) for field in ban.USER_FLAGS))


async def self_identity(guard):
    key = guard.owner["self_key"]
    rows = await raw_transport.raw(guard, functions.users.GetUsersRequest([tl.InputUserSelf()]))
    if type(rows) is not list or len(rows) != 1:
        raise wire.fail()
    return user(rows[0], key[0], key[1], own=True)


async def target(guard, uid):
    if uid == guard.owner["self_key"][0]:
        return tl.InputUserSelf()
    guard.check()
    try:
        # Original session numeric lookup only. No global entity-cache alias,
        # client resolver or network-assisted discovery may supply the hash.
        peer = await raw_transport.settle(utils.maybe_async(
            guard.client.session.get_input_entity(tl.PeerUser(uid))), guard.state)
    except ValueError:
        raise rpc.NotSupported("The original user input peer is unavailable.", capability=METHOD) from None
    guard.check()
    if type(peer) is not tl.InputPeerUser or type(peer.user_id) is not int or peer.user_id != uid:
        raise wire.fail()
    access_hash = number(peer.access_hash, low=-(2**63), bits=64, nonzero=True)
    result = await raw_transport.raw(guard, functions.users.GetUsersRequest([tl.InputUser(uid, access_hash)]))
    if type(result) is not list or len(result) != 1:
        raise wire.fail()
    user(result[0], uid, access_hash)
    return tl.InputUser(uid, access_hash)


def select(result, guard):
    wire.validate(result)
    if type(result) not in (tl.photos.Photos, tl.photos.PhotosSlice) or len(result.photos) > 1 or len(result.users) > 256:
        raise wire.fail()
    seen = set()
    for row in result.users:
        if type(row) not in (tl.User, tl.UserEmpty):
            raise wire.fail()
        uid = number(row.id, low=1, bits=64)
        if uid in seen:
            raise wire.fail()
        seen.add(uid)
        if type(row) is tl.User:
            if row.access_hash is not None:
                number(row.access_hash, low=-(2**63), bits=64, nonzero=True)
            if row.is_self and uid != guard.owner["self_key"][0]:
                raise wire.fail()
            if uid == guard.owner["self_key"][0]:
                user(row, uid, guard.owner["self_key"][1], own=True)
    if type(result) is tl.photos.PhotosSlice:
        count = number(result.count)
        if count < len(result.photos) or count > 0 and not result.photos:
            raise wire.fail()
    if not result.photos:
        return None
    photo = result.photos[0]
    if type(photo) is not tl.Photo:
        raise rpc.NotSupported("Telegram did not return a usable photo.", capability=METHOD)
    number(photo.id, low=-(2**63), bits=64, nonzero=True)
    number(photo.access_hash, low=-(2**63), bits=64, nonzero=True)
    number(photo.dc_id, low=1)
    if (photo.date is None or not 0 < len(photo.file_reference) <= 8192 or len(photo.sizes) > 64):
        raise wire.fail()
    if photo.video_sizes is not None or photo.dc_id != guard.owner["dc"]:
        raise rpc.NotSupported("This photo requires an unsupported video or data-center path.", capability=METHOD)
    choices, keys = [], set()
    for size in photo.sizes:
        if type(size) not in (tl.PhotoSize, tl.PhotoSizeEmpty, tl.PhotoCachedSize, tl.PhotoStrippedSize, tl.PhotoPathSize, tl.PhotoSizeProgressive):
            raise wire.fail()
        if type(size.type) is not str or len(size.type) != 1 or size.type in keys:
            raise wire.fail()
        keys.add(size.type)
        if type(size) in (tl.PhotoSize, tl.PhotoCachedSize, tl.PhotoSizeProgressive):
            number(size.w, low=1); number(size.h, low=1)
        if type(size) is tl.PhotoSizeProgressive:
            if not size.sizes or len(size.sizes) > 64:
                raise wire.fail()
            previous = 0
            for value in size.sizes:
                if number(value, low=1) <= previous:
                    raise wire.fail()
                previous = value
        if type(size) is tl.PhotoSize:
            number(size.size, low=1)
            if size.type in STATIC_TYPES and size.size <= LIMIT and size.w * size.h <= 32000000:
                choices.append((size.w * size.h, size.w, size.h, size.type, size.size))
    if not choices:
        raise rpc.NotSupported("No supported bounded static photo size was returned.", capability=METHOD)
    _, _, _, kind, expected = max(choices)
    return tl.InputPhotoFileLocation(photo.id, photo.access_hash, bytes(photo.file_reference), kind), expected


def static_format(data):
    """Preliminary static recognition; App independently parses the full container."""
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
                if width <= 0 or height <= 0 or width * height > 32000000:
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
    raise rpc.NotSupported("Telegram did not return supported static photo bytes.", capability=METHOD)


async def read_bytes(guard, location, expected):
    chunks, total = [], 0
    storage = {tl.storage.FileJpeg: ".jpg", tl.storage.FilePng: ".png", tl.storage.FileWebp: ".webp"}
    received_type = None
    for part in range(5):
        result = await raw_transport.raw(guard, functions.upload.GetFileRequest(location,
            offset=part * CHUNK, limit=CHUNK, precise=True, cdn_supported=False))
        wire.validate(result)
        if type(result) is not tl.upload.File or type(result.type) not in storage:
            raise rpc.NotSupported("This photo requires an unsupported file transport.", capability=METHOD)
        number(result.mtime, low=-(2**31))
        if received_type is not None and received_type is not type(result.type):
            raise wire.fail()
        received_type = type(result.type)
        block = result.bytes
        if len(block) > CHUNK or total + len(block) > expected or total + len(block) > LIMIT:
            raise wire.fail()
        chunks.append(block)
        total += len(block)
        if len(block) < CHUNK:
            if total != expected or total == 0:
                raise wire.fail()
            data = b"".join(chunks)
            suffix = static_format(data)
            if suffix != storage[received_type]:
                raise wire.fail()
            return data, suffix
    raise wire.fail()


def _publish_sync(guard, data, suffix):
    """Same anchored atomic/FD ownership as thumbnails, with exact byte checks."""
    guard.check()
    with atomic_file(guard.account.cache_dir, suffix, limit=LIMIT) as (stream, publish):
        if stream.write(data) != len(data):
            raise wire.fail()
        guard.check()
        path = publish(check=guard.check)
        # A published file may survive this or any later refusal. There is no
        # rollback/delete claim, and the original FD closes before job release.
        guard.check()
        before = os.fstat(stream.stream.fileno())
        fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
        try:
            guard.check()
            after = os.fstat(fd)
            if ((before.st_dev, before.st_ino, before.st_size) != (after.st_dev, after.st_ino, after.st_size)
                    or after.st_size != len(data) or not stat.S_ISREG(after.st_mode) or after.st_nlink != 1
                    or stat.S_IMODE(after.st_mode) != 0o600 or after.st_uid != os.geteuid()):
                raise wire.fail()
            guard.check()
        finally:
            os.close(fd)
    guard.check()
    return path


async def _publish(guard, data, suffix):
    # Shield the ACTUAL executor future, not a cancellable to_thread proxy.
    future = asyncio.get_running_loop().run_in_executor(None, _publish_sync, guard, data, suffix)
    while True:
        try:
            path = await asyncio.shield(future)
            break
        except asyncio.CancelledError:
            guard.state["cancelled"] = True
    guard.check()
    return path


async def perform(guard, uid):
    guard.task = asyncio.current_task()
    locked = False
    try:
        async with asyncio.timeout_at(guard.state["deadline"]):
            guard.check()
            await raw_transport.settle(guard.owner["lock"].acquire(), guard.state)
            locked = True
            guard.check()
            original = await self_identity(guard)
            peer = await target(guard, uid)
            selected = select(await raw_transport.raw(guard,
                functions.photos.GetUserPhotosRequest(peer, offset=0, max_id=0, limit=1)), guard)
            if selected is None:
                if await self_identity(guard) != original:
                    raise rpc.Unavailable("The original Telegram self changed.")
                guard.check()
                return dto.ProfilePhotosResult(paths=[])
            data, suffix = await read_bytes(guard, *selected)
            if await self_identity(guard) != original:
                raise rpc.Unavailable("The original Telegram self changed.")
            guard.check()
            path = await _publish(guard, data, suffix)
            guard.check()
            return dto.ProfilePhotosResult(paths=[path])
    except (Exception, asyncio.CancelledError) as error:
        if monotonic() >= guard.state["deadline"] or isinstance(error, TimeoutError):
            raise rpc.RpcTimeout() from None
        if isinstance(error, rpc.PluginError):
            raise
        if isinstance(error, asyncio.CancelledError):
            raise rpc.Cancelled() from None
        # No raw IDs, hashes, paths or server text in supporting-read failures.
        raise rpc.Unavailable("The original Telegram photo could not be read.") from None
    finally:
        if locked:
            guard.owner["lock"].release()


async def invoke(plugin, account, client, p):
    from . import sign_out
    sign_out.handler_admission(plugin,account,method if "method" in locals() else "native.direct")
    from .chat_leave import handler_admission
    handler_admission(plugin,account,"profile.photos")
    ctx = current_request()
    state = getattr(ctx, "_native_profile_photo", None)
    if (type(state) is not dict or type(ctx) is not RequestContext or ctx.account is not account
            or state.get("parent") is not ctx or state.get("account") is not account
            or not supported(plugin)):
        raise rpc.Unavailable("The original profile photo request is unavailable.")
    uid = params(ctx.raw_params)
    if p.account_id != account.id or p.user_id != str(uid) or getattr(p, "limit", None) not in (None, 1):
        raise rpc.InvalidParams()
    guard = Guard(plugin, account, client, state, p)
    guard.check()
    state["guard"] = guard
    task = asyncio.create_task(perform(guard, uid))
    state["task"] = task
    owned = account.data.setdefault("profile_photo_tasks", set())
    owned.add(task)
    plugin._profile_photo_pool["tasks"].add(task)
    try:
        # Unlike thumbnails, EVERY final error/result waits for the actual job.
        result = await raw_transport.settle(task, state)
        guard.check()
        return result
    finally:
        if task.done():
            owned.discard(task)
            plugin._profile_photo_pool["tasks"].discard(task)
            state["settled"] = True
