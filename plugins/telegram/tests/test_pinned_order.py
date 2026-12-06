"""Original pinned-order regression SOURCES; execute only in Actions."""
import asyncio
import copy
import json
import struct
from dataclasses import replace
from types import SimpleNamespace
import pytest
from contact_hub_sdk import errors as rpc, types as dto
from contact_hub_sdk.transport import encode_frame
from telethon import functions, types as tl
from native_case import run
from pinned_order_native import Harness,Native,SELF,GET,SET,TRUE,FALSE
from telegram_plugin import pinned_order as pinned,pinned_order_wire as wire,chat_flags
from telegram_plugin import group_member_invite as proofs


async def read(h):
    value=await h.call()
    assert 'result' in value,value
    result=value['result']
    assert result['can_reorder'] is True and result['read_id']==value['id']
    assert [v['chat_id'] for v in result['items']]==h.native.order
    assert [v['kind'] for v in result['items']]==['user','bot','savedMessages','basicGroup','supergroup','broadcast']
    assert len(result['proof_id'])==64
    return value


def unknown(value):
    assert 'error' in value,value
    assert value['error']['data']['outcome']=='unknown' and value['error']['data']['retry_safe'] is False


def test_original_complete_mixed_roster_and_one_exact_force_absent_reorder():
    async def case():
        h=await Harness.create();view=await read(h);review=copy.deepcopy(h.review_tuple)
        assert [type(v) for v in h.native.calls]==[SELF,GET]
        assert proofs.proof_count(h.plugin)==1
        assert not h.account.data['sync_lock'].locked() and not h.plugin._chat_settings_pool['accounts']
        result=await h.call(pinned.METHOD)
        assert result['result']=={'pinned_order':{'version':1,**review}}
        assert [type(v) for v in h.native.calls]==[SELF,GET,SELF,GET,SET]
        assert len(h.native.reorders)==1
        request=h.native.reorders[0]
        expected=[tl.InputDialogPeer(tl.InputPeerChannel(83,5)),tl.InputDialogPeer(tl.InputPeerChannel(82,4)),
            tl.InputDialogPeer(tl.InputPeerChat(81)),tl.InputDialogPeer(tl.InputPeerSelf()),
            tl.InputDialogPeer(tl.InputPeerUser(101,3)),tl.InputDialogPeer(tl.InputPeerUser(17,77))]
        assert request.order==expected and all(type(v) is tl.InputDialogPeer for v in request.order)
        raw=h.native.reorder_bytes[0]
        assert raw==struct.pack('<Iiii',0x3b1adf37,0,0,0x1cb5c415)+struct.pack('<i',6)+b''.join(bytes(v) for v in expected)
        assert not h.native.ordinary_calls
        assert h.client.get_input_entity.await_count==0 and h.client.get_me.await_count==0
        assert not h.account.conversations_upsert.await_count
        assert not h.plugin._chat_settings_pool['accounts'] and proofs.proof_count(h.plugin)==1
        receipt=next(iter(h.plugin._pinned_order_receipts.values()))
        assert receipt['status']=='acknowledged'
        replay=await h.call(pinned.METHOD);assert 'error' in replay and len(h.native.reorders)==1
        await h.close()
    run(case())


@pytest.mark.parametrize('defect',['no_op','omit','duplicate','foreign','number','bool','folder','force','extra','old_read','old_proof'])
def test_reviewed_final_is_one_changed_exact_original_permutation(defect):
    async def case():
        h=await Harness.create();await read(h);params=h.intent(pinned.METHOD);before=len(h.native.calls)
        if defect=='no_op':params['chat_ids']=list(h.native.order)
        elif defect=='omit':params['chat_ids'].pop()
        elif defect=='duplicate':params['chat_ids'][0]=params['chat_ids'][1]
        elif defect=='foreign':params['chat_ids'][0]='999'
        elif defect=='number':params['chat_ids'][0]=17
        elif defect=='bool':params['chat_ids'][0]=True
        elif defect=='folder':params['folder_id']='0'
        elif defect=='force':params['force']=False
        elif defect=='extra':params['review']['order']=params['chat_ids']
        elif defect=='old_read':params['review']['read_id']+=1
        else:params['review']['proof_id']='a'*64
        assert 'error' in await h.call(pinned.METHOD,params)
        assert len(h.native.calls)==before and not h.native.reorders
        await h.close()
    run(case())


