"""Synthetic original SDK/MTProtoSender leave; no real sessions or network."""
import asyncio
import copy
import json
from dataclasses import replace
from pathlib import Path
from contact_hub_sdk.transport import encode_frame
from contact_hub_sdk.wire import to_wire
from telethon import functions, types as tl
from telethon.tl.types import MsgsAck
from clear_history_native import Harness as ClearHarness, Native as ClearNative
from clear_history_native import SELF,DIALOG,FULL,CHANNEL_FULL,PARTICIPANT
from group_metadata_native import codec
from stub import NOW
from telegram_plugin import chat_leave as leave,chat_leave_wire as wire
from chat_leave_support import diagnostics,observe_advertisement,observe_read
from native_case import register_diagnostics

BASIC=functions.messages.DeleteChatUserRequest
CHANNEL=functions.channels.LeaveChannelRequest

class Native(ClearNative):
    def __init__(self,kind='basicGroup'):
        super().__init__(kind)
        self.leaves=[];self.leave_bytes=[];self.entity_hook=self.full_hook=self.participant_hook=self.ack_hook=None
        self.photo_role_reads=[];self.leave_role_reads=[]
        self.role='member';self.combined=False;self.after_leave=None

    def entity(self):
        value=(tl.Chat(81,self.title,tl.ChatPhotoEmpty(),2,NOW,1) if self.kind=='basicGroup' else
            tl.Channel(81,self.title,tl.ChatPhotoEmpty(),NOW,access_hash=77,megagroup=self.kind!='broadcast',broadcast=self.kind=='broadcast',forum=self.kind=='forum'))
        return self.entity_hook(value) if self.entity_hook else value

    def roster(self):
        member=(tl.ChatParticipantAdmin(100,17,NOW) if self.role=='admin' else tl.ChatParticipant(100,17,NOW))
        return tl.ChatParticipants(81,[member,tl.ChatParticipant(17,100,NOW)],1)

    def membership_row(self):
        return (tl.ChannelParticipantAdmin(100,17,NOW,tl.ChatAdminRights(other=True),is_self=True,inviter_id=17)
            if self.role=='admin' else tl.ChannelParticipantSelf(100,17,NOW))

    async def body(self,original):
        if type(original) is MsgsAck:return None
        request=codec(original)
        if type(request) not in (BASIC,CHANNEL,FULL,CHANNEL_FULL,PARTICIPANT):
            return await super().body(original)
        self.calls.append(request);self.raw_requests.append(bytes(original))
        if self.before:await self.before(request)
        if type(request) in (FULL,CHANNEL_FULL):
            if type(request) is FULL:assert request.chat_id==81
            else:assert type(request.channel) is tl.InputChannel and request.channel==tl.InputChannel(81,77)
            full=(tl.ChatFull(81,'',self.roster(),tl.PeerNotifySettings()) if type(request) is FULL else
                tl.ChannelFull(81,'',0,0,0,tl.PhotoEmpty(1),tl.PeerNotifySettings(),[],0))
            value=tl.messages.ChatFull(full,[self.entity()],[copy.deepcopy(self.own)])
            if self.full_hook:value=self.full_hook(value)
            return value if type(value) is bytes else bytes(value)
        if type(request) is PARTICIPANT:
            assert type(request.channel) is tl.InputChannel and request.channel==tl.InputChannel(81,77)
            if type(request.participant) is tl.InputPeerUser:
                # The ordinary getter first makes its independent optional
                # group-photo role read with the original explicit self peer.
                # Preserve ClearNative's actual raw refusal for that purpose;
                # it cannot establish any leave membership or photo authority.
                assert request.participant==tl.InputPeerUser(self.own.id,self.own.access_hash)
                self.photo_role_reads.append(request)
                return bytes(tl.RpcError(400,'USER_NOT_PARTICIPANT'))
            assert type(request.participant) is tl.InputPeerSelf
            self.leave_role_reads.append(request)
            row=self.membership_row()
            value=tl.channels.ChannelParticipant(row,[],[copy.deepcopy(self.own)])
            if self.participant_hook:value=self.participant_hook(value)
            return value if type(value) is bytes else bytes(value)
        self.leaves.append(request);self.leave_bytes.append(bytes(original))
        if type(request) is BASIC:
            assert request.chat_id==81 and type(request.user_id) is tl.InputUserSelf and request.revoke_history is False
        else:assert type(request.channel) is tl.InputChannel and request.channel==tl.InputChannel(81,77)
        if self.reject:return bytes(tl.RpcError(*self.reject))
        value=(tl.UpdatesCombined([],[],[],NOW,1,1) if self.combined else tl.Updates([],[],[],NOW,1))
        if self.ack_hook:value=self.ack_hook(value)
        if self.after_leave:self.after_leave(self)
        return value if type(value) is bytes else bytes(value)

class Harness(ClearHarness):
    @classmethod
    async def create(cls,kind='basicGroup'):
        h=await super().create(kind)
        # The inherited genuine initialize requested API1.11. A newer plugin
        # result/manifest cannot enable leave until an original API1.13 request.
        assert h.plugin.init_params.api_version=='1.11.0' and h.plugin.core_api_version==(1,11,0)
        assert 'chat.leave' not in h.plugin.capabilities and not leave.supported(h.plugin)
        h.native=Native(kind);h.review_tuple=None
        h.client.side_effect=h.native.ordinary
        h.client._mb_entity_cache.extend([h.native.user],[h.native.entity()])
        h.plugin.init_params=replace(h.plugin.init_params,api_version='1.13.0',plugin_dir=str(Path(__file__).resolve().parents[1]))
        h.plugin.core_api_version=(1,13,0);h.plugin._initialized=False
        h.waiters[6]=asyncio.Event()
        with observe_advertisement(h.plugin) as advertisement:
            await h.conn._dispatch(encode_frame({'jsonrpc':'2.0','id':6,'method':'initialize','params':to_wire(h.plugin.init_params)}))
            initialized=await h.wait(6)
        assert initialized['result']['api_version']=='1.16.0'
        capability=initialized['result']['capabilities'].get('chat.leave')
        assert capability==leave.CAPABILITY,{'advertisement':advertisement,'current':diagnostics(h.plugin)}
        assert leave.supported(h.plugin) and wire.pinned(),diagnostics(h.plugin)
        assert h.plugin._profile_photo_boundary.live(),diagnostics(h.plugin)
        h.read_evidence=[]
        register_diagnostics(lambda:'Original leave read stages: '+json.dumps(h.read_evidence[-4:]))
        return h

    def intent(self,method=leave.READ):
        value={'account_id':self.account.id,'chat_id':self.native.chat_id}
        if method==leave.METHOD:value.update(delete=False,review=copy.deepcopy(self.review_tuple))
        return value

    async def call(self,method=leave.READ,params=None):
        if method==leave.READ:
            with observe_read() as evidence:
                result=await self.wait(await self.begin(method,params))
            self.read_evidence.append(evidence)
        else:result=await self.wait(await self.begin(method,params))
        if method==leave.READ and 'result' in result:
            metadata=result['result']['conversation'].get('ext',{}).get('telegram',{}).get('chat_leave')
            if metadata and metadata['can_leave']:self.review_tuple={k:metadata[k] for k in ('proof_id','read_id')}
        return result
