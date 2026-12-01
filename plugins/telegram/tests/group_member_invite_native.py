"""Synthetic pinned TL data via production RPC result receive (no accounts)."""
import copy

from telethon import errors as tg, functions, types as tl

from group_metadata_native import codec, FULL
from group_permissions_native import PermissionsNative, receive
from stub import NOW, Stub

ADD = functions.messages.AddChatUserRequest
INVITE = functions.channels.InviteToChannelRequest
USER = functions.users.GetFullUserRequest
MEMBER = functions.channels.GetParticipantRequest
PENDING = functions.messages.GetChatInviteImportersRequest
CONTACTS = functions.contacts.GetContactsRequest
WRITES = (ADD, INVITE)


class MemberInviteNative(PermissionsNative):
    def __init__(self, kind="supergroup"):
        super().__init__(kind)
        self.user = tl.User(17, access_hash=77, first_name="Chosen", last_name="Contact", username="chosen", contact=True)
        self.user_full = tl.UserFull(17, tl.PeerSettings(), tl.PeerNotifySettings(), 0)
        self.role, self.pending_count, self.missing = "left", 0, None
        self.member_hook, self.user_hook, self.pending_hook = None, None, None
        self.absence_error = False
        self.entity.has_link = False
        self.return_ack_chats = True

    async def resolve(self, peer):
        if type(peer) is tl.PeerUser and peer.user_id == 17:
            return tl.InputPeerUser(17, self.user.access_hash)
        return await super().resolve(peer)

    def participant(self):
        return {"left": lambda: tl.ChannelParticipantLeft(tl.PeerUser(17)),
            "ordinary": lambda: tl.ChannelParticipant(17, NOW),
            "admin": lambda: tl.ChannelParticipantAdmin(17, 100, NOW, tl.ChatAdminRights(invite_users=True)),
            "restricted": lambda: tl.ChannelParticipantBanned(tl.PeerUser(17), 100, NOW, tl.ChatBannedRights(NOW)),
            "banned": lambda: tl.ChannelParticipantBanned(tl.PeerUser(17), 100, NOW, tl.ChatBannedRights(NOW, view_messages=True), left=True)}[self.role]()

    def join_event(self):
        # Telethon patches MessageService with custom.Message.__init__, whose
        # fourth positional argument is message, not the generated TL action.
        message = tl.MessageService(id=33, peer_id=self.marked, date=NOW,
            action=tl.MessageActionChatAddUser([17]), from_id=tl.PeerUser(100), out=True)
        cls = tl.UpdateNewMessage if self.kind == "basicGroup" else tl.UpdateNewChannelMessage
        return cls(message, 1, 1)

    async def __call__(self, original):
        if type(original) not in (*WRITES, USER, MEMBER, PENDING, CONTACTS):
            return await super().__call__(original)
        request = codec(original)
        self.calls.append(request)
        if self.request_hook is not None:
            await self.request_hook(request)
        if type(request) is USER:
            assert request.id == tl.InputUser(17, self.user.access_hash)
            result = await receive(bytes(tl.users.UserFull(copy.deepcopy(self.user_full), [], [copy.deepcopy(self.user)])), original)
            return await self.user_hook(result) if self.user_hook else result
        if type(request) is MEMBER:
            assert request.channel == tl.InputChannel(8, 1) and request.participant == tl.InputPeerUser(17, self.user.access_hash)
            if self.absence_error and self.role == "left":
                raise tg.UserNotParticipantError(original)
            result = await receive(bytes(tl.channels.ChannelParticipant(self.participant(), [], [copy.deepcopy(self.user)])), original)
            return await self.member_hook(result) if self.member_hook else result
        if type(request) is PENDING:
            assert request.requested is True and request.peer == self.peer and request.offset_date.timestamp() == 0
            assert type(request.offset_user) is tl.InputUserEmpty and request.limit == 1
            assert request.link is None and request.q is None and request.subscription_expired is False
            result = await receive(bytes(tl.messages.ChatInviteImporters(self.pending_count, [], [])), original)
            return await self.pending_hook(result) if self.pending_hook else result
        if type(request) is CONTACTS:
            return codec(tl.contacts.Contacts([tl.Contact(17, False)], 1, [copy.deepcopy(self.user)]))
        if self.reject is not None:
            raise self.reject(original) if isinstance(self.reject, type) else self.reject
        if self.kind == "basicGroup":
            assert type(request) is ADD and request.chat_id == 8 and request.user_id == tl.InputUser(17, 77) and request.fwd_limit == 0
        else:
            assert type(request) is INVITE and request.channel == tl.InputChannel(8, 1) and request.users == [tl.InputUser(17, 77)]
        missing = [] if self.missing is None else [tl.MissingInvitee(17, **self.missing)]
        if not missing:
            self.role = "ordinary"
            if self.kind == "basicGroup":
                self.full.participants.participants = [tl.ChatParticipant(17, 100, NOW)]
        updates = [] if missing else [self.join_event()]
        ack = tl.messages.InvitedUsers(tl.Updates(updates=updates, users=[copy.deepcopy(self.user)],
            chats=[], date=NOW, seq=1), missing)
        # Constructed fixture envelopes cross the genuine result receive task,
        # preserving existing default-rights evidence on optional ACK rows.
        if self.return_ack_chats:
            ack.updates.chats = [copy.deepcopy(self.entity)]
        ack = await receive(bytes(ack), original)
        if self.after_write: self.after_write(self)
        return self.reply_hook(ack) if self.reply_hook else ack


class GroupMemberInviteStub(Stub):
    def __init__(self, *args):
        super().__init__(*args)
        self.member_invite = MemberInviteNative("basicGroup" if self.mode == 261 else "supergroup")
        if self.mode == 262: self.member_invite.missing = {"premium_would_allow_invite": True, "premium_required_for_pm": True}

    async def get_input_entity(self, peer):
        if peer in (self.member_invite.marked, tl.PeerUser(17)):
            return await self.member_invite.resolve(peer)
        return await super().get_input_entity(peer)

    async def get_me(self, input_peer=False):
        if input_peer: return await super().get_me(input_peer=input_peer)
        return await self.member_invite.me()

    async def __call__(self, request):
        if type(request) in (*WRITES, *FULL, USER, MEMBER, PENDING):
            return await self.member_invite(request)
        return await super().__call__(request)
