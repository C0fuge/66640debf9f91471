"""Synthetic original SDK Connection + MTProtoSender folder definitions.

SOURCE ONLY locally; no imports/execution outside coherent Actions.
"""
import asyncio
import copy
from dataclasses import replace
from pathlib import Path
from contact_hub_sdk.transport import encode_frame
from contact_hub_sdk.wire import to_wire
from telethon import functions, types as tl
from telethon.tl.types import MsgsAck
from clear_history_native import Harness as ClearHarness, Native as ClearNative, SELF
from group_metadata_native import codec
from telegram_plugin import folder_rules as rules, folder_rules_wire as wire

GET = functions.messages.GetDialogFiltersRequest
SET = functions.messages.UpdateDialogFilterRequest
TRUE = b'\xb5\x75\x72\x99'
FALSE = b'\x37\x97\x79\xbc'


class Native(ClearNative):
    def __init__(self):
        super().__init__('dm')
        self.upserts=[];self.upsert_bytes=[]
        self.definition_hook=self.ack_hook=self.after_upsert=None

    def definitions(self):
        target=tl.DialogFilter(2,tl.TextWithEntities('Synthetic folder',[
            tl.MessageEntityCustomEmoji(0,1,123)]),
            [tl.InputPeerSelf()],[tl.InputPeerUser(17,77),tl.InputPeerChat(81)],
            [tl.InputPeerChannel(82,9)],contacts=True,non_contacts=False,groups=True,
            broadcasts=False,bots=False,exclude_muted=False,exclude_read=True,
            exclude_archived=False,title_noanimate=True,emoticon='📁',color=2)
        protected=tl.DialogFilterChatlist(3,tl.TextWithEntities('Synthetic shared',[]),
            [],[tl.InputPeerChannel(83,8)],has_my_invites=True,title_noanimate=False)
        value=tl.messages.DialogFilters([tl.DialogFilterDefault(),target,protected],tags_enabled=True)
        return self.definition_hook(value) if self.definition_hook else value

    async def body(self,original):
        if type(original) is MsgsAck:return None
        request=codec(original)
        if type(request) not in (GET,SET):return await super().body(original)
        self.calls.append(request);self.raw_requests.append(bytes(original))
        if self.before:await self.before(request)
        if type(request) is GET:
            value=self.definitions()
            return value if type(value) is bytes else bytes(value)
        assert request.id==2 and type(request.filter) is tl.DialogFilter and request.filter.id==2
        self.upserts.append(request);self.upsert_bytes.append(bytes(original))
        if self.reject:return bytes(tl.RpcError(*self.reject))
        value=self.ack_hook(TRUE) if self.ack_hook else TRUE
        if self.after_upsert:self.after_upsert(self)
        return value


class Harness(ClearHarness):
    @classmethod
    async def create(cls):
        h=await super().create('dm')
        assert 'folders.rules' not in h.plugin.capabilities
        h.native=Native();h.client.side_effect=h.native.ordinary
        h.plugin.init_params=replace(h.plugin.init_params,api_version='1.15.0',plugin_dir=str(Path(__file__).resolve().parents[1]))
        h.plugin.core_api_version=(1,15,0);h.plugin._initialized=False
        h.waiters[6]=asyncio.Event()
        await h.conn._dispatch(encode_frame({'jsonrpc':'2.0','id':6,'method':'initialize','params':to_wire(h.plugin.init_params)}))
        initialized=await h.wait(6)
        assert initialized['result']['api_version']=='1.15.0'
        assert initialized['result']['capabilities']['folders.rules']==rules.CAPABILITY
        assert initialized['result']['capabilities']['folders.rules.preview'] is True
        assert rules.supported(h.plugin) and wire.pinned()
        assert h.plugin._clear_boundary.writer is h.plugin._profile_photo_boundary.write_dispatch
        assert h.conn._write is h.plugin._clear_boundary.write_dispatch
        h.review_tuple=None
        return h

    def intent(self,method=rules.READ):
        value={'account_id':self.account.id,'folder_id':'2'}
        if method==rules.METHOD:value.update(rules={'exclude_muted':True},review=copy.deepcopy(self.review_tuple))
        return value

    async def call(self,method=rules.READ,params=None):
        result=await self.wait(await self.begin(method,params))
        if method==rules.READ and 'result' in result and result['result']['can_edit']:
            self.review_tuple={k:result['result'][k] for k in ('proof_id','read_id')}
        return result
