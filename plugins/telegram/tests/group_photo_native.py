"""Synthetic photo bodies through pinned RPC receive and serialization paths."""
import copy

from telethon import functions, types as tl

from group_member_admin_native import MemberAdminNative
from group_metadata_native import FULL, READ, NOTIFY, codec
from group_permissions_native import receive
from group_member_ban_native import MEMBER
from stub import NOW, Stub

EDIT = functions.channels.EditPhotoRequest


def sizes():
    return [tl.PhotoSizeEmpty("e"), tl.PhotoSize("m", 320, 240, 0),
        tl.PhotoCachedSize("c", 20, 10, b"cached"), tl.PhotoStrippedSize("i", b"stripped"),
        tl.PhotoPathSize("j", b"path"), tl.PhotoSizeProgressive("x", 800, 600, [0, 100, 1000])]


class PhotoNative(MemberAdminNative):
    def __init__(self, kind="supergroup"):
        super().__init__(kind)
        self.entity.join_request = True
        self.full.requests_pending, self.full.recent_requesters = 2, [17, 18]
        self.entity.photo = tl.ChatPhoto(91, 4, stripped_thumb=b"")
        self.full.chat_photo = tl.Photo(91, -900, b"original-reference", NOW, sizes(), 4, has_stickers=True)
        self.raw_photos, self.removals = [], 0
        self.combined, self.include_channel, self.include_service = False, False, False
        self.self_rank = None

    def own(self):
        row = super().own()
        row.rank = self.self_rank
        return row

    async def __call__(self, original):
        if type(original) is not EDIT:
            return await super().__call__(original)
        request = codec(original)
        self.calls.append(request)
        if self.request_hook:
            await self.request_hook(request)
        assert request.channel == tl.InputChannel(8, 1)
        assert type(request.photo) is tl.InputChatPhotoEmpty and not vars(request.photo)
        self.raw_photos.append(bytes(original))
        if self.reject is not None:
            raise self.reject(original) if isinstance(self.reject, type) else self.reject
        self.removals += 1
        self.entity.photo, self.full.chat_photo = tl.ChatPhotoEmpty(), tl.PhotoEmpty(-42)
        updates = []
        if self.include_service:
            updates.append(tl.UpdateNewChannelMessage(message=tl.MessageService(id=33, peer_id=tl.PeerChannel(8),
                date=NOW, action=tl.MessageActionChatDeletePhoto(), from_id=tl.PeerUser(100), out=True), pts=1, pts_count=1))
        chats = [copy.deepcopy(self.entity)] if self.include_channel else []
        reply = (tl.UpdatesCombined(updates, [], chats, NOW, 1, 1) if self.combined else tl.Updates(updates, [], chats, NOW, 1))
        result = await receive(bytes(reply), original)
        if self.after_write:
            self.after_write(self)
        return self.reply_hook(result) if self.reply_hook else result


class GroupPhotoStub(Stub):
    def __init__(self, *args):
        super().__init__(*args)
        self.photo = PhotoNative()

    async def get_input_entity(self, peer):
        if peer == self.photo.marked:
            return await self.photo.resolve(peer)
        return await super().get_input_entity(peer)

    async def get_me(self, input_peer=False):
        return await super().get_me(input_peer=True) if input_peer else await self.photo.me()

    async def __call__(self, request):
        if type(request) in (*FULL, READ, NOTIFY, MEMBER, EDIT):
            return await self.photo(request)
        return await super().__call__(request)
