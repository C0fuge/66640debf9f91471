"""Pure API1.8 wire validation. No file IO, service route, permit or upload.

The parent comparison helper requires facts captured by the actual runtime parent.
Passing caller JSON to it cannot establish ownership, correlation or authority.
"""
from __future__ import annotations

import base64
import binascii
import json
import re
import unicodedata
from typing import Any

from .wire import DecodeError

MAX_SOURCE_BYTES = 1048576
MAX_SOURCE_RESULT_BYTES = 1572864
MAX_PREVIEW_RESULT_BYTES = 131072
MAX_BASE64_BYTES = 1398104
_BIDI = frozenset("\u061c\u200e\u200f\u202a\u202b\u202c\u202d\u202e\u2066\u2067\u2068\u2069")


def _fail(path: str, message: str) -> None:
    raise DecodeError(path, message)


def _text(value: Any, path: str, limit: int, *, hex_length: int | None = None) -> None:
    if type(value) is not str:
        _fail(path, "expected a string")
    try:
        size = len(value.encode("utf-8"))
    except UnicodeEncodeError:
        _fail(path, "invalid UTF-8 scalar")
    if not 1 <= size <= limit:
        _fail(path, "outside UTF-8 byte limit")
    if hex_length is not None and re.fullmatch(r"[0-9a-f]{" + str(hex_length) + "}", value) is None:
        _fail(path, "expected exact lowercase hex")


def _int(value: Any, path: str, lower: int, upper: int) -> None:
    if type(value) is not int or not lower <= value <= upper:
        _fail(path, "expected a strict bounded integer")


def _closed(value: Any, fields: set[str], path: str) -> None:
    if not isinstance(value, dict) or set(value) != fields:
        _fail(path, "expected exact required fields")


def validate_wire(name: str, value: Any, path: str = "") -> None:
    """Validate only the named new contract, before generic SDK coercions/defaults."""
    sub = lambda field: f"{path}.{field}" if path else field
    fields = {
        "GroupPhotoSource": {"size", "sha256", "format", "width", "height"},
        "GroupPreviewPhotoParams": {"account_id", "chat_id", "path"},
        "GroupPreviewPhotoResult": {"context", "title", "kind", "current", "operation", "source"},
        "SourcesGroupPhotoParams": {"account_id", "parent_request_id"},
        "SourcesGroupPhotoResult": {"path", "source", "review_context", "bytes_base64", "remaining_ms"},
    }
    _closed(value, fields[name], path)
    for key in ("account_id", "chat_id"):
        if key in value:
            _text(value[key], sub(key), 256)
    if "path" in value:
        _text(value["path"], sub("path"), 4096)
        if "\0" in value["path"]:
            _fail(sub("path"), "NUL is forbidden")
    if name == "GroupPhotoSource":
        _int(value["size"], sub("size"), 1, MAX_SOURCE_BYTES)
        _text(value["sha256"], sub("sha256"), 64, hex_length=64)
        if value["format"] != "png_rgb8_square_v1":
            _fail(sub("format"), "unsupported format")
        for key in ("width", "height"):
            _int(value[key], sub(key), 160, 1024)
        if value["width"] != value["height"]:
            _fail(path, "source must be square")
    if "source" in value:
        validate_wire("GroupPhotoSource", value["source"], sub("source"))
    if name == "SourcesGroupPhotoParams":
        _int(value["parent_request_id"], sub("parent_request_id"), 1, 9223372036854775807)
    if name == "GroupPreviewPhotoResult":
        _text(value["context"], sub("context"), 32, hex_length=32)
        title = value["title"]
        _text(title, sub("title"), 32768)
        if not title.strip() or any(unicodedata.category(c) in {"Cc", "Cs"} or c in _BIDI for c in title):
            _fail(sub("title"), "unsafe or blank title")
        if (value["kind"] != "supergroup" or
                (value["current"], value["operation"]) not in (("present", "replace"), ("absent", "set"))):
            _fail(path, "incoherent kind/current/operation")
    if name == "SourcesGroupPhotoResult":
        _int(value["remaining_ms"], sub("remaining_ms"), 1, 600000)
        context, data = value["review_context"], value["bytes_base64"]
        if (context is None) != (data is None):
            _fail(path, "source nullable fields must have the same phase")
        if context is not None:
            _text(context, sub("review_context"), 32, hex_length=32)
            _text(data, sub("bytes_base64"), MAX_BASE64_BYTES)
            try:
                decoded = base64.b64decode(data, validate=True)
            except (ValueError, binascii.Error):
                _fail(sub("bytes_base64"), "expected canonical padded standard base64")
            if base64.b64encode(decoded).decode("ascii") != data or len(decoded) != value["source"]["size"]:
                _fail(sub("bytes_base64"), "noncanonical base64 or wrong decoded size")
    if name.endswith("Result"):
        limit = MAX_SOURCE_RESULT_BYTES if name == "SourcesGroupPhotoResult" else MAX_PREVIEW_RESULT_BYTES
        if len(json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode("utf-8")) > limit:
            _fail(path, "result exceeds byte cap")


def decode_json(cls: type, text: str) -> Any:
    """Decode a new contract from raw JSON, rejecting duplicates before a dict loses them."""
    from .wire import from_wire
    if not getattr(cls, "__wire_group_photo__", False):
        raise TypeError("only group photo contracts are accepted")
    limit = MAX_SOURCE_RESULT_BYTES if cls.__name__ == "SourcesGroupPhotoResult" else MAX_PREVIEW_RESULT_BYTES
    try:
        size = len(text.encode("utf-8"))
    except UnicodeEncodeError:
        _fail("", "invalid raw UTF-8 scalar")
    if size > limit:
        _fail("", "raw result exceeds byte cap")

    def pairs(items: list[tuple[str, Any]]) -> dict[str, Any]:
        result: dict[str, Any] = {}
        for key, value in items:
            if key in result:
                _fail(key, "duplicate field")
            result[key] = value
        return result

    return from_wire(cls, json.loads(text, object_pairs_hook=pairs))


def validate_parent_result(result: Any, *, parent_method: str, expected_path: str,
                           expected_source: Any, review_context: str | None = None) -> None:
    """Pure comparison only. The runtime must independently prove the actual live parent."""
    from .wire import from_wire, to_wire
    from .types import GroupPhotoSource, SourcesGroupPhotoResult
    raw = to_wire(result) if isinstance(result, SourcesGroupPhotoResult) else result
    from_wire(SourcesGroupPhotoResult, raw)
    source = to_wire(expected_source) if isinstance(expected_source, GroupPhotoSource) else expected_source
    from_wire(GroupPhotoSource, source)
    if raw["path"] != expected_path or raw["source"] != source:
        _fail("", "source differs from original parent")
    if parent_method == "group.preview_photo":
        if review_context is not None or raw["review_context"] is not None or raw["bytes_base64"] is not None:
            _fail("", "preview must be descriptor-only")
    elif parent_method == "group.edit_photo":
        _text(review_context, "review_context", 32, hex_length=32)
        if raw["review_context"] != review_context or raw["bytes_base64"] is None:
            _fail("", "final source must bind the captured context and bytes")
    else:
        _fail("", "unsupported parent method")
