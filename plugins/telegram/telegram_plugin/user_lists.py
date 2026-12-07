"""Bounded profile reads and confirmed main user-blocklist operations."""
import asyncio
import base64
import hmac
import json
import secrets
from datetime import UTC, datetime

from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from contact_hub_sdk.wire import to_wire
from telethon import errors as tg, functions, types as tl, utils

from .self_identity import fresh_self_peer

from .mapping import contact, entities_from_tl, identifier, resolve_chat
from .media_info import media_info
from .cache import atomic_file
from .downloads import DownloadQueue
from .session import translated

MAX_AUXILIARY = 1024
MAX_TEXT_BYTES = 32 * 1024
MAX_RESULT_BYTES = 4 * 1024**2


def invalidate(account):
    account.data.pop("user_lists", None)
    account.data["user_lists_ready"] = False
    # Actual tasks and per-user admission survive invalidation until settlement.


def changed(account):
    work = account.data.get("user_lists")
    if work is not None:
        work["epoch"] += 1


async def drain(account):
    pool = account.data.get("user_lists_pool")
    if pool is not None and pool["tasks"]:
        await asyncio.shield(asyncio.gather(*tuple(pool["tasks"]), return_exceptions=True))


def unknown(error=None):
    data = {"reason": "outcome_unknown", "outcome": "unknown", "retry_safe": False}
    message = "Blocking may have changed. Read the profile again before another action."
    if isinstance(error, rpc.FloodWait):
        return rpc.PluginError(message, code=error.code, seconds=error.seconds, **data)
    if isinstance(error, (rpc.RpcTimeout, TimeoutError)):
        return rpc.RpcTimeout(message, **data)
    return rpc.NetworkError(message, **data)


def unknown_marker(error):
    data = getattr(error, "data", None)
    return isinstance(data, dict) and (data.get("reason") == "outcome_unknown"
        or data.get("outcome") == "unknown" or data.get("outcome_unknown") is True or data.get("outcomeUnknown") is True)


def number(value, *, positive=False, wide=False):
    if type(value) is not int or not (1 if positive else 0) <= value < (2**63 if wide else 2**31):
        raise rpc.Internal("Telegram returned an invalid user-list identity or count.")
    return value


def flag(value):
    if value is not None and type(value) is not bool:
        raise rpc.Internal("Telegram returned an invalid user-list flag.")
    return value is True  # Only after a validated full native constructor.


def text(value):
    try:
        valid = value is None or isinstance(value, str) and len(value) <= MAX_TEXT_BYTES and len(value.encode()) <= MAX_TEXT_BYTES
    except UnicodeError:
        valid = False
    if not valid:
        raise rpc.Internal("Telegram returned invalid or excessive user-list text.")
    return value


def encoded(value):
    body = json.dumps(to_wire(value), ensure_ascii=False, separators=(",", ":")).encode()
    if len(body) > MAX_RESULT_BYTES:
        raise rpc.Internal("Telegram returned excessive user-list metadata.")
    return body


def limit(value):
    if value is None:
        return 50
    if type(value) is not int or not 1 <= value <= 200:
        raise rpc.InvalidParams(field="limit")
    return value


class Work:
    def __init__(self, plugin, account, client, work, state, method):
        self.plugin, self.account, self.client, self.work, self.state = plugin, account, client, work, state
        self.capability = {"contacts.common_chats": "common_chats", "stories.list": "stories"}.get(method, "blocked")
        self.epoch = work["epoch"] if method == "blocked.list" else None

    def __getattr__(self, name):
        return getattr(self.client, name)

    def check(self):
        if (not self.account.running or self.account.state != "connected"
                or self.account.data.get("client") is not self.client
                or self.account.data.get("user_lists") is not self.work
                or self.account.data.get("user_lists_ready", True) is not True
                or self.plugin.capabilities is not self.work["caps"]
                or self.plugin.capabilities.get(self.capability) is not True
                or self.epoch is not None and self.work["epoch"] != self.epoch):
            raise rpc.Unavailable("This user-list operation belongs to an unavailable account run.")
        if self.state["cancelled"] and not self.state["dispatched"]:
            raise rpc.Cancelled()

    async def _await(self, operation, *args, **kwargs):
        self.check()
        try:
            return await operation(*args, **kwargs)
        finally:
            self.check()

    async def __call__(self, request):
        return await self._await(self.client, request)

    async def get_input_entity(self, peer):
        return await self._await(self.client.get_input_entity, peer)

    async def get_me(self, **kwargs):
        return await self._await(self.client.get_me, **kwargs)


