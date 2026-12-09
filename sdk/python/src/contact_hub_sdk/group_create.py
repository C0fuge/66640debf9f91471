"""Pure API1.9 creation validators. No request ownership or settled evidence.

Even an exact refusal frame is only valid syntax: future Host consumers must
correlate their actual original pending request and retain actual Native/Host/App
work until settlement. Generic PluginError decoding never creates that evidence.
"""
from __future__ import annotations

import json
import re
from dataclasses import dataclass
from typing import Any, Literal

from .wire import DecodeError

MAX_PREVIEW_BYTES = 131072
MAX_PREVIEW_FRAME_BYTES = MAX_PREVIEW_BYTES + 4096
MAX_REFUSAL_ERROR_BYTES = 4096
MAX_REFUSAL_FRAME_BYTES = 8192
MAX_TEXT_BYTES = 32768
_BIDI = frozenset("\u061c\u200e\u200f\u202a\u202b\u202c\u202d\u202e\u2066\u2067\u2068\u2069")


def _fail(path: str, message: str) -> None:
    raise DecodeError(path, message)


def _closed(value: Any, fields: set[str], path: str = "") -> None:
    if not isinstance(value, dict) or set(value) != fields:
        _fail(path, "expected exact required fields")


def _text(value: Any, path: str, limit: int, *, safe: bool = True) -> None:
    if type(value) is not str:
        _fail(path, "expected a string")
    try:
        size = len(value.encode("utf-8"))
    except UnicodeEncodeError:
        _fail(path, "invalid Unicode scalar")
    if not 1 <= size <= limit:
        _fail(path, "outside UTF-8 byte limit")
    if safe and (not value.strip() or any(ord(c) < 32 or 127 <= ord(c) <= 159 or c in _BIDI for c in value)):
        _fail(path, "unsafe or blank text")


def _title(value: Any, path: str) -> None:
    _text(value, path, MAX_TEXT_BYTES)
    if len(value.encode("utf-16-le")) // 2 > 128:
        _fail(path, "title exceeds 128 UTF-16 units")


def validate_wire(name: str, value: Any, path: str = "") -> None:
    """Validate only the additive preview contracts before generic SDK defaults."""
    fields = {"GroupPreviewCreateParams": {"account_id", "title", "user_id"},
              "GroupPreviewCreateResult": {"title", "user_id", "user_label", "kind", "auto_delete_seconds", "can_create"}}
    _closed(value, fields[name], path)
    sub = lambda key: f"{path}.{key}" if path else key
    _title(value["title"], sub("title"))
    _text(value["user_id"], sub("user_id"), 256, safe=False)
    if name == "GroupPreviewCreateParams":
        _text(value["account_id"], sub("account_id"), 256, safe=False)
    else:
        label, kind, ttl, can = (value[k] for k in ("user_label", "kind", "auto_delete_seconds", "can_create"))
        if label is not None:
            _text(label, sub("user_label"), MAX_TEXT_BYTES)
        if kind is not None and (type(kind) is not str or kind != "basicGroup"):
            _fail(sub("kind"), "unsupported kind")
        if ttl is not None and (type(ttl) is not int or not 0 <= ttl <= 2147483647):
            _fail(sub("auto_delete_seconds"), "expected strict nonnegative int32 or null")
        if type(can) is not bool:
            _fail(sub("can_create"), "expected a boolean")
        if can and (label is None or kind is None or ttl is None):
            _fail(path, "true eligibility requires complete supported observations")


def _raw(text: str, cap: int) -> Any:
    _text(text, "", cap, safe=False)

    def pairs(items):
        out = {}
        for key, value in items:
            if key in out:
                _fail(key, "duplicate field")
            out[key] = value
        return out

    def constant(value):
        _fail("", "invalid JSON constant")

    return json.loads(text, object_pairs_hook=pairs, parse_constant=constant)


def decode_json(cls: type, text: str) -> Any:
    """Strict original raw preview body decoder, counting surrounding whitespace."""
    from .wire import from_wire
    if not getattr(cls, "__wire_group_create__", False):
        raise TypeError("only group creation preview contracts are accepted")
    return from_wire(cls, _raw(text, MAX_PREVIEW_BYTES))


def validate_intent(result: Any, params: Any) -> None:
    """Compare intent only; this cannot replace the original Native proof."""
    from .types import GroupPreviewCreateParams, GroupPreviewCreateResult
    from .wire import to_wire
    result, params = to_wire(result) if isinstance(result, GroupPreviewCreateResult) else result, to_wire(params) if isinstance(params, GroupPreviewCreateParams) else params
    validate_wire("GroupPreviewCreateParams", params)
    validate_wire("GroupPreviewCreateResult", result)
    if result["title"] != params["title"] or result["user_id"] != params["user_id"]:
        _fail("", "preview intent differs")


