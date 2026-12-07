"""API1.13 reviewed leave syntax only; no original authority or settlement."""
from __future__ import annotations

import dataclasses
import json
import re
from typing import Any
from .wire import DecodeError
from .group_join import _closed, _fail, _text, _wire_id, raw_members
from .profile_update import _raw

MAX_BYTES = 131072
MAX_FRAME_BYTES = MAX_BYTES + 4096
MAX_TEXT_BYTES = 32768
KINDS = ["basicGroup", "supergroup", "broadcast"]


def canonical_chat_id(value: Any) -> bool:
    return (type(value) is str and len(value) <= 20
            and re.fullmatch(r"-[1-9][0-9]*", value, re.ASCII) is not None
            and int(value) >= -9223372036854775808)


def _proof(value: Any) -> bool:
    return type(value) is str and re.fullmatch(r"[0-9a-f]{64}", value, re.ASCII) is not None


def validate_wire(name: str, value: Any, path: str = "") -> None:
    sub = lambda k: f"{path}.{k}" if path else k
    if name in {"ChatLeaveReview", "ChatLeaveAck"}:
        _closed(value, {"proof_id", "read_id"} | ({"version"} if name == "ChatLeaveAck" else set()), path)
        if not _proof(value["proof_id"]): _fail(sub("proof_id"), "invalid original leave proof")
        _wire_id(value["read_id"])
        if name == "ChatLeaveAck" and (type(value["version"]) is not int or value["version"] != 1):
            _fail(path, "unsupported leave version")
    elif name in {"ChatLeaveReadParams", "ChatLeaveProfileParams"}:
        _closed(value, {"account_id", "chat_id"} | ({"delete", "review"} if name == "ChatLeaveProfileParams" else set()), path)
        _text(value["account_id"], sub("account_id"), 256, safe=False)
        if not value["account_id"] or "\0" in value["account_id"] or not canonical_chat_id(value["chat_id"]): _fail(path, "invalid original leave target")
        if name == "ChatLeaveProfileParams":
            if value["delete"] is not False: _fail(sub("delete"), "reviewed leave never deletes history")
            validate_wire("ChatLeaveReview", value["review"], sub("review"))
    elif name == "ChatLeaveMetadata":
        _closed(value, {"version", "can_leave", "kind", "peer_label", "proof_id", "read_id"}, path)
        if type(value["version"]) is not int or value["version"] != 1 or type(value["can_leave"]) is not bool:
            _fail(path, "invalid leave metadata version/flag")
        if value["can_leave"]:
            if type(value["kind"]) is not str or value["kind"] not in KINDS: _fail(sub("kind"), "unsupported leave kind")
            _text(value["peer_label"], sub("peer_label"), MAX_TEXT_BYTES, blank=False)
            validate_wire("ChatLeaveReview", {k:value[k] for k in ("proof_id", "read_id")}, path)
        elif any(value[k] is not None for k in ("kind", "peer_label", "proof_id", "read_id")):
            _fail(path, "incoherent unavailable leave metadata")
    elif name == "ChatLeaveCapabilityParams":
        _closed(value, {"review_profile", "delete", "kinds"}, path)
        profiles = {1: KINDS, 2: ["basicGroup", "broadcast"]}
        profile = value["review_profile"]
        if (type(profile) is not int or profile not in profiles or value["delete"] is not False
                or type(value["kinds"]) is not list or value["kinds"] != profiles[profile]):
            _fail(path, "unsupported leave declaration")
    elif name == "ChatLeaveProfileResult":
        _closed(value, {"chat_leave"}, path)
        validate_wire("ChatLeaveAck", value["chat_leave"], sub("chat_leave"))
    else:
        raise TypeError("unknown reviewed leave contract")


def decode_json(cls: type, text: str) -> Any:
    from .wire import from_wire
    if not getattr(cls, "__wire_chat_leave__", False): raise TypeError("only chat leave contracts accepted")
    return from_wire(cls, _raw(text, MAX_BYTES))


