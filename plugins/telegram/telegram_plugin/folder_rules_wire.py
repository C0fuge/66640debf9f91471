"""Bounded original layer233 folder definition codec and pinned implementations.

The byte walker runs BEFORE generated readers allocate vectors or discard flags.
Only immutable bytes/scalars survive as original authority, never a TL DTO.
"""
import hashlib
import inspect
import struct
from telethon import functions, types as tl
from telethon.tl.alltlobjects import tlobjects
from . import pinned_order_wire as base

CATEGORIES = (("contacts","contacts"),("non_contacts","non_contacts"),("groups","groups"),("broadcasts","channels"),("bots","bots"))
_SHAPES = {
    tl.DialogFilter: ('id', 'title', 'pinned_peers', 'include_peers', 'exclude_peers', 'contacts', 'non_contacts', 'groups', 'broadcasts', 'bots', 'exclude_muted', 'exclude_read', 'exclude_archived', 'title_noanimate', 'emoticon', 'color'),
    tl.DialogFilterChatlist: ('id', 'title', 'pinned_peers', 'include_peers', 'has_my_invites', 'title_noanimate', 'emoticon', 'color'),
    tl.DialogFilterDefault: (),
    tl.MessageEntityCustomEmoji: ('offset', 'length', 'document_id'),
    tl.TextWithEntities: ('text', 'entities'),
    tl.messages.DialogFilters: ('filters', 'tags_enabled'),
    functions.messages.GetDialogFiltersRequest: (),
    functions.messages.UpdateDialogFilterRequest: ('id', 'filter'),
}
_PINS = (
    (tl.DialogFilter, 0xaa472651, '__init__', '5b6e9e8d30968ba842f27f8e3b5b790d55e023627a818c93eefc7cc8cfcf7d94'),
    (tl.DialogFilter, 0xaa472651, '_bytes', '45e61cab9d9c117fb13f73812a1c6773b0bae8ce65c9b9c1bf38cc7b5697e92b'),
    (tl.DialogFilter, 0xaa472651, 'from_reader', 'eeed826755e0d030f1c7ed760d3d5656321d134b69746b5762ddec3fddae2a7c'),
    (tl.DialogFilterChatlist, 0x96537bd7, '__init__', 'affc3726b273c2bb33bb381e89b4580b1cf46a06bd9a4d75bfc04ca5cf49c427'),
    (tl.DialogFilterChatlist, 0x96537bd7, '_bytes', '1719913d4c3a85ed4fcd8dbd511eb7e23a77d0967bab659fce88d77cdc11cce7'),
    (tl.DialogFilterChatlist, 0x96537bd7, 'from_reader', '0d8992afbf0e6e808964bdf32c9142e21bd2db533e370d61d2fd70b59c4ec96e'),
    (tl.DialogFilterDefault, 0x363293ae, '_bytes', '6f5a336bb10c519feb2123f95676233f8624218588ed6abf7760331234b7061e'),
    (tl.DialogFilterDefault, 0x363293ae, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.MessageEntityCustomEmoji, 0xc8cf05f8, '__init__', '7e7eca81d7269d6c51c4d05a81280426c135303cf0940dbefc3b8c6e3d5387f7'),
    (tl.MessageEntityCustomEmoji, 0xc8cf05f8, '_bytes', '19def625c9bf55b91921ded11f2f71c1ee97140f46ae6ea6750b89e06105735e'),
    (tl.MessageEntityCustomEmoji, 0xc8cf05f8, 'from_reader', '3dac5326699ce519551b64004fb02985f26a00cba22e3a4f7e55e07435a1795d'),
    (tl.TextWithEntities, 0x751f3146, '__init__', '13db724ced0b05254208651ae3b10929ebdb34778a0fee2adc9ef8b7e059cc38'),
    (tl.TextWithEntities, 0x751f3146, '_bytes', '8144e6ece500be60f326ce8266e789b1d072aca14b909cc47e68dc613ec2fff4'),
    (tl.TextWithEntities, 0x751f3146, 'from_reader', '6a9ea9751401971a1a84e6283f04c732e0326ff4ad3eeb3180490327c393bf00'),
    (tl.messages.DialogFilters, 0x2ad93719, '__init__', '2c10bbff2185091e58fd344e11fad3587702f3c9b9256a5e9dcfd12fd05e426e'),
    (tl.messages.DialogFilters, 0x2ad93719, '_bytes', '49185717d50b11e619da2a6d81c889d190e17fd903a0749da834433235a8eb60'),
    (tl.messages.DialogFilters, 0x2ad93719, 'from_reader', 'a393f3e3698dd069fc79c59ff03197b122e9002b19df146a875f32cdda655a41'),
    (functions.messages.GetDialogFiltersRequest, 0xefd48c89, '_bytes', 'cb299adcaefaede0d5c5ef8c95f62c4cd4e50c37f222af3a66fc9f59c092b7b0'),
    (functions.messages.GetDialogFiltersRequest, 0xefd48c89, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (functions.messages.UpdateDialogFilterRequest, 0x1ad4a04a, '__init__', 'ae382f3c12d4b77afe489f3bce7a5922f5eb64c919c53d5cbe5e47bfe5d4f441'),
    (functions.messages.UpdateDialogFilterRequest, 0x1ad4a04a, '_bytes', 'd3dc0ce8892ad5e0ea8b9deac11919dc1f05b5fb02d312dcc5a89afca866fe8f'),
    (functions.messages.UpdateDialogFilterRequest, 0x1ad4a04a, 'from_reader', 'f450abfb2006986a76c5dc3f51c42e0697f475b2e19885e6540eec6ef3db9e2b'),
)
_ALIASES = (
    (tl, 'DialogFilter', tl.DialogFilter),
    (tl, 'DialogFilterChatlist', tl.DialogFilterChatlist),
    (tl, 'DialogFilterDefault', tl.DialogFilterDefault),
    (tl, 'MessageEntityCustomEmoji', tl.MessageEntityCustomEmoji),
    (tl, 'TextWithEntities', tl.TextWithEntities),
    (tl.messages, 'DialogFilters', tl.messages.DialogFilters),
    (functions.messages, 'GetDialogFiltersRequest', functions.messages.GetDialogFiltersRequest),
    (functions.messages, 'UpdateDialogFilterRequest', functions.messages.UpdateDialogFilterRequest),
)
def _fn(v): return getattr(v, '__func__', v)
_IMPLEMENTATIONS = tuple((cls,cid,name,_fn(getattr(cls,name)),_fn(getattr(cls,name)).__code__) for cls,cid,name,_ in _PINS)
try:
    _SOURCES_VALID = all(hashlib.sha256(inspect.getsource(getattr(cls,name)).encode()).hexdigest()==sha for cls,cid,name,sha in _PINS)
except (OSError,TypeError,AttributeError):
    _SOURCES_VALID = False

def pinned():
    return (base.pinned() and _SOURCES_VALID
        and all(getattr(ns,name,None) is cls for ns,name,cls in _ALIASES)
        and all(cls.CONSTRUCTOR_ID==cid and tlobjects.get(cid) is cls and _fn(getattr(cls,name)) is fn and fn.__code__ is code
            for cls,cid,name,fn,code in _IMPLEMENTATIONS))

fail = base.fail

class Body:
    def __init__(self,data):
        if type(data) is not bytes or len(data)>1048576:raise fail()
        self.data,self.pos,self.total=data,0,0
    def take(self,n):
        if n<0 or self.pos+n>len(self.data):raise fail()
        v=self.data[self.pos:self.pos+n];self.pos+=n;return v
    def u32(self):return struct.unpack('<I',self.take(4))[0]
    def i32(self):return struct.unpack('<i',self.take(4))[0]
    def i64(self):return struct.unpack('<q',self.take(8))[0]
    def expect(self,cid):
        if self.u32()!=cid:raise fail()
    def flags(self,mask):
        flags=self.u32()
        if flags&~mask:raise fail()
        return flags
    def vector(self,limit):
        self.expect(0x1cb5c415);n=self.i32()
        if not 0<=n<=limit:raise fail()
        return n
    def string(self,limit):
        n=self.take(1)[0];prefix=1
        if n==254:n=int.from_bytes(self.take(3),'little');prefix=4
        elif n==255:raise fail()
        if n>limit or prefix==4 and n<254:raise fail()
        raw=self.take(n);padding=self.take(-(prefix+n)%4)
        if any(padding):raise fail()
        try:return raw.decode('utf-8')
        except UnicodeError:raise fail() from None
    def title(self):
        self.expect(0x751f3146);text=self.string(4096)
        try:utf=text.encode('utf-16-le')
        except UnicodeError:raise fail() from None
        for _ in range(self.vector(1024)):
            self.expect(0xc8cf05f8);start,length,doc=self.i32(),self.i32(),self.i64()
            if start<0 or length<1 or start+length>len(utf)//2 or doc<=0:raise fail()
            try:utf[:start*2].decode('utf-16-le');utf[:(start+length)*2].decode('utf-16-le')
            except UnicodeError:raise fail() from None
    def peer(self):
        cid=self.u32()
        if cid==0x7da07ec9:return
        if cid not in (0xdde8a54c,0x35a95cb9,0x27bcbbfc) or self.i64()<=0:raise fail()
        if cid!=0x35a95cb9 and self.i64()==0:raise fail()
    def peers(self):
        n=self.vector(4096);self.total+=n
        if self.total>16384:raise fail()
        for _ in range(n):self.peer()
    def folder(self):
        cid=self.u32()
        if cid==0x363293ae:return
        if cid not in (0xaa472651,0x96537bd7):raise fail()
        common=(1<<25)|(1<<27)|(1<<28)
        flags=self.flags(common|(31|(7<<11) if cid==0xaa472651 else 1<<26))
        if self.i32()<1:raise fail()
        self.title()
        if flags&(1<<25):self.string(256)
        if flags&(1<<27):self.i32()
        self.peers();self.peers()
        if cid==0xaa472651:self.peers()


def prevalidate(data):
    body=Body(data);body.expect(0x2ad93719);body.flags(1)
    for _ in range(body.vector(128)):body.folder()
    if body.pos!=len(data):raise fail()


def validate(value):
    cls=type(value)
    if cls not in _SHAPES:return base.validate(value)
    if set(vars(value))!=set(_SHAPES[cls]):raise fail()
    if cls is functions.messages.GetDialogFiltersRequest:return value
    if cls is functions.messages.UpdateDialogFilterRequest:
        if type(value.id) is not int or not 2<=value.id<2**31 or type(value.filter) is not tl.DialogFilter or value.filter.id!=value.id:raise fail()
        validate(value.filter);return value
    if cls is tl.messages.DialogFilters:
        if value.tags_enabled is not None and type(value.tags_enabled) is not bool:raise fail()
        if type(value.filters) is not list or len(value.filters)>128:raise fail()
        for row in value.filters:
            if type(row) not in (tl.DialogFilterDefault,tl.DialogFilter,tl.DialogFilterChatlist):raise fail()
            validate(row)
        prevalidate(bytes(value));return value
    if cls is tl.DialogFilterDefault:return value
    if cls in (tl.DialogFilter,tl.DialogFilterChatlist):
        for key in ('contacts','non_contacts','groups','broadcasts','bots','exclude_muted','exclude_read','exclude_archived','has_my_invites','title_noanimate'):
            if key in vars(value) and getattr(value,key) is not None and type(getattr(value,key)) is not bool:raise fail()
        if type(value.id) is not int or not 1<=value.id<2**31:raise fail()
        if value.emoticon is not None and (type(value.emoticon) is not str or len(value.emoticon.encode('utf-8'))>256):raise fail()
        if value.color is not None and (type(value.color) is not int or not -(2**31)<=value.color<2**31):raise fail()
        validate(value.title)
        for key in ('pinned_peers','include_peers','exclude_peers'):
            if key not in vars(value):continue
            vector=getattr(value,key)
            if type(vector) is not list or len(vector)>4096:raise fail()
            for peer in vector:
                if type(peer) not in (tl.InputPeerSelf,tl.InputPeerUser,tl.InputPeerChat,tl.InputPeerChannel):raise fail()
                base.validate(peer)
        return value
    if cls is tl.TextWithEntities:
        if type(value.text) is not str or len(value.text.encode('utf-8'))>4096 or type(value.entities) is not list or len(value.entities)>1024:raise fail()
        for entity in value.entities:
            if type(entity) is not tl.MessageEntityCustomEmoji:raise fail()
            validate(entity)
        return value
    if cls is tl.MessageEntityCustomEmoji:
        if any(type(getattr(value,k)) is not int for k in _SHAPES[cls]):raise fail()
        if not 0<=value.offset<2**31 or not 1<=value.length<2**31 or not 0<value.document_id<2**63:raise fail()
        return value
    raise fail()
