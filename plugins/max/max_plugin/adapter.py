"""The only module coupled to pinned PyMax internals.

Imports are lazy so offline injected adapters never load PyMax. No console
providers, token/env discovery, built-in reconnect or automatic relogin are used.
"""
from __future__ import annotations

import asyncio
import hashlib
import hmac
import logging
import re
import secrets
import time
from datetime import UTC, datetime
from typing import Any

from contact_hub_sdk import AuthRequired, Forbidden, InvalidParams, NotFound, NotSupported, PluginError, Unavailable

from . import (groups, mapping, media, message_actions, profiles, scheduled_receive, scheduled_text,
               service_receive, typing_receive, uploads, video_note)
from .discovery import drain_chat_pages, marker
from .editing import EditPolicy, EditTarget, plain_message, writable_chat


class InteractiveAuth:
    def __init__(self, account: Any, mode: str):
        self.account = account
        self.mode = mode

    async def authenticate(self, app: Any) -> Any:
        from pymax.auth.models import AuthResult
        from pymax.exceptions import ApiError
        if self.mode == "phone_code":
            start = await app.api.auth.request_code(app.config.phone)
            if not 1 <= start.code_length <= 32:
                raise AuthRequired("MAX returned an invalid verification code length")
            for attempt in range(3):
                code = await self.account.auth.ask("code", title="MAX verification code",
                            min_length=start.code_length, max_length=start.code_length,
                            error="Code not accepted" if attempt else None)
                self.account.plugin._redact.add(code)
                try:
                    result = await app.api.auth.send_code(start.token, code)
                    break
                except ApiError:
                    if attempt == 2:
                        raise AuthRequired("MAX code not accepted; start sign-in again") from None
        else:
            qr = await app.api.auth.request_qr()
            await self.account.auth.show("qr", title="Scan in MAX", data=qr.qr_link,
                                         expires_at=datetime.fromtimestamp(qr.expires_at / 1000, UTC))
            # The pinned source defines polling_interval and expires_at in ms.
            if qr.polling_interval <= 0:
                raise AuthRequired("MAX returned an invalid QR polling interval")
            interval = max(0.5, qr.polling_interval / 1000)
            while time.time() < qr.expires_at / 1000:
                status = await app.api.auth.check_qr(qr.track_id)
                if status.status.login_available:
                    break
                await asyncio.sleep(min(interval, max(0, qr.expires_at / 1000 - time.time())))
            else:
                raise AuthRequired("MAX QR code expired; start sign-in again")
            result = await app.api.auth.confirm_qr(qr.track_id)
        token = result.login_token
        if not token and result.password_challenge:
            challenge = result.password_challenge
            for attempt in range(3):
                password = await self.account.auth.ask("password", title="MAX two-step password",
                                                       hint=challenge.hint,
                                                       error="Password not accepted" if attempt else None)
                self.account.plugin._redact.add(password)
                try:
                    response = await app.api.auth.check_password(challenge.track_id, password)
                except ApiError:
                    continue
                if response.login_token and not response.error:
                    token = response.login_token
                    break
            if not token:
                raise AuthRequired("MAX password not accepted; start sign-in again")
        if not token:
            raise AuthRequired("MAX did not issue a login token; account registration is unsupported")
        self.account.plugin._redact.add(token)
        return AuthResult(token=token)


