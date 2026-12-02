"""Raw JSON spans for the two named photo wire methods; no IO or authority."""
from __future__ import annotations

import json
from typing import Any

from .group_photo import decode_json
from .wire import DecodeError

# The standard decoder validates nested syntax, but never builds nested dicts on
# this first pass. Frame size is bounded by the transport before this is called.
_SCAN = json.JSONDecoder(object_pairs_hook=lambda pairs: None)
_HEADER = json.JSONDecoder()
_WS = " \t\r\n"


def members(text: str) -> list[tuple[str, str]] | None:
    """Preserve every top-level member and its original value bytes/whitespace."""
    pos = 0
    while pos < len(text) and text[pos] in _WS:
        pos += 1
    if pos == len(text) or text[pos] != "{":
        return None
    pos += 1
    fields = []
    while True:
        while pos < len(text) and text[pos] in _WS:
            pos += 1
        if pos < len(text) and text[pos] == "}":
            pos += 1
            break
        key, pos = _HEADER.raw_decode(text, pos)
        if not isinstance(key, str):
            raise ValueError("object key must be a string")
        while pos < len(text) and text[pos] in _WS:
            pos += 1
        if pos == len(text) or text[pos] != ":":
            raise ValueError("missing colon")
        start = pos + 1
        pos = start
        while pos < len(text) and text[pos] in _WS:
            pos += 1
        _, pos = _SCAN.raw_decode(text, pos)
        while pos < len(text) and text[pos] in _WS:
            pos += 1
        fields.append((key, text[start:pos]))
        if pos == len(text) or text[pos] not in ",}":
            raise ValueError("missing object delimiter")
        if text[pos] == "}":
            pos += 1
            break
        pos += 1
        check = pos
        while check < len(text) and text[check] in _WS:
            check += 1
        if check == len(text) or text[check] == "}":
            raise ValueError("missing object member")
    if text[pos:].strip(_WS):
        raise ValueError("trailing JSON data")
    return fields


def photo_body(text: str, pending: dict[Any, str], *, outgoing: bool = False):
    """Select by method/correlation, never by body resemblance. Keep duplicates."""
    fields = members(text)
    if fields is None:
        return None
    methods = [_HEADER.decode(raw) for key, raw in fields if key == "method"]
    ids = [_HEADER.decode(raw) for key, raw in fields if key == "id"]
    method = "sources.group_photo" if outgoing else "group.preview_photo"
    request = method in methods
    # Only a response to an actual live callback has source-result semantics.
    correlated = [rid for rid in ids if type(rid) in (str, int) and pending.get(rid) == "sources.group_photo"]
    if not request and (methods or not correlated):
        return None
    rid = (ids[-1] if ids else None) if request else correlated[0]
    duplicate = len({key for key, _ in fields}) != len(fields)
    body_key = "params" if request else "result"
    raw = next((raw for key, raw in fields if key == body_key), None)
    error = any(key == "error" for key, _ in fields)
    return rid, request, duplicate, raw, error


def validate_body(raw: str | None, *, source: bool, result: bool) -> None:
    from . import types as T
    if raw is None:
        raise DecodeError("", "missing required photo body")
    cls = (T.SourcesGroupPhotoResult if result else T.SourcesGroupPhotoParams) if source else (
        T.GroupPreviewPhotoResult if result else T.GroupPreviewPhotoParams)
    decode_json(cls, raw)
