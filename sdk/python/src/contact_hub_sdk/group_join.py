"""Pure API1.10 join syntax. Serializable DTOs grant no attempt ownership,
Native eligibility, original response correlation, dispatch or settlement authority.
"""
from __future__ import annotations

import dataclasses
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
MAX_LINK_BYTES = 2048
REFUSAL_MESSAGE = "This action did not join the group."
_BIDI = frozenset("\u061c\u200e\u200f\u202a\u202b\u202c\u202d\u202e\u2066\u2067\u2068\u2069")


def _fail(path: str, message: str) -> None:
    raise DecodeError(path, message)


def _closed(value: Any, fields: set[str], path: str = "") -> None:
    if not isinstance(value, dict) or set(value) != fields:
        _fail(path, "expected exact required fields")


def _text(value: Any, path: str, limit: int, *, blank: bool = True, safe: bool = True) -> None:
    if type(value) is not str:
        _fail(path, "expected a string")
    try:
        size = len(value.encode("utf-8"))
    except UnicodeEncodeError:
        _fail(path, "invalid Unicode scalar")
    if size > limit or (not blank and not value.strip()):
        _fail(path, "blank or outside UTF-8 byte limit")
    if safe and any(ord(c) < 32 or 127 <= ord(c) <= 159 or c in _BIDI for c in value):
        _fail(path, "unsafe text")


def invite_hash(link: Any) -> str:
    """Validate exact ASCII syntax and extract the original hash; no normalization."""
    _text(link, "link", MAX_LINK_BYTES, safe=False)
    match = re.fullmatch(r"https://t\.me/(?:\+|joinchat/)([A-Za-z0-9_-]+)", link, flags=re.ASCII)
    if not match:
        _fail("link", "unsupported literal invite")
    return match[1]


def canonical_channel_id(value: Any) -> bool:
    if type(value) is not str or len(value) > 21 or not re.fullmatch(r"-[1-9][0-9]*", value, flags=re.ASCII):
        return False
    return 1 <= -int(value) - 1000000000000 <= 9223372036854775807


def max_invite_link(link: Any) -> bool:
    return (type(link) is str and len(link) <= MAX_LINK_BYTES
            and re.fullmatch(r"https://max\.ru/join/[A-Za-z0-9_-]+", link, flags=re.ASCII) is not None)


def canonical_max_chat_id(value: Any) -> bool:
    return (type(value) is str and len(value) <= 20
            and re.fullmatch(r"-?[1-9][0-9]*", value, flags=re.ASCII) is not None
            and -(2**63) <= int(value) < 2**63)


def _wire_id(value: Any) -> None:
    if type(value) is not int or not 1 <= value <= 9223372036854775807:
        _fail("id", "expected positive signed64 request ID")


