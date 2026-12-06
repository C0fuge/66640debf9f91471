"""Synthetic layer233 server through original SDK Connection + MTProtoSender.

SOURCE ONLY locally. No dependency imports or execution outside Actions.
"""
import asyncio
import copy
import struct
from dataclasses import replace
from pathlib import Path
from contact_hub_sdk.transport import encode_frame
from contact_hub_sdk.wire import to_wire
from telethon import functions, types as tl
from telethon.tl.types import MsgsAck
from clear_history_native import Harness as ClearHarness, Native as ClearNative
from clear_history_native import SELF
from group_metadata_native import codec
from stub import NOW
from telegram_plugin import pinned_order as pinned, pinned_order_wire as wire

GET = functions.messages.GetPinnedDialogsRequest
SET = functions.messages.ReorderPinnedDialogsRequest
TRUE = b'\xb5\x75\x72\x99'
FALSE = b'\x37\x97\x79\xbc'


class Native(ClearNative):
    def __init__(self):
        super().__init__('dm')
        self.order=['17','101','100','-81','-1000000000082','-1000000000083']
        self.reorders=[];self.reorder_bytes=[]
        self.roster_hook=self.ack_hook=self.after_reorder=None

    def roster(self):
        bot=tl.User(101,access_hash=3,first_name='Synthetic bot',bot=True,bot_info_version=1)
        chat=tl.Chat(81,'Synthetic group',tl.ChatPhotoEmpty(),2,NOW,1,creator=True,
            admin_rights=tl.ChatAdminRights(other=True),default_banned_rights=tl.ChatBannedRights(NOW,send_polls=True))
        group=tl.Channel(82,'Synthetic supergroup',tl.ChatPhotoEmpty(),NOW,access_hash=4,megagroup=True,
            admin_rights=tl.ChatAdminRights(pin_messages=True))
        channel=tl.Channel(83,'Synthetic broadcast',tl.ChatPhotoEmpty(),NOW,access_hash=5,broadcast=True)
        peers={'17':tl.PeerUser(17),'101':tl.PeerUser(101),'100':tl.PeerUser(100),'-81':tl.PeerChat(81),
            '-1000000000082':tl.PeerChannel(82),'-1000000000083':tl.PeerChannel(83)}
        dialogs=[tl.Dialog(peers[k],31+i,0,0,0,0,0,0,tl.PeerNotifySettings(),pinned=True) for i,k in enumerate(self.order)]
        messages=[tl.Message(id=31,peer_id=tl.PeerUser(17),date=NOW,message='Synthetic only',from_id=tl.PeerUser(17)),
            tl.MessageService(id=34,peer_id=tl.PeerChat(81),date=NOW,from_id=tl.PeerUser(100),action=tl.MessageActionChatDeleteUser(101))]
        value=tl.messages.PeerDialogs(dialogs,messages,[chat,group,channel],
            [copy.deepcopy(self.user),bot,copy.deepcopy(self.own)],tl.updates.State(1,0,NOW,1,0))
        return self.roster_hook(value) if self.roster_hook else value

    async def body(self,original):
        if type(original) is MsgsAck:return None
        request=codec(original)
        if type(request) not in (GET,SET):return await super().body(original)
        self.calls.append(request);self.raw_requests.append(bytes(original))
        if self.before:await self.before(request)
        assert type(request.folder_id) is int and request.folder_id==0
        if type(request) is GET:
            value=self.roster()
            return value if type(value) is bytes else bytes(value)
        assert request.force is False
        self.reorders.append(request);self.reorder_bytes.append(bytes(original))
        if self.reject:return bytes(tl.RpcError(*self.reject))
        value=self.ack_hook(TRUE) if self.ack_hook else TRUE
        if self.after_reorder:self.after_reorder(self)
        return value


class Harness(ClearHarness):
    @classmethod
    async def create(cls):
        h=await super().create('dm')
        assert 'chat.reorder_pinned' not in h.plugin.capabilities
        h.native=Native();h.client.side_effect=h.native.ordinary
        h.plugin.init_params=replace(h.plugin.init_params,api_version='1.14.0',plugin_dir=str(Path(__file__).resolve().parents[1]))
        h.plugin.core_api_version=(1,14,0);h.plugin._initialized=False
        h.waiters[6]=asyncio.Event()
        await h.conn._dispatch(encode_frame({'jsonrpc':'2.0','id':6,'method':'initialize','params':to_wire(h.plugin.init_params)}))
        initialized=await h.wait(6)
        assert initialized['result']['api_version']=='1.14.0'
        assert initialized['result']['capabilities']['chat.reorder_pinned']==pinned.CAPABILITY
        assert initialized['result']['capabilities']['chat.reorder_pinned.preview'] is True
        assert pinned.supported(h.plugin) and wire.pinned()
        assert h.plugin._clear_boundary.writer is h.plugin._profile_photo_boundary.write_dispatch
        assert h.conn._write is h.plugin._clear_boundary.write_dispatch
        h.review_tuple=None
        return h

    def intent(self,method=pinned.READ):
        value={'account_id':self.account.id,'folder_id':None}
        if method==pinned.METHOD:value.update(chat_ids=list(reversed(self.native.order)),review=copy.deepcopy(self.review_tuple))
        return value

    async def call(self,method=pinned.READ,params=None):
        result=await self.wait(await self.begin(method,params))
        if method==pinned.READ and 'result' in result and result['result']['can_reorder']:
            self.review_tuple={k:result['result'][k] for k in ('proof_id','read_id')}
        return result
