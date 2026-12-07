"""Strict fresh CONTACT_INFO projection, without cached/custom-name fallback."""
from dataclasses import dataclass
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
                     phone=str(phone) if phone else None, is_contact=membership(row))


@dataclass(frozen=True)
class OwnFields:
    revision: int
    first_name: str
    last_name: str | None
    bio: str | None

    def review_fields(self) -> dict[str, str]:
        return {"first_name": self.first_name, "last_name": self.last_name or "", "bio": self.bio or ""}


def own_fields(row: dict, profile: T.Profile) -> OwnFields | None:
    """Project only a complete original name/bio observation, never fill missing fields."""
    original = next(name for name in row["names"] if name.get("type") == "ONEME")
    if "lastName" not in original or "description" not in row:
        return None
    return OwnFields(row["updateTime"], profile.first_name, profile.last_name, profile.bio)


def membership(row: dict) -> bool | None:
    # First-party contact flag FLAG_IS_ADDED (512). Omitted flags are unknown.
    flags = row.get("flags")
    if flags is None:
        return None
    if type(flags) is not int or not -(2**31) <= flags < 2**31:
        raise PluginError("MAX returned invalid contact flags")
    return bool(flags & 512)


def as_contact(row: dict, expected: int) -> T.Contact:
    profile = project(row, expected)
    return T.Contact(id=profile.user_id, display_name=profile.display_name,
                     first_name=profile.first_name, last_name=profile.last_name,
                     bio=profile.bio, phone=profile.phone, is_contact=profile.is_contact,
                     is_bot=bool(row["flags"] & 2) if profile.is_contact is not None else None,
                     is_deleted=row["accountStatus"] == 2 if type(row.get("accountStatus")) is int
                     and row["accountStatus"] in {0, 1, 2} else None)


PRIVACY_VALUE = {"ALL": "everybody", "CONTACTS": "contacts", "NOBODY": "nobody"}
_ALL = ("everybody", "contacts", "nobody")
PRIVACY = {
    "find_by_phone": ("SEARCH_BY_PHONE", "Find me by phone number", _ALL[:2]),
    "incoming_calls": ("INCOMING_CALL", "Call me", _ALL),
    "chat_invites": ("CHATS_INVITE", "Invite me to chats", _ALL),
    "phone_number": ("PHONE_NUMBER_PRIVACY", "See my phone number", _ALL),
}


def privacy_rule(key, value):
    _, label, choices = PRIVACY[key]
    return T.PrivacyRule(key=key, label=label, value=value, choices=list(choices))
