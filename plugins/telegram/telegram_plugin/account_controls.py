"""Account privacy and two-step verification on the original Telegram run."""
import asyncio
import os
from copy import copy
from datetime import UTC, datetime, timedelta

from contact_hub_sdk import current_request, errors as rpc, types as dto
from telethon import errors as tg, functions, password, types as tl

from . import sign_out
from .session import translated


AUDIENCES = {
    "everybody": (tl.PrivacyValueAllowAll, tl.InputPrivacyValueAllowAll),
    "contacts": (tl.PrivacyValueAllowContacts, tl.InputPrivacyValueAllowContacts),
    "nobody": (tl.PrivacyValueDisallowAll, tl.InputPrivacyValueDisallowAll),
}
ALL = tuple(AUDIENCES)
PRIVACY = {
    "phone_number": (tl.InputPrivacyKeyPhoneNumber, "Phone number", ALL),
    "added_by_phone": (tl.InputPrivacyKeyAddedByPhone, "Find me by phone number", ALL[:2]),
    "last_seen": (tl.InputPrivacyKeyStatusTimestamp, "Last seen and online", ALL),
    "profile_photo": (tl.InputPrivacyKeyProfilePhoto, "Profile photos", ALL),
    "forwards": (tl.InputPrivacyKeyForwards, "Link to my profile in forwarded messages", ALL),
    "calls": (tl.InputPrivacyKeyPhoneCall, "Who can call me", ALL),
    "peer_to_peer": (tl.InputPrivacyKeyPhoneP2P, "Peer-to-peer calls", ALL),
    "group_invites": (tl.InputPrivacyKeyChatInvite, "Group and channel invitations", ALL[:2]),
    "bio": (tl.InputPrivacyKeyAbout, "Bio", ALL),
    "birthday": (tl.InputPrivacyKeyBirthday, "Birthday", ALL),
}
PRIVACY_CAPABILITY = {"keys": list(PRIVACY)}
FLOW = "two_factor"
PASSWORD_ALGO = tl.PasswordKdfAlgoSHA256SHA256PBKDF2HMACSHA512iter100000SHA256ModPow


def invalidate(account):
    account.data["account_controls_generation"] = object()
    flow = account.data.pop("account_controls_email_flow", None)
    if flow is not None:
        flow.cancel()


async def drain(account):
    task = account.data.get("account_controls_write")
    if task is not None:
        await asyncio.shield(asyncio.gather(task, return_exceptions=True))


class Operation:
    def __init__(self, plugin, account, client, method):
        self.plugin, self.account, self.client = plugin, account, client
        self.capabilities = plugin.capabilities
        self.context = current_request()
        self.capability = "privacy" if method.startswith("privacy.") else FLOW
        self.generation = account.data.setdefault("account_controls_generation", object())
        self.cancelled = self.dispatched = self.rejected = False
        self.email_flow = None

    def check(self):
        account = self.account
        if self.cancelled or self.context is not None and self.context.cancelled:
            raise rpc.Cancelled()
        if (self.plugin.accounts.get(account.id) is not account or not account.running
                or account.state != "connected" or account.data.get("client") is not self.client
                or account.data.get("account_controls_generation") is not self.generation
                or self.plugin.capabilities is not self.capabilities
                or not self.capabilities.get(self.capability)):
            raise rpc.Unavailable("This control belongs to an unavailable Telegram account run.")
        sign_out.ordinary_available(account)

    async def call(self, request, *, write=False):
        self.check()
        if write:
            self.dispatched = True
        try:
            return await self.client(request)
        finally:
            self.check()


def unknown():
    return rpc.NetworkError("Telegram may have changed these settings. Read them again before retrying.",
                            reason="outcome_unknown", retry_safe=False)


def base_rule(rules):
    # Each platform exception changes the meaning of this vector and cannot be
    # round-tripped through the scalar wire setting. Recognize only exact simple
    # vectors (Telegram also uses a trailing fallback deny after allow contacts).
    for value, (output, _) in AUDIENCES.items():
        if len(rules) == 1 and type(rules[0]) is output:
            return value
    if [type(rule) for rule in rules] == [tl.PrivacyValueAllowContacts, tl.PrivacyValueDisallowAll]:
        return "contacts"
    return None