@dataclass(kw_only=True, slots=True)
class GroupCreateDetail:
    """Optional wire detail; valid data is never actual sender settlement evidence."""

    __wire_strict__ = True
    version: Literal[1]
    outcome: Literal["not_created"]
    basis: Literal["not_dispatched", "telegram_rejected"]
    retry_safe: Literal[False]


@dataclass(kw_only=True, slots=True)
class GroupCreateRefusalData:
    __wire_strict__ = True
    code: str
    group_create: GroupCreateDetail


@dataclass(kw_only=True, slots=True)
class GroupCreateRefusalError:
    __wire_strict__ = True
    code: int
    message: str
    data: GroupCreateRefusalData


@dataclass(kw_only=True, slots=True)
class GroupCreateRefusalResponse:
    __wire_strict__ = True
    jsonrpc: Literal["2.0"]
    id: int | str
    error: GroupCreateRefusalError


def validate_refusal_error(value: Any) -> GroupCreateRefusalError:
    """Parse closed error syntax; does not classify generic exceptions or settle work."""
    from .errors import NUMERIC_CODES
    from .wire import from_wire, to_wire
    if isinstance(value, GroupCreateRefusalError):
        if type(value.code) is not int:
            _fail("code", "expected a strict integer")
        value = to_wire(value)
    _closed(value, {"code", "message", "data"})
    if type(value["code"]) is not int:
        _fail("code", "expected a strict integer")
    data = value["data"]
    _closed(data, {"code", "group_create"}, "data")
    typed = from_wire(GroupCreateRefusalError, value)
    _text(typed.message, "message", 256)
    allowed = {"not_dispatched": {"INVALID_PARAMS", "NOT_SUPPORTED", "AUTH_REQUIRED", "UNAVAILABLE"},
               "telegram_rejected": {"INVALID_PARAMS", "FORBIDDEN"}}
    if typed.data.code not in allowed[typed.data.group_create.basis] or typed.code != NUMERIC_CODES[typed.data.code]:
        _fail("code", "invalid refusal basis or numeric/string code pair")
    return typed


def decode_refusal_error(text: str) -> GroupCreateRefusalError:
    return validate_refusal_error(_raw(text, MAX_REFUSAL_ERROR_BYTES))


def _wire_id(value: Any) -> None:
    if type(value) is int and -9223372036854775808 <= value <= 9223372036854775807:
        return
    if type(value) is str:
        _text(value, "id", 256, safe=False)
        return
    _fail("id", "expected bounded request ID")


def raw_members(text: str) -> list[tuple[str, str]] | None:
    """Original member spans, including whitespace and duplicate decoded keys.

    Callers must bound the frame first. No shape, request ownership or sender
    settlement follows from inspecting these raw values. Nested values retain
    their original JSON; inspect their members separately before optional decoding.
    """
    from ._photo_wire import members
    return members(text)


def _envelope(text: str, key: str, frame_cap: int, body_cap: int) -> dict[str, Any]:
    # First preserve original body spans (including leading whitespace); then
    # reject duplicates at ALL levels before constructing any generic wire DTO.
    _text(text, "", frame_cap, safe=False)
    fields = raw_members(text)
    bodies = [raw for name, raw in fields or [] if name == key]
    if len(bodies) != 1:
        _fail(key, "expected one original body")
    _text(bodies[0], key, body_cap, safe=False)
    value = _raw(text, frame_cap)
    _closed(value, {"jsonrpc", "id", key})
    if type(value["jsonrpc"]) is not str or value["jsonrpc"] != "2.0":
        _fail("jsonrpc", "wrong JSON-RPC version")
    _wire_id(value["id"])
    return value


def decode_preview_request(text: str) -> dict[str, Any]:
    _text(text, "", MAX_PREVIEW_FRAME_BYTES, safe=False)
    fields = raw_members(text)
    bodies = [raw for name, raw in fields or [] if name == "params"]
    if len(bodies) != 1:
        _fail("params", "expected one original body")
    _text(bodies[0], "params", MAX_PREVIEW_BYTES, safe=False)
    value = _raw(text, MAX_PREVIEW_FRAME_BYTES)
    _closed(value, {"jsonrpc", "id", "method", "params"})
    if value["jsonrpc"] != "2.0" or value["method"] != "group.preview_create":
        _fail("", "wrong request identity")
    _wire_id(value["id"])
    validate_wire("GroupPreviewCreateParams", value["params"])
    return value