def _envelope(text: str, key: str, method: str | None = None) -> dict[str, Any]:
    value = _raw(text, MAX_FRAME_BYTES)
    _closed(value, {"jsonrpc", "id", key} | ({"method"} if method else set()))
    if value["jsonrpc"] != "2.0" or method is not None and value["method"] != method: _fail("", "invalid original leave envelope")
    _wire_id(value["id"])
    bodies = [v for k,v in raw_members(text) or [] if k == key]
    if len(bodies) != 1 or len(bodies[0].encode()) > MAX_BYTES: _fail(key, "missing/oversized original leave body")
    return value


def decode_profile_request(text: str) -> dict[str, Any]:
    value = _envelope(text, "params", "chats.leave")
    validate_wire("ChatLeaveProfileParams", value["params"])
    return value


def decode_read_request(text: str) -> dict[str, Any]:
    value = _envelope(text, "params", "chats.get")
    validate_wire("ChatLeaveReadParams", value["params"])
    return value


def decode_profile_result(text: str) -> Any:
    from .types import ChatLeaveProfileResult
    return decode_json(ChatLeaveProfileResult, text)


def decode_profile_response(text: str) -> dict[str, Any]:
    value = _envelope(text, "result")
    validate_wire("ChatLeaveProfileResult", value["result"])
    return value


def _metadata_namespaces(text: str) -> list[str]:
    def walk(raw, path):
        return any(k == path[0] and (len(path) == 1 or walk(v,path[1:])) for k,v in raw_members(raw) or [])
    return [namespace for namespace in ("telegram", "max")
            if walk(text, ("conversation", "ext", namespace, "chat_leave"))]


def metadata_present(text: str) -> bool:
    """Deny-only selector across all original ancestors before collapse."""
    return bool(_metadata_namespaces(text))


def decode_read_result_metadata(text: str) -> Any:
    from .types import Conversation, ChatLeaveMetadata
    from .wire import from_wire
    namespaces = _metadata_namespaces(text)
    if not namespaces: return None
    if len(namespaces) != 1: _fail("chat_leave", "ambiguous leave metadata namespace")
    namespace = namespaces[0]
    value = _raw(text, MAX_BYTES)
    current = value
    for key in ("conversation", "ext", namespace, "chat_leave"):
        if not isinstance(current,dict) or key not in current: _fail(key, "invalid leave metadata ancestor")
        current = current[key]
    meta = from_wire(ChatLeaveMetadata, current)
    conversation = from_wire(Conversation, value["conversation"])
    if meta.can_leave and (not canonical_chat_id(conversation.id) or conversation.title != meta.peer_label
                           or namespace == "max" and meta.kind not in ("basicGroup", "broadcast")
                           or conversation.kind != ("channel" if meta.kind == "broadcast" else "group")):
        _fail("conversation", "leave observation contradicts conversation")
    return meta


def decode_read_response_metadata(text: str, expected_read_id: int) -> Any:
    value = _envelope(text,"result")
    _wire_id(expected_read_id)
    if value["id"] != expected_read_id: _fail("id", "wrong original leave read ID")
    body = next(raw for k,raw in raw_members(text) if k == "result")
    meta = decode_read_result_metadata(body)
    if meta is not None and meta.can_leave and meta.read_id != expected_read_id: _fail("read_id", "leave metadata tuple mismatch")
    return meta


def decode_matching_profile_response(text: str, final_id: int, review: Any) -> dict[str, Any]:
    value = decode_profile_response(text)
    _wire_id(final_id)
    review = dataclasses.asdict(review) if dataclasses.is_dataclass(review) else review
    validate_wire("ChatLeaveReview", review)
    if value["id"] != final_id or any(value["result"]["chat_leave"][k] != v for k,v in review.items()):
        _fail("", "original leave final tuple mismatch")
    return value


