"""Read-only resolution and explicitly bounded, confirmed contact changes."""
import asyncio
import math
from time import monotonic

from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from telethon import errors as tg, functions, types as tl, utils

from .self_identity import fresh_self_peer

from . import user_lists
from .mapping import identifier, resolve_chat
from .session import translated

CAPS = {"lookup.username": "lookup.username", "lookup.phone": "lookup.phone", "contacts.set": "contacts.edit"}
UPDATES = (tl.Updates, tl.UpdatesCombined, tl.UpdatesTooLong, tl.UpdateShort,
           tl.UpdateShortMessage, tl.UpdateShortChatMessage, tl.UpdateShortSentMessage)


def invalidate(account):
    account.data.pop("contact_edit", None)
    account.data["contact_edit_ready"] = False
    # Actual tasks, user slots and the phone-attempt cooldown outlive run state.


async def drain(account):
    pool = account.data.get("contact_edit_pool")
    if pool is not None and pool["tasks"]:
        await asyncio.shield(asyncio.gather(*tuple(pool["tasks"]), return_exceptions=True))


def unknown(error=None):
    data = {"reason": "outcome_unknown", "outcome": "unknown", "retry_safe": False}
    message = "Contact changes may have applied. Read the contact again before another action."
    if isinstance(error, rpc.FloodWait):
        return rpc.PluginError(message, code=error.code, seconds=error.seconds, **data)
    if isinstance(error, (rpc.RpcTimeout, TimeoutError)):
        return rpc.RpcTimeout(message, **data)
    return rpc.NetworkError(message, **data)


def string(value, field, maximum):
    try:
        valid = isinstance(value, str) and len(value) <= maximum and len(value.encode()) <= maximum
    except UnicodeError:
        valid = False
    if not valid:
        raise rpc.InvalidParams("Invalid or excessive contact text.", field=field)
    return value


def username(value):
    value = string(value, "username", 256)
    value = value[1:] if value.startswith("@") else value
    if not value.strip():
        raise rpc.InvalidParams(field="username")
    return value


def phone(value, *, empty=False):
    value = string(value, "phone", 32)
    if empty and value == "":
        return value
    digits = value[1:] if value.startswith("+") else value
    if not digits.isascii() or not digits.isdecimal() or not 1 <= len(digits) <= 15:
        raise rpc.InvalidParams("Use international phone digits with an optional leading +.", field="phone")
    return value


def phone_key(value):
    if value is None or value == "":
        return None
    try:
        value = phone(value)
    except rpc.InvalidParams:
        raise rpc.Internal("Telegram returned an invalid contact phone.") from None
    return value.removeprefix("+")


class Work:
    def __init__(self, plugin, account, client, work, state, method):
        self.plugin, self.account, self.client, self.work, self.state = plugin, account, client, work, state
        self.capability = CAPS[method]

    def __getattr__(self, name):
        return getattr(self.client, name)

    def check(self):
        if (not self.account.running or self.account.state != "connected" or self.account.data.get("client") is not self.client
                or self.account.data.get("contact_edit") is not self.work
                or self.account.data.get("contact_edit_ready", True) is not True
                or self.plugin.capabilities is not self.work["caps"]
                or self.plugin.capabilities.get(self.capability) is not True):
            raise rpc.Unavailable("This contact operation belongs to an unavailable account run.")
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


def full_user(user, expected):
    if (not isinstance(user, tl.User) or user_lists.number(user.id, positive=True, wide=True) != expected
            or user_lists.flag(user.min)):
        raise rpc.NotFound("This complete contact identity is unavailable.", kind="user")
    for field in ("first_name", "last_name", "username", "phone"):
        user_lists.text(getattr(user, field))
    for field in ("bot", "contact", "premium", "verified", "deleted", "is_self"):
        user_lists.flag(getattr(user, field))
    return user


