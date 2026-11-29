"""Bounded observed member pages; no search, writes or synthetic empty rosters."""
import base64
import hashlib
import hmac
import json
import secrets
from contextlib import contextmanager
from datetime import datetime

from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.wire import to_wire
from telethon import functions, types as tl, utils

from .mapping import contact, resolve_chat

FILTERS = {"all": tl.ChannelParticipantsRecent, "admins": tl.ChannelParticipantsAdmins,
           "restricted": lambda: tl.ChannelParticipantsBanned(q=""),
           "banned": lambda: tl.ChannelParticipantsKicked(q=""), "bots": tl.ChannelParticipantsBots}
MAX_AUXILIARY = 1024
MAX_ROSTER = 512
MAX_TEXT_BYTES = 32 * 1024
MAX_RESULT_BYTES = 4 * 1024**2


def live(account, client, work):
    if (not account.running or account.state != "connected" or account.data.get("client") is not client
            or account.data.get("member_pages") is not work):
        raise rpc.Unavailable("This member read belongs to an unavailable account run.")


@contextmanager
def admission(account, client):
    work = account.data.get("member_pages")
    if work is None or work["client"] is not client:
        work = {"client": client, "secret": secrets.token_bytes(32), "active": 0}
        account.data["member_pages"] = work
    live(account, client, work)
    if work["active"] >= 4:
        raise rpc.Unavailable("Too many member reads are active.")
    work["active"] += 1
    try:
        yield work
    finally:
        work["active"] -= 1


class _ScopedClient:
    def __init__(self, account, client, work):
        self.account, self.client, self.work = account, client, work

    def __getattr__(self, name):
        return getattr(self.client, name)

    async def _read(self, operation, *args, **kwargs):
        live(self.account, self.client, self.work)
        value = await operation(*args, **kwargs)
        live(self.account, self.client, self.work)
        return value

    async def __call__(self, request):
        return await self._read(self.client, request)

    async def get_input_entity(self, peer):
        return await self._read(self.client.get_input_entity, peer)

    async def get_me(self, **kwargs):
        return await self._read(self.client.get_me, **kwargs)


def number(value, *, positive=False, wide=False):
    if type(value) is not int or not (1 if positive else 0) <= value < (2**63 if wide else 2**31):
        raise rpc.Internal("Telegram returned an invalid member identity or count.")
    return value


def flag(value):
    if value is not None and type(value) is not bool:
        raise rpc.Internal("Telegram returned an invalid member flag.")
    return value is True


def text(value):
    if value is not None and (not isinstance(value, str) or len(value) > MAX_TEXT_BYTES or len(value.encode()) > MAX_TEXT_BYTES):
        raise rpc.Internal("Telegram returned invalid or excessive member text.")
    return value


def instant(value):
    if value is not None and (not isinstance(value, datetime) or value.tzinfo is None or value.utcoffset() is None):
        raise rpc.Internal("Telegram returned an invalid member date.")
    return value


def encoded(value):
    data = json.dumps(to_wire(value), ensure_ascii=False, separators=(",", ":")).encode()
    if len(data) > MAX_RESULT_BYTES:
        raise rpc.Internal("Telegram returned excessive member metadata.")
    return data


def users_by_id(users):
    if not isinstance(users, list) or len(users) > MAX_AUXILIARY:
        raise rpc.Internal("Telegram returned invalid member users.")
    result = {}
    for user in users:
        if not isinstance(user, (tl.User, tl.UserEmpty)):
            raise rpc.Internal("Telegram returned an unavailable member user.")
        uid = number(user.id, positive=True, wide=True)
        if uid in result:
            raise rpc.Internal("Telegram returned duplicate member users.")
        result[uid] = user
    return result


def observed_user(user):
    uid = number(user.id, positive=True, wide=True)
    if isinstance(user, tl.UserEmpty):
        return dto.Contact(id=str(uid))
    if flag(user.min):
        raise rpc.Internal("Telegram returned only minimal member information.")
    for field in ("first_name", "last_name", "username", "phone"):
        text(getattr(user, field))
    for field in ("bot", "contact", "premium", "verified", "deleted"):
        flag(getattr(user, field))
    return contact(user)