class PyMaxAdapter:
    def __init__(self, account: Any, store: Any, settings: Any, event: Any, *, sleep=asyncio.sleep, clock=time.time):
        self.account, self.store, self.settings, self.event = account, store, settings, event
        self.client: Any = None
        self.me: int | None = None
        self._fatal: PluginError | None = None
        self._sleep = sleep
        self._login_observed = asyncio.Event()
        self._chat_marker: int | None = None
        self.edit_policy = EditPolicy(clock)
        self._editing_active = False
        self._profile_epoch = 0
        self._profile_active = False
        self._typing_ready = lambda: False
        self._upload_ready: dict[tuple[str, int], asyncio.Future] = {}
        self._privacy: dict[str, str] = {}
        self._chat_mute: dict[int, int] = {}
        self._member_cursor_key = secrets.token_bytes(32)
        self._invite_proofs: dict[int, tuple[float, str]] = {}

    def bind_typing_readiness(self, ready):
        self._typing_ready = ready

    async def connect(self, mode: str, interactive: bool) -> None:
        self._profile_epoch += 1
        self._profile_active = False
        self._privacy.clear()
        self._chat_mute.clear()
        self._invite_proofs.clear()
        self._member_cursor_key = secrets.token_bytes(32)
        from pymax import Client, WebClient
        from pymax.config import ExtraConfig
        from pymax.api.session.payloads import MobileUserAgentPayload
        from pymax.types.domain.sync import SyncOverrides
        from pymax.protocol import Command, Opcode
        self.edit_policy.reset()
        self._editing_active = True
        session = await self.store.load_session()
        if session:
            self.account.plugin._redact.add(session.token)
            phone = session.phone
        elif interactive and mode == "phone_code":
            phone = ""
            while not re.fullmatch(r"\+[1-9][0-9]{6,14}", phone):
                phone = await self.account.auth.ask("phone", title="MAX phone number",
                         placeholder="+70000000000", error="Use an international phone number" if phone else None)
            self.account.plugin._redact.add(phone)
        elif not interactive:
            raise AuthRequired()
        else:
            phone = ""
        # Raw debug logging in App.invoke contains full tokens/messages. Suppress
        # the entire library logger independently of core's requested log level.
        library_log = logging.getLogger("pymax")
        library_log.handlers = [logging.NullHandler()]
        library_log.propagate = False
        extra = ExtraConfig(store=self.store, persist_session=True, reconnect=False, relogin=False,
                            device_id=self.store.identity["device_id"],
                            mt_instance_id=self.store.identity["mt_instance_id"],
                            proxy=self.settings.proxy, request_timeout=self.settings.request_timeout,
                            telemetry=False, log_level="CRITICAL", password_max_attempts=3,
                            sync=SyncOverrides(chats_sync=-1, contacts_sync=-1))
        stored_agent = self.store.identity.get("user_agent")
        if self.store.identity.get("mode") == mode and stored_agent:
            extra.user_agent = MobileUserAgentPayload.model_validate(stored_agent)
        flow = InteractiveAuth(self.account, mode)
        kwargs = {"work_dir": str(self.store.directory), "extra_config": extra, "auth_flow": flow}
        self.client = WebClient(**kwargs) if mode == "qr" else Client(phone=phone, **kwargs)
        original_client, original_epoch = self.client, self._profile_epoch
        ready = self._typing_ready

        def typing_current():
            return (self.client is original_client and self._profile_epoch == original_epoch
                    and self._profile_active and self._fatal is None and ready())

        typing = typing_receive.install(original_client, typing_current, lambda: self.me)
        library_log.handlers = [logging.NullHandler()]
        library_log.propagate = False
        library_log.setLevel(logging.CRITICAL + 1)
        # Resolve the bundled profile before network I/O, persist it also for failed
        # auth/reconnect attempts. This private API is fenced by the exact pin.
        await self.client._ensure_runtime()
        self.store.identity.update(mode=mode,
                                   user_agent=self.client._config.device.user_agent.model_dump(mode="json"))
        self.store.save_identity()
        # Register before connect: notifications may arrive while login is in flight.
        pending: list[tuple[str, Any]] = []

        async def deliver(kind: str, raw: Any) -> None:
            if self._fatal is not None:
                return
            if kind == "message" and (raw.delayed_attributes is not None or service_receive.rejected(raw)):
                # Unproven service scope and delayed rows do not belong in ordinary history.
                return
            if self.me is None:
                if len(pending) >= 1000:
                    # The upstream connection catches/logs handler errors. Latch
                    # overflow for the connect owner instead of trusting a raise.
                    self._fatal = PluginError("MAX login event buffer overflow")
                    return
                pending.append((kind, raw))
                return
            if kind == "message":
                data = mapping.message(raw, self.me)
            elif kind == "conversation":
                data = mapping.conversation(raw, self.me)
            else:
                data = (str(raw.chat_id), [str(mid) for mid in raw.message_ids])
            await self.event(kind, data)

        async def on_message(raw: Any, client: Any) -> None:
            await deliver("message", raw)

        async def on_chat(raw: Any, client: Any) -> None:
            await deliver("conversation", raw)

        async def on_delete(raw: Any, client: Any) -> None:
            await deliver("deleted", raw)

        async def on_raw(frame: Any, client: Any) -> None:
            if frame.opcode == Opcode.NOTIF_TYPING:
                if typing is not None and client is original_client and (activity := typing.take(frame)) is not None:
                    await self.event("typing", activity)
                return
            # Public pinned hook receives matched response frames too. App.start
            # consumes the LOGIN model but otherwise discards this metadata.
            if not self._editing_active:
                return
            if frame.opcode in {Opcode.LOGIN, Opcode.LOGIN2} and frame.cmd == Command.RESPONSE:
                config = frame.payload.get("config") if isinstance(frame.payload, dict) else None
                if config is not None:
                    self.edit_policy.observe(config)
                    self._observe_privacy(config)
                    self._observe_chat_mute(config)
                elif not isinstance(frame.payload, dict) or "config" in frame.payload:
                    self.edit_policy.reset()
                    self._observe_privacy(None)
                    self._observe_chat_mute(None)
            elif frame.opcode == Opcode.NOTIF_CONFIG and frame.cmd in {Command.REQUEST, Command.EVENT}:
                config = frame.payload.get("config") if isinstance(frame.payload, dict) else None
                self.edit_policy.observe(config, patch=True)
                self._observe_privacy(config)
                self._observe_chat_mute(config)
            if frame.opcode == Opcode.NOTIF_ATTACH and frame.cmd in {Command.REQUEST, Command.EVENT}:
                self._observe_upload(frame.payload)
            if frame.opcode != Opcode.LOGIN or frame.cmd != Command.RESPONSE:
                return
            if self._login_observed.is_set():
                self._fatal = PluginError("MAX returned duplicate LOGIN discovery metadata")
                return
            if not isinstance(frame.payload, dict):
                self._fatal = PluginError("MAX returned invalid LOGIN discovery metadata")
            elif "chatMarker" in frame.payload:
                try:
                    self._chat_marker = marker(frame.payload["chatMarker"])
                except PluginError as exc:
                    self._fatal = exc
            # Absent is explicitly unknown. It must not be changed into zero.
            self._login_observed.set()

        self.client.on_raw()(on_raw)
        self.client.on_message()(on_message)
        self.client.on_message_edit()(on_message)
        self.client.on_chat_update()(on_chat)
        self.client.on_message_delete()(on_delete)
        await self.client.connect()
        if self._fatal is not None:
            await self.close()
            raise self._fatal
        try:
            await asyncio.wait_for(self._login_observed.wait(), timeout=self.settings.request_timeout)
        except TimeoutError:
            raise PluginError("MAX LOGIN discovery metadata was not observed") from None
        if self._fatal is not None:
            raise self._fatal
        if self.client.me is None:
            raise AuthRequired("MAX login returned no profile")
        self.me = self.client.me.contact.id
        for kind, raw in pending:
            await deliver(kind, raw)
        self._profile_active = True

    async def snapshot(self) -> tuple[Any, list, list, list]:
        me = mapping.contact(self.client.me.contact)
        contacts = [mapping.contact(u) for u in self.client.contacts if u is not None]
        for contact in contacts:
            contact.is_contact = True
        raw_chats = await drain_chat_pages(self.client._app.invoke, list(self.client.chats or []),
                                           self._chat_marker, sleep=self._sleep)
        if self._fatal is not None:
            raise self._fatal
        chats = [mapping.conversation(chat, self.me) for chat in raw_chats]
        messages = {(str(cid), str(raw.id)): mapping.message(raw, self.me, cid)
                    for cid, rows in (self.client.messages or {}).items() for raw in rows
                    if raw.delayed_attributes is None and not service_receive.rejected(raw)
                    and (raw.sender is not None or mapping.service_attachment(raw) is not None)}
        for chat in raw_chats:
            raw = chat.last_message
            if (raw is not None and raw.delayed_attributes is None and not service_receive.rejected(raw)
                    and (raw.sender is not None or mapping.service_attachment(raw) is not None)):
                messages[(str(chat.id), str(raw.id))] = mapping.message(raw, self.me, chat.id)
        return me, contacts, chats, list(messages.values())

    async def wait_closed(self) -> None:
        await self.client._connection.wait_closed()

    async def close(self) -> None:
        self._profile_epoch += 1
        self._profile_active = False
        self._editing_active = False
        self.edit_policy.reset()
        self._privacy.clear()
        self._chat_mute.clear()
        self._invite_proofs.clear()
        for waiter in self._upload_ready.values():
            if not waiter.done():
                waiter.cancel()
        self._upload_ready.clear()
        if self.client is not None:
            await self.client.close()

    async def _contact_row(self, invoke, check, user_id):
        from pymax.api.response import require_payload_dict
        from pymax.api.users.payloads import FetchContactsPayload
        from pymax.protocol import Opcode

        response = await invoke(Opcode.CONTACT_INFO, FetchContactsPayload(contact_ids=[user_id]).to_payload())
        check()
        rows = require_payload_dict(response).get("contacts")
        if rows == []:
            raise NotFound(kind="user")
        if (not isinstance(rows, list) or len(rows) != 1 or not isinstance(rows[0], dict)
                or response_id(rows[0].get("id")) != user_id):
            raise PluginError("MAX did not return one full profile record")
        return rows[0]

    async def profile(self, user_id: int) -> Any:
        if type(user_id) is not int or not 0 < user_id < 2**63:
            raise PluginError("MAX profile identity is invalid")
        invoke, _, check = self._session()
        return profiles.project(await self._contact_row(invoke, check, user_id), user_id)

    async def preview_group_creation(self, user_id):
        invoke, me, check = self._session()
        if me == user_id:
            raise InvalidParams("The selected contact is the account owner", field="user_id")
        observed = groups.creation_contact(await self._contact_row(invoke, check, user_id), user_id)
        return observed, check

    async def own_profile_observation(self):
        invoke, me, check = self._session()
        row = await self._contact_row(invoke, check, me)
        profile = profiles.project(row, me)
        return profile, profiles.own_fields(row, profile)

    async def lookup_phone(self, phone):
        from pymax.api.response import require_payload_dict
        from pymax.api.users.payloads import SearchByPhonePayload
        from pymax.protocol import Opcode

        invoke, _, check = self._session()
        response = await invoke(Opcode.CONTACT_INFO_BY_PHONE, SearchByPhonePayload(phone=phone).to_payload())
        check()
        row = require_payload_dict(response).get("contact")
        if not isinstance(row, dict):
            raise PluginError("MAX did not return a phone lookup contact")
        ident = response_id(row.get("id"))
        if ident <= 0 or row.get("phone") not in {None, 0} and str(row["phone"]) != phone.lstrip("+"):
            raise PluginError("MAX returned another phone contact")
        return profiles.as_contact(row, ident)

    async def set_contact(self, user_id, add, names, dispatch):
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode

        invoke, me, check = self._session()
        if user_id == me:
            raise Forbidden("MAX cannot change the active account's contact membership")
        before = await self._contact_row(invoke, check, user_id)
        membership = profiles.membership(before)
        if membership is None:
            raise Unavailable("MAX contact membership is unavailable")
        fields = {}
        if names:
            if not add or not membership:
                raise NotSupported("MAX supports renaming existing contacts")
            originals = [n for n in before.get("names", []) if isinstance(n, dict) and n.get("type") == "CUSTOM"]
            if len(originals) > 1:
                raise PluginError("MAX returned conflicting custom names")
            original = originals[0] if originals else {}
            profile = profiles.project(before, user_id)
            if "firstName" not in names:
                fields["firstName"] = original.get("firstName", profile.first_name)
            if "lastName" not in names:
                last = original.get("lastName", profile.last_name)
                if last is not None:
                    fields["lastName"] = last
        elif add == membership:
            raise InvalidParams("MAX contact membership already has the requested state", field="add")
        action = "UPDATE" if names else "ADD" if add else "REMOVE"
        dispatch()
        response = await invoke(Opcode.CONTACT_UPDATE, {"contactId": user_id, "action": action, **fields, **names})
        check()
        payload = require_payload_dict(response)
        row = payload.get("contact")
        if row is None:
            row = await self._contact_row(invoke, check, user_id)
        profile = profiles.project(row, user_id)
        if profile.is_contact is not add:
            raise PluginError("MAX did not confirm the requested contact membership")
        if names:
            custom = [n for n in row["names"] if n.get("type") == "CUSTOM"]
            if len(custom) != 1 or any(custom[0].get(key) != value for key, value in names.items()):
                raise PluginError("MAX did not confirm the requested contact name")

    async def update_profile(self, fields, dispatch, *, reviewed=None):
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode

        invoke, me, check = self._session()
        original = await self._contact_row(invoke, check, me)
        before = profiles.project(original, me)
        if reviewed is not None:
            if profiles.own_fields(original, before) != reviewed:
                raise Unavailable("MAX profile changed after review")
            original_values = {"firstName": reviewed.first_name, "lastName": reviewed.last_name or "",
                               "description": reviewed.bio or ""}
            if any(original_values[name] == value for name, value in fields.items()):
                raise InvalidParams("The reviewed MAX profile patch must contain only changes")
        request = {"firstName": before.first_name}
        if before.last_name is not None:
            request["lastName"] = before.last_name
        request.update(fields)
        dispatch()
        reply = await invoke(Opcode.PROFILE, request)
        check()
        profile = require_payload_dict(reply).get("profile")
        if not isinstance(profile, dict):
            raise PluginError("MAX did not confirm the requested profile")
        contact = profile.get("contact")
        result = profiles.project(contact, me)
        expected = {"firstName": result.first_name, "lastName": result.last_name or "", "description": result.bio or ""}
        if any(expected[name] != value for name, value in fields.items()):
            raise PluginError("MAX did not confirm the requested profile fields")
        if "firstName" not in fields and result.first_name != before.first_name:
            raise PluginError("MAX returned a conflicting original first name")
        if "lastName" not in fields and (result.last_name or "") != (before.last_name or ""):
            raise PluginError("MAX returned a conflicting original last name")
        if "description" not in fields and (result.bio or "") != (before.bio or ""):
            raise PluginError("MAX returned a conflicting original profile bio")
        if reviewed is not None:
            after = profiles.own_fields(contact, result)
            if (after is None or "lastName" not in fields and after.last_name != reviewed.last_name
                    or "description" not in fields and after.bio != reviewed.bio):
                raise PluginError("MAX did not confirm a complete reviewed profile")
        return result

    def _observe_privacy(self, config):
        if not isinstance(config, dict):
            self._privacy.clear()
            return
        if "user" not in config:
            return
        row = config["user"]
        if not isinstance(row, dict):
            self._privacy.clear()
            return
        for key, (native, _, choices) in profiles.PRIVACY.items():
            if native not in row:
                continue
            value = profiles.PRIVACY_VALUE.get(row[native]) if isinstance(row[native], str) else None
            if value in choices:
                self._privacy[key] = value
            else:
                self._privacy.pop(key, None)

    async def privacy_rules(self):
        self._session()
        if not self._privacy:
            raise Unavailable("MAX has not returned the account's privacy settings")
        return [profiles.privacy_rule(key, self._privacy[key]) for key in profiles.PRIVACY if key in self._privacy]

    async def set_privacy(self, key, value, dispatch):
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode

        invoke, _, check = self._session()
        if key not in self._privacy:
            raise Unavailable("MAX has not returned this privacy setting")
        native, _, choices = profiles.PRIVACY[key]
        if value not in choices:
            raise InvalidParams("Invalid MAX privacy choice", field="value")
        raw_value = next(raw for raw, projected in profiles.PRIVACY_VALUE.items() if projected == value)
        dispatch()
        # Drop the old value once the request is in flight. A lost reply
        # cannot keep representing the pre-mutation value as current.
        self._privacy.pop(key, None)
        response = await invoke(Opcode.CONFIG, {"settings": {"user": {native: raw_value}}})
        check()
        payload = require_payload_dict(response)
        row = payload.get("user")
        if not isinstance(row, dict) or row.get(native) != raw_value:
            raise PluginError("MAX did not confirm the requested privacy setting")
        self._observe_privacy(payload)

    def _observe_chat_mute(self, config):
        if not isinstance(config, dict):
            self._chat_mute.clear()
            return
        if "chats" not in config:
            return
        rows = config["chats"]
        if not isinstance(rows, dict) or len(rows) > 10000:
            self._chat_mute.clear()
            return
        for key, row in rows.items():
            try:
                chat_id = response_id(key)
            except PluginError:
                continue
            value = row.get("dontDisturbUntil") if isinstance(row, dict) else None
            if type(value) is int and -1 <= value <= 253402300799999:
                if chat_id in self._chat_mute or len(self._chat_mute) < 10000:
                    self._chat_mute[chat_id] = value
            else:
                # Config patches replace this chat's settings record. Omission
                # no longer establishes this chat's former explicit value.
                self._chat_mute.pop(chat_id, None)

    async def set_chat_mute(self, chat_id, end, dispatch):
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode

        invoke, me, check = self._session()
        row = await self._one_chat(invoke, check, chat_id)
        _, chat = groups.chat_fields(row)
        if chat.type not in {"CHAT", "CHANNEL"} or chat.status not in groups.ACTIVE or me not in chat.participants:
            raise Forbidden("MAX does not confirm notification permissions in this chat")
        original = self._chat_mute.get(chat_id)
        if original is None:
            raise Unavailable("MAX has not returned the current chat notification setting")
        if original == end:
            raise InvalidParams("This MAX chat already has the requested mute setting", field="muted")
        if end > 0 and end <= int(time.time() * 1000):
            raise InvalidParams("The MAX mute end time has passed", field="mute_until")
        dispatch()
        self._chat_mute.pop(chat_id, None)
        response = await invoke(Opcode.CONFIG, {"settings": {"chats": {str(chat_id): {"dontDisturbUntil": end}}}})
        check()
        payload = require_payload_dict(response)
        chats = payload.get("chats")
        observed = chats.get(str(chat_id)) if isinstance(chats, dict) else None
        if not isinstance(observed, dict) or type(observed.get("dontDisturbUntil")) is not int or observed["dontDisturbUntil"] != end:
            raise PluginError("MAX did not confirm the requested chat mute setting")
        self._observe_chat_mute(payload)

    async def send_read_receipt(self, chat_id, message_id, dispatch):
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode

        invoke, me, check = self._session()
        raw = await self._one_message(invoke, check, chat_id, message_id)
        if raw is None:
            raise NotFound(kind="message")
        chat = await self._one_chat(invoke, check, chat_id)
        participants = chat.get("participants")
        mark = participants.get(str(me)) if isinstance(participants, dict) else None
        if type(mark) is not int or not 0 <= mark < 2**63:
            raise Unavailable("MAX did not return the account's current read mark")
        if mark >= raw.time:
            return None
        dispatch()
        response = await invoke(Opcode.CHAT_MARK, {"type": "READ_MESSAGE", "chatId": chat_id,
                                                  "messageId": message_id, "mark": raw.time})
        check()
        payload = require_payload_dict(response)
        confirmed, unread = payload.get("mark"), payload.get("unread")
        if (payload.get("success") is False or type(confirmed) is not int or confirmed < raw.time
                or type(unread) is not int or not 0 <= unread < 2**31):
            raise PluginError("MAX did not confirm the requested read mark")
        # A concurrent reader can advance farther. The timestamp does not identify
        # that later message, so only project the exact requested target.
        return unread if confirmed == raw.time else None

    async def edit_preflight(self, chat_id: int, message_id: int) -> EditTarget:
        from pymax.api.chats.payloads import GetChatInfoPayload
        from pymax.api.messages.payloads import GetMessagesPayload
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode
        from pymax.types.domain.chat import Chat
        from pymax.types.domain.message import Message

        if type(self.me) is not int:
            raise AuthRequired("MAX account identity is unavailable")
        if not self._editing_active:
            raise Unavailable("MAX edit connection is unavailable")
        generation = self.edit_policy.check()
        response = await self.client._app.invoke(Opcode.MSG_GET,
                        GetMessagesPayload(chat_id=chat_id, message_ids=[message_id]).to_payload())
        payload = require_payload_dict(response)
        if "chatId" in payload and response_id(payload["chatId"]) != chat_id or "postId" in payload:
            raise PluginError("MAX edit preflight contradicted the requested conversation")
        rows = payload.get("messages")
        if rows == []:
            raise NotFound(kind="message")
        if not isinstance(rows, list) or len(rows) != 1:
            raise PluginError("MAX edit preflight did not return one message")
        row = rows[0]
        plain_message(row, chat_id, message_id, self.me)
        Message.model_validate(row)
        response = await self.client._app.invoke(Opcode.CHAT_INFO,
                        GetChatInfoPayload(chat_ids=[chat_id]).to_payload())
        payload = require_payload_dict(response)
        if "chatId" in payload and response_id(payload["chatId"]) != chat_id or "postId" in payload:
            raise PluginError("MAX edit conversation preflight contradicted the requested conversation")
        chats = payload.get("chats")
        if not isinstance(chats, list) or len(chats) != 1:
            raise PluginError("MAX edit preflight did not return one conversation")
        writable_chat(chats[0], chat_id, self.me)
        Chat.model_validate(chats[0])
        self.edit_policy.check(row["time"], generation)
        return EditTarget(chat_id, message_id, row["time"], generation)

    def edit(self, target: EditTarget, text: str) -> Any:
        from pymax.api.messages.payloads import EditMessagePayload

        # These checks run before invoke can write. There is no await between
        # the last policy/age check and entering the single transport request.
        if not self._editing_active:
            raise Unavailable("MAX edit connection is unavailable")
        self.edit_policy.check(target.sent_at, target.policy_generation)
        payload = EditMessagePayload(chat_id=target.chat_id, message_id=target.message_id,
                                     text=text, elements=[]).to_payload()
        payload.pop("attachments", None)
        return self._edit(target, text, payload)

    async def _edit(self, target: EditTarget, text: str, payload: dict) -> Any:
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode
        from pymax.types.domain.message import Message

        response = await self.client._app.invoke(Opcode.MSG_EDIT, payload)
        payload = require_payload_dict(response)
        if "chatId" in payload and response_id(payload["chatId"]) != target.chat_id or "postId" in payload:
            raise PluginError("MAX edit acknowledgment contradicted the requested conversation")
        row = payload.get("message")
        plain_message(row, target.chat_id, target.message_id, self.me, edited=True)
        if row["text"] != text or row["time"] != target.sent_at:
            raise PluginError("MAX edit acknowledgment did not confirm the requested text")
        if not self._editing_active:
            raise Unavailable("MAX edit connection changed")
        self.edit_policy.check(generation=target.policy_generation)
        return mapping.message(Message.model_validate(row), self.me, target.chat_id)

    def _session(self):
        client, epoch, me = self.client, self._profile_epoch, self.me
        if type(me) is not int or not 0 < me < 2**63:
            raise AuthRequired("MAX account identity is unavailable")

        def check():
            if (client is None or self.client is not client or self._profile_epoch != epoch
                    or not self._profile_active or self._fatal is not None
                    or type(self.me) is not int or self.me != me):
                raise Unavailable("MAX connection changed during the operation")

        check()
        return client._app.invoke, me, check

    async def recent(self, chat_id: int, limit: int, *, before_ms: int | None = None) -> list:
        from pymax.api.messages.payloads import ChatHistoryPayload
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode

        invoke, me, check = self._session()
        boundary = int(time.time() * 1000) if before_ms is None else before_ms
        request = ChatHistoryPayload(chat_id=chat_id, forward=0, backward=limit, from_=boundary).to_payload()
        response = await invoke(Opcode.CHAT_HISTORY, request)
        check()
        envelope = require_payload_dict(response)
        rows = scoped_rows(envelope, chat_id, limit)
        originals, messages = {}, []
        for row in rows:
            raw = native_message(row, chat_id, view_service=True)
            if raw.id in originals:
                if row != originals[raw.id]:
                    raise PluginError("MAX returned conflicting copies of a history message")
                continue
            originals[raw.id] = row
            if before_ms is not None and (raw.time >= before_ms or raw.status == "REMOVED"):
                continue
            messages.append(mapping.message(raw, me, chat_id))
        return messages

    async def _one_message(self, invoke, check, chat_id: int, message_id: int, *, album=False, view_service=False,
                           media_limit=None, media_http=False):
        from pymax.api.messages.payloads import GetMessagesPayload
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode

        response = await invoke(Opcode.MSG_GET, GetMessagesPayload(chat_id=chat_id, message_ids=[message_id]).to_payload())
        check()
        rows = scoped_rows(require_payload_dict(response), chat_id, 1)
        if not rows:
            return None
        raw = native_message(rows[0], chat_id, view_service=view_service)
        if raw.id != message_id:
            raise PluginError("MAX returned another message")
        if media_limit is not None and raw.status != "REMOVED" and not (media_http and album):
            attachments = rows[0].get("attaches")
            part = attachments[0] if type(attachments) is list and len(attachments) == 1 else None
            kind = part.get("_type") if type(part) is dict else None
            if media_http and kind in ("PHOTO", "VIDEO", "AUDIO"):
                field = {"PHOTO": "photoId", "VIDEO": "videoId", "AUDIO": "audioId"}[kind]
                native_field = kind.lower() + "_id"
                native = media.selected_attachment(raw)
                ident = response_id(part.get(field))
                if (native_field in part or native is None or native.type != kind
                        or ident == 0 or ident != getattr(native, native_field)):
                    raise PluginError("MAX did not confirm the requested attachment")
            else:
                # The attachment model can coerce a bool or string into an integer.
                # A FILE must retain its positive integer size from the scoped wire row.
                media.require_bounded_size(part.get("size") if kind == "FILE" else None, media_limit)
        if album and raw.status != "REMOVED":
            expected = media.raw_album_ids(rows[0].get("attaches"), response_id, strict=media_http)
            if [key for key, _ in media.album_items(raw)] != expected:
                raise PluginError("MAX did not confirm the requested album membership")
        return None if raw.status == "REMOVED" else raw

    async def get_message(self, chat_id: int, message_id: int):
        invoke, me, check = self._session()
        raw = await self._one_message(invoke, check, chat_id, message_id, view_service=True)
        if raw is None:
            return None
        item = mapping.message(raw, me, chat_id)
        if item.action is None and item.reactions is None and raw.type == "USER":
            try:
                item.reactions = await message_actions.reactions_for(self, invoke, check, chat_id, message_id)
            except Exception:
                # Preserve the message and leave unconfirmed optional data unknown.
                check()
        return item

    async def media_source(self, chat_id: int, message_id: int, what: str, *, attachment_id=None,
                           max_bytes=None, bounded_http=False) -> media.Source:
        from pymax.api.messages.payloads import GetFilePayload, GetVideoPayload
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode
        from urllib.parse import urlsplit, urlunsplit

        invoke, _, check = self._session()
        raw = await self._one_message(invoke, check, chat_id, message_id, album=attachment_id is not None,
                                      media_limit=max_bytes, media_http=bounded_http)
        if raw is None:
            raise NotFound(kind="message")
        if attachment_id is None:
            att = media.selected_attachment(raw)
            if att is None:
                raise NotSupported("Select an attachment when downloading a MAX album")
        else:
            att = dict(media.album_items(raw)).get(attachment_id)
            if att is None:
                raise NotFound(kind="attachment")
        if what == "thumb":
            if att.type == "VIDEO" and att.thumbnail:
                return media.Source(att.thumbnail, "image")
            if att.type == "PHOTO" and att.base_url:
                url = urlsplit(media.https_url(att.base_url))
                return media.Source(urlunsplit(url._replace(query=(url.query + "&" if url.query else "") + "fn=w_320")), "image")
            raise NotFound(kind="thumbnail")
        http_check = check if bounded_http and max_bytes is not None else None
        if att.type == "PHOTO" and att.base_url:
            return media.Source(att.base_url, "image", http_check=http_check)
        if att.type == "FILE":
            request = GetFilePayload(chat_id=chat_id, message_id=message_id, file_id=att.file_id).to_payload()
            response = await invoke(Opcode.FILE_DOWNLOAD, {**request, "itemType": "REGULAR"})
            check()
            payload = require_payload_dict(response)
            if payload.get("unsafe") is not False:
                raise Forbidden("MAX has not marked this file safe to download")
            return media.Source(payload.get("url"), "file", att.size)
        if att.type == "VIDEO":
            request = GetVideoPayload(chat_id=chat_id, message_id=message_id, video_id=att.video_id).to_payload()
            response = await invoke(Opcode.VIDEO_PLAY, {**request, "token": att.token})
            check()
            payload = require_payload_dict(response)
            if http_check is not None:
                exact_media_reply(payload, chat_id, message_id, "videoId", att.video_id)
            for quality in (1080, 720, 480, 360, 240, 144):
                url = payload.get(f"MP4_{quality}")
                if isinstance(url, str) and url:
                    return media.Source(url, "video", http_check=http_check)
            raise NotSupported("MAX did not return a directly downloadable video")
        if att.type == "AUDIO" and att.audio_id is not None:
            request = {"chatId": chat_id, "messageId": message_id, "audioId": att.audio_id}
            if att.token is not None:
                request["token"] = att.token
            response = await invoke(Opcode.AUDIO_PLAY, request)
            check()
            payload = require_payload_dict(response)
            if http_check is not None:
                exact_media_reply(payload, chat_id, message_id, "audioId", att.audio_id)
            for name in ("opus", "m4a", "mp3"):
                url = payload.get(name)
                if isinstance(url, str) and url:
                    return media.Source(url, "audio", http_check=http_check)
        raise NotFound(kind="media")

    async def _one_chat(self, invoke, check, chat_id: int):
        from pymax.api.chats.payloads import GetChatInfoPayload
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode

        response = await invoke(Opcode.CHAT_INFO, GetChatInfoPayload(chat_ids=[chat_id]).to_payload())
        check()
        envelope = require_payload_dict(response)
        rows = envelope.get("chats")
        if rows == []:
            raise NotFound(kind="chat")
        if not isinstance(rows, list) or len(rows) != 1 or not isinstance(rows[0], dict):
            raise PluginError("MAX did not return the requested chat")
        if response_id(rows[0].get("id")) != chat_id:
            raise PluginError("MAX returned another chat")
        return rows[0]

    async def get_chat(self, chat_id, *, review_leave=False):
        invoke, me, check = self._session()
        row = await self._one_chat(invoke, check, chat_id)
        result = groups.project(row, me, invite=True)
        native_mute = self._chat_mute.get(chat_id)
        participants = row.get("participants")
        if (review_leave and row.get("type") in {"CHAT", "CHANNEL"} and row.get("status") in groups.ACTIVE
                and str(me) in participants):
            result.ext["max"]["group_join_member"] = str(me)
        if (native_mute is not None and row.get("type") in {"CHAT", "CHANNEL"}
                and row.get("status") in groups.ACTIVE and str(me) in participants):
            result.muted = native_mute == -1 or native_mute > int(time.time() * 1000)
            result.mute_until = mapping.timestamp(native_mute) if native_mute >= 0 else None
            result.ext["max"]["chat_settings"] = {"mute_state": "explicit", "can_set_mute": True,
                                                    "can_set_auto_delete": False}
        invite = (result.ext or {}).get("max", {}).get("group_invite_link")
        now = time.monotonic()
        self._invite_proofs = {key: proof for key, proof in self._invite_proofs.items() if proof[0] > now}
        if invite is None or invite["link"] is None:
            self._invite_proofs.pop(chat_id, None)
        elif chat_id in self._invite_proofs or len(self._invite_proofs) < 64:
            self._invite_proofs[chat_id] = (now + 60, hashlib.sha256(invite["link"].encode()).hexdigest())
        else:
            invite["can_rotate"] = False
        return (result, groups.leave_observation(row, me), check) if review_leave else result

    async def get_created_group(self, chat_id, selected_user):
        invoke, me, check = self._session()
        row = await self._one_chat(invoke, check, chat_id)
        if not groups.creation_members(row, me, selected_user):
            raise PluginError("MAX did not confirm both members of the created group")
        result = groups.project(row, me)
        result.member_count = 2
        result.is_forum = False
        result.ext["max"]["group_create_members"] = [str(me), str(selected_user)]
        return result

    async def _chat_update(self, invoke, check, chat_id, request):
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode

        response = await invoke(Opcode.CHAT_UPDATE, {"chatId": chat_id, **request})
        check()
        row = require_payload_dict(response).get("chat")
        if not isinstance(row, dict) or response_id(row.get("id")) != chat_id:
            raise PluginError("MAX returned another chat in the mutation acknowledgment")
        return row

    async def edit_group(self, chat_id, field, value, dispatch):
        invoke, me, check = self._session()
        before = await self._one_chat(invoke, check, chat_id)
        _, chat = groups.chat_fields(before)
        rights = groups.rights(chat, me)
        if chat.type not in {"CHAT", "CHANNEL"} or not rights[field]:
            raise Forbidden("MAX does not confirm permission for this group setting")
        if field == "permissions":
            if groups.permissions(chat) is None:
                raise Unavailable("MAX did not return the full group permission settings")
            requested = {name: v != inverse for key, v in value.items()
                         for name, inverse in [groups.PERMISSIONS[key]]}
            patch = {"options": requested}
        else:
            patch = {"theme" if field == "title" else "description": value}
        dispatch()
        result = await self._chat_update(invoke, check, chat_id, patch)
        if result.get("type") != chat.type:
            raise PluginError("MAX returned another conversation kind")
        if field == "permissions":
            options = result.get("options")
            if not isinstance(options, dict) or any(options.get(key) is not v for key, v in requested.items()):
                raise PluginError("MAX did not confirm the requested group permissions")
        elif result.get("title" if field == "title" else "description") != value:
            raise PluginError("MAX did not confirm the requested group text")
        return groups.project(result, me)

    async def member_page(self, chat_id, filter, limit, cursor, query=None):
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode

        invoke, me, check = self._session()
        scope = f"{me}:{chat_id}:{filter}:{query or ''}"
        key = self._member_cursor_key
        marker = groups.decode_cursor(key, scope, cursor)
        row = await self._one_chat(invoke, check, chat_id)
        _, chat = groups.chat_fields(row)
        if chat.type not in {"CHAT", "CHANNEL"} or chat.status not in groups.ACTIVE or me not in chat.participants:
            raise Forbidden("MAX did not confirm active membership")
        request = {"chatId": chat_id, "type": filter, "count": limit}
        if marker:
            request["marker"] = marker
        if query is not None:
            request["query"] = query
        response = await invoke(Opcode.CHAT_MEMBERS, request)
        check()
        payload = require_payload_dict(response)
        if "chatId" in payload and response_id(payload["chatId"]) != chat_id:
            raise PluginError("MAX returned members of another conversation")
        rows = groups.member_rows(payload, chat, limit, filter)
        next_marker = response_id(payload["marker"]) if "marker" in payload else 0
        if next_marker and (not rows or next_marker == marker):
            raise PluginError("MAX member page did not advance")
        return rows, groups.page_cursor(key, scope, next_marker) if next_marker else None

    async def create_group(self, title, users, dispatch, *, reviewed=None):
        from pymax.api.chats.payloads import CreateGroupAttach, CreateGroupMessage, CreateGroupPayload
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode

        invoke, me, check = self._session()
        if me in users:
            raise InvalidParams("The active account is already the group owner", field="user_ids")
        if reviewed is not None:
            if users != [reviewed.user_id]:
                raise Unavailable("The selected MAX contact has changed")
            fresh = await self._contact_row(invoke, check, reviewed.user_id)
            if groups.creation_contact(fresh, reviewed.user_id) != reviewed:
                raise Unavailable("The selected MAX contact has changed")
        cid = self._next_cid()
        request = CreateGroupPayload(message=CreateGroupMessage(cid=cid,
                    attaches=[CreateGroupAttach(title=title, user_ids=users)])).to_payload()
        dispatch()
        response = await invoke(Opcode.MSG_SEND, request)
        check()
        payload = require_payload_dict(response)
        row = payload.get("chat")
        ident, chat = groups.chat_fields(row)
        if (ident == 0 or ("chatId" in payload and response_id(payload["chatId"]) != ident)
                or chat.type != "CHAT" or chat.title != title or chat.owner != me or chat.status not in groups.ACTIVE
                or me not in chat.participants or not set(users).issubset(chat.participants)):
            raise PluginError("MAX did not confirm the requested group and members")
        if reviewed is not None and not groups.creation_members(row, me, reviewed.user_id):
            raise PluginError("MAX did not confirm the reviewed group members")
        return groups.project(row, me)

    async def preview_group_join(self, link):
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode

        invoke, me, check = self._session()
        preview = await invoke(Opcode.LINK_INFO, {"link": link})
        check()
        return groups.join_observation(require_payload_dict(preview).get("chat"), me), check

    async def join_group(self, link, dispatch, *, reviewed=None):
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode

        invoke, me, check = self._session()
        request = {"link": link}
        preview = await invoke(Opcode.LINK_INFO, request)
        check()
        before = require_payload_dict(preview).get("chat")
        ident, chat = groups.chat_fields(before)
        if chat.type not in {"CHAT", "CHANNEL"} or ident == 0:
            raise NotSupported("MAX link is not a group or channel invitation")
        if reviewed is not None and groups.join_observation(before, me) != reviewed:
            raise Unavailable("The reviewed MAX invitation changed")
        if me in chat.participants and chat.status in groups.ACTIVE:
            return groups.project(before, me), False
        dispatch()
        response = await invoke(Opcode.CHAT_JOIN, request)
        check()
        row = require_payload_dict(response).get("chat")
        joined_id, joined = groups.chat_fields(row)
        if joined_id != ident or joined.type != chat.type:
            raise PluginError("MAX join acknowledgment identifies another conversation")
        if me in joined.participants and joined.status in groups.ACTIVE:
            return groups.project(row, me), False
        pending = row.get("joinRequestTime")
        if type(pending) is int and pending > 0 and me not in joined.participants:
            return groups.project(row, me), True
        raise PluginError("MAX did not confirm a joined chat or pending request")

    async def group_invite(self, chat_id, revoke, dispatch, proof_digest=None):
        invoke, me, check = self._session()
        if revoke:
            proof = self._invite_proofs.get(chat_id)
            if (proof is None or proof[0] <= time.monotonic() or proof_digest is None
                    or not hmac.compare_digest(proof[1], proof_digest)):
                raise InvalidParams("Review the current MAX invite link before rotating it", field="revoke")
            self._invite_proofs.pop(chat_id)
        before = await self._one_chat(invoke, check, chat_id)
        _, chat = groups.chat_fields(before)
        if chat.type not in {"CHAT", "CHANNEL"} or not groups.rights(chat, me)["link"]:
            raise Forbidden("MAX did not confirm permission for the invite link")
        old = groups.private_link(chat.link)
        if not revoke:
            return old
        if proof[0] <= time.monotonic() or not hmac.compare_digest(proof[1], hashlib.sha256(old.encode()).hexdigest()):
            raise InvalidParams("The reviewed MAX invite link changed", field="revoke")
        dispatch()
        row = await self._chat_update(invoke, check, chat_id, {"revokePrivateLink": True})
        _, latest = groups.chat_fields(row)
        new = groups.private_link(latest.link)
        if latest.type != chat.type or new == old:
            raise PluginError("MAX did not confirm invite link rotation")
        return new

    async def leave_group(self, chat_id, dispatch, *, reviewed=None):
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode

        invoke, me, check = self._session()
        before = await self._one_chat(invoke, check, chat_id)
        _, chat = groups.chat_fields(before)
        if chat.type not in {"CHAT", "CHANNEL"} or not groups.rights(chat, me)["leave"]:
            raise Forbidden("MAX did not confirm permission to leave this chat")
        if reviewed is not None and groups.leave_observation(before, me) != reviewed:
            raise Unavailable("The reviewed MAX membership changed")
        dispatch()
        response = await invoke(Opcode.CHAT_LEAVE, {"chatId": chat_id})
        check()
        payload = require_payload_dict(response)
        row = payload.get("message")
        if row is not None and (not isinstance(row, dict) or row.get("chatId") is not None
                                and response_id(row["chatId"]) != chat_id):
            raise PluginError("MAX returned another conversation in the leave acknowledgment")
        after = await self._one_chat(invoke, check, chat_id)
        _, latest = groups.chat_fields(after)
        if latest.type != chat.type or me in latest.participants or latest.status not in {"LEFT", "REMOVED"}:
            raise PluginError("MAX has not confirmed departure from the requested chat")

    async def profile_photo_source(self, user_id):
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode

        invoke, _, check = self._session()
        await self._contact_row(invoke, check, user_id)
        response = await invoke(Opcode.CONTACT_PHOTOS, {"contactId": user_id, "from": 0, "count": 1})
        check()
        payload = require_payload_dict(response)
        if "contactId" in payload and response_id(payload["contactId"]) != user_id:
            raise PluginError("MAX returned another user's profile photo")
        total, urls = payload.get("total"), payload.get("urls")
        if type(total) is not int or total < 0 or not isinstance(urls, list) or len(urls) != int(total > 0):
            raise PluginError("MAX did not confirm the requested profile photo")
        return media.Source(urls[0], "image") if urls else None

    async def avatar_source(self, kind: str, ident: int, size: str | None) -> media.Source | None:
        invoke, _, check = self._session()
        if kind == "chat":
            row = await self._one_chat(invoke, check, ident)
            fields = ("baseIconUrl", "baseRawIconUrl")
        else:
            row = await self._contact_row(invoke, check, ident)
            fields = ("baseUrl", "baseRawUrl")
        primary, alternate = fields if size == "small" else fields[::-1]
        for name in (primary, alternate):
            url = row.get(name)
            if isinstance(url, str) and url:
                return media.Source(url, "image")
        return None

    def _observe_upload(self, payload):
        if not isinstance(payload, dict):
            return
        ids = [name for name in ("fileId", "videoId", "audioId") if payload.get(name) is not None]
        if len(ids) != 1:
            return
        name = ids[0]
        try:
            ident = response_id(payload[name])
        except PluginError:
            return
        waiter = self._upload_ready.get((name, ident))
        if waiter is not None and not waiter.done():
            waiter.set_result(payload.get("error") is None)

    async def upload(self, source, progress, owner):
        invoke, _, current = self._session()

        def check():
            owner()
            current()

        check()
        return await uploads.upload(self, invoke, check, source, progress, response_id)

    async def send_attachment(self, chat_id: int, text: str, reply_to: int | None, attachment: uploads.Uploaded):
        return await self.send_attachments(chat_id, text, reply_to, [attachment])

    async def send_attachments(self, chat_id: int, text: str, reply_to: int | None, attachments, *, dispatch=None):
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode

        invoke, me, check = self._session()
        cid = self._next_cid()
        parts_to_send = [item.payload for item in attachments]
        recording_kind = None
        if len(attachments) == 1:
            item = attachments[0]
            if item.kind == "AUDIO":
                recording_kind = "voice"
            elif item.kind == "VIDEO" and item.payload.get("videoType") == 1:
                recording_kind = "video_note"
                connection = getattr(self.client._app, "connection", None)
                parts_to_send[0] = video_note.send_payload(item.payload, getattr(connection, "protocol", None))
        message = {"text": text, "cid": cid, "elements": [], "attaches": parts_to_send}
        if reply_to is not None:
            message["link"] = {"type": "REPLY", "messageId": reply_to}
        if dispatch is not None:
            dispatch()
        response = await invoke(Opcode.MSG_SEND, {"chatId": chat_id, "notify": True, "message": message})
        check()
        if recording_kind is not None:
            uploads.require_recording_response(response, Opcode.MSG_SEND)
        envelope = require_payload_dict(response)
        payload = envelope
        if "message" in payload:
            echoed_chat = payload.get("chatId")
            if ((recording_kind is None or echoed_chat is not None) and response_id(echoed_chat) != chat_id
                    or payload.get("postId") is not None):
                raise PluginError("MAX returned an attachment confirmation for another conversation")
            payload = payload["message"]
        if reply_to is not None:
            validate_reply_ack(payload, chat_id, reply_to, me, cid)
        raw = native_message(payload, chat_id)
        parts = payload.get("attaches")
        if (raw.sender != me or raw.type != "USER" or raw.status == "REMOVED" or raw.text != text
                or raw.cid not in {None, cid} or not isinstance(parts, list) or len(parts) != len(attachments)):
            raise PluginError("MAX did not confirm the requested attachment")
        result = mapping.message(raw, me, chat_id)
        if len(attachments) == 1:
            attachment = attachments[0]
            kind = attachment.kind
            if recording_kind is not None:
                # A nullable chat or cid echo is optional on the original
                # response. The exact sender and attachment still bind it.
                if (result.media is None or result.media.kind != recording_kind or reply_to is None and raw.link is not None
                        or payload.get("chatId") is not None and response_id(payload["chatId"]) != chat_id
                        or payload.get("cid") is not None and response_id(payload["cid"]) != cid
                        or payload is not envelope and envelope.get("cid") is not None and response_id(envelope["cid"]) != cid):
                    raise PluginError("MAX did not confirm the requested recording")
                receipt = uploads.voice_receipt if recording_kind == "voice" else video_note.receipt
                result.media.duration = receipt(parts[0], attachment, response_id)
            else:
                identity = {"PHOTO": "photoId", "FILE": "fileId", "VIDEO": "videoId"}[kind]
                if (not isinstance(parts[0], dict) or parts[0].get("_type") != kind
                        or response_id(parts[0].get(identity)) != attachment.id or result.media is None):
                    raise PluginError("MAX did not confirm the requested attachment")
        else:
            expected = [f"{item.kind.lower()}:{item.id}" for item in attachments]
            if (reply_to is None and raw.link is not None or not (
                    "message" in envelope or payload.get("chatId") is not None)
                    or payload.get("cid") is not None and response_id(payload["cid"]) != cid
                    or media.raw_album_ids(parts, response_id) != expected
                    or [item["id"] for item in result.ext["max"].get("attachments", [])] != expected):
                raise PluginError("MAX did not confirm the exact requested album")
        return result

    def _next_cid(self):
        cid = max(int(time.time() * 1000), self.store.identity.get("last_cid", 0) + 1)
        self.store.identity["last_cid"] = cid
        self.store.save_identity()
        return cid

    async def send(self, chat_id: int, text: str, reply_to: int | None) -> Any:
        # send_message() interprets Markdown and generates a hidden cid. Use its
        # actual payload models + same invoke/response path for literal plain text.
        # Exactly one request. cid is NOT claimed to provide server deduplication.
        from pymax.api.messages.payloads import ReplyLink, SendMessagePayload, SendMessagePayloadMessage
        from pymax.api.response import require_payload_dict, require_payload_model
        from pymax.protocol import Opcode
        from pymax.types.domain.message import Message
        if reply_to is not None and type(self.me) is not int:
            raise AuthRequired("MAX account identity is unavailable")
        cid = self._next_cid()
        payload = SendMessagePayload(chat_id=chat_id, notify=True,
                    message=SendMessagePayloadMessage(text=text, cid=cid, elements=[], attaches=[],
                              link=ReplyLink(message_id=reply_to) if reply_to is not None else None))
        response = await self.client._app.invoke(Opcode.MSG_SEND, payload.to_payload())
        if reply_to is not None:
            validate_reply_ack(require_payload_dict(response), chat_id, reply_to, self.me, cid)
        raw = require_payload_model(response, Message)
        result = mapping.message(raw, self.me, chat_id)
        if result.chat_id != str(chat_id) or raw.sender != self.me:
            raise PluginError("MAX send response did not confirm this conversation and sender")
        return result

    async def send_scheduled(self, chat_id: int, text: str, reply_to: int | None, millis: int):
        from pymax.api.messages.payloads import (DelayedAttributes, ReplyLink, SendMessagePayload,
                                                SendMessagePayloadMessage)
        from pymax.protocol import Opcode
        from pymax.types.domain.message import Message

        invoke, me, check = self._session()
        app = self.client._app
        connection = app.connection
        cid = self._next_cid()
        payload = SendMessagePayload(chat_id=chat_id, notify=True, message=SendMessagePayloadMessage(
            text=text, cid=cid, elements=[], attaches=[],
            link=ReplyLink(message_id=reply_to) if reply_to is not None else None,
            delayed_attributes=DelayedAttributes(time_to_fire=millis, notify_sender=True),
        ))
        request = payload.to_payload()
        check()
        scheduled_text.require_future(millis)
        with scheduled_receive.original_response(connection, invoke, request) as confirm_original:
            response = await invoke(Opcode.MSG_SEND, request)
            confirm_original(response)
        check()
        if self.client._app is not app or app.connection is not connection:
            raise Unavailable("MAX connection changed during the scheduled send")
        row = scheduled_text.require_response(response, millis)
        if reply_to is not None:
            validate_reply_ack(row, chat_id, reply_to, me, cid, scheduled=True)
        if (response_id(row.get("id")) == 0 or response_id(row.get("sender")) != me
                or row.get("chatId") is not None and response_id(row["chatId"]) != chat_id
                or row.get("cid") is not None and response_id(row["cid"]) != cid
                or any(key in row for key in ("chat_id", "post_id", "delayed_attributes", "message"))
                or row.get("postId") is not None or row.get("error") is not None
                or row.get("type") != "USER" or row.get("status") in ("REMOVED", "EDITED")
                or row.get("text") != text or type(row.get("time")) is not int or row["time"] < 0
                or row.get("attaches", []) != [] or row.get("elements", []) != []
                or reply_to is None and row.get("link") is not None):
            raise PluginError("MAX did not confirm the requested scheduled message")
        result = mapping.message(Message.model_validate(row), me, chat_id)
        result.sent_at = scheduled_text.fire_time(millis)
        result.is_scheduled = True
        return result

    async def deletion_preflight(self, chat_id: int, message_ids: list[int], revoke: bool) -> None:
        from pymax.api.messages.payloads import GetMessagesPayload
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode
        from pymax.types.domain.message import Message
        if type(self.me) is not int:
            raise AuthRequired("MAX account identity is unavailable")
        response = await self.client._app.invoke(Opcode.MSG_GET,
                    GetMessagesPayload(chat_id=chat_id, message_ids=message_ids).to_payload())
        payload = require_payload_dict(response)
        if "chatId" in payload and response_id(payload["chatId"]) != chat_id:
            raise PluginError("MAX deletion preflight returned another conversation")
        if "postId" in payload:
            raise NotSupported("MAX comment deletion is not implemented")
        rows = payload.get("messages")
        if not isinstance(rows, list) or len(rows) > len(message_ids):
            raise PluginError("MAX returned invalid deletion preflight data")
        found = set()
        for row in rows:
            if not isinstance(row, dict):
                raise PluginError("MAX returned invalid deletion preflight data")
            response_id(row.get("id"))
            if row.get("chatId") is not None:
                response_id(row["chatId"])
            if row.get("sender") is not None:
                response_id(row["sender"])
            raw = Message.model_validate(row)
            # The actual MSG_GET request supplies parent context when chatId is
            # absent, just as the pinned wrapper does. Contradictions never move
            # an otherwise valid message into the requested conversation.
            if raw.id not in message_ids or raw.id in found or raw.chat_id not in {None, chat_id}:
                raise PluginError("MAX deletion preflight contradicted the requested messages")
            if raw.sender is None or raw.status == "REMOVED":
                raise NotFound(kind="message")
            if raw.type != "USER" or raw.post_id is not None or raw.delayed_attributes is not None:
                raise NotSupported("MAX deletion of comments, scheduled or service messages is not implemented")
            if revoke and raw.sender != self.me:
                raise Forbidden("MAX deletion for everyone requires an outgoing message")
            found.add(raw.id)
        if found != set(message_ids):
            raise NotFound(kind="message")

    async def delete(self, chat_id: int, message_ids: list[int], revoke: bool) -> None:
        from pymax.api.messages.payloads import DeleteMessagePayload
        from pymax.api.response import require_payload_dict
        from pymax.protocol import Opcode
        response = await self.client._app.invoke(Opcode.MSG_DELETE,
                    DeleteMessagePayload(chat_id=chat_id, message_ids=message_ids,
                                         for_me=not revoke).to_payload())
        payload = require_payload_dict(response)
        # The pinned convenience wrapper discards this response and always returns
        # True. The first-party command-66 ack instead identifies chat/message IDs;
        # require the whole selected set before returning protocol Empty success.
        rows = payload.get("messageIds")
        if (response_id(payload.get("chatId")) != chat_id or "postId" in payload
                or not isinstance(rows, list) or not rows or len(rows) > 200
                or {response_id(value) for value in rows} != set(message_ids)):
            raise PluginError("MAX deletion acknowledgment did not confirm the selected messages")


