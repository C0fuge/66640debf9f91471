"""Pinned request-local receive holder; no update ingestion or feature authority.

Only original received results or completed original local transport work settle
requests. Waiter cancellation cannot release the account lane. A cancelled
sender future loses its completion channel until the owning process exits.
"""
import asyncio
import hashlib
import inspect
import struct
from dataclasses import dataclass

from contact_hub_sdk import errors as rpc
from telethon import __version__, types as tl, errors as tg
from telethon.network import mtprotosender as sender_module
from telethon.network.mtprotosender import MTProtoSender
from telethon.tl.alltlobjects import LAYER
from telethon.tl.tlobject import TLRequest
from telethon.extensions import BinaryReader

SEND = MTProtoSender.send
RECEIVE = MTProtoSender._handle_rpc_result
STORE = MTProtoSender._store_own_updates
_DIGESTS = ((SEND, "874d578d625efe36ac143a3a67a93c1a2158ec3806321fb261dfb9ab1f99e56f"),
    (RECEIVE, "42f56ff93df9edbbaadfa355befb91b2d44c3b1fb411d94ef397b11b66e88f9e"),
    (STORE, "63005f679a566625da3351596e2cf0925493dbface33b17951b69cda32aaad8e"))


_RPC_ORIGINAL = sender_module.rpc_message_to_error
_RPC_SHA = '6a8739b0a7d0c6817c8ac55f3e0e8c518dece882800a66c861586dce9f93d4fb'
_ERROR_TOKEN = object()
# inspect.getsource includes the class's trailing indented # endregion comment.
# An AST end_lineno slice omits it and cannot pin this runtime source check.
_READER_SHA = 'f6571be47f2b2712d8d6bdb3d6d9a34f32163d76413f068d966b23a8a566eaf9'
_REQUEST_READER = TLRequest.read_result
_REQUEST_READER_SHA = 'eecb54066775555170550175aab64b2a566b9f20de42c9b696e8e3b365bfb0f2'


class ErrorSlot:
    def __init__(self, request):
        self.request = request
        self.received = None
        self.exception = None
        self.result = None


def _translate(rpc_error, request):
    error = _RPC_ORIGINAL(rpc_error, request)
    slot = getattr(request, "_ch_raw_error_slot", None)
    if type(slot) is ErrorSlot and slot.request is request:
        slot.exception = error
    if (type(slot) is ErrorSlot and slot.request is request and slot.received is None
            and type(rpc_error) is tl.RpcError and type(rpc_error.error_code) is int
            and type(rpc_error.error_message) is str and len(rpc_error.error_message) <= 128):
        slot.received = (_ERROR_TOKEN, id(request), rpc_error.error_code, rpc_error.error_message, error)
    return error


# Transparent for other methods. Only this module's exact request-local slot can
# retain raw error identity before the pinned translator uppercases/discards it.
try:
    if hashlib.sha256(inspect.getsource(_RPC_ORIGINAL).encode()).hexdigest() == _RPC_SHA:
        sender_module.rpc_message_to_error = _translate
except (OSError, TypeError):
    pass


def received_error(request, error):
    slot = getattr(request, "_ch_raw_error_slot", None)
    proof = slot.received if type(slot) is ErrorSlot and slot.request is request else None
    if (type(proof) is tuple and len(proof) == 5 and proof[0] is _ERROR_TOKEN
            and proof[1] == id(request) and proof[4] is error):
        return proof[2:4]
    return None


def received_exception(request, error):
    slot = getattr(request, "_ch_raw_error_slot", None)
    return type(slot) is ErrorSlot and slot.request is request and slot.exception is error


