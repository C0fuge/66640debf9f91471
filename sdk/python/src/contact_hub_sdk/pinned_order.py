"""API1.14 original pinned order syntax/correlation; values grant no authority."""
from __future__ import annotations

import dataclasses
import json
from typing import Any
from collections.abc import Mapping
from .wire import DecodeError
from .group_join import _closed, _fail, _text, _wire_id, raw_members
from .profile_update import _raw
from .clear_history import canonical_chat_id
from .chat_leave import _proof

MAX_BYTES = 131072
MAX_FRAME_BYTES = MAX_BYTES + 4096
MAX_TEXT_BYTES = 32768
MAX_ITEMS = 64
KINDS = ["user", "bot", "savedMessages", "basicGroup", "supergroup", "broadcast"]


def _order(ids: Any, path: str) -> None:
    if (type(ids) is not list or not 2 <= len(ids) <= MAX_ITEMS
            or not all(canonical_chat_id(v) for v in ids) or len(set(ids)) != len(ids)):
        _fail(path, "invalid complete pinned order syntax")
    # Original changed full permutation/ownership is checked by Native/Host.


def validate_wire(name: str, value: Any, path: str = "") -> None:
    sub = lambda k: f"{path}.{k}" if path else k
    if name in {"PinnedOrderReview", "PinnedOrderAck"}:
        _closed(value, {"proof_id", "read_id"} | ({"version"} if name == "PinnedOrderAck" else set()), path)
        if not _proof(value["proof_id"]): _fail(sub("proof_id"), "invalid original pinned order proof")
        _wire_id(value["read_id"])
        if name == "PinnedOrderAck" and (type(value["version"]) is not int or value["version"] != 1):
            _fail(path, "unsupported pinned order version")
    elif name in {"PinnedOrderReadParams", "PinnedOrderProfileParams"}:
        _closed(value, {"account_id", "folder_id"} | ({"chat_ids", "review"} if name == "PinnedOrderProfileParams" else set()), path)
        _text(value["account_id"], sub("account_id"), 256, safe=False)
        if not value["account_id"] or "\0" in value["account_id"]: _fail(path, "invalid pinned order account")
        if value["folder_id"] is not None: _fail(sub("folder_id"), "only explicit main-list null is supported")
        if name == "PinnedOrderProfileParams":
            _order(value["chat_ids"], sub("chat_ids"))
            validate_wire("PinnedOrderReview", value["review"], sub("review"))
    elif name == "PinnedItem":
        _closed(value, {"chat_id", "label", "kind"}, path)
        if not canonical_chat_id(value["chat_id"]): _fail(sub("chat_id"), "invalid marked peer ID")
        _text(value["label"], sub("label"), MAX_TEXT_BYTES, blank=False)
        if type(value["kind"]) is not str or value["kind"] not in KINDS: _fail(sub("kind"), "unsupported pinned item kind")
    elif name == "PinnedOrderPreviewResult":
        _closed(value, {"version", "can_reorder", "items", "proof_id", "read_id"}, path)
        if type(value["version"]) is not int or value["version"] != 1 or type(value["can_reorder"]) is not bool:
            _fail(path, "invalid pinned order version/flag")
        if type(value["items"]) is not list: _fail(sub("items"), "expected complete roster")
        if len(value["items"]) > MAX_ITEMS: _fail(sub("items"), "roster exceeds item cap")
        for item in value["items"]: validate_wire("PinnedItem", item, sub("items"))
        if value["can_reorder"]:
            _order([v["chat_id"] for v in value["items"]], sub("items"))
            validate_wire("PinnedOrderReview", {k:value[k] for k in ("proof_id", "read_id")}, path)
        elif value["items"] or value["proof_id"] is not None or value["read_id"] is not None:
            _fail(path, "incoherent unavailable pinned roster")
        if len(json.dumps(value, ensure_ascii=False, separators=(",", ":"), allow_nan=False).encode()) > MAX_BYTES:
            _fail(path, "pinned roster exceeds byte cap")
    elif name == "PinnedOrderCapabilityParams":
        _closed(value, {"review_profile", "folder", "force"}, path)
        if type(value["review_profile"]) is not int or value["review_profile"] != 1 or value["folder"] != "inbox" or value["force"] is not False:
            _fail(path, "unsupported pinned order declaration")
    elif name == "PinnedOrderProfileResult":
        _closed(value, {"pinned_order"}, path)
        validate_wire("PinnedOrderAck", value["pinned_order"], sub("pinned_order"))
    else:
        raise TypeError("unknown pinned order contract")


def decode_json(cls: type, text: str) -> Any:
    from .wire import from_wire
    if not getattr(cls, "__wire_pinned_order__", False): raise TypeError("only pinned order contracts accepted")
    return from_wire(cls, _raw(text, MAX_BYTES))


def _envelope(text: str, key: str, method: str | None = None) -> dict[str, Any]:
    value = _raw(text, MAX_FRAME_BYTES)
    _closed(value, {"jsonrpc", "id", key} | ({"method"} if method else set()))
    if value["jsonrpc"] != "2.0" or method is not None and value["method"] != method: _fail("", "invalid original pinned order envelope")
    _wire_id(value["id"])
    bodies = [v for k,v in raw_members(text) or [] if k == key]
    if len(bodies) != 1 or len(bodies[0].encode()) > MAX_BYTES: _fail(key, "missing/oversized original pinned order body")
    return value