async def user_peer(guard, user_id):
    expected = identifier(user_id, "user_id", peer=True)
    if expected <= 0:
        raise rpc.InvalidParams("A user ID must be positive.", field="user_id")
    peer = await resolve_chat(guard, user_id, field="user_id")
    if not isinstance(peer, tl.InputPeerUser) or number(peer.user_id, positive=True, wide=True) != expected:
        raise rpc.NotFound(kind="user")
    return peer


async def stories(guard, p):
    desired = number(identifier(p.story_id, "story_id"), positive=True) if p.story_id is not None else None
    peer = await user_peer(guard, p.user_id)
    result = await guard(functions.stories.GetPeerStoriesRequest(peer))
    if (type(result) is not tl.stories.PeerStories or type(result.stories) is not tl.PeerStories
            or type(result.stories.peer) is not tl.PeerUser or result.stories.peer.user_id != peer.user_id
            or not isinstance(result.stories.stories, list) or len(result.stories.stories) > 128):
        raise rpc.Internal("Telegram returned stories for an invalid profile.")
    seen = set()
    for item in result.stories.stories:
        if type(item) not in (tl.StoryItem, tl.StoryItemDeleted, tl.StoryItemSkipped):
            raise rpc.Internal("Telegram returned an unknown story.")
        story_id = number(item.id, positive=True)
        if story_id in seen:
            raise rpc.Internal("Telegram returned duplicate stories.")
        seen.add(story_id)
    now = datetime.now(UTC)
    items = []
    for item in result.stories.stories:
        story_id = item.id
        if desired is not None and story_id != desired:
            continue
        if type(item) is not tl.StoryItem or flag(item.min):
            continue
        if (not isinstance(item.date, datetime) or item.date.utcoffset() is None
                or not isinstance(item.expire_date, datetime) or item.expire_date.utcoffset() is None
                or item.expire_date <= item.date):
            raise rpc.Internal("Telegram returned invalid story dates.")
        if item.expire_date <= now:
            continue
        photo = type(item.media) is tl.MessageMediaPhoto and type(item.media.photo) is tl.Photo
        document = type(item.media) is tl.MessageMediaDocument and type(item.media.document) is tl.Document
        if not (photo or document):
            continue
        media = media_info(item.media)
        if media is None or media.kind not in ("photo", "video"):
            continue
        if item.entities is not None and (not isinstance(item.entities, list) or len(item.entities) > 128):
            raise rpc.Internal("Telegram returned excessive story caption formatting.")
        if desired is not None:
            if flag(item.noforwards) or getattr(item.media, "ttl_seconds", None) is not None:
                raise rpc.NotSupported("This story restricts local previews.", capability="stories")
            limit_bytes = 16 * 1024**2 if media.kind == "video" else 2 * 1024**2
            if (media.kind == "video" and media.mime != "video/mp4"
                    or media.bytes is not None and media.bytes > limit_bytes):
                raise rpc.NotSupported("The story format or size is unavailable.", capability="stories")
            queue = guard.account.data.setdefault("download_queue", DownloadQueue())
            async with queue.slot():
                guard.check()
                suffix = ".mp4" if media.kind == "video" else ".jpg"
                with atomic_file(guard.account.cache_dir, suffix, limit=limit_bytes) as (stream, publish):
                    await guard._await(guard.client.download_media, item.media, file=stream)
                    if not stream.size or item.expire_date <= datetime.now(UTC):
                        raise rpc.Unavailable("The story preview is no longer available.")
                    if media.kind == "video" and stream.size != media.bytes:
                        raise rpc.Unavailable("Telegram returned an incomplete story video.")
                    media.path = publish(check=guard.check)
        items.append(dto.Story(id=str(story_id), user_id=p.user_id, media=media, caption=text(item.caption),
                               entities=entities_from_tl(item.entities or []), posted_at=item.date, expires_at=item.expire_date))
    answer = dto.StoriesListResult(stories=items)
    encoded(answer)
    return answer


