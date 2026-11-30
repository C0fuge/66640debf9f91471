"""Synthetic native transport using the actual pinned TL codecs, never a socket."""
import copy
from datetime import UTC, datetime
from telethon import functions, types as tl
from telethon.extensions import BinaryReader

NOW = datetime(2025, 1, 1, tzinfo=UTC)


class Native:
    def __init__(self, *, forum=False):
        self.forum, self.calls, self.hook, self.complete = forum, [], None, False
        self.command_rows = [tl.BotCommand("start", "Literal <description> 😀"), tl.BotCommand("help", "")]
        self.commands_absent, self.bot_present = False, True
        self.me = 100

    def bot(self):
        return tl.User(17, access_hash=1700, first_name="Observed bot", bot=True, bot_info_version=1)

    def bot_info(self):
        return tl.BotInfo(user_id=17, commands=copy.deepcopy(self.command_rows) if not self.commands_absent else None)

    def channel(self, cid):
        return tl.Channel(cid, "Broadcast" if cid == 9 else "Group", tl.ChatPhotoEmpty(), NOW,
            broadcast=cid == 9, megagroup=cid == 8, forum=self.forum and cid == 8, access_hash=cid * 100)

    def basic(self):
        return tl.Chat(7, "Basic", tl.ChatPhotoEmpty(), 2, NOW, 1)

    def full(self, cid):
        infos = [self.bot_info()] if self.bot_present else []
        if cid == 7:
            full = tl.ChatFull(7, "Literal group", tl.ChatParticipantsForbidden(7), tl.PeerNotifySettings(), bot_info=infos)
            return tl.messages.ChatFull(full, [self.basic()], [self.bot()])
        full = tl.ChannelFull(cid, "Literal channel", 0, 0, 0, tl.PhotoEmpty(1), tl.PeerNotifySettings(), infos, 1,
            linked_chat_id=8 if cid == 9 else None)
        return tl.messages.ChatFull(full, [self.channel(cid)], [self.bot()])

    def root(self, broadcast=False):
        if self.forum:
            return tl.MessageService(id=50, peer_id=tl.PeerChannel(8), date=NOW,
                action=tl.MessageActionTopicCreate("Literal topic", 0x6FB9F0))
        return tl.Message(50, tl.PeerChannel(8), NOW, "Observed root",
            from_id=tl.PeerChannel(9) if broadcast else tl.PeerUser(100),
            fwd_from=tl.MessageFwdHeader(NOW, from_id=tl.PeerChannel(9), channel_post=30) if broadcast else None)

    def source(self):
        return tl.Message(30, tl.PeerChannel(9), NOW, "Source post", post=True,
            replies=tl.MessageReplies(3, 1, comments=True, channel_id=8))

    def child(self, mid):
        return tl.Message(mid, tl.PeerChannel(8), NOW, f"Literal reply {mid}",
            reply_to=tl.MessageReplyHeader(reply_to_msg_id=50, reply_to_top_id=50, forum_topic=self.forum))

    async def entity(self, peer):
        if isinstance(peer, tl.PeerUser): return tl.InputPeerUser(peer.user_id, 1700)
        if isinstance(peer, tl.PeerChat): return tl.InputPeerChat(peer.chat_id)
        if isinstance(peer, tl.PeerChannel): return tl.InputPeerChannel(peer.channel_id, peer.channel_id * 100)
        raise AssertionError(type(peer))

    async def get_me(self, **kwargs):
        assert kwargs == {"input_peer": True}
        return tl.InputPeerUser(self.me, 1000)

    async def __call__(self, req):
        req = BinaryReader(bytes(req)).tgread_object(); self.calls.append(req)
        if isinstance(req, functions.users.GetFullUserRequest):
            result = tl.users.UserFull(tl.UserFull(17, tl.PeerSettings(), tl.PeerNotifySettings(), 0, bot_info=self.bot_info()), [], [self.bot()])
        elif isinstance(req, functions.messages.GetFullChatRequest):
            result = self.full(req.chat_id)
        elif isinstance(req, functions.channels.GetFullChannelRequest):
            result = self.full(req.channel.channel_id)
        elif isinstance(req, functions.channels.GetMessagesRequest):
            mid, cid = req.id[0].id, req.channel.channel_id
            raw = self.source() if cid == 9 and mid == 30 else self.root() if mid == 50 else self.child(mid)
            # A discussion root's original source is retained by its native
            # addressed copy in this synthetic linked group.
            if cid == 8 and not self.forum and getattr(self, "discussion", False): raw = self.root(True) if mid == 50 else raw
            result = tl.messages.ChannelMessages(pts=1, count=1, messages=[raw], topics=[], chats=[self.channel(cid)], users=[self.bot()])
        elif isinstance(req, functions.messages.GetDiscussionMessageRequest):
            self.discussion = True
            result = tl.messages.DiscussionMessage([self.child(90), self.root(True)], 0, [self.channel(8)], [self.bot()])
        elif isinstance(req, functions.messages.GetRepliesRequest):
            root = self.root(getattr(self, "discussion", False))
            rows = [self.child(90), self.child(70), self.child(60), root]
            rows = [raw for raw in rows if not req.offset_id or raw.id < req.offset_id][:req.limit]
            result = tl.messages.Messages(rows, [], [self.channel(8)], [self.bot()]) if self.complete else tl.messages.ChannelMessages(
                pts=1, count=4, messages=rows, topics=[], chats=[self.channel(8)], users=[self.bot()])
        else:
            raise AssertionError(type(req))
        result = BinaryReader(bytes(result)).tgread_object()
        return await self.hook(req, result) if self.hook is not None else result