@pytest.mark.parametrize('defect',['order','title','hash','kind','pin','folder','self','forum','migration','missing','duplicate','foreign_self'])
def test_valid_baseline_precedes_each_preflight_drift_and_no_adoption(defect):
    async def case():
        h=await Harness.create();await read(h)
        def changed(value):
            if defect=='order':value.dialogs.reverse()
            elif defect=='title':value.chats[0].title='Changed'
            elif defect=='hash':value.users[0].access_hash=78
            elif defect=='kind':value.users[0].bot=True;value.users[0].bot_info_version=1
            elif defect=='pin':value.dialogs[0].pinned=False
            elif defect=='folder':value.dialogs[0].folder_id=1
            elif defect=='forum':value.chats[1].forum=True
            elif defect=='migration':value.chats[0].migrated_to=tl.InputChannel(81,1)
            elif defect=='missing':value.users.pop(0)
            elif defect=='duplicate':value.users.append(copy.deepcopy(value.users[0]))
            elif defect=='foreign_self':value.users[0].is_self=True
            return value
        if defect=='self':h.native.self_hook=lambda row:replace_user(row,access_hash=2)
        else:h.native.roster_hook=changed
        result=await h.call(pinned.METHOD)
        assert 'error' in result and not h.native.reorders
        assert sum(type(v) is GET for v in h.native.calls)<=2
        await h.close()
    run(case())


def replace_user(row,**changes):
    for key,value in changes.items():setattr(row,key,value)
    return row


@pytest.mark.parametrize('defect',['empty','single','over64','forum','folder','unpinned','community','overflow'])
def test_complete_unsupported_roster_never_yields_partial_authority(defect):
    async def case():
        h=await Harness.create();await read(h)
        def changed(value):
            if defect=='empty':value.dialogs=[]
            elif defect=='single':value.dialogs=value.dialogs[:1]
            elif defect=='over64':
                value.dialogs=[];value.users=[]
                for i in range(65):
                    uid=2001+i;value.users.append(tl.User(uid,access_hash=1,first_name='Synthetic'))
                    value.dialogs.append(tl.Dialog(tl.PeerUser(uid),1,0,0,0,0,0,0,tl.PeerNotifySettings(),pinned=True))
            elif defect=='forum':value.chats[1].forum=True
            elif defect=='folder':value.dialogs[0].folder_id=1
            elif defect=='unpinned':value.dialogs[0].pinned=False
            elif defect=='community':value.chats[1].linked_community_id=99
            else:
                value.chats[1].id=2**63-1;value.dialogs[4].peer=tl.PeerChannel(2**63-1)
            return value
        h.native.roster_hook=changed
        value=await h.call()
        assert value['result']==pinned.unavailable_metadata(),value
        assert h.account.data.get('pinned_order_authority') is None
        assert not h.native.reorders
        await h.close()
    run(case())


@pytest.mark.parametrize('defect',['trailing','unknown_flag','missing_entity','duplicate_dialog','bad_message','bad_state'])
def test_complete_auxiliary_and_lossless_original_roster_is_required(defect):
    async def case():
        h=await Harness.create();await read(h)
        def changed(value):
            if defect=='trailing':return bytes(value)+b'\0'
            if defect=='unknown_flag':
                raw=bytearray(bytes(value));raw[16:20]=struct.pack('<I',int.from_bytes(raw[16:20],'little')|(1<<30));return bytes(raw)
            if defect=='missing_entity':value.users.pop(0)
            elif defect=='duplicate_dialog':value.dialogs.append(copy.deepcopy(value.dialogs[0]))
            elif defect=='bad_message':value.messages.append(copy.deepcopy(value.messages[0]))
            elif defect=='bad_state':value.state.seq=-1
            return value
        h.native.roster_hook=changed
        assert 'error' in await h.call()
        assert not h.native.reorders
        await h.close()
    run(case())


