"""Synthetic join-request RPC bodies through the pinned production receiver."""
import copy
import struct
from datetime import timedelta

from telethon import functions, types as tl

from group_member_admin_native import MemberAdminNative
from group_metadata_native import codec
from group_permissions_native import receive
from stub import NOW, Stub

IMPORTERS = functions.messages.GetChatInviteImportersRequest
EXPORT = functions.messages.GetExportedChatInviteRequest
HIDE = functions.messages.HideChatJoinRequestRequest
LINK = "https://t.me/+SyntheticRequestGate"


def importer(uid=17, *, pending=True, date=NOW, about="Literal <bio>\nhttps://example.invalid/ignore", approved_by=None):
    return tl.ChatInviteImporter(user_id=uid, date=date, requested=pending, via_chatlist=False,
        about=about, approved_by=approved_by)


class JoinRequestsNative(MemberAdminNative):
    def __init__(self, kind="supergroup"):
        super().__init__(kind)
        self.role = "left"
        self.entity.join_request = True
        self.full.requests_pending, self.full.recent_requesters = 1, [17]
        self.full.exported_invite = tl.ChatInviteExported(link=LINK, admin_id=100, date=NOW,
            permanent=True, request_needed=True, revoked=False, title="Original gate")
        self.pending, self.link_pending, self.joined = [importer()], [importer()], []
        self.extra_users = {}
        self.page_size = 32
        self.import_hook, self.export_hook = None, None
        self.answers, self.export_reads = 0, 0
        self.empty_ack, self.combined, self.target_event = True, False, False
        self.raw_hide = []

    async def __call__(self, original):
        if type(original) not in (IMPORTERS, EXPORT, HIDE):
            return await super().__call__(original)
        request = codec(original)
        self.calls.append(request)
        if self.request_hook:
            await self.request_hook(request)
        assert request.peer == self.peer
        if type(request) is IMPORTERS:
            assert request.q is None and request.subscription_expired is False
            pending = request.requested is True
            assert request.link in (None, LINK)
            rows = self.pending if request.link is None else self.link_pending if pending else self.joined
            start = 0
            if type(request.offset_user) is not tl.InputUserEmpty:
                positions = [index for index, row in enumerate(rows)
                    if row.user_id == request.offset_user.user_id and row.date == request.offset_date]
                assert len(positions) == 1, "continuation uses the real date AND original InputUser"
                anchor = rows[positions[0]]
                native = self.user if anchor.user_id == 17 else self.extra_users[anchor.user_id]
                assert request.offset_user == tl.InputUser(anchor.user_id, native.access_hash)
                start = positions[0] + 1
            else:
                assert request.offset_date.timestamp() == 0
            chunk = rows[start:start + min(request.limit, self.page_size)]
            users = [copy.deepcopy(self.user if row.user_id == 17 else self.extra_users[row.user_id]) for row in chunk]
            result = await receive(bytes(tl.messages.ChatInviteImporters(count=len(rows), importers=copy.deepcopy(chunk), users=users)), original)
            return await self.import_hook(result, request) if self.import_hook else result
        if type(request) is EXPORT:
            self.export_reads += 1
            assert request.link == LINK
            result = await receive(bytes(tl.messages.ExportedChatInvite(invite=copy.deepcopy(self.full.exported_invite), users=[])), original)
            return await self.export_hook(result) if self.export_hook else result
        assert request.user_id == tl.InputUser(17, 77)
        self.raw_hide.append(bytes(original))
        flags = struct.unpack_from("<I", self.raw_hide[-1], 4)[0]
        assert flags in (0, 1) and original.approved is (True if flags else None)
        if self.reject is not None:
            raise self.reject(original) if isinstance(self.reject, type) else self.reject
        previous = self.participant()
        self.answers += 1
        self.pending = [row for row in self.pending if row.user_id != 17]
        self.link_pending = [row for row in self.link_pending if row.user_id != 17]
        if request.approved:
            self.role, self.participant_date = "member", NOW + timedelta(seconds=13)
            self.joined.append(importer(pending=False, date=NOW + timedelta(seconds=7), about=None, approved_by=100))
        updates = []
        if self.target_event:
            updates.append(tl.UpdateChannelParticipant(channel_id=8, date=NOW, actor_id=100, user_id=17, qts=1,
                prev_participant=previous, new_participant=self.participant(), via_chatlist=False))
        envelope = tl.UpdatesCombined(updates=updates, users=[], chats=[], date=NOW, seq_start=1, seq=1) if self.combined else tl.Updates(updates=updates, users=[], chats=[], date=NOW, seq=1)
        reply = await receive(bytes(envelope), original)
        if self.after_write:
            self.after_write(self)
        return self.reply_hook(reply) if self.reply_hook else reply

    def fill(self, count):
        self.pending, self.link_pending, self.extra_users = [], [], {}
        uid = 17
        for index in range(count):
            # The authenticated actor cannot also be a synthetic ordinary requester.
            if uid == self.owner:
                uid += 1
            if uid != 17:
                self.extra_users[uid] = tl.User(uid, access_hash=1000 + uid, first_name=f"Person {index}")
            row = importer(uid, date=NOW - timedelta(seconds=index))
            self.pending.append(row)
            self.link_pending.append(copy.deepcopy(row))
            uid += 1


class JoinRequestsStub(Stub):
    def __init__(self, *args):
        super().__init__(*args)
        self.join_requests = JoinRequestsNative()

    async def get_input_entity(self, peer):
        if peer in (self.join_requests.marked, tl.PeerUser(17)):
            return await self.join_requests.resolve(peer)
        return await super().get_input_entity(peer)

    async def get_me(self, input_peer=False):
        return await super().get_me(input_peer=True) if input_peer else await self.join_requests.me()

    async def __call__(self, request):
        from group_member_admin_native import USER, MEMBER
        from group_metadata_native import FULL
        if type(request) in (*FULL, USER, MEMBER, IMPORTERS, EXPORT, HIDE):
            return await self.join_requests(request)
        return await super().__call__(request)
