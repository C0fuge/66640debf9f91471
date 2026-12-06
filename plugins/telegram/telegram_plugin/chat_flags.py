"""Account-scoped preferences for a single ordinary Telegram dialog."""
import asyncio
import copy
from dataclasses import replace
from datetime import UTC, datetime
from time import monotonic

from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.registry import METHODS
from telethon import errors as tg, functions, types as tl, utils

from .mapping import archive_state, identifier, peer_id, resolve_chat
from . import chat_leave, pinned_order, folder_rules, sign_out
from . import group_metadata, group_slow_mode, group_invite_link, group_permissions, group_member_invite, group_member_ban, group_member_admin, join_requests, group_photo, group_photo_upload, group_photo_upload_wire, group_create, group_join, raw_transport, clear_history
from .session import translated

_UPDATES = (tl.Updates, tl.UpdatesCombined, tl.UpdatesTooLong, tl.UpdateShort,
            tl.UpdateShortMessage, tl.UpdateShortChatMessage, tl.UpdateShortSentMessage)
_CAPS = ("chat.leave", "chat.clear", "chat.get", "chat.flags", "chat.pin", "chat.mark_unread", "chat.archive", "chat.mute", "auto_delete", "group.edit", "group.photo", "group.photo.upload", *group_create.CAPS, *group_join.CAPS, "group.slow_mode", "group.invite_link", "group.permissions", *group_member_invite.CAPS, *group_member_ban.CAPS, *group_member_admin.CAPS, *join_requests.CAPS)


AUTHORITY_METHODS = frozenset((sign_out.READ, sign_out.METHOD, folder_rules.READ, folder_rules.METHOD, "folders.list", "folders.create", "folders.rename", "folders.delete", "folders.set_chats", pinned_order.READ, pinned_order.METHOD, "contacts.list", "chats.get", "chats.set_flags", "chats.set_auto_delete",
    "chats.clear_history", "chats.leave", "chats.sync", group_join.PREVIEW, group_join.METHOD, *group_metadata.METHODS, group_slow_mode.METHOD, group_invite_link.METHOD, group_permissions.METHOD,
    group_member_invite.PREVIEW, group_member_invite.METHOD, group_member_ban.PREVIEW, group_member_ban.METHOD,
    group_member_admin.PREVIEW, group_member_admin.METHOD, *join_requests.OPERATIONS,
    group_photo.METHOD, group_photo_upload.PREVIEW, group_create.PREVIEW, group_create.METHOD))


def invalidate(account):
    sign_out.invalidate(account)
    pinned_order.invalidate(account)
    folder_rules.invalidate(account)
    chat_leave.invalidate(account)
    clear_history.invalidate(account)
    work = account.data.pop("chat_settings_work", None)
    group_member_invite.revoke_proofs(work)
    account.data.pop("group_join_canonical", None)
    timer = account.data.pop("group_join_canonical_timer", None)
    if timer is not None:
        timer.cancel()
    account.data["chat_settings_ready"] = False


async def drain(account):
    await sign_out.drain(account)
    await pinned_order.drain(account)
    await folder_rules.drain(account)
    tasks = account.data.get("chat_settings_tasks", set())
    if tasks:
        await asyncio.shield(asyncio.gather(*tuple(tasks), return_exceptions=True))


def seconds(value, field):
    if type(value) is not int or not 0 <= value < 2**31:
        raise rpc.InvalidParams(field=field)
    return value


def mute_end(value):
    if (not isinstance(value, datetime) or value.tzinfo is None or value.utcoffset() is None
            or value.microsecond or not datetime.now(UTC) < value or not 0 < value.timestamp() < 2**31):
        raise rpc.InvalidParams("Choose a finite future mute time.", field="mute_until")
    return value.astimezone(UTC)


def validate(p, method):
    if method in (group_create.PREVIEW, group_create.METHOD, group_join.PREVIEW, group_join.METHOD):
        return
    if method in (group_photo.METHOD, group_photo_upload.PREVIEW):
        group_photo.validate(p)
        return
    if method == "contacts.list":
        return
    if method in join_requests.OPERATIONS:
        join_requests.validate(p, method)
        return
    if method in (group_member_admin.PREVIEW, group_member_admin.METHOD):
        group_member_admin.validate(p, method)
        return
    if method in (group_member_ban.PREVIEW, group_member_ban.METHOD):
        group_member_ban.validate(p, method)
        return
    if method in (group_member_invite.PREVIEW, group_member_invite.METHOD):
        group_member_invite.validate(p, method)
        return
    identifier(p.chat_id, "chat_id", peer=True)
    if getattr(p, "topic_id", None) is not None:
        raise rpc.InvalidParams(field="topic_id")
    if method == "chats.set_auto_delete":
        seconds(p.seconds, "seconds")
    elif method == "chats.set_flags":
        for field in ("pinned", "marked_unread", "archived", "muted"):
            value = getattr(p, field)
            if value is not None and type(value) is not bool:
                raise rpc.InvalidParams(field=field)
        if p.mute_until is not None and p.muted is not True:
            raise rpc.InvalidParams(field="mute_until")
        if p.muted is True:
            if p.mute_until is None:
                raise rpc.NotSupported("Choose a finite mute time; forever is unsupported.", capability="chat.mute")
            mute_end(p.mute_until)
    elif method in group_metadata.METHODS:
        group_metadata.validate(p, method)
    elif method == group_slow_mode.METHOD:
        group_slow_mode.validate(p)
    elif method == group_invite_link.METHOD:
        group_invite_link.validate(p)
    elif method == group_permissions.METHOD:
        group_permissions.validate(p)


