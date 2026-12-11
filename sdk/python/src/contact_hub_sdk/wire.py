"""Wire conventions (spec section 8): DTO <-> JSON value conversion and timestamps.

- ``from_wire(cls, value)`` builds a dataclass from a JSON object: unknown fields are
  ignored, ``null`` is the same as absent, unknown enum strings stay plain ``str``,
  timestamps accept any RFC 3339 date-time. Declared semantic-null fields retain null.
  Closed preview params/results reject unknown fields and enum literals.
- ``to_wire(obj)`` turns dataclasses, enums, datetimes, lists and dicts into JSON values:
  ``None`` is omitted except declared annotated fields, absent arrays stay absent (``[]`` is
  kept), non-nullable defaults (``"edited": false``) are written, timestamps are UTC with
  exactly three fractional digits and ``Z``. Annotated None is explicit null.
"""

from __future__ import annotations

import dataclasses
import re
import types as _pytypes
import typing
from datetime import UTC, datetime, timedelta, timezone
from enum import Enum
from functools import cache
from typing import Any, TypeVar, Union

__all__ = ["DecodeError", "format_timestamp", "from_wire", "parse_timestamp", "to_wire"]

T = TypeVar("T")

_TS = re.compile(
    r"^(\d{4})-(\d{2})-(\d{2})[Tt](\d{2}):(\d{2}):(\d{2})(?:\.(\d+))?([Zz]|[+-]\d{2}:\d{2})$"
)


class DecodeError(ValueError):
    """A JSON value does not fit the expected type. ``field`` is a dotted path."""

    def __init__(self, field: str, message: str):
        super().__init__(f"{field or '<root>'}: {message}")
        self.field = field
        self.reason = message


def parse_timestamp(s: str) -> datetime:
    """Any RFC 3339 date-time -> aware UTC datetime, truncated to milliseconds."""
    m = _TS.match(s)
    if not m:
        raise ValueError(f"not an RFC 3339 date-time: {s!r}")
    y, mo, d, h, mi, sec, frac, off = m.groups()
    ms = int((frac or "0")[:3].ljust(3, "0"))
    second = int(sec)
    if second == 60:  # leap second: clamp to the last representable instant
        second, ms = 59, 999
    if off in ("Z", "z"):
        tz: timezone = UTC
    else:
        sign = 1 if off[0] == "+" else -1
        tz = timezone(sign * timedelta(hours=int(off[1:3]), minutes=int(off[4:6])))
    dt = datetime(int(y), int(mo), int(d), int(h), int(mi), second, ms * 1000, tzinfo=tz)
    return dt.astimezone(UTC)


def format_timestamp(dt: datetime) -> str:
    """``2026-10-19T14:03:27.512Z``. A naive datetime is taken to be UTC."""
    dt = dt.replace(tzinfo=UTC) if dt.tzinfo is None else dt.astimezone(UTC)
    return dt.strftime("%Y-%m-%dT%H:%M:%S") + f".{dt.microsecond // 1000:03d}Z"


# --- encoding ---------------------------------------------------------------------


def _folder_payload(value: Any, schema: type | None) -> Any:
    """Normalize only the three declared Folder positions before a lossy encode.

    Outer unknown fields keep ordinary wire policy. Already untyped/pre-encoded
    absent nulls cannot be recovered; typed/from_wire-known-type values can.
    """
    # Local import keeps primitive wire helpers independent during module loading.
    from . import types as T

    if schema in (T.FoldersListResult, T.FoldersSyncedEvent):
        key, many = "folders", True
    elif schema is T.FoldersCreateResult:
        key, many = "folder", False
    else:
        return value
    raw = value.get(key) if isinstance(value, dict) else getattr(value, key, None)
    if raw is None:
        return value

    def folder(item: Any) -> Any:
        return from_wire(T.Folder, item) if isinstance(item, dict) else item

    normalized = [folder(item) for item in raw] if many and isinstance(raw, list) else folder(raw)
    if isinstance(value, dict):
        return {**value, key: normalized}
    if dataclasses.is_dataclass(value) and not isinstance(value, type):
        return dataclasses.replace(value, **{key: normalized})
    return value