def project(participant, users):
    invited = joined = None
    if isinstance(participant, (tl.ChannelParticipantBanned, tl.ChannelParticipantLeft)):
        if not isinstance(participant.peer, tl.PeerUser):
            raise rpc.NotSupported("This native member is not a user and cannot be represented.", capability="members")
        uid = number(participant.peer.user_id, positive=True, wide=True)
        if isinstance(participant, tl.ChannelParticipantLeft):
            role = "left"
        else:
            if not isinstance(participant.banned_rights, tl.ChatBannedRights):
                raise rpc.Internal("Telegram returned invalid member restrictions.")
            flag(participant.left)
            role = "banned" if flag(participant.banned_rights.view_messages) else "restricted"
    elif isinstance(participant, (tl.ChannelParticipantCreator, tl.ChatParticipantCreator)):
        uid, role = number(participant.user_id, positive=True, wide=True), "owner"
    elif isinstance(participant, (tl.ChannelParticipantAdmin, tl.ChatParticipantAdmin)):
        uid, role = number(participant.user_id, positive=True, wide=True), "admin"
        joined = instant(participant.date)
        invited = getattr(participant, "inviter_id", None)
    elif isinstance(participant, (tl.ChannelParticipant, tl.ChannelParticipantSelf, tl.ChatParticipant)):
        uid, role = number(participant.user_id, positive=True, wide=True), "member"
        joined = instant(participant.date)
        invited = getattr(participant, "inviter_id", None)
    else:
        raise rpc.NotSupported("Unsupported native Telegram member record.", capability="members")
    if isinstance(participant, (tl.ChannelParticipantCreator, tl.ChannelParticipantAdmin)) and not isinstance(participant.admin_rights, tl.ChatAdminRights):
        raise rpc.Internal("Telegram returned invalid member admin metadata.")
    user = users.get(uid)
    if user is None:
        raise rpc.Internal("Telegram did not return the requested member identity.")
    if invited is not None:
        invited = str(number(invited, positive=True, wide=True))
    return dto.Member(user=observed_user(user), role=role, rank=text(getattr(participant, "rank", None)),
                      joined_at=joined, invited_by=invited)


def project_rows(participants, users, maximum, *, basic=False):
    if not isinstance(participants, list) or len(participants) > maximum:
        raise rpc.Internal("Telegram returned an invalid member page.")
    family = ((tl.ChatParticipant, tl.ChatParticipantAdmin, tl.ChatParticipantCreator) if basic else
              (tl.ChannelParticipant, tl.ChannelParticipantSelf, tl.ChannelParticipantCreator,
               tl.ChannelParticipantAdmin, tl.ChannelParticipantBanned, tl.ChannelParticipantLeft))
    if any(not isinstance(item, family) for item in participants):
        raise rpc.Internal("Telegram returned a member from a different native roster family.")
    result, ids = [], set()
    for participant in participants:
        item = project(participant, users)
        if item.user.id in ids:
            raise rpc.Internal("Telegram returned duplicate member identities.")
        ids.add(item.user.id)
        result.append(item)
    encoded(result)
    return result


def scope_tag(p):
    return hashlib.blake2s(json.dumps([p.account_id, p.chat_id, p.filter, p.query], separators=(",", ":")).encode(), digest_size=16).hexdigest()


def cursor(p, work, mode, offset, fingerprint, version=None, snapshot=None):
    body = json.dumps([1, scope_tag(p), mode, offset, fingerprint, version, snapshot], separators=(",", ":")).encode()
    return base64.urlsafe_b64encode(body + hmac.digest(work["secret"], body, "sha256")[:16]).decode().rstrip("=")


def boundary(p, work):
    if p.cursor is None:
        return None
    try:
        if not isinstance(p.cursor, str) or not 1 <= len(p.cursor) <= 1024:
            raise ValueError()
        data = base64.b64decode(p.cursor + "=" * (-len(p.cursor) % 4), altchars=b"-_", validate=True)
        body, signature = data[:-16], data[-16:]
        if not hmac.compare_digest(signature, hmac.digest(work["secret"], body, "sha256")[:16]):
            raise ValueError()
        version, tag, mode, offset, fingerprint, roster_version, snapshot = json.loads(body)
        if (type(version) is not int or version != 1 or tag != scope_tag(p) or mode not in ("channel", "basic")
                or type(offset) is not int or not 0 < offset < 2**31
                or not isinstance(fingerprint, str) or len(fingerprint) != 32
                or cursor(p, work, mode, offset, fingerprint, roster_version, snapshot) != p.cursor):
            raise ValueError()
        return mode, offset, fingerprint, roster_version, snapshot
    except (ValueError, TypeError, UnicodeError):
        raise rpc.InvalidParams("Invalid member cursor for this account run, chat or filter.", field="cursor") from None


def digest(rows):
    return hashlib.blake2s(encoded(rows), digest_size=16).hexdigest()


