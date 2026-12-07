"""API1.12 reviewed own-profile syntax only; no original authority or settlement."""
from __future__ import annotations

import dataclasses
import json
import re
from typing import Any

from .wire import DecodeError
from .group_join import _closed, _fail, _text, _wire_id, _raw as _legacy_raw, raw_members

MAX_BYTES = 131072
MAX_FRAME_BYTES = MAX_BYTES + 4096
MAX_ERROR_BYTES = 4096
MAX_ERROR_FRAME_BYTES = 8192
MAX_TEXT_BYTES = 32768
METADATA_NAMESPACES = ("telegram", "max")


def _metadata_entries(profile: Any) -> list[tuple[str, dict[str, Any]]]:
    ext = profile.get("ext") if isinstance(profile, dict) else None
    if not isinstance(ext, dict):
        return []
    return [(name, source) for name in METADATA_NAMESPACES
            if isinstance(source := ext.get(name), dict) and "profile_update" in source]


def _raw(text: str, cap: int) -> Any:
    value = _legacy_raw(text, cap)
    def scalars(item):
        if isinstance(item, str):
            try: item.encode("utf-8")
            except UnicodeEncodeError: _fail("", "invalid Unicode scalar")
        elif isinstance(item, dict):
            for k, v in item.items(): scalars(k); scalars(v)
        elif isinstance(item, list):
            for v in item: scalars(v)
    scalars(value)
    return value


def canonical_user_id(value: Any) -> bool:
    return (type(value) is str and len(value) <= 19
            and re.fullmatch(r"[1-9][0-9]*", value, re.ASCII) is not None
            and int(value) <= 9223372036854775807)


def _proof(value: Any) -> bool:
    return type(value) is str and re.fullmatch(r"[0-9a-f]{64}", value, re.ASCII) is not None


def _text_value(value: Any, path: str, *, units: int | None = None, first: bool = False) -> None:
    _text(value, path, MAX_TEXT_BYTES, blank=not first, safe=False)
    if "\0" in value or units is not None and len(value.encode("utf-16-le")) // 2 > units:
        _fail(path, "unsupported own-profile text")


def validate_wire(name: str, value: Any, path: str = "") -> None:
    """Strict validation before generic optional/null and integer coercion."""
    sub = lambda k: f"{path}.{k}" if path else k
    if name == "ProfileUpdateFields":
        _closed(value, {"first_name", "last_name", "bio"}, path)
        for k in value:
            _text_value(value[k], sub(k), first=k == "first_name")
    elif name in {"ProfileUpdateReview", "ProfileUpdateAck", "ProfileUpdateDetail"}:
        keys = {"proof_id", "read_id"}
        if name != "ProfileUpdateReview": keys |= {"version"}
        if name == "ProfileUpdateDetail": keys |= {"phase", "retry_safe"}
        _closed(value, keys, path)
        if not _proof(value["proof_id"]): _fail(sub("proof_id"), "invalid original proof syntax")
        _wire_id(value["read_id"])
        if name != "ProfileUpdateReview" and (type(value["version"]) is not int or value["version"] != 1):
            _fail(sub("version"), "unsupported profile update version")
        if name == "ProfileUpdateDetail" and (value["retry_safe"] is not False or type(value["phase"]) is not str or value["phase"] not in {"before_remote", "server_refused"}):
            _fail(path, "invalid profile refusal detail")
    elif name in {"ProfileUpdateReadParams", "ProfileUpdateProfileParams"}:
        required = {"account_id"} | ({"review"} if name == "ProfileUpdateProfileParams" else set())
        optional = {"first_name", "last_name", "bio"} if name == "ProfileUpdateProfileParams" else set()
        if not isinstance(value, dict) or not required <= set(value) or set(value) - required - optional:
            _fail(path, "unexpected/missing reviewed profile fields")
        _text(value["account_id"], sub("account_id"), 256, safe=False)
        if not value["account_id"] or "\0" in value["account_id"]: _fail(path, "invalid account ID")
        if optional:
            validate_wire("ProfileUpdateReview", value["review"], sub("review"))
            if not set(value) & optional: _fail(path, "at least one changed field required")
            for k in optional & set(value):
                _text_value(value[k], sub(k), units=70 if k == "bio" else 64, first=k == "first_name")
    elif name == "ProfileUpdateMetadata":
        _closed(value, {"version", "can_edit", "proof_id", "read_id", "fields"}, path)
        if type(value["version"]) is not int or value["version"] != 1 or type(value["can_edit"]) is not bool:
            _fail(path, "invalid profile metadata version/flag")
        if value["can_edit"]:
            validate_wire("ProfileUpdateReview", {k: value[k] for k in ("proof_id", "read_id")}, path)
            validate_wire("ProfileUpdateFields", value["fields"], sub("fields"))
        elif any(value[k] is not None for k in ("proof_id", "read_id", "fields")):
            _fail(path, "incoherent unavailable profile metadata")
    elif name == "ProfileUpdateCapabilityParams":
        _closed(value, {"review_profile", "fields"}, path)
        if (type(value["review_profile"]) is not int or value["review_profile"] != 1
                or type(value["fields"]) is not list or value["fields"] != ["first_name", "last_name", "bio"]):
            _fail(path, "unsupported own edit declaration")
    elif name == "ProfileUpdateProfileResult":
        from .types import Profile
        from .wire import from_wire, to_wire
        _closed(value, {"profile", "profile_update"}, path)
        validate_wire("ProfileUpdateAck", value["profile_update"], sub("profile_update"))
        if not isinstance(value["profile"], dict): _fail(sub("profile"), "expected original profile object")
        profile = from_wire(Profile, to_wire(value["profile"]), sub("profile"))
        if not canonical_user_id(profile.user_id): _fail(path, "invalid own user ID")
        if _metadata_entries(value["profile"]):
            _fail(path, "final result cannot issue edit proof")
    else:
        raise TypeError("unknown reviewed profile contract")