def decode_profile_request(text: str) -> dict[str, Any]:
    value = _envelope(text, "params", "chats.reorder_pinned")
    validate_wire("PinnedOrderProfileParams", value["params"])
    return value


def decode_read_request(text: str) -> dict[str, Any]:
    value = _envelope(text, "params", "chats.preview_pinned_order")
    validate_wire("PinnedOrderReadParams", value["params"])
    return value


def decode_profile_result(text: str) -> Any:
    from .types import PinnedOrderProfileResult
    return decode_json(PinnedOrderProfileResult, text)


def decode_profile_response(text: str) -> dict[str, Any]:
    value = _envelope(text, "result")
    validate_wire("PinnedOrderProfileResult", value["result"])
    return value


def decode_matching_profile_response(text: str, final_id: int, review: Any) -> dict[str, Any]:
    value = decode_profile_response(text)
    _wire_id(final_id)
    review = dataclasses.asdict(review) if dataclasses.is_dataclass(review) else review
    validate_wire("PinnedOrderReview", review)
    if value["id"] != final_id or any(value["result"]["pinned_order"][k] != v for k,v in review.items()):
        _fail("", "original pinned order final tuple mismatch")
    return value


def decode_read_response(text: str, read_id: int) -> Any:
    from .types import PinnedOrderPreviewResult
    from .wire import from_wire
    value = _envelope(text, "result")
    _wire_id(read_id)
    result = from_wire(PinnedOrderPreviewResult, value["result"])
    if value["id"] != read_id or result.can_reorder and result.read_id != read_id:
        _fail("read_id", "original pinned order read ID mismatch")
    return result


def request_admission(text: str) -> tuple[Any, bool] | None:
    """Deny-only across every original method/params member before map collapse."""
    fields = raw_members(text)
    if fields is None: return None
    read = any(k == "method" and json.loads(v) == "chats.preview_pinned_order" for k,v in fields)
    final = any(k == "method" and json.loads(v) == "chats.reorder_pinned" for k,v in fields)
    reviewed = any(k == "params" and any(n == "review" for n,_ in raw_members(v) or []) for k,v in fields)
    if not read and not (final and reviewed): return None
    ids = [json.loads(v) for k,v in fields if k == "id"]
    rid = ids[-1] if ids else None
    try:
        (decode_read_request if read else decode_profile_request)(text)
        return rid, True
    except (DecodeError, ValueError, RecursionError):
        return rid, False


def _result_value(value: Any) -> Any:
    # Inspect original mapping entries before dictionary projection can erase
    # duplicates (including custom Mapping/dict result serializers).
    if dataclasses.is_dataclass(value) and not isinstance(value, type):
        return {f.name:_result_value(getattr(value, f.name)) for f in dataclasses.fields(value)}
    if isinstance(value, Mapping):
        out = {}
        for key, item in value.items():
            if type(key) is not str or key in out: _fail("", "duplicate/nonstring original result member")
            out[key] = _result_value(item)
        return out
    if isinstance(value, list): return [_result_value(item) for item in value]
    return value


def normalize_result(value: Any, *, preview: bool, profile: bool = False, read_id: int | None = None, review: Any = None) -> Any:
    """Validate before broad Empty projection/null omission in both actual SDK paths."""
    from .types import PinnedOrderProfileResult, PinnedOrderPreviewResult, PinnedOrderAck
    from .wire import from_wire
    if not preview and not profile:
        fields = ((f.name, None) for f in dataclasses.fields(value)) if dataclasses.is_dataclass(value) and not isinstance(value, type) else value.items() if isinstance(value, Mapping) else ()
        if not any(key == "pinned_order" for key, _ in fields): return value
    raw = _result_value(value)
    if preview:
        result = from_wire(PinnedOrderPreviewResult, raw)
        _wire_id(read_id)
        if result.can_reorder:
            if result.read_id != read_id: _fail("read_id", "original pinned order read ID mismatch")
        return result
    if profile:
        result = from_wire(PinnedOrderProfileResult, raw)
        original = dataclasses.asdict(review) if dataclasses.is_dataclass(review) else review
        validate_wire("PinnedOrderReview", original)
        if any(raw["pinned_order"][k] != v for k,v in original.items()): _fail("pinned_order", "original tuple mismatch")
        return result
    if isinstance(raw, dict) and raw.get("pinned_order") is not None:
        return {**raw, "pinned_order":from_wire(PinnedOrderAck,raw["pinned_order"])}
    return value


def declarations_supported(initialize_api: str, plugin_api: str, capabilities: dict, methods: Any) -> bool:
    import re
    def version(value):
        if type(value) is not str: return False
        m = re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:[-+].*)?", value)
        if not m: return False
        parts = [int(m[n]) for n in (1,2,3)]
        return all(n <= 18446744073709551615 for n in parts) and parts[0] == 1 and parts[1] >= 14
    try:
        if not (version(initialize_api) and version(plugin_api) and type(capabilities) is dict
                and capabilities.get("chat.reorder_pinned.preview") is True
                and isinstance(methods,(list,tuple,set,frozenset,dict))
                and all(m in methods for m in ("chats.preview_pinned_order","chats.reorder_pinned"))): return False
        validate_wire("PinnedOrderCapabilityParams", capabilities.get("chat.reorder_pinned"))
        return True
    except (DecodeError, ValueError, TypeError): return False
