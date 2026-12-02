"""One original parent-bound immutable photo snapshot and one nonreplayable upload.

Core attests complete image decoding. Native compares bytes, never opens a path,
never downloads the current photo, and never grants source release/retirement.
"""
import asyncio
import base64
import copy
import hashlib
import secrets
from dataclasses import dataclass
from time import monotonic

from contact_hub_sdk import current_request, errors as rpc, progress
from contact_hub_sdk.group_photo import validate_parent_result, validate_wire
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.transport import RequestContext
from contact_hub_sdk.wire import DecodeError
from telethon import errors as tg, functions, types as tl, utils

from . import group_photo as photo, group_photo_upload_wire as wire
from . import group_member_invite as pairs, group_member_admin as admin, group_metadata as meta

PREVIEW = "group.preview_photo"
SOURCE = "sources.group_photo"
CAP = "group.photo.upload"
PART = 128 * 1024


@dataclass(frozen=True)
class Params:
    account_id: str
    chat_id: str
    path: str


def methods(plugin):
    return photo.methods(plugin) + ((PREVIEW, METHODS.get(PREVIEW), plugin._handlers.get(PREVIEW),
        getattr(getattr(plugin, plugin._handlers.get(PREVIEW, ""), None), "__func__", None)),
        (SOURCE, METHODS.get(SOURCE), None, None))


def supported(plugin):
    boundary = getattr(plugin, "_photo_boundary", None)
    source, preview = METHODS.get(SOURCE), METHODS.get(PREVIEW)
    own = plugin.api_version.split(".") if type(plugin.api_version) is str else []
    return (photo.version_supported(plugin) and plugin.core_api_version[1] >= 8
        and len(own) == 3 and own[0] == "1" and own[1].isdigit() and int(own[1]) >= 8
        and type(boundary) is wire.Boundary and boundary.conn is plugin._conn and boundary.live()
        and source is not None and source.name == SOURCE and source.direction == "plugin_to_core" and source.capability == CAP
        and source.timeout_seconds == 30 and source.progress is False
        and preview is not None and preview.name == PREVIEW and preview.direction == "core_to_plugin" and preview.capability == CAP
        and preview.timeout_seconds == 60 and preview.progress is False
        and all(handler is not None and implementation is not None
            and getattr(implementation, "__ch_method__", None) == name
            for name, _, handler, implementation in methods(plugin) if name != SOURCE)
        and wire.pinned())


def require(plugin):
    photo.require(plugin)
    if not supported(plugin) or not wire.capability(plugin.capabilities.get(CAP)):
        raise rpc.NotSupported("Original photo upload requires the API 1.8 host byte service.", capability=CAP)


def original_parent(plugin, account, method):
    ctx = current_request()
    conn = plugin._conn
    if (type(ctx) is not RequestContext or ctx.conn is not conn or ctx.method != method
            or type(ctx.id) is not int or not 1 <= ctx.id < 2**63 or ctx.account is not account
            or conn is None or conn.closed or conn._done_reading
            or ctx.cancelled or conn._inflight.get(ctx.id, (None, None))[1] is not ctx):
        raise rpc.Unavailable("The original photo parent is unavailable.")
    return ctx


def check(guard):
    require(guard.plugin)
    ctx = guard.state["photo_parent"]
    if (guard.plugin._conn is not ctx.conn or ctx.account is not guard.account or ctx.cancelled
            or ctx.conn._inflight.get(ctx.id, (None, None))[1] is not ctx
            or ctx.conn.closed or ctx.conn._done_reading
            or methods(guard.plugin) != guard.work["upload_methods"]
            or guard.client._sender is not guard.work["upload_sender"]
            or type(guard.client._sender) is not wire.MTProtoSender
            or getattr(guard.client._sender.send, "__func__", None) is not wire._SEND
            or (guard.client._request_retries, guard.client._connection_retries,
                guard.client._auto_reconnect, guard.client.flood_sleep_threshold) != (0, 0, False, 0)
            or admin.handshake(guard.plugin) != guard.work["photo_handshake"]
            or guard.state.get("source_invalid")):
        photo.revoke(guard.work)
        raise rpc.Unavailable("The original photo upload interval is unavailable.")


