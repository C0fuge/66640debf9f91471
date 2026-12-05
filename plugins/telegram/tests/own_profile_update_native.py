"""Synthetic ADR0073 peer through genuine SDK + MTProtoSender receive bytes.

Source only locally. No real network, session, profile or generic update helper.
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
from group_create_native import Harness as CreationHarness, Native as CreationNative
from group_metadata_native import codec
from telegram_plugin import own_profile_update as own
from telegram_plugin import own_profile_update_wire as wire

SELF=functions.users.GetUsersRequest
FULL=functions.users.GetFullUserRequest
UPDATE=functions.account.UpdateProfileRequest

class Native(CreationNative):
    def __init__(self):
        super().__init__()
        self.own.first_name,self.own.last_name,self.about="Original","Family","Original bio"
        self.full_hook=self.self_hook=self.ack_hook=None
        self.updates=[];self.reject=None;self.after_update=None

    def full(self):
        value=tl.users.UserFull(tl.UserFull(self.own.id,tl.PeerSettings(),tl.PeerNotifySettings(),0,about=self.about),[],[copy.deepcopy(self.own)])
        return self.full_hook(value) if self.full_hook else value

    async def body(self, original):
        if type(original) is MsgsAck:return None
        request=codec(original);self.calls.append(request);self.raw_requests.append(bytes(original))
        if self.before:await self.before(request)
        if type(request) is SELF:
            assert request.id==[tl.InputUserSelf()]
            value=copy.deepcopy(self.own)
            if self.self_hook:value=self.self_hook(value)
            return value if type(value) is bytes else struct.pack('<Ii',0x1cb5c415,1)+bytes(value)
        if type(request) is FULL:
            assert type(request.id) is tl.InputUserSelf
            value=self.full();return value if type(value) is bytes else bytes(value)
        if type(request) is UPDATE:
            self.updates.append(request)
            if self.reject:return bytes(tl.RpcError(*self.reject))
            for k in ('first_name','last_name'):
                if getattr(request,k) is not None:setattr(self.own,k,getattr(request,k))
            if request.about is not None:self.about=request.about
            value=copy.deepcopy(self.own)
            if self.ack_hook:value=self.ack_hook(value)
            if self.after_update:self.after_update(self)
            return value if type(value) is bytes else bytes(value)
        raise AssertionError('Unexpected own-profile raw RPC: '+type(request).__name__)

class Harness(CreationHarness):
    @classmethod
    async def create(cls):
        h=await super().create();h.native=Native();h.review_tuple=None
        h.plugin.init_params=replace(h.plugin.init_params,api_version='1.12.0',plugin_dir=str(Path(__file__).resolve().parents[1]))
        h.plugin.core_api_version=(1,12,0);h.plugin._initialized=False
        h.waiters[8]=asyncio.Event()
        await h.conn._dispatch(encode_frame({'jsonrpc':'2.0','id':8,'method':'initialize','params':to_wire(h.plugin.init_params)}))
        result=await h.wait(8)
        assert result['result']['api_version']=='1.13.0'
        assert result['result']['capabilities']['profile.edit']==own.CAPABILITY
        assert own.supported(h.plugin) and wire.pinned()
        return h

    def intent(self,method=own.READ):
        p={'account_id':self.account.id}
        if method==own.METHOD:p.update(review=copy.deepcopy(self.review_tuple),bio='Updated bio')
        return p

    async def begin(self,method=own.READ,params=None,*,raw=None):
        return await super().begin(method,params,raw=raw)

    async def call(self,method=own.READ,params=None):
        result=await self.wait(await self.begin(method,params))
        if method==own.READ and 'result' in result:
            meta=result['result']['profile']['ext']['telegram']['profile_update']
            if meta['can_edit']:self.review_tuple={k:meta[k] for k in ('proof_id','read_id')}
        return result