async def read_rule(operation, constructor):
    answer = await operation.call(functions.account.GetPrivacyRequest(constructor()))
    if type(answer) is not tl.account.PrivacyRules or type(answer.rules) is not list:
        raise rpc.Internal("Telegram returned an invalid privacy setting.")
    return base_rule(answer.rules)


async def privacy_get(operation):
    rules = []
    for key, (constructor, label, choices) in PRIVACY.items():
        try:
            value = await read_rule(operation, constructor)
        except tg.PrivacyKeyInvalidError:
            continue
        if value is not None:
            rules.append(dto.PrivacyRule(key=key, label=label, value=value,
                                         choices=list(choices if value in choices else (value,))))
    return dto.PrivacyGetResult(rules=rules)


async def privacy_set(operation, params):
    entry = PRIVACY.get(params.key)
    if entry is None or params.value not in entry[2]:
        raise rpc.InvalidParams("Telegram does not support this privacy choice.", field="value")
    constructor, _, choices = entry
    current = await read_rule(operation, constructor)
    if current not in choices:
        raise rpc.NotSupported("Manage this privacy rule and its exceptions in Telegram.", capability="privacy")
    if current == params.value:
        return
    rules = [AUDIENCES[params.value][1]()]
    try:
        answer = await operation.call(functions.account.SetPrivacyRequest(constructor(), rules), write=True)
    except (tg.PrivacyKeyInvalidError, tg.PrivacyValueInvalidError):
        operation.rejected = True
        raise rpc.InvalidParams("Telegram rejected this privacy choice.", field="value") from None
    if type(answer) is not tl.account.PrivacyRules or base_rule(answer.rules) != params.value:
        raise unknown()


async def get_password(operation):
    answer = await operation.call(functions.account.GetPasswordRequest())
    if type(answer) is not tl.account.Password or type(answer.has_password) is not bool or type(answer.has_recovery) is not bool or type(answer.has_secure_values) is not bool:
        raise rpc.Internal("Telegram returned an invalid password status.")
    return answer


def bounded(value, field, limit):
    try:
        if value is None or type(value) is str and len(value.encode()) <= limit:
            return
    except UnicodeError:
        pass
    raise rpc.InvalidParams("This field is too long or contains invalid text.", field=field)


def two_factor_limit(status):
    if status.has_secure_values:
        return "passport"
    if status.email_unconfirmed_pattern is not None:
        return "pending_email"
    if type(status.new_algo) is not PASSWORD_ALGO or status.has_password and type(status.current_algo) is not PASSWORD_ALGO:
        return "algorithm"
    return None


async def two_factor_get(operation):
    result = await get_password(operation)
    hint = result.hint
    if hint is not None and (type(hint) is not str or len(hint.encode()) > 1024):
        raise rpc.Internal("Telegram returned an invalid password hint.")
    return {"enabled": result.has_password, "hint": hint, "has_recovery_email": result.has_recovery,
            "ext": {"telegram": {"two_factor_limit": two_factor_limit(result)}}}


def password_request(status, current, new, hint, email):
    check = password.compute_check(status, current) if current else tl.InputCheckPasswordEmpty()
    algo = copy(status.new_algo)
    algo.salt1 += os.urandom(32)
    digest = password.compute_digest(algo, new) if new else b""
    return functions.account.UpdatePasswordSettingsRequest(check, tl.account.PasswordInputSettings(
        new_algo=algo, new_password_hash=digest, hint=hint, email=email))