async def source(guard, p, saved=None):
    guard.check()
    ctx = guard.state["photo_parent"]
    boundary = guard.plugin._photo_boundary
    # The real SDK request owns its actual outstanding id and correlation map.
    # Its normal timeout would abandon that id; here the 30s alarm revokes work
    # while the original request remains owned until genuine response/EOF.
    async def request():
        try:
            return await ctx.conn.request(SOURCE,
                {"account_id": p.account_id, "parent_request_id": ctx.id}, timeout=float("inf"))
        finally:
            for rid, state in tuple(boundary.sources.items()):
                if state is guard.state:
                    boundary.sources.pop(rid, None)
    raw = await wire.settle(request(), guard.state,
        timeout=min(30, guard.state["deadline"] - monotonic()))
    guard.check()
    try:
        validate_wire("SourcesGroupPhotoResult", raw)
        expected = raw["source"] if saved is None else saved["source"]
        validate_parent_result(raw, parent_method=ctx.method, expected_path=p.path,
            expected_source=expected, review_context=None if saved is None else saved["context"])
    except (DecodeError, ValueError, TypeError, KeyError):
        raise rpc.Unavailable("The original photo source is unavailable.") from None
    # Both anchors were captured in invoke BEFORE any await. The final clamp
    # deliberately uses FINAL admission, not preview admission or callback receipt.
    bound = guard.state["started"] + raw["remaining_ms"] / 1000
    if saved is None:
        guard.state["photo_expires"] = min(guard.state["started"] + 600, bound)
    else:
        guard.state["deadline"] = min(guard.state["deadline"], saved["expires"], bound)
    guard.check()
    return raw


async def preview(guard, p):
    raw = await source(guard, p)
    observed = await photo.fresh(guard, p)
    if not observed.base.eligible or observed.state not in ("present", "absent"):
        raise rpc.NotSupported("This original group photo cannot be uploaded.", capability=CAP)
    guard.check()
    if pairs.proof_count(guard.plugin) >= 64 or guard.state["photo_expires"] <= monotonic():
        raise rpc.Unavailable("No original photo review capacity is available.")
    context = secrets.token_hex(16)
    # Collision check includes every live proof family; no live eviction/reissue.
    for account in guard.plugin.accounts.values():
        work = account.data.get("chat_settings_work") or {}
        for family in pairs.FAMILIES:
            view = work.get(family)
            if view is not None and view.get("context") == context:
                raise rpc.Unavailable("No original photo review token is available.")
    result = {"context": context, "title": observed.base.metadata.title, "kind": "supergroup",
        "current": observed.state, "operation": "replace" if observed.state == "present" else "set",
        "source": copy.deepcopy(raw["source"])}
    try:
        validate_wire("GroupPreviewPhotoResult", result)
    except DecodeError:
        raise meta.fail() from None
    saved = {"upload": True, "context": context, "path": p.path, "source": copy.deepcopy(raw["source"]),
        "snapshot": observed, "me": guard.work["me"], "self_key": guard.work["self_key"],
        "expires": guard.state["photo_expires"], "conn": guard.state["photo_parent"].conn}
    guard.work[photo.FAMILY] = saved
    def expire():
        if guard.work.get(photo.FAMILY) is saved:
            guard.work[photo.FAMILY] = None
        guard.work.pop("photo_timer", None)
    guard.work["photo_timer"] = asyncio.get_running_loop().call_later(max(0, saved["expires"] - monotonic()), expire)
    return result


def compact_photo(compact):
    photo.shape(compact, tl.ChatPhoto, ("photo_id", "dc_id", "has_video", "stripped_thumb"))
    pid, dc = meta.number(compact.photo_id, minimum=1, bits=64), meta.number(compact.dc_id, minimum=1)
    if pairs.strict_flag(compact.has_video):
        raise meta.fail()
    thumb = None if compact.stripped_thumb is None else photo.blob(compact.stripped_thumb, 64 * 1024)
    return tl.ChatPhoto, pid, dc, False, thumb


def full_photo(full):
    if type(full) is not tl.Photo:
        raise meta.fail()
    # Synthetic compact fields are ONLY a validator adapter. They grant no ACK
    # thumbnail observation; return only the received full counterpart below.
    state, facts = photo.photo(tl.ChatPhoto(full.id, full.dc_id, has_video=False), full)
    if state != "present":
        raise meta.fail()
    return facts[5:]