class Guard:
    def __init__(self, plugin, account, client, work, state, required):
        self.plugin, self.account, self.client, self.work, self.state, self.required = plugin, account, client, work, state, required

    def __getattr__(self, key):
        return getattr(self.client, key)

    def check(self):
        if self.state.get("leave_guard") is not None:self.state["leave_guard"].check()
        if (self.plugin.accounts.get(self.account.id) is not self.account or not self.account.running
                or self.account.state != "connected" or self.account.data.get("client") is not self.client
                or self.account.data.get("chat_settings_work") is not self.work
                or self.account.data.get("chat_settings_ready", True) is not True
                or self.plugin.capabilities is not self.work["caps"]
                or self.plugin.core_api_version != self.work["version"]
                or self.plugin.init_params is not self.work["init"]
                or getattr(self.plugin.init_params, "api_version", None) != self.work["init_api"]
                or tuple(self.plugin.capabilities.get(k) for k in _CAPS) != self.work["cap_values"]):
            if self.state.get("photo"):
                group_photo.revoke(self.work)
            raise rpc.Unavailable("The original chat settings account run is unavailable.")
        if self.state.get("clear_owner") is not None:
            clear_history.check(self)
        if self.state.get("creation"):
            group_create.check(self)
        if self.state.get("joining") or self.state.get("canonical_join"):
            group_join.check(self)
        if self.state.get("join_requests"):
            join_requests.require(self.plugin)
            if (self.account.running is not True or self.account.data.get("chat_settings_ready") is not True
                    or join_requests.methods(self.plugin) != self.work["join_methods"]
                    or group_member_admin.handshake(self.plugin) != self.work["join_handshake"]):
                raise rpc.Unavailable("The original join request account run is unavailable.")
        if self.state.get("photo_upload"):
            try:
                group_photo_upload.check(self)
            except rpc.PluginError:
                group_photo.revoke(self.work)
                raise
        if self.state.get("photo"):
            try:
                group_photo.require(self.plugin)
            except rpc.PluginError:
                group_photo.revoke(self.work)
                raise
            if (self.account.running is not True or self.account.data.get("chat_settings_ready") is not True
                    or group_photo.methods(self.plugin) != self.work["photo_methods"]
                    or group_member_admin.handshake(self.plugin) != self.work["photo_handshake"]):
                group_photo.revoke(self.work)
                raise rpc.Unavailable("The original group photo account run is unavailable.")
        if self.state.get("member_admin"):
            group_member_admin.require(self.plugin)
            if (self.account.running is not True or self.account.data.get("chat_settings_ready") is not True
                    or group_member_admin.methods(self.plugin) != self.work["admin_methods"]
                    or group_member_admin.handshake(self.plugin) != self.work["admin_handshake"]):
                raise rpc.Unavailable("The original administrator account run is unavailable.")
        if self.state.get("member_ban") or self.state.get("member_admin") or self.state.get("join_requests") or self.state.get("photo"):
            if self.state.get("member_ban"):
                group_member_ban.require(self.plugin)
            key = self.work["host_self_key"]
            if (type(key) is not tuple or len(key) != 2 or type(key[0]) is not int or not 0 < key[0] < 2**63
                    or type(key[1]) is not int or not -(2**63) <= key[1] < 2**63 or key[1] == 0
                    or self.account.data.get("chat_settings_self_key") != key):
                if self.state.get("photo"):
                    group_photo.revoke(self.work)
                raise rpc.Unavailable("The original authenticated Telegram identity changed.")
        if self.state.get("member_invite"):
            group_member_invite.require(self.plugin)
        missing = [k for k in self.required if self.plugin.capabilities.get(k) is not True
                   and not isinstance(self.plugin.capabilities.get(k), dict)]
        if missing:
            raise rpc.NotSupported(capability=missing[0])
        if self.state["cancelled"]:
            raise rpc.Cancelled()
        if monotonic() >= self.state["deadline"]:
            raise rpc.RpcTimeout()

    async def call(self, operation, *args, **kwargs):
        self.check()
        try:
            if self.state.get("photo_upload"):
                return await group_photo_upload_wire.settle(operation(*args, **kwargs), self.state)
            return await operation(*args, **kwargs)
        finally:
            self.check()

    async def __call__(self, request):
        if self.state.get("leave_guard") is not None:
            return await raw_transport.raw(self.state["leave_guard"],request)
        if self.state.get("clear_read") is not None:
            # Every supporting read (notify/full-peer/participant too) belongs
            # to this same original getter, not just its Dialog observation.
            return await raw_transport.raw(self, request)
        if self.state.get("creation") or self.state.get("joining") or self.state.get("canonical_join"):
            return await raw_transport.raw(self, request)
        if self.state.get("photo_upload"):
            return await group_photo_upload_wire.raw(self, request)
        return await self.call(self.client, request)

    async def get_input_entity(self, peer):
        if self.state.get("leave_guard") is not None:
            # Preserve ordinary getter resolution, but only through this actual
            # raw owner. Its fallback observations cannot mint leave proof.
            return await clear_history.resolve_peer(self.state["leave_guard"],peer)
        if self.state.get("clear_read") is not None:
            return await clear_history.resolve_peer(self, peer)
        if self.state.get("canonical_join"):
            self.check()
            cid, access_hash = self.state["canonical_join"]["peer"]
            if type(peer) is not tl.PeerChannel or peer.channel_id != cid:
                raise group_metadata.fail()
            return tl.InputPeerChannel(cid, access_hash)
        if self.state.get("photo_upload"):
            self.check()
            try:
                # Pinned get_input_entity falls through to high-level _call on
                # cache miss. Photo jobs may only read its two existing caches.
                if type(peer) is not tl.PeerChannel:
                    raise group_metadata.fail()
                cached = self.client._mb_entity_cache.get(peer.channel_id)
                if cached is not None:
                    result = cached._as_input_peer()
                else:
                    try:
                        result = await group_photo_upload_wire.settle(
                            utils.maybe_async(self.client.session.get_input_entity(peer)), self.state)
                    except ValueError:
                        raise rpc.Unavailable("The original photo peer is not cached.") from None
                if type(result) is not tl.InputPeerChannel or result.channel_id != peer.channel_id:
                    raise group_metadata.fail()
                return result
            finally:
                self.check()
        return await self.call(self.client.get_input_entity, peer)

    async def get_me(self, **kwargs):
        if self.state.get("leave_guard") is not None:
            return await chat_leave.fresh_self_user(self.state["leave_guard"])
        if self.state.get("clear_read") is not None:
            return await clear_history.identity(self)
        if self.state.get("photo_upload") or self.state.get("canonical_join"):
            result = await self(functions.users.GetUsersRequest([tl.InputUserSelf()]))
            if type(result) is not list or len(result) != 1:
                raise group_metadata.fail()
            return result[0]
        return await self.call(self.client.get_me, **kwargs)

    async def identity(self):
        user = await self.get_me()  # A fresh full User, never cached input_peer=True.
        if (type(user) is not tl.User or user.is_self is not True or group_metadata.flag(user.min)
                or group_metadata.flag(user.deleted) or type(user.id) is not int or not 0 < user.id < 2**63
                or type(user.access_hash) is not int or not -(2**63) <= user.access_hash < 2**63):
            raise rpc.AuthRequired()
        peer = utils.get_input_peer(user, allow_self=False)
        if type(peer) is not tl.InputPeerUser or peer.user_id != user.id:
            raise rpc.AuthRequired()
        key = (peer.user_id, peer.access_hash)
        if (self.state.get("member_ban") or self.state.get("member_admin") or self.state.get("join_requests") or self.state.get("photo") or self.state.get("canonical_join")) and key != self.work["host_self_key"]:
            raise rpc.Unavailable("The original authenticated Telegram identity changed.")
        if (self.work["me"] is not None and peer.user_id != self.work["me"]
                or self.work["self_key"] is not None and key != self.work["self_key"]):
            raise rpc.Unavailable("The original Telegram identity changed.")
        self.work["me"] = peer.user_id
        self.work["self_key"] = key
        if self.state.get("member_ban") and self.state.get("ban_self_facts") is not None:
            if group_member_ban.identity(user, peer.user_id, peer.access_hash) != self.state["ban_self_facts"]:
                raise group_metadata.fail()
        if self.state.get("member_admin") and self.state.get("admin_self_facts") is not None:
            if group_member_ban.identity(user, peer.user_id, peer.access_hash) != self.state["admin_self_facts"]:
                raise group_metadata.fail()
        if self.state.get("join_requests") and self.state.get("join_self_facts") is not None:
            if group_member_ban.identity(user, peer.user_id, peer.access_hash) != self.state["join_self_facts"]:
                raise group_metadata.fail()
        if self.state.get("photo") and self.state.get("photo_self_facts") is not None:
            if (user.bot is not False or group_member_ban.identity(user, peer.user_id, peer.access_hash)
                    != self.state["photo_self_facts"]):
                raise group_metadata.fail()
        self.state["self"] = copy.deepcopy(user)

    async def mutate(self, request):
        await self.identity()
        self.check()
        self.state["dispatched"] = True
        try:
            return await self(request)
        except Exception as exc:
            error = translated(exc)
            if not self.state["acknowledged"] and isinstance(error, (rpc.Forbidden, rpc.InvalidParams, rpc.NotFound, rpc.FloodWait, rpc.AuthRequired)):
                self.state["rejected"] = True
            raise


