"""Actual pinned TL codecs with synthetic one-attempt transport only."""
from telethon import errors as tg, functions, types as tl, utils
from telethon.extensions import BinaryReader

from sticker_stub import StickerStub, sticker
from stub import NOW


def codec(value):
    return BinaryReader(bytes(value)).tgread_object()


class Native:
    def __init__(self, kind="dm"):
        self.kind, self.me, self.calls, self.reads = kind, 100, [], []
        self.hook, self.error, self.short, self.with_full = None, None, False, True
        self.result, self.reply_defect, self.sender = None, None, "self"
        self.creator, self.rights = False, tl.ChatAdminRights(post_messages=True)

    async def get_me(self, **kwargs):
        assert kwargs == {}
        return codec(tl.User(self.me, is_self=True, access_hash=777))

    async def entity(self, peer):
        if self.kind == "saved": return tl.InputPeerSelf()
        if isinstance(peer, tl.PeerUser): return codec(tl.InputPeerUser(peer.user_id, 999))
        if isinstance(peer, tl.PeerChat): return codec(tl.InputPeerChat(peer.chat_id))
        return codec(tl.InputPeerChannel(peer.channel_id, 888))

    def peer(self):
        return tl.PeerUser(100 if self.kind == "saved" else 17) if self.kind in ("dm", "saved") else tl.PeerChat(8) if self.kind == "group" else tl.PeerChannel(8)

    def header(self, reply=None):
        if self.kind == "forum": return tl.MessageReplyHeader(reply_to_msg_id=reply or 11, reply_to_top_id=11, forum_topic=True)
        return tl.MessageReplyHeader(reply_to_msg_id=reply) if reply is not None else None

    async def get_messages(self, peer, *, ids):
        self.reads.append((codec(peer), ids))
        if ids == 7:
            raw = tl.Message(id=7, peer_id=self.peer(), date=NOW, message="Original reply", reply_to=self.header())
            if self.reply_defect == "service": return tl.MessageService(id=7, peer_id=self.peer(), date=NOW, action=tl.MessageActionEmpty())
            if self.reply_defect == "ttl": raw.ttl_period = 2
            if self.reply_defect == "ttl-bool": raw.ttl_period = True
            if self.reply_defect == "media-ttl": raw.media = tl.MessageMediaDocument(document=sticker(), ttl_seconds=2)
            if self.reply_defect == "foreign": raw.peer_id = tl.PeerUser(18)
            return raw
        if self.reply_defect == "readback-error": raise tg.FloodWaitError(None, capture=2)
        return codec(self.result) if self.result is not None else tl.MessageEmpty(ids)

    async def __call__(self, request):
        request = codec(request)
        self.calls.append(request)
        if isinstance(request, functions.channels.GetChannelsRequest):
            channel = tl.Channel(8, "Observed", tl.ChatPhotoEmpty(), NOW, broadcast=self.kind == "broadcast",
                megagroup=self.kind != "broadcast", forum=self.kind == "forum", access_hash=888,
                creator=self.creator, admin_rights=self.rights)
            value = codec(tl.messages.Chats([channel]))
        elif isinstance(request, functions.messages.GetForumTopicsByIDRequest):
            topic = tl.ForumTopic(11, NOW, tl.PeerChannel(8), "Observed topic", 0x6fb9f0, 0, 0, 0, 0, 0, 0, 0, tl.PeerUser(100), tl.PeerNotifySettings())
            value = codec(tl.messages.ForumTopics(1, [topic], [], [], [], 0))
        else:
            assert type(request) is functions.messages.SendMediaRequest
            assert type(request.media) is tl.InputMediaDocument and type(request.media.id) is tl.InputDocument
            assert (request.media.id.id, request.media.id.access_hash, request.media.id.file_reference) == (80, 81, b"synthetic-sticker-reference")
            # flags.N?true decodes as bool(False), not the constructor's None.
            assert request.message == "" and request.clear_draft is False and request.send_as is None and request.allow_paid_stars is None
            if self.error is not None: raise self.error
            sender = None if self.sender == "absent" else self.peer() if self.sender == "channel" else tl.PeerUser(100)
            reply = request.reply_to.reply_to_msg_id if request.reply_to is not None else None
            self.result = tl.Message(id=50, peer_id=self.peer(), date=NOW, message="", out=True,
                from_id=sender, post=self.kind == "broadcast", media=tl.MessageMediaDocument(document=sticker()), reply_to=self.header(reply))
            value = codec(tl.UpdateShortSentMessage(50, 1, 1, NOW, out=True)) if self.short else codec(tl.Updates(
                [tl.UpdateMessageID(50, request.random_id)] + ([tl.UpdateNewChannelMessage(self.result, 1, 1)] if self.kind in ("mega", "forum", "broadcast") else [tl.UpdateNewMessage(self.result, 1, 1)]) if self.with_full else [tl.UpdateMessageID(50, request.random_id)], [], [], NOW, 1))
        return await self.hook(request, value) if self.hook is not None else value


class SendStub(StickerStub):
    def __init__(self, *args):
        super().__init__(*args)
        self.native = Native()
        self.native.short = self.mode == 111
        if self.mode == 112: self.native.error = tg.StickerIdInvalidError(None)
        if self.mode == 113: self.native.error = ConnectionError("private-send-error")
        if self.mode == 114:
            error = tg.StickerIdInvalidError(None)
            error.data = {"outcome": "unknown"}
            self.native.error = error
        if self.mode == 115:
            self.native.short = True
            self.native.reply_defect = "readback-error"

    async def get_input_entity(self, peer):
        return await self.native.entity(peer)

    async def get_messages(self, peer, *, ids):
        return await self.native.get_messages(peer, ids=ids)

    async def __call__(self, request):
        if isinstance(request, (functions.messages.SendMediaRequest, functions.channels.GetChannelsRequest, functions.messages.GetForumTopicsByIDRequest)):
            return await self.native(request)
        return await super().__call__(request)