def immutable(data, descriptor):
    validate_wire("GroupPhotoSource", descriptor)
    if (type(data) is not bytes or len(data) != descriptor["size"]
            or hashlib.sha256(data).hexdigest() != descriptor["sha256"]):
        raise rpc.Unavailable("The original immutable photo snapshot changed.")


async def execute(guard, p):
    saved = guard.state.get(photo.FAMILY)
    if (saved is None or saved.get("upload") is not True or saved["path"] != p.path
            or saved["expires"] <= monotonic() or saved["conn"] is not guard.state["photo_parent"].conn
            or saved["me"] != guard.work["me"] or saved["self_key"] != guard.work["self_key"]):
        raise rpc.Unavailable("Review the original selected photo before uploading.")
    original = saved["snapshot"]
    if (not original.base.eligible or original.state not in ("present", "absent")
            or photo.peer_id(original.base.metadata.peer) != p.chat_id):
        raise rpc.Unavailable("The original photo review is unavailable.")
    raw = await source(guard, p, saved)
    data = base64.b64decode(raw["bytes_base64"], validate=True)
    descriptor = copy.deepcopy(saved["source"])
    immutable(data, descriptor)
    guard.state["photo_self_facts"] = original.base.self_facts
    current = await photo.fresh(guard, p)
    if current.fingerprint != original.fingerprint:
        raise rpc.Unavailable("The original group photo or its counterparts changed.")
    guard.check()
    immutable(data, descriptor)
    file_id = secrets.randbits(64)
    if file_id >= 2**63:
        file_id -= 2**64
    count = (len(data) + PART - 1) // PART
    md5 = hashlib.md5(data).hexdigest()
    if not 1 <= count <= 8:
        raise meta.fail()
    for index in range(count):
        guard.check()
        guard.state["photo_phase"] = "upload_only"
        reply = await guard(functions.upload.SaveFilePartRequest(file_id=file_id,
            file_part=index, bytes=data[index * PART:(index + 1) * PART]))
        if reply is not True:
            raise rpc.Internal("Telegram did not acknowledge an original photo part.")
        guard.check()
        await guard.call(progress, min(len(data), (index + 1) * PART), len(data))
    # Full original state again after chunks, never a proof refreshed from current
    # owner/events. No second source callback or path/fingerprint observation.
    current = await photo.fresh(guard, p)
    if current.fingerprint != original.fingerprint:
        raise rpc.Unavailable("The original group photo or its counterparts changed.")
    immutable(data, descriptor)
    if hashlib.md5(data).hexdigest() != md5 or descriptor != saved["source"]:
        raise meta.fail()
    handle = tl.InputFile(file_id, count, "group-photo.png", md5)
    uploaded = tl.InputChatUploadedPhoto(file=handle)
    request = functions.channels.EditPhotoRequest(utils.get_input_channel(original.base.metadata.peer), uploaded)
    guard.check()
    guard.state["photo_phase"] = "final_possible"
    guard.state["dispatched"] = True
    try:
        reply = await guard(request)
    except tg.RPCError as exc:
        if exc.request is request and type(exc) in photo.DENIALS:
            guard.state["rejected"] = True
            raise rpc.Forbidden("Telegram refused this original group photo upload.") from None
        raise
    evidence = photo.ack(reply, original, upload=True)
    guard.state["acknowledged"] = True
    guard.state["photo_phase"] = "acknowledged"
    after = await photo.fresh(guard, p)
    if after.state != "present" or after.counterpart != original.counterpart:
        raise meta.fail()
    for pid, dc, compact, full in evidence:
        if (after.facts[1:3] != (pid, dc) or compact is not None and after.facts[:5] != compact
                or full is not None and after.facts[5:] != full):
            raise meta.fail()
    guard.check()
    return {}


def prefinal(error, state):
    # Called only by the actual settled job. Caller cancellation separately waits
    # for that job before letting the SDK emit any correlated response.
    if not state["dispatched"]:
        error.data["group_photo_upload"] = {"version": 1, "phase": state.get("photo_phase", "before_remote"),
            "final_dispatched": False, "retry_safe": False}
    return error
