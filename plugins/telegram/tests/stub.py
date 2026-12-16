"""Only the transport boundary is replaced. Requests, updates and sessions are real TL types."""
import asyncio
import copy
from datetime import UTC, datetime, timedelta
from types import SimpleNamespace

from telethon import errors, functions, types as tl, utils
from telethon.sessions import SQLiteSession
from telethon.extensions import BinaryReader
from bot_reply_native import Native as BotReplyNative
from message_extras_native import Native as MessageExtrasNative
from scheduled_native import Native as ScheduledNative, formatted_preview_row, photo as scheduled_photo, row as scheduled_row

NOW = datetime(2025, 1, 1, tzinfo=UTC)
PEER = tl.PeerUser(17)
USER = tl.User(17, first_name="Sample", contact=True)


def row(i, peer=PEER, **kwargs):
    return tl.Message(id=i, peer_id=peer, date=NOW + timedelta(seconds=i), message=f"Row {i}", **kwargs)


def document(*attributes, mime="application/octet-stream", size=7):
    return tl.Document(200, 0, b"fixture", NOW, mime, size, 1, list(attributes),
                       thumbs=[tl.PhotoSize("s", 4, 3, 3)])


def photo():
    return tl.Photo(201, 0, b"fixture", NOW, [tl.PhotoSize("s", 4, 3, 3), tl.PhotoSizeProgressive("x", 40, 30, [4, 7])], 1)


