import asyncio
import copy

from contact_hub_sdk import METHODS, Plugin, errors as rpc, method, current_request
from contact_hub_sdk import types as dto
from telethon.sessions import SQLiteSession

from . import channel_comments, live_updates, round_video_transport, scheduled_create
from . import sign_out, sign_out_boundary, sign_out_session, chat_leave, chat_leave_boundary, pinned_order, pinned_order_boundary, folder_rules, folder_rules_boundary
from . import account_controls, actions, activity, bot_replies, chat_flags, clear_history, clear_history_boundary, group_member_invite, group_member_ban, group_member_admin, join_requests, group_photo, group_photo_upload, group_photo_upload_wire, group_create, group_create_wire, group_join, group_join_boundary, contact_edit, downloads, folders, history, media_search, members, mentions, message_extras, pins, polls, profiles, profile_photos, profile_photo_boundary, own_profile_update, own_profile_update_boundary, reactions, saved_gifs, scheduled, sessions, sticker_clips, sticker_favorites, sticker_manage, sticker_packs, sticker_send, sticker_thumbs, stickers, sticker_writes, sync, topic_manage, topics, unread_reactions, uploads, user_lists
from . import emoji_media, ghost, gif_search, gif_send, paid_reactions, reaction_effects
from .auth import sign_in
from .mapping import SEND_ENTITY_TYPES, contact
from .send import send
from .session import disconnect, make_client, options, platform_errors, session_path, translated