async def perform(guard, pool, p, method):
    try:
        if guard.state.get("clear_final"):
            async with guard.state["clear_owner"]["lock"]:
                guard.check()
                result = await clear_history.execute(guard)
                guard.check()
                clear_history.finish(guard, success=True)
                return result
        if guard.state.get("canonical_join"):
            async with guard.state["join_owner"]["lock"]:
                guard.check()
                await guard.identity()
                result = await get(guard, p.chat_id)
                await guard.identity()
                guard.check()
                return await chat_leave.publish(guard,result)
        if guard.state.get("joining"):
            async with guard.state["join_owner"]["lock"]:
                guard.check()
                result = await (group_join.preview(guard, p) if method == group_join.PREVIEW else group_join.execute(guard, p))
                guard.check()
                group_join.finish_receipt(guard, success=True)
                if method == group_join.METHOD:
                    group_join.retain_canonical(guard)
                return result
        if guard.state.get("creation"):
            async with guard.state["create_owner"]["lock"]:
                guard.check()
                result = await (group_create.preview(guard, p) if method == group_create.PREVIEW
                    else group_create.execute(guard, p))
                guard.check()
                group_create.finish_receipt(guard, success=True)
                return result
        if guard.state.get("photo_upload"):
            # Deadline/caller loss revokes authority around each await, without
            # cancelling the actual sender/source task or releasing its lane.
            async with guard.account.data["sync_lock"]:
                guard.check()
                return await (group_photo_upload.preview(guard, p) if method == group_photo_upload.PREVIEW
                    else group_photo_upload.execute(guard, p))
        if guard.state.get("clear_read") is not None:
            # N0/caller loss revokes publication through Guard.check, never
            # cancels an auxiliary sender or releases this original read lock.
            async with guard.state["clear_owner"]["lock"]:
                guard.check()
                await guard.identity()
                result = await get(guard, p.chat_id)
                await guard.identity()
                guard.check()
                return await chat_leave.publish(guard,clear_history.publish(guard,publish_views(guard,result)))
        async with asyncio.timeout(max(0, guard.state["deadline"] - monotonic())):
            async with guard.account.data["sync_lock"]:
                await guard.identity()
                if method == "contacts.list":
                    from . import sync
                    result = dto.ContactsResult(contacts=await sync.contacts(guard))
                elif method == join_requests.LIST:
                    result = await join_requests.list_requests(guard, p)
                elif method == join_requests.PREVIEW:
                    result = await join_requests.preview(guard, p)
                elif method == join_requests.METHOD:
                    result = await join_requests.execute(guard, p)
                elif method == group_member_admin.PREVIEW:
                    result = await group_member_admin.preview(guard, p)
                elif method == group_member_admin.METHOD:
                    result = await group_member_admin.execute(guard, p)
                elif method == group_member_ban.PREVIEW:
                    result = await group_member_ban.preview(guard, p)
                elif method == group_member_ban.METHOD:
                    result = await group_member_ban.execute(guard, p)
                elif method == group_member_invite.PREVIEW:
                    result = await group_member_invite.preview(guard, p)
                elif method == group_member_invite.METHOD:
                    result = await group_member_invite.execute(guard, p)
                elif method == "chats.get":
                    result = await get(guard, p.chat_id)
                elif method == "chats.set_flags":
                    result = await set_flags(guard.account, guard, p)
                elif method == group_photo.METHOD:
                    result = await group_photo.execute(guard, p)
                elif method in group_metadata.METHODS:
                    result = await group_metadata.execute(guard, p, method)
                elif method == group_slow_mode.METHOD:
                    result = await group_slow_mode.execute(guard, p)
                elif method == group_invite_link.METHOD:
                    result = await group_invite_link.execute(guard, p)
                elif method == group_permissions.METHOD:
                    result = await group_permissions.execute(guard, p)
                else:
                    result = await set_auto_delete(guard.account, guard, p)
                await guard.identity()
                if method == "chats.get":
                    result = publish_views(guard, result)
                    result = clear_history.publish(guard, result)
                    result = await chat_leave.publish(guard,result)
                elif method in (join_requests.LIST, join_requests.PREVIEW):
                    result = join_requests.publish(guard, result)
                elif method == group_member_admin.PREVIEW:
                    result = group_member_admin.publish_preview(guard, result)
                elif method == group_member_ban.PREVIEW:
                    result = group_member_ban.publish_preview(guard, result)
                elif method == group_member_invite.PREVIEW:
                    result = group_member_invite.publish_preview(guard, result)
                return result
    except (Exception, asyncio.CancelledError) as exc:
        if guard.state.get("clear_final"):
            clear_history.finish(guard)
            if guard.state["dispatched"]:
                raise clear_history.unknown() from None
            raise translated(exc) if isinstance(exc, Exception) else rpc.Cancelled() from None
        if guard.state.get("canonical_join"):
            raise rpc.Unavailable("The original joined group could not be observed.") from None
        if guard.state.get("joining"):
            error = group_join.terminal_error(guard, exc)
            group_join.finish_receipt(guard, error=error)
            raise error from None
        if guard.state.get("creation"):
            error = group_create.terminal_error(guard, exc)
            group_create.finish_receipt(guard, error=error)
            raise error from None
        error = translated(exc) if isinstance(exc, Exception) else rpc.Cancelled()
        if guard.state["dispatched"] and not guard.state["rejected"]:
            raise uncertain(error) from None
        if guard.state.get("photo_upload") and method == group_photo.METHOD:
            error = group_photo_upload.prefinal(error, guard.state)
        raise error from None
    finally:
        if guard.state.get("photo_upload"):
            guard.plugin._photo_boundary.parents.pop(guard.state["photo_parent"].id, None)
        pool["accounts"].discard(guard.state.get("lane_account_id", guard.account.id))