@pytest.mark.parametrize('body',[FALSE,TRUE+b'\0',b'',struct.pack('<i',1),bytes(tl.UpdatesTooLong())])
def test_only_complete_original_four_byte_bool_true_acknowledges(body):
    async def case():
        h=await Harness.create();await read(h);h.native.ack_hook=lambda _:body
        result=await h.call(pinned.METHOD);unknown(result)
        assert len(h.native.reorders)==1
        assert next(iter(h.plugin._pinned_order_receipts.values()))['status']=='unknown'
        assert not h.plugin._chat_settings_pool['accounts']
        assert sum(type(v) is GET for v in h.native.calls)==2
        await h.close()
    run(case())


@pytest.mark.parametrize('defect',['request_serializer','request_reader','request_resolver','alias','registry','bool_reader','rights_hook','message_constructor','raw_function','publication_function'])
def test_original_pins_refuse_substitution_after_genuine_baseline(defect):
    async def case():
        h=await Harness.create();await read(h);before=len(h.native.calls)
        if defect=='request_serializer':SET._bytes=lambda self:b''
        elif defect=='request_reader':SET.from_reader=classmethod(lambda cls,reader:None)
        elif defect=='request_resolver':SET.resolve=lambda self,client,utils:None
        elif defect=='alias':functions.messages.ReorderPinnedDialogsRequest=object()
        elif defect=='registry':wire.tlobjects[SET.CONSTRUCTOR_ID]=object()
        elif defect=='bool_reader':
            from telethon.extensions import BinaryReader
            BinaryReader.tgread_bool=lambda self:True
        elif defect=='rights_hook':tl.ChatAdminRights.from_reader=classmethod(lambda cls,reader:tl.ChatAdminRights())
        elif defect=='raw_function':
            from telegram_plugin import raw_transport
            async def forged(*args,**kwargs):return True
            raw_transport.raw=forged
        elif defect=='publication_function':
            type(h.plugin._pinned_order_boundary).publish_frame=lambda self,*args:None
        else:tl.Message.__init__=lambda self,*args,**kwargs:None
        assert 'error' in await h.call(pinned.METHOD)
        assert len(h.native.calls)==before and not h.native.reorders
        await h.close()
    run(case())


@pytest.mark.parametrize('field,value',[('folder_id',0),('folder_id','0'),('folder_id',False),('folder_id',1),('force',False)])
def test_original_preview_literal_null_closed_selector_before_network(field,value):
    async def case():
        h=await Harness.create();await read(h);before=len(h.native.calls);params=h.intent();params[field]=value
        assert 'error' in await h.call(pinned.READ,params)
        assert len(h.native.calls)==before
        assert h.account.data.get('pinned_order_authority') is None
        await h.close()
    run(case())


def test_raw_duplicate_and_escaped_alias_invalidate_before_projection():
    async def case():
        h=await Harness.create();await read(h);saved=h.account.data['pinned_order_authority']
        rid=h.next_id
        raw=('{"jsonrpc":"2.0","id":'+str(rid)+',"method":"chats.preview_pinned_order","params":{"account_id":'+json.dumps(h.account.id)+',"folder_id":null,"folder_\\u0069d":null}}\n').encode()
        before=len(h.native.calls)
        assert 'error' in await h.wait(await h.begin(raw=raw))
        assert not saved['valid'] and len(h.native.calls)==before
        await h.close()
    run(case())


@pytest.mark.parametrize('phase',[SELF,GET,SET])
def test_actual_caller_loss_holds_sender_lane_and_lock_until_genuine_settlement(phase):
    async def case():
        h=await Harness.create();await read(h);entered,release=asyncio.Event(),asyncio.Event()
        async def hold(request):
            if type(request) is phase:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(pinned.METHOD);await entered.wait()
        original=h.conn._inflight[rid];future=h.sent_states[-1].future
        original[1]._cancel.set();original[0].cancel()
        for _ in range(8):await asyncio.sleep(0)
        assert rid not in h.responses and not future.done() and not future.cancelled()
        assert h.account.id in h.plugin._chat_settings_pool['accounts'] and h.account.data['sync_lock'].locked()
        assert h.plugin._pinned_order_receipts[h.review_tuple['proof_id']]['status']=='pending'
        release.set();await asyncio.gather(original[0],return_exceptions=True)
        assert not h.plugin._chat_settings_pool['accounts'] and not h.account.data['sync_lock'].locked()
        receipt=h.plugin._pinned_order_receipts[h.review_tuple['proof_id']]
        if phase is SET:assert receipt['status']=='unknown'
        assert len(h.native.reorders)<=1
        await h.close()
    run(case())