def validate_wire(name: str, value: Any, path: str = "") -> None:
    """Additive closed validation before the frozen generic decoder can coerce."""
    sub = lambda key: f"{path}.{key}" if path else key
    if name in {"GroupPreviewJoinByLinkParams", "GroupJoinByLinkProfileParams"}:
        _closed(value, {"account_id", "link"}, path)
        _text(value["account_id"], sub("account_id"), 256, safe=False)
        if not value["account_id"]:
            _fail(sub("account_id"), "empty account ID")
        if not max_invite_link(value["link"]):
            invite_hash(value["link"])
    elif name == "GroupPreviewJoinByLinkResult":
        _closed(value, {"chat_id", "title", "about", "kind", "state", "can_join"}, path)
        state, can = value["state"], value["can_join"]
        if type(state) is not str or state not in {"eligible", "already_member", "unavailable"} or type(can) is not bool:
            _fail(path, "unsupported state or boolean")
        for key in ("title", "about"):
            if value[key] is not None:
                _text(value[key], sub(key), MAX_TEXT_BYTES, blank=key == "about" or state == "unavailable")
        if state == "unavailable":
            if can or value["chat_id"] is not None or value["kind"] is not None:
                _fail(path, "incoherent unavailable preview")
        elif (can is not (state == "eligible")
              or value["title"] is None or value["about"] is None
              or not ((value["kind"] == "supergroup" and canonical_channel_id(value["chat_id"]))
                      or (value["kind"] in ("basicGroup", "broadcast") and canonical_max_chat_id(value["chat_id"])))):
            _fail(path, "incomplete or incoherent supported preview")
    elif name == "GroupJoinByLinkProfileResult":
        _closed(value, {"chat_id", "pending"}, path)
        if not canonical_channel_id(value["chat_id"]) or value["pending"] is not False:
            _fail(path, "unsupported join success")
    elif name == "GroupJoinDetail":
        _closed(value, {"version", "outcome", "basis", "retry_safe"}, path)
        if (type(value["version"]) is not int or value["version"] != 1
                or type(value["outcome"]) is not str or value["outcome"] != "not_performed"
                or type(value["basis"]) is not str or value["basis"] not in {"not_dispatched", "telegram_rejected"}
                or value["retry_safe"] is not False):
            _fail(path, "invalid join refusal detail")
    elif name == "GroupJoinRefusalData":
        _closed(value, {"code", "group_join"}, path)
        validate_wire("GroupJoinDetail", value["group_join"], sub("group_join"))
        allowed = {"not_dispatched": {"INVALID_PARAMS", "NOT_SUPPORTED", "AUTH_REQUIRED", "UNAVAILABLE"},
                   "telegram_rejected": {"INVALID_PARAMS", "FORBIDDEN"}}
        if type(value["code"]) is not str or value["code"] not in allowed[value["group_join"]["basis"]]:
            _fail(sub("code"), "code not allowed for refusal basis")
    elif name == "GroupJoinRefusalError":
        from .errors import NUMERIC_CODES
        _closed(value, {"code", "message", "data"}, path)
        validate_wire("GroupJoinRefusalData", value["data"], sub("data"))
        if (type(value["code"]) is not int or value["code"] != NUMERIC_CODES[value["data"]["code"]]
                or type(value["message"]) is not str or value["message"] != REFUSAL_MESSAGE):
            _fail(path, "invalid fixed message or numeric/string code pair")
    elif name == "GroupJoinRefusalResponse":
        _closed(value, {"jsonrpc", "id", "error"}, path)
        if type(value["jsonrpc"]) is not str or value["jsonrpc"] != "2.0":
            _fail(path, "wrong JSON-RPC version")
        _wire_id(value["id"])
        validate_wire("GroupJoinRefusalError", value["error"], sub("error"))
    else:
        raise TypeError("only group join contracts are accepted")


@dataclass(kw_only=True, slots=True)
class GroupJoinByLinkProfileParams:
    """Strict profile input; the globally open final input stays unchanged."""
    __wire_strict__ = True
    __wire_group_join__ = True
    account_id: str
    link: str


@dataclass(kw_only=True, slots=True)
class GroupJoinByLinkProfileResult:
    """Pure exact success syntax, never a settled joined acknowledgement."""
    __wire_strict__ = True
    __wire_group_join__ = True
    chat_id: str
    pending: Literal[False]


@dataclass(kw_only=True, slots=True)
class GroupJoinDetail:
    __wire_strict__ = True
    __wire_group_join__ = True
    version: Literal[1]
    outcome: Literal["not_performed"]
    basis: Literal["not_dispatched", "telegram_rejected"]
    retry_safe: Literal[False]


@dataclass(kw_only=True, slots=True)
class GroupJoinRefusalData:
    __wire_strict__ = True
    __wire_group_join__ = True
    code: str
    group_join: GroupJoinDetail


@dataclass(kw_only=True, slots=True)
class GroupJoinRefusalError:
    __wire_strict__ = True
    __wire_group_join__ = True
    code: int
    message: str
    data: GroupJoinRefusalData


@dataclass(kw_only=True, slots=True)
class GroupJoinRefusalResponse:
    __wire_strict__ = True
    __wire_group_join__ = True
    jsonrpc: Literal["2.0"]
    id: int
    error: GroupJoinRefusalError


def _raw(text: str, cap: int) -> Any:
    _text(text, "", cap, blank=False, safe=False)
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
    """Strict original raw body decoder, counting surrounding whitespace."""
    from .wire import from_wire
    if not getattr(cls, "__wire_group_join__", False):
        raise TypeError("only group join contracts are accepted")
    cap = MAX_REFUSAL_ERROR_BYTES if cls is GroupJoinRefusalError else MAX_PREVIEW_BYTES
    return from_wire(cls, _raw(text, cap))


def _typed(cls: type, value: Any) -> Any:
    from .wire import from_wire
    # asdict retains malformed typed integer/boolean fields before any conversion.
    raw = dataclasses.asdict(value) if type(value) is cls else value
    return from_wire(cls, raw)


def validate_profile_result(value: Any) -> GroupJoinByLinkProfileResult:
    return _typed(GroupJoinByLinkProfileResult, value)


def decode_profile_result(text: str) -> GroupJoinByLinkProfileResult:
    return decode_json(GroupJoinByLinkProfileResult, text)


def validate_refusal_error(value: Any) -> GroupJoinRefusalError:
    return _typed(GroupJoinRefusalError, value)


def decode_refusal_error(text: str) -> GroupJoinRefusalError:
    return decode_json(GroupJoinRefusalError, text)


