"""Finite layer233 leave pins; only original raw receive bytes grant settlement."""
import hashlib
import inspect
from datetime import datetime, timedelta
from contact_hub_sdk import errors as rpc
from telethon import functions, types as tl
from telethon.tl.alltlobjects import tlobjects
from telethon.tl.custom.message import Message as CustomMessage
from telethon.tl.custom.chatgetter import ChatGetter
from telethon.tl.custom.sendergetter import SenderGetter
from . import permissions_wire
from . import raw_transport, group_create_wire as base, group_join_wire as joining
from . import clear_history_wire as clear, own_profile_update_wire as own, profile_photo_wire as photo

_EXTRA = {
    tl.UpdateReadHistoryOutbox: ('peer', 'max_id', 'pts', 'pts_count'),
    tl.UpdateReadHistoryInbox: ('peer', 'max_id', 'still_unread_count', 'pts', 'pts_count', 'folder_id', 'top_msg_id'),
    tl.UpdateChannel: ('channel_id',),
    tl.ChatBannedRights: ('until_date', 'view_messages', 'send_messages', 'send_media', 'send_stickers', 'send_gifs', 'send_games', 'send_inline', 'embed_links', 'send_polls', 'change_info', 'invite_users', 'pin_messages', 'manage_topics', 'send_photos', 'send_videos', 'send_roundvideos', 'send_audios', 'send_voices', 'send_docs', 'send_plain', 'edit_rank', 'send_reactions', 'manage_linked_peers'),
    tl.ChatAdminRights: ('change_info', 'post_messages', 'edit_messages', 'delete_messages', 'ban_users', 'invite_users', 'pin_messages', 'add_admins', 'anonymous', 'manage_call', 'other', 'manage_topics', 'post_stories', 'edit_stories', 'delete_stories', 'manage_direct_messages', 'manage_ranks', 'manage_linked_peers', 'manage_welcome_messages'),
    functions.messages.DeleteChatUserRequest: ('chat_id', 'user_id', 'revoke_history'),
    functions.channels.LeaveChannelRequest: ('channel',),
    tl.ChatParticipantAdmin: ('user_id', 'inviter_id', 'date', 'rank'),
    tl.ChannelParticipantAdmin: ('user_id', 'promoted_by', 'date', 'admin_rights', 'can_edit', 'is_self', 'inviter_id', 'rank'),
    tl.MessageActionChatDeleteUser: ('user_id',),
}
_PINS = (
    (tl.UpdateReadHistoryOutbox, 0x2f2f21bf, 'from_reader', '07f8cbd652724a430dbda45524df68569574928c3d3d7b9d00680b7e87aa2b89'),
    (tl.UpdateReadHistoryOutbox, 0x2f2f21bf, '_bytes', '7e6a3802db21eed1567e28170d4b9f8851c7359b16f048d265e9824a76129b34'),
    (tl.UpdateReadHistoryInbox, 0x9e84bc99, 'from_reader', 'e6f45e7246b46573ea790872595db6b2927faa2669cde9cb86c4330e723dec2d'),
    (tl.UpdateReadHistoryInbox, 0x9e84bc99, '_bytes', 'fbbd62653a29eb0095be53cfa249d2ec2b89fdd6ec8210949d85726ff3f210f0'),
    (tl.UpdateChannel, 0x635b4c09, 'from_reader', 'ec8d1f2510980bc2e92a29e624ef34209837341aa8c7cd748f26d2d51757692e'),
    (tl.UpdateChannel, 0x635b4c09, '_bytes', '361ef0151ff741a379f649e30e64e40e517278928e9b09c7218086f7eaefb401'),
    (tl.ChatBannedRights, 0x9f120418, 'from_reader', 'e2bb4c98b68dbb47d23b270c0cdcd3cef39a475fd5be64fb2194905a998ed58e'),
    (tl.ChatBannedRights, 0x9f120418, '_bytes', '9464eb5ee90d4211d07b9cff903e310e5e069afec6677a2d1548a5b6db0010d5'),
    (tl.ChatAdminRights, 0x5fb224d5, 'from_reader', 'b89ed0afc8b581909a0adcd904e0f18df2acdd931da975d8980d6a54abd204d4'),
    (tl.ChatAdminRights, 0x5fb224d5, '_bytes', '7a2d682e059406812971f87b1a9352ac4b74e52c0f7813de968b3c857fd93633'),
    (functions.messages.DeleteChatUserRequest, 0xa2185cab, '_bytes', '35aa5843c32515486b1df8b1524e9b623d2629b316111673f5bf02b2769bce32'),
    (functions.messages.DeleteChatUserRequest, 0xa2185cab, 'from_reader', '4481d1d46c2c8c3ae2926544580434f86bbd554da02e3dff4d43093562b7c4c4'),
    (functions.channels.LeaveChannelRequest, 0xf836aa95, '_bytes', '6ad84a1225bcf414e6b9e4dc1b9e3a7db63dbd1b82884d1dc74856dad325e3a0'),
    (functions.channels.LeaveChannelRequest, 0xf836aa95, 'from_reader', 'dbd3808b65bdae6817e04eb06d04a3714547f6aedc59f64e053e3ea7d750991c'),
    (tl.ChatParticipantAdmin, 0x360d5d2, '_bytes', '0df9f58fbf27dee2b6f585d3d70367e0fb27592a93b43d59aa594ab57dd6ca0a'),
    (tl.ChatParticipantAdmin, 0x360d5d2, 'from_reader', 'a28a8f7cb45c649e049e2122b3324be2139d0642d96c34e6c12231e1c71708e7'),
    (tl.ChannelParticipantAdmin, 0x34c3bb53, '_bytes', 'a60c1b84fe52e2e6c6d9f9a3c530ff8e2b92ecc3bcdd09e3f13859700208dcbb'),
    (tl.ChannelParticipantAdmin, 0x34c3bb53, 'from_reader', '416afcab4b7d836ccf88a5ee7e44df342f649cf3b262ef74ba4b9ddc74827693'),
    (tl.MessageActionChatDeleteUser, 0xa43f30cc, '_bytes', 'e3c1f68d078698b9e543752200f31c6d1a4ade57929ef8fd3b56497db8155a1f'),
    (tl.MessageActionChatDeleteUser, 0xa43f30cc, 'from_reader', 'dce59b00d229b922a80d8f592c998ea15ce3b864908a0ea8d980bdc641c6f4a7'),
)
_ALIASES = (
    (tl, 'UpdateReadHistoryOutbox', tl.UpdateReadHistoryOutbox),
    (tl, 'UpdateReadHistoryInbox', tl.UpdateReadHistoryInbox),
    (tl, 'UpdateChannel', tl.UpdateChannel),
    (tl, 'ChatBannedRights', tl.ChatBannedRights),
    (tl, 'ChatAdminRights', tl.ChatAdminRights),
    (functions.messages, 'DeleteChatUserRequest', functions.messages.DeleteChatUserRequest),
    (functions.channels, 'LeaveChannelRequest', functions.channels.LeaveChannelRequest),
    (tl, 'ChatParticipantAdmin', tl.ChatParticipantAdmin),
    (tl, 'ChannelParticipantAdmin', tl.ChannelParticipantAdmin),
    (tl, 'MessageActionChatDeleteUser', tl.MessageActionChatDeleteUser),
)
_FLAGS = {
    tl.UpdateReadHistoryOutbox: (),
    tl.UpdateReadHistoryInbox: (),
    tl.UpdateChannel: (),
    tl.ChatBannedRights: tuple(permissions_wire.FIELDS),
    tl.ChatAdminRights: tuple(permissions_wire.ADMIN_FIELDS),
    functions.messages.DeleteChatUserRequest: (),
    functions.channels.LeaveChannelRequest: (),
    tl.ChatParticipantAdmin: (),
    tl.ChannelParticipantAdmin: (),
    tl.MessageActionChatDeleteUser: (),
}
def _fn(value): return getattr(value,"__func__",value)
# These two generated readers have existing bounded receive-provenance hooks.
# Initialize those hooks before capturing implementation identities, then pin
# both the hook and its exact original decoder rather than accepting a swap.
_RIGHTS_HOOKS = (
    (tl.ChatBannedRights, '_INSTALLED', '11cf8cd1cd1d58efa5771884a7a0ecbc05531e78602a2a270e54459a63c47b85'),
    (tl.ChatAdminRights, '_ADMIN_INSTALLED', '40fc48f197fda039f48ec3df017eaf864aec33559c73c086d269fd73451dd411'),
)
try:
    _RIGHTS_READERS = tuple((cls, attr, hook, hook.__code__, hook.__closure__,
        hook.__closure__[0].cell_contents, _fn(hook.__closure__[0].cell_contents).__code__)
        for cls, attr, _ in _RIGHTS_HOOKS for hook in (getattr(permissions_wire, attr),))