def mutual_chat(raw):
    if not isinstance(raw, (tl.Chat, tl.Channel)) or isinstance(raw, tl.Channel) and flag(raw.min):
        raise rpc.NotSupported("A common chat is unavailable or incomplete.", capability="common_chats")
    number(raw.id, positive=True, wide=True)
    if not isinstance(raw.title, str):
        raise rpc.Internal("Telegram returned an unavailable common-chat title.")
    marked = utils.get_peer_id(raw)
    if not -(2**63) < marked < 0:
        raise rpc.Internal("Telegram returned an invalid common-chat scope.")
    values = {}
    if isinstance(raw, tl.Channel):
        group, broadcast = flag(raw.megagroup), flag(raw.broadcast)
        if group == broadcast or flag(raw.monoforum):
            raise rpc.NotSupported("This common chat is not an ordinary group or channel.", capability="common_chats")
        values = {"username": text(raw.username), "is_forum": flag(raw.forum),
                  "is_verified": flag(raw.verified), "is_scam": flag(raw.scam), "is_restricted": flag(raw.restricted)}
        kind = "group" if group else "channel"
    else:
        kind = "group"
    return dto.Conversation(id=str(marked), kind=kind, title=text(raw.title), **values)


async def common(guard, p):
    peer = await user_peer(guard, p.user_id)
    maximum = limit(p.limit)
    result = await guard(functions.messages.GetCommonChatsRequest(user_id=utils.get_input_user(peer), max_id=0, limit=maximum))
    if not isinstance(result, (tl.messages.Chats, tl.messages.ChatsSlice)) or not isinstance(result.chats, list) or len(result.chats) > maximum:
        raise rpc.Internal("Telegram returned an invalid common-chat prefix.")
    if isinstance(result, tl.messages.ChatsSlice) and number(result.count) < len(result.chats):
        raise rpc.Internal("Telegram returned an invalid common-chat count.")
    rows = [mutual_chat(raw) for raw in result.chats]
    if len({row.id for row in rows}) != len(rows):
        raise rpc.Internal("Telegram returned duplicate common chats.")
    value = dto.ContactsCommonChatsResult(conversations=rows)
    encoded(value)
    return value


def blocked_peer(raw):
    if not isinstance(raw, tl.PeerBlocked):
        raise rpc.Internal("Telegram returned an invalid blocked peer.")
    if not isinstance(raw.peer_id, tl.PeerUser):
        raise rpc.NotSupported("This blocked peer is not a user.", capability="blocked")
    uid = number(raw.peer_id.user_id, positive=True, wide=True)
    value = raw.date
    if not isinstance(value, datetime) or value.tzinfo is None or value.utcoffset() is None or value.microsecond:
        raise rpc.Internal("Telegram returned an invalid blocking date.")
    stamp = int(value.astimezone(UTC).timestamp())
    if not 0 <= stamp < 2**31:
        raise rpc.Internal("Telegram returned an invalid blocking date.")
    return uid, stamp


def cursor(guard, offset, anchor):
    payload = json.dumps([1, guard.account.id, guard.work["epoch"], offset, *anchor], separators=(",", ":")).encode()
    return base64.urlsafe_b64encode(payload + hmac.digest(guard.work["secret"], payload, "sha256")[:16]).decode().rstrip("=")


def boundary(guard, value):
    if value is None:
        return 0, None
    try:
        if not isinstance(value, str) or not 1 <= len(value) <= 1024:
            raise ValueError()
        data = base64.b64decode(value + "=" * (-len(value) % 4), altchars=b"-_", validate=True)
        payload, signature = data[:-16], data[-16:]
        if not hmac.compare_digest(signature, hmac.digest(guard.work["secret"], payload, "sha256")[:16]):
            raise ValueError()
        version, account, epoch, offset, uid, stamp = json.loads(payload)
        if (type(version) is not int or version != 1 or account != guard.account.id
                or type(epoch) is not int or epoch != guard.work["epoch"]
                or type(offset) is not int or not 0 < offset < 2**31
                or type(uid) is not int or not 0 < uid < 2**63
                or type(stamp) is not int or not 0 <= stamp < 2**31
                or cursor(guard, offset, (uid, stamp)) != value):
            raise ValueError()
        return offset, (uid, stamp)
    except (ValueError, TypeError, UnicodeError):
        raise rpc.InvalidParams("Invalid main-blocklist cursor for this account run.", field="cursor") from None


