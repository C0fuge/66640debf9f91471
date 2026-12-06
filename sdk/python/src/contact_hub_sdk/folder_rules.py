"""API1.15 original folder rules syntax/correlation; values grant no authority."""
from __future__ import annotations

import dataclasses
import json
from typing import Any
from collections.abc import Mapping
from .wire import DecodeError
from .group_join import _closed, _fail, _text, _wire_id, raw_members
from .profile_update import _raw
from .chat_leave import _proof

MAX_BYTES = 131072
MAX_FRAME_BYTES = MAX_BYTES + 4096
MAX_TEXT_BYTES = 4096
KINDS = ["contacts", "non_contacts", "groups", "channels", "bots"]
FIELDS = ["include_kinds", "exclude_muted", "exclude_read", "exclude_archived"]


def canonical_folder_id(value: Any) -> bool:
    return (type(value) is str and 0 < len(value) <= 10 and value.isascii()
            and value.isdigit() and value[0] != "0" and 2 <= int(value) <= 2147483647)


def _kinds(value: Any, path: str) -> None:
    if (type(value) is not list or len(value) > 5
            or any(type(v) is not str or v not in KINDS for v in value)
            or value != [v for v in KINDS if v in value]):
        _fail(path, "invalid canonical folder categories")


def supported_expression(rules: dict, counts: dict) -> bool:
    """Local guard from original read-only reference sizes, never cache membership."""
    validate_wire("EditableRules", rules)
    validate_wire("ReferenceCounts", counts)
    return ((bool(rules["include_kinds"]) or counts["included"] + counts["pinned"] > 0)
            and not (len(rules["include_kinds"]) == 5 and not rules["exclude_muted"]
                     and not rules["exclude_read"] and rules["exclude_archived"]
                     and counts == {"included":0,"pinned":0,"excluded":0}))


def validate_wire(name: str, value: Any, path: str = "") -> None:
    sub = lambda k: f"{path}.{k}" if path else k
    if name in {"FolderRulesReview", "FolderRulesAck"}:
        _closed(value, {"proof_id", "read_id"} | ({"version"} if name == "FolderRulesAck" else set()), path)
        if not _proof(value["proof_id"]): _fail(sub("proof_id"), "invalid original folder rules proof")
        _wire_id(value["read_id"])
        if name == "FolderRulesAck" and (type(value["version"]) is not int or value["version"] != 1):
            _fail(path, "unsupported folder rules version")
    elif name in {"FolderRulesReadParams", "FolderRulesProfileParams"}:
        _closed(value, {"account_id", "folder_id"} | ({"rules", "review"} if name == "FolderRulesProfileParams" else set()), path)
        _text(value["account_id"], sub("account_id"), 256, safe=False)
        if not value["account_id"] or "\0" in value["account_id"]: _fail(path, "invalid folder rules account")
        if not canonical_folder_id(value["folder_id"]): _fail(sub("folder_id"), "invalid supported folder selector")
        if name == "FolderRulesProfileParams":
            validate_wire("RuleChanges", value["rules"], sub("rules"))
            validate_wire("FolderRulesReview", value["review"], sub("review"))
    elif name == "ReferenceCounts":
        _closed(value, {"included", "pinned", "excluded"}, path)
        if any(type(n) is not int or not 0 <= n <= 4096 for n in value.values()):
            _fail(path, "invalid original reference counts")
    elif name in {"EditableRules", "RuleChanges"}:
        if name == "EditableRules": _closed(value, set(FIELDS), path)
        elif type(value) is not dict or not 1 <= len(value) <= 4 or set(value) - set(FIELDS):
            _fail(path, "invalid changed-only rule fields")
        if "include_kinds" in value: _kinds(value["include_kinds"], sub("include_kinds"))
        if any(type(v) is not bool for k,v in value.items() if k != "include_kinds"):
            _fail(path, "expected literal exclusion booleans")
        # Original differences and proposed full-expression validity belong to Native/Host.
    elif name == "EditableFolder":
        _closed(value, {"folder_id", "title", "rules", "reference_counts"}, path)
        if not canonical_folder_id(value["folder_id"]): _fail(sub("folder_id"), "invalid supported folder selector")
        _text(value["title"], sub("title"), MAX_TEXT_BYTES, blank=False)
        validate_wire("EditableRules", value["rules"], sub("rules"))
        validate_wire("ReferenceCounts", value["reference_counts"], sub("reference_counts"))
        if not supported_expression(value["rules"],value["reference_counts"]):
            _fail(path, "unsupported original rule expression")
    elif name == "FolderRulesPreviewResult":
        _closed(value, {"version", "can_edit", "folder", "proof_id", "read_id"}, path)
        if type(value["version"]) is not int or value["version"] != 1 or type(value["can_edit"]) is not bool:
            _fail(path, "invalid folder rules version/flag")
        if value["can_edit"]:
            validate_wire("EditableFolder",value["folder"],sub("folder"))
            validate_wire("FolderRulesReview", {k:value[k] for k in ("proof_id", "read_id")}, path)
        elif any(value[k] is not None for k in ("folder", "proof_id", "read_id")):
            _fail(path, "incoherent unavailable folder rules")
        if len(json.dumps(value, ensure_ascii=False, separators=(",", ":"), allow_nan=False).encode()) > MAX_BYTES:
            _fail(path, "folder rules result exceeds byte cap")
    elif name == "FolderRulesCapabilityParams":
        _closed(value, {"review_profile", "fields"}, path)
        if (type(value["review_profile"]) is not int or value["review_profile"] != 1
                or type(value["fields"]) is not list or value["fields"] != FIELDS):
            _fail(path, "unsupported folder rules declaration")
    elif name == "FolderRulesProfileResult":
        _closed(value, {"folder_rules"}, path)
        validate_wire("FolderRulesAck", value["folder_rules"], sub("folder_rules"))
    else:
        raise TypeError("unknown folder rules contract")