except (AttributeError, TypeError, IndexError, ValueError):
    _RIGHTS_READERS = ()

def _rights_pinned():
    try:
        return (len(_RIGHTS_READERS) == 2 and all(
            getattr(permissions_wire, attr, None) is hook and _fn(cls.from_reader) is hook
            and hook.__code__ is code and hook.__closure__ is cells and len(cells) == 1
            and cells[0].cell_contents is original and original.__self__ is cls
            and _fn(original).__code__ is original_code
            for cls, attr, hook, code, cells, original, original_code in _RIGHTS_READERS))
    except (AttributeError, TypeError, IndexError, ValueError):
        return False

def _source_implementation(cls, name):
    if name == 'from_reader':
        for rights, _, _, _, _, original, _ in _RIGHTS_READERS:
            if cls is rights:
                return original
    return getattr(cls, name)

_IMPLEMENTATIONS = tuple((cls,cid,name,_fn(getattr(cls,name)),_fn(getattr(cls,name)).__code__) for cls,cid,name,_ in _PINS)
_MESSAGE_CONSTRUCTORS = tuple((cls, cls.__init__, cls.__init__.__code__, sha) for cls, sha in (
    (CustomMessage, '0fe02b8cc01358427db53a8218065d9f26e73352847f55379f73280c81e562d5'),
    (ChatGetter, 'ac4c6e1e393d8be264b3ad8da111e6657f7ce69786acb70954eadc191e8e7907'),
    (SenderGetter, 'ed70487889615b5f493e53eab9c9e8a3cbc28b7561c9b083912fec3c7810c524'),
))
_MESSAGE_PUBLIC = frozenset(clear._SHAPES[tl.Message]) | frozenset(base._SHAPES[tl.MessageService])
_MESSAGE_NULL = frozenset(('_client', '_text', '_file', '_reply_message', '_buttons', '_buttons_flat',
    '_buttons_count', '_via_bot', '_via_input_bot', '_action_entities', '_linked_chat', '_forward',
    '_reply_to_chat', '_reply_to_sender', '_input_chat', '_chat', '_sender', '_input_sender'))
