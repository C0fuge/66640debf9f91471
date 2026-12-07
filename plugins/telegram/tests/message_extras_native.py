"""Synthetic peer transport with the actual pinned request/result TL codecs."""
import copy
import struct
from datetime import timedelta

from telethon import functions, types as tl
from telethon.extensions import BinaryReader

from bot_reply_native import Native as Base, NOW


def codec(value):
    wire = (struct.pack("<Ii", 0x1cb5c415, len(value)) + b"".join(bytes(row) for row in value)
            if isinstance(value, list) else bytes(value))
    return BinaryReader(wire).tgread_object()


class Native(Base):
    def __init__(self):
        super().__init__()
        self.rows = {mid: tl.Message(mid, peer, NOW + timedelta(seconds=mid), "😀 <source> & literal",
            out=True, from_id=tl.PeerUser(100), entities=[tl.MessageEntityBold(0, 2)])
            for mid, peer in [(10, tl.PeerUser(17)), (20, tl.PeerChat(7)), (30, tl.PeerChannel(8)), (40, tl.PeerChannel(9))]}
        self.readers = [tl.ReadParticipantDate(9007199254740993, NOW + timedelta(seconds=100)), tl.ReadParticipantDate(18, None)]
        self.private_date = NOW + timedelta(seconds=100)
        self.translated = tl.messages.TranslateResult([tl.TextWithEntities("😀 <translated> & literal", [tl.MessageEntityBold(0, 2),
            tl.MessageEntityTextUrl(3, 12, "https://example.invalid/literal")])])
        self.transcribed = tl.messages.TranscribedAudio(77, "Starting…", pending=True)

    async def __call__(self, request):
        request = codec(request)
        self.calls.append(request)
        if isinstance(request, functions.messages.GetMessagesRequest):
            mid = request.id[0].id
            result = tl.messages.Messages([copy.deepcopy(self.rows.get(mid, tl.MessageEmpty(mid, peer_id=None)))], [], [], [])
        elif isinstance(request, functions.channels.GetMessagesRequest):
            mid = request.id[0].id
            result = tl.messages.ChannelMessages(1, 1, [copy.deepcopy(self.rows.get(mid, tl.MessageEmpty(mid, peer_id=None)))], [], [], [])
        elif isinstance(request, functions.messages.GetFullChatRequest):
            result = self.full(request.chat_id)
        elif isinstance(request, functions.channels.GetFullChannelRequest):
            result = self.full(request.channel.channel_id)
        elif isinstance(request, functions.users.GetFullUserRequest):
            uid = request.id.user_id
            result = tl.users.UserFull(tl.UserFull(uid, tl.PeerSettings(), tl.PeerNotifySettings(), 0), [],
                [tl.User(uid, access_hash=1700, first_name="Observed private peer")])
        elif isinstance(request, functions.messages.GetMessageReadParticipantsRequest):
            result = copy.deepcopy(self.readers)
        elif isinstance(request, functions.messages.GetOutboxReadDateRequest):
            result = tl.OutboxReadDate(self.private_date)
        elif isinstance(request, functions.messages.TranslateTextRequest):
            result = copy.deepcopy(self.translated)
        elif isinstance(request, functions.messages.TranscribeAudioRequest):
            result = copy.deepcopy(self.transcribed)
        elif isinstance(request, functions.messages.GetBotCallbackAnswerRequest):
            result = tl.messages.BotCallbackAnswer(0, message="Accepted", url="https://example.invalid/result")
        else:
            raise AssertionError(type(request))
        result = codec(result)
        return await self.hook(request, result) if self.hook is not None else result