def decode_json(cls: type, text: str) -> Any:
    from .wire import from_wire
    if not getattr(cls, "__wire_profile_update__", False): raise TypeError("only profile update contracts accepted")
    return from_wire(cls, _raw(text, MAX_ERROR_BYTES if cls.__name__ == "ProfileUpdateDetail" else MAX_BYTES))


def _envelope(text: str, key: str, method: str | None = None, *, error: bool = False) -> dict[str, Any]:
    cap, body_cap = (MAX_ERROR_FRAME_BYTES, MAX_ERROR_BYTES) if error else (MAX_FRAME_BYTES, MAX_BYTES)
    value = _raw(text, cap)
    _closed(value, {"jsonrpc", "id", key} | ({"method"} if method else set()))
    if value["jsonrpc"] != "2.0" or method is not None and value["method"] != method:
        _fail("", "invalid original profile envelope")
    _wire_id(value["id"])
    bodies = [v for k, v in raw_members(text) or [] if k == key]
    if len(bodies) != 1 or len(bodies[0].encode()) > body_cap: _fail(key, "missing/oversized original body")
    return value


def decode_profile_request(text: str) -> dict[str, Any]:
    value = _envelope(text, "params", "profile.update")
    validate_wire("ProfileUpdateProfileParams", value["params"])
    return value


def decode_read_request(text: str) -> dict[str, Any]:
    value = _envelope(text, "params", "profile.get")
    validate_wire("ProfileUpdateReadParams", value["params"])
    return value


def decode_profile_result(text: str) -> Any:
    from .types import ProfileUpdateProfileResult
    return decode_json(ProfileUpdateProfileResult, text)


def decode_profile_response(text: str) -> dict[str, Any]:
    value = _envelope(text, "result")
    validate_wire("ProfileUpdateProfileResult", value["result"])
    return value


def metadata_present(text: str) -> bool:
    """Deny-only selector across all original ancestors before collapse."""
    def walk(raw, path):
        return any(k == path[0] and (len(path) == 1 or walk(v, path[1:])) for k, v in raw_members(raw) or [])
    return any(walk(text, ("profile", "ext", name, "profile_update")) for name in METADATA_NAMESPACES)


def decode_read_result_metadata(text: str) -> Any:
    from .types import Profile, ProfileUpdateMetadata
    from .wire import from_wire
    if not metadata_present(text): return None
    value = _raw(text, MAX_BYTES)
    entries = _metadata_entries(value["profile"])
    if len(entries) != 1: _fail("profile_update", "missing or ambiguous original profile metadata")
    metadata = from_wire(ProfileUpdateMetadata, entries[0][1]["profile_update"])
    profile = from_wire(Profile, value["profile"])
    if metadata.can_edit:
        if not canonical_user_id(profile.user_id): _fail("user_id", "invalid original self ID")
        for k in ("first_name", "last_name", "bio"):
            if getattr(profile, k) is not None and getattr(profile, k) != getattr(metadata.fields, k):
                _fail(k, "ordinary profile contradicts complete edit fields")
    return metadata


def decode_read_response_metadata(text: str, expected_read_id: int) -> Any:
    value = _envelope(text, "result")
    _wire_id(expected_read_id)
    if value["id"] != expected_read_id: _fail("id", "wrong original read ID")
    result = next(raw for k, raw in raw_members(text) if k == "result")
    metadata = decode_read_result_metadata(result)
    if metadata is not None and metadata.can_edit and metadata.read_id != expected_read_id:
        _fail("read_id", "metadata tuple differs from original read")
    return metadata