def _method_result_payload(value: Any, schema: type | None) -> Any:
    """Normalize declared semantic nulls before encoding an actual method result."""
    from . import types as T

    if schema is T.RepliesListResult and isinstance(value, dict):
        # A declared root must be checked before generic dictionaries omit None.
        from .comments import validate_wire
        validate_wire("RepliesListResult", value)

    if schema in (T.MembersPreviewInviteResult, T.MembersPreviewBanResult,
                  T.MembersPreviewAdminResult, T.JoinRequestsPreviewAnswerResult,
                  T.GroupPreviewPhotoResult, T.SourcesGroupPhotoResult, T.GroupPreviewCreateResult, T.GroupPreviewJoinByLinkResult):
        if isinstance(value, dict):
            return from_wire(schema, value)
        if not isinstance(value, schema):
            method = {T.MembersPreviewInviteResult: "members.preview_invite",
                      T.MembersPreviewBanResult: "members.preview_ban",
                      T.MembersPreviewAdminResult: "members.preview_admin",
                      T.JoinRequestsPreviewAnswerResult: "join_requests.preview_answer",
                      T.GroupPreviewCreateResult: "group.preview_create",
                      T.GroupPreviewJoinByLinkResult: "group.preview_join_by_link",
                      T.GroupPreviewPhotoResult: "group.preview_photo",
                      T.SourcesGroupPhotoResult: "sources.group_photo"}[schema]
            raise DecodeError("", f"expected {method} result")
        return value
    return _folder_payload(value, schema)


@cache
def _required_preview_hints(cls: type) -> dict[str, Any]:
    # Avoid resolving arbitrary annotations on pre-existing DTOs/user dataclasses.
    names = ('SignOutReview', 'SignOutAck', 'SignOutCleanup', 'SignOutSelf', 'SignOutReadParams', 'SignOutProfileParams', 'SignOutPreviewResult', 'SignOutCapabilityParams', 'SignOutProfileResult', 'SignOutSecretsDeleteParams', 'AccountPreviewSignOutParams', 'AccountPreviewSignOutResult', "FolderRulesReview", "FolderRulesAck", "FolderRulesReadParams", "ReferenceCounts", "EditableRules", "EditableFolder", "RuleChanges", "FolderRulesProfileParams", "FolderRulesPreviewResult", "FolderRulesCapabilityParams", "FolderRulesProfileResult", "FoldersPreviewRulesParams", "FoldersPreviewRulesResult", "MembersPreviewAdminResult", "JoinRequestsPreviewAnswerResult", "SourcesGroupPhotoResult", "GroupPreviewCreateResult", "GroupPreviewJoinByLinkResult", "ClearHistoryMetadata", "ClearHistoryProfileParams", "ClearHistoryReadParams", "ProfileUpdateFields", "ProfileUpdateReview", "ProfileUpdateAck", "ProfileUpdateReadParams", "ProfileUpdateProfileParams", "ProfileUpdateMetadata", "ProfileUpdateProfileResult", "ProfileUpdateCapabilityParams", "ProfileUpdateDetail", "ChatLeaveReview", "ChatLeaveAck", "ChatLeaveReadParams", "ChatLeaveProfileParams", "ChatLeaveMetadata", "ChatLeaveProfileResult", "ChatLeaveCapabilityParams", "ChatsPreviewPinnedOrderParams", "ChatsPreviewPinnedOrderResult", "PinnedOrderReview", "PinnedOrderAck", "PinnedOrderReadParams", "PinnedOrderProfileParams", "PinnedItem", "PinnedOrderPreviewResult", "PinnedOrderCapabilityParams", "PinnedOrderProfileResult")
    fields = [f for f in dataclasses.fields(cls) if any(name in str(f.type) for name in names)]
    if not fields:
        return {}
    hints = _hints(cls)
    return {f.name: hints[f.name] for f in fields}