def exact_media_reply(payload, chat_id, message_id, field, attachment):
    other = "audioId" if field == "videoId" else "videoId"
    if any(key in payload for key in ("chat_id", "message_id", "postId", "post_id", "video_id", "audio_id", other)):
        raise PluginError("MAX returned a contradictory media source")
    for key, expected in (("chatId", chat_id), ("messageId", message_id), (field, attachment)):
        if key in payload and response_id(payload[key]) != expected:
            raise PluginError("MAX returned a contradictory media source")


def scoped_rows(envelope, chat_id, limit):
    if ("chatId" in envelope and response_id(envelope["chatId"]) != chat_id) or "postId" in envelope:
        raise PluginError("MAX message acknowledgment contradicted the requested conversation")
    chat = envelope.get("chat")
    if chat is not None and (not isinstance(chat, dict) or response_id(chat.get("id")) != chat_id):
        raise PluginError("MAX returned another conversation with the messages")
    rows = envelope.get("messages")
    if not isinstance(rows, list) or len(rows) > limit:
        raise PluginError("MAX did not return a bounded message list")
    return rows


def native_message(row, chat_id, *, view_service=False):
    from pymax.types.domain.message import Message

    if not isinstance(row, dict) or any(key in row for key in ("chat_id", "post_id", "delayed_attributes")):
        raise PluginError("MAX returned invalid message data")
    response_id(row.get("id"))
    sender = row.get("sender")
    if sender is not None or not view_service:
        response_id(sender)
    if ((row.get("chatId") is not None and response_id(row["chatId"]) != chat_id)
            or row.get("postId") is not None or row.get("delayedAttributes") is not None
            or type(row.get("time")) is not int or row["time"] < 0):
        raise PluginError("MAX returned a message outside the requested conversation or scope")
    payload = message_actions.normalize_polls(row)
    if view_service:
        payload = service_receive.capture(payload, parent_chat=chat_id)
    message = Message.model_validate(payload)
    if service_receive.rejected(message):
        raise PluginError("MAX service message scope is contradictory")
    if sender is None and mapping.service_attachment(message) is None:
        raise PluginError("MAX message has no sender identity")
    return message