def project_resolved(result, *, by_phone):
    if not isinstance(result, tl.contacts.ResolvedPeer):
        raise rpc.Internal("Telegram returned an invalid resolved peer.")
    for field in ("users", "chats"):
        if not isinstance(getattr(result, field, None), list) or len(getattr(result, field)) > user_lists.MAX_AUXILIARY:
            raise rpc.Internal("Telegram returned excessive resolved peer metadata.")
    peer = result.peer
    if isinstance(peer, tl.PeerUser):
        uid = user_lists.number(peer.user_id, positive=True, wide=True)
        users = [user for user in result.users if isinstance(user, (tl.User, tl.UserEmpty)) and user.id == uid]
        if len(users) != 1:
            raise rpc.Internal("Telegram did not return one matching resolved user.")
        contact = user_lists.observed_contact(full_user(users[0], uid))
        return dto.LookupPhoneResult(contact=contact) if by_phone else dto.LookupUsernameResult(contact=contact)
    if by_phone:
        raise rpc.NotSupported("Phone lookup did not resolve a user.", capability="lookup.phone")
    if not isinstance(peer, (tl.PeerChat, tl.PeerChannel)):
        raise rpc.NotSupported("This resolved peer is unsupported.", capability="lookup.username")
    marked = utils.get_peer_id(peer)
    if not -(2**63) < marked < 0:
        raise rpc.Internal("Telegram returned an invalid resolved chat scope.")
    candidates = [chat for chat in result.chats if isinstance(chat, (tl.Chat, tl.ChatForbidden, tl.Channel, tl.ChannelForbidden))
                  and utils.get_peer_id(chat) == marked]
    if len(candidates) != 1:
        raise rpc.Internal("Telegram did not return one matching resolved chat.")
    raw = candidates[0]
    try:
        value = user_lists.mutual_chat(raw)
    except rpc.NotSupported:
        raise rpc.NotSupported("This resolved chat is unavailable or incomplete.", capability="lookup.username") from None
    return dto.LookupUsernameResult(conversation=value)


async def lookup(guard, p, by_phone):
    if by_phone:
        value = phone(p.phone)
        guard.check()
        now = monotonic()
        attempts = guard.plugin._contact_phone_attempts
        for account_id in tuple(attempts):
            if attempts[account_id] <= now:
                del attempts[account_id]
        remaining = attempts.get(guard.account.id, 0.0) - now
        if remaining > 0:
            raise rpc.FloodWait(max(1, math.ceil(remaining)))
        if len(attempts) >= 128:
            raise rpc.Unavailable("Too many recent phone lookup attempts.")
        attempts[guard.account.id] = now + 3
        request = functions.contacts.ResolvePhoneRequest(phone=value)
    else:
        request = functions.contacts.ResolveUsernameRequest(username=username(p.username), referer=None)
    try:
        result = await guard(request)
    except (tg.PhoneNotOccupiedError, tg.UsernameNotOccupiedError) as error:
        if by_phone and isinstance(error, tg.PhoneNotOccupiedError) or not by_phone and isinstance(error, tg.UsernameNotOccupiedError):
            return dto.LookupPhoneResult() if by_phone else dto.LookupUsernameResult()
        raise
    value = project_resolved(result, by_phone=by_phone)
    user_lists.encoded(value)
    return value


async def observe(guard, peer):
    result = await guard(functions.users.GetUsersRequest(id=[utils.get_input_user(peer)]))
    if not isinstance(result, list) or len(result) != 1:
        raise rpc.Internal("Telegram did not return one addressed contact.")
    return full_user(result[0], peer.user_id)


def fields_match(user, p):
    for name in ("first_name", "last_name", "phone"):
        desired = getattr(p, name)
        if desired is not None:
            actual = getattr(user, name)
            if name == "phone":
                if not desired or phone_key(actual) != phone_key(desired):
                    return False
            elif actual != desired:
                return False
    return True


def effective(user, p):
    existing = user_lists.flag(user.contact)
    values = {}
    for name in ("first_name", "last_name"):
        supplied, actual = getattr(p, name), getattr(user, name)
        if existing and supplied is not None and not supplied.strip():
            raise rpc.NotSupported("Clearing existing contact names needs a known-clear contract.", capability="contacts.edit")
        if supplied is not None:
            value = supplied
        elif isinstance(actual, str):
            value = actual
        elif not existing and name == "last_name":
            value = ""  # Initialization of a new entry, not erasing an old field.
        else:
            raise rpc.NotSupported("An omitted existing contact name is unavailable.", capability="contacts.edit")
        string(value, name, 256)
        values[name] = value
    if not values["first_name"].strip():
        raise rpc.InvalidParams("A contact needs a nonblank first name.", field="first_name")
    if existing:
        value = p.phone if p.phone is not None else user.phone
        if not value:
            raise rpc.NotSupported("An existing contact phone cannot be cleared or guessed.", capability="contacts.edit")
        values["phone"] = phone(value)
    else:
        values["phone"] = phone(p.phone, empty=True) if p.phone is not None else ""
    return values, existing