def _required_preview_payload(value: Any, annotation: Any) -> Any:
    """Normalize only declared preview/source positions inside typed wrappers/containers.

    Never infer a DTO from dictionary keys; ordinary DTO/null policy is unchanged.
    """
    from . import types as T

    if annotation in (T.SignOutReview, T.SignOutAck, T.SignOutCleanup, T.SignOutSelf, T.SignOutReadParams, T.SignOutProfileParams, T.SignOutPreviewResult, T.SignOutCapabilityParams, T.SignOutProfileResult, T.SignOutSecretsDeleteParams, T.AccountPreviewSignOutParams, T.AccountPreviewSignOutResult, T.FolderRulesReview, T.FolderRulesAck, T.FolderRulesReadParams, T.ReferenceCounts, T.EditableRules, T.EditableFolder, T.RuleChanges, T.FolderRulesProfileParams, T.FolderRulesPreviewResult, T.FolderRulesCapabilityParams, T.FolderRulesProfileResult, T.FoldersPreviewRulesParams, T.FoldersPreviewRulesResult, T.MembersPreviewAdminResult, T.JoinRequestsPreviewAnswerResult, T.SourcesGroupPhotoResult, T.GroupPreviewCreateResult, T.GroupPreviewJoinByLinkResult, T.ClearHistoryMetadata, T.ClearHistoryProfileParams, T.ClearHistoryReadParams, T.ProfileUpdateFields, T.ProfileUpdateReview, T.ProfileUpdateAck, T.ProfileUpdateReadParams, T.ProfileUpdateProfileParams, T.ProfileUpdateMetadata, T.ProfileUpdateProfileResult, T.ProfileUpdateCapabilityParams, T.ProfileUpdateDetail, T.ChatLeaveReview, T.ChatLeaveAck, T.ChatLeaveReadParams, T.ChatLeaveProfileParams, T.ChatLeaveMetadata, T.ChatLeaveProfileResult, T.ChatLeaveCapabilityParams, T.PinnedOrderReview, T.PinnedOrderAck, T.PinnedOrderReadParams, T.PinnedOrderProfileParams, T.PinnedItem, T.PinnedOrderPreviewResult, T.PinnedOrderCapabilityParams, T.PinnedOrderProfileResult):
        return from_wire(annotation, value) if isinstance(value, dict) else value
    origin = typing.get_origin(annotation)
    args = typing.get_args(annotation)
    if origin is Union or origin is _pytypes.UnionType:
        alts = [arg for arg in args if arg is not type(None)]
        if len(alts) == 1:
            return _required_preview_payload(value, alts[0])
    if origin is list and isinstance(value, list):
        return [_required_preview_payload(item, args[0]) for item in value]
    if origin is dict and isinstance(value, dict):
        return {key: _required_preview_payload(item, args[1]) for key, item in value.items()}
    return value


class _WireObject(dict):
    """An encoded object retaining only declared semantic-null field identities.

    This metadata is not a JSON member. Keeping it on the exact nested object makes
    a second encoding safe without guessing DTOs from dictionary key names.
    """

    def __init__(self, values: dict[str, Any], null_fields: frozenset[str]):
        super().__init__(values)
        self.null_fields = null_fields


def to_wire(v: Any) -> Any:
    """Convert a value (dataclass, enum, datetime, list, dict, scalar) to a JSON value."""
    if v is None or isinstance(v, (bool, int, float)) and not isinstance(v, Enum):
        return v
    if isinstance(v, Enum):
        return v.value
    if isinstance(v, str):
        return str(v)
    if isinstance(v, datetime):
        return format_timestamp(v)
    if dataclasses.is_dataclass(v) and not isinstance(v, type):
        # A caller may encode a typed wrapper containing raw Folder dictionaries
        # before returning it. Normalize that known position before any nested
        # generic dictionary can erase the declared null semantics.
        v = _folder_payload(v, type(v))
        out = {}
        null_fields = frozenset(f.name for f in dataclasses.fields(v) if f.metadata.get("wire_null"))
        for f in dataclasses.fields(v):
            x = getattr(v, f.name)
            if x is None and f.name not in null_fields:
                continue
            out[f.name] = to_wire(_required_preview_payload(x, _required_preview_hints(type(v)).get(f.name)))
        if getattr(type(v), "__wire_strict__", False):
            from_wire(type(v), out)
        elif getattr(type(v), "__wire_comments__", False):
            from .comments import validate_wire
            validate_wire(type(v).__name__, out)
        return _WireObject(out, null_fields) if null_fields else out
    if isinstance(v, dict):
        null_fields = v.null_fields if isinstance(v, _WireObject) else frozenset()
        out = {str(k): to_wire(x) for k, x in v.items() if x is not None or k in null_fields}
        return _WireObject(out, null_fields) if null_fields else out
    if isinstance(v, (list, tuple)):
        return [to_wire(x) for x in v]
    raise TypeError(f"cannot put {type(v).__name__} on the wire")


# --- decoding ---------------------------------------------------------------------


@cache
def _hints(cls: type) -> dict[str, Any]:
    return typing.get_type_hints(cls)


@cache
def _required(cls: type) -> frozenset[str]:
    return frozenset(
        f.name
        for f in dataclasses.fields(cls)
        if f.default is dataclasses.MISSING and f.default_factory is dataclasses.MISSING
    )


