"""Bounded read-only user cards from the original authenticated client run."""
import json
from contextlib import contextmanager
from datetime import UTC, date, datetime

from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.wire import to_wire
from telethon import functions, types as tl, utils

from .self_identity import fresh_self_peer

from .mapping import identifier, resolve_chat

MAX_READS = 4
MAX_AUXILIARY = 256
MAX_TEXT_BYTES = 32 * 1024
MAX_RESULT_BYTES = 64 * 1024


def live(account, client, work):
    if (not account.running or account.state != "connected" or account.data.get("client") is not client
            or account.data.get("profile_work") is not work):
        raise rpc.Unavailable("This profile read belongs to an unavailable account run.")


@contextmanager
def admission(account, client):
    from .chat_leave import handler_admission
    handler_admission(getattr(account,"plugin",None),account,"profile.get")
    work = account.data.get("profile_work")
    if work is None or work["client"] is not client:
        work = {"client": client, "active": 0}
        account.data["profile_work"] = work
    live(account, client, work)
    if work["active"] >= MAX_READS:
        raise rpc.Unavailable("Too many profile reads are active.")
    work["active"] += 1
    try:
        yield work
    finally:
        work["active"] -= 1


def native_id(value):
    if type(value) is not int or not 0 < value < 2**63:
        raise rpc.Internal("Telegram returned an invalid profile identity.")
    return value


def flag(value):
    if value is not None and type(value) is not bool:
        raise rpc.Internal("Telegram returned an invalid profile flag.")
    # This is a validated whole/non-minimal native constructor, not a sparse DTO.
    return value is True


def text(value):
    if value is not None and (not isinstance(value, str) or len(value.encode()) > MAX_TEXT_BYTES):
        raise rpc.Internal("Telegram returned invalid or excessive profile text.")
    return value


def birthday(value):
    if value is None:
        return None
    if not isinstance(value, tl.Birthday) or type(value.day) is not int or type(value.month) is not int:
        raise rpc.Internal("Telegram returned an invalid profile birthday.")
    year = value.year
    if year is not None and (type(year) is not int or not 1 <= year <= 9999):
        raise rpc.Internal("Telegram returned an invalid profile birthday.")
    try:
        date(year if year is not None else 2000, value.month, value.day)
    except ValueError:
        raise rpc.Internal("Telegram returned an invalid profile birthday.") from None
    return f"{year:04d}-{value.month:02d}-{value.day:02d}" if year is not None else f"--{value.month:02d}-{value.day:02d}"


def instant(value):
    if not isinstance(value, datetime) or value.tzinfo is None or value.utcoffset() is None:
        raise rpc.Internal("Telegram returned an invalid profile presence time.")
    return value.astimezone(UTC)


def status(value):
    if value is None or isinstance(value, tl.UserStatusEmpty):
        return None  # An absent last-seen value does not distinguish hidden/long-ago.
    if isinstance(value, tl.UserStatusOnline):
        return dto.OnlineStatus(state="online", until=instant(value.expires))
    if isinstance(value, tl.UserStatusOffline):
        return dto.OnlineStatus(state="offline", last_seen_at=instant(value.was_online))
    for constructor, state in ((tl.UserStatusRecently, "recently"), (tl.UserStatusLastWeek, "within_week"),
                               (tl.UserStatusLastMonth, "within_month")):
        if isinstance(value, constructor):
            return dto.OnlineStatus(state=state)
    raise rpc.Internal("Telegram returned an unsupported profile presence value.")


def project(result, expected, own):
    if not isinstance(result, tl.users.UserFull) or not isinstance(result.full_user, tl.UserFull):
        raise rpc.Internal("Telegram did not return a full user profile.")
    if (not isinstance(result.users, list) or len(result.users) > MAX_AUXILIARY
            or not isinstance(result.chats, list) or len(result.chats) > MAX_AUXILIARY):
        raise rpc.Internal("Telegram returned an excessive profile envelope.")
    full = result.full_user
    if native_id(full.id) != expected:
        raise rpc.Internal("Telegram returned a profile for a different user.")
    targets = [user for user in result.users if isinstance(user, (tl.User, tl.UserEmpty)) and user.id == expected]
    if len(targets) != 1:
        raise rpc.Internal("Telegram did not return one matching profile identity.")
    user = targets[0]
    if isinstance(user, tl.UserEmpty):
        raise rpc.NotFound("This Telegram user is unavailable.", kind="user")
    native_id(user.id)
    if flag(user.min) or own and not flag(user.is_self):
        raise rpc.Internal("Telegram did not return the requested complete profile identity.")
    first, last = text(user.first_name), text(user.last_name)
    username, phone, about = text(user.username), text(user.phone), text(full.about)
    if type(full.common_chats_count) is not int or not 0 <= full.common_chats_count < 2**31:
        raise rpc.Internal("Telegram returned an invalid common-chat count.")
    profile = dto.Profile(user_id=str(expected), display_name=text(utils.get_display_name(user)),
        first_name=first, last_name=last, username=username, phone=phone, bio=about,
        birthday=birthday(full.birthday), is_blocked=flag(full.blocked), is_contact=flag(user.contact),
        is_premium=flag(user.premium), common_chats_count=full.common_chats_count, status=status(user.status))
    value = dto.ProfileResult(profile=profile)
    if len(json.dumps(to_wire(value), ensure_ascii=False, separators=(",", ":")).encode()) > MAX_RESULT_BYTES:
        raise rpc.Internal("Telegram profile exceeds the local result limit.")
    return value


async def info(account, client, params):
    expected = identifier(params.user_id, "user_id", peer=True)
    if expected <= 0:
        raise rpc.InvalidParams("A user profile requires a positive user ID.", field="user_id")
    with admission(account, client) as work:
        peer = await resolve_chat(client, params.user_id, field="user_id")
        live(account, client, work)
        if not isinstance(peer, tl.InputPeerUser) or native_id(peer.user_id) != expected:
            raise rpc.NotFound("This Telegram user is unavailable.", kind="user")
        result = await client(functions.users.GetFullUserRequest(id=utils.get_input_user(peer)))
        live(account, client, work)
        value = project(result, expected, own=False)
        live(account, client, work)
        return value


async def own(account, client):
    with admission(account, client) as work:
        peer = await fresh_self_peer(client)
        live(account, client, work)
        if not isinstance(peer, tl.InputPeerUser):
            raise rpc.AuthRequired()
        expected = native_id(peer.user_id)
        result = await client(functions.users.GetFullUserRequest(id=tl.InputUserSelf()))
        live(account, client, work)
        value = project(result, expected, own=True)
        live(account, client, work)
        return value