def decode_preview_response(text: str) -> dict[str, Any]:
    value = _envelope(text, "result", MAX_PREVIEW_FRAME_BYTES, MAX_PREVIEW_BYTES)
    validate_wire("GroupPreviewCreateResult", value["result"])
    return value


def decode_max_create_request(text: str) -> None:
    """Validate the original reviewed MAX final frame before duplicate keys are lost."""
    value = _raw(text, MAX_PREVIEW_FRAME_BYTES)
    _closed(value, {"jsonrpc", "id", "method", "params"})
    params = value["params"]
    _closed(params, {"account_id", "title", "user_ids", "kind", "x-max-create-review-id"})
    if value["jsonrpc"] != "2.0" or value["method"] != "group.create" or params["kind"] != "group":
        _fail("", "wrong creation request identity")
    read_id = params["x-max-create-review-id"]
    if (type(value["id"]) is not int or not 0 < value["id"] < 2**63
            or type(read_id) is not int or not 0 < read_id < 2**63 or read_id == value["id"]):
        _fail("id", "invalid original preview or final request ID")
    users = params["user_ids"]
    if not isinstance(users, list) or len(users) != 1:
        _fail("user_ids", "expected one contact")
    validate_wire("GroupPreviewCreateParams",
                  {"account_id": params["account_id"], "title": params["title"], "user_id": users[0]})


def validate_refusal_response(value: Any) -> GroupCreateRefusalResponse:
    """Pure typed/dict envelope matcher. No pending-ID or settlement authority."""
    from .wire import from_wire, to_wire
    if isinstance(value, GroupCreateRefusalResponse):
        validate_refusal_error(value.error)
        value = to_wire(value)
    _closed(value, {"jsonrpc", "id", "error"})
    _wire_id(value["id"])
    validate_refusal_error(value["error"])
    return from_wire(GroupCreateRefusalResponse, value)


def decode_refusal_response(text: str) -> GroupCreateRefusalResponse:
    return validate_refusal_response(_envelope(text, "error", MAX_REFUSAL_FRAME_BYTES, MAX_REFUSAL_ERROR_BYTES))


def declarations_supported(initialize_api: str, plugin_api: str, capabilities: dict[str, Any], methods: Any) -> bool:
    """Pure declarations only. Consumers must pin actual original runtime objects."""
    def version(value):
        if type(value) is not str:
            return False
        match = re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:[-+].*)?", value)
        if not match:
            return False
        try:
            parts = [int(match[n]) for n in (1, 2, 3)]
        except ValueError:
            return False
        return all(n <= 18446744073709551615 for n in parts) and parts[0] == 1 and parts[1] >= 9
    return (version(initialize_api) and version(plugin_api)
            and all(capabilities.get(key) is True for key in ("contacts.list", "chat.get", "group.create", "group.create.preview"))
            and all(name in methods for name in ("contacts.list", "chats.get", "group.create", "group.preview_create")))


def preview_request_admission(text: str) -> tuple[Any, bool] | None:
    """Recognize only the new method, before generic dictionary admission.

    Return (wire ID, valid shape), never a proof. Raw duplicates survive selection.
    """
    fields = raw_members(text)
    if fields is None:
        return None
    decoder = json.JSONDecoder()
    methods = [decoder.decode(raw) for key, raw in fields if key == "method"]
    if "group.preview_create" not in methods:
        return None
    ids = [decoder.decode(raw) for key, raw in fields if key == "id"]
    rid = ids[-1] if ids else None
    try:
        decode_preview_request(text)
        return rid, True
    except (DecodeError, ValueError, RecursionError):
        return rid, False


def match_refusal_error(value: Any, expected_message: str) -> GroupCreateRefusalError | None:
    """Strict raw/typed syntax and a locally fixed safe message, never settlement."""
    try:
        _text(expected_message, "expected_message", 256)
        typed = decode_refusal_error(value) if type(value) is str else validate_refusal_error(value)
        return typed if typed.message == expected_message else None
    except (DecodeError, ValueError, TypeError, RecursionError):
        return None


def match_refusal_response(value: Any, expected_message: str) -> GroupCreateRefusalResponse | None:
    """Exact response syntax only. A payload ID cannot establish original correlation."""
    try:
        _text(expected_message, "expected_message", 256)
        typed = decode_refusal_response(value) if type(value) is str else validate_refusal_response(value)
        return typed if typed.error.message == expected_message else None
    except (DecodeError, ValueError, TypeError, RecursionError):
        return None