def publish_views(guard, result):
    # All original group proof families share one bounded plugin-wide capacity.
    # Expired observations are not live; never evict a live sibling to admit one.
    now = monotonic()
    count = group_member_invite.proof_count(guard.plugin)
    conversation = result.conversation
    ext = copy.deepcopy(conversation.ext or {})
    namespace = ext.get("telegram", {})
    for key, issue, fields in (("group_view", "group_issue", ("can_edit_title", "can_edit_about")),
                               ("slow_view", "slow_issue", ("can_set",)),
                               ("invite_view", "invite_issue", ("can_reuse", "can_rotate")),
                               ("permissions_view", "permissions_issue", ("can_set",)),
                               (group_photo.FAMILY, "photo_issue", ("can_remove",))):
        meta = namespace.get({"group_view": "group_metadata", "slow_view": "group_slow_mode",
                              "invite_view": "group_invite_link", "permissions_view": "group_permissions",
                              group_photo.FAMILY: "group_photo"}[key])
        snapshot = guard.state.get(issue)
        eligible = meta is not None and (key == "group_view" or any(meta.get(field) is True for field in fields))
        if eligible and snapshot is not None and count < 64 and guard.state["started"] + 60 > now:
            guard.work[key] = {"snapshot": snapshot, "me": guard.work["me"], "self_key": guard.work["self_key"],
                               "expires": guard.state["started"] + 60}
            if key in ("invite_view", group_photo.FAMILY):
                view = guard.work[key]
                timer_key = "invite_timer" if key == "invite_view" else "photo_timer"
                def expire(work=guard.work, original=view, family=key, timer=timer_key):
                    if work.get(family) is original:
                        work[family] = None
                    work.pop(timer, None)
                guard.work[timer_key] = asyncio.get_running_loop().call_later(max(0, view["expires"] - monotonic()), expire)
            count += 1
        elif meta is not None:
            for field in fields:
                meta[field] = False
            if key == "permissions_view" and "writable_keys" in meta:
                meta["writable_keys"] = []
    return dto.ChatsGetResult(conversation=replace(conversation, ext=ext))


def original_work(plugin, account, client):
    values = tuple(copy.deepcopy(plugin.capabilities.get(k)) for k in _CAPS)
    work = account.data.get("chat_settings_work")
    if (work is None or work["client"] is not client or work["caps"] is not plugin.capabilities
            or work["cap_values"] != values or work["version"] != plugin.core_api_version
            or work["init"] is not plugin.init_params
            or work["init_api"] != getattr(plugin.init_params, "api_version", None)):
        group_member_invite.revoke_proofs(work)
        work = {"client": client, "caps": plugin.capabilities, "cap_values": values, "me": None, "self_key": None,
                "version": copy.deepcopy(plugin.core_api_version), "init": plugin.init_params,
                "host_self_key": copy.deepcopy(account.data.get("chat_settings_self_key")),
                "admin_methods": group_member_admin.methods(plugin),
                "admin_handshake": group_member_admin.handshake(plugin),
                "join_methods": join_requests.methods(plugin), "join_handshake": group_member_admin.handshake(plugin),
                "photo_methods": group_photo.methods(plugin), "photo_handshake": group_member_admin.handshake(plugin),
                "upload_methods": group_photo_upload.methods(plugin),
                "upload_sender": getattr(client, "_sender", None),
                "init_api": getattr(plugin.init_params, "api_version", None), "group_view": None, "slow_view": None,
                sign_out.FAMILY: None, folder_rules.FAMILY: None, pinned_order.FAMILY: None, clear_history.FAMILY: None, "profile_update_view": None, "invite_view": None, "permissions_view": None, "member_invite_view": None, "member_ban_view": None, "member_admin_view": None, "join_requests_view": None, group_photo.FAMILY: None, group_create.FAMILY: None, group_join.FAMILY: None}
        account.data["chat_settings_work"] = work
    return work