def decode_matching_profile_response(text: str, final_id: int, review: Any, expected_user_id: str) -> dict[str, Any]:
    value = decode_profile_response(text)
    _wire_id(final_id)
    review = dataclasses.asdict(review) if dataclasses.is_dataclass(review) else review
    validate_wire("ProfileUpdateReview", review)
    if (value["id"] != final_id or not canonical_user_id(expected_user_id)
            or value["result"]["profile"]["user_id"] != expected_user_id
            or any(value["result"]["profile_update"][k] != v for k, v in review.items())):
        _fail("", "original final tuple or self mismatch")
    return value


def profile_request_admission(text: str) -> tuple[Any, bool] | None:
    """Inspect ALL original method/params members before collapse; deny-only selector."""
    fields = raw_members(text)
    if fields is None or not any(k == "method" and json.loads(v) == "profile.update" for k, v in fields): return None
    if not any(k == "params" and any(n == "review" for n, _ in raw_members(v) or []) for k, v in fields): return None
    ids = [json.loads(v) for k, v in fields if k == "id"]
    rid = ids[-1] if ids else None
    try:
        decode_profile_request(text)
        return rid, True
    except (DecodeError, ValueError, RecursionError):
        return rid, False


def normalize_result(value: Any, *, profile: bool, final: bool = False, read_id: int | None = None, review: Any = None) -> Any:
    """Normalize declared metadata nulls BEFORE generic dictionary omission."""
    from .clear_history import _raw_result_value
    from .types import ProfileUpdateProfileResult, ProfileUpdateMetadata
    from .wire import from_wire, to_wire
    raw = _raw_result_value(value)
    if profile:
        validate_wire("ProfileUpdateProfileResult", raw)
        result = from_wire(ProfileUpdateProfileResult, to_wire(raw))
        original = dataclasses.asdict(review) if dataclasses.is_dataclass(review) else review
        validate_wire("ProfileUpdateReview", original)
        if any(raw["profile_update"][k] != v for k, v in original.items()):
            _fail("profile_update", "original tuple mismatch")
        return result
    if final and isinstance(raw, dict) and "profile_update" in raw:
        from .types import ProfileUpdateAck
        return {**raw, "profile_update": from_wire(ProfileUpdateAck, raw["profile_update"])}
    if isinstance(raw, dict):
        p = raw.get("profile")
        entries = _metadata_entries(p)
        if len(entries) > 1: _fail("profile_update", "ambiguous original profile metadata")
        if entries:
            name, source = entries[0]
            metadata = from_wire(ProfileUpdateMetadata, source["profile_update"])
            # Validate agreement on raw fields before generic Profile conversion.
            normalized = {**raw, "profile": {**p, "ext": {**p["ext"], name: {**source, "profile_update": metadata}}}}
            decode_read_result_metadata(json.dumps(to_wire(normalized), ensure_ascii=False, allow_nan=False))
            if metadata.can_edit:
                _wire_id(read_id)
                if metadata.read_id != read_id: _fail("read_id", "metadata read ID mismatch")
            return normalized
    return value


def declarations_supported(initialize_api: str, plugin_api: str, capabilities: dict[str, Any], methods: Any) -> bool:
    def version(value):
        if type(value) is not str: return False
        m = re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:[-+].*)?", value)
        if not m: return False
        parts = [int(m[n]) for n in (1, 2, 3)]
        return all(n <= 18446744073709551615 for n in parts) and parts[0] == 1 and parts[1] >= 12
    try:
        if not (version(initialize_api) and version(plugin_api) and type(capabilities) is dict
                and capabilities.get("profile") is True and isinstance(methods, (list, tuple, set, frozenset, dict))
                and all(m in methods for m in ("profile.get", "profile.update"))): return False
        validate_wire("ProfileUpdateCapabilityParams", capabilities.get("profile.edit"))
        return True
    except (DecodeError, ValueError, TypeError): return False


def decode_matching_refusal_response(text: str, final_id: int, review: Any) -> dict[str, Any]:
    from .errors import NUMERIC_CODES
    value = _envelope(text, "error", error=True)
    _wire_id(final_id)
    review = dataclasses.asdict(review) if dataclasses.is_dataclass(review) else review
    validate_wire("ProfileUpdateReview", review)
    error = value["error"]; _closed(error, {"code", "message", "data"})
    data = error["data"]; _closed(data, {"code", "profile_update"})
    detail = data["profile_update"]; validate_wire("ProfileUpdateDetail", detail)
    code = data["code"]
    if (type(code) is not str or code not in NUMERIC_CODES or type(error["code"]) is not int
            or error["code"] != NUMERIC_CODES[code] or type(error["message"]) is not str
            or value["id"] != final_id or any(detail[k] != v for k, v in review.items())
            or detail["phase"] == "server_refused" and code != "INVALID_PARAMS"):
        _fail("", "profile error tuple/code mismatch")
    return value