async def list_members(account, client, p):
    if p.query is not None:
        raise rpc.NotSupported("Member name search is not implemented.", capability="members.search")
    if type(p.limit) is not int or not 1 <= p.limit <= 200:
        raise rpc.InvalidParams(field="limit")
    kind = p.filter if p.filter is not None else "all"
    if not isinstance(kind, str) or kind not in FILTERS:
        raise rpc.NotSupported("Unsupported Telegram member filter.", capability="members")
    with admission(account, client) as work:
        position = boundary(p, work)
        guarded = _ScopedClient(account, client, work)
        peer = await resolve_chat(guarded, p.chat_id)
        limit = min(p.limit, 100)
        offset = position[1] if position else 0
        if isinstance(peer, tl.InputPeerChannel):
            if position and position[0] != "channel":
                raise rpc.InvalidParams(field="cursor")
            entity = await guarded(functions.channels.GetChannelsRequest([utils.get_input_channel(peer)]))
            if (not isinstance(entity, (tl.messages.Chats, tl.messages.ChatsSlice)) or not isinstance(entity.chats, list)
                    or len(entity.chats) != 1 or not isinstance(entity.chats[0], tl.Channel)
                    or number(entity.chats[0].id, positive=True, wide=True) != peer.channel_id or flag(entity.chats[0].min)):
                raise rpc.Internal("Telegram did not return the matching full member chat.")
            if flag(entity.chats[0].monoforum):
                raise rpc.NotSupported("Monoforum member rosters are unsupported.", capability="members")
            page = await guarded(functions.channels.GetParticipantsRequest(utils.get_input_channel(peer), FILTERS[kind](), offset, limit, 0))
            if not isinstance(page, tl.channels.ChannelParticipants):
                raise rpc.Internal("Telegram did not return a member page.")
            total = number(page.count)
            if not isinstance(page.chats, list) or len(page.chats) > MAX_AUXILIARY:
                raise rpc.Internal("Telegram returned invalid member chats.")
            users = users_by_id(page.users)
            rows = project_rows(page.participants, users, limit)
            if kind == "admins" and any(item.role not in ("owner", "admin") for item in rows):
                raise rpc.Internal("Telegram returned a contradictory admin filter.")
            if kind in ("banned", "restricted") and any(item.role != kind for item in rows):
                raise rpc.Internal("Telegram returned a contradictory restriction filter.")
            if kind == "bots" and any(not isinstance(users[int(item.user.id)], tl.User)
                                      or not flag(users[int(item.user.id)].bot) for item in rows):
                raise rpc.Internal("Telegram did not confirm the requested bot filter.")
            fingerprint = digest([item.user.id for item in rows])
            if rows and position and fingerprint == position[2]:
                raise rpc.Internal("Telegram returned a nonprogressing member page.")
            if offset + len(rows) >= 2**31:
                raise rpc.Internal("Telegram member pagination exceeded its bound.")
            next_cursor = cursor(p, work, "channel", offset + len(rows), fingerprint) if rows else None
        elif isinstance(peer, tl.InputPeerChat):
            if kind in ("banned", "restricted"):
                raise rpc.NotSupported("Basic-group restriction rosters are unavailable.", capability="members")
            if position and position[0] != "basic":
                raise rpc.InvalidParams(field="cursor")
            page = await guarded(functions.messages.GetFullChatRequest(peer.chat_id))
            if not isinstance(page, tl.messages.ChatFull) or not isinstance(page.full_chat, tl.ChatFull) or number(page.full_chat.id, positive=True, wide=True) != peer.chat_id:
                raise rpc.Internal("Telegram did not return the matching basic group.")
            roster = page.full_chat.participants
            if isinstance(roster, tl.ChatParticipantsForbidden):
                if number(roster.chat_id, positive=True, wide=True) != peer.chat_id:
                    raise rpc.Internal("Telegram returned a foreign basic-group roster.")
                raise rpc.Forbidden("The basic-group member roster is unavailable.")
            if not isinstance(roster, tl.ChatParticipants) or number(roster.chat_id, positive=True, wide=True) != peer.chat_id:
                raise rpc.Internal("Telegram did not return the matching basic-group roster.")
            if not isinstance(page.chats, list) or len(page.chats) > MAX_AUXILIARY:
                raise rpc.Internal("Telegram returned invalid basic-group chats.")
            chats = [chat for chat in page.chats if isinstance(chat, tl.Chat) and type(chat.id) is int and chat.id == peer.chat_id]
            if len(chats) != 1 or chats[0].migrated_to is not None:
                raise rpc.NotSupported("The ordinary basic-group roster is unavailable.", capability="members")
            version = number(roster.version)
            users = users_by_id(page.users)
            rows = project_rows(roster.participants, users, MAX_ROSTER, basic=True)
            snapshot = digest(rows)
            if position and (version != position[3] or snapshot != position[4]):
                raise rpc.InvalidParams("The basic-group roster changed; refresh the list.", field="cursor")
            if kind == "admins":
                rows = [item for item in rows if item.role in ("owner", "admin")]
            elif kind == "bots":
                if any(isinstance(users[int(item.user.id)], tl.UserEmpty) for item in rows):
                    raise rpc.NotSupported("A deleted user's bot state is unknown.", capability="members")
                rows = [item for item in rows if flag(users[int(item.user.id)].bot)]
            total = len(rows)
            if position and offset >= total:
                raise rpc.InvalidParams(field="cursor")
            rows = rows[offset:offset + limit]
            next_offset = offset + len(rows)
            next_cursor = cursor(p, work, "basic", next_offset, digest(rows), version, snapshot) if next_offset < total else None
        else:
            raise rpc.NotSupported("This peer does not expose a group member list.", capability="members")
        result = dto.MembersListResult(members=rows, next_cursor=next_cursor, total=total)
        encoded(result)
        live(account, client, work)
        return result
