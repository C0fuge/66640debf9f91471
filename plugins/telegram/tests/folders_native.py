"""Synthetic folder transport, real pinned request/result constructors."""
import copy

from telethon import functions, types as tl
from telethon.extensions import BinaryReader

from stub import Stub


def codec(value):
    return BinaryReader(bytes(value)).tgread_object()


def custom(mid=7, *, title="Literal <folder> 😀", **changes):
    return tl.DialogFilter(mid, tl.TextWithEntities(title, []),
        [tl.InputPeerSelf(), tl.InputPeerChannel(8, 123)],
        [tl.InputPeerChat(7), tl.InputPeerChannel(8, 123)], [tl.InputPeerChat(7)],
        contacts=True, non_contacts=True, groups=True, broadcasts=True, bots=True,
        exclude_muted=True, exclude_read=True, exclude_archived=True, emoticon="🙂", **changes)


class Native:
    def __init__(self):
        self.filters = [custom(), tl.DialogFilterDefault(),
            tl.DialogFilterChatlist(9, tl.TextWithEntities("Chatlist", []), [tl.InputPeerUser(18, 1)],
                [tl.InputPeerUser(17, 2)], has_my_invites=True)]
        self.calls, self.me, self.self_calls, self.hook, self.self_hook = [], 100, 0, None, None

    async def get_me(self, **kwargs):
        assert kwargs == {"input_peer": True}
        self.self_calls += 1
        value = codec(tl.InputPeerUser(self.me, 1))
        return await self.self_hook(value) if self.self_hook is not None else value

    async def __call__(self, request):
        request = codec(request)
        assert type(request) is functions.messages.GetDialogFiltersRequest
        self.calls.append(request)
        value = codec(tl.messages.DialogFilters(copy.deepcopy(self.filters), tags_enabled=True))
        return await self.hook(value) if self.hook is not None else value


class FolderStub(Stub):
    def __init__(self, *args):
        super().__init__(*args)
        self.folder_native = Native()
        if self.mode == 101: self.folder_native.filters = []
        if self.mode == 102: self.folder_native.filters = [custom()]
        if self.mode == 103: self.folder_native.filters.append(tl.DialogFilterDefault())
        if self.mode == 104: self.folder_native.filters[-1].title.entities = [tl.MessageEntitySpoiler(0, 8)]
        if self.mode == 105:
            self.folder_native.filters[0].title = tl.TextWithEntities("😀 Literal", [tl.MessageEntityCustomEmoji(0, 2, 9007199254740993)])
        if self.mode == 106:
            self.folder_native.filters[0].include_peers = [tl.InputPeerEmpty()]

    async def __call__(self, request):
        if type(request) is functions.messages.GetDialogFiltersRequest:
            return await self.folder_native(request)
        return await super().__call__(request)