def test_foreign_equal_bool_rpc_result_does_not_settle_original_request():
    async def case():
        from telethon.extensions import BinaryReader
        h=await Harness.create();await read(h);entered,release=asyncio.Event(),asyncio.Event()
        async def hold(request):
            if type(request) is SET:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(pinned.METHOD);await entered.wait()
        outer=BinaryReader(struct.pack('<Iq',0xf35c6d01,2**50)+TRUE).tgread_object()
        h.local_connection.incoming.put_nowait(SimpleNamespace(obj=outer,msg_id=2**50+1000))
        for _ in range(8):await asyncio.sleep(0)
        assert rid not in h.responses and not h.sent_states[-1].future.done()
        release.set();assert 'result' in await h.wait(rid)
        assert len(h.native.reorders)==1
        await h.close()
    run(case())


@pytest.mark.parametrize('completion',['error','singleton','unmarked','cancelled'])
def test_unmarked_future_cannot_mint_bool_receive_or_release_actual_workers(completion):
    async def case():
        from telegram_plugin import raw_transport
        h=await Harness.create();await read(h);entered,release=asyncio.Event(),asyncio.Event()
        async def hold(request):
            if type(request) is SET:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(pinned.METHOD);await entered.wait()
        original=h.conn._inflight[rid];future=h.sent_states[-1].future
        if completion=='error':future.set_exception(OSError('Synthetic local loss'))
        elif completion=='singleton':future.set_result(True)
        elif completion=='unmarked':future.set_result(raw_transport.Received(True))
        else:future.cancel()
        h.conn._done_reading=True;original[0].cancel();release.set()
        for _ in range(8):await asyncio.sleep(0)
        assert h.conn._inflight[rid] is original and rid not in h.responses
        assert h.account.id in h.plugin._chat_settings_pool['accounts'] and h.account.data['sync_lock'].locked()
        if completion=='cancelled':
            # Permanently lost completion waits for process exit. This native
            # case's isolated process is the only permitted owner release.
            return
        for worker in h.transport_tasks:worker.cancel()
        await asyncio.gather(*h.transport_tasks,return_exceptions=True)
        await asyncio.gather(original[0],return_exceptions=True)
        assert not h.plugin._chat_settings_pool['accounts'] and not h.account.data['sync_lock'].locked()
        await h.close()
    run(case())


@pytest.mark.parametrize('phase',['read','final'])
def test_original_worker_loss_retains_lane_until_original_transport_workers_join(phase):
    async def case():
        from telethon.errors import InvalidBufferError
        h=await Harness.create();await read(h)
        entered,release,cleanup_entered,cleanup_release=(asyncio.Event() for _ in range(4))
        async def hold(request):
            if type(request) is (SET if phase=='final' else GET):entered.set();await release.wait()
        async def cleanup():cleanup_entered.set();await cleanup_release.wait()
        h.native.before=hold;h.cleanup_hook=cleanup
        rid=await h.begin(pinned.METHOD if phase=='final' else pinned.READ);await entered.wait()
        original=h.conn._inflight[rid]
        h.local_connection.incoming.put_nowait(InvalidBufferError(struct.pack('<i',-429)))
        await cleanup_entered.wait()
        assert rid not in h.responses and h.account.id in h.plugin._chat_settings_pool['accounts']
        release.set()
        for _ in range(8):await asyncio.sleep(0)
        assert h.account.id in h.plugin._chat_settings_pool['accounts'] and h.account.data['sync_lock'].locked()
        cleanup_release.set();await asyncio.gather(original[0],return_exceptions=True)
        assert not h.plugin._chat_settings_pool['accounts']
        await h.close()
    run(case())