async def invoke(plugin, account, client, p, method):
    folder_rules.handler_admission(plugin,account,method)
    pinned_order.handler_admission(plugin,account,method)
    chat_leave.handler_admission(plugin,account,method)
    # Direct/internal invocations are also admissions, but cannot mint a raw proof.
    clear_admission = clear_history.handler_admission(plugin, account, method)
    if method != "chats.get":
        clear_admission = None
    # Admission anchors precede every callback, lock wait and network await.
    from contact_hub_sdk import current_request
    admitted = (getattr(current_request(), "_native_join_started", None)
        if method in (group_join.PREVIEW, group_join.METHOD) else None)
    admitted = clear_admission["started"] if clear_admission is not None else (monotonic() if type(admitted) is not float else admitted)
    canonical = group_join.take_canonical(account, getattr(p, "chat_id", None)) if method == "chats.get" else None
    prior_work = account.data.get("chat_settings_work")
    create_saved = None if prior_work is None else prior_work.get(group_create.FAMILY)
    from contact_hub_sdk import current_request
    join_ctx = current_request()
    consumed = getattr(join_ctx, "_native_join_admission", None)
    join_saved = (consumed[1] if type(consumed) is tuple and len(consumed) == 2
        and consumed[0] is prior_work else None)
    if prior_work is not None:
        prior_work[group_join.FAMILY] = None
        timer = prior_work.pop("group_join_timer", None)
        if timer is not None:
            timer.cancel()
    joining = method in (group_join.PREVIEW, group_join.METHOD)
    if joining:
        group_join.boundary_module.revoke(plugin, account.id, siblings=True)
        from contact_hub_sdk import current_request
        ctx = current_request()
        p = group_join.boundary_module.params(ctx.raw_params if ctx is not None else None)
        group_join.require(plugin)
    if prior_work is not None:
        # Every settings-family admission revokes creation even when validation,
        # support negotiation or a subsequent read fails. Never revive on A-B-A.
        prior_work[group_create.FAMILY] = None
        timer = prior_work.pop("create_timer", None)
        if timer is not None:
            timer.cancel()
    creation = method in (group_create.PREVIEW, group_create.METHOD)
    if creation:
        group_member_invite.revoke_proofs(prior_work)
        from contact_hub_sdk import current_request
        ctx = current_request()
        p = group_create.wire.params(ctx.raw_params if ctx is not None else None, method)
        group_create.require(plugin)
    if method in (group_photo.METHOD, group_photo_upload.PREVIEW):
        p = group_photo.validate(p)  # Freeze intent and raw omitted-path presence.
    if p.account_id != account.id:
        raise rpc.InvalidParams(field="account_id")
    validate(p, method)  # Every combination is checked before any constituent write.
    upload = method == group_photo_upload.PREVIEW or method == group_photo.METHOD and getattr(p, "path", None) is not None
    parent = None
    if upload:
        try:
            group_photo_upload.require(plugin)
            parent = group_photo_upload.original_parent(plugin, account, method)
        except rpc.PluginError:
            group_photo.revoke(account.data.get("chat_settings_work"))
            raise
    photo = method in (group_photo.METHOD, group_photo_upload.PREVIEW) or (method == "chats.get" and group_photo.version_supported(plugin)
        and all(plugin.capabilities.get(key) is True for key in group_photo.CAPS))
    if photo:
        try:
            group_photo.require(plugin)
        except rpc.PluginError:
            group_photo.revoke(account.data.get("chat_settings_work"))
            raise
    join = method in join_requests.OPERATIONS
    if join:
        join_requests.require(plugin)
        p = join_requests.freeze(p, method)
    member_admin = method in (group_member_admin.PREVIEW, group_member_admin.METHOD)
    if member_admin:
        group_member_admin.require(plugin)
    member_ban = method in (group_member_ban.PREVIEW, group_member_ban.METHOD)
    if member_ban:
        group_member_ban.require(plugin)
    member_invite = method in (group_member_invite.PREVIEW, group_member_invite.METHOD)
    if member_invite:
        group_member_invite.require(plugin)
    required = (list(group_join.CAPS) if joining else
                list(group_create.CAPS) if creation else
                [*group_photo.CAPS, group_photo_upload.CAP] if upload else
                list(group_photo.CAPS) if method == group_photo.METHOD else
                list(join_requests.CAPS) if join else
                list(group_member_admin.CAPS) if member_admin else
                list(group_member_ban.CAPS) if member_ban else
                list(group_member_invite.CAPS) if member_invite else
                ["contacts.list"] if method == "contacts.list" else
                ["chat.get", "group.permissions"] if method == group_permissions.METHOD else
                ["chat.get", "group.invite_link"] if method == group_invite_link.METHOD else
                ["chat.get", "group.slow_mode"] if method == group_slow_mode.METHOD else
                ["chat.get", "group.edit"] if method in group_metadata.METHODS else
                ["chat.get" if method == "chats.get" else "auto_delete" if method == "chats.set_auto_delete" else "chat.flags"])
    if method == "chats.set_flags":
        required += [cap for field, cap in (("pinned", "chat.pin"), ("marked_unread", "chat.mark_unread"),
                     ("archived", "chat.archive"), ("muted", "chat.mute")) if getattr(p, field) is not None]
    pool = getattr(plugin, "_chat_settings_pool", None)
    if pool is None:
        pool = {"accounts": set(), "tasks": set()}
        plugin._chat_settings_pool = pool
    if account.id in pool["accounts"] or len(pool["accounts"]) >= 4:
        raise rpc.Unavailable("Chat settings are already busy.")
    work = original_work(plugin, account, client)
    started = admitted
    state = {"cancelled": False, "dispatched": False, "acknowledged": False, "rejected": False,
             "deadline": started + METHODS[method].timeout_seconds, "started": started, "group_view": None,
             "lane_account_id": account.id,
             "member_invite": member_invite, "member_ban": member_ban, "member_admin": member_admin, "join_requests": join, "photo": photo}
    state["canonical_join"] = canonical
    state["joining"] = joining
    if canonical:
        state["deadline"] = min(state["deadline"], canonical["expires"])
        state["join_owner"] = group_join.capture(plugin, account, client, work, method)
        if not group_join.same_interval(canonical["owner"], state["join_owner"]):
            raise rpc.Unavailable("The original joined group read interval changed.")
    if joining:
        state["join_owner"] = group_join.capture(plugin, account, client, work, method)
    state["creation"] = creation
    if creation:
        state["create_owner"] = group_create.capture(plugin, account, client, work, method)
    state["photo_upload"], state["photo_parent"] = upload, parent
    if photo and not upload:
        state["deadline"] = min(state["deadline"], started + 60)
    if (clear_admission is not None and clear_history.supported(plugin) and canonical is None
            and clear_admission.get("valid") is True):
        state["clear_read"] = clear_admission
        state["deadline"] = min(state["deadline"], clear_admission["expires"])
        state["clear_owner"] = clear_history.capture(plugin, account, client, work, method)
        clear_admission["working"] = True
    guard = Guard(plugin, account, client, work, state, required)
    if method=="chats.get":chat_leave.attach_job(guard)
    if state.get("clear_read") is not None:
        clear_admission["read_guard"] = guard
    guard.check()
    admission_error = None
    if join:
        try:
            join_requests.consume(guard, p, method)
        except rpc.PluginError as exc:
            if method == join_requests.LIST:
                raise  # A foreign/replayed cursor is never admitted or read.
            admission_error = exc
    # Consume this exact one-use intent before invalidating sibling families.
    state[group_join.FAMILY] = join_saved if prior_work is work and method == group_join.METHOD else None
    work[group_join.FAMILY] = None
    if state[group_join.FAMILY] is not None:
        state["deadline"] = min(state["deadline"], state[group_join.FAMILY]["expires"])
    state[group_create.FAMILY] = create_saved if prior_work is work else None
    work[group_create.FAMILY] = None
    if method == group_create.METHOD and state[group_create.FAMILY] is not None:
        state["deadline"] = min(state["deadline"], state[group_create.FAMILY]["expires"])
    if method != group_create.METHOD:
        state[group_create.FAMILY] = None
    work[join_requests.FAMILY] = None
    state["group_view"], work["group_view"] = work["group_view"], None
    state["slow_view"], work["slow_view"] = work["slow_view"], None
    state["invite_view"], work["invite_view"] = work["invite_view"], None
    state["permissions_view"], work["permissions_view"] = work["permissions_view"], None
    state["member_invite_view"], work["member_invite_view"] = work["member_invite_view"], None
    state["member_ban_view"], work["member_ban_view"] = work.get("member_ban_view"), None
    state["member_admin_view"], work["member_admin_view"] = work.get("member_admin_view"), None
    state[group_photo.FAMILY], work[group_photo.FAMILY] = work.get(group_photo.FAMILY), None
    # The captured original proofs above belong only to this attempt. Revoke
    # every shared slot from the canonical family set, including clear_view.
    group_member_invite.revoke_proofs(work)
    if method != group_invite_link.METHOD:
        state["invite_view"] = None
    if method in group_metadata.METHODS and state["group_view"] is not None:
        state["deadline"] = min(state["deadline"], state["group_view"]["expires"])
    if method == group_slow_mode.METHOD and state["slow_view"] is not None:
        state["deadline"] = min(state["deadline"], state["slow_view"]["expires"])
    if method == group_invite_link.METHOD and state["invite_view"] is not None:
        state["deadline"] = min(state["deadline"], state["invite_view"]["expires"])
    if method == group_permissions.METHOD and state["permissions_view"] is not None:
        state["deadline"] = min(state["deadline"], state["permissions_view"]["expires"])
    if method == group_member_invite.METHOD and state["member_invite_view"] is not None:
        state["deadline"] = min(state["deadline"], state["member_invite_view"]["expires"])
    if method != group_member_invite.METHOD:
        state["member_invite_view"] = None
    if method == group_member_ban.METHOD and state["member_ban_view"] is not None:
        state["deadline"] = min(state["deadline"], state["member_ban_view"]["expires"])
    if method != group_member_ban.METHOD:
        state["member_ban_view"] = None
    if method == group_member_admin.METHOD and state["member_admin_view"] is not None:
        state["deadline"] = min(state["deadline"], state["member_admin_view"]["expires"])
    if method != group_member_admin.METHOD:
        state["member_admin_view"] = None
    if method == group_photo.METHOD and state[group_photo.FAMILY] is not None:
        state["deadline"] = min(state["deadline"], state[group_photo.FAMILY]["expires"])
    if method != group_photo.METHOD:
        state[group_photo.FAMILY] = None
    if admission_error is not None:
        raise admission_error
    if method == group_join.METHOD:
        group_join.reserve(guard)
    if method == group_create.METHOD:
        group_create.reserve(guard)
    pool["accounts"].add(account.id)
    owned = account.data.setdefault("chat_settings_tasks", set())
    if upload:
        plugin._photo_boundary.parents[parent.id] = state
    try:
        task = asyncio.create_task(perform(guard, pool, p, method))
        if state.get("leave_guard") is not None:
            leave=state["leave_guard"].state
            leave["task"]=task;leave["admission"]["working"]=True
    except BaseException:
        if joining:
            group_join.finish_receipt(guard, error=rpc.Unavailable())
        if creation:
            group_create.finish_receipt(guard, error=rpc.Unavailable())
        if upload:
            plugin._photo_boundary.parents.pop(parent.id, None)
        pool["accounts"].discard(account.id)
        raise
    pool["tasks"].add(task)
    owned.add(task)
    def completed(task):
        if state.get("leave_guard") is not None:
            leave=state["leave_guard"].state;leave["admission"]["working"]=False
            if leave["admission"]["valid"] is not True:chat_leave.expire(leave["admission"])
        if state.get("clear_read") is not None:
            state["clear_read"]["working"] = False
            if state["clear_read"]["valid"] is not True:
                clear_history.expire(state["clear_read"])
        pool["tasks"].discard(task)
        owned.discard(task)
        if not task.cancelled():
            task.exception()
    task.add_done_callback(completed)
    try:
        return await asyncio.shield(task)
    except asyncio.CancelledError:
        state["cancelled"] = True
        if state.get("clear_read") is not None:
            clear_history.expire(state["clear_read"])
            try:
                await raw_transport.settle(task, state)
            except (Exception, asyncio.CancelledError):
                pass
            raise rpc.Cancelled() from None
        if joining or canonical:
            try:
                await raw_transport.settle(task, state)
            except (Exception, asyncio.CancelledError):
                pass
            raise group_join.unknown() from None
        if creation:
            try:
                await raw_transport.settle(task, state)
            except (Exception, asyncio.CancelledError):
                pass
            if state["dispatched"]:
                raise group_create.unknown() from None
            raise rpc.Cancelled() from None
        if upload:
            # The SDK cannot serialize even an error before ALL actual original
            # source/part/final/readback work ends. Repeated cancellation drains.
            return await group_photo_upload_wire.settle(task, state)
        if state["dispatched"]:
            raise uncertain() from None
        raise rpc.Cancelled() from None