class TransportTasks:
    """Retain original transport identities; never follow replacement handles."""
    def __init__(self, sender, client):
        connection = sender._connection
        self.owners = (sender, connection, client)
        self.codes = set()
        for owner in self.owners:
            for name in ("_disconnect", "disconnect", "_disconnect_coro", "_reconnect",
                         "_handle_auto_reconnect", "_auth_key_callback"):
                method = getattr(owner, name, None)
                function = getattr(method, "__func__", None)
                if inspect.isfunction(function):
                    self.codes.add(function.__code__)
        original = tuple(getattr(owner, name, None) for owner, name in (
            (sender, "_send_loop_handle"), (sender, "_recv_loop_handle"),
            (connection, "_send_task"), (connection, "_recv_task")))
        self.complete_channel = all(isinstance(task, asyncio.Future) for task in original)
        self.tasks = {task for task in original if isinstance(task, asyncio.Future)}
        self.capture_callbacks()

    def capture_callbacks(self):
        # Pinned reconnect/shutdown callbacks may be untracked create_task calls.
        # Capture their actual Task, by original coroutine owner, not a mutable
        # sender/client task attribute that may already name a new connection.
        # Send/receive loops are captured only by their original handles above;
        # a replacement loop on the same sender cannot substitute for them.
        current = asyncio.current_task()
        for task in asyncio.all_tasks():
            if task is current:
                continue
            frame = task.get_coro()
            while inspect.iscoroutine(frame):
                local = frame.cr_frame
                owner = None if local is None else local.f_locals.get("self")
                if (frame.cr_code in self.codes
                        and any(owner is original for original in self.owners if original is not None)):
                    self.tasks.add(task)
                    break
                frame = frame.cr_await

    async def drain(self, state):
        if not self.complete_channel:
            await lost_completion(state)
        while True:
            self.capture_callbacks()
            pending = tuple(task for task in self.tasks if not task.done())
            if not pending:
                return
            # return_exceptions observes actual task completion, including their
            # cancellation cleanup; a future exception/closed socket is no proxy.
            await settle(asyncio.gather(*pending, return_exceptions=True), state)


async def lost_completion(state):
    lost = asyncio.get_running_loop().create_future()
    while True:
        try:
            await asyncio.shield(lost)
        except asyncio.CancelledError:
            state["cancelled"] = True


_READER_METHODS = tuple((name, value, value.__code__) for name, value in vars(BinaryReader).items()
    if inspect.isfunction(value))
_FUNCTION_CODES = tuple((fn, fn.__code__) for fn in (SEND, RECEIVE, STORE, _RPC_ORIGINAL, _REQUEST_READER))
try:
    _SOURCES_VALID = (hashlib.sha256(inspect.getsource(_REQUEST_READER).encode()).hexdigest() == _REQUEST_READER_SHA
        and hashlib.sha256(inspect.getsource(_RPC_ORIGINAL).encode()).hexdigest() == _RPC_SHA
        and hashlib.sha256(inspect.getsource(BinaryReader).encode()).hexdigest() == _READER_SHA
        and all(hashlib.sha256(inspect.getsource(fn).encode()).hexdigest() == sha for fn, sha in _DIGESTS))
except (OSError, TypeError):
    _SOURCES_VALID = False


def pinned():
    return (__version__ == "1.46.0" and LAYER == 233 and _SOURCES_VALID
        and sender_module.rpc_message_to_error is _translate and tg.rpc_message_to_error is _RPC_ORIGINAL
        and TLRequest.read_result is _REQUEST_READER and sender_module.BinaryReader is BinaryReader
        and MTProtoSender.send is SEND and MTProtoSender._handle_rpc_result is RECEIVE
        and MTProtoSender._store_own_updates is STORE
        and all(fn.__code__ is code for fn, code in _FUNCTION_CODES)
        and all(getattr(BinaryReader, name) is fn and fn.__code__ is code for name, fn, code in _READER_METHODS))


async def settle(awaitable, state):
    task = asyncio.ensure_future(awaitable)
    while True:
        try:
            return await asyncio.shield(task)
        except asyncio.CancelledError:
            state["cancelled"] = True
            if task.cancelled():
                # There is no sender completion signal left. Neither cancellation
                # nor connection loss proves Telegram has stopped processing it.
                await lost_completion(state)


@dataclass(frozen=True, repr=False)
class Received:
    value: object