def test_four_actual_pinned_reads_share_existing_nonwaiting_global_settings_pool():
    async def case():
        from contact_hub_sdk import Account
        h=await Harness.create();entered,release=asyncio.Event(),asyncio.Event();accounts=[];rids=[]
        for index in range(5):
            a=Account(h.plugin,replace(h.account.params,account_id='synthetic-pinned-'+str(index)))
            a.data={**h.account.data,'sync_lock':asyncio.Lock()};a.state='connected'
            a._accepted=True;a._accepted_ev.set();h.plugin.accounts[a.id]=a;accounts.append(a)
        async def hold(request):
            if type(request) is SELF:entered.set();await release.wait()
        h.native.before=hold
        for a in accounts[:4]:rids.append(await h.begin(pinned.READ,{'account_id':a.id,'folder_id':None}))
        await entered.wait()
        for _ in range(8):await asyncio.sleep(0)
        assert len(h.plugin._chat_settings_pool['accounts'])==4 and len(h.plugin._chat_settings_pool['tasks'])==4
        fifth=await h.call(pinned.READ,{'account_id':accounts[4].id,'folder_id':None});assert 'error' in fifth
        assert len(h.plugin._chat_settings_pool['accounts'])==4
        originals=[h.conn._inflight[rid] for rid in rids]
        for task,ctx in originals:ctx._cancel.set();task.cancel()
        for _ in range(8):await asyncio.sleep(0)
        assert len(h.plugin._chat_settings_pool['accounts'])==4
        release.set();await asyncio.gather(*(task for task,ctx in originals),return_exceptions=True)
        assert not h.plugin._chat_settings_pool['accounts']
        await h.close()
    run(case())


def test_combined64_provisional_and_unknown_receipts_do_not_evict_live_authority():
    async def case():
        h=await Harness.create();await read(h)
        assert len(proofs.FAMILIES)==16 and proofs.FAMILIES[-1]=="folder_rules_view" and proofs.FAMILIES[-2]==pinned.FAMILY
        # Genuine unknown attempts occupy the same plugin-run ledger after the
        # original account is replaced, and cannot be evicted to issue a read.
        h.native.ack_hook=lambda _:FALSE
        unknown(await h.call(pinned.METHOD))
        receipt=next(iter(h.plugin._pinned_order_receipts.values()))
        assert receipt['status']=='unknown' and proofs.proof_count(h.plugin)==1
        h.plugin._pinned_order_receipts.update({format(i,'064x'):{'status':'unknown','expires':None} for i in range(63)})
        assert proofs.proof_count(h.plugin)==64
        before=len(h.native.calls);assert 'error' in await h.call()
        assert len(h.native.calls)==before and proofs.proof_count(h.plugin)==64
        assert receipt in h.plugin._pinned_order_receipts.values() and receipt['status']=='unknown'
        h.plugin.accounts[h.account.id]=SimpleNamespace(id=h.account.id,data={})
        assert proofs.proof_count(h.plugin)==64
        await h.close()
    run(case())


@pytest.mark.parametrize('method',['chats.get','chats.set_flags','chats.set_auto_delete','chats.leave','group.preview_create','group.preview_join_by_link','members.preview_admin','contacts.info','contacts.set','profile.get','profile.update','profile.photos','blocked.set'])
@pytest.mark.parametrize('direct',[False,True])
def test_every_external_sibling_fences_original_authority_before_validation(method,direct):
    async def case():
        h=await Harness.create();await read(h);saved=h.account.data['pinned_order_authority']
        if direct:
            handler=getattr(h.plugin,h.plugin._handlers[method])
            try:await handler(h.account,SimpleNamespace(account_id=h.account.id))
            except BaseException:pass
        else:
            from contact_hub_sdk.registry import METHODS
            capability=METHODS[method].capability
            if capability:h.plugin.capabilities[capability]=False
            assert 'error' in await h.call(method,{'account_id':h.account.id})
        assert not saved['valid']
        assert 'error' in await h.call(pinned.METHOD)
        assert not h.native.reorders
        await h.close()
    run(case())