def from_wire(cls: type[T], value: Any, path: str = "") -> T:
    """Build dataclass ``cls`` from a JSON object. Raises :class:`DecodeError`."""
    if not isinstance(value, dict):
        raise DecodeError(path, "expected an object")
    if getattr(cls, "__wire_group_photo__", False):
        from .group_photo import validate_wire
        validate_wire(cls.__name__, value, path)
    if getattr(cls, "__wire_group_create__", False):
        from .group_create import validate_wire
        validate_wire(cls.__name__, value, path)
    if getattr(cls, "__wire_group_join__", False):
        from .group_join import validate_wire
        validate_wire(cls.__name__, value, path)
    if getattr(cls, "__wire_clear_history__", False):
        from .clear_history import validate_wire
        validate_wire(cls.__name__, value, path)
    if getattr(cls, "__wire_sign_out__", False):
        from .sign_out import validate_wire
        validate_wire(cls.__name__, value, path)
    if getattr(cls, "__wire_folder_rules__", False):
        from .folder_rules import validate_wire
        validate_wire(cls.__name__, value, path)
    if getattr(cls, "__wire_pinned_order__", False):
        from .pinned_order import validate_wire
        validate_wire(cls.__name__, value, path)
    if getattr(cls, "__wire_chat_leave__", False):
        from .chat_leave import validate_wire
        validate_wire(cls.__name__, value, path)
    if getattr(cls, "__wire_profile_update__", False):
        from .profile_update import validate_wire
        validate_wire(cls.__name__, value, path)
    if getattr(cls, "__wire_comments__", False):
        from .comments import validate_wire
        validate_wire(cls.__name__, value, path)
    hints = _hints(cls)
    required = _required(cls)
    if getattr(cls, "__wire_strict__", False):
        known = {f.name for f in dataclasses.fields(cls)}
        for name in value:
            if name not in known:
                sub = f"{path}.{name}" if path else str(name)
                raise DecodeError(sub, "unknown field")
    kwargs: dict[str, Any] = {}
    for f in dataclasses.fields(cls):  # type: ignore[arg-type]
        raw = value.get(f.name)
        sub = f"{path}.{f.name}" if path else f.name
        if raw is None:  # absent and null are the same except declared annotated fields
            if f.metadata.get("wire_null") and f.name in value:
                kwargs[f.name] = None
                continue
            if f.name in required:
                raise DecodeError(sub, "required")
            continue
        kwargs[f.name] = _decode(hints[f.name], raw, sub)
    return cls(**kwargs)


def _decode(tp: Any, raw: Any, path: str) -> Any:
    origin = typing.get_origin(tp)
    if origin is typing.Literal:
        if not any(type(raw) is type(v) and raw == v for v in typing.get_args(tp)):
            raise DecodeError(path, "unknown literal")
        return raw
    if origin is Union or origin is _pytypes.UnionType:
        alts = [a for a in typing.get_args(tp) if a is not type(None)]
        enums = [a for a in alts if isinstance(a, type) and issubclass(a, Enum)]
        if enums:
            if not isinstance(raw, str):
                raise DecodeError(path, "expected a string")
            for e in enums:
                try:
                    return e(raw)
                except ValueError:
                    pass
            return raw  # unknown enum value: keep it verbatim (spec 18)
        if len(alts) == 1:
            return _decode(alts[0], raw, path)
        for a in alts:  # scalar unions such as int | str
            try:
                return _decode(a, raw, path)
            except DecodeError:
                continue
        raise DecodeError(path, f"expected {tp}")
    if tp is Any:
        return raw
    if origin is list:
        if not isinstance(raw, list):
            raise DecodeError(path, "expected an array")
        (it,) = typing.get_args(tp)
        return [_decode(it, x, f"{path}[{i}]") for i, x in enumerate(raw)]
    if origin is dict:
        if not isinstance(raw, dict):
            raise DecodeError(path, "expected an object")
        _, vt = typing.get_args(tp)
        return {k: _decode(vt, x, f"{path}.{k}") for k, x in raw.items() if x is not None}
    if tp is datetime:
        if not isinstance(raw, str):
            raise DecodeError(path, "expected a timestamp string")
        try:
            return parse_timestamp(raw)
        except ValueError as e:
            raise DecodeError(path, str(e)) from None
    if tp is bool:
        if not isinstance(raw, bool):
            raise DecodeError(path, "expected a boolean")
        return raw
    if tp is int:
        if isinstance(raw, bool) or not isinstance(raw, int):
            if isinstance(raw, float) and raw.is_integer():
                return int(raw)
            raise DecodeError(path, "expected an integer")
        return raw
    if tp is float:
        if isinstance(raw, bool) or not isinstance(raw, (int, float)):
            raise DecodeError(path, "expected a number")
        return raw
    if tp is str:
        if not isinstance(raw, str):
            raise DecodeError(path, "expected a string")
        return raw
    if isinstance(tp, type) and issubclass(tp, Enum):
        return _decode(tp | str, raw, path)
    if dataclasses.is_dataclass(tp):
        return from_wire(tp, raw, path)  # type: ignore[arg-type]
    raise TypeError(f"unsupported annotation {tp!r} at {path}")