def owner(guard):
    """Select a distinct original holder; feature authorities never substitute."""
    if guard.state.get("gif_send_owner") is not None:
        if set(guard.state["gif_send_owner"]) != {"sender"}:
            raise rpc.Unavailable("The original GIF transport is unavailable.")
        return guard.state["gif_send_owner"]
    if guard.state.get("paid_owner") is not None:
        if type(guard.state["paid_owner"]) is not dict:
            raise rpc.Unavailable()
        return guard.state["paid_owner"]
    if guard.state.get("sign_out_owner") is not None:
        if any(guard.state.get(k) for k in ('folder_rules_owner','pinned_order_owner','chat_leave_owner','own_profile_owner','profile_photo_owner','clear_owner','joining','canonical_join','creation','join_owner','create_owner')):
            raise rpc.Unavailable('Mixed original sign-out transport holder.')
        if type(guard.state['sign_out_owner']) is not dict:raise rpc.Unavailable()
        return guard.state['sign_out_owner']
    if guard.state.get("folder_rules_owner") is not None:
        if any(guard.state.get(k) for k in ('pinned_order_owner','chat_leave_owner','own_profile_owner','profile_photo_owner','clear_owner','joining','canonical_join','creation','join_owner','create_owner')):
            raise rpc.Unavailable('Mixed original folder rules transport holder.')
        if type(guard.state['folder_rules_owner']) is not dict:raise rpc.Unavailable()
        return guard.state['folder_rules_owner']
    if guard.state.get("pinned_order_owner") is not None:
        if any(guard.state.get(k) for k in ('chat_leave_owner','own_profile_owner','profile_photo_owner','clear_owner','joining','canonical_join','creation','join_owner','create_owner')):
            raise rpc.Unavailable('Mixed original pinned order transport holder.')
        if type(guard.state['pinned_order_owner']) is not dict:raise rpc.Unavailable()
        return guard.state['pinned_order_owner']
    if guard.state.get("chat_leave_owner") is not None:
        if any(guard.state.get(k) for k in ("own_profile_owner","profile_photo_owner","clear_owner","joining","canonical_join","creation","join_owner","create_owner")):
            raise rpc.Unavailable("The original leave transport holder is unavailable.")
        if type(guard.state["chat_leave_owner"]) is not dict:raise rpc.Unavailable()
        return guard.state["chat_leave_owner"]
    if guard.state.get("own_profile_owner") is not None:
        if any(guard.state.get(k) for k in ("profile_photo_owner", "clear_owner", "joining", "canonical_join", "creation", "join_owner", "create_owner")):
            raise rpc.Unavailable("The original own profile transport holder is unavailable.")
        if type(guard.state["own_profile_owner"]) is not dict:
            raise rpc.Unavailable()
        return guard.state["own_profile_owner"]
    if guard.state.get("profile_photo_owner") is not None and any(guard.state.get(key) for key in
            ("clear_owner", "joining", "canonical_join", "creation", "join_owner", "create_owner")):
        raise rpc.Unavailable("The original photo transport holder is unavailable.")
    keys = (["profile_photo_owner"] if guard.state.get("profile_photo_owner") is not None else
            ["clear_owner"] if guard.state.get("clear_owner") is not None else
            ["join_owner"] if guard.state.get("joining") or guard.state.get("canonical_join") else
            ["create_owner"] if guard.state.get("creation") else [])
    if len(keys) != 1 or type(guard.state.get(keys[0])) is not dict:
        raise rpc.Unavailable("The original raw transport holder is unavailable.")
    return guard.state[keys[0]]


