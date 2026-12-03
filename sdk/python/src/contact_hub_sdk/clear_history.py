"""API1.11 clear-history syntax only. No private proof, original owner,
Native eligibility, dispatch, expiry or settlement authority is created here.
"""
from __future__ import annotations

import dataclasses
import json
import re
from collections.abc import Mapping
from typing import Any

from .wire import DecodeError
from .group_join import _closed, _fail, _text, _wire_id, _raw, raw_members

MAX_BYTES = 131072
MAX_FRAME_BYTES = MAX_BYTES + 4096


def canonical_boundary_id(value: Any) -> bool:
    return (type(value) is str and len(value) <= 10
            and re.fullmatch(r"[1-9][0-9]*", value, re.ASCII) is not None
            and int(value) <= 2147483647)


def canonical_chat_id(value: Any) -> bool:
    return (type(value) is str and len(value) <= 20
            and re.fullmatch(r"-?[1-9][0-9]*", value, re.ASCII) is not None
            and -9223372036854775808 <= int(value) <= 9223372036854775807)


def _proof(value: Any) -> bool:
    return type(value) is str and re.fullmatch(r"[0-9a-f]{64}", value, re.ASCII) is not None


def validate_wire(name: str, value: Any, path: str = "") -> None:
    """Validate before frozen generic projection/coercion. Does not mint authority."""
    sub = lambda k: f"{path}.{k}" if path else k
    if name in {"ClearHistoryReview", "ClearHistoryAck"}:
        _closed(value, {"proof_id", "read_id", "boundary_id"} | ({"version"} if name == "ClearHistoryAck" else set()), path)
        if name == "ClearHistoryAck" and (type(value["version"]) is not int or value["version"] != 1):
            _fail(path, "unsupported clear version")
        if not _proof(value["proof_id"]) or not canonical_boundary_id(value["boundary_id"]):
            _fail(path, "invalid original clear tuple")
        _wire_id(value["read_id"])
    elif name in {"ClearHistoryReadParams", "ClearHistoryProfileParams"}:
        _closed(value, {"account_id", "chat_id", "topic_id"} | ({"revoke", "review"} if name == "ClearHistoryProfileParams" else set()), path)
        _text(value["account_id"], sub("account_id"), 256, blank=False, safe=False)
        if not canonical_chat_id(value["chat_id"]) or value["topic_id"] is not None:
            _fail(path, "unsupported original target syntax")
        if name == "ClearHistoryProfileParams":
            if value["revoke"] is not False:
                _fail(path, "expected literal self-only clear")
            validate_wire("ClearHistoryReview", value["review"], sub("review"))
    elif name == "ClearHistoryProfileResult":
        _closed(value, {"clear_history"}, path)
        validate_wire("ClearHistoryAck", value["clear_history"], sub("clear_history"))
    elif name == "ClearHistoryMetadata":
        _closed(value, {"version", "can_clear", "kind", "boundary_id", "peer_label", "proof_id", "read_id"}, path)
        if type(value["version"]) is not int or value["version"] != 1 or type(value["can_clear"]) is not bool:
            _fail(path, "unsupported clear metadata version/boolean")
        if value["can_clear"]:
            if type(value["kind"]) is not str or value["kind"] not in {"dm", "basicGroup"}:
                _fail(path, "unsupported clear kind")
            _text(value["peer_label"], sub("peer_label"), 32768, blank=False)
            validate_wire("ClearHistoryReview", {k:value[k] for k in ("proof_id", "read_id", "boundary_id")}, path)
        elif any(value[k] is not None for k in ("kind", "boundary_id", "peer_label", "proof_id", "read_id")):
            _fail(path, "incoherent unavailable metadata")
    elif name == "ClearHistoryCapabilityParams":
        _closed(value, {"revoke", "review_profile"}, path)
        if value["revoke"] is not False or type(value["review_profile"]) is not int or value["review_profile"] != 1:
            _fail(path, "unsupported clear declaration")
    else:
        raise TypeError("only clear history contracts are accepted")


def decode_json(cls: type, text: str) -> Any:
    from .wire import from_wire
    if not getattr(cls, "__wire_clear_history__", False):
        raise TypeError("only clear history contracts are accepted")
    return from_wire(cls, _raw(text, MAX_BYTES))


def _envelope(text: str, key: str, method: str | None = None) -> dict[str, Any]:
    value = _raw(text, MAX_FRAME_BYTES)
    _closed(value, {"jsonrpc", "id", key} | ({"method"} if method else set()))
    if value["jsonrpc"] != "2.0":
        _fail("jsonrpc", "wrong version")
    _wire_id(value["id"])
    if method and value["method"] != method:
        _fail("method", "wrong original method")
    bodies = [v for k, v in raw_members(text) or [] if k == key]
    if len(bodies) != 1:
        _fail(key, "expected one original body")
    _text(bodies[0], key, MAX_BYTES, safe=False)
    return value


def decode_profile_request(text: str) -> dict[str, Any]:
    value = _envelope(text, "params", "chats.clear_history")
    validate_wire("ClearHistoryProfileParams", value["params"])
    return value


def decode_read_request(text: str) -> dict[str, Any]:
    value = _envelope(text, "params", "chats.get")
    validate_wire("ClearHistoryReadParams", value["params"])
    return value


def decode_profile_result(text: str) -> Any:
    from .types import ClearHistoryProfileResult
    return decode_json(ClearHistoryProfileResult, text)