def raw_members(text: str) -> list[tuple[str, str]] | None:
    """Original spans only. No original owner, proof or settlement is established."""
    from ._photo_wire import members
    return members(text)


def _envelope(text: str, key: str, frame_cap: int, body_cap: int, method: str | None = None) -> dict[str, Any]:
    _text(text, "", frame_cap, blank=False, safe=False)
    fields = raw_members(text)
    bodies = [raw for name, raw in fields or [] if name == key]
    if len(bodies) != 1:
        _fail(key, "expected one original body")
    _text(bodies[0], key, body_cap, blank=False, safe=False)
    value = _raw(text, frame_cap)
    _closed(value, {"jsonrpc", "id", key} | ({"method"} if method else set()))
    if type(value["jsonrpc"]) is not str or value["jsonrpc"] != "2.0":
        _fail("jsonrpc", "wrong JSON-RPC version")
    _wire_id(value["id"])
    if method and (type(value["method"]) is not str or value["method"] != method):
        _fail("method", "wrong method identity")
    return value


def decode_preview_request(text: str) -> dict[str, Any]:
    value = _envelope(text, "params", MAX_PREVIEW_FRAME_BYTES, MAX_PREVIEW_BYTES, "group.preview_join_by_link")
    validate_wire("GroupPreviewJoinByLinkParams", value["params"])
    return value


def decode_profile_request(text: str) -> dict[str, Any]:
    value = _envelope(text, "params", MAX_PREVIEW_FRAME_BYTES, MAX_PREVIEW_BYTES, "group.join_by_link")
    validate_wire("GroupJoinByLinkProfileParams", value["params"])
    return value


def decode_preview_response(text: str) -> dict[str, Any]:
    value = _envelope(text, "result", MAX_PREVIEW_FRAME_BYTES, MAX_PREVIEW_BYTES)
    validate_wire("GroupPreviewJoinByLinkResult", value["result"])
    return value


def decode_profile_response(text: str) -> dict[str, Any]:
    value = _envelope(text, "result", MAX_PREVIEW_FRAME_BYTES, MAX_PREVIEW_BYTES)
    validate_wire("GroupJoinByLinkProfileResult", value["result"])
    return value


def validate_refusal_response(value: Any) -> GroupJoinRefusalResponse:
    return _typed(GroupJoinRefusalResponse, value)


def decode_refusal_response(text: str) -> GroupJoinRefusalResponse:
    return validate_refusal_response(_envelope(text, "error", MAX_REFUSAL_FRAME_BYTES, MAX_REFUSAL_ERROR_BYTES))


def match_refusal_error(value: Any) -> GroupJoinRefusalError | None:
    """Fixed-message raw/dict/typed syntax only, never actual settled refusal."""
    try:
        return decode_refusal_error(value) if type(value) is str else validate_refusal_error(value)
    except (DecodeError, ValueError, TypeError, AttributeError, RecursionError):
        return None


def match_refusal_response(value: Any) -> GroupJoinRefusalResponse | None:
    try:
        return decode_refusal_response(value) if type(value) is str else validate_refusal_response(value)
    except (DecodeError, ValueError, TypeError, AttributeError, RecursionError):
        return None


def preview_request_admission(text: str) -> tuple[Any, bool] | None:
    """Recognize the genuine new method before generic dictionary admission.

    This grants no attempt ownership or raw-ID collision settlement authority.
    Native wrappers compose their separate original-ID checks before delegation.
    """
    fields = raw_members(text)
    if fields is None:
        return None
    decoder = json.JSONDecoder()
    methods = [decoder.decode(raw) for key, raw in fields if key == "method"]
    if "group.preview_join_by_link" not in methods:
        return None
    ids = [decoder.decode(raw) for key, raw in fields if key == "id"]
    rid = ids[-1] if ids else None
    try:
        decode_preview_request(text)
        return rid, True
    except (DecodeError, ValueError, RecursionError):
        return rid, False


def declarations_supported(initialize_api: str, plugin_api: str, capabilities: dict[str, Any], methods: Any) -> bool:
    """Declarations only; retain actual original handler/run/handshake identities."""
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
        return all(n <= 18446744073709551615 for n in parts) and parts[0] == 1 and parts[1] >= 10
    return (version(initialize_api) and version(plugin_api)
            and type(capabilities) is dict
            and isinstance(methods, (list, tuple, set, frozenset, dict))
            and all(capabilities.get(key) is True for key in ("chat.get", "group.join_by_link", "group.join_by_link.preview"))
            and all(name in methods for name in ("chats.get", "group.join_by_link", "group.preview_join_by_link")))