async def raw(guard, request, *, mutation=False):
    guard.check()
    sender = owner(guard)["sender"]
    if (not pinned() or type(sender) is not MTProtoSender
            or getattr(sender.send, "__func__", None) is not SEND
            or getattr(sender._handle_rpc_result, "__func__", None) is not RECEIVE
            or getattr(sender._store_own_updates, "__func__", None) is not STORE):
        raise rpc.NotSupported("The original creation transport is unavailable.")
    reader = request.read_result
    def decode(stream):
        if (type(stream) is not BinaryReader or type(stream.stream) is not bytes
                or stream.tell_position() != 0 or len(stream.stream) > 1024 * 1024):
            raise rpc.Internal("Invalid original creation receive envelope.")
        if guard.state.get('folder_rules_owner') is not None:
            from . import folder_rules_wire
            if not folder_rules_wire.pinned():raise rpc.Internal('Original folder rules decoder changed.')
            if not mutation and type(request) is folder_rules_wire.functions.messages.GetDialogFiltersRequest:
                folder_rules_wire.prevalidate(stream.stream)
        if guard.state.get('sign_out_owner') is not None and mutation:
            from . import sign_out_wire
            if not sign_out_wire.pinned():raise rpc.Internal('Original sign-out decoder changed.')
            sign_out_wire.prevalidate(stream.stream)
        value = reader(stream)
        if stream.tell_position() != len(stream.stream):
            raise rpc.Internal("Invalid original creation receive envelope.")
        # Full request-local losslessness check also rejects unknown received
        # flag bits that a generated constructor would otherwise silently drop.
        if guard.state.get('sign_out_owner') is not None:
            from . import sign_out_wire
            if not sign_out_wire.pinned():raise rpc.Internal('Original sign-out decoder changed.')
            sign_out_wire.validate(value)
            if mutation:
                if bytes(value)!=stream.stream:raise rpc.Internal('Invalid original logout flags.')
                # Discard credential-bearing object/body here; retain only this
                # original request-local slot's opaque received completion fact.
                result=Received(sign_out_wire.LOGGED_OUT);slot.result=result
                return result
        if guard.state.get('folder_rules_owner') is not None:
            if mutation:
                if stream.stream != b'\xb5\x75\x72\x99' or value is not True:
                    raise rpc.Internal('Invalid original folder rules acknowledgement.')
                result=Received(value);slot.result=result
                return result
            folder_rules_wire.validate(value)
        if guard.state.get('pinned_order_owner') is not None:
            from . import pinned_order_wire
            if not pinned_order_wire.pinned():raise rpc.Internal('Original pinned decoder changed.')
            if mutation:
                # TL Bool decoding returns Python singletons: their identity is
                # not receive provenance. Only this original body+slot owns it.
                if stream.stream != b'\xb5\x75\x72\x99' or value is not True:
                    raise rpc.Internal('Invalid original pinned order acknowledgement.')
                result=Received(value);slot.result=result
                return result
            pinned_order_wire.validate(value)
        encoded = (struct.pack("<Ii", 0x1cb5c415, len(value)) + b"".join(bytes(row) for row in value)
            if type(value) is list else bytes(value))
        if encoded != stream.stream:
            raise rpc.Internal("Unsupported original creation receive flags.")
        result = Received(value)
        slot.result = result
        return result
    slot = ErrorSlot(request)
    def received(stream):
        try:
            return decode(stream)
        except Exception as exc:
            # Exact exception from this request's original receive/decode path.
            # Unlike a local disconnect set_exception, it settles this request.
            slot.exception = exc
            raise
    request.read_result = received
    request._ch_raw_error_slot = slot
    guard.check()
    if mutation:
        # Set BEFORE send: even a local send/serialization exception cannot be
        # guessed to mean that publication did not happen.
        guard.state["dispatched"] = True
    transport = TransportTasks(sender, guard.client)
    try:
        future = sender.send(request)
    except Exception:
        if guard.state.get("paid_owner") is not None or guard.state.get("sign_out_owner") is not None or guard.state.get("own_profile_owner") is not None or guard.state.get("chat_leave_owner") is not None or guard.state.get("pinned_order_owner") is not None or guard.state.get("folder_rules_owner") is not None or guard.state.get("gif_send_owner") is not None:
            await transport.drain(guard.state)
        raise
    try:
        result = await settle(future, guard.state)
    except Exception as exc:
        if not received_exception(request, exc):
            await transport.drain(guard.state)
        if mutation:
            # Classify the actual original raw result before any translation.
            if guard.state.get("paid_owner") is not None or guard.state.get("sign_out_owner") is not None or guard.state.get("chat_leave_owner") is not None or guard.state.get("pinned_order_owner") is not None or guard.state.get("folder_rules_owner") is not None or guard.state.get("gif_send_owner") is not None:
                pass  # Genuine error drains work, but never becomes a definite leave refusal.
            elif guard.state.get("own_profile_owner") is not None:
                guard.state["own_profile_received_error"] = received_error(request, exc)
            elif guard.state.get("clear_final"):
                guard.state["clear_received_error"] = received_error(request, exc)
            elif guard.state.get("joining"):
                from .group_join import raw_denial
                guard.state["join_denial"] = raw_denial(exc, request)
            else:
                from .group_create import raw_denial
                guard.state["create_denial"] = raw_denial(exc, request)
        raise
    if type(result) is not Received or slot.result is not result:
        # A locally completed/replaced future is not original receive evidence.
        # Preserve its original transport workers rather than guessing settlement.
        await transport.drain(guard.state)
        raise rpc.Internal("Invalid original raw transport result.")
    if guard.state.get("sign_out_owner") is not None and mutation:
        guard.state["remote_received"] = True
    guard.check()
    return result.value


def contains_dispatch(conn, dispatch):
    """Identity-only composition of Native raw admission wrappers.

    This checks callback installation, never a feature capability or authority.
    """
    current, seen = conn._dispatch, set()
    for _ in range(16):
        if current is dispatch:
            return True
        owner = getattr(current, "__self__", None)
        if owner is None or id(owner) in seen:
            return False
        seen.add(id(owner))
        current = getattr(owner, "original", None)
    return False