def uncertain(error=None):
    message = "Dialog changes may have applied. Refresh the chat list to confirm."
    data = {"reason": "outcome_unknown", "outcome": "unknown", "retry_safe": False}
    if isinstance(error, rpc.FloodWait):
        data["seconds"] = error.seconds
        return rpc.PluginError(message, code=error.code, **data)
    if isinstance(error, rpc.AuthRequired):
        message = "Dialog changes may have applied. Sign in and refresh the chat list to confirm."
    if isinstance(error, rpc.RpcTimeout):
        return rpc.RpcTimeout(message, **data)
    return rpc.NetworkError(message, **data)


async def observe(client, target, chat_id, fields, *, capability="chat.flags", details=False):
    result = await client(functions.messages.GetPeerDialogsRequest(peers=[target]))
    if client.state.get("clear_read") is not None:
        try:
            client.state["clear_observation"] = clear_history.observation(client, result, target.peer, chat_id)
        except Exception:
            client.state.pop("clear_observation", None)
            client.check()
    if not isinstance(result, tl.messages.PeerDialogs) or not isinstance(result.dialogs, list):
        raise rpc.Internal("Telegram returned an invalid dialog result.")
    if not result.dialogs:
        raise rpc.NotFound(kind="chat")
    if len(result.dialogs) != 1 or not isinstance(result.dialogs[0], tl.Dialog):
        raise rpc.Internal("Telegram did not return one ordinary dialog.")
    dialog = result.dialogs[0]
    if not isinstance(dialog.peer, (tl.PeerUser, tl.PeerChat, tl.PeerChannel)) or peer_id(dialog.peer) != chat_id:
        raise rpc.Internal("Telegram returned a different dialog.")
    table, cls = {
        tl.PeerUser: (result.users, tl.User), tl.PeerChat: (result.chats, tl.Chat),
        tl.PeerChannel: (result.chats, tl.Channel),
    }[type(dialog.peer)]
    if not isinstance(table, list) or len(table) > 1024:
        raise rpc.Internal("Telegram returned invalid dialog entities.")
    entities = [entity for entity in table if isinstance(entity, cls) and peer_id(entity) == chat_id]
    if len(entities) != 1 or getattr(entities[0], "min", False):
        raise rpc.Internal("Telegram did not return a matching full dialog entity.")
    entity = entities[0]
    if getattr(entity, "monoforum", False):
        raise rpc.NotSupported("Telegram monoforums are unsupported.", capability=capability)
    kind = "dm" if cls is tl.User else "group" if cls is tl.Chat or entity.megagroup else "channel"
    flags = {"pinned": dialog.pinned, "marked_unread": dialog.unread_mark}
    if "archived" in fields:
        flags["archived"] = archive_state(dialog.folder_id)
    if any(type(flags[name]) is not bool for name in fields):
        raise rpc.Internal("Telegram returned invalid dialog flags.")
    result = dto.Conversation(id=chat_id, kind=kind, **{name: flags[name] for name in fields})
    return (result, dialog, entity) if details else result


def can_auto_delete(entity):
    if not isinstance(entity, (tl.Chat, tl.Channel)):
        return False
    for field in ("creator", "left", "deactivated", "min", "monoforum"):
        if getattr(entity, field, None) is not None and type(getattr(entity, field)) is not bool:
            return False
    if any(getattr(entity, field, False) for field in ("left", "deactivated", "min", "monoforum", "migrated_to")):
        return False
    rights = entity.admin_rights
    return entity.creator is True or isinstance(rights, tl.ChatAdminRights) and rights.change_info is True