def test_provisional_read_is_fenced_by_a_second_genuine_admission():
    async def case():
        h=await Harness.create();entered,release=asyncio.Event(),asyncio.Event()
        async def hold(request):
            if type(request) is SELF:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(pinned.READ);await entered.wait()
        saved=h.plugin._pinned_order_boundary.reads[rid]
        assert proofs.proof_count(h.plugin)==1
        assert 'error' in await h.call('contacts.info',{'account_id':h.account.id,'user_id':None})
        assert not saved['valid'] and rid not in h.responses
        release.set();assert 'error' in await h.wait(rid)
        assert not h.plugin._chat_settings_pool['accounts']
        await h.close()
    run(case())


@pytest.mark.parametrize('variant',['older','boolean','truthy_preview','force','extra','fresh_equal_caps','handler','boundary','account_aba','raw_object'])
def test_admission_snapshot_identity_is_required_even_after_equal_state_returns(variant):
    async def case():
        h=await Harness.create();await read(h);before=len(h.native.calls)
        if variant=='older':h.plugin.core_api_version=(1,13,0)
        elif variant=='boolean':h.plugin.capabilities['chat.reorder_pinned']=True
        elif variant=='truthy_preview':h.plugin.capabilities['chat.reorder_pinned.preview']=1
        elif variant=='force':h.plugin.capabilities['chat.reorder_pinned']['force']=True
        elif variant=='extra':h.plugin.capabilities['chat.reorder_pinned']['other']=False
        elif variant=='fresh_equal_caps':h.plugin.capabilities=copy.deepcopy(h.plugin.capabilities)
        elif variant=='handler':h.plugin._handlers[pinned.METHOD]='chats_get'
        elif variant=='boundary':h.conn._dispatch=h.plugin._pinned_order_boundary.original
        elif variant=='account_aba':h.account.params=replace(h.account.params)
        else:h.account.data['pinned_order_authority']['read_ctx'].raw_params=copy.deepcopy(h.account.data['pinned_order_authority']['raw_params'])
        assert 'error' in await h.call(pinned.METHOD)
        assert len(h.native.calls)==before and not h.native.reorders
        await h.close()
    run(case())


def test_original_writer_hold_expiry_and_failed_publication_retain_unknown_without_retry():
    async def case():
        h=await Harness.create();await read(h);saved=h.account.data['pinned_order_authority']
        await h.conn._wlock.acquire();rid=await h.begin(pinned.METHOD)
        for _ in range(64):
            await asyncio.sleep(0)
            if saved.get('job',{}).get('settled'):break
        assert saved['job']['settled'] and len(h.native.reorders)==1
        assert saved['receipt']['status']=='pending'
        assert h.account.id in h.plugin._chat_settings_pool['accounts']
        pinned.expire(saved);h.conn._wlock.release()
        unknown(await h.wait(rid))
        assert saved['receipt']['status']=='unknown' and saved['receipt']['expires'] is None
        assert len(h.native.reorders)==1 and sum(type(v) is GET for v in h.native.calls)==2
        await h.close()
    run(case())


def test_older_negotiation_preserves_ordinary_getter_and_denies_reviewed_mutation():
    async def case():
        from clear_history_native import Harness as ClearHarness
        h=await ClearHarness.create()
        assert 'chat.reorder_pinned' not in h.plugin.capabilities
        value=await h.call();assert 'result' in value
        before=len(h.native.calls)
        result=await h.call(pinned.METHOD,{'account_id':h.account.id,'chat_ids':['17','-81'],'folder_id':None})
        assert 'error' in result and len(h.native.calls)==before
        await h.close()
    run(case())