def observed_contact(user):
    uid = number(user.id, positive=True, wide=True)
    if isinstance(user, tl.UserEmpty):
        return dto.Contact(id=str(uid))
    if not isinstance(user, tl.User) or flag(user.min):
        raise rpc.Internal("Telegram returned an incomplete blocked user.")
    for name in ("first_name", "last_name", "username", "phone"):
        text(getattr(user, name))
    for name in ("bot", "contact", "premium", "verified", "deleted"):
        flag(getattr(user, name))
    return contact(user)


async def blocked(guard, p):
    maximum = min(limit(p.limit), 100)
    offset, anchor = boundary(guard, p.cursor)
    result = await guard(functions.contacts.GetBlockedRequest(offset=offset - 1 if anchor else 0,
        limit=maximum + (1 if anchor else 0), my_stories_from=None))
    if not isinstance(result, (tl.contacts.Blocked, tl.contacts.BlockedSlice)):
        raise rpc.Internal("Telegram did not return a main blocklist page.")
    for field in ("blocked", "users", "chats"):
        values = getattr(result, field, None)
        if not isinstance(values, list) or len(values) > MAX_AUXILIARY:
            raise rpc.Internal("Telegram returned excessive blocklist metadata.")
    if len(result.blocked) > maximum + (1 if anchor else 0):
        raise rpc.Internal("Telegram returned excessive blocked users.")
    count = number(result.count) if isinstance(result, tl.contacts.BlockedSlice) else None
    if count is not None and count < len(result.blocked):
        raise rpc.Internal("Telegram returned an invalid blocklist count.")
    peers = [blocked_peer(item) for item in result.blocked]
    if len({uid for uid, _ in peers}) != len(peers):
        raise rpc.Internal("Telegram returned duplicate blocked users.")
    if anchor is not None:
        if not peers or peers[0] != anchor:
            raise rpc.Unavailable("The live blocklist changed. Restart its pagination.")
        peers = peers[1:]
    if count is not None and count < offset + len(peers):
        raise rpc.Internal("Telegram returned a contradictory blocklist offset/count.")
    users = {}
    for user in result.users:
        if not isinstance(user, (tl.User, tl.UserEmpty)):
            raise rpc.Internal("Telegram returned invalid blocked-user identities.")
        uid = number(user.id, positive=True, wide=True)
        if uid in users:
            raise rpc.Internal("Telegram returned duplicate blocked-user identities.")
        users[uid] = user
    if any(uid not in users for uid, _ in peers):
        raise rpc.Internal("Telegram omitted a blocked-user identity.")
    rows = [observed_contact(users[uid]) for uid, _ in peers]
    following = offset + len(rows)
    if following >= 2**31:
        raise rpc.NotSupported("This blocklist exceeds native offset bounds.", capability="blocked")
    if not rows and count is not None and count > offset:
        raise rpc.Internal("Telegram returned an empty nonterminal blocklist slice.")
    terminal = isinstance(result, tl.contacts.Blocked) or not rows
    value = dto.ContactsResult(contacts=rows, next_cursor=None if terminal else cursor(guard, following, peers[-1]))
    encoded(value)
    return value


async def full_blocked(guard, peer):
    result = await guard(functions.users.GetFullUserRequest(id=utils.get_input_user(peer)))
    if (not isinstance(result, tl.users.UserFull) or not isinstance(result.full_user, tl.UserFull)
            or number(result.full_user.id, positive=True, wide=True) != peer.user_id):
        raise rpc.Internal("Telegram returned a different full blocked profile.")
    for field in ("users", "chats"):
        if not isinstance(getattr(result, field, None), list) or len(getattr(result, field)) > MAX_AUXILIARY:
            raise rpc.Internal("Telegram returned excessive blocked-profile metadata.")
    users = [user for user in result.users if isinstance(user, (tl.User, tl.UserEmpty)) and user.id == peer.user_id]
    if len(users) != 1 or not isinstance(users[0], tl.User):
        raise rpc.NotFound("This user's full blocked state is unavailable.", kind="user")
    if flag(users[0].min) or flag(users[0].is_self):
        raise rpc.Internal("Telegram returned an incomplete blocked-profile identity.")
    number(users[0].id, positive=True, wide=True)
    return flag(result.full_user.blocked)