def validate_reply_ack(row: Any, chat_id: int, reply_to: int, me: int, cid: int, *, scheduled=False) -> None:
    """Validate observed wire relation before models can coerce/omit its fields."""
    if not isinstance(row, dict):
        raise PluginError("MAX did not confirm the sent reply")
    response_id(row.get("id"))
    if (any(key in row for key in ("chat_id", "post_id", "delayed_attributes"))
            or row.get("chatId") is not None and response_id(row["chatId"]) != chat_id
            or response_id(row.get("sender")) != me
            or row.get("type") != "USER" or row.get("postId") is not None
            or (row.get("delayedAttributes") is not None) != scheduled or row.get("status") == "REMOVED"
            or row.get("cid") is not None and response_id(row["cid"]) != cid):
        raise PluginError("MAX did not confirm the sent reply scope")
    link = row.get("link")
    if (not isinstance(link, dict) or link.get("type") != "REPLY" or "chat_id" in link
            or response_id(link.get("chatId")) != chat_id):
        raise PluginError("MAX did not confirm the reply conversation")
    source = link.get("message")
    if (not isinstance(source, dict) or response_id(source.get("id")) != reply_to
            or any(key in source for key in ("chat_id", "post_id", "delayed_attributes"))
            or source.get("chatId") is not None and response_id(source["chatId"]) != chat_id
            or source.get("postId") is not None or source.get("delayedAttributes") is not None
            or source.get("status") == "REMOVED"):
        raise PluginError("MAX did not confirm the reply message")


def response_id(value: Any) -> int:
    """Validate int64 wire IDs without accepting bool/float coercion."""
    if type(value) is int and -(2**63) <= value < 2**63:
        return value
    if isinstance(value, str) and re.fullmatch(r"-?(0|[1-9][0-9]{0,18})", value):
        number = int(value)
        if -(2**63) <= number < 2**63 and str(number) == value:
            return number
    raise PluginError("MAX returned an invalid message identity")