def sound(value):
    if value is None:
        return None
    if type(value) not in (tl.NotificationSoundDefault, tl.NotificationSoundNone, tl.NotificationSoundLocal, tl.NotificationSoundRingtone):
        raise rpc.Internal("Telegram returned unsupported notification sounds.")
    if isinstance(value, tl.NotificationSoundLocal) and any(not isinstance(s, str) or len(s.encode()) > 4096 for s in (value.title, value.data)):
        raise rpc.Internal("Telegram returned invalid notification sounds.")
    if isinstance(value, tl.NotificationSoundRingtone) and (type(value.id) is not int or not 0 < value.id < 2**63):
        raise rpc.Internal("Telegram returned invalid notification sounds.")
    return bytes(value)


def notify_snapshot(value):
    if type(value) is not tl.PeerNotifySettings:
        raise rpc.Internal("Telegram returned invalid notification settings.")
    values = {}
    for field in ("show_previews", "silent", "stories_muted", "stories_hide_sender"):
        flag = getattr(value, field)
        if flag is not None and type(flag) is not bool:
            raise rpc.Internal("Telegram returned invalid notification flags.")
        values[field] = flag
    end = value.mute_until
    if end is not None and (not isinstance(end, datetime) or end.tzinfo is None or end.utcoffset() is None
                            or end.microsecond or not 0 <= end.timestamp() < 2**31):
        raise rpc.Internal("Telegram returned invalid mute time.")
    representable = True
    for field, names in (("sound", ("ios_sound", "android_sound", "other_sound")),
                         ("stories_sound", ("stories_ios_sound", "stories_android_sound", "stories_other_sound"))):
        observed = [getattr(value, name) for name in names]
        encoded = [sound(item) for item in observed]
        if encoded[0] != encoded[1] or encoded[0] != encoded[2]:
            representable = False
        values[field] = observed[0]
    return end, tl.InputPeerNotifySettings(**values) if representable else None


async def settings(client, target, chat_id):
    conversation, dialog, entity = await observe(client, target, chat_id, ("pinned", "marked_unread", "archived"),
                                                capability="chat.get", details=True)
    ttl = dialog.ttl_period
    # On a complete ordinary Dialog, an absent ttl flag denotes no timer.
    ttl_valid = ttl is None or type(ttl) is int and 0 <= ttl < 2**31
    meta = {"mute_state": "unknown", "can_set_mute": False,
            "can_set_auto_delete": ttl_valid and can_auto_delete(entity)}
    conversation = replace(conversation, auto_delete_seconds=(0 if ttl is None else ttl) if ttl_valid else None,
                           ext={"telegram": {"chat_settings": meta}})
    native = None
    try:
        raw = await client(functions.account.GetNotifySettingsRequest(peer=tl.InputNotifyPeer(target.peer)))
        end, native = notify_snapshot(raw)
        meta["mute_state"] = "inherited" if end is None else "explicit"
        meta["can_set_mute"] = native is not None
        if end is not None:
            conversation = replace(conversation, muted=end > datetime.now(UTC), mute_until=end.astimezone(UTC))
    except Exception:
        # A failed settings subread never invents inheritance or hides the
        # independently validated flags/TTL. No notification write proof exists.
        client.check()
    return conversation, native


async def get(client, chat_id):
    clear_history.handler_admission(client.plugin, client.account, "chats.get")
    target = tl.InputDialogPeer(await resolve_chat(client, chat_id))
    conversation, _ = await settings(client, target, chat_id)
    if type(target.peer) in (tl.InputPeerChat, tl.InputPeerChannel):
        try:
            captured = []
            def receive_photo(result, snapshot):
                if client.state.get("photo"):
                    try:
                        captured.append(group_photo.capture(client, result, snapshot))
                    except Exception:
                        # A malformed photo cannot erase independent settings.
                        client.check()
            snapshot, raw_invite, invite_complete = await group_metadata.observe(client, target.peer, chat_id, include_invite=True,
                validate_auxiliary=receive_photo)
            kind = "channel" if snapshot.kind == "broadcast" else "group"
            if conversation.kind != kind:
                raise rpc.Internal("Group metadata contradicts the original dialog kind.")
            allowed = client.plugin.capabilities.get("group.edit") is True or isinstance(client.plugin.capabilities.get("group.edit"), dict)
            ext = copy.deepcopy(conversation.ext or {})
            ext.setdefault("telegram", {})["group_metadata"] = {
                "kind": snapshot.kind, "can_edit_title": snapshot.can_edit and allowed,
                "can_edit_about": snapshot.can_edit and allowed}
            conversation = replace(conversation, title=snapshot.title, about=snapshot.about, ext=ext)
            if client.state.get("canonical_join") and snapshot.kind == "supergroup" and type(snapshot.raw_entity) is tl.Channel:
                raw = snapshot.raw_entity
                conversation = replace(conversation,
                    is_forum=group_member_invite.strict_flag(raw.forum),
                    is_scam=group_member_invite.strict_flag(raw.scam),
                    is_restricted=group_member_invite.strict_flag(raw.restricted), username=raw.username)
            if snapshot.kind == "basicGroup" and type(snapshot.raw_entity) is tl.Chat:
                # A genuine complete basic Chat has no forum subtype. Preserve
                # its strict observed count for targeted new-group adoption.
                try:
                    member_count = group_metadata.number(snapshot.raw_entity.participants_count)
                except rpc.PluginError:
                    # Invalid count cannot become an adoption fact or erase
                    # independently validated title/about/settings observations.
                    member_count = None
                conversation = replace(conversation, member_count=member_count, is_forum=False)
            client.state["group_issue"] = snapshot
            if captured:
                observed = captured[0]
                can_remove = False
                try:
                    observed = await group_photo.finish(client, observed)
                    can_remove = observed.state == "present" and observed.base.eligible
                except Exception:
                    # A failed/foreign/malformed self subread cannot complete
                    # even an absent photo observation. Keep sibling settings.
                    client.check()
                else:
                    ext = copy.deepcopy(conversation.ext)
                    ext["telegram"]["group_photo"] = {"kind": "supergroup", "state": observed.state, "can_remove": can_remove}
                    conversation = replace(conversation, ext=ext)
                    if can_remove:
                        client.state["photo_issue"] = observed
            try:
                slow = group_slow_mode.observe(snapshot)
                allowed = bool(group_slow_mode.choices(client.plugin.capabilities.get("group.slow_mode")))
                ext = copy.deepcopy(conversation.ext)
                ext["telegram"]["group_slow_mode"] = {"kind": "supergroup", "can_set": slow.can_set and allowed}
                conversation = replace(conversation, slow_mode_seconds=slow.seconds, ext=ext)
                if allowed and slow.can_set:
                    client.state["slow_issue"] = slow
            except Exception:
                # Malformed interval/slow flag never erases independent metadata.
                client.check()
            try:
                profile = group_permissions.keys(client.plugin.capabilities.get("group.permissions"))
                permissions = group_permissions.observe(snapshot, profile)
                ext = copy.deepcopy(conversation.ext)
                ext["telegram"]["group_permissions"] = permissions.namespace
                conversation = replace(conversation, permissions=permissions.permissions, ext=ext)
                if permissions.can_set:
                    client.state["permissions_issue"] = permissions
            except Exception:
                # Missing defaults/wire evidence never erases sibling settings.
                client.check()
            try:
                invite = group_invite_link.observe(snapshot, raw_invite, invite_complete, client.work["me"])
                allowed = client.plugin.capabilities.get("group.invite_link") is True
                permitted = invite.can_use and allowed
                ext = copy.deepcopy(conversation.ext)
                ext["telegram"]["group_invite_link"] = {
                    "kind": snapshot.kind, "link": invite.invite.link if permitted else None,
                    "can_reuse": permitted, "can_rotate": permitted}
                conversation = replace(conversation, ext=ext)
                if permitted:
                    client.state["invite_issue"] = invite
            except Exception:
                # Malformed invite metadata never erases sibling observations.
                client.check()
        except Exception:
            # A failed subread grants no metadata proof and cannot erase the
            # independently observed dialog/settings fields or invent empty about.
            client.check()
    if client.state.get("canonical_join"):
        # A peer-only canonical read observes metadata, never settings authority.
        # Do not retain even an unpublished issue in the original job state.
        ext = copy.deepcopy(conversation.ext or {})
        ns = ext.get("telegram")
        if type(ns) is dict:
            ns.pop("group_invite_link", None)
            for name, fields in (("chat_settings", ("can_set_mute", "can_set_auto_delete")),
                                 ("group_metadata", ("can_edit_title", "can_edit_about")),
                                 ("group_slow_mode", ("can_set",)),
                                 ("group_permissions", ("can_set",)),
                                 ("group_photo", ("can_remove",))):
                meta = ns.get(name)
                if type(meta) is dict:
                    for field in fields:
                        meta[field] = False
                    if "writable_keys" in meta:
                        meta["writable_keys"] = []
        for issue in ("group_issue", "slow_issue", "invite_issue", "permissions_issue", "photo_issue"):
            client.state.pop(issue, None)
        for family in group_member_invite.FAMILIES:
            client.state[family] = None
        conversation = replace(conversation, ext=ext)
    return dto.ChatsGetResult(conversation=conversation)