@pytest.mark.parametrize('phase',[SELF,SET])
def test_early_result_cannot_publish_before_original_task_claims_terminal_success(phase):
    async def case():
        h=await Harness.create();await read(h)
        entered,release,early_started=(asyncio.Event() for _ in range(3))
        async def hold(request):
            if type(request) is phase:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(pinned.METHOD);await entered.wait()
        original_task,ctx=h.conn._inflight[rid]
        state=h.plugin._pinned_order_boundary.parents[rid]
        actual=h.sent_states[-1].future
        receipt=state['admission']['receipt']
        async def forge_early_response():
            early_started.set()
            await h.conn._respond(rid,result={'pinned_order':{'version':1,**h.review_tuple}})
        early=asyncio.create_task(forge_early_response())
        # The free SDK writer lock reaches the original pending-work fence
        # before this task yields. Observe that fence, rather than count ticks.
        await early_started.wait()
        assert state['cancelled'] and not state['settled'] and not state['success']
        assert state['dispatched'] is (phase is SET)
        assert h.conn._inflight[rid]==(original_task,ctx)
        assert rid not in h.responses and h.account.id in h.plugin._chat_settings_pool['accounts']
        assert h.account.data['sync_lock'].locked() and not actual.done() and not actual.cancelled()
        assert receipt['status']=='pending' and not h.native.reorders
        release.set()
        # Both producers use the same SDK writer lock. The injected response
        # drains actual work and refuses its result; the original SDK task then
        # sends its own handler error. responses[rid] alone hides the first frame.
        await early
        await original_task
        frames=[frame for frame in h.frames if frame.get('id')==rid]
        assert len(frames)==2,frames
        assert all('error' in frame and 'result' not in frame for frame in frames),frames
        if phase is SELF:
            # raw SELF settles, then Guard.check observes the early fence before
            # any mutation. perform's original refusal is forwarded by _serve.
            refusal=rpc.Unavailable('The original pinned order is unavailable.').to_wire()
            assert sum(frame['error']==refusal for frame in frames)==1,frames
            rejected=[frame for frame in frames if frame['error']!=refusal]
            assert len(rejected)==1,frames
            unknown(rejected[0])
            assert state['dispatched'] is False and not h.native.reorders
            assert [type(request) for request in h.native.calls]==[SELF,GET,SELF]
        else:
            # Publication was already possible. Neither the forged result nor
            # the original SDK response may downgrade the retained unknown.
            for frame in frames:unknown(frame)
            assert state['dispatched'] is True and len(h.native.reorders)==1
            assert [type(request) for request in h.native.calls]==[SELF,GET,SELF,GET,SET]
        assert receipt['status']=='unknown' and receipt['expires'] is None
        assert state['released'] and rid not in h.plugin._pinned_order_boundary.parents
        assert not h.plugin._chat_settings_pool['accounts'] and not h.account.data['sync_lock'].locked()
        await h.close()
    run(case())


def test_retained_original_id_collision_revokes_ack_but_never_cancels_sender():
    async def case():
        h=await Harness.create();await read(h);entered,release=asyncio.Event(),asyncio.Event()
        async def hold(request):
            if type(request) is SET:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(pinned.METHOD);await entered.wait()
        future=h.sent_states[-1].future
        await h.conn._dispatch(encode_frame({'jsonrpc':'2.0','id':rid,'method':'unknown','params':{}}))
        assert not future.done() and not future.cancelled() and rid not in h.responses
        assert h.account.id in h.plugin._chat_settings_pool['accounts']
        release.set();unknown(await h.wait(rid))
        assert len(h.native.reorders)==1 and not h.plugin._chat_settings_pool['accounts']
        await h.close()
    run(case())


def test_stale_expiry_and_terminal_callbacks_cannot_release_new_original_job():
    async def case():
        h=await Harness.create();await read(h);old=h.account.data['pinned_order_authority']
        rid=await h.begin(pinned.METHOD);old_state=old['job']
        assert 'result' in await h.wait(rid)
        assert old_state['released'] is True
        entered,release=asyncio.Event(),asyncio.Event()
        async def hold(request):
            if type(request) is SELF:entered.set();await release.wait()
        h.native.before=hold;new_rid=await h.begin(pinned.READ);await entered.wait()
        current=h.account.data['pinned_order_authority']
        assert current is not old and current['expires']==current['started']+60
        pinned.expire(old);h.plugin._pinned_order_boundary.release(old_state)
        assert current['valid'] and h.account.data['pinned_order_authority'] is current
        assert h.account.id in h.plugin._chat_settings_pool['accounts'] and new_rid not in h.responses
        release.set();assert 'result' in await h.wait(new_rid)
        await h.close()
    run(case())