async def set_blocked(guard, p, pool):
    peer = await user_peer(guard, p.user_id)
    if peer.user_id in pool["writes"]:
        raise rpc.Unavailable("Another blocking action is active for this user.")
    pool["writes"].add(peer.user_id)
    try:
        me = await fresh_self_peer(guard)
        if not isinstance(me, tl.InputPeerUser):
            raise rpc.AuthRequired()
        if number(me.user_id, positive=True, wide=True) == peer.user_id:
            raise rpc.InvalidParams("Self-blocking is unsupported.", field="user_id")
        current = await full_blocked(guard, peer)
        if current is p.blocked:
            return None
        guard.check()
        guard.state["dispatched"] = True
        changed(guard.account)  # Even a later lost/unknown response invalidates offsets.
        request = functions.contacts.BlockRequest(id=peer, my_stories_from=None) if p.blocked else functions.contacts.UnblockRequest(id=peer, my_stories_from=None)
        try:
            result = await guard(request)
        except Exception as error:
            failure = translated(error)
            if (isinstance(error, tg.RPCError) and not unknown_marker(error) and not unknown_marker(failure)
                    and isinstance(failure, (rpc.Forbidden, rpc.InvalidParams, rpc.NotFound, rpc.AuthRequired, rpc.FloodWait))):
                guard.state["rejected"] = True
            raise
        if result is not True:
            raise rpc.Internal("Telegram did not confirm the blocking operation.")
        if await full_blocked(guard, peer) is not p.blocked:
            raise rpc.Internal("Telegram did not confirm the requested blocked state.")
        return None
    finally:
        pool["writes"].discard(peer.user_id)


async def perform(plugin, account, client, work, pool, state, p, method):
    guard = Work(plugin, account, client, work, state, method)
    try:
        async with asyncio.timeout(METHODS[method].timeout_seconds):
            guard.check()
            if method == "contacts.common_chats":
                result = await common(guard, p)
            elif method == "stories.list":
                result = await stories(guard, p)
            elif method == "blocked.list":
                result = await blocked(guard, p)
            else:
                result = await set_blocked(guard, p, pool)
            guard.check()
            return result
    except (Exception, asyncio.CancelledError) as error:
        failure = translated(error) if isinstance(error, Exception) else rpc.Cancelled()
        if state["dispatched"] and not state.get("rejected"):
            raise unknown(failure) from None
        if isinstance(error, TimeoutError):
            raise rpc.RpcTimeout() from None
        raise failure from None
    finally:
        pool["active"] -= 1


async def invoke(plugin, account, client, p, method):
    from . import sign_out
    sign_out.handler_admission(plugin,account,method if "method" in locals() else "native.direct")
    from .chat_leave import handler_admission
    handler_admission(plugin,account,method)
    if p.account_id != account.id:
        raise rpc.InvalidParams(field="account_id")
    if method == "blocked.set":
        if type(p.blocked) is not bool:
            raise rpc.InvalidParams(field="blocked")
    elif method != "stories.list":
        limit(p.limit)
    if method != "blocked.list" and identifier(p.user_id, "user_id", peer=True) <= 0:
        raise rpc.InvalidParams(field="user_id")
    pool = account.data.setdefault("user_lists_pool", {"active": 0, "tasks": set(), "writes": set()})
    work = account.data.get("user_lists")
    if work is None or work["client"] is not client or work["caps"] is not plugin.capabilities:
        work = {"client": client, "caps": plugin.capabilities, "secret": secrets.token_bytes(32), "epoch": 0}
        account.data["user_lists"] = work
    state = {"cancelled": False, "dispatched": False}
    Work(plugin, account, client, work, state, method).check()
    if pool["active"] >= 4:
        raise rpc.Unavailable("Too many user-list operations are active.")
    pool["active"] += 1
    task = asyncio.create_task(perform(plugin, account, client, work, pool, state, p, method))
    pool["tasks"].add(task)
    def completed(task):
        pool["tasks"].discard(task)
        if not task.cancelled():
            task.exception()
    task.add_done_callback(completed)
    try:
        return await asyncio.shield(task)
    except asyncio.CancelledError:
        state["cancelled"] = True
        if state["dispatched"]:
            raise unknown() from None
        raise rpc.Cancelled() from None
