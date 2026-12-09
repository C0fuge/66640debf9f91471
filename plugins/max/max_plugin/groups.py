"""MAX-native chat observations and bounded group projections."""
from __future__ import annotations

import hashlib
import hmac
import re
from dataclasses import dataclass
from urllib.parse import urlsplit

from contact_hub_sdk import InvalidParams, PluginError, types as T

from . import mapping, profiles

PERMISSIONS = {
    "invite_users": ("ONLY_ADMIN_CAN_ADD_MEMBER", True),
    "pin_messages": ("ALL_CAN_PIN_MESSAGE", False),
    "change_info": ("ONLY_OWNER_CAN_CHANGE_ICON_TITLE", True),
}
ACTIVE = {"ACTIVE", "HIDDEN"}
UNSAFE_TEXT = re.compile(r"[\x00-\x1f\x7f-\x9f\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]")


def safe_text(value, *, blank=True):
    return isinstance(value, str) and (blank or bool(value.strip())) and len(value.encode()) <= 32768 and not UNSAFE_TEXT.search(value)


@dataclass(frozen=True)
class CreateContact:
    user_id: int
    label: str
    revision: int
    flags: int
    deleted: bool | None


def creation_contact(row, user_id):
    observed = profiles.as_contact(row, user_id)
    if (observed.is_contact is not True or observed.is_bot is not False or observed.is_deleted is True
            or not safe_text(observed.display_name, blank=False) or observed.display_name == str(user_id)):
        return None
    return CreateContact(user_id, observed.display_name, row["updateTime"], row["flags"], observed.is_deleted)


def creation_members(row, me, user_id):
    chat_id, chat = chat_fields(row)
    count = row.get("participantsCount", 2)
    return (chat_id < 0 and chat.type == "CHAT" and chat.owner == me and chat.status in ACTIVE
            and me != user_id and set(chat.participants) == {me, user_id}
            and type(count) is int and count == 2)


def chat_fields(row):
    from .adapter import response_id
    from pymax.types.domain.chat import Chat

    if not isinstance(row, dict):
        raise PluginError("MAX returned an incomplete chat")
    ident = response_id(row.get("id"))
    response_id(row.get("owner"))
    participants = row.get("participants")
    if not isinstance(participants, dict):
        raise PluginError("MAX did not return chat participants")
    for key, mark in participants.items():
        response_id(key)
        if type(mark) is not int or mark < 0:
            raise PluginError("MAX returned an invalid participant read mark")
    return ident, Chat.model_validate(row)


def role(chat, me):
    admin = chat.admin_participants.get(me)
    if chat.owner == me:
        return "owner", 0
    if isinstance(admin, dict) and type(admin.get("permissions")) is int:
        return "admin", admin["permissions"]
    return "member", 0


def rights(chat, me):
    actor, flags = role(chat, me)
    member = chat.status in ACTIVE and me in chat.participants
    restrictions = chat.restrictions
    options = chat.options if isinstance(chat.options, dict) else {}
    exact = type(restrictions) is int
    owner = actor == "owner"
    change = member and exact and (owner or bool(flags & 8) or chat.type == "CHAT"
                                  and options.get("ONLY_OWNER_CAN_CHANGE_ICON_TITLE") is False)
    return {
        "title": change and not restrictions & 4,
        "about": change and not restrictions & 6,
        "permissions": member and owner and chat.type == "CHAT",
        "link": member and (owner or bool(flags & 128) and bool(flags & 2)),
        "leave": member and exact and not restrictions & 8 and not owner,
        "invite": member and (owner or bool(flags & 2) or chat.type == "CHAT"
                              and options.get("ONLY_ADMIN_CAN_ADD_MEMBER") is False),
    }


@dataclass(frozen=True)
class LeaveObservation:
    chat_id: int
    native_kind: str
    title: str
    member_id: int
    owner_id: int
    status: str
    restrictions: int
    role: tuple[str, int]

    @property
    def kind(self):
        return "basicGroup" if self.native_kind == "CHAT" else "broadcast"


def leave_observation(row, me):
    chat_id, chat = chat_fields(row)
    if chat_id >= 0 or chat.type not in {"CHAT", "CHANNEL"} or not rights(chat, me)["leave"]:
        return None
    if not safe_text(chat.title, blank=False):
        return None
    return LeaveObservation(chat_id, chat.type, chat.title, me, chat.owner, chat.status, chat.restrictions, role(chat, me))


def permissions(chat):
    options = chat.options if isinstance(chat.options, dict) else {}
    if not all(type(options.get(name)) is bool for name, _ in PERMISSIONS.values()):
        return None
    return {key: options[name] != inverse for key, (name, inverse) in PERMISSIONS.items()}


