"""Strict fresh CONTACT_INFO projection, without cached/custom-name fallback."""
from typing import Any

from contact_hub_sdk import PluginError, types as T

MAX_NAME_BYTES = 4096
MAX_BIO_BYTES = 16384


def text(value: Any, *, limit: int, required: bool = False) -> str | None:
    if value is None and not required:
        return None
    if (not isinstance(value, str) or len(value) > limit or len(value.encode()) > limit
            or required and not value.strip()):
        raise PluginError("MAX returned invalid profile text")
    return value


def project(row: Any, expected: int) -> T.Profile:
    # Validate the actual raw fields before PyMax's permissive model coercion.
    # First-party CONTACT_INFO's full record requires id/updateTime/names.
    from .adapter import response_id
    if not isinstance(row, dict) or response_id(row.get("id")) != expected:
        raise PluginError("MAX returned a profile for a different user")
    updated = row.get("updateTime")
    names = row.get("names")
    if (type(updated) is not int or not 0 <= updated < 2**63
            or not isinstance(names, list) or not 1 <= len(names) <= 16
            or any(not isinstance(name, dict) for name in names)):
        raise PluginError("MAX did not return a full profile record")
    original = [name for name in names if name.get("type") == "ONEME"]
    if len(original) != 1:
        raise PluginError("MAX did not return one original profile name")
    first = text(original[0].get("firstName"), limit=MAX_NAME_BYTES, required=True)
    last = text(original[0].get("lastName"), limit=MAX_NAME_BYTES)
    phone = row.get("phone")
    if phone is not None and (type(phone) is not int or not 0 <= phone < 2**63):
        raise PluginError("MAX returned an invalid profile phone")
    return T.Profile(user_id=str(expected), display_name=first + (" " + last if last else ""),
                     first_name=first, last_name=last, bio=text(row.get("description"), limit=MAX_BIO_BYTES),
                     phone=str(phone) if phone else None)