def confirmed(user, values, existing):
    if not user_lists.flag(user.contact) or user.first_name != values["first_name"]:
        return False
    if user.last_name != values["last_name"] and not (not existing and values["last_name"] == "" and user.last_name is None):
        return False
    return not values["phone"] or phone_key(user.phone) == phone_key(values["phone"])


def acknowledgement(result):
    if not isinstance(result, UPDATES):
        raise rpc.Internal("Telegram returned an invalid contact acknowledgement.")
    if isinstance(result, (tl.Updates, tl.UpdatesCombined)):
        for name in ("updates", "users", "chats"):
            values = getattr(result, name, None)
            if not isinstance(values, list) or len(values) > user_lists.MAX_AUXILIARY:
                raise rpc.Internal("Telegram returned excessive contact acknowledgement metadata.")


async def set_contact(guard, p, pool):
    peer = await user_lists.user_peer(guard, p.user_id)
    if peer.user_id in pool["writes"]:
        raise rpc.Unavailable("Another contact action is active for this user.")
    pool["writes"].add(peer.user_id)
    try:
        me = await fresh_self_peer(guard)
        if not isinstance(me, tl.InputPeerUser):
            raise rpc.AuthRequired()
        if user_lists.number(me.user_id, positive=True, wide=True) == peer.user_id:
            raise rpc.NotSupported("Self-contact changes are unsupported.", capability="contacts.edit")
        user = await observe(guard, peer)
        if user_lists.flag(user.is_self):
            raise rpc.Internal("Telegram returned a different contact identity.")
        current = user_lists.flag(user.contact)
        if current is p.add and (not p.add or fields_match(user, p)):
            return None
        if p.add:
            values, existing = effective(user, p)
            request = functions.contacts.AddContactRequest(id=utils.get_input_user(peer), **values,
                add_phone_privacy_exception=None, note=None)
        else:
            values, existing = None, current
            request = functions.contacts.DeleteContactsRequest(id=[utils.get_input_user(peer)])
        guard.check()
        guard.state["dispatched"] = True
        try:
            result = await guard(request)
        except Exception as error:
            failure = translated(error)
            if (isinstance(error, tg.RPCError) and not user_lists.unknown_marker(error) and not user_lists.unknown_marker(failure)
                    and isinstance(failure, (rpc.Forbidden, rpc.InvalidParams, rpc.NotFound, rpc.AuthRequired, rpc.FloodWait))):
                guard.state["rejected"] = True
            raise
        acknowledgement(result)
        observed = await observe(guard, peer)
        if (p.add and not confirmed(observed, values, existing)) or (not p.add and user_lists.flag(observed.contact)):
            raise rpc.Internal("Telegram did not confirm the requested contact state.")
        return None
    finally:
        pool["writes"].discard(peer.user_id)


def validate(p, method):
    if method == "lookup.username":
        username(p.username)
    elif method == "lookup.phone":
        phone(p.phone)
    else:
        if type(p.add) is not bool or identifier(p.user_id, "user_id", peer=True) <= 0:
            raise rpc.InvalidParams(field="user_id" if type(p.add) is bool else "add")
        if not p.add and any(getattr(p, name) is not None for name in ("first_name", "last_name", "phone")):
            raise rpc.InvalidParams("Removing a contact does not edit its fields.")
        for name in ("first_name", "last_name"):
            if getattr(p, name) is not None:
                string(getattr(p, name), name, 256)
        if p.phone is not None:
            phone(p.phone, empty=True)


async def perform(plugin, account, client, work, pool, state, p, method):
    guard = Work(plugin, account, client, work, state, method)
    try:
        async with asyncio.timeout(METHODS[method].timeout_seconds):
            guard.check()
            result = await set_contact(guard, p, pool) if method == "contacts.set" else await lookup(guard, p, method == "lookup.phone")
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
    validate(p, method)
    if p.account_id != account.id:
        raise rpc.InvalidParams(field="account_id")
    pool = account.data.setdefault("contact_edit_pool", {"active": 0, "tasks": set(), "writes": set()})
    work = account.data.get("contact_edit")
    if work is None or work["client"] is not client or work["caps"] is not plugin.capabilities:
        work = {"client": client, "caps": plugin.capabilities}
        account.data["contact_edit"] = work
    state = {"cancelled": False, "dispatched": False}
    Work(plugin, account, client, work, state, method).check()
    if pool["active"] >= 4:
        raise rpc.Unavailable("Too many contact operations are active.")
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