def project(row, me, *, invite=False):
    _, chat = chat_fields(row)
    conv = mapping.conversation(chat, me)
    if chat.type == "DIALOG":
        conv.is_self_chat = chat.id == 0
        return conv
    kind = "basicGroup" if chat.type == "CHAT" else "broadcast"
    rights_map = rights(chat, me)
    if conv.about is None:
        conv.about = ""
    conv.ext = {"max": {"group_metadata": {"kind": kind, "can_edit_title": rights_map["title"],
                                           "can_edit_about": rights_map["about"]}}}
    if invite:
        link = None
        if rights_map["link"]:
            try:
                link = private_link(chat.link)
            except PluginError:
                pass
        conv.ext["max"]["group_invite_link"] = {"kind": kind, "link": link,
                                                "can_reuse": link is not None, "can_rotate": link is not None}
    conv.permissions = permissions(chat) if chat.type == "CHAT" else None
    if conv.permissions is not None:
        conv.ext["max"]["group_permissions"] = {"kind": kind, "can_set": rights_map["permissions"]}
    return conv


def join_link(value):
    if not re.fullmatch(r"https://max\.ru/(?:join/)?[A-Za-z0-9_-]{1,2048}", value):
        raise InvalidParams("Enter a MAX group or channel link", field="link")
    path = urlsplit(value).path.lstrip("/")
    return path if path.startswith("join/") else value


def reviewed_join_link(value):
    try:
        return private_link(value)[len("https://max.ru/"):]
    except PluginError:
        raise InvalidParams("Enter the exact private MAX invite link", field="link") from None


@dataclass(frozen=True)
class JoinObservation:
    chat_id: int
    native_kind: str
    title: str
    about: str
    owner_id: int
    member: bool
    requested_at: int

    @property
    def kind(self):
        return "basicGroup" if self.native_kind == "CHAT" else "broadcast"


def join_observation(row, me):
    chat_id, chat = chat_fields(row)
    about = chat.description or ""
    request = row.get("joinRequestTime", 0)
    if (chat_id == 0 or chat.type not in {"CHAT", "CHANNEL"} or not safe_text(chat.title, blank=False)
            or not safe_text(about) or type(request) is not int or request < 0):
        raise PluginError("MAX did not confirm an ordinary private invitation")
    return JoinObservation(chat_id, chat.type, chat.title, about, chat.owner,
                           me in chat.participants and chat.status in ACTIVE, request)


def private_link(value):
    if isinstance(value, str) and re.fullmatch(r"https://max\.ru/join/[A-Za-z0-9_-]{1,2048}", value):
        return value
    raise PluginError("MAX did not return a valid private invite link")


def page_cursor(key, scope, marker):
    value = str(marker)
    digest = hmac.new(key, f"{scope}:{value}".encode(), hashlib.sha256).hexdigest()
    return f"max-members-v1:{value}:{digest}"


def decode_cursor(key, scope, cursor):
    from .adapter import response_id

    if cursor is None:
        return 0
    if not re.fullmatch(r"max-members-v1:-?[0-9]{1,19}:[0-9a-f]{64}", cursor):
        raise InvalidParams("Invalid MAX member cursor", field="cursor")
    _, value, _ = cursor.split(":")
    try:
        marker = response_id(value)
    except PluginError:
        raise InvalidParams("Invalid MAX member cursor", field="cursor") from None
    if not marker or not hmac.compare_digest(page_cursor(key, scope, marker), cursor):
        raise InvalidParams("MAX member cursor belongs to another request", field="cursor")
    return marker


def member_rows(payload, chat, limit, filter):
    from .adapter import response_id

    rows = payload.get("members")
    if not isinstance(rows, list) or len(rows) > limit:
        raise PluginError("MAX did not return a bounded member list")
    seen = set()
    members = []
    for row in rows:
        contact = row.get("contact") if isinstance(row, dict) else None
        if not isinstance(contact, dict):
            raise PluginError("MAX returned an incomplete member record")
        ident = response_id(contact.get("id"))
        if ident <= 0 or ident in seen:
            raise PluginError("MAX returned a conflicting member identity")
        seen.add(ident)
        person = profiles.as_contact(contact, ident)
        if filter == "JOIN_REQUEST":
            members.append(T.JoinRequest(user=person))
            continue
        label, _ = role(chat, ident)
        if filter == "ADMIN" and label == "member":
            # This exact native page is filtered by ADMIN.
            label = "admin"
        if filter == "BLOCKED_MEMBER":
            label = "banned"
        members.append(T.Member(user=person, role=label))
    return members