class Stub:
    def __init__(self, path, api_id, api_hash, proxy):
        self.session = SQLiteSession(str(path))
        self.authorized = api_id != 2
        self.mode = api_id
        self.open = False
        self.attempt = 0
        self.handlers = []
        self.sent = {}
        self.authorization_ids = [0, 9007199254740993, -(2**63)]
        if self.mode == 68: self.authorization_ids = [0]
        self.authorization_reads = 0
        self.bot_reply = BotReplyNative(forum=self.mode == 71)
        self.bot_reply.commands_absent = self.mode == 72
        self.bot_reply.bot_present = self.mode != 73
        self.bot_reply.complete = self.mode == 78
        async def bot_hook(req, result):
            if self.mode == 74 and isinstance(req,functions.messages.GetDiscussionMessageRequest): result.messages[-1].fwd_from.channel_post = 31
            if self.mode == 75 and isinstance(req,functions.messages.GetRepliesRequest): result.messages[0].reply_to.reply_to_top_id = 51
            if self.mode == 76 and isinstance(req,functions.messages.GetRepliesRequest): await self.disconnected
            if self.mode == 77 and isinstance(req,functions.users.GetFullUserRequest): result.full_user.bot_info.commands[0].command = "/start"
            if self.mode == 79 and isinstance(req,functions.messages.GetRepliesRequest):
                for raw in result.messages:
                    if raw.id == 50: raw.reply_to = tl.MessageReplyHeader(reply_to_msg_id=49,reply_to_top_id=49)
            return result
        self.bot_reply.hook = bot_hook
        self.scheduled = ScheduledNative()
        if self.mode == 201:
            self.scheduled.rows = {30: formatted_preview_row(), 31: scheduled_row(31, message="", media=scheduled_photo())}
        self.message_extras = MessageExtrasNative()
        if self.mode == 81:
            self.message_extras.readers = []
            self.message_extras.translated.result[0].entities = []
        if self.mode == 82: self.message_extras.rows[30].peer_id = tl.PeerChannel(9)
        if self.mode == 83: self.message_extras.readers *= 2
        if self.mode == 85: self.message_extras.translated.result[0].entities[0].offset = 1
        if self.mode == 89: self.message_extras.rows[30].out = False
        async def extras_hook(req, result):
            if self.mode == 84 and isinstance(req, functions.users.GetFullUserRequest): result.full_user.read_dates_private = True
            if self.mode == 86 and isinstance(req, functions.messages.TranslateTextRequest): raise errors.BadRequestError(req, "TRANSLATE_REQ_QUOTA_EXCEEDED")
            if self.mode == 87 and isinstance(req, (functions.messages.GetMessageReadParticipantsRequest, functions.messages.TranslateTextRequest)): await self.disconnected
            if self.mode == 88 and isinstance(req, functions.messages.TranslateTextRequest): self.message_extras.rows[30].message = "New canonical source"
            return result
        self.message_extras.hook = extras_hook
        self.uploaded, self.stored_media = {}, {}
        self.dialog_flags = {"pinned": False, "unread_mark": False, "folder_id": None}
        self.notify_settings = tl.PeerNotifySettings()
        self.poll_solutions = {}
        self.unread_reactions = {("17", None): {2, 5, 9}, ("-1000000000008", None): {11},
                                 ("-1000000000008", "42"): {41, 45}, ("18", "7"): {70, 72}}
        self.unread_mentions = {("-8", None): {2, 5}, ("-1000000000008", None): {11},
                                ("-1000000000008", "42"): {41, 45}, ("-1000000000008", "43"): {50}}
        self.messages = {i: row(i) for i in range(1, 11)}
        self.messages[100] = row(100, media=tl.MessageMediaDocument(document=document(tl.DocumentAttributeFilename("../../remote.bin"))))
        self.messages[101] = row(101, media=tl.MessageMediaPhoto(photo=photo(), spoiler=True))
        self.topic_records = {(8, tid): self.topic_record(8, tid, title="General" if tid == 1 else "Before") for tid in (1, 50)}
        self.topic_next = 500
        self.blocked_ids = [17, 18, 19, 2**40]
        self.blocked_flags = {uid: True for uid in self.blocked_ids}
        self.contact_users = {17: tl.User(17,access_hash=987654321,first_name="Observed",last_name="Name",
            username="primary",phone="19995550000",contact=False)}
        if self.mode == 56:
            self.contact_users[17].contact = True
            self.contact_users[17].last_name = None
            self.contact_users[17].phone = None

    @staticmethod
    def topic_record(cid, tid, *, title="Before", color=0x6FB9F0, icon=None):
        return tl.ForumTopic(tid, NOW, tl.PeerChannel(cid), title, color, 90, 41, 42, 7, 2, 1, 0,
            tl.PeerUser(100), tl.PeerNotifySettings(), my=True, icon_emoji_id=icon)

    async def connect(self):
        self.attempt += 1
        if self.mode == 3 and self.attempt == 1:
            raise ConnectionError("synthetic-private-error")
        self.open = True
        self._lost = asyncio.get_running_loop().create_future()

    @property
    def disconnected(self):
        return asyncio.shield(self._lost)

    def is_connected(self):
        return self.open

    async def disconnect(self):
        self.open = False
        if hasattr(self, "_lost") and not self._lost.done():
            self._lost.set_result(None)
        self.session.close()

    async def get_me(self, input_peer=False):
        if not self.authorized:
            return None
        me = 101 if self.mode == 64 and self.authorization_reads >= 2 else 100
        return tl.InputPeerUser(me, 0) if input_peer else tl.User(me, first_name="Owner", is_self=True, access_hash=1)

    async def send_code_request(self, phone):
        if phone != "+19995550000":
            raise errors.PhoneNumberInvalidError(None)
        return SimpleNamespace(phone_code_hash="synthetic-hash")

    async def sign_in(self, **kwargs):
        if "code" in kwargs:
            if kwargs["code"] != "55881":
                raise errors.PhoneCodeInvalidError(None)
            raise errors.SessionPasswordNeededError(None)
        if kwargs["password"] != "unique-fixture-password":
            raise errors.PasswordHashInvalidError(None)
        self.authorized = True

    async def qr_login(self):
        async def wait():
            await asyncio.sleep(.015)
            raise errors.SessionPasswordNeededError(None)
        return SimpleNamespace(wait=wait, expires=NOW, url="tg://login?token=synthetic-qr")

    def add_event_handler(self, handler, event):
        self.handlers.append((handler, event))

    async def iter_dialogs(self, folder=None):
        if self.mode == 4:
            raise RuntimeError("synthetic-private-error")
        raw = SimpleNamespace(read_inbox_max_id=2, read_outbox_max_id=4, unread_mark=self.dialog_flags["unread_mark"],
                              folder_id=self.dialog_flags["folder_id"], draft=None)
        yield SimpleNamespace(id=17, dialog=raw, entity=USER, title="Sample", message=row(10), date=NOW,
                              is_user=True, is_group=False, archived=False, pinned=self.dialog_flags["pinned"], unread_count=0,
                              unread_mentions_count=0, unread_reactions_count=0)
        if self.mode == 5 and self.attempt == 1:
            asyncio.get_running_loop().call_later(.15, self._lost.set_result, None)

    async def get_input_entity(self, chat):
        if 80 <= self.mode <= 89: return await self.message_extras.entity(chat)
        if 70 <= self.mode <= 79: return await self.bot_reply.entity(chat)
        if self.mode >= 40 and isinstance(chat,tl.PeerUser) and type(chat.user_id) is int and 0 < chat.user_id < 2**63:
            return tl.InputPeerUser(chat.user_id,0)
        if chat in (tl.PeerUser(17), tl.PeerUser(18), tl.PeerUser(100), tl.PeerUser(2**40)):
            return tl.InputPeerUser(chat.user_id, 0)
        if chat == tl.PeerChannel(8):
            return tl.InputPeerChannel(8, 0)
        if chat == tl.PeerChat(8):
            return tl.InputPeerChat(8)
        raise ValueError("synthetic-private-error")

    async def get_messages(self, peer, *, ids):
        # Simulate Telegram's account-wide private-chat lookup.
        if ids == 99:
            return row(99, tl.PeerUser(18))
        raw = self.messages.get(ids)
        if raw is not None and raw.message == "reply-read-flood":
            raise errors.FloodWaitError(None, capture=23)
        if raw is not None and raw.message == "reply-read-pending":
            await asyncio.Future()
        if self.mode == 6 and raw is not None and isinstance(raw.media, tl.MessageMediaPoll):
            raw = copy.deepcopy(raw)
            raw.media.results = tl.PollResults(min=True, total_voters=raw.media.results.total_voters)
        if self.mode == 7 and raw is not None and raw.reactions is not None:
            raw = copy.deepcopy(raw)
            raw.reactions.min = True
        return raw

    async def download_media(self, message, *, file, thumb, progress_callback):
        content = b"img" if thumb is not None and getattr(thumb, "type", None) == "s" else b"fixture"
        file.write(content)
        await progress_callback(len(content), len(content))
        return file

    async def download_profile_photo(self, peer, *, file, download_big):
        if getattr(peer, "user_id", None) == 18:
            return None
        file.write(b"avatar")
        return file

    async def upload_file(self, file, *, file_size, file_name, progress_callback):
        payload = file.read()
        assert len(payload) == file_size
        handle = tl.InputFile(400 + len(self.uploaded), 1, file_name, "fixture")
        self.uploaded[handle.id] = payload
        await progress_callback(file_size, file_size)
        return handle

    def media_value(self, media):
        if isinstance(media, tl.InputMediaUploadedPhoto):
            value = tl.MessageMediaPhoto(photo=photo(), spoiler=media.spoiler, ttl_seconds=media.ttl_seconds)
        elif isinstance(media, tl.InputMediaUploadedDocument):
            value = tl.MessageMediaDocument(document=document(*media.attributes, mime=media.mime_type,
                                              size=len(self.uploaded[media.file.id])), spoiler=media.spoiler, ttl_seconds=media.ttl_seconds)
        else:
            value = self.stored_media[media.id.id]
            value.spoiler = media.spoiler
        return value

    async def iter_messages(self, peer, *, limit, reply_to=None, offset_id=0, offset_date=None, reverse=False, min_id=0, max_id=0):
        ids = list(range(1, 11))
        if not reverse:
            ids.reverse()
        if offset_date:
            ids = [i for i in ids if row(i).date < offset_date]
        ids = [i for i in ids if i > min_id and (not max_id or i < max_id) and (not offset_id or i < offset_id)]
        for i in ids[:limit]:
            yield row(i)

    def unread_matches(self, req, *, mentions=False):
        chat = str(utils.get_peer_id(req.peer))
        source = self.unread_mentions if mentions else self.unread_reactions
        return sorted((mid, key) for key, mids in source.items() if key[0] == chat
                      and (req.top_msg_id is None or str(req.top_msg_id) == (key[1] or "1")) for mid in mids)

    async def __call__(self, req):
        if isinstance(req, functions.account.UpdateStatusRequest):
            decoded = BinaryReader(bytes(req)).tgread_object()
            assert decoded.offline is True
            if self.mode == 252 and self.attempt == 1:
                self.open = False
                self._lost.set_result(None)
                return False
            return self.mode != 251
        if self.mode == 201 and isinstance(req, (functions.messages.GetScheduledHistoryRequest,
                functions.messages.GetScheduledMessagesRequest, functions.messages.EditMessageRequest,
                functions.messages.DeleteScheduledMessagesRequest, functions.messages.SendScheduledMessagesRequest)):
            return await self.scheduled(req)
        target = tl.InputDialogPeer(tl.InputPeerUser(17, 0))
        if 80 <= self.mode <= 89 and isinstance(req, (functions.users.GetFullUserRequest,
                functions.messages.GetFullChatRequest, functions.channels.GetFullChannelRequest,
                functions.messages.GetMessagesRequest, functions.channels.GetMessagesRequest,
                functions.messages.GetMessageReadParticipantsRequest, functions.messages.GetOutboxReadDateRequest,
                functions.messages.TranslateTextRequest)):
            return await self.message_extras(req)
        if 70 <= self.mode <= 79 and isinstance(req,(functions.users.GetFullUserRequest,
                functions.messages.GetFullChatRequest,functions.channels.GetFullChannelRequest,
                functions.channels.GetMessagesRequest,functions.messages.GetDiscussionMessageRequest,functions.messages.GetRepliesRequest)):
            return await self.bot_reply(req)
        if isinstance(req,functions.account.GetAuthorizationsRequest):
            self.authorization_reads += 1
            ids = self.authorization_ids + [0] if self.mode == 65 else self.authorization_ids
            rows = [tl.Authorization(key,"Literal <device> 😀","Observed OS","system-version",1234,"Observed app","app-version",
                NOW,NOW,"203.0.113.4","Country","Region",current=key==0,official_app=True) for key in ids]
            if self.mode == 69:
                for value in rows: value.current = False
            return BinaryReader(bytes(tl.account.Authorizations(180,rows))).tgread_object()
        if isinstance(req,(functions.account.ResetAuthorizationRequest,functions.auth.ResetAuthorizationsRequest)):
            # Real pinned request serialization, only native transport is fake.
            req = BinaryReader(bytes(req)).tgread_object()
            if self.mode == 63: raise errors.FreshResetAuthorisationForbiddenError(req)
            if self.mode == 67: raise OSError("synthetic-private-error 203.0.113.4")
            if self.mode == 66: await self.disconnected
            if self.mode != 61:
                self.authorization_ids = [key for key in self.authorization_ids if key==0 or
                    isinstance(req,functions.account.ResetAuthorizationRequest) and key!=req.hash]
            return False if self.mode == 62 else True
        if isinstance(req,functions.contacts.ResolveUsernameRequest):
            assert req.referer is None
            if self.mode == 52: raise errors.UsernameNotOccupiedError(req)
            if req.username == "mutual":
                return tl.contacts.ResolvedPeer(tl.PeerChannel(8),[tl.Channel(8,"Literal <public> 😀",tl.ChatPhotoEmpty(),NOW,megagroup=True,forum=True)],[])
            return tl.contacts.ResolvedPeer(tl.PeerUser(17),[],[copy.deepcopy(self.contact_users[17])])
        if isinstance(req,functions.contacts.ResolvePhoneRequest):
            if self.mode == 55: await self.disconnected
            if self.mode == 52: raise errors.PhoneNotOccupiedError(req)
            user = copy.deepcopy(self.contact_users[17])
            if self.mode == 51: user.phone = None
            return tl.contacts.ResolvedPeer(tl.PeerUser(17),[],[user])
        if 50 <= self.mode <= 56 and isinstance(req,functions.users.GetUsersRequest):
            # Contact-edit fixtures must not shadow the existing forum-bot reader.
            assert len(req.id) == 1 and isinstance(req.id[0],tl.InputUser)
            uid = req.id[0].user_id
            return [copy.deepcopy(self.contact_users.get(uid,tl.User(uid,first_name="Observed",last_name="Name",phone="19995550000",contact=False)))]
        if isinstance(req,(functions.contacts.AddContactRequest,functions.contacts.DeleteContactsRequest)):
            if self.mode == 53: raise errors.ChatAdminRequiredError(req)
            add = isinstance(req,functions.contacts.AddContactRequest)
            uid = req.id.user_id if add else req.id[0].user_id
            user = copy.deepcopy(self.contact_users.get(uid,tl.User(uid,first_name="Observed",last_name="Name",phone="19995550000")))
            user.contact = add
            if add:
                assert req.add_phone_privacy_exception is None and req.note is None
                user.first_name,user.last_name = req.first_name,req.last_name or None
                if req.phone: user.phone = req.phone.removeprefix("+")
            self.contact_users[uid] = user
            return False if self.mode == 54 else tl.Updates([],[],[],NOW,1)
        if isinstance(req, functions.users.GetFullUserRequest):
            assert isinstance(req.id, (tl.InputUser, tl.InputUserSelf))
            user_id = 100 if isinstance(req.id, tl.InputUserSelf) else req.id.user_id
            user = tl.User(user_id, first_name="Owner" if user_id == 100 else "Sample", is_self=user_id == 100,
                           contact=user_id != 100, premium=True, access_hash=987654321,
                           status=tl.UserStatusRecently())
            if self.mode >= 50 and user_id in self.contact_users:
                user = copy.deepcopy(self.contact_users[user_id])
            full = tl.UserFull(user_id, tl.PeerSettings(), tl.PeerNotifySettings(), 2,
                              about=f"Literal <profile> 😀 · fixture {self.mode}", birthday=tl.Birthday(29, 2), profile_photo=tl.PhotoEmpty(1))
            if self.mode >= 40:
                full.blocked = self.blocked_flags.get(user_id, False)
            return tl.users.UserFull(full, [], [user])
        if isinstance(req, functions.messages.GetCommonChatsRequest):
            assert isinstance(req.user_id,tl.InputUser) and req.max_id == 0
            chats = [tl.Chat(7,"Literal <common> 😀",tl.ChatPhotoEmpty(),3,NOW,1),
                tl.Channel(8,"Mutual forum",tl.ChatPhotoEmpty(),NOW,megagroup=True,forum=True)]
            return tl.messages.ChatsSlice(100,chats[:req.limit])
        if isinstance(req, functions.contacts.GetBlockedRequest):
            assert req.my_stories_from is None
            if self.mode == 44:
                await self.disconnected  # Original native transport settles at disconnect.
            ids = self.blocked_ids[req.offset:req.offset+req.limit]
            peers = [tl.PeerBlocked(tl.PeerUser(uid),NOW) for uid in ids]
            if self.mode == 42 and peers: peers[0].peer_id = tl.PeerChannel(8)
            users = [tl.User(uid,first_name=f"Blocked fixture {uid}",access_hash=987654321,bot=uid==19) for uid in ids]
            return tl.contacts.BlockedSlice(len(self.blocked_ids),peers,[],users)
        if isinstance(req,(functions.contacts.BlockRequest,functions.contacts.UnblockRequest)):
            assert isinstance(req.id,tl.InputPeerUser) and req.my_stories_from is None
            if self.mode == 43: raise errors.ChatAdminRequiredError(req)
            value = isinstance(req,functions.contacts.BlockRequest)
            self.blocked_flags[req.id.user_id] = value
            self.blocked_ids = [uid for uid in self.blocked_ids if uid != req.id.user_id]
            if value: self.blocked_ids.insert(0,req.id.user_id)
            return self.mode != 41
        if isinstance(req, functions.messages.GetPeerDialogsRequest):
            assert req.peers == [target]
            raw = tl.Dialog(PEER, 10, 2, 4, 0, 0, 0, 0, tl.PeerNotifySettings(), **self.dialog_flags)
            return tl.messages.PeerDialogs([raw], [], [], [USER], tl.updates.State(0, 0, NOW, 0, 0))
        if isinstance(req, functions.account.GetNotifySettingsRequest):
            assert req.peer == tl.InputNotifyPeer(target.peer)
            return copy.deepcopy(self.notify_settings)
        if isinstance(req, functions.account.UpdateNotifySettingsRequest):
            assert req.peer == tl.InputNotifyPeer(target.peer)
            self.notify_settings.mute_until = req.settings.mute_until
            return True
        if isinstance(req, functions.messages.ToggleDialogPinRequest):
            assert req.peer == target
            self.dialog_flags["pinned"] = req.pinned
            return True
        if isinstance(req, functions.messages.MarkDialogUnreadRequest):
            assert req.peer == target and req.parent_peer is None
            if self.mode == 10:
                raise errors.ChatAdminRequiredError(req)
            self.dialog_flags["unread_mark"] = req.unread
            return True
        if isinstance(req, functions.folders.EditPeerFoldersRequest):
            assert len(req.folder_peers) == 1 and req.folder_peers[0].peer == target.peer
            folder = req.folder_peers[0].folder_id
            assert folder in (0, 1)
            self.dialog_flags.update(folder_id=folder, pinned=False)
            return tl.Updates([tl.UpdateFolderPeers([tl.FolderPeer(PEER, folder)], 1, 1)], [], [], NOW, 1)
        if isinstance(req, functions.contacts.GetContactsRequest):
            if self.mode >= 50:
                users = [copy.deepcopy(user) for user in self.contact_users.values() if user.contact]
                return tl.contacts.Contacts([tl.Contact(user.id,False) for user in users],len(users),users)
            return tl.contacts.Contacts([tl.Contact(17, True)], 1, [USER])
        if isinstance(req, functions.channels.GetChannelsRequest):
            return tl.messages.Chats([tl.Channel(id=channel.channel_id, title="Forum fixture", photo=tl.ChatPhotoEmpty(), date=NOW,
                megagroup=True, forum=True, admin_rights=tl.ChatAdminRights(manage_topics=True) if self.mode >= 31 else None) for channel in req.id])
        if isinstance(req, functions.messages.GetForumTopicsByIDRequest):
            assert isinstance(req.peer,tl.InputPeerChannel) and len(req.topics) == 1
            values = [self.topic_records.get((req.peer.channel_id,tid),tl.ForumTopicDeleted(tid)) for tid in req.topics]
            return tl.messages.ForumTopics(len(values),values,[],[],[],1)
        if isinstance(req, functions.messages.CreateForumTopicRequest):
            assert isinstance(req.peer,tl.InputPeerChannel) and req.send_as is None and not req.title_missing
            if self.mode == 34: raise errors.ChatAdminRequiredError(req)
            tid = self.topic_next;self.topic_next += 1
            color = req.icon_color if req.icon_color is not None else 0x6FB9F0
            self.topic_records[(req.peer.channel_id,tid)] = self.topic_record(req.peer.channel_id,tid,title=req.title,color=color,icon=req.icon_emoji_id)
            self.topic_records[(req.peer.channel_id,tid)].top_message = tid
            service = tl.MessageService(id=tid,peer_id=tl.PeerChannel(req.peer.channel_id),date=NOW,
                action=tl.MessageActionTopicCreate(req.title,color,icon_emoji_id=req.icon_emoji_id))
            updates = [tl.UpdateMessageID(id=tid,random_id=req.random_id),tl.UpdateNewChannelMessage(message=service,pts=1,pts_count=1)]
            if self.mode == 32: updates.pop(0)
            return tl.Updates(updates,[],[],NOW,1)
        if isinstance(req, functions.messages.EditForumTopicRequest):
            target = self.topic_records[(req.peer.channel_id,req.topic_id)]
            for name in ("title","closed","hidden","icon_emoji_id"):
                if getattr(req,name) is not None: setattr(target,name,getattr(req,name))
            return tl.Updates([],[],[],NOW,1)
        if isinstance(req, functions.messages.UpdatePinnedForumTopicRequest):
            self.topic_records[(req.peer.channel_id,req.topic_id)].pinned = req.pinned
            return tl.Updates([],[],[],NOW,1)
        if isinstance(req, functions.channels.GetParticipantsRequest):
            assert req.channel.channel_id == 8 and req.hash == 0
            if self.mode == 21:
                raise errors.ChatAdminRequiredError(req)
            if self.mode == 22:
                await asyncio.Future()
            if isinstance(req.filter, tl.ChannelParticipantsAdmins):
                participants = [tl.ChannelParticipantCreator(1, tl.ChatAdminRights()),
                                tl.ChannelParticipantAdmin(2, 1, NOW, tl.ChatAdminRights(), rank="<admin>")]
            elif isinstance(req.filter, tl.ChannelParticipantsKicked):
                assert req.filter.q == ""
                participants = [tl.ChannelParticipantBanned(tl.PeerUser(4), 1, NOW, tl.ChatBannedRights(NOW, view_messages=True))]
            elif isinstance(req.filter, tl.ChannelParticipantsBanned):
                assert req.filter.q == ""
                participants = [tl.ChannelParticipantBanned(tl.PeerUser(5), 1, NOW, tl.ChatBannedRights(NOW), left=True)]
            elif isinstance(req.filter, tl.ChannelParticipantsBots):
                participants = [tl.ChannelParticipant(3, NOW)]
            else:
                assert isinstance(req.filter, tl.ChannelParticipantsRecent)
                participants = [tl.ChannelParticipantCreator(1, tl.ChatAdminRights()), tl.ChannelParticipant(2, NOW), tl.ChannelParticipant(3, NOW)]
            participants = participants[req.offset:req.offset + req.limit]
            users = [tl.User(getattr(p, "user_id", None) or p.peer.user_id,
                     first_name=f"Literal <member> 😀 · fixture {self.mode}", bot=True if getattr(p, "user_id", None) == 3 else None,
                     bot_info_version=1 if getattr(p, "user_id", None) == 3 else None, access_hash=987654321) for p in participants]
            if self.mode == 23 and participants:
                participants[-1] = tl.ChannelParticipantLeft(tl.PeerChannel(9))
            return tl.channels.ChannelParticipants(500, participants, [], users)
        if isinstance(req, functions.messages.GetFullChatRequest):
            assert req.chat_id == 8
            participants = tl.ChatParticipants(8, [tl.ChatParticipantCreator(1), tl.ChatParticipantAdmin(2, 1, NOW), tl.ChatParticipant(3, 1, NOW)], 1)
            if self.mode == 20:
                participants = tl.ChatParticipantsForbidden(8)
            users = [tl.User(uid, first_name=f"Literal <member> 😀 · fixture {self.mode}", bot=True if uid == 3 else None,
                     bot_info_version=1 if uid == 3 else None, access_hash=987654321) for uid in (1, 2, 3)]
            return tl.messages.ChatFull(tl.ChatFull(8, "<group>", participants, tl.PeerNotifySettings()),
                                       [tl.Chat(8, "Basic", tl.ChatPhotoEmpty(), 3, NOW, 1)], users)
        if isinstance(req, functions.messages.GetForumTopicsRequest):
            assert isinstance(req.peer, tl.InputPeerChannel) and req.q is None
            if self.mode == 17:
                raise errors.ChatAdminRequiredError(req)
            if self.mode == 18:
                raise OSError("synthetic-private-topics-marker")
            if self.mode == 20:
                await asyncio.Future()
            if self.mode >= 31:
                values = [value for (cid,_),value in self.topic_records.items() if cid == req.peer.channel_id]
                values.sort(key=lambda value:value.id,reverse=True)
                count = len(values)
                if req.offset_topic: values = [value for value in values if value.id < req.offset_topic]
                return tl.messages.ForumTopics(count,values[:req.limit],[],[],[],1,order_by_create_date=True)
            selected = [(50, 90), (1, 70)] if not req.offset_topic else [(60, 40)] if req.offset_topic == 1 else []
            values, messages = [], []
            for tid, mid in selected[:req.limit]:
                peer = tl.PeerChannel(9 if self.mode == 21 else req.peer.channel_id)
                values.append(tl.ForumTopic(tid, NOW + timedelta(seconds=tid), peer,
                    f"Literal <topic> 😀 · fixture {self.mode}", 0x123456, mid, 0, 0, 0, 0, 0, 0,
                    tl.PeerUser(17), tl.PeerNotifySettings(), pinned=tid == 50, short=self.mode == 19))
                messages.append(row(mid, peer, reply_to=tl.MessageReplyHeader(reply_to_msg_id=tid, forum_topic=True) if tid != 1 else None))
            return tl.messages.ForumTopics(500, values, messages, [], [], 1)
        if isinstance(req, functions.messages.GetChatsRequest):
            return tl.messages.Chats([tl.Chat(chat, "Basic group", tl.ChatPhotoEmpty(), 1, NOW, 1) for chat in req.id])
        if isinstance(req, functions.users.GetUsersRequest):
            return [tl.User(user.user_id, first_name="Forum bot" if user.user_id == 18 else "Sample",
                     bot=True if user.user_id == 18 else None, bot_info_version=1 if user.user_id == 18 else None,
                     bot_forum_view=True if user.user_id == 18 else None) for user in req.id]
        if isinstance(req, functions.messages.SearchRequest) and not isinstance(req.filter, tl.InputMessagesFilterPinned):
            assert req.add_offset == req.hash == req.max_id == req.min_id == 0
            assert req.from_id is None and req.saved_peer_id is None
            if self.mode == 14:
                raise OSError("synthetic-private-media-search-marker")
            if self.mode == 15:
                await asyncio.Future()
            attributes = {
                tl.InputMessagesFilterVideo: [tl.DocumentAttributeVideo(3, 40, 30)],
                tl.InputMessagesFilterMusic: [tl.DocumentAttributeAudio(3, title="Literal <music>")],
                tl.InputMessagesFilterVoice: [tl.DocumentAttributeAudio(3, voice=True)],
                tl.InputMessagesFilterDocument: [tl.DocumentAttributeFilename("../../remote.bin")],
                tl.InputMessagesFilterGif: [tl.DocumentAttributeAnimated()],
                tl.InputMessagesFilterRoundVideo: [tl.DocumentAttributeVideo(3, 40, 30, round_message=True)],
            }
            if isinstance(req.filter, tl.InputMessagesFilterPhotos):
                media = tl.MessageMediaPhoto(photo=photo())
            elif isinstance(req.filter, tl.InputMessagesFilterUrl):
                media = None
            else:
                assert type(req.filter) in attributes
                media = tl.MessageMediaDocument(document=document(*attributes[type(req.filter)]))
            peer = (tl.PeerUser(req.peer.user_id) if isinstance(req.peer, tl.InputPeerUser) else
                    tl.PeerChat(req.peer.chat_id) if isinstance(req.peer, tl.InputPeerChat) else tl.PeerChannel(req.peer.channel_id))
            if self.mode == 16:
                peer = tl.PeerUser(99)
            matches = [mid for mid in (90, 70, 40) if not req.offset_id or mid < req.offset_id][:req.limit]
            header = tl.MessageReplyHeader(reply_to_msg_id=req.top_msg_id, forum_topic=True) if req.top_msg_id else None
            values = [row(mid, peer, media=media, reply_to=header) for mid in matches]
            for value in values:
                value.message = f"Literal <search> 😀 · fixture {self.mode} · {req.q}"
                if isinstance(req.filter, tl.InputMessagesFilterUrl):
                    value.message = "Literal https://example.invalid/<link>"
                    value.entities = [tl.MessageEntityUrl(8, len(value.message) - 8)]
            return tl.messages.MessagesSlice(500, values, [], [], [], inexact=True)
        if isinstance(req, functions.messages.SearchRequest):
            assert isinstance(req.filter, tl.InputMessagesFilterPinned) and req.q == ""
            assert req.add_offset == req.hash == req.max_id == req.min_id == 0
            peer = (tl.PeerUser(req.peer.user_id) if isinstance(req.peer, tl.InputPeerUser) else
                    tl.PeerChat(req.peer.chat_id) if isinstance(req.peer, tl.InputPeerChat) else tl.PeerChannel(req.peer.channel_id))
            matches = [mid for mid in (90, 70, 40) if not req.offset_id or mid < req.offset_id][:req.limit]
            header = tl.MessageReplyHeader(reply_to_msg_id=req.top_msg_id, forum_topic=True) if req.top_msg_id else None
            return tl.messages.MessagesSlice(500, [row(mid, peer, pinned=True, reply_to=header) for mid in matches], [], [], [], inexact=True)
        if isinstance(req, functions.messages.GetUnreadReactionsRequest):
            assert (req.offset_id, req.add_offset, req.max_id, req.min_id) == (1, -req.limit, 0, 0) and req.saved_peer_id is None
            matches = self.unread_matches(req)
            peer = tl.PeerUser(req.peer.user_id) if isinstance(req.peer, tl.InputPeerUser) else tl.PeerChannel(req.peer.channel_id)
            rows = [row(mid, peer, reply_to=tl.MessageReplyHeader(reply_to_msg_id=int(key[1]), forum_topic=True) if key[1] else None)
                    for mid, key in reversed(matches[:req.limit])]
            return tl.messages.MessagesSlice(len(matches), rows, [], [], [])
        if isinstance(req, functions.messages.ReadReactionsRequest):
            assert req.saved_peer_id is None
            if self.mode == 8:
                raise OSError("synthetic-private-unread-error")
            if self.mode == 9:
                await asyncio.Future()  # A dispatched write with no outcome yet.
            for mid, key in self.unread_matches(req)[:2]:
                self.unread_reactions[key].remove(mid)
            return tl.messages.AffectedHistory(1, 1, len(self.unread_matches(req)))
        if isinstance(req, functions.messages.GetUnreadMentionsRequest):
            assert (req.offset_id, req.add_offset, req.max_id, req.min_id) == (1, -req.limit, 0, 0)
            matches = self.unread_matches(req, mentions=True)
            peer = tl.PeerChat(req.peer.chat_id) if isinstance(req.peer, tl.InputPeerChat) else tl.PeerChannel(req.peer.channel_id)
            rows = [row(mid, peer, out=False, mentioned=True, media_unread=True,
                        reply_to=tl.MessageReplyHeader(reply_to_msg_id=int(key[1]), forum_topic=True) if key[1] else None)
                    for mid, key in reversed(matches[:req.limit])]
            return tl.messages.MessagesSlice(len(matches), rows, [], [], [], inexact=True)
        if isinstance(req, functions.messages.ReadMentionsRequest):
            if self.mode == 11:
                raise OSError("synthetic-private-mention-error")
            if self.mode == 12:
                await asyncio.Future()
            for mid, key in self.unread_matches(req, mentions=True)[:2]:
                self.unread_mentions[key].remove(mid)
            return tl.messages.AffectedHistory(1, 1, len(self.unread_matches(req, mentions=True)))
        if isinstance(req, functions.help.GetAppConfigRequest):
            return tl.help.AppConfig(1, tl.JsonObject([tl.JsonObjectValue("reactions_user_max_default", tl.JsonNumber(1))]))
        if isinstance(req, functions.messages.GetAvailableReactionsRequest):
            def available(emoji, **flags):
                doc = tl.DocumentEmpty(1)
                return tl.AvailableReaction(emoji, "Fixture", doc, doc, doc, doc, doc, **flags)
            return tl.messages.AvailableReactions(1, [available("❤️"), available("👍"),
                                                       available("inactive", inactive=True), available("premium", premium=True)])
        if isinstance(req, functions.messages.SendReactionRequest):
            if any(isinstance(key, tl.ReactionEmoji) and key.emoticon == "explode-reaction" for key in req.reaction):
                raise OSError("synthetic-private-reaction-error")
            raw = self.messages[req.msg_id]
            raw.reactions = tl.MessageReactions([tl.ReactionCount(key, 1, chosen_order=index)
                                                for index, key in enumerate(req.reaction)], recent_reactions=[])
            return tl.Updates([tl.UpdateMessageReactions(raw.peer_id, raw.id, raw.reactions)], [], [], NOW, 1)
        if isinstance(req, functions.messages.GetMessagesReactionsRequest):
            return tl.Updates([tl.UpdateMessageReactions(self.messages[mid].peer_id, mid, self.messages[mid].reactions)
                               for mid in req.id], [], [], NOW, 1)
        if isinstance(req, functions.messages.GetMessageReactionsListRequest):
            if req.offset is None:
                return tl.messages.MessageReactionsList(2, [tl.MessagePeerReaction(tl.PeerUser(17), NOW, tl.ReactionEmoji("❤️"), unread=True)],
                         [], [USER], next_offset="fixture:next")
            assert req.offset == "fixture:next"
            return tl.messages.MessageReactionsList(2, [], [], [])
        if isinstance(req, functions.messages.SendMediaRequest) and isinstance(req.media, tl.InputMediaPoll):
            if req.media.poll.question.text == "explode-poll":
                raise OSError("synthetic-private-poll-error")
            mid = 200 + len(self.messages)
            poll = copy.deepcopy(req.media.poll)
            poll.id, poll.hash = 700 + mid, 900 + mid
            if poll.close_period is not None:
                poll.close_date, poll.close_period = NOW + timedelta(seconds=poll.close_period), None
            result = tl.PollResults(results=[tl.PollAnswerVoters(a.option, voters=0, recent_voters=[]) for a in poll.answers], total_voters=0)
            self.poll_solutions[poll.id] = (req.media.correct_answers, req.media.solution, req.media.solution_entities)
            peer = tl.PeerUser(req.peer.user_id) if isinstance(req.peer, tl.InputPeerUser) else tl.PeerChannel(req.peer.channel_id)
            header = tl.MessageReplyHeader(reply_to_msg_id=req.reply_to.reply_to_msg_id, reply_to_top_id=req.reply_to.top_msg_id,
                                           forum_topic=True) if req.reply_to else None
            item = row(mid, peer, out=True, media=tl.MessageMediaPoll(poll, result), reply_to=header, silent=req.silent)
            item.message = ""
            item.date = NOW
            self.messages[mid] = item
            return tl.Updates([tl.UpdateMessageID(mid, req.random_id), tl.UpdateNewMessage(item, 1, 1)], [], [], NOW, 1)
        if isinstance(req, functions.messages.SendVoteRequest):
            raw = self.messages[req.msg_id]
            poll = raw.media.poll
            correct, solution, entities = self.poll_solutions.get(poll.id, (None, None, None))
            raw.media.results = tl.PollResults(results=[tl.PollAnswerVoters(a.option,
                chosen=True if a.option in req.options else None, voters=int(a.option in req.options), recent_voters=[],
                correct=True if correct is not None and index in correct else None) for index, a in enumerate(poll.answers)],
                total_voters=int(bool(req.options)), solution=solution, solution_entities=entities)
            return tl.Updates([tl.UpdateMessagePoll(poll.id, raw.media.results, poll=poll, peer=raw.peer_id, msg_id=raw.id)], [], [], NOW, 1)
        if isinstance(req, functions.messages.GetPollResultsRequest):
            raw = self.messages[req.msg_id]
            return tl.Updates([tl.UpdateMessagePoll(raw.media.poll.id, raw.media.results, poll=raw.media.poll,
                                                  peer=raw.peer_id, msg_id=raw.id)], [], [], NOW, 1)
        if isinstance(req, functions.messages.EditMessageRequest) and isinstance(req.media, tl.InputMediaPoll):
            raw = self.messages[req.id]
            assert req.media.poll.id == raw.media.poll.id and req.media.poll.closed
            raw.media.poll = copy.deepcopy(req.media.poll)
            return tl.Updates([tl.UpdateMessagePoll(raw.media.poll.id, raw.media.results, poll=raw.media.poll,
                                                  peer=raw.peer_id, msg_id=raw.id)], [], [], NOW, 1)
        if isinstance(req, functions.messages.UploadMediaRequest):
            value = self.media_value(req.media)
            attachment = value.photo if isinstance(value, tl.MessageMediaPhoto) else value.document
            # Give each upload a distinct stable media ID.
            attachment.id = 500 + len(self.stored_media)
            self.stored_media[attachment.id] = value
            return value
        if isinstance(req, (functions.messages.SendMediaRequest, functions.messages.SendMultiMediaRequest)):
            inputs = req.multi_media if isinstance(req, functions.messages.SendMultiMediaRequest) else [req]
            updates = []
            for entry in inputs:
                mid = 200 + len(self.messages)
                value = self.media_value(entry.media)
                header = tl.MessageReplyHeader(reply_to_msg_id=req.reply_to.reply_to_msg_id,
                              reply_to_top_id=req.reply_to.top_msg_id, forum_topic=True) if req.reply_to else None
                peer = tl.PeerUser(req.peer.user_id) if isinstance(req.peer, tl.InputPeerUser) else tl.PeerChannel(req.peer.channel_id)
                item = row(mid, peer, out=True, media=value, entities=entry.entities, reply_to=header, silent=req.silent,
                           grouped_id=123 if len(inputs) > 1 else None)
                item.message = entry.message
                self.messages[mid] = item
                updates.extend([tl.UpdateMessageID(mid, entry.random_id), tl.UpdateNewMessage(item, 1, 1)])
            return tl.Updates(updates, [], [], NOW, 1)
        if isinstance(req, functions.messages.EditMessageRequest):
            item = self.messages[req.id]
            if item.message == req.message and item.entities == req.entities:
                raise errors.MessageNotModifiedError(None)
            item.message, item.entities, item.edit_date = req.message, req.entities, NOW
            return tl.Updates([tl.UpdateEditMessage(item, 1, 1)], [], [], NOW, 1)
        if isinstance(req, functions.messages.DeleteMessagesRequest):
            for mid in req.id:
                self.messages.pop(mid, None)
            return tl.messages.AffectedMessages(1, 1)
        if isinstance(req, functions.messages.ForwardMessagesRequest):
            updates = []
            for mid, random in zip(req.id, req.random_id):
                new_id = 20 + len(self.messages)
                item = row(new_id, tl.PeerUser(req.to_peer.user_id), out=True,
                           fwd_from=None if req.drop_author else tl.MessageFwdHeader(NOW, from_id=PEER))
                self.messages[new_id] = item
                updates.extend([tl.UpdateMessageID(new_id, random), tl.UpdateNewMessage(item, 1, 1)])
            return tl.Updates(updates, [], [], NOW, 1)
        if isinstance(req, functions.messages.UpdatePinnedMessageRequest):
            self.messages[req.id].pinned = not req.unpin
            return tl.Updates([], [], [], NOW, 1)
        if isinstance(req, functions.messages.UnpinAllMessagesRequest):
            return tl.messages.AffectedHistory(1, 1, 0)
        if isinstance(req, (functions.messages.ReadHistoryRequest, functions.channels.ReadHistoryRequest,
                            functions.messages.ReadDiscussionRequest, functions.messages.SetTypingRequest,
                            functions.messages.SaveDraftRequest)):
            assert self.mode != 250, "ghost activity reached the native client"
            return True
        assert isinstance(req, functions.messages.SendMessageRequest)
        if req.message == "wait":
            raise errors.FloodWaitError(None, capture=23)
        if req.message == "explode":
            raise OSError("synthetic-private-error")
        msg_id = self.sent.setdefault(req.random_id, 11 + len(self.sent))
        if req.reply_to is not None:
            peer = tl.PeerUser(req.peer.user_id) if isinstance(req.peer, tl.InputPeerUser) else tl.PeerChannel(req.peer.channel_id)
            header = tl.MessageReplyHeader(reply_to_msg_id=8 if req.message == "reply-wrong" else req.reply_to.reply_to_msg_id,
                reply_to_top_id=req.reply_to.top_msg_id, forum_topic=req.reply_to.top_msg_id is not None)
            self.messages[msg_id] = row(msg_id, peer, out=True, reply_to=header)
            self.messages[msg_id].message = req.message
        return tl.UpdateShortSentMessage(msg_id, 1, 1, NOW, out=True, entities=req.entities)