def profile_request_admission(text: str) -> tuple[Any, bool] | None:
    """All original method/params members inspected; deny-only, no ownership."""
    fields = raw_members(text)
    if fields is None or not any(k == "method" and json.loads(v) == "chats.leave" for k,v in fields): return None
    if not any(k == "params" and any(n == "review" for n,_ in raw_members(v) or []) for k,v in fields): return None
    ids = [json.loads(v) for k,v in fields if k == "id"]
    rid = ids[-1] if ids else None
    try:
        decode_profile_request(text)
        return rid, True
    except (DecodeError,ValueError,RecursionError):
        return rid, False


def normalize_result(value: Any, *, profile: bool, final: bool = False, read_id: int | None = None, review: Any = None) -> Any:
    """Preserve required nulls before dictionary omission; validate original tuple."""
    from .clear_history import _raw_result_value
    from .types import ChatLeaveProfileResult, ChatLeaveMetadata, ChatLeaveAck
    from .wire import from_wire, to_wire
    raw = _raw_result_value(value)
    if profile:
        validate_wire("ChatLeaveProfileResult", raw)
        original = dataclasses.asdict(review) if dataclasses.is_dataclass(review) else review
        validate_wire("ChatLeaveReview", original)
        if any(raw["chat_leave"][k] != v for k,v in original.items()): _fail("chat_leave", "original tuple mismatch")
        return from_wire(ChatLeaveProfileResult, raw)
    # The broad no-review result keeps its optional/null Empty policy. Typed
    # ChatsLeaveResult() expands to a None here; ordinary encoding omits it.
    # The reviewed branch above still requires a concrete exact ACK.
    if final and isinstance(raw,dict) and raw.get("chat_leave") is not None:
        return {**raw, "chat_leave":from_wire(ChatLeaveAck,raw["chat_leave"])}
    if isinstance(raw,dict):
        p = raw.get("conversation"); ext = p.get("ext") if isinstance(p,dict) else None
        namespaces = [namespace for namespace in ("telegram", "max")
                      if isinstance(ext, dict) and isinstance(ext.get(namespace), dict)
                      and "chat_leave" in ext[namespace]]
        if len(namespaces) > 1: _fail("chat_leave", "ambiguous leave metadata namespace")
        if namespaces:
            namespace = namespaces[0]
            sibling_ext = ext[namespace]
            metadata = from_wire(ChatLeaveMetadata,sibling_ext["chat_leave"])
            # chats.get may carry both profiles. Rehydrate only the declared
            # sibling shape: a preceding normalizer's dataclass was deliberately
            # unpacked by _raw_result_value, so its semantic nulls need retaining.
            siblings = {**sibling_ext, "chat_leave": metadata}
            if namespace == "telegram" and "clear_history" in sibling_ext:
                from .types import ClearHistoryMetadata
                clear = from_wire(ClearHistoryMetadata, sibling_ext["clear_history"])
                if clear.can_clear:
                    _wire_id(read_id)
                    if clear.read_id != read_id: _fail("read_id", "clear metadata read ID mismatch")
                siblings["clear_history"] = clear
            normalized = {**raw,"conversation":{**p,"ext":{**ext,namespace:siblings}}}
            decode_read_result_metadata(json.dumps(to_wire(normalized),ensure_ascii=False,allow_nan=False))
            if metadata.can_leave:
                _wire_id(read_id)
                if metadata.read_id != read_id: _fail("read_id", "leave metadata read ID mismatch")
            return normalized
    return value


def declarations_supported(initialize_api: str, plugin_api: str, capabilities: dict[str, Any], methods: Any) -> bool:
    def version(value):
        if type(value) is not str: return False
        m = re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:[-+].*)?",value)
        if not m: return False
        parts = [int(m[n]) for n in (1,2,3)]
        return all(n <= 18446744073709551615 for n in parts) and parts[0] == 1 and parts[1] >= 13
    try:
        if not (version(initialize_api) and version(plugin_api) and type(capabilities) is dict
                and capabilities.get("chat.get") is True and isinstance(methods,(list,tuple,set,frozenset,dict))
                and all(m in methods for m in ("chats.get","chats.leave"))): return False
        validate_wire("ChatLeaveCapabilityParams",capabilities.get("chat.leave"))
        return True
    except (DecodeError,ValueError,TypeError): return False
