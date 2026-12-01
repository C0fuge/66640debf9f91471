"""Synthetic administrator RPC bodies through the production receive decoder."""
import copy
import struct
from datetime import timedelta

from telethon import errors as tg, functions, types as tl

from group_member_ban_native import MemberBanNative, USER, MEMBER
from group_metadata_native import codec, FULL
from group_permissions_native import receive
from stub import NOW, Stub
from telegram_plugin import permissions_wire as wire

EDIT = functions.channels.EditAdminRequest
BASE = 1 << wire.ADMIN_FIELDS["other"]


def admin_rights(mask=BASE):
    return tl.ChatAdminRights(**{key: bool(mask & (1 << bit)) for key, bit in wire.ADMIN_FIELDS.items()})


def replace_admin(body, index, mask):
    marker = struct.pack("<I", 0x5fb224d5)
    positions, start = [], 0
    while (start := body.find(marker, start)) >= 0:
        positions.append(start)
        start += 4
    position = positions[index]
    return body[:position] + struct.pack("<II", 0x5fb224d5, mask) + body[position + 8:]


class MemberAdminNative(MemberBanNative):
    def __init__(self, kind="supergroup"):
        super().__init__(kind)
        self.full.requests_pending, self.full.recent_requesters = 0, []
        self.target_mask = BASE | (1 << wire.ADMIN_FIELDS["change_info"])
        self.self_rights = admin_rights(wire.ADMIN_MASK)
        self.editable, self.target_self, self.inviter, self.promoter = True, False, None, 99
        self.transition_date = NOW + timedelta(seconds=7)
        self.target_raw_mask, self.self_raw_mask, self.group_raw_mask = None, None, None
        self.ack_prev_mask, self.ack_new_mask = None, None
        self.raw_requests = []

    def participant(self):
        if self.role == "admin":
            return tl.ChannelParticipantAdmin(user_id=17, promoted_by=self.promoter, date=self.participant_date,
                admin_rights=admin_rights(self.target_mask), can_edit=self.editable, is_self=self.target_self,
                inviter_id=self.inviter, rank=self.rank)
        if self.role == "creator":
            return tl.ChannelParticipantCreator(user_id=17, admin_rights=admin_rights(self.target_mask), rank=self.rank)
        if self.role == "self":
            return tl.ChannelParticipantSelf(user_id=17, inviter_id=99, date=NOW, via_request=False)
        return super().participant()

    async def __call__(self, original):
        if type(original) not in (*FULL, USER, MEMBER, EDIT):
            return await super().__call__(original)
        request = codec(original)
        self.calls.append(request)
        if self.request_hook:
            await self.request_hook(request)
        if type(request) in FULL:
            self.full_calls += 1
            body = bytes(tl.messages.ChatFull(copy.deepcopy(self.full), [copy.deepcopy(self.entity)], []))
            if self.group_raw_mask is not None:
                body = replace_admin(body, 0, self.group_raw_mask)
            result = await receive(body, original)
            return await self.full_hook(result) if self.full_hook else result
        if type(request) is USER:
            assert request.id == tl.InputUser(17, self.user.access_hash)
            result = await receive(bytes(tl.users.UserFull(full_user=copy.deepcopy(self.user_full), chats=[],
                users=[copy.deepcopy(self.user)])), original)
            return await self.user_hook(result) if self.user_hook else result
        if type(request) is MEMBER:
            assert request.channel == tl.InputChannel(8, self.peer.access_hash)
            own = request.participant == tl.InputPeerUser(100, self.owner_hash)
            assert own or request.participant == tl.InputPeerUser(17, self.user.access_hash)
            if own:
                self.self_reads += 1
            else:
                self.target_reads += 1
            if not own and self.absence_error and self.role == "left":
                raise tg.UserNotParticipantError(original)
            row = self.own() if own else self.participant()
            body = bytes(tl.channels.ChannelParticipant(participant=row, chats=[],
                users=[await self.me()] if own else [copy.deepcopy(self.user)]))
            mask = self.self_raw_mask if own else self.target_raw_mask
            if mask is not None:
                body = replace_admin(body, 0, mask)
            result = await receive(body, original)
            return await self.member_hook(result, own) if self.member_hook else result
        assert request.channel == tl.InputChannel(8, 1) and request.user_id == tl.InputUser(17, 77)
        self.raw_requests.append(bytes(original))
        assert struct.unpack_from("<I", bytes(original), 4)[0] == 0 and request.rank is None
        if self.reject is not None:
            raise self.reject(original) if isinstance(self.reject, type) else self.reject
        previous, old_role = self.participant(), self.role
        mask = sum(1 << bit for key, bit in wire.ADMIN_FIELDS.items() if getattr(request.admin_rights, key))
        self.role, self.target_mask = ("admin" if mask else "member"), mask
        if old_role != self.role:
            self.participant_date = self.transition_date
        if old_role == "member":
            self.promoter = 100
        event = tl.UpdateChannelParticipant(channel_id=8, date=NOW, actor_id=100, user_id=17, qts=1,
            prev_participant=previous, new_participant=self.participant())
        body = bytes(tl.Updates(updates=[event], users=[copy.deepcopy(self.user), await self.me()],
            chats=[copy.deepcopy(self.entity)], date=NOW, seq=1))
        if self.ack_prev_mask is not None:
            body = replace_admin(body, 0, self.ack_prev_mask)
        if self.ack_new_mask is not None:
            body = replace_admin(body, int(old_role == "admin"), self.ack_new_mask)
        reply = await receive(body, original)
        if self.after_write:
            self.after_write(self)
        return self.reply_hook(reply) if self.reply_hook else reply


class GroupMemberAdminStub(Stub):
    def __init__(self, *args):
        super().__init__(*args)
        self.member_admin = MemberAdminNative()
        if self.mode in (282, 283):
            self.member_admin.role = "admin"

    async def get_input_entity(self, peer):
        if peer in (self.member_admin.marked, tl.PeerUser(17)):
            return await self.member_admin.resolve(peer)
        return await super().get_input_entity(peer)

    async def get_me(self, input_peer=False):
        if input_peer:
            return await super().get_me(input_peer=input_peer)
        return await self.member_admin.me()

    async def __call__(self, request):
        if type(request) in (*FULL, USER, MEMBER, EDIT):
            return await self.member_admin(request)
        return await super().__call__(request)
