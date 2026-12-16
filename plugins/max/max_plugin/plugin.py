from __future__ import annotations

import asyncio
import hashlib
import json
import re
import secrets
from contextlib import ExitStack
from dataclasses import dataclass, field, replace
from datetime import datetime, timezone
from time import monotonic
from typing import Any, Callable

from contact_hub_sdk import (Account, AuthRequired, InvalidParams, NotFound, NotSupported, Plugin,
                             PluginError, Unavailable, current_request, method)
from contact_hub_sdk import types as T
from contact_hub_sdk import profile_update as profile_contract
from contact_hub_sdk.transport import Connection, RequestContext
from contact_hub_sdk.wire import from_wire, to_wire

from . import folders, groups, media, message_actions, profiles, scheduled_text, uploads, video_note, voice
from .adapter import PyMaxAdapter
from .settings import Settings
from .state import PrivateState


_STABLE_API = re.compile(r"1\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?")


def stable_api(value):
    match = _STABLE_API.fullmatch(value) if type(value) is str else None
    if match is None:
        return None
    try:
        return 1, int(match[1]), int(match[2])
    except ValueError:
        return None


def numeric_id(value: str, field: str) -> int:
    if not re.fullmatch(r"-?(0|[1-9][0-9]{0,19})", value):
        raise InvalidParams("MAX identifiers must be canonical integers", field=field)
    result = int(value)
    if not -(2**63) <= result < 2**63 or str(result) != value:
        raise InvalidParams("MAX identifier is out of range", field=field)
    return result


def failure(exc: Exception) -> PluginError:
    # Library exception messages can contain tokens, phone numbers or raw payloads.
    if isinstance(exc, PluginError):
        return exc
    if isinstance(exc, (ConnectionError, EOFError, TimeoutError, OSError)):
        return PluginError("MAX connection unavailable", code="NETWORK")
    if getattr(exc, "error", None) in {"FAIL_LOGIN_TOKEN", "FAIL_LOGOUT_ALL"}:
        return AuthRequired("MAX session was revoked; sign in again")
    return PluginError("MAX operation failed; restart sign-in or retry the account")


def correlated_confirmation(message: dict, client_id: str) -> dict:
    """Correlate only an authoritative confirmation with its exact request ID."""
    ext = dict(message.get("ext") or {})
    ext["max"] = {**(ext.get("max") or {}), "client_id": client_id}
    return {**message, "ext": ext}


def bare_reply(params: T.MessagesSendParams) -> bool:
    return params.reply_to is not None and params.reply_to.quote_text is None and params.reply_to.quote_offset is None


def reply_confirmation(message: Any, chat_id: str, reply_to: str) -> bool:
    """Inspect the observed DTO before correlation, including old journal receipts."""
    if not isinstance(message, dict):
        return False
    reply = message.get("reply_to")
    try:
        from_wire(T.Message, message)
        numeric_id(message["id"], "message_id")
    except Exception:
        return False
    return (message.get("chat_id") == chat_id and message.get("direction") == "out"
            and message.get("topic_id") is None
            and (message.get("is_scheduled") is None or message.get("is_scheduled") is False)
            and isinstance(reply, dict) and reply.get("message_id") == reply_to
            and reply.get("chat_id") == chat_id)


def scheduled_confirmation(message: Any, params: T.MessagesSendParams, millis: int, sender: str) -> bool:
    if not isinstance(message, dict):
        return False
    try:
        item = from_wire(T.Message, message)
        numeric_id(item.id, "message_id")
    except Exception:
        return False
    return (item.chat_id == params.chat_id and item.direction == "out" and item.topic_id is None
            and item.sender_id == sender and item.is_scheduled is True and item.sent_at == scheduled_text.fire_time(millis)
            and item.text == params.text and item.media is None and item.forward_from is None
            and (item.reply_to is None if params.reply_to is None else
                 item.reply_to is not None and item.reply_to.chat_id == params.chat_id
                 and item.reply_to.message_id == params.reply_to.message_id))


@dataclass(frozen=True)
class LeaveProof:
    context: RequestContext
    read_id: int
    token: str
    deadline: float
    observation: groups.LeaveObservation
    native_current: Callable[[], None]


@dataclass(frozen=True)
class ProfileReview:
    read: RequestContext
    proof: str
    fields: profiles.OwnFields
    generation: int
    adapter: Any
    user: int
    deadline: float

    def tuple(self) -> dict:
        return {"proof_id": self.proof, "read_id": self.read.id}


@dataclass(frozen=True)
class JoinProof:
    connection: Connection
    read_id: int
    deadline: float
    link: bytes
    observation: groups.JoinObservation
    native_current: Callable[[], None]


@dataclass(frozen=True)
class CreationProof:
    connection: Connection
    read_id: int
    deadline: float
    title: str
    contact: groups.CreateContact
    native_current: Callable[[], None]


@dataclass
class Runtime:
    store: PrivateState
    settings: Settings
    adapter: Any = None
    task: asyncio.Task | None = None
    ready: bool = False
    revoked: bool = False
    send_lock: asyncio.Lock = field(default_factory=asyncio.Lock)
    mutation_lock: asyncio.Lock = field(default_factory=asyncio.Lock)
    auth_lock: asyncio.Lock = field(default_factory=asyncio.Lock)
    live: bool = False
    events: list = field(default_factory=list)
    generation: int = 0
    fatal: PluginError | None = None
    fatal_event: asyncio.Event = field(default_factory=asyncio.Event)
    profile_reads: int = 0
    profile_generation: int = 0
    profile_review: ProfileReview | None = None
    profile_update_task: asyncio.Task | None = None
    recent_tasks: set[asyncio.Task] = field(default_factory=set)
    media_tasks: set[asyncio.Task] = field(default_factory=set)
    leave_generation: int = 0
    leave_proof: LeaveProof | None = None
    join_generation: int = 0
    join_proof: JoinProof | None = None
    creation_generation: int = 0
    creation_proof: CreationProof | None = None

    def invalidate_leave(self) -> None:
        self.leave_generation += 1
        self.leave_proof = None

    def invalidate_join(self) -> None:
        self.join_generation += 1
        self.join_proof = None

    def invalidate_creation(self) -> None:
        self.creation_generation += 1
        self.creation_proof = None