class TelegramPlugin(Plugin):
    api_version = "1.20.0"
    capabilities = {
        "chat.get": True, "chat.flags": True, "chat.pin": True, "chat.mark_unread": True, "chat.archive": True,
        "chat.mute": True, "auto_delete": True,
        "group.permissions": {"keys": ["invite_users", "pin_messages", "change_info",
            "send_plain", "send_photos", "send_videos", "send_roundvideos", "send_audios", "send_voices", "send_docs",
            "send_sticker_group", "embed_links", "send_polls", "send_reactions"]},
        "group.invite_link": True, "group.edit": True, "group.slow_mode": {"choices": [0, 5, 10, 30, 60, 300, 900, 3600]},
        "chat.sync": True, "contacts.list": True, "history.jump_to_date": True, "history.fill_gap": True,
        "send.entities": {"types": SEND_ENTITY_TYPES}, "send.silent": True, "send.schedule": True, "send.no_webpage": True,
        "messages.get": True, "edit": True, "edit.caption": True, "delete": True, "delete.for_me": True,
        "forward": True, "forward.drop_author": True, "pin": True, "unpin": True,
        "scheduled": True, "scheduled.edit": True,
        "read_receipts": True, "typing": {"actions": list(activity.TYPING)}, "drafts.sync": True,
        "media.download": True, "avatars": True, "media.search": {"kinds": list(media_search.FILTERS)}, "topics": True,
        "topics.manage": True, "topics.pin": True,
        "send.file": {"max_bytes": 2 * 1024**3, "source_release": "on_success", "mp4_video": True}, "send.as_file": True, "send.spoiler": True,
        "send.voice": True, "send.video_note": True, "send.ttl": True, "send.album": {"max": 10, "layout": "grouped_messages"},
        "polls.create": {"quiz": True, "multiple": True, "anonymous": True, "max_options": polls.MAX_OPTIONS},
        "polls.vote": True, "polls.close": True,
        "reactions.set": {"max": reactions.MAX_SELECTION}, "reactions.custom": True, "reactions.who": True,
        "reactions.unread": True, "paid.react": True, "reactions.effects": True,
        "mentions.unread": True,
        "pins.list": True,
        "contacts.info": True, "profile": True, "sessions": True, "members": True, "members.invite": True, "common_chats": True, "blocked": True,
        "stories": True,
        "lookup.username": True, "lookup.phone": True, "contacts.edit": True, "bots.commands": True, "replies.list": True, "comments.send": True,
        "seen_by": True, "translate": True, "transcribe": True, "bots.buttons": True,
        "privacy": account_controls.PRIVACY_CAPABILITY, "two_factor": True,
        **({"gifs": True} if saved_gifs.supported() else {}),
        **({"gifs.search": True} if saved_gifs.supported() and gif_search.supported() else {}),
        **({"gifs.send": True} if saved_gifs.supported() and gif_send.supported() else {}),
        **({"custom_emoji": True} if emoji_media.supported() else {}),
        **({"emoji.animated": True} if emoji_media.supported(animated=True) else {}),
        "stickers": True, "stickers.play": True, "stickers.favorites": True, "stickers.send": True, "stickers.manage": True, "stickers.search": True,
    }

    def __init__(self, factory=make_client):
        super().__init__()
        self.factory = factory
        self.capabilities = copy.deepcopy(self.capabilities)
        self._scheduled_attachment_apis = {}
        # Negative rate evidence only, retained when SDK replaces Account on stop/start.
        self._contact_phone_attempts = {}
        self._saved_gif_jobs = {}

    def get_capabilities(self):
        capabilities = super().get_capabilities()
        if scheduled_create.supports_native_api(self, downloads.BOUNDED_API):
            capabilities[downloads.BOUNDED_CAPABILITY] = True
        return capabilities

    async def on_initialize(self, params):
        if ghost.supported(self):
            self.capabilities["ghost_mode"] = dict(ghost.CAPABILITY)
        if not round_video_transport.supported():
            self.capabilities.pop("send.video_note", None)
            self.capabilities.pop(scheduled_create.CAPABILITY, None)
            self.capabilities.pop(channel_comments.CAPABILITY, None)
        else:
            for capability, minimum in scheduled_create.ATTACHMENT_APIS.items():
                observed = scheduled_create.observe_native_api(self, minimum)
                if observed is not None:
                    self._scheduled_attachment_apis[capability] = observed
                    self.capabilities[capability] = True
        for key, available in (
            ("gifs", saved_gifs.supported()),
            ("gifs.search", saved_gifs.supported() and gif_search.supported()),
            ("gifs.send", saved_gifs.supported() and gif_send.supported()),
            ("custom_emoji", emoji_media.supported()),
            ("emoji.animated", emoji_media.supported(animated=True)),
        ):
            if not available:
                self.capabilities.pop(key, None)
        group_create.initialize(self, params)
        group_join.initialize(self, params)
        clear_history.initialize(self, params)
        profile_photos.initialize(self, params)
        own_profile_update.initialize(self, params)
        chat_leave.initialize(self, params)
        pinned_order.initialize(self, params)
        folder_rules.initialize(self, params)
        sign_out.initialize(self, params)
        # Effective per-instance gates, not a presentation-only override. Older
        # actual cores cannot enter native matching handlers through dispatch.
        self.capabilities = {key: value for key, value in self.capabilities.items()
                             if key not in ("folders", "folders.matching", "folders.manage", "folders.edit", "folders.rules", "folders.rules.preview")}
        if self._conn is not None and not hasattr(self, "_photo_boundary"):
            self._photo_boundary = group_photo_upload_wire.Boundary(self._conn)
        if self._conn is not None and not hasattr(self, "_create_boundary"):
            self._create_boundary = group_create_wire.Boundary(self._conn, self)
        if self._conn is not None and not hasattr(self, "_group_join_boundary"):
            self._group_join_boundary = group_join_boundary.Boundary(self._conn, self)
        if self._conn is not None and not hasattr(self, "_own_profile_boundary"):
            self._own_profile_boundary = own_profile_update_boundary.Boundary(self._conn, self)
        # Keep the existing exact clear -> profile-photo writer bridge. Leave
        # accepts that composed outer chain without replacing either purpose.
        if self._conn is not None and not hasattr(self, "_chat_leave_boundary"):
            self._chat_leave_boundary = chat_leave_boundary.Boundary(self._conn,self)
        if self._conn is not None and not hasattr(self, "_profile_photo_boundary"):
            self._profile_photo_boundary = profile_photo_boundary.Boundary(self._conn, self)
        if self._conn is not None and not hasattr(self, "_clear_boundary"):
            self._clear_boundary = clear_history_boundary.Boundary(self._conn, self)
        if self._conn is not None and not hasattr(self, '_pinned_order_boundary'):
            self._pinned_order_boundary = pinned_order_boundary.Boundary(self._conn,self)
        if self._conn is not None and not hasattr(self, '_folder_rules_boundary'):
            self._folder_rules_boundary = folder_rules_boundary.Boundary(self._conn,self)
        if self._conn is not None and not hasattr(self,'_sign_out_boundary'):
            self._sign_out_boundary=sign_out_boundary.Boundary(self._conn,self)
        self.capabilities.pop('sign_out',None)
        self.capabilities.pop('sign_out.preview',None)
        if sign_out.supported(self,advertising=True):
            self.capabilities.update({'sign_out':copy.deepcopy(sign_out.CAPABILITY),'sign_out.preview':True})
        self.capabilities.pop('chat.reorder_pinned',None)
        self.capabilities.pop('chat.reorder_pinned.preview',None)
        if pinned_order.supported(self,advertising=True):
            self.capabilities.update({'chat.reorder_pinned':copy.deepcopy(pinned_order.CAPABILITY),'chat.reorder_pinned.preview':True})
        self.capabilities.pop("chat.leave",None)
        if chat_leave.supported(self,advertising=True):
            self.capabilities["chat.leave"]=copy.deepcopy(chat_leave.CAPABILITY)
        self.capabilities.pop("profile.edit", None)
        if own_profile_update.supported(self, advertising=True):
            self.capabilities["profile.edit"] = copy.deepcopy(own_profile_update.CAPABILITY)
        self.capabilities.pop("profile.photos", None)
        if profile_photos.supported(self, advertising=True):
            self.capabilities["profile.photos"] = True
        self.capabilities.pop("chat.clear", None)
        if clear_history.supported(self, advertising=True):
            self.capabilities["chat.clear"] = dict(clear_history.CAPABILITY)
        for key in ("group.join_by_link", "group.join_by_link.preview"):
            self.capabilities.pop(key, None)
        if group_join.supported(self, advertising=True):
            self.capabilities.update({"group.join_by_link": True, "group.join_by_link.preview": True})
        for key in ("group.create", "group.create.preview"):
            self.capabilities.pop(key, None)
        if group_create.supported(self, advertising=True):
            self.capabilities.update({"group.create": True, "group.create.preview": True})
        self.capabilities.pop("group.photo.upload", None)
        self.capabilities.pop("group.photo", None)
        if group_photo.version_supported(self):
            self.capabilities["group.photo"] = True
        if group_photo_upload.supported(self):
            self.capabilities["group.photo.upload"] = copy.deepcopy(group_photo_upload_wire.CAPABILITY)
        for key in join_requests.CAPS:
            self.capabilities.pop(key, None)
        if join_requests.version_supported(self):
            self.capabilities.update(dict.fromkeys(join_requests.CAPS, True))
        self.capabilities.pop("members.admin", None)
        self.capabilities.pop("members.admin.preview", None)
        if self.capabilities.get("members") is True and group_member_admin.version_supported(self):
            self.capabilities.update({"members.admin": True, "members.admin.preview": True})
        self.capabilities.pop("members.ban", None)
        self.capabilities.pop("members.ban.preview", None)
        if group_member_ban.version_supported(self):
            self.capabilities.update({"members.ban": True, "members.ban.preview": True})
        self.capabilities.pop("members.invite.preview", None)
        if group_member_invite.version_supported(self):
            self.capabilities["members.invite.preview"] = True
        if folders.version_supported(self):
            self.capabilities.update({"folders": True, "folders.matching": True, "folders.manage": True, "folders.edit": True})
        if folder_rules.supported(self,advertising=True):
            self.capabilities.update({'folders.rules':copy.deepcopy(folder_rules.CAPABILITY),'folders.rules.preview':True})

    async def _on_request(self, ctx):
        if getattr(ctx,'_native_sign_out',None) is None and ctx.method != 'ping':
            aid=ctx.raw_params.get('account_id') if type(ctx.raw_params) is dict else None
            sign_out.revoke(self,aid if type(aid) is str and aid in self.accounts else None)
            account=self.accounts.get(aid) if type(aid) is str else None
            if account is not None and ctx.method not in ('account.stop','account.start'):
                sign_out.ordinary_available(account)
        if ctx.method in chat_flags.AUTHORITY_METHODS | folder_rules.SIBLINGS or ctx.method.startswith(('group.','members.')):
            if getattr(ctx, '_native_folder_rules', None) is None:
                aid = ctx.raw_params.get('account_id') if type(ctx.raw_params) is dict else None
                folder_rules.revoke(self, aid if type(aid) is str and aid in self.accounts else None)
        if ctx.method in chat_flags.AUTHORITY_METHODS | pinned_order.SIBLINGS or ctx.method.startswith(('group.','members.')):
            if getattr(ctx, '_native_pinned_order', None) is None:
                aid = ctx.raw_params.get('account_id') if type(ctx.raw_params) is dict else None
                pinned_order.revoke(self, aid if type(aid) is str and aid in self.accounts else None)
        if ctx.method in own_profile_update.SIBLINGS | {own_profile_update.READ, own_profile_update.METHOD} and getattr(ctx, "_native_own_profile", None) is None:
            aid = ctx.raw_params.get("account_id") if type(ctx.raw_params) is dict else None
            own_profile_update.revoke(self, aid if type(aid) is str and aid in self.accounts else None)
        if ctx.method in chat_flags.AUTHORITY_METHODS or ctx.method == clear_history.METHOD:
            token = getattr(ctx, "_native_clear_admission", None)
            if token is None:
                aid = ctx.raw_params.get("account_id") if type(ctx.raw_params) is dict else None
                clear_history.revoke(self, aid if type(aid) is str and aid in self.accounts else None)
        if ctx.method in (group_join.PREVIEW, group_join.METHOD):
            try:
                group_join_boundary.params(ctx.raw_params)
                return await super()._on_request(ctx)
            except BaseException as exc:
                # Includes SDK capability/account admission BEFORE invoke. A
                # later capability restoration can never resurrect this proof.
                aid = ctx.raw_params.get("account_id") if type(ctx.raw_params) is dict else None
                group_join_boundary.revoke(self, aid if type(aid) is str else None, siblings=True)
                if isinstance(exc, rpc.PluginError):
                    # Only actual settled job errors can contain private detail.
                    raise
                raise rpc.Unavailable("The original invitation action is unavailable.") from None
        if ctx.method in chat_flags.AUTHORITY_METHODS:
            aid = ctx.raw_params.get("account_id") if type(ctx.raw_params) is dict else None
            group_join_boundary.revoke(self, aid if type(aid) is str else None)
        if ctx.method in (group_create.PREVIEW, group_create.METHOD):
            try:
                group_create_wire.params(ctx.raw_params, ctx.method)
                return await super()._on_request(ctx)
            except rpc.PluginError:
                # SDK capability checks can reject before native admission.
                # That failed attempt must still consume the original review.
                aid = ctx.raw_params.get("account_id") if type(ctx.raw_params) is dict else None
                account = self.accounts.get(aid) if type(aid) is str else None
                work = account.data.get("chat_settings_work") if account is not None else None
                if work is not None:
                    work[group_create.FAMILY] = None
                    timer = work.pop("create_timer", None)
                    if timer is not None:
                        timer.cancel()
                raise
        if ctx.method in (group_photo.METHOD, group_photo_upload.PREVIEW):
            group_photo.raw_params(ctx.raw_params)  # Before SDK decoding loses absent versus null.
            if (ctx.method == group_photo.METHOD and "path" in ctx.raw_params
                    and (not group_photo_upload.supported(self)
                         or not group_photo_upload_wire.capability(self.capabilities.get("group.photo.upload")))):
                raise rpc.InvalidParams("Only omitted-path removal is supported on this peer.")
        return await super()._on_request(ctx)

    async def on_account_start(self, account):
        sign_out.invalidate(account)
        chat_flags.invalidate(account)
        topic_manage.invalidate(account)
        user_lists.invalidate(account)
        contact_edit.invalidate(account)
        sessions.invalidate(account)
        account_controls.invalidate(account)
        bot_replies.invalidate(account)
        message_extras.invalidate(account)
        sticker_favorites.invalidate(account)
        folders.invalidate(account)
        sticker_thumbs.invalidate(account)
        saved_gifs.invalidate(account)
        profile_photos.invalidate(account)
        own_profile_update.invalidate(account)
        chat_leave.invalidate(account)
        pinned_order.invalidate(account)
        folder_rules.invalidate(account)
        sticker_clips.invalidate(account); reaction_effects.invalidate(account)
        sticker_send.invalidate(account)
        sticker_packs.invalidate(account)
        scheduled.invalidate(account)
        sticker_manage.invalidate(account)
        account.data.pop("pin_pages", None)
        account.data.pop("profile_work", None)
        account.data.pop("media_pages", None)
        account.data.pop("member_pages", None)
        account.data.pop("topic_pages", None)
        config = options(account)
        with platform_errors():
            path = session_path(account.state_dir)
            if any(a is not account and a.data.get("path") == path.resolve() for a in self.accounts.values()):
                raise rpc.InvalidParams("The state directory is already open.", field="state_dir")
            client = self.factory(path, *config)
            account.data.update(path=path.resolve(), client=client, signed_in=asyncio.Event(), sync_lock=asyncio.Lock(),
                                sticker_catalog=stickers.Catalog())
            account.data['sign_out_session_owner']=sign_out_session.bind(account,client,path)
            try:
                sync.bind_updates(account, client)
            except BaseException:
                await disconnect(client)
                raise
        await account.status("connecting")
        account.data["sign_out_supervisor"]=account.spawn(self._supervise(account))

    async def _supervise(self, account):
        client = account.data["client"]
        live = False
        backoff = 1
        while True:
            live_updates.pause(account)
            if account.data.get("sign_out_retiring") is not None:return
            account.data.pop("ghost_human_account", None)
            # A response from before reconnect/auth recovery cannot attach to
            # the next authenticated connection, even with the same client.
            sign_out.invalidate(account)
            chat_flags.invalidate(account)
            account.data.pop("profile_work", None)
            account.data.pop("media_pages", None)
            account.data.pop("member_pages", None)
            account.data.pop("topic_pages", None)
            topic_manage.invalidate(account)
            user_lists.invalidate(account)
            contact_edit.invalidate(account)
            sessions.invalidate(account)
            account_controls.invalidate(account)
            bot_replies.invalidate(account)
            message_extras.invalidate(account)
            sticker_favorites.invalidate(account)
            folders.invalidate(account)
            sticker_thumbs.invalidate(account)
            saved_gifs.invalidate(account)
            profile_photos.invalidate(account)
            own_profile_update.invalidate(account)
            chat_leave.invalidate(account)
            pinned_order.invalidate(account)
            folder_rules.invalidate(account)
            sticker_clips.invalidate(account); reaction_effects.invalidate(account)
            sticker_send.invalidate(account)
            sticker_packs.invalidate(account)
            scheduled.invalidate(account)
            sticker_manage.invalidate(account)
            try:
                await client.connect()
                me = await client.get_me()
                if me is None:
                    signed = account.data["signed_in"]
                    signed.clear()
                    await account.status("auth_required")
                    waiter = asyncio.create_task(signed.wait())
                    lost = client.disconnected
                    try:
                        done, _ = await asyncio.wait([waiter, lost], return_when=asyncio.FIRST_COMPLETED)
                        if lost in done:
                            await lost
                            raise rpc.NetworkError()
                    finally:
                        lost.cancel()
                        waiter.cancel()
                        await asyncio.gather(waiter, lost, return_exceptions=True)
                    me = await client.get_me()
                    if me is None:
                        raise rpc.AuthRequired()
                account.data["ghost_human_account"] = not bool(getattr(me, "bot", None))
                async with account.data["sync_lock"]:
                    await sync.sync_all(account, client)
                    # The normal startup reads may leave Telethon entity writes
                    # in a SQLite transaction. Commit the existing session before
                    # reporting this startup complete, through its own handle.
                    sqlite_session = getattr(client, "session", None)
                    if type(sqlite_session) is SQLiteSession:
                        SQLiteSession.save(sqlite_session)
                account.data["topic_mutation_ready"] = True
                account.data["user_lists_ready"] = True
                account.data["contact_edit_ready"] = True
                account.data["sessions_ready"] = True
                account.data["bot_reply_ready"] = True
                account.data["message_extras_ready"] = True
                account.data["sticker_favorite_ready"] = True
                account.data["folder_read_ready"] = True
                account.data["sticker_thumb_ready"] = True
                account.data["sticker_clip_ready"] = True
                account.data["sticker_send_ready"] = True
                account.data["sticker_pack_ready"] = True
                account.data["scheduled_ready"] = True
                account.data["sticker_manage_ready"] = True
                account.data["chat_settings_self_key"] = (me.id, me.access_hash)
                account.data["chat_settings_ready"] = True
                stickers.catalog(account).me = me.id
                saved_gifs.activate(account)
                detail = None
                if account.ghost and ghost.supported(self):
                    confirmed = await ghost.connect_offline(account, client)
                    if not client.is_connected():
                        raise rpc.NetworkError()
                    if account.ghost and not confirmed:
                        detail = "Telegram did not confirm the requested offline status."
                await account.status("connected", me=contact(me), detail=detail)
                live_updates.activate(account)
                live, backoff = True, 1
                account.data["sign_out_supervisor_waiting"]=True
                try:
                    await client.disconnected
                finally:
                    live_updates.pause(account)
                    account.data["sign_out_supervisor_waiting"]=False
                if account.data.get("sign_out_retiring") is not None:return
                raise rpc.NetworkError()
            except Exception as exc:
                live_updates.pause(account)
                error = translated(exc)
            if account.data.get("sign_out_retiring") is not None:return
            sign_out.invalidate(account)
            chat_flags.invalidate(account)
            account.data.pop("media_pages", None)
            account.data.pop("member_pages", None)
            account.data.pop("topic_pages", None)
            topic_manage.invalidate(account)
            user_lists.invalidate(account)
            contact_edit.invalidate(account)
            sessions.invalidate(account)
            account_controls.invalidate(account)
            bot_replies.invalidate(account)
            message_extras.invalidate(account)
            sticker_favorites.invalidate(account)
            folders.invalidate(account)
            sticker_thumbs.invalidate(account)
            saved_gifs.invalidate(account)
            profile_photos.invalidate(account)
            own_profile_update.invalidate(account)
            chat_leave.invalidate(account)
            pinned_order.invalidate(account)
            folder_rules.invalidate(account)
            sticker_clips.invalidate(account); reaction_effects.invalidate(account)
            sticker_send.invalidate(account)
            sticker_packs.invalidate(account)
            scheduled.invalidate(account)
            sticker_manage.invalidate(account)
            account.auth.cancel()
            try:
                await disconnect(client)
            except Exception:
                await account.status("error", detail="Telegram session could not be closed cleanly.")
                return
            if isinstance(error, rpc.FloodWait):
                delay = max(1, error.seconds)
                detail = f"Telegram requested a wait of {error.seconds} seconds."
            elif isinstance(error, (rpc.NetworkError, rpc.RpcTimeout)):
                delay, detail = backoff, error.message
                backoff = min(60, backoff * 2)
            else:
                await account.status("error", detail=error.message)
                return
            await account.status("unavailable", detail=detail, reconnecting=live)
            await asyncio.sleep(delay)
            await account.status("connecting", reconnecting=live)

    async def on_account_stop(self, account):
        live_updates.pause(account)
        saved_gifs.invalidate(account)
        account_controls.invalidate(account)
        retiring=account.data.get("sign_out_retiring")
        sign_out.invalidate(account)
        if retiring is not None and retiring.get("released"):
            await asyncio.gather(sign_out.drain(account), saved_gifs.drain(account), account_controls.drain(account))
            return
        chat_flags.invalidate(account)
        topic_manage.invalidate(account)
        user_lists.invalidate(account)
        contact_edit.invalidate(account)
        sessions.invalidate(account)
        bot_replies.invalidate(account)
        message_extras.invalidate(account)
        sticker_favorites.invalidate(account)
        folders.invalidate(account)
        sticker_thumbs.invalidate(account)
        profile_photos.invalidate(account)
        own_profile_update.invalidate(account)
        chat_leave.invalidate(account)
        pinned_order.invalidate(account)
        folder_rules.invalidate(account)
        sticker_clips.invalidate(account); reaction_effects.invalidate(account)
        sticker_send.invalidate(account)
        sticker_packs.invalidate(account)
        scheduled.invalidate(account)
        sticker_manage.invalidate(account)
        account.data.pop("profile_work", None)
        account.data.pop("media_pages", None)
        account.data.pop("member_pages", None)
        account.data.pop("topic_pages", None)
        with platform_errors():
            try:
                await disconnect(account.data["client"])
            finally:
                await asyncio.gather(topic_manage.drain(account), user_lists.drain(account), contact_edit.drain(account), sessions.drain(account), account_controls.drain(account), bot_replies.drain(account), message_extras.drain(account), sticker_favorites.drain(account), folders.drain(account), sticker_thumbs.drain(account), saved_gifs.drain(account), profile_photos.drain(account), own_profile_update.drain(account), chat_leave.drain(account), sticker_clips.drain(account), reaction_effects.drain(account), sticker_send.drain(account), sticker_packs.drain(account), sticker_manage.drain(account), scheduled.drain(account), chat_flags.drain(account))

    async def on_auth_begin(self, account, method):
        sign_out.handler_admission(self,account,"auth.begin")
        if account.state == "connected":
            await account.auth.done()
            return
        client = account.data["client"]
        if account.state != "auth_required" or not client.is_connected():
            await account.auth.info("Wait for Telegram to request sign-in.")
            return
        with platform_errors():
            await sign_in(client, account.auth, method)
            await account.auth.done()
            account.data["signed_in"].set()

    @staticmethod
    def ready(account):
        sign_out.ordinary_available(account)
        if account.state == "auth_required":
            raise rpc.AuthRequired()
        if account.state != "connected":
            raise rpc.Unavailable()
        return account.data["client"]

    @method("account.preview_sign_out")
    async def preview_sign_out(self,account,params):
        sign_out.handler_admission(self,account,sign_out.READ)
        return await sign_out.invoke(self,account,self.ready(account),params)

    @method("account.sign_out")
    async def sign_out_account(self,account,params):
        sign_out.handler_admission(self,account,sign_out.METHOD)
        return await sign_out.invoke(self,account,self.ready(account),params,final=True)

    @method('folders.preview_rules')
    async def preview_folder_rules(self,account,params):
        sign_out.handler_admission(self,account,'folders.preview_rules')
        folder_rules.handler_admission(self,account,folder_rules.READ)
        return await folder_rules.invoke(self,account,self.ready(account),params)

    @method('folders.set_rules')
    async def set_folder_rules(self,account,params):
        sign_out.handler_admission(self,account,'folders.set_rules')
        folder_rules.handler_admission(self,account,folder_rules.METHOD)
        return await folder_rules.invoke(self,account,self.ready(account),params,final=True)

    @method("folders.list")
    async def folder_list(self, account, params):
        sign_out.handler_admission(self,account,'folders.list')
        folder_rules.handler_admission(self, account, "folders.list")
        if not folders.version_supported(self):
            raise rpc.NotSupported("Folder matching requires API 1.3.", capability="folders")
        return await folders.invoke(self, account, self.ready(account), params)

    @method("folders.create")
    async def folder_create(self, account, params):
        sign_out.handler_admission(self,account,'folders.create')
        folder_rules.handler_admission(self, account, "folders.create")
        return await folders.invoke(self, account, self.ready(account), params, "folders.create")

    @method("folders.rename")
    async def folder_rename(self, account, params):
        sign_out.handler_admission(self,account,'folders.rename')
        folder_rules.handler_admission(self, account, "folders.rename")
        return await folders.invoke(self, account, self.ready(account), params, "folders.rename")

    @method("folders.delete")
    async def folder_delete(self, account, params):
        sign_out.handler_admission(self,account,'folders.delete')
        folder_rules.handler_admission(self, account, "folders.delete")
        return await folders.invoke(self, account, self.ready(account), params, "folders.delete")

    @method("folders.set_chats")
    async def folder_set_chats(self, account, params):
        sign_out.handler_admission(self,account,'folders.set_chats')
        folder_rules.handler_admission(self, account, "folders.set_chats")
        return await folders.invoke(self, account, self.ready(account), params, "folders.set_chats")

    @method("stickers.recent")
    async def sticker_recent(self, account, params):
        sign_out.handler_admission(self,account,'stickers.recent')
        sticker_writes.readable(self, account)
        with platform_errors():
            return await stickers.recent(account, self.ready(account), params)

    @method("stickers.favorites")
    async def sticker_favorites(self, account, params):
        sign_out.handler_admission(self,account,'stickers.favorites')
        return await sticker_favorites.invoke(self, account, self.ready(account), params, "stickers.favorites")

    @method("stickers.set_favorite")
    async def sticker_set_favorite(self, account, params):
        sign_out.handler_admission(self,account,'stickers.set_favorite')
        return await sticker_favorites.invoke(self, account, self.ready(account), params, "stickers.set_favorite")

    @method("contacts.info")
    async def contact_info(self, account, params):
        sign_out.handler_admission(self,account,'contacts.info')
        folder_rules.handler_admission(self, account, 'contacts.info')
        pinned_order.handler_admission(self, account, 'contacts.info')
        chat_leave.handler_admission(self,account,'contacts.info')
        with platform_errors():
            async with asyncio.timeout(METHODS["contacts.info"].timeout_seconds):
                return await profiles.info(account, self.ready(account), params)

    @method("profile.get")
    async def own_profile(self, account, params):
        sign_out.handler_admission(self,account,'profile.get')
        folder_rules.handler_admission(self, account, 'profile.get')
        pinned_order.handler_admission(self, account, 'profile.get')
        chat_leave.handler_admission(self,account,'profile.get')
        if getattr(current_request(), "_native_own_profile", None) is not None:
            return await own_profile_update.invoke(self, account, self.ready(account), params)
        with platform_errors():
            async with asyncio.timeout(METHODS["profile.get"].timeout_seconds):
                return await profiles.own(account, self.ready(account))

    @method("profile.update")
    async def update_own_profile(self, account, params):
        sign_out.handler_admission(self,account,'profile.update')
        folder_rules.handler_admission(self, account, 'profile.update')
        pinned_order.handler_admission(self, account, 'profile.update')
        chat_leave.handler_admission(self,account,'profile.update')
        return await own_profile_update.invoke(self, account, self.ready(account), params, final=True)

    @method("stickers.packs")
    async def sticker_packs(self, account, params):
        sign_out.handler_admission(self,account,'stickers.packs')
        with platform_errors():
            return await sticker_packs.invoke(self, account, self.ready(account), params, "stickers.packs")

    @method("stickers.pack")
    async def sticker_pack(self, account, params):
        sign_out.handler_admission(self,account,'stickers.pack')
        with platform_errors():
            return await sticker_packs.invoke(self, account, self.ready(account), params, "stickers.pack")

    @method("stickers.install")
    async def sticker_install(self, account, params):
        sign_out.handler_admission(self,account,'stickers.install')
        return await sticker_manage.invoke(self, account, self.ready(account), params)

    @method("stickers.search")
    async def sticker_search(self, account, params):
        sign_out.handler_admission(self,account,'stickers.search')
        return await sticker_packs.invoke(self, account, self.ready(account), params, "stickers.search")

    @method("stickers.send")
    async def sticker_send(self, account, params):
        sign_out.handler_admission(self,account,'stickers.send')
        scheduled_create.require_immediate(params)
        return await sticker_send.invoke(self, account, self.ready(account), params)

    @method("profile.photos")
    async def profile_photos(self, account, params):
        sign_out.handler_admission(self,account,'profile.photos')
        folder_rules.handler_admission(self, account, 'profile.photos')
        pinned_order.handler_admission(self, account, 'profile.photos')
        chat_leave.handler_admission(self,account,'profile.photos')
        return await profile_photos.invoke(self, account, self.ready(account), params)

    @method("stickers.thumb")
    async def sticker_thumb(self, account, params):
        sign_out.handler_admission(self,account,'stickers.thumb')
        return await sticker_thumbs.invoke(self, account, self.ready(account), params)

    @method("stickers.clip")
    async def sticker_clip(self, account, params):
        sign_out.handler_admission(self,account,'stickers.clip')
        return await sticker_clips.invoke(self, account, self.ready(account), params)

    @method("gifs.list")
    async def gif_list(self, account, params):
        sign_out.handler_admission(self, account, "gifs.list")
        return await saved_gifs.invoke(self, account, self.ready(account), params, "gifs.list")

    @method("gifs.thumb")
    async def gif_thumb(self, account, params):
        sign_out.handler_admission(self, account, "gifs.thumb")
        return await saved_gifs.invoke(self, account, self.ready(account), params, "gifs.thumb")

    @method("gifs.clip")
    async def gif_clip(self, account, params):
        sign_out.handler_admission(self, account, "gifs.clip")
        return await saved_gifs.invoke(self, account, self.ready(account), params, "gifs.clip")

    @method("gifs.search")
    async def gif_search(self, account, params):
        sign_out.handler_admission(self, account, "gifs.search")
        return await saved_gifs.invoke(self, account, self.ready(account), params, "gifs.search")

    @method("gifs.send")
    async def gif_send(self, account, params):
        sign_out.handler_admission(self, account, "gifs.send")
        return await saved_gifs.invoke(self, account, self.ready(account), params, "gifs.send")

    @method("emoji.packs")
    async def emoji_packs(self, account, params):
        sign_out.handler_admission(self, account, "emoji.packs")
        return await saved_gifs.invoke(self, account, self.ready(account), params, "emoji.packs")

    @method("emoji.pack")
    async def emoji_pack(self, account, params):
        sign_out.handler_admission(self, account, "emoji.pack")
        return await saved_gifs.invoke(self, account, self.ready(account), params, "emoji.pack")

    @method("emoji.custom_files")
    async def emoji_files(self, account, params):
        sign_out.handler_admission(self, account, "emoji.custom_files")
        return await saved_gifs.invoke(self, account, self.ready(account), params, "emoji.custom_files")

    @method("emoji.animated")
    async def animated_emoji(self, account, params):
        sign_out.handler_admission(self, account, "emoji.animated")
        return await saved_gifs.invoke(self, account, self.ready(account), params, "emoji.animated")

    @method("group.preview_join_by_link")
    async def preview_group_join(self, account, params):
        sign_out.handler_admission(self,account,'group.preview_join_by_link')
        folder_rules.handler_admission(self, account, 'group.preview_join_by_link')
        pinned_order.handler_admission(self, account, 'group.preview_join_by_link')
        chat_leave.handler_admission(self,account,'group.preview_join_by_link')
        clear_history.handler_admission(self, account, 'group.preview_join_by_link')
        return await chat_flags.invoke(self, account, self.ready(account), params, group_join.PREVIEW)

    @method("group.join_by_link")
    async def join_group_by_link(self, account, params):
        sign_out.handler_admission(self,account,'group.join_by_link')
        folder_rules.handler_admission(self, account, 'group.join_by_link')
        pinned_order.handler_admission(self, account, 'group.join_by_link')
        chat_leave.handler_admission(self,account,'group.join_by_link')
        clear_history.handler_admission(self, account, 'group.join_by_link')
        return await chat_flags.invoke(self, account, self.ready(account), params, group_join.METHOD)

    @method("group.preview_create")
    async def group_preview_create(self, account, params):
        sign_out.handler_admission(self,account,'group.preview_create')
        folder_rules.handler_admission(self, account, 'group.preview_create')
        pinned_order.handler_admission(self, account, 'group.preview_create')
        chat_leave.handler_admission(self,account,'group.preview_create')
        clear_history.handler_admission(self, account, 'group.preview_create')
        return await chat_flags.invoke(self, account, self.ready(account), params, group_create.PREVIEW)

    @method("group.create")
    async def group_create(self, account, params):
        sign_out.handler_admission(self,account,'group.create')
        folder_rules.handler_admission(self, account, 'group.create')
        pinned_order.handler_admission(self, account, 'group.create')
        chat_leave.handler_admission(self,account,'group.create')
        clear_history.handler_admission(self, account, 'group.create')
        return await chat_flags.invoke(self, account, self.ready(account), params, group_create.METHOD)

    @method("chats.leave")
    async def leave_chat(self,account,params):
        sign_out.handler_admission(self,account,'chats.leave')
        folder_rules.handler_admission(self, account, 'chats.leave')
        pinned_order.handler_admission(self, account, 'chats.leave')
        chat_leave.handler_admission(self,account,'chats.leave')
        return await chat_leave.invoke(self,account,self.ready(account),params)

    @method("chats.get")
    async def chats_get(self, account, params):
        sign_out.handler_admission(self,account,'chats.get')
        folder_rules.handler_admission(self, account, 'chats.get')
        pinned_order.handler_admission(self, account, 'chats.get')
        chat_leave.handler_admission(self,account,'chats.get')
        clear_history.handler_admission(self, account, "chats.get")
        return await chat_flags.invoke(self, account, self.ready(account), params, "chats.get")

    @method('chats.preview_pinned_order')
    async def preview_pinned_order(self,account,params):
        sign_out.handler_admission(self,account,'chats.preview_pinned_order')
        return await pinned_order.invoke(self,account,self.ready(account),params)

    @method('chats.reorder_pinned')
    async def reorder_pinned(self,account,params):
        sign_out.handler_admission(self,account,'chats.reorder_pinned')
        return await pinned_order.invoke(self,account,self.ready(account),params,final=True)

    @method("chats.clear_history")
    async def clear_chat_history(self, account, params):
        sign_out.handler_admission(self,account,'chats.clear_history')
        folder_rules.handler_admission(self, account, 'chats.clear_history')
        pinned_order.handler_admission(self, account, 'chats.clear_history')
        chat_leave.handler_admission(self,account,'chats.clear_history')
        clear_history.handler_admission(self, account, clear_history.METHOD)
        return await clear_history.invoke(self, account, self.ready(account), params)

    @method("chats.set_flags")
    async def chats_set_flags(self, account, params):
        sign_out.handler_admission(self,account,'chats.set_flags')
        folder_rules.handler_admission(self, account, 'chats.set_flags')
        pinned_order.handler_admission(self, account, 'chats.set_flags')
        chat_leave.handler_admission(self,account,'chats.set_flags')
        clear_history.handler_admission(self, account, 'chats.set_flags')
        return await chat_flags.invoke(self, account, self.ready(account), params, "chats.set_flags")

    @method("chats.set_auto_delete")
    async def chats_set_auto_delete(self, account, params):
        sign_out.handler_admission(self,account,'chats.set_auto_delete')
        folder_rules.handler_admission(self, account, 'chats.set_auto_delete')
        pinned_order.handler_admission(self, account, 'chats.set_auto_delete')
        chat_leave.handler_admission(self,account,'chats.set_auto_delete')
        clear_history.handler_admission(self, account, 'chats.set_auto_delete')
        return await chat_flags.invoke(self, account, self.ready(account), params, "chats.set_auto_delete")

    @method("group.edit_title")
    async def group_edit_title(self, account, params):
        sign_out.handler_admission(self,account,'group.edit_title')
        folder_rules.handler_admission(self, account, 'group.edit_title')
        pinned_order.handler_admission(self, account, 'group.edit_title')
        chat_leave.handler_admission(self,account,'group.edit_title')
        clear_history.handler_admission(self, account, 'group.edit_title')
        return await chat_flags.invoke(self, account, self.ready(account), params, "group.edit_title")

    @method("group.edit_about")
    async def group_edit_about(self, account, params):
        sign_out.handler_admission(self,account,'group.edit_about')
        folder_rules.handler_admission(self, account, 'group.edit_about')
        pinned_order.handler_admission(self, account, 'group.edit_about')
        chat_leave.handler_admission(self,account,'group.edit_about')
        clear_history.handler_admission(self, account, 'group.edit_about')
        return await chat_flags.invoke(self, account, self.ready(account), params, "group.edit_about")

    @method("group.preview_photo")
    async def group_preview_photo(self, account, params):
        sign_out.handler_admission(self,account,'group.preview_photo')
        folder_rules.handler_admission(self, account, 'group.preview_photo')
        pinned_order.handler_admission(self, account, 'group.preview_photo')
        chat_leave.handler_admission(self,account,'group.preview_photo')
        clear_history.handler_admission(self, account, 'group.preview_photo')
        return await chat_flags.invoke(self, account, self.ready(account), params, group_photo_upload.PREVIEW)

    @method("group.edit_photo")
    async def group_edit_photo(self, account, params):
        sign_out.handler_admission(self,account,'group.edit_photo')
        folder_rules.handler_admission(self, account, 'group.edit_photo')
        pinned_order.handler_admission(self, account, 'group.edit_photo')
        chat_leave.handler_admission(self,account,'group.edit_photo')
        clear_history.handler_admission(self, account, 'group.edit_photo')
        return await chat_flags.invoke(self, account, self.ready(account), params, group_photo.METHOD)

    @method("group.set_slow_mode")
    async def group_set_slow_mode(self, account, params):
        sign_out.handler_admission(self,account,'group.set_slow_mode')
        folder_rules.handler_admission(self, account, 'group.set_slow_mode')
        pinned_order.handler_admission(self, account, 'group.set_slow_mode')
        chat_leave.handler_admission(self,account,'group.set_slow_mode')
        clear_history.handler_admission(self, account, 'group.set_slow_mode')
        return await chat_flags.invoke(self, account, self.ready(account), params, "group.set_slow_mode")

    @method("group.set_permissions")
    async def group_set_permissions(self, account, params):
        sign_out.handler_admission(self,account,'group.set_permissions')
        folder_rules.handler_admission(self, account, 'group.set_permissions')
        pinned_order.handler_admission(self, account, 'group.set_permissions')
        chat_leave.handler_admission(self,account,'group.set_permissions')
        clear_history.handler_admission(self, account, 'group.set_permissions')
        return await chat_flags.invoke(self, account, self.ready(account), params, "group.set_permissions")

    @method("group.invite_link")
    async def group_invite_link(self, account, params):
        sign_out.handler_admission(self,account,'group.invite_link')
        folder_rules.handler_admission(self, account, 'group.invite_link')
        pinned_order.handler_admission(self, account, 'group.invite_link')
        chat_leave.handler_admission(self,account,'group.invite_link')
        clear_history.handler_admission(self, account, 'group.invite_link')
        return await chat_flags.invoke(self, account, self.ready(account), params, "group.invite_link")

    @method("chats.sync")
    async def chats_sync(self, account, params):
        sign_out.handler_admission(self,account,'chats.sync')
        folder_rules.handler_admission(self, account, 'chats.sync')
        pinned_order.handler_admission(self, account, 'chats.sync')
        chat_leave.handler_admission(self,account,'chats.sync')
        clear_history.handler_admission(self, account, 'chats.sync')
        with platform_errors():
            async with account.data["sync_lock"]:
                await sync.dialogs(account, self.ready(account), params.include_archived is not False)

    @method("contacts.list")
    async def contacts_list(self, account, params):
        sign_out.handler_admission(self,account,'contacts.list')
        folder_rules.handler_admission(self, account, 'contacts.list')
        pinned_order.handler_admission(self, account, 'contacts.list')
        chat_leave.handler_admission(self,account,'contacts.list')
        clear_history.handler_admission(self, account, 'contacts.list')
        return await chat_flags.invoke(self, account, self.ready(account), params, "contacts.list")

    @method("messages.fetch_recent")
    async def fetch_recent(self, account, params):
        sign_out.handler_admission(self,account,'messages.fetch_recent')
        with platform_errors():
            result = await history.recent(self.ready(account), params)
            polls.observe(account, result.messages)
            return result

    @method("history.around")
    async def around(self, account, params):
        sign_out.handler_admission(self,account,'history.around')
        with platform_errors():
            result = await history.around(self.ready(account), params)
            polls.observe(account, result.messages)
            return result

    @method("history.fill_gap")
    async def gap(self, account, params):
        sign_out.handler_admission(self,account,'history.fill_gap')
        with platform_errors():
            result = await history.fill_gap(self.ready(account), params)
            polls.observe(account, result.messages)
            return result

    @method("messages.send")
    async def send(self, account, params):
        sign_out.handler_admission(self,account,'messages.send')
        with platform_errors():
            client = self.ready(account)
            if params.comment_to is not None or params.comment_review is not None:
                current = self._original_send_scope(account, params, client, channel_comments.CAPABILITY)
                return await channel_comments.send(client, params, current)
            if params.schedule_at is not None:
                current = self._original_send_scope(account, params, client, scheduled_create.CAPABILITY)
                return await scheduled_create.create(account, client, params, current)
            result = await send(client, params)
            # Link the outbox echo even when the stdio response is lost after dispatch.
            if params.client_id is not None:
                await account.messages_upsert([result.message])
            return result

    @method("messages.get")
    async def get(self, account, params):
        sign_out.handler_admission(self,account,'messages.get')
        async def hydrate(client, peer, raw):
            return await reactions.hydrate(client, peer, await polls.hydrate(client, peer, raw))
        with platform_errors():
            result = await actions.get(self.ready(account), params, hydrate=hydrate)
            polls.observe(account, [result.message])
            return result

    @method("messages.edit")
    async def edit(self, account, params):
        sign_out.handler_admission(self,account,'messages.edit')
        with platform_errors():
            return await actions.edit(self.ready(account), params)

    @method("messages.delete")
    async def delete(self, account, params):
        sign_out.handler_admission(self,account,'messages.delete')
        with platform_errors():
            await actions.delete(self.ready(account), params)

    @method("messages.forward")
    async def forward(self, account, params):
        sign_out.handler_admission(self,account,'messages.forward')
        scheduled_create.require_immediate(params)
        with platform_errors():
            result = await actions.forward(self.ready(account), params)
            polls.observe(account, result.messages)
            return result

    @method("messages.pin")
    async def pin(self, account, params):
        sign_out.handler_admission(self,account,'messages.pin')
        with platform_errors():
            await actions.pin(self.ready(account), params)

    @method("messages.unpin")
    async def unpin(self, account, params):
        sign_out.handler_admission(self,account,'messages.unpin')
        with platform_errors():
            await actions.unpin(self.ready(account), params)

    @method("privacy.get")
    async def get_privacy(self, account, params):
        return await account_controls.invoke(self, account, self.ready(account), params, "privacy.get")

    @method("privacy.set")
    async def set_privacy(self, account, params):
        return await account_controls.invoke(self, account, self.ready(account), params, "privacy.set")

    @method("two_factor.get")
    async def get_two_factor(self, account, params):
        return await account_controls.invoke(self, account, self.ready(account), params, "two_factor.get")

    @method("two_factor.set")
    async def set_two_factor(self, account, params):
        return await account_controls.invoke(self, account, self.ready(account), params, "two_factor.set")

    @method("ghost.apply")
    async def apply_ghost(self, account, params):
        sign_out.handler_admission(self, account, "ghost.apply")
        if not ghost.supported(self):
            raise rpc.NotSupported("The Telegram offline status profile requires API 1.17.", capability="ghost_mode")
        account.ghost = params.enabled
        if params.enabled:
            await ghost.report_offline(account, self.ready(account))

    @method("read.send_receipt")
    async def read_receipt(self, account, params):
        sign_out.handler_admission(self,account,'read.send_receipt')
        if not account.ghost:
            with platform_errors():
                await activity.read(account, self.ready(account), params)

    @method("typing.send")
    async def typing(self, account, params):
        sign_out.handler_admission(self,account,'typing.send')
        if not account.ghost:
            with platform_errors():
                await activity.typing(account, self.ready(account), params)

    @method("scheduled.list")
    async def scheduled_list(self, account, params):
        sign_out.handler_admission(self,account,'scheduled.list')
        return await scheduled.invoke(self, account, self.ready(account), params, "scheduled.list")

    @method("scheduled.edit")
    async def scheduled_edit(self, account, params):
        sign_out.handler_admission(self,account,'scheduled.edit')
        return await scheduled.invoke(self, account, self.ready(account), params, "scheduled.edit")

    @method("scheduled.delete")
    async def scheduled_delete(self, account, params):
        sign_out.handler_admission(self,account,'scheduled.delete')
        return await scheduled.invoke(self, account, self.ready(account), params, "scheduled.delete")

    @method("scheduled.send_now")
    async def scheduled_send_now(self, account, params):
        sign_out.handler_admission(self,account,'scheduled.send_now')
        return await scheduled.invoke(self, account, self.ready(account), params, "scheduled.send_now")

    @method("drafts.save")
    async def draft(self, account, params):
        sign_out.handler_admission(self,account,'drafts.save')
        with platform_errors():
            await activity.save_draft(self.ready(account), params)

    @method("media.download")
    async def download(self, account, params):
        sign_out.handler_admission(self,account,'media.download')
        if params.max_bytes is not None and not scheduled_create.supports_native_api(self, downloads.BOUNDED_API):
            raise rpc.NotSupported(capability=downloads.BOUNDED_CAPABILITY)
        with platform_errors():
            return await downloads.download(account, self.ready(account), params)

    @method("avatars.download")
    async def avatar(self, account, params):
        sign_out.handler_admission(self,account,'avatars.download')
        with platform_errors():
            return await downloads.avatar(account, self.ready(account), params)

    @method("messages.send_file")
    async def send_file(self, account, params):
        sign_out.handler_admission(self,account,'messages.send_file')
        with platform_errors():
            client = self.ready(account)
            if params.schedule_at is not None:
                current = self._original_send_scope(account, params, client, scheduled_create.FILE_CAPABILITY)
                return await uploads.send_scheduled_file(account, client, params, current)
            if params.kind != "video_note":
                return await uploads.send_file(account, client, params)
            current = self._original_send_scope(account, params, client, "send.video_note")
            return await uploads.send_file(account, client, params, current=current)

    def _original_send_scope(self, account, params, client, capability):
        if params.account_id != account.id:
            raise rpc.InvalidParams(field="account_id")
        if self.capabilities.get(capability) is not True:
            raise rpc.NotSupported(capability=capability)
        attachment_api = self._scheduled_attachment_apis.get(capability)
        scheduled_attachment = capability in scheduled_create.ATTACHMENT_APIS
        if scheduled_attachment and not scheduled_create.same_attachment_api(self, capability, attachment_api):
            raise rpc.NotSupported(capability=capability)
        ctx = current_request()
        data = account.data

        def current():
            if (self.accounts.get(account.id) is not account or account.data is not data or not account.running
                    or self.ready(account) is not client or self.capabilities.get(capability) is not True
                    or scheduled_attachment and not scheduled_create.same_attachment_api(self, capability, attachment_api)
                    or (ctx is not None and (ctx.account is not account or ctx.cancelled or ctx.conn.closed))):
                raise rpc.Unavailable("The original Telegram sender is unavailable.")

        return current

    @method("messages.send_album")
    async def send_album(self, account, params):
        sign_out.handler_admission(self,account,'messages.send_album')
        with platform_errors():
            client = self.ready(account)
            if params.schedule_at is not None:
                scope = self._original_send_scope(account, params, client, scheduled_create.ALBUM_CAPABILITY)
                return await uploads.send_scheduled_album(account, client, params, scope)
            return await uploads.send_album(account, client, params)

    @method("polls.create")
    async def create_poll(self, account, params):
        sign_out.handler_admission(self,account,'polls.create')
        scheduled_create.require_immediate(params)
        with platform_errors():
            return await polls.create(account, self.ready(account), params)

    @method("polls.vote")
    async def vote_poll(self, account, params):
        sign_out.handler_admission(self,account,'polls.vote')
        with platform_errors():
            return await polls.vote(account, self.ready(account), params)

    @method("polls.close")
    async def close_poll(self, account, params):
        sign_out.handler_admission(self,account,'polls.close')
        with platform_errors():
            return await polls.close(account, self.ready(account), params)

    @method("reactions.available")
    async def available_reactions(self, account, params):
        sign_out.handler_admission(self,account,'reactions.available')
        with platform_errors():
            return await reactions.available(self.ready(account), params)

    @method("reactions.set")
    async def set_reactions(self, account, params):
        sign_out.handler_admission(self,account,'reactions.set')
        with platform_errors():
            return await reactions.set_reactions(account, self.ready(account), params)

    @method("reactions.paid_balance")
    async def paid_reaction_balance(self, account, params):
        sign_out.handler_admission(self, account, "reactions.paid_balance")
        with platform_errors():
            return await paid_reactions.balance(self.ready(account))

    @method("reactions.paid")
    async def paid_reaction(self, account, params):
        sign_out.handler_admission(self, account, "reactions.paid")
        with platform_errors():
            return await paid_reactions.paid(self, account, self.ready(account), params)

    @method("reactions.effect")
    async def reaction_effect(self, account, params):
        sign_out.handler_admission(self, account, "reactions.effect")
        with platform_errors():
            return await reaction_effects.effect(self, account, self.ready(account), params)

    @method("reactions.who")
    async def reaction_users(self, account, params):
        sign_out.handler_admission(self,account,'reactions.who')
        with platform_errors():
            return await reactions.who(self.ready(account), params)

    @method("reactions.list_unread")
    async def unread_reactions(self, account, params):
        sign_out.handler_admission(self,account,'reactions.list_unread')
        with platform_errors():
            return await unread_reactions.list_unread(self.ready(account), params)

    @method("reactions.read")
    async def read_reactions(self, account, params):
        sign_out.handler_admission(self,account,'reactions.read')
        with platform_errors():
            await unread_reactions.read(account, self.ready(account), params)

    @method("mentions.list_unread")
    async def unread_mentions(self, account, params):
        sign_out.handler_admission(self,account,'mentions.list_unread')
        with platform_errors():
            async with asyncio.timeout(METHODS["mentions.list_unread"].timeout_seconds):
                return await mentions.list_unread(account, self.ready(account), params)

    @method("join_requests.list")
    async def join_requests_list(self, account, params):
        sign_out.handler_admission(self,account,'join_requests.list')
        folder_rules.handler_admission(self, account, 'join_requests.list')
        pinned_order.handler_admission(self, account, 'join_requests.list')
        clear_history.handler_admission(self, account, 'join_requests.list')
        return await chat_flags.invoke(self, account, self.ready(account), params, join_requests.LIST)

    @method("join_requests.preview_answer")
    async def join_requests_preview_answer(self, account, params):
        sign_out.handler_admission(self,account,'join_requests.preview_answer')
        folder_rules.handler_admission(self, account, 'join_requests.preview_answer')
        pinned_order.handler_admission(self, account, 'join_requests.preview_answer')
        clear_history.handler_admission(self, account, 'join_requests.preview_answer')
        return await chat_flags.invoke(self, account, self.ready(account), params, join_requests.PREVIEW)

    @method("join_requests.answer")
    async def join_requests_answer(self, account, params):
        sign_out.handler_admission(self,account,'join_requests.answer')
        folder_rules.handler_admission(self, account, 'join_requests.answer')
        pinned_order.handler_admission(self, account, 'join_requests.answer')
        clear_history.handler_admission(self, account, 'join_requests.answer')
        return await chat_flags.invoke(self, account, self.ready(account), params, join_requests.METHOD)

    @method("members.preview_admin")
    async def member_preview_admin(self, account, params):
        sign_out.handler_admission(self,account,'members.preview_admin')
        folder_rules.handler_admission(self, account, 'members.preview_admin')
        pinned_order.handler_admission(self, account, 'members.preview_admin')
        chat_leave.handler_admission(self,account,'members.preview_admin')
        clear_history.handler_admission(self, account, 'members.preview_admin')
        return await chat_flags.invoke(self, account, self.ready(account), params, "members.preview_admin")

    @method("members.set_admin")
    async def member_set_admin(self, account, params):
        sign_out.handler_admission(self,account,'members.set_admin')
        folder_rules.handler_admission(self, account, 'members.set_admin')
        pinned_order.handler_admission(self, account, 'members.set_admin')
        chat_leave.handler_admission(self,account,'members.set_admin')
        clear_history.handler_admission(self, account, 'members.set_admin')
        return await chat_flags.invoke(self, account, self.ready(account), params, "members.set_admin")

    @method("members.preview_ban")
    async def member_preview_ban(self, account, params):
        sign_out.handler_admission(self,account,'members.preview_ban')
        folder_rules.handler_admission(self, account, 'members.preview_ban')
        pinned_order.handler_admission(self, account, 'members.preview_ban')
        chat_leave.handler_admission(self,account,'members.preview_ban')
        clear_history.handler_admission(self, account, 'members.preview_ban')
        return await chat_flags.invoke(self, account, self.ready(account), params, "members.preview_ban")

    @method("members.ban")
    async def member_ban(self, account, params):
        sign_out.handler_admission(self,account,'members.ban')
        folder_rules.handler_admission(self, account, 'members.ban')
        pinned_order.handler_admission(self, account, 'members.ban')
        chat_leave.handler_admission(self,account,'members.ban')
        clear_history.handler_admission(self, account, 'members.ban')
        return await chat_flags.invoke(self, account, self.ready(account), params, "members.ban")

    @method("members.preview_invite")
    async def member_preview_invite(self, account, params):
        sign_out.handler_admission(self,account,'members.preview_invite')
        folder_rules.handler_admission(self, account, 'members.preview_invite')
        pinned_order.handler_admission(self, account, 'members.preview_invite')
        chat_leave.handler_admission(self,account,'members.preview_invite')
        clear_history.handler_admission(self, account, 'members.preview_invite')
        return await chat_flags.invoke(self, account, self.ready(account), params, "members.preview_invite")

    @method("members.invite")
    async def member_invite(self, account, params):
        sign_out.handler_admission(self,account,'members.invite')
        folder_rules.handler_admission(self, account, 'members.invite')
        pinned_order.handler_admission(self, account, 'members.invite')
        chat_leave.handler_admission(self,account,'members.invite')
        clear_history.handler_admission(self, account, 'members.invite')
        return await chat_flags.invoke(self, account, self.ready(account), params, "members.invite")

    @method("members.list")
    async def member_list(self, account, params):
        sign_out.handler_admission(self,account,'members.list')
        folder_rules.handler_admission(self, account, 'members.list')
        pinned_order.handler_admission(self, account, 'members.list')
        chat_leave.handler_admission(self,account,'members.list')
        with platform_errors():
            async with asyncio.timeout(METHODS["members.list"].timeout_seconds):
                return await members.list_members(account, self.ready(account), params)

    @method("topics.list")
    async def list_topics(self, account, params):
        sign_out.handler_admission(self,account,'topics.list')
        with platform_errors():
            async with asyncio.timeout(METHODS["topics.list"].timeout_seconds):
                return await topics.list_topics(account, self.ready(account), params)

    @method("topics.create")
    async def create_topic(self, account, params):
        sign_out.handler_admission(self,account,'topics.create')
        return await topic_manage.invoke(account, self.ready(account), params, "create")

    @method("contacts.common_chats")
    async def common_chats(self, account, params):
        sign_out.handler_admission(self,account,'contacts.common_chats')
        folder_rules.handler_admission(self, account, 'contacts.common_chats')
        pinned_order.handler_admission(self, account, 'contacts.common_chats')
        chat_leave.handler_admission(self,account,'contacts.common_chats')
        return await user_lists.invoke(self, account, self.ready(account), params, "contacts.common_chats")

    @method("stories.list")
    async def stories_list(self, account, params):
        sign_out.handler_admission(self, account, "stories.list")
        folder_rules.handler_admission(self, account, "stories.list")
        pinned_order.handler_admission(self, account, "stories.list")
        chat_leave.handler_admission(self, account, "stories.list")
        return await user_lists.invoke(self, account, self.ready(account), params, "stories.list")

    @method("lookup.username")
    async def lookup_username(self, account, params):
        sign_out.handler_admission(self,account,'lookup.username')
        folder_rules.handler_admission(self, account, 'lookup.username')
        pinned_order.handler_admission(self, account, 'lookup.username')
        chat_leave.handler_admission(self,account,'lookup.username')
        return await contact_edit.invoke(self, account, self.ready(account), params, "lookup.username")

    @method("lookup.phone")
    async def lookup_phone(self, account, params):
        sign_out.handler_admission(self,account,'lookup.phone')
        folder_rules.handler_admission(self, account, 'lookup.phone')
        pinned_order.handler_admission(self, account, 'lookup.phone')
        chat_leave.handler_admission(self,account,'lookup.phone')
        return await contact_edit.invoke(self, account, self.ready(account), params, "lookup.phone")

    @method("contacts.set")
    async def set_contact(self, account, params):
        sign_out.handler_admission(self,account,'contacts.set')
        folder_rules.handler_admission(self, account, 'contacts.set')
        pinned_order.handler_admission(self, account, 'contacts.set')
        chat_leave.handler_admission(self,account,'contacts.set')
        await contact_edit.invoke(self, account, self.ready(account), params, "contacts.set")

    @method("blocked.list")
    async def blocked_users(self, account, params):
        sign_out.handler_admission(self,account,'blocked.list')
        folder_rules.handler_admission(self, account, 'blocked.list')
        pinned_order.handler_admission(self, account, 'blocked.list')
        chat_leave.handler_admission(self,account,'blocked.list')
        return await user_lists.invoke(self, account, self.ready(account), params, "blocked.list")

    @method("blocked.set")
    async def set_user_blocked(self, account, params):
        sign_out.handler_admission(self,account,'blocked.set')
        folder_rules.handler_admission(self, account, 'blocked.set')
        pinned_order.handler_admission(self, account, 'blocked.set')
        chat_leave.handler_admission(self,account,'blocked.set')
        await user_lists.invoke(self, account, self.ready(account), params, "blocked.set")

    @method("topics.edit")
    async def edit_topic(self, account, params):
        sign_out.handler_admission(self,account,'topics.edit')
        await topic_manage.invoke(account, self.ready(account), params, "edit")

    @method("topics.pin")
    async def pin_topic(self, account, params):
        sign_out.handler_admission(self,account,'topics.pin')
        await topic_manage.invoke(account, self.ready(account), params, "pin")

    @method("media.search")
    async def search_media(self, account, params):
        sign_out.handler_admission(self,account,'media.search')
        with platform_errors():
            async with asyncio.timeout(METHODS["media.search"].timeout_seconds):
                return await media_search.search(account, self.ready(account), params)

    @method("pins.list")
    async def pinned_messages(self, account, params):
        sign_out.handler_admission(self,account,'pins.list')
        with platform_errors():
            async with asyncio.timeout(METHODS["pins.list"].timeout_seconds):
                return await pins.list_pinned(account, self.ready(account), params)

    @method("mentions.read")
    async def read_mentions(self, account, params):
        sign_out.handler_admission(self,account,'mentions.read')
        with platform_errors():
            async with asyncio.timeout(METHODS["mentions.read"].timeout_seconds):
                await mentions.read(account, self.ready(account), params)

    @method("sessions.list")
    async def list_sessions(self, account, params):
        sign_out.handler_admission(self,account,'sessions.list')
        return await sessions.invoke(self, account, self.ready(account), params, "sessions.list")

    @method("sessions.terminate")
    async def terminate_session(self, account, params):
        sign_out.handler_admission(self,account,'sessions.terminate')
        await sessions.invoke(self, account, self.ready(account), params, "sessions.terminate")

    @method("bots.commands")
    async def bot_commands(self, account, params):
        sign_out.handler_admission(self,account,'bots.commands')
        return await bot_replies.invoke(self, account, self.ready(account), params, "bots.commands")

    @method("replies.list")
    async def list_replies(self, account, params):
        sign_out.handler_admission(self,account,'replies.list')
        return await bot_replies.invoke(self, account, self.ready(account), params, "replies.list")

    @method("messages.seen_by")
    async def message_readers(self, account, params):
        sign_out.handler_admission(self,account,'messages.seen_by')
        return await message_extras.invoke(self, account, self.ready(account), params, "messages.seen_by")

    @method("messages.translate")
    async def translate_message(self, account, params):
        sign_out.handler_admission(self,account,'messages.translate')
        return await message_extras.invoke(self, account, self.ready(account), params, "messages.translate")

    @method("messages.transcribe")
    async def transcribe_message(self, account, params):
        sign_out.handler_admission(self, account, "messages.transcribe")
        return await message_extras.invoke(self, account, self.ready(account), params, "messages.transcribe")

    @method("bots.press_button")
    async def press_button(self, account, params):
        sign_out.handler_admission(self, account, "bots.press_button")
        return await message_extras.invoke(self, account, self.ready(account), params, "bots.press_button")


# Freeze the actual original implementations after class construction.
group_join.bind_handlers(TelegramPlugin)
clear_history.bind_handlers(TelegramPlugin)
profile_photos.bind_handlers(TelegramPlugin)

own_profile_update.bind_handlers(TelegramPlugin)

chat_leave.bind_handlers(TelegramPlugin)

pinned_order.bind_handlers(TelegramPlugin)
folder_rules.bind_handlers(TelegramPlugin)

sign_out.bind_handlers(TelegramPlugin)