async def confirm_email(operation, length):
    if type(length) is not int or not 1 <= length <= 32:
        raise unknown()
    flow = operation.account.flow(FLOW)
    operation.email_flow = flow
    operation.account.data["account_controls_email_flow"] = flow
    expires = datetime.now(UTC) + timedelta(seconds=42)
    error = None
    async with asyncio.timeout(42):
        while True:
            operation.check()
            code = await flow.ask("email_code", title="Confirm recovery email", error=error,
                                  min_length=length, max_length=length, expires_at=expires)
            if len(code) == length and code.isascii() and code.isdecimal():
                try:
                    result = await operation.call(functions.account.ConfirmPasswordEmailRequest(code), write=True)
                except tg.CodeInvalidError:
                    pass
                else:
                    if result is not True:
                        raise unknown()
                    return
            error = "Telegram rejected that code. Check it and try again."


async def two_factor_set(operation, params):
    current, new, email = params.current_password or None, params.new_password or None, params.email or None
    status = await get_password(operation)
    limitation = two_factor_limit(status)
    if limitation is not None:
        raise rpc.NotSupported("Manage these two-step verification settings in Telegram.", capability=FLOW)
    if status.has_password != bool(current):
        raise rpc.InvalidParams("Provide the current password only when two-step verification is on.", field="current_password")
    if new is None and (params.hint or email):
        raise rpc.InvalidParams("A new password is required for a hint or recovery email.", field="new_password")
    if new is None and current is None:
        return
    if new is not None and params.hint == new:
        raise rpc.InvalidParams("The hint must differ from the password.", field="hint")
    request = await asyncio.to_thread(password_request, status, current, new, params.hint or "", email)
    try:
        result = await operation.call(request, write=True)
    except tg.EmailUnconfirmedError as challenge:
        if email is None:
            raise unknown() from None
        await confirm_email(operation, getattr(challenge, "code_length", None))
    except (tg.PasswordHashInvalidError, tg.EmailInvalidError, tg.SrpIdInvalidError, tg.SrpPasswordChangedError):
        operation.rejected = True
        raise rpc.InvalidParams("Telegram rejected these two-step verification settings.") from None
    else:
        if result is not True:
            raise unknown()
    confirmed = await get_password(operation)
    if confirmed.has_password != bool(new) or email is not None and (not confirmed.has_recovery or confirmed.email_unconfirmed_pattern is not None):
        raise unknown()


HANDLERS = {"privacy.get": privacy_get, "privacy.set": privacy_set,
            "two_factor.get": two_factor_get, "two_factor.set": two_factor_set}


async def invoke(plugin, account, client, params, method):
    sign_out.handler_admission(plugin, account, method)
    if params.account_id != account.id:
        raise rpc.InvalidParams(field="account_id")
    operation = Operation(plugin, account, client, method)
    operation.check()
    handler = HANDLERS[method]
    if method.endswith(".get"):
        try:
            return await handler(operation)
        except Exception as error:
            raise translated(error) from None
    if account.data.get("account_controls_write") is not None:
        raise rpc.Unavailable("A Telegram account settings change is already pending.")
    if method == "two_factor.set":
        for field, limit in (("current_password", 1024), ("new_password", 1024), ("hint", 1024), ("email", 320)):
            bounded(getattr(params, field), field, limit)

    async def perform():
        try:
            async with asyncio.timeout(55):
                return await handler(operation, params)
        except (Exception, asyncio.CancelledError) as error:
            if operation.dispatched and not operation.rejected:
                raise unknown() from None
            raise (rpc.Cancelled() if isinstance(error, asyncio.CancelledError) else translated(error)) from None
        finally:
            try:
                if operation.email_flow is not None and account.data.get("account_controls_generation") is operation.generation:
                    await operation.email_flow.done()
            finally:
                account.data.pop("account_controls_email_flow", None)
                account.data.pop("account_controls_write", None)

    task = asyncio.create_task(perform())
    account.data["account_controls_write"] = task
    task.add_done_callback(lambda done: None if done.cancelled() else done.exception())
    try:
        return await asyncio.shield(task)
    except asyncio.CancelledError:
        operation.cancelled = True
        if account.data.get("account_controls_write") is task and operation.email_flow is not None:
            operation.email_flow.cancel()
        raise (unknown() if operation.dispatched else rpc.Cancelled()) from None
