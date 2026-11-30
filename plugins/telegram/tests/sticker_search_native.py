"""Actual pinned pack-search TL, synthetic native transport, no document search."""
import copy

from telethon import functions, types as tl

from sticker_manage_native import Native as PackNative, WRITES, codec
from sticker_stub import StickerStub, sticker, pack_info


def found():
    a,b,c,d=(pack_info(pid,count=1 if pid!=73 else 2) for pid in (70,71,72,73))
    a.installed_date=None
    return tl.messages.FoundStickerSets(123,[tl.StickerSetCovered(a,sticker(80,pack=70)),
        tl.StickerSetMultiCovered(b,[sticker(81,pack=71)]),
        tl.StickerSetFullCovered(c,[tl.StickerPack("🙂",[82])],[tl.StickerKeyword(82,["literal"])],[sticker(82,pack=72)]),
        tl.StickerSetNoCovered(d)])


class Native(PackNative):
    def __init__(self):
        super().__init__()
        self.result,self.searches=found(),[]

    async def __call__(self,request):
        if type(request) is not functions.messages.SearchStickerSetsRequest:
            return await super().__call__(request)
        request=codec(request);self.calls.append(request);self.searches.append(request)
        assert request.hash==0 and request.exclude_featured is False
        value=codec(copy.deepcopy(self.result))
        return await self.hook(request,value) if self.hook is not None else value


class SearchStub(StickerStub):
    def __init__(self,*args):
        super().__init__(*args);self.native=Native()
        if self.mode==151:self.native.result=tl.messages.FoundStickerSetsNotModified()
        if self.mode==152:self.native.result.sets[-1].set.masks=True
        if self.mode==153:self.native.result.sets[2].documents[0].attributes[0].stickerset.id=99
        if self.mode==154:self.native.result=tl.messages.FoundStickerSets(123,[])
        if self.mode==155:
            self.native.result.sets=[tl.StickerSetNoCovered(pack_info(i)) for i in range(70,170)]
            for item in self.native.result.sets:item.set.title="x"*4096
        async def hook(request,value):
            if type(request) is functions.messages.SearchStickerSetsRequest:
                if self.mode==156:raise ConnectionError("private-search-error")
                if self.mode==157:self.native.me=101
                if self.mode==158:await self.disconnected
            return value
        self.native.hook=hook

    async def get_me(self,**kwargs):
        return await self.native.get_me(**kwargs)

    async def __call__(self,request):
        if isinstance(request,(functions.messages.SearchStickerSetsRequest,functions.messages.GetStickerSetRequest,*WRITES)):
            return await self.native(request)
        return await super().__call__(request)
