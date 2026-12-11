"""Optional reviewed channel-comment syntax on original SDK frames."""

from __future__ import annotations

import json
from typing import Any

from .group_join import raw_members
from .wire import DecodeError


def _id(value: Any, path: str) -> None:
    try:
        if isinstance(value, str) and 0 < len(value.encode("utf-8")) <= 256:
            return
    except UnicodeEncodeError:
        pass
    raise DecodeError(path, "expected a bounded nonempty ID")


def validate_wire(name: str, value: dict[str, Any], path: str = "") -> None:
    def sub(field: str) -> str:
        return f"{path}.{field}" if path else field

    if name == "CommentReview":
        if not isinstance(value, dict) or set(value) != {"thread_chat_id", "root_message_id"}:
            raise DecodeError(path, "expected exact discussion and root IDs")
        _id(value["thread_chat_id"], sub("thread_chat_id"))
        _id(value["root_message_id"], sub("root_message_id"))
    elif name == "MessagesSendParams" and "comment_review" in value:
        validate_wire("CommentReview", value["comment_review"], sub("comment_review"))
        _id(value.get("comment_to"), sub("comment_to"))
    elif name == "RepliesListResult" and "thread_root_message_id" in value:
        _id(value["thread_root_message_id"], sub("thread_root_message_id"))
        _id(value.get("thread_chat_id"), sub("thread_chat_id"))


def _unique(fields: list[tuple[str, str]] | None, path: str) -> dict[str, str]:
    if fields is None or len(dict(fields)) != len(fields):
        raise DecodeError(path, "expected an object with unique members")
    return dict(fields)


def request_admission(text: str) -> tuple[Any, bool] | None:
    """Check ancestors of a reviewed send; return None for an ordinary request."""
    fields = raw_members(text)
    if not fields or not any(k == "method" and json.loads(v) == "messages.send" for k, v in fields):
        return None
    if not any(k == "params" and any(n == "comment_review" for n, _ in raw_members(v) or [])
               for k, v in fields):
        return None
    rid = next((json.loads(v) for k, v in reversed(fields) if k == "id"), None)
    try:
        frame = _unique(fields, "")
        if "result" in frame or "error" in frame:
            raise DecodeError("", "ambiguous original comment request")
        params = _unique(raw_members(frame["params"]), "params")
        _unique(raw_members(params["comment_review"]), "comment_review")
        validate_wire("MessagesSendParams", json.loads(frame["params"]))
    except (ValueError, RecursionError):
        return rid, False
    return rid, True