_MESSAGE_PRIVATE = _MESSAGE_NULL | {'_chat_peer', '_broadcast', '_sender_id'}

def _message_pinned():
    return (tl.Message.__init__ is _MESSAGE_CONSTRUCTORS[0][1]
        and tl.MessageService.__init__ is _MESSAGE_CONSTRUCTORS[0][1]
        and _MESSAGE_CONSTRUCTORS[0][1].__globals__.get('ChatGetter') is ChatGetter
        and _MESSAGE_CONSTRUCTORS[0][1].__globals__.get('SenderGetter') is SenderGetter
        and all(cls.__init__ is fn and fn.__code__ is code for cls, fn, code, _ in _MESSAGE_CONSTRUCTORS))

try:
    _SOURCES_VALID = (_rights_pinned()
        and all(hashlib.sha256(inspect.getsource(getattr(permissions_wire, attr)).encode()).hexdigest() == sha
            for _, attr, sha in _RIGHTS_HOOKS)
        and all(hashlib.sha256(inspect.getsource(_source_implementation(cls,name)).encode()).hexdigest()==sha for cls,cid,name,sha in _PINS)
        and _message_pinned()
        and all(hashlib.sha256(inspect.getsource(fn).encode()).hexdigest()==sha for _,fn,_,sha in _MESSAGE_CONSTRUCTORS))
