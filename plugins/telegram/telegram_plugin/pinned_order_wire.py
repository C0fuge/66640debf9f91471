"""Exact layer233 order requests plus accepted bounded patched-message receive."""
import hashlib
import inspect
from telethon import functions, types as tl
from telethon.tl.alltlobjects import tlobjects
# This imports and pins the installed rights hooks before capturing any readers;
# its validator accepts the real custom Message/MessageService detached union.
from . import chat_leave_wire as base

_SHAPES = {
    functions.messages.GetPinnedDialogsRequest: ('folder_id',),
    functions.messages.ReorderPinnedDialogsRequest: ('folder_id', 'order', 'force'),
    tl.InputDialogPeer: ('peer',),
    tl.InputPeerSelf: (),
    tl.InputPeerUser: ('user_id', 'access_hash'),
    tl.InputPeerChat: ('chat_id',),
    tl.InputPeerChannel: ('channel_id', 'access_hash'),
}
_PINS = (
    (functions.messages.GetPinnedDialogsRequest, 0xd6b94df2, '__init__', 'f475464a02ffb17bda23da5e261d3728b712fa5e6b5758b4c7927bcfee7721d9'),
    (functions.messages.GetPinnedDialogsRequest, 0xd6b94df2, '_bytes', '3de7fb65c077fbad0bc8285d0b8577a094ce7bfdb075b5c60219aa7c0161695f'),
    (functions.messages.GetPinnedDialogsRequest, 0xd6b94df2, 'from_reader', '12f4f682f23315eb674f90029de49b0b74ea7f9744ddebfd3ca95a3f8789e0ff'),
    (functions.messages.ReorderPinnedDialogsRequest, 0x3b1adf37, '__init__', '6f86f69ea425815ae5d3555ed52cb6fd23835e4e2c4c5fd8b7c4d6925b29cfc9'),
    (functions.messages.ReorderPinnedDialogsRequest, 0x3b1adf37, 'resolve', 'b323582a7c6fbbd47c37bcf7c32389cd0bdd379bdb1b5aa08a4db7b8b74de194'),
    (functions.messages.ReorderPinnedDialogsRequest, 0x3b1adf37, '_bytes', 'e3c1330387cefb67cdd808ad61e692a8e6dd11fd4dbb02aa82dae03c399f06be'),
    (functions.messages.ReorderPinnedDialogsRequest, 0x3b1adf37, 'from_reader', 'c43edffb7a4f69b4ee0350386c12382b6f5886b82c05fbe695b7fcfba4dca036'),
    (tl.InputDialogPeer, 0xfcaafeb7, '__init__', 'e72b46e871dd140c5c34fe5f2e577a6891edd6e3313c5ea2a48718c4506186dd'),
    (tl.InputDialogPeer, 0xfcaafeb7, '_bytes', '5f0eae39146f2c90c58e67f8183101a71537e0105b194323295d376d5f925cc8'),
    (tl.InputDialogPeer, 0xfcaafeb7, 'from_reader', 'eee96a20666fa6ac8e33b89deb7f01f4064a908d4f2ec18eff0689c64ca2bf96'),
    (tl.InputPeerSelf, 0x7da07ec9, '_bytes', 'f7d3763beeee2ac832d58a673b149c1168f347bae825656237f19f2c0496dc2c'),
    (tl.InputPeerSelf, 0x7da07ec9, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.InputPeerUser, 0xdde8a54c, '__init__', '9a4a8176b612ec587b8804e2dad8046360443ba105f00c2e807ab25199adff46'),
    (tl.InputPeerUser, 0xdde8a54c, '_bytes', '835301ce5a1434a4cc15f5bcc6017039c0c7d98fbb5dbd1fb09b15b8f489d7fa'),
    (tl.InputPeerUser, 0xdde8a54c, 'from_reader', 'd0674ae12c7fb371d722e4383f5a14a72325924019d96cb4d4a16ac7573865f7'),
    (tl.InputPeerChat, 0x35a95cb9, '__init__', 'e95950b0d2f2c5b5acb64301c5ef2900039942fd711bc6002b78f7447c75e622'),
    (tl.InputPeerChat, 0x35a95cb9, '_bytes', 'b131576b257eaf082d81a67ca08da5ae5bc2f188e65cc5c66fd0f62410db84e0'),
    (tl.InputPeerChat, 0x35a95cb9, 'from_reader', '4fc2eada99d81293a9145135e345e4c27d9d8c060bde7585ff84384a50cbf392'),
    (tl.InputPeerChannel, 0x27bcbbfc, '__init__', '852c07f0879bea02f4e32be01b27d89bbcbb32712cbab91798b605322ad9184a'),
    (tl.InputPeerChannel, 0x27bcbbfc, '_bytes', 'a6a6f876f06e4634f90b8d251b104da4ac7026bd1288c18d47a2a2e88219ee04'),
    (tl.InputPeerChannel, 0x27bcbbfc, 'from_reader', '48627130245bdf976f586bdb2f17f34941137133dbc678b3c89a2a509103774f'),
)
_ALIASES = (
    (functions.messages, 'GetPinnedDialogsRequest', functions.messages.GetPinnedDialogsRequest),
    (functions.messages, 'ReorderPinnedDialogsRequest', functions.messages.ReorderPinnedDialogsRequest),
    (tl, 'InputDialogPeer', tl.InputDialogPeer),
    (tl, 'InputPeerSelf', tl.InputPeerSelf),
    (tl, 'InputPeerUser', tl.InputPeerUser),
    (tl, 'InputPeerChat', tl.InputPeerChat),
    (tl, 'InputPeerChannel', tl.InputPeerChannel),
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

def validate(value):
    cls=type(value)
    if cls not in _SHAPES:return base.validate(value)
    if set(vars(value)) != set(_SHAPES[cls]):raise fail()
    if cls is functions.messages.GetPinnedDialogsRequest:
        if type(value.folder_id) is not int or value.folder_id != 0:raise fail()
    elif cls is functions.messages.ReorderPinnedDialogsRequest:
        if type(value.folder_id) is not int or value.folder_id != 0 or value.force is not False:raise fail()
        if type(value.order) is not list or not 2 <= len(value.order) <= 64:raise fail()
        for entry in value.order:
            if type(entry) is not tl.InputDialogPeer:raise fail()
            validate(entry)
    elif cls is tl.InputDialogPeer:
        if type(value.peer) not in (tl.InputPeerSelf,tl.InputPeerUser,tl.InputPeerChat,tl.InputPeerChannel):raise fail()
        validate(value.peer)
    else:
        for key in _SHAPES[cls]:
            v=getattr(value,key)
            if type(v) is not int or not -(2**63)<=v<2**63 or v==0 or key!='access_hash' and v<1:raise fail()
    return value