async def set_flags(account, client, p):
    validate(p, "chats.set_flags")
    fields = {name: getattr(p, name) for name in ("pinned", "marked_unread", "archived") if getattr(p, name) is not None}
    if not fields and p.muted is None:
        identifier(p.chat_id, "chat_id", peer=True)
        return
    target = tl.InputDialogPeer(await resolve_chat(client, p.chat_id))
    # Moving a dialog between lists may affect its pin. Publish that observed
    # side effect even when pinning was not part of the requested change.
    observed_fields = tuple(dict.fromkeys((*fields, "pinned"))) if "archived" in fields else fields
    desired_end = None
    if p.muted is not None:
        current, native = await settings(client, target, p.chat_id)
        if native is None:
            raise rpc.NotSupported("Notification settings cannot be safely preserved. Refresh the chat.", capability="chat.mute")
        desired_end = mute_end(p.mute_until) if p.muted else datetime.fromtimestamp(0, UTC)
        native.mute_until = desired_end
        fields["muted"] = p.muted
    else:
        current = await observe(client, target, p.chat_id, observed_fields)
    acknowledged = False
    failure = None
    for name, desired in fields.items():
        if name != "muted" and getattr(current, name) is desired or name == "muted" and current.mute_until == desired_end:
            continue
        if name == "archived":
            request = functions.folders.EditPeerFoldersRequest([
                tl.InputFolderPeer(peer=target.peer, folder_id=1 if desired else 0)])
        elif name == "pinned":
            request = functions.messages.ToggleDialogPinRequest(peer=target, pinned=desired)
        elif name == "marked_unread":
            request = functions.messages.MarkDialogUnreadRequest(peer=target, unread=desired)
        else:
            # Re-observe the complete settings immediately before notification
            # mutation, after any preceding constituent flag requests.
            _, native = await settings(client, target, p.chat_id)
            if native is None:
                if acknowledged:
                    raise uncertain()
                raise rpc.NotSupported("Notification settings cannot be safely preserved.", capability="chat.mute")
            native.mute_until = mute_end(p.mute_until) if desired else desired_end
            request = functions.account.UpdateNotifySettingsRequest(tl.InputNotifyPeer(target.peer), native)
        try:
            result = await client.mutate(request)
            if not (isinstance(result, _UPDATES) if name == "archived" else result is True):
                raise rpc.NetworkError()
            acknowledged = True
            client.state["acknowledged"] = True
        except asyncio.CancelledError:
            raise uncertain() from None
        except Exception as exc:
            error = translated(exc)
            definite = isinstance(error, (rpc.Forbidden, rpc.InvalidParams, rpc.NotFound, rpc.FloodWait, rpc.AuthRequired))
            if definite and not acknowledged:
                raise error from None
            failure = uncertain(error)
            if isinstance(error, (rpc.AuthRequired, rpc.FloodWait)) or account.state != "connected":
                raise failure from None
            break

    try:
        if acknowledged or failure:
            current = (await settings(client, target, p.chat_id))[0] if p.muted is not None else await observe(client, target, p.chat_id, observed_fields)
        await client.identity()
        await client.call(account.conversations_upsert, [clear_history.strip_metadata(current)], ack=True)
    except (Exception, asyncio.CancelledError) as exc:
        if acknowledged or failure:
            raise failure or uncertain(translated(exc)) from None
        raise
    if failure:
        raise failure
    if any(getattr(current, name) is not desired for name, desired in fields.items()) or p.muted is not None and current.mute_until != desired_end:
        raise rpc.Unavailable("Telegram dialog flags changed during the request. Refresh the chat list.",
                              retry_safe=False)


async def set_auto_delete(account, client, p):
    validate(p, "chats.set_auto_delete")
    target = tl.InputDialogPeer(await resolve_chat(client, p.chat_id))
    current, _ = await settings(client, target, p.chat_id)
    if not current.ext["telegram"]["chat_settings"]["can_set_auto_delete"]:
        raise rpc.Forbidden("Changing this chat timer requires known current creator or administrator rights.")
    if current.auto_delete_seconds != p.seconds:
        # Obtain current full entity rights again immediately before dispatch.
        _, _, entity = await observe(client, target, p.chat_id, (), details=True)
        if not can_auto_delete(entity):
            raise rpc.Forbidden("Current chat timer permissions are unavailable.")
        try:
            result = await client.mutate(functions.messages.SetHistoryTTLRequest(target.peer, p.seconds))
            if not isinstance(result, _UPDATES):
                raise rpc.NetworkError()
            client.state["acknowledged"] = True
        except tg.ChatNotModifiedError:
            client.state["rejected"] = False
        current, _ = await settings(client, target, p.chat_id)
    await client.identity()
    await client.call(account.conversations_upsert, [clear_history.strip_metadata(current)], ack=True)
    if current.auto_delete_seconds != p.seconds:
        raise uncertain()