except (OSError,TypeError,AttributeError):
    _SOURCES_VALID = False

def pinned():
    return (base.pinned() and joining.pinned() and clear.pinned() and own.pinned() and _SOURCES_VALID and _rights_pinned() and _message_pinned()
        and all(getattr(ns,name,None) is cls for ns,name,cls in _ALIASES)
        and all(cls.CONSTRUCTOR_ID==cid and tlobjects.get(cid) is cls and _fn(getattr(cls,name)) is fn and fn.__code__ is code
            for cls,cid,name,fn,code in _IMPLEMENTATIONS))

def fail(): return rpc.Unavailable("The original leave response is unsupported.")

def _message_shape(item, fields):
    # The pinned custom constructor initializes both wire variants' public slots
    # and detached ChatGetter/SenderGetter bookkeeping. None of the latter may
    # carry a client, entity, cache, parsed text or other adopted state.
    if not _message_pinned() or set(vars(item)) != _MESSAGE_PUBLIC | _MESSAGE_PRIVATE:raise fail()
    if any(getattr(item,k) is not None for k in _MESSAGE_PUBLIC-set(fields)):raise fail()
    if any(getattr(item,k) is not None for k in _MESSAGE_NULL):raise fail()
    if item._chat_peer is not item.peer_id or item._broadcast is not item.post:raise fail()
    peer=item.from_id
    if peer is None and (item.post or (not item.out and type(item.peer_id) is tl.PeerUser)):
        peer=item.peer_id
    if peer is None:sender=None
    elif type(peer) is tl.PeerUser:sender=peer.user_id
    elif type(peer) is tl.PeerChat:sender=-peer.chat_id
    elif type(peer) is tl.PeerChannel:sender=-(1000000000000+peer.channel_id)
    else:raise fail()
    if type(item._sender_id) is not type(sender) or item._sender_id != sender:raise fail()

def validate(value):
    shapes={**base._SHAPES,**joining._SHAPES,**clear._SHAPES,
        **{c:tuple(k for k,_ in v) for c,v in photo._FIELDS.items()},**own._EXTRA,**_EXTRA}
    todo=[(value,0)]; nodes=0
    while todo:
        item,depth=todo.pop();nodes+=1
        if nodes>16384 or depth>16:raise fail()
        if item is None or type(item) is bool:continue
        if type(item) is int:
            if not -(2**63)<=item<2**63:raise fail()
        elif type(item) is str:
            if len(item.encode("utf-8"))>32768 or "\0" in item:raise fail()
        elif type(item) is bytes:
            if len(item)>512*1024:raise fail()
        elif type(item) is datetime:
            if item.utcoffset()!=timedelta(0) or item.microsecond or not -(2**31)<=item.timestamp()<2**31:raise fail()
        elif type(item) is list:
            if len(item)>256:raise fail()
            todo.extend((v,depth+1) for v in item)
        else:
            cls=type(item);fields=shapes.get(cls)
            if fields is None or tlobjects.get(getattr(cls,"CONSTRUCTOR_ID",None)) is not cls:raise fail()
            expected=set(fields)
            if cls is tl.ChatAdminRights:
                if permissions_wire.admin_evidence(item) is None:raise fail()
                expected.add('_ch_admin_permissions_wire')
            elif cls is tl.ChatBannedRights:
                if permissions_wire.evidence(item) is None:raise fail()
                expected.add('_ch_permissions_wire')
            if cls in (tl.Message,tl.MessageService):_message_shape(item,fields)
            elif set(vars(item))!=expected:raise fail()
            for k in {**joining._FLAGS,**own._BOOLS,**_FLAGS}.get(cls,()):
                flag=getattr(item,k)
                if type(flag) is not bool and not (cls is tl.PeerNotifySettings and flag is None):raise fail()
            if cls is tl.User:photo.validate(item)
            todo.extend((getattr(item,k),depth+1) for k in fields)
    return value
