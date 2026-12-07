"""Original SDK start/SQLite + MTProto sender; synthetic server, Actions only."""
import asyncio
import copy
import json
import re
import stat
import sys
import tempfile
from dataclasses import replace
from pathlib import Path
from unittest.mock import AsyncMock

from contact_hub_sdk.transport import encode_frame
from contact_hub_sdk.wire import to_wire
from telethon import functions, types as tl
from telethon.tl.types import MsgsAck
from clear_history_native import Harness as ClearHarness, Native as ClearNative
from group_metadata_native import codec
from telegram_plugin import raw_transport, sign_out as own, sign_out_session, session

SELF=functions.users.GetUsersRequest
LOGOUT=functions.auth.LogOutRequest

def startup_diagnostic(h):
    """Fixed shape, no exception values, task locals or absolute source paths."""
    supervisor=h.account.data.get('sign_out_supervisor')
    stack=[] if supervisor is None else [
        [Path(frame.f_code.co_filename).name,frame.f_code.co_name,frame.f_lineno]
        for frame in supervisor.get_stack(limit=4)]
    return {'state':h.account.state,'accepted':h.account._accepted,
        'supervisor_present':supervisor is not None,
        'supervisor_done':None if supervisor is None else supervisor.done(),
        'supervisor_waiting':h.account.data.get('sign_out_supervisor_waiting') is True,
        'session_owner':h.account.data.get('sign_out_session_owner') is not None,
        'native_requests':[type(request).__name__ for request in h.native.calls[-8:]],
        'status_states':[params.get('state') for method,params in h.events if method=='status'][-8:],
        'supervisor_stack':stack,'supervisor_exceptions':h.startup_exceptions}

class Native(ClearNative):
    def __init__(self):
        super().__init__('dm')
        self.logouts=[];self.logout_body=bytes(tl.auth.LoggedOut())
    async def body(self, original):
        if type(original) is MsgsAck:return None
        request=codec(original)
        if type(request) is functions.messages.GetDialogsRequest:
            return bytes(tl.messages.Dialogs([],[],[],[]))
        if type(request) is functions.contacts.GetContactsRequest:
            return bytes(tl.contacts.Contacts([],0,[]))
        if type(request) is LOGOUT:
            self.calls.append(request);self.raw_requests.append(bytes(original));self.logouts.append(request)
            if self.before:await self.before(request)
            if self.reject:return bytes(tl.RpcError(*self.reject))
            value=self.logout_body
            if self.after_round:self.after_round(self)
            return value
        return await super().body(original)