def scan_collisions(conn, fields):
    """Revoke every original creation/photo/join owner before wrapper filtering.

    One malformed frame can name several outstanding contexts. Never cancel an
    actual task/sender, replace _inflight, respond, or touch response namespaces.
    """
    import json
    from contact_hub_sdk.transport import RequestContext
    wrappers, current, seen = [], conn._dispatch, set()
    for _ in range(16):
        owner = getattr(current, "__self__", None)
        if owner is None or id(owner) in seen:
            break
        seen.add(id(owner))
        wrappers.append(owner)
        current = getattr(owner, "original", None)
    plugins = [owner.plugin for owner in wrappers if getattr(owner, "plugin", None) is not None]
    collided = False
    for wrapper in wrappers:
        if hasattr(wrapper, "collide"):
            collided = wrapper.collide(fields) or collided
    # Older families retain their opposite-direction response namespace. Clear
    # independently scans its retained read/final IDs before this projection.
    if not any(key == "method" for key, raw in fields):
        return collided
    for key, raw in fields:
        if key != "id":
            continue
        try:
            rid = json.loads(raw)
        except (ValueError, RecursionError):
            continue
        entry = conn._inflight.get(rid) if type(rid) in (int, float, bool) else None
        if entry is None:
            continue
        task, ctx = entry
        if (type(ctx) is not RequestContext or ctx.conn is not conn
                or type(ctx.id) is not int or not 0 < ctx.id < 2**63
                or conn._inflight.get(ctx.id) is not entry):
            continue
        family = ("clear_view" if ctx.method == "chats.clear_history" or ctx.method == "chats.get"
                    and getattr(ctx, "_native_clear_admission", None) is not None else
                  "create_view" if ctx.method in ("group.preview_create", "group.create") else
                  "join_view" if ctx.method in ("group.preview_join_by_link", "group.join_by_link")
                    or ctx.method == "chats.get" and getattr(ctx, "_native_join_canonical", False) is True else
                  "photo_view" if ctx.method == "group.preview_photo" or ctx.method == "group.edit_photo"
                    and type(ctx.raw_params) is dict and "path" in ctx.raw_params else None)
        if family is None:
            continue
        collided = True
        ctx._cancel.set()
        account = ctx.account
        if account is None and type(ctx.raw_params) is dict:
            aid = ctx.raw_params.get("account_id")
            account = next((p.accounts.get(aid) for p in plugins if type(aid) is str and p.accounts.get(aid) is not None), None)
        work = getattr(account, "data", {}).get("chat_settings_work")
        if type(work) is dict:
            work[family] = None
            timer = work.pop({"create_view": "create_timer", "join_view": "group_join_timer", "photo_view": "photo_timer", "clear_view": "clear_timer"}[family], None)
            if timer is not None:
                timer.cancel()
        for owner in wrappers:
            state = getattr(owner, "parents", {}).get(ctx.id)
            if state is not None:
                state["cancelled"] = True
    return collided


def request_fields(text):
    """Best-effort original top-level spans before strict envelope validation.

    Unlike a complete JSON decoder this preserves already delimited ID/method
    members when later syntax is malformed. It grants no request admission.
    String/nesting tracking avoids treating nested payload keys as envelope IDs.
    """
    import json
    decoder = json.JSONDecoder()
    pos, size, fields = 0, len(text), []
    while pos < size and text[pos] in " \t\r\n":
        pos += 1
    if pos == size or text[pos] != "{":
        return fields
    pos += 1
    while pos < size:
        while pos < size and text[pos] in " \t\r\n,":
            pos += 1
        try:
            key, end = decoder.raw_decode(text, pos)
        except (ValueError, RecursionError):
            break
        if type(key) is not str:
            break
        pos = end
        while pos < size and text[pos] in " \t\r\n":
            pos += 1
        if pos == size or text[pos] != ":":
            break
        pos += 1
        start, depth, quoted, escaped = pos, 0, False, False
        while pos < size:
            ch = text[pos]
            if quoted:
                if escaped:
                    escaped = False
                elif ch == "\\":
                    escaped = True
                elif ch == '"':
                    quoted = False
            elif ch == '"':
                quoted = True
            elif ch in "[{":
                depth += 1
            elif ch in "]}":
                if depth == 0:
                    break
                depth -= 1
            elif ch == "," and depth == 0:
                break
            pos += 1
        fields.append((key, text[start:pos]))
        if pos == size or text[pos] != ",":
            break
        pos += 1
    return fields