def decode_json(cls: type, text: str) -> Any:
    from .wire import from_wire
    if not getattr(cls, "__wire_folder_rules__", False): raise TypeError("only folder rules contracts accepted")
    return from_wire(cls, _raw(text, MAX_BYTES))


def _envelope(text: str, key: str, method: str | None = None) -> dict[str, Any]:
    value = _raw(text, MAX_FRAME_BYTES)
    _closed(value, {"jsonrpc", "id", key} | ({"method"} if method else set()))
    if value["jsonrpc"] != "2.0" or method is not None and value["method"] != method: _fail("", "invalid original folder rules envelope")
    _wire_id(value["id"])
    bodies = [v for k,v in raw_members(text) or [] if k == key]
    if len(bodies) != 1 or len(bodies[0].encode()) > MAX_BYTES: _fail(key, "missing/oversized original folder rules body")
    return value


def decode_profile_request(text: str) -> dict[str, Any]:
    value = _envelope(text, "params", "folders.set_rules")
    validate_wire("FolderRulesProfileParams", value["params"])
    return value


def decode_read_request(text: str) -> dict[str, Any]:
    value = _envelope(text, "params", "folders.preview_rules")
    validate_wire("FolderRulesReadParams", value["params"])
    return value


def decode_profile_result(text: str) -> Any:
    from .types import FolderRulesProfileResult
    return decode_json(FolderRulesProfileResult, text)


def decode_profile_response(text: str) -> dict[str, Any]:
    value = _envelope(text, "result")
    validate_wire("FolderRulesProfileResult", value["result"])
    return value


def decode_matching_profile_response(text: str, final_id: int, review: Any) -> dict[str, Any]:
    value = decode_profile_response(text)
    _wire_id(final_id)
    review = dataclasses.asdict(review) if dataclasses.is_dataclass(review) else review
    validate_wire("FolderRulesReview", review)
    if value["id"] != final_id or any(value["result"]["folder_rules"][k] != v for k,v in review.items()):
        _fail("", "original folder rules final tuple mismatch")
    return value