def decode_profile_response(text: str) -> dict[str, Any]:
    value = _envelope(text, "result")
    validate_wire("ClearHistoryProfileResult", value["result"])
    return value


def decode_read_result_metadata(text: str) -> Any:
    """Present metadata is checked before ext projection. Missing means unsupported.

    Other ext namespaces retain their ordinary broad meanings.
    """
    from .types import ClearHistoryMetadata
    from .wire import from_wire
    current = text
    for key in ("conversation", "ext", "telegram", "clear_history"):
        fields = raw_members(current)
        if fields is None:
            _fail(key, "expected metadata ancestor object")
        values = [raw for name, raw in fields if name == key]
        if not values:
            return None
        if len(values) != 1:
            _fail(key, "duplicate metadata ancestor")
        current = values[0]
        if current.strip() == "null" and key != "clear_history":
            return None
    return from_wire(ClearHistoryMetadata, _raw(current, MAX_BYTES))


def decode_read_response_metadata(text: str, expected_read_id: int) -> Any:
    value = _envelope(text, "result")
    _wire_id(expected_read_id)
    if value["id"] != expected_read_id:
        _fail("id", "wrong original read ID")
    result = next(raw for key, raw in raw_members(text) if key == "result")
    metadata = decode_read_result_metadata(result)
    if metadata is not None and metadata.can_clear and metadata.read_id != expected_read_id:
        _fail("read_id", "metadata read ID mismatch")
    return metadata


def profile_request_admission(text: str) -> tuple[Any, bool] | None:
    """Inspect ALL original params before collapse; no original ownership granted."""
    fields = raw_members(text)
    if fields is None:
        return None
    if not any(k == "method" and json.loads(v) == "chats.clear_history" for k, v in fields):
        return None
    if not any(k == "params" and any(n == "review" for n, _ in raw_members(v) or []) for k, v in fields):
        return None
    ids = [json.loads(v) for k, v in fields if k == "id"]
    rid = ids[-1] if ids else None
    try:
        decode_profile_request(text)
        return rid, True
    except (DecodeError, ValueError, RecursionError):
        return rid, False


def _raw_result_value(value: Any) -> Any:
    """Retain raw fields/nulls without reconstructing container subclasses."""
    if dataclasses.is_dataclass(value) and not isinstance(value, type):
        return {field.name: _raw_result_value(getattr(value, field.name))
                for field in dataclasses.fields(value)}
    if isinstance(value, Mapping):
        return {key: _raw_result_value(item) for key, item in value.items()}
    if isinstance(value, list):
        return [_raw_result_value(item) for item in value]
    if isinstance(value, tuple):
        return tuple(_raw_result_value(item) for item in value)
    return value


def normalize_result(value: Any, *, profile: bool, final: bool = False, read_id: int | None = None) -> Any:
    """Validate an actual handler result before generic dict null omission."""
    from .types import ClearHistoryProfileResult, ClearHistoryMetadata, ClearHistoryAck
    from .wire import from_wire
    raw = _raw_result_value(value)
    if profile:
        return from_wire(ClearHistoryProfileResult, raw)
    if final and isinstance(raw, dict) and raw.get("clear_history") is not None:
        return {**raw, "clear_history": from_wire(ClearHistoryAck, raw["clear_history"])}
    if isinstance(raw, dict):
        conv = raw.get("conversation")
        ext = conv.get("ext") if isinstance(conv, dict) else None
        tg = ext.get("telegram") if isinstance(ext, dict) else None
        if isinstance(tg, dict) and "clear_history" in tg:
            metadata = from_wire(ClearHistoryMetadata, tg["clear_history"])
            if metadata.can_clear and (read_id is None or metadata.read_id != read_id):
                _fail("read_id", "metadata read ID mismatch")
            return {**raw, "conversation": {**conv, "ext": {**ext, "telegram": {**tg, "clear_history": metadata}}}}
    return value


def declarations_supported(initialize_api: str, plugin_api: str, capabilities: dict[str, Any], methods: Any) -> bool:
    """Declarations only; retain actual original handler/run/handshake identities."""
    def version(v):
        if type(v) is not str:
            return False
        m = re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:[-+].*)?", v)
        if not m:
            return False
        try:
            parts = [int(m[n]) for n in (1, 2, 3)]
            return all(n <= 18446744073709551615 for n in parts) and parts[0] == 1 and parts[1] >= 11
        except ValueError:
            return False
    try:
        if not (version(initialize_api) and version(plugin_api) and type(capabilities) is dict
                and capabilities.get("chat.get") is True
                and isinstance(methods, (list, tuple, set, frozenset, dict))
                and all(m in methods for m in ("chats.get", "chats.clear_history"))):
            return False
        validate_wire("ClearHistoryCapabilityParams", capabilities.get("chat.clear"))
        return True
    except (DecodeError, ValueError, TypeError):
        return False


def decode_matching_profile_response(text: str, final_id: int, review: Any) -> dict[str, Any]:
    """Scalar syntax only; original owner/run correlation remains independent."""
    value = decode_profile_response(text)
    _wire_id(final_id)
    raw_review = dataclasses.asdict(review) if dataclasses.is_dataclass(review) else review
    validate_wire("ClearHistoryReview", raw_review)
    if value["id"] != final_id or any(value["result"]["clear_history"][k] != v for k, v in raw_review.items()):
        _fail("clear_history", "original tuple or final ID mismatch")
    return value
