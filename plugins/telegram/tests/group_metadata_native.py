"""Synthetic original group peers, crossing the actual pinned TL codec."""
import copy

from telethon import functions, types as tl
from telethon.extensions import BinaryReader

from stub import NOW, Stub

READ = functions.messages.GetPeerDialogsRequest
FULL = (functions.messages.GetFullChatRequest, functions.channels.GetFullChannelRequest)
TITLE = (functions.messages.EditChatTitleRequest, functions.channels.EditTitleRequest)
ABOUT = functions.messages.EditChatAboutRequest
SLOW = functions.channels.ToggleSlowModeRequest
NOTIFY = functions.account.GetNotifySettingsRequest


def codec(value):
    return BinaryReader(bytes(value)).tgread_object()


class Native:
    def __init__(self, kind="supergroup"):
        self.kind, self.calls, self.full_calls = kind, [], 0
        self.owner, self.owner_hash, self.me_hook = 100, 1, None
        self.full_hook, self.request_hook, self.reply_hook, self.after_write, self.reject = None, None, None, None, None
        self.pinned = False
        self.entity = (tl.Chat(8, "Original", tl.ChatPhotoEmpty(), 2, NOW, 1, creator=True) if kind == "basicGroup" else
            tl.Channel(8, "Original", tl.ChatPhotoEmpty(), NOW, access_hash=1, creator=True,
                       megagroup=kind == "supergroup", broadcast=kind == "broadcast"))
        self.peer = tl.InputPeerChat(8) if kind == "basicGroup" else tl.InputPeerChannel(8, 1)
        self.full = (tl.ChatFull(8, "Description", tl.ChatParticipants(8, [], 1), tl.PeerNotifySettings()) if kind == "basicGroup" else
            tl.ChannelFull(8, "Description", 0, 0, 0, tl.PhotoEmpty(1), tl.PeerNotifySettings(), [], 0))

    @property
    def chat_id(self):
        return "-8" if self.kind == "basicGroup" else "-1000000000008"

    @property
    def marked(self):
        return tl.PeerChat(8) if self.kind == "basicGroup" else tl.PeerChannel(8)

    async def me(self, **kwargs):
        assert not kwargs.get("input_peer"), "cached self cannot establish metadata authority"
        value = codec(tl.User(self.owner, access_hash=self.owner_hash, is_self=True, first_name="Owner"))
        return await self.me_hook(value) if self.me_hook is not None else value

    async def resolve(self, peer):
        assert peer == self.marked
        return copy.deepcopy(self.peer)

    async def __call__(self, request):
        request = codec(request)
        self.calls.append(request)
        if self.request_hook is not None:
            await self.request_hook(request)
        if type(request) is READ:
            raw = tl.Dialog(self.marked, 10, 7, 9, 3, 2, 1, 0, tl.PeerNotifySettings(), pinned=self.pinned, unread_mark=False)
            return codec(tl.messages.PeerDialogs([raw], [], [copy.deepcopy(self.entity)], [], tl.updates.State(0, 0, NOW, 0, 0)))
        if type(request) is NOTIFY:
            assert request.peer == tl.InputNotifyPeer(self.peer)
            return codec(tl.PeerNotifySettings())
        if type(request) in FULL:
            self.full_calls += 1
            if self.kind == "basicGroup": assert type(request) is functions.messages.GetFullChatRequest and request.chat_id == 8
            else: assert type(request) is functions.channels.GetFullChannelRequest and request.channel == tl.InputChannel(8, 1)
            value = codec(tl.messages.ChatFull(copy.deepcopy(self.full), [copy.deepcopy(self.entity)], []))
            return await self.full_hook(value) if self.full_hook is not None else value
        if type(request) is functions.messages.ToggleDialogPinRequest:
            self.pinned = request.pinned is True
            return True
        assert type(request) in TITLE or type(request) in (ABOUT, SLOW)
        if self.reject is not None:
            raise self.reject
        if type(request) is SLOW:
            assert self.kind == "supergroup" and request.channel == tl.InputChannel(8, 1)
            self.full.slowmode_seconds = request.seconds or None
            self.entity.slowmode_enabled = request.seconds != 0
            reply = codec(tl.Updates([tl.UpdateChannel(8)], [], [copy.deepcopy(self.entity)], NOW, 1))
        elif type(request) in TITLE:
            if self.kind == "basicGroup": assert type(request) is functions.messages.EditChatTitleRequest and request.chat_id == 8
            else: assert type(request) is functions.channels.EditTitleRequest and request.channel == tl.InputChannel(8, 1)
            self.entity.title = request.title
            update = tl.UpdateChat(8) if self.kind == "basicGroup" else tl.UpdateChannel(8)
            reply = codec(tl.Updates([update], [], [copy.deepcopy(self.entity)], NOW, 1))
        else:
            assert request.peer == self.peer
            self.full.about = request.about
            reply = True
        if self.after_write is not None:
            self.after_write(self)
        return self.reply_hook(reply) if self.reply_hook is not None else reply


class GroupMetadataStub(Stub):
    def __init__(self, *args):
        super().__init__(*args)
        self.group_metadata = Native({221: "basicGroup", 222: "supergroup", 223: "broadcast"}.get(self.mode, "supergroup"))

    async def get_input_entity(self, peer):
        if peer == self.group_metadata.marked:
            return await self.group_metadata.resolve(peer)
        return await super().get_input_entity(peer)

    async def __call__(self, request):
        if type(request) in (READ, NOTIFY, *FULL, *TITLE, ABOUT, SLOW, functions.messages.ToggleDialogPinRequest):
            return await self.group_metadata(request)
        return await super().__call__(request)
