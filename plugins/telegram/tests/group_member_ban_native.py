"""Synthetic pair reads and mutation replies through pinned RPC receive decoding."""
import copy
import struct

from telethon import errors as tg, functions, types as tl

from group_metadata_native import codec, FULL
from group_permissions_native import PermissionsNative, receive, rights
from stub import NOW, Stub
from telegram_plugin import permissions_wire

EDIT = functions.channels.EditBannedRequest
USER = functions.users.GetFullUserRequest
MEMBER = functions.channels.GetParticipantRequest


def replace_rights(body, index, mask, until=0):
    marker = struct.pack("<I", 0x9f120418)
    positions, start = [], 0
    while (start := body.find(marker, start)) >= 0:
        positions.append(start); start += 4
    position = positions[index]
    return body[:position] + struct.pack("<IIi", 0x9f120418, mask, until) + body[position + 12:]


class MemberBanNative(PermissionsNative):
    def __init__(self, kind="supergroup"):
        super().__init__(kind)
        if kind == "forum":
            self.entity.megagroup, self.entity.forum = True, True
        self.user = tl.User(17, access_hash=77, first_name="Chosen", last_name="Member", username="chosen", contact=False)
        self.user_full = tl.UserFull(17, tl.PeerSettings(), tl.PeerNotifySettings(), 0)
        self.role, self.target_mask, self.target_until = "member", 1, 0
        self.participant_date, self.kicker, self.rank, self.subscription = NOW, 99, None, None
        self.self_kind = "creator"
        self.self_rights = tl.ChatAdminRights(ban_users=True)
        self.member_hook, self.user_hook = None, None
        self.target_reads, self.self_reads = 0, 0
        self.absence_error = False
        self.include_service = False
        self.return_ack_chats = True
        self.ack_mask, self.ack_until, self.prev_mask = None, 0, None

    async def resolve(self, peer):
        if type(peer) is tl.PeerUser and peer.user_id == 17:
            return tl.InputPeerUser(17, self.user.access_hash)
        return await super().resolve(peer)

    def participant(self):
        if self.role == "member":
            return tl.ChannelParticipant(user_id=17, date=self.participant_date, subscription_until_date=self.subscription, rank=self.rank)
        if self.role == "banned":
            return tl.ChannelParticipantBanned(peer=tl.PeerUser(17), kicked_by=self.kicker,
                date=self.participant_date, banned_rights=rights(self.target_mask, self.target_until), left=True, rank=self.rank)
        if self.role == "restricted":
            return tl.ChannelParticipantBanned(peer=tl.PeerUser(17), kicked_by=self.kicker,
                date=self.participant_date, banned_rights=rights(2, 0), left=False)
        if self.role == "admin":
            return tl.ChannelParticipantAdmin(user_id=17, promoted_by=100, date=NOW, admin_rights=self.self_rights)
        return tl.ChannelParticipantLeft(peer=tl.PeerUser(17))

    def own(self):
        if self.self_kind == "creator":
            return tl.ChannelParticipantCreator(user_id=100, admin_rights=self.self_rights)
        if self.self_kind == "admin":
            return tl.ChannelParticipantAdmin(user_id=100, promoted_by=99, date=NOW, admin_rights=self.self_rights,
                is_self=True, inviter_id=99, can_edit=False)
        return tl.ChannelParticipant(user_id=100, date=NOW)

    async def __call__(self, original):
        if type(original) not in (EDIT, USER, MEMBER):
            return await super().__call__(original)
        request = codec(original)
        self.calls.append(request)
        if self.request_hook:
            await self.request_hook(request)
        if type(request) is USER:
            assert request.id == tl.InputUser(17, self.user.access_hash)
            result = await receive(bytes(tl.users.UserFull(full_user=copy.deepcopy(self.user_full), chats=[], users=[copy.deepcopy(self.user)])), original)
            return await self.user_hook(result) if self.user_hook else result
        if type(request) is MEMBER:
            assert request.channel == tl.InputChannel(8, 1)
            own = request.participant == tl.InputPeerUser(100, self.owner_hash)
            assert own or request.participant == tl.InputPeerUser(17, self.user.access_hash)
            if own: self.self_reads += 1
            else: self.target_reads += 1
            if not own and self.absence_error and self.role == "left":
                raise tg.UserNotParticipantError(original)
            row = self.own() if own else self.participant()
            users = [await self.me()] if own else [copy.deepcopy(self.user)]
            body = bytes(tl.channels.ChannelParticipant(participant=row, chats=[], users=users))
            if not own and self.role == "banned":
                body = replace_rights(body, 0, self.target_mask, self.target_until)
            result = await receive(body, original)
            return await self.member_hook(result, own) if self.member_hook else result
        assert request.channel == tl.InputChannel(8, 1) and request.participant == tl.InputPeerUser(17, 77)
        mask = sum(1 << bit for key, bit in permissions_wire.FIELDS.items() if getattr(request.banned_rights, key))
        assert mask in (0, 1) and request.banned_rights.until_date.timestamp() == 0
        if self.reject is not None:
            raise self.reject(original) if isinstance(self.reject, type) else self.reject
        previous = self.participant()
        banned = bool(mask)
        self.role, self.target_mask, self.target_until, self.kicker = ("banned" if banned else "left"), 1, 0, 100
        transition = tl.UpdateChannelParticipant(channel_id=8, date=NOW, actor_id=100, user_id=17, qts=1,
            prev_participant=previous, new_participant=self.participant())
        updates = [transition]
        if self.include_service:
            message = tl.MessageService(id=33, peer_id=tl.PeerChannel(8), date=NOW,
                action=tl.MessageActionChatDeleteUser(user_id=17), from_id=tl.PeerUser(100), out=True)
            updates.append(tl.UpdateNewChannelMessage(message=message, pts=1, pts_count=1))
        body = bytes(tl.Updates(updates=updates, users=[copy.deepcopy(self.user), await self.me()],
            chats=[copy.deepcopy(self.entity)] if self.return_ack_chats else [], date=NOW, seq=1))
        if self.prev_mask is not None:
            body = replace_rights(body, 0, self.prev_mask, 0)
        if self.ack_mask is not None:
            body = replace_rights(body, 0, self.ack_mask, self.ack_until)
        reply = await receive(body, original)
        if self.after_write: self.after_write(self)
        return self.reply_hook(reply) if self.reply_hook else reply


class GroupMemberBanStub(Stub):
    def __init__(self, *args):
        super().__init__(*args)
        self.member_ban = MemberBanNative()
        if self.mode == 272:
            self.member_ban.role = "banned"

    async def get_input_entity(self, peer):
        if peer in (self.member_ban.marked, tl.PeerUser(17)):
            return await self.member_ban.resolve(peer)
        return await super().get_input_entity(peer)

    async def get_me(self, input_peer=False):
        if input_peer: return await super().get_me(input_peer=input_peer)
        return await self.member_ban.me()

    async def __call__(self, request):
        if type(request) in (*FULL, USER, MEMBER, EDIT):
            return await self.member_ban(request)
        return await super().__call__(request)