class MaxPlugin(Plugin):
    version = "0.1.0"
    api_version = "1.20.0"
    # Required send/recent/auth have handlers. Full chat/history reconciliation
    # cannot be promised from timestamp-only library pages; those caps stay absent.
    capabilities: dict[str, Any] = {"auth.interactive": True, "delete": True, "delete.for_me": True,
                                    "edit": True, "send.entities": {"types": []},
                                    "profile": True, "contacts.info": True, "messages.get": True,
                                    "media.download": True, "avatars": True, "send.as_file": True,
                                    "read_receipts": True, "profile.edit": True, "profile.photos": True, "privacy": True,
                                    "lookup.phone": True, "contacts.edit": True,
                                    "chat.get": True, "chat.flags": True, "chat.mute": True, "folders": True, "folders.matching": True,
                                    "folders.manage": True, "folders.edit": True, "folders.rules": True,
                                    "group.edit": True, "group.permissions": {"keys": list(groups.PERMISSIONS)},
                                    "group.create": {"kinds": ["group"]}, "group.join_by_link": True,
                                    "group.invite_link": True, "chat.leave": True, "members": True,
                                    "members.search": True, "forward": True, "pin": True, "unpin": True, "pins.list": True,
                                    "reactions.set": {"max": 1}, "polls.vote": True, "polls.close": True,
                                    "polls.create": {"quiz": False, "multiple": True, "anonymous": True,
                                                     "max_options": message_actions.MAX_POLL_OPTIONS},
                                    "send.file": {"max_bytes": uploads.MAX_UPLOAD_BYTES, "mp4_video": True,
                                                  "source_release": "on_success"}}

    def __init__(self, adapter_factory: Callable = PyMaxAdapter, *, retry_delay: float = 1):
        self.adapter_factory = adapter_factory
        self.retry_delay = retry_delay
        super().__init__()

    def _reviewed_groups_enabled(self) -> bool:
        return (self.core_api_version is not None and self.core_api_version[0] == 1
                and self.core_api_version[1] >= 17 and self.manifest is not None
                and self.manifest.id == "max" and self.manifest.api_version == self.api_version)

    def _reviewed_creation_enabled(self) -> bool:
        return (self.core_api_version is not None and self.core_api_version[0] == 1
                and self.core_api_version[1] >= 18 and self.manifest is not None
                and self.manifest.id == "max" and self.manifest.api_version == self.api_version)

    def get_capabilities(self) -> dict[str, Any]:
        capabilities = super().get_capabilities()
        if self._bounded_media_enabled():
            capabilities[media.BOUNDED_CAPABILITY] = True
        if self._bounded_http_media_enabled():
            capabilities[media.HTTP_BOUNDED_CAPABILITY] = True
        if self._scheduled_text_enabled():
            capabilities["send.schedule"] = True
        if self._voice_enabled():
            capabilities["send.voice"] = True
        if self._video_note_enabled():
            capabilities["send.video_note"] = True
        if self._albums_enabled():
            capabilities["send.album"] = {"max": media.MAX_ALBUM_ITEMS, "layout": "single_message"}
            capabilities["media.attachments"] = True
        if self._reviewed_groups_enabled():
            capabilities["chat.leave"] = {"review_profile": 2, "delete": False,
                                         "kinds": ["basicGroup", "broadcast"]}
            capabilities["group.join_by_link"] = {"review_profile": 2}
            capabilities["group.join_by_link.preview"] = True
        if self._reviewed_creation_enabled():
            capabilities["group.create"] = {"kinds": ["group"], "review_profile": 2}
            capabilities["group.create.preview"] = True
        core = self.core_api_version
        if (core is not None and core[0] == 1 and core[1] >= 17
                and self.manifest is not None and self.manifest.api_version == self.api_version
                and self.adapter_factory is PyMaxAdapter):
            capabilities["profile.edit"] = {"review_profile": 1, "fields": ["first_name", "last_name", "bio"]}
        if (core is not None and core[0] == 1 and core[1] >= 18
                and self.manifest is not None and self.manifest.id == "max"
                and self.manifest.api_version == self.api_version
                and self.adapter_factory is PyMaxAdapter):
            capabilities["history.sample_before"] = True
        return capabilities

    def _native_adapter_enabled(self) -> bool:
        return (self.core_api_version is not None and self.core_api_version[0] == 1
                and self.manifest is not None and self.manifest.id == "max"
                and self.manifest.api_version == self.api_version and self.adapter_factory is PyMaxAdapter)

    def _bounded_media_enabled(self) -> bool:
        if not self._native_adapter_enabled() or self.init_params is None:
            return False
        core = stable_api(self.init_params.api_version)
        own = stable_api(self.api_version)
        return (core is not None and own is not None and core == self.core_api_version
                and core >= (1, 19, 0) and own >= (1, 19, 0))

    def _bounded_http_media_enabled(self) -> bool:
        return (self._bounded_media_enabled() and self.core_api_version >= (1, 20, 0)
                and stable_api(self.api_version) >= (1, 20, 0))

    def _scheduled_text_enabled(self) -> bool:
        return self._native_adapter_enabled() and scheduled_text.supported()

    def _voice_enabled(self) -> bool:
        return self._native_adapter_enabled() and voice.supported()

    def _video_note_enabled(self) -> bool:
        return self._native_adapter_enabled() and video_note.supported()

    def _albums_enabled(self) -> bool:
        core = self.core_api_version
        return (core is not None and core[0] == 1 and core[1] >= 18
                and self.manifest is not None and self.manifest.id == "max"
                and self.manifest.api_version == self.api_version and self.adapter_factory is PyMaxAdapter)

    @staticmethod
    def _invalidate_profile(account: Account) -> None:
        state = account.data.get("max")
        if state is not None:
            state.profile_generation += 1
            state.profile_review = None

    async def _on_request(self, ctx: RequestContext) -> dict[str, Any]:
        ident = ctx.raw_params.get("account_id")
        account = self.accounts.get(ident) if isinstance(ident, str) else None
        groups_reviewed = self._reviewed_groups_enabled()
        creation_reviewed = self._reviewed_creation_enabled()
        if (groups_reviewed or creation_reviewed) and ctx.method not in {"initialize", "ping"}:
            scoped = account is not None
            accounts = (account,) if scoped else self.accounts.values()
            for owner in accounts:
                state = owner.data.get("max")
                if state is None:
                    continue
                if groups_reviewed and not (scoped and ctx.method == "chats.leave" and ctx.raw_params.get("review") is not None):
                    state.invalidate_leave()
                if groups_reviewed and not (scoped and ctx.method == "group.join_by_link"):
                    state.invalidate_join()
                if creation_reviewed and (
                    ctx.method in {"account.start", "account.stop", "contacts.set", "group.preview_create"}
                    or ctx.method == "group.create" and not (scoped and ctx.max_create_exact)
                ):
                    state.invalidate_creation()
        if account is not None and ctx.method in {"contacts.info", "contacts.set", "lookup.phone", "chats.leave"}:
            self._invalidate_profile(account)
        return await super()._on_request(ctx)

    async def on_account_start(self, account: Account) -> None:
        settings = Settings.parse(account.settings, account.secrets)
        try:
            store = PrivateState(account.state_dir, account.id)
        except BlockingIOError:
            raise InvalidParams("MAX state directory is already in use", field="state_dir") from None
        except PluginError:
            raise
        except Exception:
            raise InvalidParams("Cannot open MAX private state", field="state_dir") from None
        state = Runtime(store, settings)
        account.data["max"] = state
        state.task = account.spawn(self._background(account), name="max:connect")

    async def _close(self, state: Runtime) -> None:
        state.invalidate_leave()
        state.invalidate_join()
        state.invalidate_creation()
        state.ready = False
        state.live = False
        state.events.clear()
        state.generation += 1
        state.profile_generation += 1
        state.profile_review = None
        for task in state.recent_tasks | state.media_tasks:
            task.cancel()
        adapter, state.adapter = state.adapter, None
        if adapter is not None:
            try:
                await asyncio.wait_for(adapter.close(), timeout=1)
            except (Exception, asyncio.CancelledError):
                # Cleanup is bounded. Session writes are already durable/atomic.
                pass
        update = state.profile_update_task
        if update is not None:
            await asyncio.gather(asyncio.shield(update), return_exceptions=True)

    async def _cancel_background(self, state: Runtime) -> None:
        task, state.task = state.task, None
        if task is not None and not task.done():
            task.cancel()
            await asyncio.gather(task, return_exceptions=True)
        await self._close(state)

    async def on_account_stop(self, account: Account) -> None:
        state = account.data.get("max")
        if state is not None:
            await self._cancel_background(state)
            state.store.release()

    def _typing_live(self, account: Account, state: Runtime) -> bool:
        return (state.live and state.ready and not state.revoked and state.fatal is None
                and account.running and account.state == "connected" and self.accounts.get(account.id) is account)

    async def _event(self, account: Account, kind: str, data: Any, generation: int) -> None:
        state: Runtime | None = account.data.get("max")
        if state is None or generation != state.generation or state.fatal is not None:
            return
        if kind == "typing":
            # Never buffer ephemeral activity into a later connected interval.
            if self._typing_live(account, state):
                sender, chat, expires_at = data
                await account.presence(sender, chat_id=chat, action="typing", expires_at=expires_at, live=True)
            return
        if not state.live:
            if len(state.events) >= 1000:
                # PyMax catches callback exceptions, so the owner must observe a
                # durable failure latch independently of the callback return.
                state.fatal = PluginError("MAX initial event buffer overflow; restart the account")
                state.fatal_event.set()
                return
            state.events.append((kind, data))
            return
        await self._deliver_event(account, kind, data, live=True)

    async def _deliver_event(self, account: Account, kind: str, data: Any, *, live: bool = False) -> None:
        if kind == "message":
            await account.messages_upsert([data], live=live)
        elif kind == "conversation":
            await account.conversations_upsert([data])
        elif kind == "deleted":
            await account.messages_deleted(data[1], chat_id=data[0])

    async def _connect(self, account: Account, mode: str, interactive: bool) -> None:
        state: Runtime = account.data["max"]
        state.generation += 1
        generation = state.generation
        state.fatal = None
        state.fatal_event.clear()
        async def deliver(kind, data):
            if account.data.get("max") is state and state.adapter is adapter:
                await self._event(account, kind, data, generation)

        adapter = self.adapter_factory(account, state.store, state.settings, deliver)
        state.adapter = adapter
        if type(adapter) is PyMaxAdapter:
            adapter.bind_typing_readiness(
                lambda: account.data.get("max") is state and state.adapter is adapter
                and state.generation == generation and self._typing_live(account, state)
            )
        await state.adapter.connect(mode, interactive)
        self._check_initial_events(state)
        me, contacts, chats, messages = await self._snapshot(state)
        self._check_initial_events(state)
        # Login data is a snapshot, not proof of complete enumeration. Never send
        # conversations.synced, which could delete chats missing from this page.
        for rows, emit in ((contacts, account.contacts_upsert), (chats, account.conversations_upsert),
                           (messages, account.messages_upsert)):
            for offset in range(0, len(rows), 100):
                self._check_initial_events(state)
                await emit(rows[offset:offset + 100], ack=True)
                self._check_initial_events(state)
        while state.events:
            self._check_initial_events(state)
            kind, data = state.events.pop(0)
            await self._deliver_event(account, kind, data)
        self._check_initial_events(state)
        state.live = True
        state.ready = True
        await account.status("connected", me=me)

    async def _snapshot(self, state: Runtime) -> tuple:
        # Discovery now contains paced server reads. Keep them owned by this
        # account task, and cancel immediately on the latched callback overflow.
        snapshot = asyncio.create_task(state.adapter.snapshot())
        overflow = asyncio.create_task(state.fatal_event.wait())
        try:
            await asyncio.wait({snapshot, overflow}, return_when=asyncio.FIRST_COMPLETED)
            self._check_initial_events(state)
            return await snapshot
        finally:
            for task in (snapshot, overflow):
                if not task.done():
                    task.cancel()
            await asyncio.gather(snapshot, overflow, return_exceptions=True)

    @staticmethod
    def _check_initial_events(state: Runtime) -> None:
        if state.fatal is not None:
            raise state.fatal

    async def _background(self, account: Account) -> None:
        state: Runtime = account.data["max"]
        delay, was_live = self.retry_delay, False
        try:
            if not state.store.has_session or state.revoked:
                await account.status("auth_required")
                return
            mode = state.store.identity.get("mode")
            if mode not in {"phone_code", "qr"}:
                await account.status("error", detail="MAX session mode is missing")
                return
            while True:
                await account.status("connecting", reconnecting=was_live)
                try:
                    await self._connect(account, mode, False)
                    was_live = True
                    delay = self.retry_delay
                    await state.adapter.wait_closed()
                    raise ConnectionError()
                except asyncio.CancelledError:
                    raise
                except Exception as exc:
                    error = failure(exc)
                    await self._close(state)
                    if error.code == "AUTH_REQUIRED":
                        state.revoked = True
                        await account.status("auth_required", detail=error.message)
                        return
                    if error.code != "NETWORK":
                        await account.status("error", detail=error.message)
                        return
                    await account.status("unavailable", detail=error.message, reconnecting=was_live)
                    await asyncio.sleep(delay)
                    delay = min(max(delay * 2, self.retry_delay), 60)
        finally:
            await self._close(state)

    @method("auth.begin")
    async def auth_begin(self, account: Account, params: T.AuthBeginParams) -> dict:
        state: Runtime = account.data["max"]
        if params.method not in {"phone_code", "qr"}:
            raise NotSupported("MAX supports phone code and QR sign-in")
        if state.ready:
            raise InvalidParams("MAX account is already connected", field="method")
        if state.store.has_session and not state.revoked:
            raise InvalidParams("A MAX session already exists; restart the account", field="method")
        account.auth.start(self.on_auth_begin(account, params.method))
        return {}

    @method("auth.cancel")
    async def auth_cancel(self, account: Account, params: T.AuthCancelParams) -> dict:
        if params.flow != "sign_in":
            raise NotSupported("MAX supports the sign_in auth flow only")
        if account.auth.running:
            account.auth.cancel()
            await self.on_auth_cancel(account, params.flow)
            await account.status("auth_required")
        return {}

    async def on_auth_begin(self, account: Account, mode: str) -> None:
        state: Runtime = account.data["max"]
        async with state.auth_lock:
            await self._authenticate(account, mode)

    async def _authenticate(self, account: Account, mode: str) -> None:
        state: Runtime = account.data["max"]
        if mode not in {"phone_code", "qr"}:
            raise NotSupported("MAX supports phone code and QR sign-in")
        if state.ready:
            return
        await self._cancel_background(state)
        if state.store.has_session:
            if not state.revoked:
                raise InvalidParams("A MAX session already exists; restart the account", field="method")
            data = state.store.read("session.json")
            await state.store.delete_session(data["token"])
        try:
            await account.status("connecting")
            await self._connect(account, mode, True)
            state.revoked = False
            await account.auth.done("Signed in to MAX")
            state.task = account.spawn(self._watch(account), name="max:watch")
        except asyncio.CancelledError:
            await self._close(state)
            raise
        except Exception as exc:
            await self._close(state)
            error = failure(exc)
            await account.status("auth_required", detail=error.message)

    async def _watch(self, account: Account) -> None:
        state: Runtime = account.data["max"]
        try:
            await state.adapter.wait_closed()
        finally:
            await self._close(state)
        await self._background(account)

    async def on_auth_cancel(self, account: Account, flow: str) -> None:
        if flow == "sign_in":
            state: Runtime = account.data["max"]
            async with state.auth_lock:
                await self._cancel_background(state)

    def _ready(self, account: Account) -> Runtime:
        state: Runtime = account.data["max"]
        if not state.ready:
            if account.state == "auth_required":
                raise AuthRequired()
            raise Unavailable()
        return state

    async def _profile_read(self, account: Account, user_id: int | None, *, review: RequestContext | None = None) -> dict:
        state = self._ready(account)
        adapter, generation = state.adapter, state.generation
        me = getattr(adapter, "me", None)
        if adapter is None or type(me) is not int or not 0 < me < 2**63:
            raise AuthRequired("MAX profile owner is unavailable")
        target = me if user_id is None else user_id
        if state.profile_reads >= 4:
            raise Unavailable("Too many MAX profile reads are active")
        state.profile_reads += 1
        admission = state.profile_generation
        deadline = asyncio.get_running_loop().time() + 60

        def current() -> None:
            if (account.data.get("max") is not state or not account.running or account.state != "connected"
                    or not state.ready or state.revoked or state.fatal is not None
                    or state.adapter is not adapter or state.generation != generation
                    or type(getattr(adapter, "me", None)) is not int or adapter.me != me):
                raise Unavailable("MAX profile account changed during the read")

        try:
            current()
            fields = None
            async with asyncio.timeout(state.settings.request_timeout):
                if review is None:
                    profile = await adapter.profile(target)
                else:
                    profile, fields = await adapter.own_profile_observation()
            current()
            if (not isinstance(profile, T.Profile) or profile.user_id != str(target)
                    or not isinstance(profile.display_name, str) or not profile.display_name.strip()):
                raise PluginError("MAX did not confirm the requested profile")
            if (review is not None and fields is not None and not review.cancelled
                    and state.profile_generation == admission and state.profile_update_task is None):
                original = ProfileReview(review, secrets.token_hex(32), fields, generation, adapter, me, deadline)
                metadata = {"version": 1, "can_edit": True, **original.tuple(), "fields": fields.review_fields()}
                profile_contract.validate_wire("ProfileUpdateMetadata", metadata)
                state.profile_review = original
                profile = replace(profile, ext={**(profile.ext or {}), "max": {"profile_update": metadata}})
            return {"profile": profile}
        except Exception as exc:
            raise failure(exc) from None
        finally:
            state.profile_reads -= 1

    @method("profile.get")
    async def profile(self, account: Account, params: T.ProfileGetParams) -> dict:
        self._invalidate_profile(account)
        context = current_request()
        if (context is None or context.conn is not self._conn or not context.original_profile_read
                or not isinstance(self.get_capabilities().get("profile.edit"), dict)):
            context = None
        return await self._profile_read(account, None, review=context)

    @method("contacts.info")
    async def contact_info(self, account: Account, params: T.ContactsInfoParams) -> dict:
        user = numeric_id(params.user_id, "user_id")
        if user <= 0:
            raise InvalidParams("MAX user identifiers must be positive", field="user_id")
        return await self._profile_read(account, user)

    def _operation_owner(self, account: Account, state: Runtime):
        adapter, generation = state.adapter, state.generation
        me = getattr(adapter, "me", None)
        if type(me) is not int or not 0 < me < 2**63:
            raise AuthRequired("MAX account identity is unavailable")

        def current():
            if (account.data.get("max") is not state or not account.running or account.state != "connected"
                    or not state.ready or state.revoked or state.fatal is not None
                    or state.adapter is not adapter or state.generation != generation
                    or type(getattr(adapter, "me", None)) is not int or adapter.me != me):
                raise Unavailable("MAX account changed during the operation")

        current()
        return adapter, current

    async def _media_read(self, account: Account, operation, *, timeout=None):
        state = self._ready(account)
        adapter, current = self._operation_owner(account, state)
        if len(state.media_tasks) >= 4:
            raise Unavailable("Too many MAX media or message reads are active")
        abandoned = False

        def active():
            if abandoned:
                raise Unavailable("MAX read was abandoned")
            current()

        task = asyncio.create_task(operation(adapter, active), name="max:media-read")
        state.media_tasks.add(task)

        def finished(done):
            state.media_tasks.discard(done)
            if not done.cancelled():
                done.exception()

        task.add_done_callback(finished)
        try:
            async with asyncio.timeout(timeout or state.settings.request_timeout):
                result = await asyncio.shield(task)
            current()
            return result
        except Exception as exc:
            raise failure(exc) from None
        finally:
            abandoned = True
            if not task.done():
                task.cancel()

    @method("messages.get")
    async def get_message(self, account: Account, params: T.ChatMessageParams) -> dict:
        chat = numeric_id(params.chat_id, "chat_id")
        mid = numeric_id(params.message_id, "message_id")

        async def read(adapter, current):
            current()
            result = await adapter.get_message(chat, mid)
            if result is not None and (result.id != params.message_id or result.chat_id != params.chat_id):
                raise PluginError("MAX returned another message")
            return {"message": result}

        return await self._media_read(account, read)

    @method("media.download")
    async def download(self, account: Account, params: T.MediaDownloadParams):
        chat = numeric_id(params.chat_id, "chat_id")
        mid = numeric_id(params.message_id, "message_id")
        if params.what not in {"full", "thumb"}:
            raise InvalidParams(field="what")
        maximum = params.max_bytes
        if maximum is not None:
            if not self._bounded_media_enabled():
                raise NotSupported(capability=media.BOUNDED_CAPABILITY)
            if type(maximum) is not int or not 1 <= maximum <= media.MAX_DOWNLOAD_BYTES:
                raise InvalidParams(field="max_bytes")
            if params.what != "full":
                raise InvalidParams("A download size limit requires the full attachment", field="what")
        attachment = params.attachment_id
        bounded_http = maximum is not None and self._bounded_http_media_enabled()
        if attachment is not None:
            if maximum is not None and not bounded_http:
                raise NotSupported(capability=media.HTTP_BOUNDED_CAPABILITY)
            kind, separator, ident = attachment.partition(":")
            if not separator or kind not in {"photo", "video"}:
                raise InvalidParams("Select an original MAX album item", field="attachment_id")
            if numeric_id(ident, "attachment_id") == 0:
                raise InvalidParams("Select an original MAX album item", field="attachment_id")
            if not self._albums_enabled():
                raise NotSupported("MAX album downloads require API 1.18")

        async def transfer(adapter, current):
            current()
            if bounded_http:
                if type(adapter) is not PyMaxAdapter:
                    raise NotSupported(capability=media.HTTP_BOUNDED_CAPABILITY)
                source = await adapter.media_source(chat, mid, params.what, attachment_id=attachment,
                                                    max_bytes=maximum, bounded_http=True)
            elif maximum is not None:
                source = await adapter.media_source(chat, mid, params.what, max_bytes=maximum)
            elif attachment is None:
                source = await adapter.media_source(chat, mid, params.what)
            else:
                source = await adapter.media_source(chat, mid, params.what, attachment_id=attachment)
            current()

            async def progress(done, total):
                await account.progress(done, total, direction="download")

            result = await media.download(account.cache_dir, source, current, progress, max_bytes=maximum)
            current()
            # The App attaches a full download to its original target after
            # verifying the held cache file and message revision itself.
            if attachment is not None:
                return replace(result, attachment_id=attachment)
            if params.what == "thumb":
                await account.media_ready(params.chat_id, params.message_id, thumb_path=result.path)
            return result

        return await self._media_read(account, transfer, timeout=360)

    @method("avatars.download")
    async def avatar(self, account: Account, params: T.AvatarsDownloadParams) -> T.PathResult:
        ident = numeric_id(params.id, "id")
        if params.kind not in {"chat", "user"} or params.kind == "user" and ident <= 0:
            raise InvalidParams("Invalid MAX avatar target", field="id")
        if params.size not in {None, "small", "big"}:
            raise InvalidParams(field="size")

        async def transfer(adapter, current):
            current()
            source = await adapter.avatar_source(params.kind, ident, params.size)
            current()
            if source is None:
                return T.PathResult()
            result = await media.download(account.cache_dir, source, current)
            current()
            await account.avatar_ready(params.kind, params.id, result.path)
            return T.PathResult(path=result.path)

        return await self._media_read(account, transfer)

    @method("profile.photos")
    async def profile_photos(self, account: Account, params: T.ProfilePhotosParams):
        user = numeric_id(params.user_id, "user_id")
        if user <= 0 or params.limit not in {None, 1}:
            raise InvalidParams("MAX profile photo reads return the newest photo for one user")

        async def transfer(adapter, current):
            current()
            source = await adapter.profile_photo_source(user)
            current()
            if source is None:
                return {"paths": []}
            result = await media.download(account.cache_dir, source, current)
            current()
            return {"paths": [result.path]}

        return await self._media_read(account, transfer)

    async def _confirmed_mutation(self, account: Account, operation):
        state = self._ready(account)
        adapter, current = self._operation_owner(account, state)
        started = False

        def dispatch():
            nonlocal started
            current()
            if started:
                raise PluginError("MAX mutation cannot be dispatched twice")
            started = True

        async with state.mutation_lock:
            current()
            try:
                result = await operation(adapter, dispatch)
                current()
                return result
            except (Exception, asyncio.CancelledError) as exc:
                if started:
                    raise PluginError("MAX mutation outcome is unknown; automatic retry is unsafe", code="NETWORK",
                                      outcome="unknown", retry_safe=False) from None
                if isinstance(exc, asyncio.CancelledError):
                    raise
                error = failure(exc)
                if error.code in {"NETWORK", "TIMEOUT", "INTERNAL"}:
                    raise Unavailable("MAX mutation preflight could not be verified") from None
                raise error from None

    @method("lookup.phone")
    async def lookup_phone(self, account: Account, params: T.LookupPhoneParams):
        if not re.fullmatch(r"\+?[1-9][0-9]{0,14}", params.phone):
            raise InvalidParams("Enter an international phone number", field="phone")

        async def read(adapter, current):
            current()
            try:
                return {"contact": await adapter.lookup_phone(params.phone)}
            except NotFound:
                return {"contact": None}

        return await self._media_read(account, read)

    @method("contacts.set")
    async def set_contact(self, account: Account, params: T.ContactsSetParams) -> dict:
        ident = numeric_id(params.user_id, "user_id")
        if ident <= 0:
            raise InvalidParams(field="user_id")
        if params.phone is not None:
            raise NotSupported("MAX contact changes cannot replace a phone number")
        names = {wire: value for wire, value in (("firstName", params.first_name), ("lastName", params.last_name))
                 if value is not None}
        if any(len(value.encode()) > 256 or "\0" in value for value in names.values()):
            raise InvalidParams("Invalid MAX contact name")

        async def change(adapter, dispatch):
            await adapter.set_contact(ident, params.add, names, dispatch)
            return {}

        return await self._confirmed_mutation(account, change)

    @method("profile.update")
    async def update_profile(self, account: Account, params: T.ProfileUpdateParams):
        state = account.data.get("max")
        original = state.profile_review if state is not None else None
        self._invalidate_profile(account)
        if params.username is not None or params.photo_path is not None or params.remove_photo is not None:
            raise NotSupported("This MAX profile operation supports names and bio")
        fields = {}
        for name, value, limit in (("firstName", params.first_name, 64), ("lastName", params.last_name, 64),
                                   ("description", params.bio, 255)):
            if value is not None:
                if len(value.encode("utf-16-le")) > limit * 2 or "\0" in value or name == "firstName" and not value.strip():
                    raise InvalidParams("Invalid MAX profile text")
                fields[name] = value
        if not fields:
            raise InvalidParams("No MAX profile fields to update")

        context = current_request()
        if context is not None and "review" in context.raw_params:
            if not isinstance(self.get_capabilities().get("profile.edit"), dict):
                raise NotSupported("MAX reviewed profile editing is unavailable")
            if (context.conn is not self._conn or state is None or original is None
                    or original.read.conn is not context.conn or original.tuple() != context.raw_params["review"]
                    or not original.read.profile_read_published or state.profile_update_task is not None):
                raise Unavailable("The original MAX profile review is unavailable")
            return await self._update_reviewed_profile(account, state, original, context, fields)

        async def change(adapter, dispatch):
            return {"profile": await adapter.update_profile(fields, dispatch)}

        return await self._confirmed_mutation(account, change)

    async def _update_reviewed_profile(self, account, state, original, context, fields):
        admission = state.profile_generation
        loop = asyncio.get_running_loop()
        abandoned = False
        dispatched = False

        def verify(adapter):
            if (abandoned or context.cancelled or not original.read.profile_read_published
                    or loop.time() >= original.deadline or account.data.get("max") is not state
                    or state.profile_generation != admission or state.generation != original.generation
                    or adapter is not original.adapter or type(adapter.me) is not int or adapter.me != original.user):
                raise Unavailable("The original MAX profile changed")

        async def change(adapter, dispatch):
            def authorize():
                nonlocal dispatched
                verify(adapter)
                dispatch()
                dispatched = True

            verify(adapter)
            value = await adapter.update_profile(fields, authorize, reviewed=original.fields)
            verify(adapter)
            return {"profile": value, "profile_update": {"version": 1, **original.tuple()}}

        async def run():
            async with asyncio.timeout(min(state.settings.request_timeout, max(0, original.deadline - loop.time()))):
                return await self._confirmed_mutation(account, change)

        task = asyncio.create_task(run(), name="max:reviewed-profile")
        state.profile_update_task = task

        def finished(owned):
            if state.profile_update_task is owned:
                state.profile_update_task = None
            if not owned.cancelled():
                owned.exception()

        task.add_done_callback(finished)
        try:
            return await asyncio.shield(task)
        except asyncio.CancelledError:
            abandoned = True
            # The request may end while its real native work still owns the
            # mutation lane. Settle it before returning to SDK serialization.
            while not task.done():
                try:
                    await asyncio.shield(task)
                except asyncio.CancelledError:
                    continue
                except Exception:
                    break
            raise
        except (PluginError, TimeoutError):
            if dispatched:
                raise PluginError("MAX profile update outcome is unknown", code="NETWORK",
                                  outcome="unknown", retry_safe=False) from None
            detail = {"version": 1, **original.tuple(), "phase": "before_remote", "retry_safe": False}
            raise PluginError("The reviewed MAX profile did not change", code="INVALID_PARAMS",
                              profile_update=detail) from None

    @method("privacy.get")
    async def privacy_rules(self, account: Account, params: T.AccountParams):
        async def read(adapter, current):
            current()
            return {"rules": await adapter.privacy_rules()}

        return await self._media_read(account, read)

    @method("privacy.set")
    async def set_privacy(self, account: Account, params: T.PrivacySetParams):
        if params.key not in profiles.PRIVACY:
            raise NotSupported("MAX does not expose this privacy rule")

        async def change(adapter, dispatch):
            await adapter.set_privacy(params.key, params.value, dispatch)
            return {}

        return await self._confirmed_mutation(account, change)

    @method("read.send_receipt")
    async def read_receipt(self, account: Account, params: T.ReadSendReceiptParams):
        chat = numeric_id(params.chat_id, "chat_id")
        mid = numeric_id(params.max_message_id, "max_message_id")
        if params.topic_id is not None:
            raise NotSupported("MAX topic read receipts are unavailable")

        async def change(adapter, dispatch):
            unread = await adapter.send_read_receipt(chat, mid, dispatch)
            if unread is not None:
                await account.read_inbox(
                    params.chat_id, params.max_message_id, unread_count=unread, ack=True
                )
            return {}

        return await self._confirmed_mutation(account, change)

    @method("chats.get")
    async def get_chat(self, account: Account, params: T.ChatParams):
        ctx = current_request()
        state = self._ready(account)
        state.invalidate_leave()
        generation = state.leave_generation
        deadline = monotonic() + 60
        chat = numeric_id(params.chat_id, "chat_id")
        if ctx is not None and "x-max-created-group-member" in ctx.raw_params:
            member = ctx.raw_params["x-max-created-group-member"]
            if (not self._reviewed_creation_enabled() or ctx.conn is not self._conn or ctx.account is not account
                    or ctx.method != "chats.get" or type(ctx.id) is not int or not 0 < ctx.id < 2**63
                    or not isinstance(member, str)
                    or ctx.raw_params != {"account_id": account.id, "chat_id": params.chat_id,
                                          "x-max-created-group-member": member}):
                raise Unavailable("The original MAX group read is unavailable")
            selected = numeric_id(member, "user_id")

            async def read_created(adapter, current):
                current()
                return await adapter.get_created_group(chat, selected)

            return {"conversation": await self._media_read(account, read_created)}
        review = (self._reviewed_groups_enabled() and ctx is not None and ctx.conn is self._conn
                  and ctx.account is account and ctx.method == "chats.get"
                  and type(ctx.id) is int and 0 < ctx.id < 2**63
                  and ctx.raw_params == {"account_id": account.id, "chat_id": params.chat_id})

        async def read(adapter, current):
            current()
            if review:
                result, observed, native_current = await adapter.get_chat(chat, review_leave=True)
            else:
                result, observed, native_current = await adapter.get_chat(chat), None, None
            if result.id != params.chat_id:
                raise PluginError("MAX returned another conversation")
            return result, observed, native_current

        result, observed, native_current = await self._media_read(account, read)
        if (ctx is not None and not ctx.cancelled and observed is not None and native_current is not None
                and state.leave_generation == generation and monotonic() < deadline):
            original = LeaveProof(ctx, ctx.id, secrets.token_hex(32), deadline, observed, native_current)
            result.ext["max"]["chat_leave"] = {"version": 1, "can_leave": True, "kind": observed.kind,
                                                "peer_label": observed.title, "proof_id": original.token,
                                                "read_id": original.read_id}

            async def publish():
                if (not ctx.cancelled and account.data.get("max") is state
                        and state.leave_generation == generation and monotonic() < deadline):
                    state.leave_proof = original

            ctx.after_response(publish)
        return {"conversation": result}

    async def _edit_group(self, account, chat_id, field, value):
        chat = numeric_id(chat_id, "chat_id")

        async def change(adapter, dispatch):
            result = await adapter.edit_group(chat, field, value, dispatch)
            await account.conversations_upsert([result])
            return {}

        return await self._confirmed_mutation(account, change)

    @method("group.edit_title")
    async def edit_group_title(self, account: Account, params: T.GroupEditTitleParams):
        if not params.title.strip() or "\0" in params.title or len(params.title.encode("utf-16-le")) > 256:
            raise InvalidParams("Invalid MAX group title", field="title")
        return await self._edit_group(account, params.chat_id, "title", params.title)

    @method("group.edit_about")
    async def edit_group_about(self, account: Account, params: T.GroupEditAboutParams):
        if "\0" in params.about or len(params.about.encode("utf-16-le")) > 510:
            raise InvalidParams("Invalid MAX group description", field="about")
        return await self._edit_group(account, params.chat_id, "about", params.about)

    @method("group.set_permissions")
    async def edit_group_permissions(self, account: Account, params: T.GroupSetPermissionsParams):
        if (not params.permissions or params.permissions.keys() - groups.PERMISSIONS.keys()
                or any(type(value) is not bool for value in params.permissions.values())):
            raise InvalidParams("Invalid MAX group permissions", field="permissions")
        return await self._edit_group(account, params.chat_id, "permissions", params.permissions)

    @method("group.preview_create")
    async def preview_create(self, account: Account, params: T.GroupPreviewCreateParams):
        state = account.data.get("max")
        if state is not None:
            state.invalidate_creation()
        state = self._ready(account)
        generation = state.creation_generation
        deadline = monotonic() + 60
        ctx = current_request()
        if (not self._reviewed_creation_enabled() or ctx is None or ctx.conn is not self._conn
                or ctx.account is not account or ctx.method != "group.preview_create"
                or type(ctx.id) is not int or not 0 < ctx.id < 2**63
                or ctx.raw_params != {"account_id": account.id, "title": params.title, "user_id": params.user_id}):
            raise Unavailable("The original MAX creation review is unavailable")
        selected = numeric_id(params.user_id, "user_id")
        if selected <= 0:
            raise InvalidParams("Invalid MAX contact", field="user_id")

        async def read(adapter, current):
            current()
            return await adapter.preview_group_creation(selected)

        contact, native_current = await self._media_read(account, read)
        if ctx.cancelled or state.creation_generation != generation or monotonic() >= deadline:
            raise Unavailable("The original MAX creation review changed")
        if contact is not None:
            proof = CreationProof(ctx.conn, ctx.id, deadline, params.title, contact, native_current)

            async def publish():
                if (not ctx.cancelled and account.data.get("max") is state
                        and state.creation_generation == generation and monotonic() < deadline):
                    state.creation_proof = proof

            ctx.after_response(publish)
        return {"title": params.title, "user_id": params.user_id, "user_label": contact.label if contact else None,
                "kind": "basicGroup" if contact else None, "auto_delete_seconds": 0 if contact else None,
                "can_create": contact is not None}

    @method("group.create")
    async def create_group(self, account: Account, params: T.GroupCreateParams):
        ctx = current_request()
        reviewed = self._reviewed_creation_enabled()
        if reviewed:
            state = account.data.get("max")
            proof = state.creation_proof if state is not None else None
            if state is not None:
                state.invalidate_creation()
            state = self._ready(account)
            generation = state.creation_generation
            if (proof is None or ctx is None or ctx.conn is not self._conn or ctx.account is not account
                    or not ctx.max_create_exact or ctx.method != "group.create"
                    or proof.connection is not ctx.conn or type(ctx.id) is not int or ctx.id == proof.read_id
                    or ctx.raw_params != {"account_id": account.id, "kind": "group", "title": proof.title,
                                          "user_ids": [str(proof.contact.user_id)],
                                          "x-max-create-review-id": proof.read_id}):
                raise Unavailable("Review the current MAX contact before creating the group")
        elif ctx is not None and "x-max-create-review-id" in ctx.raw_params:
            raise Unavailable("The original MAX creation review is unavailable")
        if params.kind not in {None, "group"} or params.about is not None:
            raise NotSupported("MAX group creation accepts a title and selected members")
        if not params.title.strip() or "\0" in params.title or len(params.title.encode("utf-16-le")) > 256:
            raise InvalidParams("Invalid MAX group title", field="title")
        users = [numeric_id(value, "user_ids") for value in params.user_ids]
        if len(users) > 100 or any(value <= 0 for value in users) or len(set(users)) != len(users):
            raise InvalidParams("Invalid MAX group members", field="user_ids")

        async def change(adapter, dispatch):
            if reviewed:
                assert proof is not None and ctx is not None

                def check_review():
                    if (state.creation_generation != generation or ctx.cancelled
                            or monotonic() >= proof.deadline):
                        raise Unavailable("The MAX creation review expired or changed")
                    proof.native_current()

                def publish():
                    check_review()
                    dispatch()

                check_review()
                convo = await adapter.create_group(params.title, users, publish, reviewed=proof.contact)
                check_review()
                return {"chat_id": convo.id}
            convo = await adapter.create_group(params.title, users, dispatch)
            await account.conversations_upsert([convo])
            return {"chat_id": convo.id}

        return await self._confirmed_mutation(account, change)

    @method("group.preview_join_by_link")
    async def preview_join(self, account: Account, params: T.GroupPreviewJoinByLinkParams):
        state = self._ready(account)
        state.invalidate_join()
        generation = state.join_generation
        deadline = monotonic() + 60
        ctx = current_request()
        if (not self._reviewed_groups_enabled() or ctx is None or ctx.conn is not self._conn
                or ctx.account is not account or ctx.method != "group.preview_join_by_link"
                or type(ctx.id) is not int or not 0 < ctx.id < 2**63
                or ctx.raw_params != {"account_id": account.id, "link": params.link}):
            raise Unavailable("The original MAX invitation review is unavailable")
        link = groups.reviewed_join_link(params.link)

        async def read(adapter, current):
            current()
            return await adapter.preview_group_join(link)

        observed, native_current = await self._media_read(account, read)
        if ctx.cancelled or state.join_generation != generation or monotonic() >= deadline:
            raise Unavailable("The original MAX invitation review changed")
        if observed.requested_at > 0 and not observed.member:
            return {"chat_id": None, "title": observed.title, "about": observed.about,
                    "kind": None, "state": "unavailable", "can_join": False}
        if not observed.member:
            proof = JoinProof(ctx.conn, ctx.id, deadline, hashlib.sha256(params.link.encode()).digest(),
                              observed, native_current)

            async def publish():
                if (not ctx.cancelled and account.data.get("max") is state
                        and state.join_generation == generation and monotonic() < deadline):
                    state.join_proof = proof

            ctx.after_response(publish)
        return {"chat_id": str(observed.chat_id), "title": observed.title, "about": observed.about,
                "kind": observed.kind, "state": "already_member" if observed.member else "eligible",
                "can_join": not observed.member}

    @method("group.join_by_link")
    async def join_group(self, account: Account, params: T.GroupJoinByLinkParams):
        state = self._ready(account)
        proof = state.join_proof
        state.invalidate_join()
        generation = state.join_generation
        ctx = current_request()
        reviewed = self._reviewed_groups_enabled()
        if reviewed:
            ident = groups.reviewed_join_link(params.link)
            if (proof is None or ctx is None or ctx.conn is not self._conn or ctx.account is not account
                    or not ctx.max_join_exact or ctx.method != "group.join_by_link"
                    or type(ctx.id) is not int or not 0 < ctx.id < 2**63 or ctx.id == proof.read_id
                    or proof.connection is not ctx.conn
                    or ctx.raw_params != {"account_id": account.id, "link": params.link}
                    or proof.link != hashlib.sha256(params.link.encode()).digest()):
                raise Unavailable("Review the current MAX invitation before joining")
        else:
            ident = groups.join_link(params.link)

        async def change(adapter, dispatch):
            if reviewed:
                assert proof is not None and ctx is not None

                def check_review():
                    if (state.join_generation != generation or ctx.cancelled
                            or monotonic() >= proof.deadline):
                        raise Unavailable("The reviewed MAX invitation expired or changed")
                    proof.native_current()

                def publish():
                    check_review()
                    dispatch()

                check_review()
                convo, pending = await adapter.join_group(ident, publish, reviewed=proof.observation)
                check_review()
                # The sealed App getter is responsible for a fresh read and conditional cache insertion.
                return {"chat_id": convo.id, "pending": pending}
            convo, pending = await adapter.join_group(ident, dispatch)
            if not pending:
                await account.conversations_upsert([convo])
            return {"chat_id": convo.id, "pending": pending}

        return await self._confirmed_mutation(account, change)

    @method("group.invite_link")
    async def group_invite(self, account: Account, params: T.GroupInviteLinkParams):
        chat = numeric_id(params.chat_id, "chat_id")
        ctx = current_request()
        digest = ctx.raw_params.get("x-max-invite-proof") if ctx is not None else None
        if params.revoke is True and (not isinstance(digest, str) or not re.fullmatch(r"[0-9a-f]{64}", digest)):
            raise InvalidParams("MAX invite rotation requires the current link review", field="revoke")

        async def action(adapter, dispatch):
            return {"link": await adapter.group_invite(chat, params.revoke is True, dispatch, digest)}

        return await self._confirmed_mutation(account, action)

    @method("chats.leave")
    async def leave_group(self, account: Account, params: T.ChatsLeaveParams):
        state = self._ready(account)
        proof = state.leave_proof
        state.invalidate_leave()
        generation = state.leave_generation
        chat = numeric_id(params.chat_id, "chat_id")
        if params.delete is True:
            raise NotSupported("MAX supports ordinary leave for an active membership")
        ctx = current_request()
        reviewed = self._reviewed_groups_enabled()
        if reviewed:
            if (proof is None or params.review is None or params.delete is not False
                    or not isinstance(ctx, RequestContext) or ctx.conn is not self._conn or ctx.account is not account
                    or ctx.method != "chats.leave" or type(ctx.id) is not int or not 0 < ctx.id < 2**63
                    or ctx.id == proof.read_id
                    or proof.context.conn is not ctx.conn or proof.context.account is not account
                    or proof.context.id != proof.read_id or proof.context.method != "chats.get"
                    or proof.context.raw_params != {"account_id": account.id, "chat_id": params.chat_id}
                    or proof.observation.chat_id != chat or proof.token != params.review.proof_id
                    or proof.read_id != params.review.read_id):
                raise Unavailable("Review the current MAX membership before leaving")
        elif params.review is not None:
            raise NotSupported("Reviewed MAX leave requires API 1.17")

        async def change(adapter, dispatch):
            if not reviewed:
                await adapter.leave_group(chat, dispatch)
                return {}
            assert proof is not None and ctx is not None

            def check_review():
                if (state.leave_generation != generation or proof.context.cancelled or ctx.cancelled
                        or monotonic() >= proof.deadline):
                    raise Unavailable("The reviewed MAX membership expired or changed")
                proof.native_current()

            def publish():
                check_review()
                dispatch()

            check_review()
            await adapter.leave_group(chat, publish, reviewed=proof.observation)
            check_review()
            return {"chat_leave": {"version": 1, "proof_id": proof.token, "read_id": proof.read_id}}

        return await self._confirmed_mutation(account, change)

    @method("members.list")
    async def list_members(self, account: Account, params: T.MembersListParams):
        chat = numeric_id(params.chat_id, "chat_id")
        filter = {None: "MEMBER", "all": "MEMBER", "admins": "ADMIN", "banned": "BLOCKED_MEMBER"}.get(params.filter)
        if filter is None:
            raise NotSupported("MAX member listing does not expose this filter")
        if type(params.limit) is not int or not 1 <= params.limit <= 200:
            raise InvalidParams(field="limit")
        if params.query is not None and (not params.query.strip() or len(params.query.encode()) > 256):
            raise InvalidParams(field="query")

        async def read(adapter, current):
            current()
            rows, cursor = await adapter.member_page(chat, filter, params.limit, params.cursor, params.query)
            return {"members": rows, "next_cursor": cursor}

        return await self._media_read(account, read)

    @method("reactions.available")
    async def available_reactions(self, account: Account, params: T.ReactionsAvailableParams):
        if params.chat_id is None:
            raise InvalidParams("MAX reaction permissions need a target conversation", field="chat_id")
        chat = numeric_id(params.chat_id, "chat_id")

        async def read(adapter, current):
            invoke, _, check = adapter._session()
            current()
            rows = await message_actions.reaction_policy(adapter, invoke, check, chat)
            return T.ReactionsAvailableResult(reactions=[T.ReactionKey(emoji=name) for name in rows],
                                              allow_custom=False, max_per_message=1)

        return await self._media_read(account, read)

    @method("reactions.set")
    async def set_reaction(self, account: Account, params: T.ReactionsSetParams):
        chat = numeric_id(params.chat_id, "chat_id")
        mid = numeric_id(params.message_id, "message_id")
        if len(params.reactions) > 1 or params.big is True:
            raise NotSupported("MAX supports setting one standard emoji reaction")
        selected = None
        if params.reactions:
            key = params.reactions[0]
            if key.custom_emoji_id is not None or key.paid is not None or not message_actions.emoji(key.emoji):
                raise InvalidParams("MAX requires a standard emoji reaction", field="reactions")
            selected = key.emoji

        async def change(adapter, dispatch):
            return {"message": await message_actions.set_reaction(adapter, chat, mid, selected, dispatch)}

        return await self._confirmed_mutation(account, change)

    @method("messages.forward")
    async def forward(self, account: Account, params: T.MessagesForwardParams):
        source = numeric_id(params.from_chat_id, "from_chat_id")
        target = numeric_id(params.to_chat_id, "to_chat_id")
        if (len(params.message_ids) != 1 or params.topic_id is not None or params.drop_author is True
                or params.drop_captions is True or params.silent is True or params.schedule_at is not None):
            raise NotSupported("MAX supports forwarding one message with original attribution")
        mid = numeric_id(params.message_ids[0], "message_ids")

        async def change(adapter, dispatch):
            result = await message_actions.forward(adapter, source, target, mid, dispatch)
            await account.messages_upsert([result])
            return {"messages": [result]}

        return await self._confirmed_mutation(account, change)

    async def _change_pin(self, account, chat_id, message_id, pin, silent=False, for_me=False):
        chat = numeric_id(chat_id, "chat_id")
        mid = numeric_id(message_id, "message_id") if message_id is not None else None

        async def change(adapter, dispatch):
            await message_actions.change_pin(adapter, chat, mid, pin, silent, for_me, dispatch)
            return {}

        return await self._confirmed_mutation(account, change)

    @method("messages.pin")
    async def pin(self, account: Account, params: T.MessagesPinParams):
        return await self._change_pin(account, params.chat_id, params.message_id, True,
                                      params.silent is True, params.for_me_only is True)

    @method("messages.unpin")
    async def unpin(self, account: Account, params: T.MessagesUnpinParams):
        return await self._change_pin(account, params.chat_id, params.message_id, False)

    @method("pins.list")
    async def list_pins(self, account: Account, params: T.ChatTopicPagedParams):
        chat = numeric_id(params.chat_id, "chat_id")
        if params.topic_id is not None:
            raise NotSupported("MAX topic pins are unavailable")
        if type(params.limit) is not int or not 1 <= params.limit <= 200:
            raise InvalidParams(field="limit")
        scope = hashlib.sha256((account.id + "\0" + params.chat_id).encode()).hexdigest()[:32]
        cursor = "max-pins-v1:" + scope
        if params.cursor is not None:
            if params.cursor != cursor:
                raise InvalidParams("Invalid MAX pin cursor", field="cursor")
            raise NotSupported("MAX does not confirm an exact continuation for this pin page")

        async def read(adapter, current):
            current()
            rows, complete = await message_actions.list_pins(adapter, chat, params.limit)
            return {"messages": rows, "next_cursor": None if complete else cursor}

        return await self._media_read(account, read)

    @method("polls.create")
    async def create_poll(self, account: Account, params: T.PollsCreateParams):
        chat = numeric_id(params.chat_id, "chat_id")
        if (params.quiz is True or params.correct_option is not None or params.solution is not None
                or params.solution_entities or params.close_after_seconds is not None or params.topic_id is not None
                or params.silent is True or params.schedule_at is not None):
            raise NotSupported("MAX creation supports ordinary polls without an automatic close")
        limits = [(params.question, 512), *((choice, 256) for choice in params.options)]
        if (not 2 <= len(params.options) <= message_actions.MAX_POLL_OPTIONS
                or any(not text.strip() or len(text.encode()) > limit or "\0" in text for text, limit in limits)):
            raise InvalidParams("Enter a question and two to ten poll options", field="options")
        reply = numeric_id(params.reply_to.message_id, "reply_to.message_id") if params.reply_to is not None else None

        async def change(adapter, dispatch):
            result = await message_actions.create_poll(adapter, chat, params, reply, dispatch)
            await account.messages_upsert([result])
            return {"message": result}

        return await self._confirmed_mutation(account, change)

    @method("polls.vote")
    async def vote_poll(self, account: Account, params: T.PollsVoteParams):
        chat = numeric_id(params.chat_id, "chat_id")
        mid = numeric_id(params.message_id, "message_id")
        if (len(params.option_ids) > 128 or len(set(params.option_ids)) != len(params.option_ids)
                or any(not re.fullmatch(r"(?:0|[1-9][0-9]{0,2})", ident) or int(ident) > 127 for ident in params.option_ids)):
            raise InvalidParams("Invalid MAX poll options", field="option_ids")

        async def change(adapter, dispatch):
            return {"message": await message_actions.vote_poll(adapter, chat, mid, params.option_ids, dispatch)}

        return await self._confirmed_mutation(account, change)

    @method("polls.close")
    async def close_poll(self, account: Account, params: T.ChatMessageParams):
        chat = numeric_id(params.chat_id, "chat_id")
        mid = numeric_id(params.message_id, "message_id")

        async def change(adapter, dispatch):
            return {"message": await message_actions.close_poll(adapter, chat, mid, dispatch)}

        return await self._confirmed_mutation(account, change)

    @method("chats.set_flags")
    async def set_chat_flags(self, account: Account, params: T.ChatsSetFlagsParams):
        chat = numeric_id(params.chat_id, "chat_id")
        if params.pinned is not None or params.archived is not None or params.marked_unread is not None:
            raise NotSupported("MAX chat settings currently support changing mute")
        if type(params.muted) is not bool or not params.muted and params.mute_until is not None:
            raise InvalidParams("Invalid MAX mute setting", field="muted")
        if params.muted:
            if params.mute_until is None:
                raise InvalidParams("Choose an end time for the MAX mute", field="mute_until")
            end = int(params.mute_until.timestamp() * 1000)
            if not 0 < end <= 253402300799999 or getattr(params.mute_until, "microsecond", 0) % 1000:
                raise InvalidParams("Invalid MAX mute end time", field="mute_until")
        else:
            end = 0

        async def change(adapter, dispatch):
            await adapter.set_chat_mute(chat, end, dispatch)
            return {}

        return await self._confirmed_mutation(account, change)

    @method("folders.list")
    async def folders_list(self, account: Account, params: T.AccountParams):
        async def read(adapter, current):
            current()
            return {"folders": await folders.list_folders(adapter)}

        return await self._media_read(account, read)

    @staticmethod
    def _folder_title(title):
        if (not isinstance(title, str) or title != title.strip() or not title or "\0" in title
                or len(title.encode("utf-16-le")) > 40):
            raise InvalidParams("Enter a MAX folder title of at most 20 characters", field="title")
        return title

    @staticmethod
    def _folder_ids(values):
        if len(values) > 128:
            raise InvalidParams("Select at most 128 MAX conversations")
        found = [numeric_id(value, "chat_ids") for value in values]
        if len(set(found)) != len(found):
            raise InvalidParams("Select distinct MAX conversations")
        return found

    async def _change_folder(self, account, ident, **fields):
        if ident is not None and not folders.manual_id(ident):
            raise InvalidParams("Select a manual MAX folder", field="folder_id")

        async def change(adapter, dispatch):
            result = await folders.write(adapter, ident, dispatch, **fields)
            if ident is None:
                return {"folder": result}
            return {}

        return await self._confirmed_mutation(account, change)

    @method("folders.create")
    async def create_folder(self, account: Account, params: T.FoldersCreateParams):
        if params.emoticon is not None or params.rules is not None:
            raise NotSupported("MAX supports creating a manual folder here")
        chats = self._folder_ids(params.chat_ids)
        if not chats:
            raise InvalidParams("Select at least one conversation", field="chat_ids")
        return await self._change_folder(account, None, title=self._folder_title(params.title), add=chats)

    @method("folders.rename")
    async def rename_folder(self, account: Account, params: T.FoldersRenameParams):
        if params.emoticon is not None:
            raise NotSupported("MAX folder emoji changes are unavailable")
        return await self._change_folder(account, params.folder_id, title=self._folder_title(params.title))

    @method("folders.delete")
    async def delete_folder(self, account: Account, params: T.FoldersDeleteParams):
        return await self._change_folder(account, params.folder_id, delete=True)

    @method("folders.set_chats")
    async def edit_folder_chats(self, account: Account, params: T.FoldersSetChatsParams):
        add, remove = self._folder_ids(params.add), self._folder_ids(params.remove)
        if not add and not remove or set(add).intersection(remove):
            raise InvalidParams("Select nonoverlapping MAX folder changes")
        return await self._change_folder(account, params.folder_id, add=add, remove=remove)

    @method("folders.set_rules")
    async def set_folder_rules(self, account: Account, params: T.FoldersSetRulesParams):
        context = current_request()
        raw = context.raw_params if context is not None else {}
        proof = raw.get("x-max-folder-proof")
        if (not folders.manual_id(params.folder_id) or not isinstance(proof, str)
                or not re.fullmatch(r"[0-9a-f]{64}", proof)):
            raise InvalidParams("MAX folder rules require a fresh definition review", field="folder_id")
        filters = folders.requested_filters(raw.get("rules"))

        async def change(adapter, dispatch):
            await folders.set_rules(adapter, params.folder_id, filters, proof, dispatch)
            return {}

        return await self._confirmed_mutation(account, change)

    @method("messages.edit")
    async def edit(self, account: Account, params: T.MessagesEditParams) -> dict:
        state = self._ready(account)
        chat = numeric_id(params.chat_id, "chat_id")
        message = numeric_id(params.message_id, "message_id")
        if not isinstance(params.text, str) or not params.text.strip():
            raise InvalidParams("Text must not be empty", field="text")
        if params.entities or params.path is not None or params.no_webpage is not None:
            raise NotSupported("MAX editing media, formatting and link previews is not implemented")
        adapter, generation = state.adapter, state.generation
        async with state.mutation_lock:
            if self._ready(account) is not state or state.adapter is not adapter or state.generation != generation:
                raise Unavailable("MAX connection changed while editing was queued")
            try:
                target = await adapter.edit_preflight(chat, message)
            except Exception as exc:
                error = failure(exc)
                if error.code in {"NETWORK", "TIMEOUT", "INTERNAL"}:
                    raise Unavailable("MAX edit preflight could not be verified") from None
                raise error from None
            if account.data.get("max") is not state or not state.ready or state.adapter is not adapter or state.generation != generation:
                raise Unavailable("MAX connection changed before editing")
            # Preparation is synchronous: a last policy/clock rejection is a
            # definite pre-dispatch failure. The returned coroutine owns the
            # single invoke; no automatic retry follows its first await.
            try:
                mutation = adapter.edit(target, params.text)
            except Exception as exc:
                raise failure(exc) from None
            try:
                result = await mutation
                if result.id != params.message_id or result.chat_id != params.chat_id or result.direction != "out" or result.text != params.text or result.edited is not True:
                    raise PluginError("MAX did not confirm the requested text edit")
                if account.data.get("max") is not state or not state.ready or state.adapter is not adapter or state.generation != generation:
                    raise PluginError("MAX connection changed after editing")
            except (Exception, asyncio.CancelledError):
                raise PluginError("MAX edit outcome is unknown; automatic retry is unsafe", code="NETWORK",
                                  outcome="unknown", retry_safe=False) from None
        return {"message": result}

    @method("messages.delete")
    async def delete(self, account: Account, params: T.MessagesDeleteParams) -> dict:
        state = self._ready(account)
        chat = numeric_id(params.chat_id, "chat_id")
        if type(params.revoke) is not bool:
            raise InvalidParams("revoke must be a boolean", field="revoke")
        if not params.message_ids or len(params.message_ids) > 100:
            raise InvalidParams("Select between 1 and 100 messages", field="message_ids")
        # Duplicate input IDs are one selected message, never separate writes.
        selected = list(dict.fromkeys(numeric_id(mid, "message_ids") for mid in params.message_ids))
        async with state.mutation_lock:
            state = self._ready(account)
            adapter, generation = state.adapter, state.generation
            try:
                await adapter.deletion_preflight(chat, selected, params.revoke)
            except Exception as exc:
                error = failure(exc)
                if error.code in {"NETWORK", "TIMEOUT", "INTERNAL"}:
                    # This stage issued only MSG_GET. A failed read must never
                    # imply an uncertain deletion or an already dispatched write.
                    raise Unavailable("MAX deletion preflight could not be verified") from None
                raise error from None
            if not state.ready or state.adapter is not adapter or state.generation != generation:
                raise Unavailable("MAX connection changed before deletion")
            try:
                # Exactly one mutation request. There is no server deduplication
                # proof or client_id in this frozen method; never retry it here.
                await adapter.delete(chat, selected, params.revoke)
                await account.messages_deleted([str(mid) for mid in selected], chat_id=params.chat_id)
            except (Exception, asyncio.CancelledError):
                raise PluginError("MAX deletion outcome is unknown; automatic retry is unsafe",
                                  code="NETWORK", outcome="unknown", retry_safe=False) from None
        return {}

    @method("messages.fetch_recent")
    async def recent(self, account: Account, params: T.MessagesFetchRecentParams) -> dict:
        state = self._ready(account)
        chat = numeric_id(params.chat_id, "chat_id")
        if params.topic_id is not None:
            raise NotSupported("MAX topic history is not implemented")
        if type(params.limit) is not int or not 1 <= params.limit <= 200:
            raise InvalidParams("Limit must be 1–200", field="limit")
        scope = hashlib.sha256((account.id + "\0" + params.chat_id).encode()).hexdigest()[:32]
        cursor = "max-recent-v1:" + scope
        if params.cursor is not None:
            if params.cursor != cursor:
                raise InvalidParams("Cursor does not belong to this MAX account and chat", field="cursor")
            raise NotSupported("MAX history continuation cannot be proven from timestamp-only pages; gap remains open")
        rows = await self._read_history(account, state, params.chat_id, chat, params.limit)
        # A short/empty server page does not establish exhaustion in this API.
        # This token always fails explicitly, including after a plugin restart.
        return {"messages": rows, "next_cursor": cursor}

    @method("history.sample_before")
    async def sample_history_before(self, account: Account, params: T.HistorySampleBeforeParams) -> dict:
        if self.get_capabilities().get("history.sample_before") is not True:
            raise NotSupported("MAX server history sampling is unavailable")
        state = self._ready(account)
        chat = numeric_id(params.chat_id, "chat_id")
        if type(params.limit) is not int or not 1 <= params.limit <= 100:
            raise InvalidParams("Limit must be 1–100", field="limit")
        delta = params.before_at - datetime(1970, 1, 1, tzinfo=timezone.utc)
        before_ms = (delta.days * 86400 + delta.seconds) * 1000 + delta.microseconds // 1000
        if before_ms <= 0:
            raise InvalidParams("Date must follow the Unix epoch", field="before_at")
        rows = await self._read_history(account, state, params.chat_id, chat, params.limit, before_ms=before_ms)
        return {"messages": rows}

    async def _read_history(self, account: Account, state: Runtime, chat_id: str, chat: int, limit: int,
                            *, before_ms: int | None = None) -> list:
        adapter, generation = state.adapter, state.generation
        me = getattr(adapter, "me", None)
        if type(me) is not int or not 0 < me < 2**63:
            raise AuthRequired("MAX history owner is unavailable")

        def current() -> None:
            if (account.data.get("max") is not state or not account.running or account.state != "connected"
                    or not state.ready or state.revoked or state.fatal is not None
                    or adapter is None or state.adapter is not adapter or state.generation != generation
                    or type(getattr(adapter, "me", None)) is not int or adapter.me != me):
                raise Unavailable("MAX history account changed during the read")

        async def read() -> list:
            current()
            if before_ms is None:
                return await adapter.recent(chat, limit)
            return await adapter.recent(chat, limit, before_ms=before_ms)

        def finished(task: asyncio.Task) -> None:
            state.recent_tasks.discard(task)
            # A caller may already be gone. Retrieve a late failure without
            # logging private native exception text or publishing its result.
            if not task.cancelled():
                task.exception()

        current()
        if len(state.recent_tasks) >= 4:
            raise Unavailable("Too many MAX history reads are active")
        task = asyncio.create_task(read(), name="max:recent")
        state.recent_tasks.add(task)
        task.add_done_callback(finished)
        try:
            # The caller can stop waiting even if the native coroutine ignores
            # cancellation. Its actual task retains admission until completion.
            async with asyncio.timeout(state.settings.request_timeout):
                rows = await asyncio.shield(task)
            current()
        except Exception as exc:
            raise failure(exc) from None
        finally:
            if not task.done():
                task.cancel()
        if any(row.chat_id != chat_id or row.topic_id is not None for row in rows):
            raise PluginError("MAX history returned a different conversation")
        unique = {row.id: row for row in rows}
        return sorted(unique.values(), key=lambda m: (m.sent_at, int(m.id)), reverse=True)[:limit]

    @method("messages.send_file")
    async def send_file(self, account: Account, params: T.MessagesSendFileParams) -> dict:
        state = self._ready(account)
        adapter, current = self._operation_owner(account, state)
        chat = numeric_id(params.chat_id, "chat_id")
        is_voice = params.kind == "voice"
        is_video_note = params.kind == "video_note"
        is_recording = is_voice or is_video_note
        if is_voice and not self._voice_enabled():
            raise NotSupported("MAX voice sending requires the pinned native client", capability="send.voice")
        if is_video_note and not self._video_note_enabled():
            raise NotSupported("MAX round-video sending requires the pinned native client", capability="send.video_note")
        if (params.topic_id is not None or params.entities or params.spoiler is not None
                or params.silent is not None or params.schedule_at is not None or params.ttl_seconds is not None
                or params.waveform is not None or not is_recording and (params.mime is not None or params.duration is not None)):
            raise NotSupported("MAX attachment options are unavailable for this request")
        if is_voice and params.mime not in (None, "audio/ogg"):
            raise InvalidParams("Voice recordings use audio/ogg", field="mime")
        if is_video_note and params.mime not in (None, "video/mp4"):
            raise InvalidParams("Round video recordings use video/mp4", field="mime")
        if params.reply_to is not None and (params.reply_to.quote_text is not None or params.reply_to.quote_offset is not None):
            raise NotSupported("MAX attachment replies do not support quotes")
        reply = numeric_id(params.reply_to.message_id, "reply_to.message_id") if params.reply_to is not None else None
        text = params.caption or ""

        async def progress(done, total):
            await account.progress(done, total, direction="upload")

        async with state.send_lock:
            current()
            try:
                # No chat mutation takes place while the original file is open.
                with uploads.upload_source(params) as source:
                    attachment = await adapter.upload(source, progress, current)
                current()
            except Exception as exc:
                error = failure(exc)
                if error.code in {"NETWORK", "TIMEOUT", "INTERNAL"}:
                    raise Unavailable("MAX upload did not finish before message dispatch") from None
                raise error from None
            try:
                result = await adapter.send_attachment(chat, text, reply, attachment)
                current()
                if (result.chat_id != params.chat_id or result.direction != "out" or result.text != text
                        or result.media is None or is_recording and result.media.kind != params.kind or params.reply_to is not None
                        and not reply_confirmation(to_wire(result), params.chat_id, params.reply_to.message_id)):
                    raise PluginError("MAX did not confirm the requested attachment message")
                await account.messages_upsert([result])
            except (Exception, asyncio.CancelledError):
                raise PluginError("MAX attachment send outcome is unknown; automatic retry is unsafe",
                                  code="NETWORK", outcome="unknown", retry_safe=False) from None
        return {"message": result}

    @method("messages.send_album")
    async def send_album(self, account: Account, params: T.MessagesSendAlbumParams) -> dict:
        if not self._albums_enabled():
            raise NotSupported("MAX albums require API 1.18")
        if not 2 <= len(params.items) <= media.MAX_ALBUM_ITEMS:
            raise InvalidParams("Select two to ten MAX album items", field="items")
        if params.topic_id is not None or params.silent is not None or params.schedule_at is not None or params.entities:
            raise NotSupported("MAX albums accept one plain caption and no scheduling or topic options")
        if any(item.entities or item.spoiler is not None or item.as_file or item.kind not in {None, "auto", "photo", "video"}
               for item in params.items):
            raise NotSupported("MAX albums accept plain photos and videos")
        first = params.items[0].caption
        if (first is not None and params.caption is not None) or any(item.caption is not None for item in params.items[1:]):
            raise InvalidParams("MAX albums accept one shared caption", field="caption")
        if params.reply_to is not None and (params.reply_to.quote_text is not None or params.reply_to.quote_offset is not None):
            raise NotSupported("MAX album replies do not support quotes")
        state = self._ready(account)
        adapter, current = self._operation_owner(account, state)
        chat = numeric_id(params.chat_id, "chat_id")
        reply = numeric_id(params.reply_to.message_id, "reply_to.message_id") if params.reply_to is not None else None
        text = params.caption if params.caption is not None else first or ""
        async with state.send_lock:
            current()
            attachments = []
            try:
                with ExitStack() as opened:
                    sources = [opened.enter_context(uploads.upload_source(T.MessagesSendFileParams(
                        account_id=params.account_id, chat_id=params.chat_id, path=item.path, kind=item.kind,
                    ), album=True)) for item in params.items]
                    total = sum(source[1].st_size for source in sources)
                    offset = 0

                    async def progress(done, _):
                        await account.progress(offset + done, total, direction="upload")

                    for source in sources:
                        attachments.append(await adapter.upload(source, progress, current))
                        offset += source[1].st_size
                current()
                expected = [f"{item.kind.lower()}:{item.id}" for item in attachments]
                if len(set(expected)) != len(attachments):
                    raise Unavailable("MAX returned duplicate uploaded album identities")
            except Exception as exc:
                error = failure(exc)
                if error.code in {"NETWORK", "TIMEOUT", "INTERNAL"}:
                    raise Unavailable("MAX album upload did not finish before message dispatch") from None
                raise error from None
            sent = False

            def dispatch():
                nonlocal sent
                current()
                sent = True

            try:
                result = await adapter.send_attachments(chat, text, reply, attachments, dispatch=dispatch)
                current()
                album = (result.ext or {}).get("max", {}).get("attachments", [])
                if (result.chat_id != params.chat_id or result.direction != "out" or result.text != text
                        or result.media is not None or [item.get("id") for item in album] != expected):
                    raise PluginError("MAX did not confirm the requested album message")
                await account.messages_upsert([result])
            except (Exception, asyncio.CancelledError) as exc:
                if sent:
                    raise PluginError("MAX album send outcome is unknown; automatic retry is unsafe",
                                      code="NETWORK", outcome="unknown", retry_safe=False) from None
                if isinstance(exc, asyncio.CancelledError):
                    raise
                raise failure(exc) from None
        return {"messages": [result]}

    @method("messages.send")
    async def send(self, account: Account, params: T.MessagesSendParams) -> dict:
        state = self._ready(account)
        chat = numeric_id(params.chat_id, "chat_id")
        if params.topic_id is not None:
            raise NotSupported("MAX topic sending is not implemented")
        if params.entities:
            raise NotSupported("MAX text formatting is not implemented")
        if not params.text:
            raise InvalidParams("Text must not be empty", field="text")
        reply = numeric_id(params.reply_to.message_id, "reply_to.message_id") if params.reply_to else None
        millis = None
        if params.schedule_at is not None:
            if not self._scheduled_text_enabled():
                raise NotSupported("MAX scheduled text requires the pinned native client", capability="send.schedule")
            if (params.account_id != account.id or self.accounts.get(account.id) is not account):
                raise InvalidParams("The original MAX account was not selected", field="account_id")
            if (params.comment_to is not None or params.silent is not None or params.no_webpage is not None
                    or params.effect_id is not None or params.reply_to is not None and not bare_reply(params)):
                raise NotSupported("MAX scheduling supports plain text and plain replies")
            millis = scheduled_text.deadline(params.schedule_at)
            adapter, own_current = self._operation_owner(account, state)
            sender = str(adapter.me)

            def current():
                own_current()
                if self.accounts.get(account.id) is not account:
                    raise Unavailable("MAX account changed during the scheduled send")

        payload = {"chat": chat, "text": params.text, "reply": reply}
        if millis is not None:
            payload["schedule_at"] = millis
        digest = hashlib.sha256(json.dumps(payload, sort_keys=True).encode()).hexdigest()
        key = hashlib.sha256(params.client_id.encode()).hexdigest() if params.client_id is not None else None
        async with state.send_lock:
            if millis is not None:
                current()
            if key is not None:
                previous = state.store.ledger.get(key)
                if previous:
                    if previous["digest"] != digest:
                        raise InvalidParams("client_id was already used with another message", field="client_id")
                    if previous["outcome"] == "confirmed":
                        if millis is not None:
                            if not scheduled_confirmation(previous.get("message"), params, millis, sender):
                                raise PluginError("Previous MAX scheduled confirmation is unavailable; automatic retry is unsafe",
                                                  code="NETWORK", outcome="unknown", retry_safe=False)
                            return {"message": previous["message"]}
                        if bare_reply(params) and not reply_confirmation(previous.get("message"), params.chat_id, params.reply_to.message_id):
                            raise PluginError("Previous MAX reply confirmation is unavailable; automatic retry is unsafe",
                                              code="NETWORK", outcome="unknown", retry_safe=False)
                        # A durable, payload-matching success is authoritative even
                        # when its original RPC reply was lost. Older journal rows
                        # gain correlation from this exact keyed retry, never from
                        # content/time matching against unrelated platform events.
                        wire = correlated_confirmation(previous["message"], params.client_id)
                        if wire != previous["message"]:
                            previous["message"] = wire
                            state.store.write("sends.json", state.store.ledger)
                        await account.messages_upsert([from_wire(T.Message, wire)])
                        return {"message": wire}
                    raise PluginError("Previous MAX send outcome is unknown; automatic retry is unsafe",
                                      code="NETWORK", outcome="unknown", retry_safe=False)
                if len(state.store.ledger) >= 10000:
                    raise NotSupported("MAX confirmation journal is full; automatic eviction is unsafe")
            if millis is not None:
                scheduled_text.require_future(millis)
            if key is not None:
                state.store.ledger[key] = {"digest": digest, "outcome": "unknown"}
                state.store.write("sends.json", state.store.ledger)
            try:
                if millis is not None:
                    result = await adapter.send_scheduled(chat, params.text, reply, millis)
                    current()
                else:
                    result = await state.adapter.send(chat, params.text, reply)
                wire = to_wire(result)
                if wire.get("chat_id") != params.chat_id or wire.get("direction") != "out":
                    raise PluginError("MAX did not confirm the outgoing message")
                if millis is not None:
                    if not scheduled_confirmation(wire, params, millis, sender):
                        raise PluginError("MAX did not confirm the requested scheduled message")
                elif bare_reply(params) and not reply_confirmation(wire, params.chat_id, params.reply_to.message_id):
                    raise PluginError("MAX did not confirm the requested reply")
                if params.client_id is not None:
                    wire = correlated_confirmation(wire, params.client_id)
                    result = from_wire(T.Message, wire)
            except asyncio.CancelledError:
                if millis is not None or bare_reply(params):
                    kind = "scheduled send" if millis is not None else "reply"
                    raise PluginError(f"MAX {kind} outcome is unknown; automatic retry is unsafe",
                                      code="NETWORK", outcome="unknown", retry_safe=False) from None
                raise
            except Exception:
                raise PluginError("MAX send outcome is unknown; automatic retry is unsafe",
                                  code="NETWORK", outcome="unknown", retry_safe=False) from None
            if key is not None:
                state.store.ledger[key] = {"digest": digest, "outcome": "confirmed", "message": wire}
                state.store.write("sends.json", state.store.ledger)
            if millis is None:
                await account.messages_upsert([result])
            return {"message": result}