def decode_read_response(text: str, read_id: int) -> Any:
    from .types import FolderRulesPreviewResult
    from .wire import from_wire
    value = _envelope(text, "result")
    _wire_id(read_id)
    result = from_wire(FolderRulesPreviewResult, value["result"])
    if value["id"] != read_id or result.can_edit and result.read_id != read_id:
        _fail("read_id", "original folder rules read ID mismatch")
    return result


def request_admission(text: str) -> tuple[Any, bool] | None:
    """Deny-only across every original method/params member before map collapse."""
    fields = raw_members(text)
    if fields is None: return None
    read = any(k == "method" and json.loads(v) == "folders.preview_rules" for k,v in fields)
    final = any(k == "method" and json.loads(v) == "folders.set_rules" for k,v in fields)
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


def capture_call(method: str, request_id: Any, params: dict) -> dict | None:
    """Detached scalar correlation captured before handler/typed projection awaits."""
    if method not in {"folders.preview_rules", "folders.set_rules"}: return None
    import copy
    return {"preview":method == "folders.preview_rules",
            "profile":method == "folders.set_rules" and "review" in params,
            "read_id":request_id, "review":copy.deepcopy(params.get("review")),
            "folder_id":params.get("folder_id")}


def normalize_result(value: Any, *, preview: bool, profile: bool = False, read_id: int | None = None, review: Any = None, folder_id: str | None = None) -> Any:
    """Validate before broad Empty projection/null omission in both actual SDK paths."""
    from .types import FolderRulesProfileResult, FolderRulesPreviewResult, FolderRulesAck
    from .wire import from_wire
    if not preview and not profile:
        fields = ((f.name, None) for f in dataclasses.fields(value)) if dataclasses.is_dataclass(value) and not isinstance(value, type) else value.items() if isinstance(value, Mapping) else ()
        if not any(key == "folder_rules" for key, _ in fields): return value
    raw = _result_value(value)
    if preview:
        result = from_wire(FolderRulesPreviewResult, raw)
        _wire_id(read_id)
        if result.can_edit:
            if result.read_id != read_id: _fail("read_id", "original folder rules read ID mismatch")
            if result.folder.folder_id != folder_id: _fail("folder_id", "original folder selector mismatch")
        return result
    if profile:
        result = from_wire(FolderRulesProfileResult, raw)
        original = dataclasses.asdict(review) if dataclasses.is_dataclass(review) else review
        validate_wire("FolderRulesReview", original)
        if any(raw["folder_rules"][k] != v for k,v in original.items()): _fail("folder_rules", "original tuple mismatch")
        return result
    if isinstance(raw, dict) and raw.get("folder_rules") is not None:
        return {**raw, "folder_rules":from_wire(FolderRulesAck,raw["folder_rules"])}
    return value


def declarations_supported(initialize_api: str, plugin_api: str, capabilities: dict, methods: Any) -> bool:
    import re
    def version(value):
        if type(value) is not str: return False
        m = re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:[-+].*)?", value)
        if not m: return False
        parts = [int(m[n]) for n in (1,2,3)]
        return all(n <= 18446744073709551615 for n in parts) and parts[0] == 1 and parts[1] >= 15
    try:
        if not (version(initialize_api) and version(plugin_api) and type(capabilities) is dict
                and capabilities.get("folders.rules.preview") is True
                and all(k in capabilities and capabilities[k] is not False and (type(capabilities[k]) is bool or type(capabilities[k]) is dict) for k in ("folders", "folders.matching"))
                and isinstance(methods,(list,tuple,set,frozenset,dict))
                and all(m in methods for m in ("folders.preview_rules","folders.set_rules"))): return False
        validate_wire("FolderRulesCapabilityParams", _result_value(capabilities.get("folders.rules")))
        return True
    except (DecodeError, ValueError, TypeError): return False