class Harness(ClearHarness):
    @classmethod
    async def create(cls, *, runtime=None):
        h=await super().create('dm')
        h.native=Native();h.events=[];h.callbacks=[];h.callback_gate=None;h.callback_error=None;h.final_gate=None;h.final_entered=asyncio.Event()
        h.temporary=tempfile.TemporaryDirectory(prefix='ch-native-signout-')
        # Both anchored account/state directories must be private. parents=True
        # applies mode only to the leaf and leaves the parent at the default mode.
        original=Path(h.temporary.name)/'original';original.mkdir(mode=0o700)
        h.state=original/'state';h.state.mkdir(mode=0o700)
        assert all(stat.S_IMODE(path.stat().st_mode)==0o700 for path in (original,h.state))
        h.settings={'api_id':12345,'api_hash':'b'*32}
        h.runtime={'api_hash':'a'*32} if runtime is None else copy.deepcopy(runtime)
        if any(k.startswith('proxy_') for k in h.runtime):h.settings.update(proxy_host='localhost',proxy_port=1080)
        h.secrets=copy.deepcopy(h.runtime)
        # Original sender loops/queue/receive path stay real; only the network
        # endpoint is the inherited synthetic queue connection.
        h.sender._reconnect_task=None
        # CreationHarness already owns the pending Telethon disconnect future.
        # Its getter-only property must keep that same future and callback.
        h.original_disconnected=h.sender._disconnected
        assert h.original_disconnected.get_loop() is asyncio.get_running_loop()
        assert not h.original_disconnected.done()
        for name in ('info','error','exception','warning'):
            setattr(h.sender._log,name,lambda *args,**kwargs:None)
        def factory(path,*config):
            client=session.make_client(path,*config)
            client._sender=h.sender
            client.connect=AsyncMock(return_value=True)  # No external socket.
            h.client=client
            return client
        init=replace(h.plugin.init_params,api_version='1.16.0',plugin_dir=str(Path(__file__).resolve().parents[1]))
        # The inherited purpose fixtures dispatch directly on a hand-built
        # Connection. Startup also emits acked sync events, so it must run the
        # original SDK serve setup: its bounded ack window, original connection,
        # and initialization-installed boundary composition all belong together.
        h.plugin=type(h.plugin)(factory=factory)
        h.reader=asyncio.StreamReader()
        h.waiters[6]=asyncio.Event()
        h.serve_task=h.spawn(h.plugin.serve(h.reader,h.write))
        h.reader.feed_data(encode_frame({'jsonrpc':'2.0','id':6,'method':'initialize','params':to_wire(init)}))
        initialized=await h.wait(6)
        h.conn=h.plugin._conn
        assert h.conn is not None and h.plugin._ack_sem is not None and not h.serve_task.done()
        assert h.plugin._sign_out_boundary.conn is h.conn and h.plugin._sign_out_boundary.live()
        assert initialized['result']['api_version']=='1.16.0',initialized
        assert initialized['result']['capabilities']['sign_out']==own.CAPABILITY,initialized
        h.waiters[8]=asyncio.Event();h.startup_exceptions=[]
        startup_codes=(h.plugin._supervise.__func__.__code__,sign_out_session.bind.__code__)
        # _supervise translates caught errors; bind declines failed snapshots.
        # Observe bounded exception locations on those SAME original code objects
        # before either failure loses its source, without replacing any
        # production callable, request, completion, status or exception value.
        def startup_trace(frame,event,arg):
            if not any(frame.f_code is code for code in startup_codes):return None
            if event=='exception' and arg[0] not in (StopIteration,StopAsyncIteration,asyncio.CancelledError):
                exception_type,error,tb=arg
                frames=[]
                while tb is not None and len(frames)<6:
                    frames.append([Path(tb.tb_frame.f_code.co_filename).name,tb.tb_frame.f_code.co_name,tb.tb_lineno])
                    tb=tb.tb_next
                entry={'type':exception_type.__name__,'frames':frames}
                if type(error) is AttributeError and type(error.name) is str and re.fullmatch(r'[A-Za-z_][A-Za-z_0-9]{0,79}',error.name):
                    entry['attribute']=error.name
                h.startup_exceptions.append(entry)
                del h.startup_exceptions[:-8]
            return startup_trace
        previous_trace=sys.gettrace();sys.settrace(startup_trace)
        try:
            h.reader.feed_data(encode_frame({'jsonrpc':'2.0','id':8,'method':'account.start','params':{
                'account_id':'a','settings':h.settings,'secrets':h.runtime,'state_dir':str(h.state),
                'cache_dir':str(Path(h.temporary.name)/'cache'),'ghost':False,
                'auto_download':{'photos':False,'videos_max_bytes':0,'files_max_bytes':0,'voice':False}}}))
            assert 'result' in await h.wait(8)
            h.account=h.plugin.accounts['a']
            try:
                async with asyncio.timeout(4):
                    while h.account.state!='connected':await asyncio.sleep(.002)
            except TimeoutError:
                raise AssertionError('Original SDK startup checkpoint: '+json.dumps(startup_diagnostic(h))) from None
        finally:
            sys.settrace(previous_trace)
        assert h.account.data['sign_out_session_owner'] is not None,startup_diagnostic(h)
        assert h.account.data['sign_out_supervisor_waiting'] is True
        synced=[frame for frame in h.frames if frame.get('method')=='conversations.synced']
        assert len(synced)==1 and set(synced[0])=={'jsonrpc','id','method','params'}
        assert synced[0]['params']=={'account_id':'a','chat_ids':[]}
        assert type(synced[0]['id']) is str and synced[0]['id'].startswith('p-')
        assert synced[0]['id'] not in h.conn._pending
        assert h.startup_sqlite is h.client.session._conn
        assert not h.startup_sqlite.in_transaction
        assert not (h.state/'telegram.session-journal').exists()
        assert h.plugin._loop is asyncio.get_running_loop() and not h.serve_task.done()
        h.native.calls.clear();h.native.raw_requests.clear();h.review_tuple=None
        return h
    async def write(self,data):
        msg=json.loads(data);self.frames.append(msg)
        if 'method' in msg:
            method=msg['method'];params=msg.get('params',{})
            self.events.append((method,copy.deepcopy(params)))
            if method == 'conversations.synced':
                # The actual startup get_me() caches its received entity. It
                # leaves a real rollback journal until the same handle commits.
                self.startup_sqlite = self.client.session._conn
                assert self.startup_sqlite.in_transaction
                assert (self.state/'telegram.session-journal').is_file()
            if method=='secrets.delete':
                self.callbacks.append(copy.deepcopy(params))
                assert params['account_id']=='a' and params['key'] in self.secrets
                assert params['sign_out']=={**self.review_tuple,'final_id':self.final_id}
                assert not (self.state/'telegram.session').exists()
                if self.callback_gate is not None:await self.callback_gate.wait()
                if self.callback_error is not None:
                    self.reader.feed_data(encode_frame({'jsonrpc':'2.0','id':msg['id'],'error':{'code':-32009,'message':'Synthetic cleanup refusal','data':{'code':'UNAVAILABLE'}}}));return
                del self.secrets[params['key']]
            if 'id' in msg:
                self.reader.feed_data(encode_frame({'jsonrpc':'2.0','id':msg['id'],'result':{}}))
            return
        rid=msg.get('id')
        if rid==getattr(self,'final_id',None):
            self.final_entered.set()
            if self.final_gate is not None:await self.final_gate.wait()
        self.responses[rid]=msg
        if rid in self.waiters:self.waiters[rid].set()
    def intent(self,method=own.READ):
        p={'account_id':self.account.id}
        if method==own.METHOD:p['review']=copy.deepcopy(self.review_tuple)
        return p
    async def begin(self,method=own.READ,params=None,*,raw=None):
        if method==own.METHOD:self.final_id=self.next_id
        return await super().begin(method,params,raw=raw)
    async def call(self,method=own.READ,params=None):
        if method!=own.READ:
            return await self.wait(await self.begin(method,params))
        self.preview_exceptions=[]
        boundary=type(self.plugin._sign_out_boundary)
        codes=(own.Guard.check.__code__,own.invoke.__code__,own.perform.__code__,
            own.observation.__code__,own.issue.__code__,raw_transport.raw.__code__,
            sign_out_session.SessionOwner.snapshot.__code__,
            boundary.receive.__code__,boundary.publish_frame.__code__)
        # Preserve only locations of errors on the original preview path. Those
        # functions deliberately translate/refuse errors before a response leaves
        # the boundary. Never inspect locals, exception values or native bodies.
        def preview_trace(frame,event,arg):
            if not any(frame.f_code is code for code in codes):return None
            if event=='exception' and arg[0] not in (StopIteration,StopAsyncIteration,asyncio.CancelledError):
                exception_type,error,tb=arg
                frames=[]
                while tb is not None and len(frames)<6:
                    frames.append([Path(tb.tb_frame.f_code.co_filename).name,tb.tb_frame.f_code.co_name,tb.tb_lineno])
                    tb=tb.tb_next
                entry={'type':exception_type.__name__,'frames':frames}
                if type(error) is AttributeError and type(error.name) is str and re.fullmatch(r'[A-Za-z_][A-Za-z_0-9]{0,79}',error.name):
                    entry['attribute']=error.name
                self.preview_exceptions.append(entry)
                # Keep the first originating observation as well as the latest
                # propagation/translation sites, within the same eight entries.
                if len(self.preview_exceptions)>8:del self.preview_exceptions[1]
            return preview_trace
        previous_trace=sys.gettrace();sys.settrace(preview_trace)
        try:
            result=await self.wait(await self.begin(method,params))
        finally:
            sys.settrace(previous_trace)
        if method==own.READ and 'result' in result and result['result']['can_sign_out']:
            self.review_tuple={k:result['result'][k] for k in ('proof_id','read_id')}
        return result
    def preview_diagnostic(self,value):
        # A tuple assertion uses pytest's abbreviated saferepr, masking the
        # originating exception again. Emit one fixed-shape JSON message, with
        # no arbitrary RPC message/data, native body, proof, token or path.
        error=value.get('error') if type(value) is dict else None
        code=error.get('code') if type(error) is dict else None
        data=error.get('data') if type(error) is dict else None
        kind=data.get('code') if type(data) is dict else None
        return 'Original sign-out preview checkpoint: '+json.dumps({
            'rpc_code':code if type(code) is int else None,
            'rpc_kind':kind if type(kind) is str and re.fullmatch(r'[A-Z_]{1,80}',kind) else None,
            'native_requests':[type(request).__name__ for request in self.native.calls[-8:]],
            'exceptions':self.preview_exceptions},separators=(',',':'))
    async def close(self):
        # Actual original close before disposing this fixture's isolated root.
        if getattr(self,'client',None) is not None and type(self.client).__name__=='TelegramClient':
            if self.client.session._conn is not None:await session.disconnect(self.client)
        if getattr(self,'account',None) is not None:
            for task in tuple(self.account._tasks):
                if not task.done():task.cancel()
            await asyncio.gather(*self.account._tasks,return_exceptions=True)
        self.reader.feed_eof()
        await self.serve_task
        assert self.conn.closed and not self.plugin.accounts
        await super().close()
        self.temporary.cleanup()
