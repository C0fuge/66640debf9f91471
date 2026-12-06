"""Original folder rules regression SOURCES; execute only in Actions."""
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
from folder_rules_native import Harness,Native,SELF,GET,SET,TRUE,FALSE
from telegram_plugin import folder_rules as rules,folder_rules_wire as wire,chat_flags
from telegram_plugin import group_member_invite as proofs


async def read(h):
    value=await h.call()
    assert 'result' in value,value
    result=value['result']
    assert result['can_edit'] is True and result['read_id']==value['id']
    assert result['folder']=={'folder_id':'2','title':'Synthetic folder',
        'rules':{'include_kinds':['contacts','groups'],'exclude_muted':False,'exclude_read':True,'exclude_archived':False},
        'reference_counts':{'included':2,'pinned':1,'excluded':1}}
    assert len(result['proof_id'])==64
    return value


def unknown(value):
    assert 'error' in value,value
    assert value['error']['data']['outcome']=='unknown' and value['error']['data']['retry_safe'] is False


def test_original_complete_snapshot_and_one_exact_filter_present_flag_only_upsert():
    async def case():
        h=await Harness.create();await read(h);review=copy.deepcopy(h.review_tuple)
        original=bytes(h.native.definitions().filters[1])
        assert [type(v) for v in h.native.calls]==[SELF,GET]
        assert proofs.proof_count(h.plugin)==1 and len(proofs.FAMILIES)==17
        assert proofs.FAMILIES[-2:]==(rules.FAMILY,"sign_out_view")
        assert not h.account.data['sync_lock'].locked() and not h.plugin._chat_settings_pool['accounts']
        result=await h.call(rules.METHOD)
        assert result['result']=={'folder_rules':{'version':1,**review}}
        assert [type(v) for v in h.native.calls]==[SELF,GET,SELF,GET,SET]
        assert len(h.native.upserts)==1
        expected=original[:4]+struct.pack('<I',int.from_bytes(original[4:8],'little')|(1<<11))+original[8:]
        assert h.native.upsert_bytes[0]==struct.pack('<Iii',SET.CONSTRUCTOR_ID,1,2)+expected
        assert bytes(h.native.upserts[0].filter)==expected
        assert not h.native.ordinary_calls
        assert h.client.get_input_entity.await_count==0 and h.client.get_me.await_count==0
        assert not h.account.conversations_upsert.await_count
        assert not h.plugin._chat_settings_pool['accounts'] and proofs.proof_count(h.plugin)==1
        assert next(iter(h.plugin._folder_rules_receipts.values()))['status']=='acknowledged'
        replay=await h.call(rules.METHOD);assert 'error' in replay and len(h.native.upserts)==1
        await h.close()
    run(case())


@pytest.mark.parametrize('field',wire.CATEGORIES)
@pytest.mark.parametrize('enabled',[False,True])
def test_each_original_category_bit_toggles_both_ways_without_peer_changes(field,enabled):
    async def case():
        h=await Harness.create();native_field,name=field
        def baseline(value):
            target=value.filters[1]
            setattr(target,native_field,not enabled)
            return value
        h.native.definition_hook=baseline
        view=await h.call();assert view['result']['can_edit'] is True,view
        before=bytes(h.native.definitions().filters[1]);params=h.intent(rules.METHOD)
        names=view['result']['folder']['rules']['include_kinds']
        params['rules']={'include_kinds':[k for k in ('contacts','non_contacts','groups','channels','bots') if (enabled if k==name else k in names)]}
        result=await h.call(rules.METHOD,params);assert 'result' in result,result
        target=h.native.upserts[0].filter
        assert getattr(target,native_field) is enabled
        assert before[:4]==bytes(target)[:4] and before[8:]==bytes(target)[8:]
        assert len(h.native.upserts)==1
        await h.close()
    run(case())


@pytest.mark.parametrize('field',['exclude_muted','exclude_read','exclude_archived'])
@pytest.mark.parametrize('enabled',[False,True])
def test_each_original_state_exclusion_toggles_both_ways(field,enabled):
    async def case():
        h=await Harness.create()
        def baseline(value):setattr(value.filters[1],field,not enabled);return value
        h.native.definition_hook=baseline
        view=await h.call();assert view['result']['can_edit'] is True,view
        params=h.intent(rules.METHOD);params['rules']={field:enabled}
        result=await h.call(rules.METHOD,params);assert 'result' in result,result
        assert getattr(h.native.upserts[0].filter,field) is enabled
        assert [type(v) for v in h.native.calls]==[SELF,GET,SELF,GET,SET]
        await h.close()
    run(case())


@pytest.mark.parametrize('defect',['no_op','mixed_no_op','empty','null','kind_order','duplicate','unknown','bool','folder','counts','peers','extra','old_read','old_proof'])
def test_final_accepts_only_changed_original_fields_and_sealed_reference_facts(defect):
    async def case():
        h=await Harness.create();await read(h);params=h.intent(rules.METHOD);before=len(h.native.calls)
        if defect=='no_op':params['rules']={'exclude_read':True}
        elif defect=='mixed_no_op':params['rules']['exclude_read']=True
        elif defect=='empty':params['rules']={}
        elif defect=='null':params['rules']['exclude_muted']=None
        elif defect=='kind_order':params['rules']={'include_kinds':['groups','contacts']}
        elif defect=='duplicate':params['rules']={'include_kinds':['contacts','contacts']}
        elif defect=='unknown':params['rules']={'include_kinds':['unknown']}
        elif defect=='bool':params['rules']['exclude_muted']=1
        elif defect=='folder':params['folder_id']='3'
        elif defect=='counts':params['reference_counts']={'included':5,'pinned':0,'excluded':0}
        elif defect=='peers':params['rules']['pinned_chat_ids']=[]
        elif defect=='extra':params['review']['target']='2'
        elif defect=='old_read':params['review']['read_id']+=1
        else:params['review']['proof_id']='a'*64
        assert 'error' in await h.call(rules.METHOD,params)
        assert len(h.native.calls)==before and not h.native.upserts
        await h.close()
    run(case())


@pytest.mark.parametrize('defect',['order','sibling_title','sibling_peer_hash','tags','target_title','entities','icon','color','animation','partition','self'])
def test_complete_original_preflight_refuses_any_target_or_sibling_drift(defect):
    async def case():
        h=await Harness.create();await read(h)
        def changed(value):
            target=value.filters[1]
            if defect=='order':value.filters.reverse()
            elif defect=='sibling_title':value.filters[2].title.text='Changed'
            elif defect=='sibling_peer_hash':value.filters[2].include_peers[0].access_hash=18
            elif defect=='tags':value.tags_enabled=False
            elif defect=='target_title':target.title.text='Changed'
            elif defect=='entities':target.title.entities=[]
            elif defect=='icon':target.emoticon='X'
            elif defect=='color':target.color=3
            elif defect=='animation':target.title_noanimate=False
            elif defect=='partition':target.pinned_peers,target.include_peers=target.include_peers,target.pinned_peers
            return value
        if defect=='self':
            def own(row):row.access_hash+=1;return row
            h.native.self_hook=own
        else:h.native.definition_hook=changed
        value=await h.call(rules.METHOD)
        assert 'error' in value and not h.native.upserts
        assert sum(type(v) is GET for v in h.native.calls)<=2
        await h.close()
    run(case())


@pytest.mark.parametrize('defect',['chatlist','overlap','duplicate','self_alias','empty_expression','main_equivalent'])
def test_complete_unsupported_target_never_mints_partial_authority(defect):
    async def case():
        h=await Harness.create()
        def changed(value):
            target=value.filters[1]
            if defect=='chatlist':value.filters[1]=tl.DialogFilterChatlist(2,target.title,[],[],has_my_invites=False)
            elif defect=='overlap':target.exclude_peers.append(copy.deepcopy(target.include_peers[0]))
            elif defect=='duplicate':target.include_peers.append(copy.deepcopy(target.include_peers[0]))
            elif defect=='self_alias':target.include_peers.append(tl.InputPeerUser(100,1))
            else:
                target.include_peers=[];target.pinned_peers=[];target.exclude_peers=[]
                for field,_ in wire.CATEGORIES:setattr(target,field,defect=='main_equivalent')
                target.exclude_muted=target.exclude_read=False;target.exclude_archived=defect=='main_equivalent'
            return value
        h.native.definition_hook=changed
        value=await h.call()
        assert value['result']==rules.unavailable_metadata(),value
        assert h.account.data.get('folder_rules_authority') is None and not h.native.upserts
        await h.close()
    run(case())


@pytest.mark.parametrize('shape',['include_only','pin_only','exclude_blocks_equivalent','excluded_only_empty'])
def test_original_vector_counts_control_expression_guards_without_cached_members(shape):
    async def case():
        h=await Harness.create()
        def baseline(value):
            target=value.filters[1]
            target.include_peers=[tl.InputPeerUser(17,77)] if shape=='include_only' else []
            target.pinned_peers=[tl.InputPeerSelf()] if shape=='pin_only' else []
            target.exclude_peers=[tl.InputPeerChat(81)] if shape.startswith('exclude') else []
            for field,_ in wire.CATEGORIES:setattr(target,field,shape=='exclude_blocks_equivalent')
            target.exclude_muted=target.exclude_read=False;target.exclude_archived=shape=='exclude_blocks_equivalent'
            return value
        h.native.definition_hook=baseline
        result=await h.call()
        if shape=='excluded_only_empty':assert result['result']==rules.unavailable_metadata()
        else:
            assert result['result']['can_edit'] is True,result
            counts=result['result']['folder']['reference_counts']
            assert counts=={'included':int(shape=='include_only'),'pinned':int(shape=='pin_only'),'excluded':int(shape.startswith('exclude'))}
            assert [type(v) for v in h.native.calls]==[SELF,GET]
        await h.close()
    run(case())


@pytest.mark.parametrize('defect',['trailing','unknown_flags','vector_marker','negative_count','overbound_count','foreign_constructor','unsafe_title','foreign_peer','null_hash','duplicate_folder'])
def test_bounded_lossless_complete_original_body_is_required_before_projection(defect):
    async def case():
        h=await Harness.create();await read(h)
        def changed(value):
            if defect=='trailing':return bytes(value)+b'\0'
            if defect in ('unknown_flags','vector_marker','negative_count','overbound_count','foreign_constructor'):
                raw=bytearray(bytes(value))
                if defect=='unknown_flags':raw[4:8]=struct.pack('<I',3)
                elif defect=='vector_marker':raw[8:12]=b'\0'*4
                elif defect=='negative_count':raw[12:16]=struct.pack('<i',-1)
                elif defect=='overbound_count':raw[12:16]=struct.pack('<i',129)
                else:raw[16:20]=b'\0'*4
                return bytes(raw)
            if defect=='unsafe_title':value.filters[1].title.entities=[tl.MessageEntitySpoiler(0,1)]
            elif defect=='foreign_peer':value.filters[1].include_peers=[tl.InputPeerEmpty()]
            elif defect=='null_hash':value.filters[1].include_peers[0].access_hash=0
            else:value.filters.append(copy.deepcopy(value.filters[1]))
            return value
        h.native.definition_hook=changed
        assert 'error' in await h.call()
        assert not h.native.upserts
        await h.close()
    run(case())


@pytest.mark.parametrize('body',[FALSE,TRUE+b'\0',b'',struct.pack('<i',1),bytes(tl.UpdatesTooLong())])
def test_only_complete_original_four_byte_bool_true_acknowledges(body):
    async def case():
        h=await Harness.create();await read(h);h.native.ack_hook=lambda _:body
        result=await h.call(rules.METHOD);unknown(result)
        assert len(h.native.upserts)==1
        assert next(iter(h.plugin._folder_rules_receipts.values()))['status']=='unknown'
        assert not h.plugin._chat_settings_pool['accounts']
        assert sum(type(v) is GET for v in h.native.calls)==2
        await h.close()
    run(case())


@pytest.mark.parametrize('phase',[SELF,GET,SET])
def test_actual_caller_loss_holds_sender_lane_and_lock_until_genuine_settlement(phase):
    async def case():
        h=await Harness.create();await read(h);entered,release=asyncio.Event(),asyncio.Event()
        async def hold(request):
            if type(request) is phase:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(rules.METHOD);await entered.wait()
        original=h.conn._inflight[rid];future=h.sent_states[-1].future
        original[1]._cancel.set();original[0].cancel()
        for _ in range(8):await asyncio.sleep(0)
        assert rid not in h.responses and not future.done() and not future.cancelled()
        assert h.account.id in h.plugin._chat_settings_pool['accounts'] and h.account.data['sync_lock'].locked()
        assert h.plugin._folder_rules_receipts[h.review_tuple['proof_id']]['status']=='pending'
        release.set();await asyncio.gather(original[0],return_exceptions=True)
        assert not h.plugin._chat_settings_pool['accounts'] and not h.account.data['sync_lock'].locked()
        receipt=h.plugin._folder_rules_receipts[h.review_tuple['proof_id']]
        if phase is SET:assert receipt['status']=='unknown'
        assert len(h.native.upserts)<=1
        await h.close()
    run(case())


def test_foreign_equal_bool_rpc_result_does_not_settle_original_request():
    async def case():
        from telethon.extensions import BinaryReader
        h=await Harness.create();await read(h);entered,release=asyncio.Event(),asyncio.Event()
        async def hold(request):
            if type(request) is SET:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(rules.METHOD);await entered.wait()
        outer=BinaryReader(struct.pack('<Iq',0xf35c6d01,2**50)+TRUE).tgread_object()
        h.local_connection.incoming.put_nowait(SimpleNamespace(obj=outer,msg_id=2**50+1000))
        for _ in range(8):await asyncio.sleep(0)
        assert rid not in h.responses and not h.sent_states[-1].future.done()
        release.set();assert 'result' in await h.wait(rid)
        assert len(h.native.upserts)==1
        await h.close()
    run(case())


@pytest.mark.parametrize('completion',['error','singleton','unmarked','cancelled'])
def test_unmarked_future_cannot_mint_bool_receive_or_release_actual_workers(completion):
    async def case():
        from telegram_plugin import raw_transport
        h=await Harness.create();await read(h);entered,release=asyncio.Event(),asyncio.Event()
        async def hold(request):
            if type(request) is SET:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(rules.METHOD);await entered.wait()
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
        rid=await h.begin(rules.METHOD if phase=='final' else rules.READ);await entered.wait()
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


def test_four_actual_rules_reads_share_existing_nonwaiting_global_settings_pool():
    async def case():
        from contact_hub_sdk import Account
        h=await Harness.create();entered,release=asyncio.Event(),asyncio.Event();accounts=[];rids=[]
        for index in range(5):
            a=Account(h.plugin,replace(h.account.params,account_id='synthetic-rules-'+str(index)))
            a.data={**h.account.data,'sync_lock':asyncio.Lock()};a.state='connected'
            a._accepted=True;a._accepted_ev.set();h.plugin.accounts[a.id]=a;accounts.append(a)
        async def hold(request):
            if type(request) is SELF:entered.set();await release.wait()
        h.native.before=hold
        for a in accounts[:4]:rids.append(await h.begin(rules.READ,{'account_id':a.id,'folder_id':'2'}))
        await entered.wait()
        for _ in range(8):await asyncio.sleep(0)
        assert len(h.plugin._chat_settings_pool['accounts'])==4 and len(h.plugin._chat_settings_pool['tasks'])==4
        fifth=await h.call(rules.READ,{'account_id':accounts[4].id,'folder_id':'2'});assert 'error' in fifth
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
        assert len(proofs.FAMILIES)==17 and proofs.FAMILIES[-2:]==(rules.FAMILY,"sign_out_view")
        # Genuine unknown attempts occupy the same plugin-run ledger after the
        # original account is replaced, and cannot be evicted to issue a read.
        h.native.ack_hook=lambda _:FALSE
        unknown(await h.call(rules.METHOD))
        receipt=next(iter(h.plugin._folder_rules_receipts.values()))
        assert receipt['status']=='unknown' and proofs.proof_count(h.plugin)==1
        h.plugin._folder_rules_receipts.update({format(i,'064x'):{'status':'unknown','expires':None} for i in range(63)})
        assert proofs.proof_count(h.plugin)==64
        before=len(h.native.calls);assert 'error' in await h.call()
        assert len(h.native.calls)==before and proofs.proof_count(h.plugin)==64
        assert receipt in h.plugin._folder_rules_receipts.values() and receipt['status']=='unknown'
        h.plugin.accounts[h.account.id]=SimpleNamespace(id=h.account.id,data={})
        assert proofs.proof_count(h.plugin)==64
        await h.close()
    run(case())


def test_provisional_read_is_fenced_by_a_second_genuine_admission():
    async def case():
        h=await Harness.create();entered,release=asyncio.Event(),asyncio.Event()
        async def hold(request):
            if type(request) is SELF:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(rules.READ);await entered.wait()
        saved=h.plugin._folder_rules_boundary.reads[rid]
        assert proofs.proof_count(h.plugin)==1
        assert 'error' in await h.call('contacts.info',{'account_id':h.account.id,'user_id':None})
        assert not saved['valid'] and rid not in h.responses
        release.set();assert 'error' in await h.wait(rid)
        assert not h.plugin._chat_settings_pool['accounts']
        await h.close()
    run(case())


def test_original_writer_hold_expiry_and_failed_publication_retain_unknown_without_retry():
    async def case():
        h=await Harness.create();await read(h);saved=h.account.data['folder_rules_authority']
        await h.conn._wlock.acquire();rid=await h.begin(rules.METHOD)
        for _ in range(64):
            await asyncio.sleep(0)
            if saved.get('job',{}).get('settled'):break
        assert saved['job']['settled'] and len(h.native.upserts)==1
        assert saved['receipt']['status']=='pending'
        assert h.account.id in h.plugin._chat_settings_pool['accounts']
        rules.expire(saved);h.conn._wlock.release()
        unknown(await h.wait(rid))
        assert saved['receipt']['status']=='unknown' and saved['receipt']['expires'] is None
        assert len(h.native.upserts)==1 and sum(type(v) is GET for v in h.native.calls)==2
        await h.close()
    run(case())


@pytest.mark.parametrize('phase',[SELF,SET])
def test_early_result_cannot_publish_before_original_task_claims_terminal_success(phase):
    async def case():
        h=await Harness.create();await read(h)
        entered,release,early_started=(asyncio.Event() for _ in range(3))
        async def hold(request):
            if type(request) is phase:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(rules.METHOD);await entered.wait()
        original_task,ctx=h.conn._inflight[rid]
        state=h.plugin._folder_rules_boundary.parents[rid]
        actual=h.sent_states[-1].future
        receipt=state['admission']['receipt']
        async def forge_early_response():
            early_started.set()
            await h.conn._respond(rid,result={'folder_rules':{'version':1,**h.review_tuple}})
        early=asyncio.create_task(forge_early_response())
        # The free SDK writer lock reaches the original pending-work fence
        # before this task yields. Observe that fence, rather than count ticks.
        await early_started.wait()
        assert state['cancelled'] and not state['settled'] and not state['success']
        assert state['dispatched'] is (phase is SET)
        assert h.conn._inflight[rid]==(original_task,ctx)
        assert rid not in h.responses and h.account.id in h.plugin._chat_settings_pool['accounts']
        assert h.account.data['sync_lock'].locked() and not actual.done() and not actual.cancelled()
        assert receipt['status']=='pending' and not h.native.upserts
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
            refusal=rpc.Unavailable('The original folder rules is unavailable.').to_wire()
            assert sum(frame['error']==refusal for frame in frames)==1,frames
            rejected=[frame for frame in frames if frame['error']!=refusal]
            assert len(rejected)==1,frames
            unknown(rejected[0])
            assert state['dispatched'] is False and not h.native.upserts
            assert [type(request) for request in h.native.calls]==[SELF,GET,SELF]
        else:
            # Publication was already possible. Neither the forged result nor
            # the original SDK response may downgrade the retained unknown.
            for frame in frames:unknown(frame)
            assert state['dispatched'] is True and len(h.native.upserts)==1
            assert [type(request) for request in h.native.calls]==[SELF,GET,SELF,GET,SET]
        assert receipt['status']=='unknown' and receipt['expires'] is None
        assert state['released'] and rid not in h.plugin._folder_rules_boundary.parents
        assert not h.plugin._chat_settings_pool['accounts'] and not h.account.data['sync_lock'].locked()
        await h.close()
    run(case())


def test_retained_original_id_collision_revokes_ack_but_never_cancels_sender():
    async def case():
        h=await Harness.create();await read(h);entered,release=asyncio.Event(),asyncio.Event()
        async def hold(request):
            if type(request) is SET:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(rules.METHOD);await entered.wait()
        future=h.sent_states[-1].future
        await h.conn._dispatch(encode_frame({'jsonrpc':'2.0','id':rid,'method':'unknown','params':{}}))
        assert not future.done() and not future.cancelled() and rid not in h.responses
        assert h.account.id in h.plugin._chat_settings_pool['accounts']
        release.set();unknown(await h.wait(rid))
        assert len(h.native.upserts)==1 and not h.plugin._chat_settings_pool['accounts']
        await h.close()
    run(case())



@pytest.mark.parametrize('error',[(400,'FOLDER_ID_INVALID'),(400,'FILTER_INCLUDE_EMPTY'),(420,'FLOOD_WAIT_3'),(500,'INTERNAL')])
def test_original_received_error_drains_but_never_certifies_no_remote_effect(error):
    async def case():
        h=await Harness.create();await read(h);h.native.reject=error
        result=await h.call(rules.METHOD);unknown(result)
        assert len(h.native.upserts)==1 and sum(type(v) is GET for v in h.native.calls)==2
        receipt=next(iter(h.plugin._folder_rules_receipts.values()))
        assert receipt['status']=='unknown' and receipt['expires'] is None
        assert not h.plugin._chat_settings_pool['accounts'] and not h.account.data['sync_lock'].locked()
        await h.close()
    run(case())


@pytest.mark.parametrize('method',['folders.list','folders.create','folders.rename','folders.delete','folders.set_chats','chats.get','chats.set_flags','chats.set_auto_delete','chats.leave','chats.preview_pinned_order','chats.reorder_pinned','group.preview_create','group.preview_join_by_link','members.preview_admin','contacts.info','contacts.set','profile.get','profile.update','profile.photos','blocked.set'])
@pytest.mark.parametrize('direct',[False,True])
def test_original_raw_and_direct_siblings_fence_before_failed_validation(method,direct):
    async def case():
        h=await Harness.create();await read(h);saved=h.account.data['folder_rules_authority']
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
        assert 'error' in await h.call(rules.METHOD) and not h.native.upserts
        await h.close()
    run(case())


@pytest.mark.parametrize('method',['folders.list','folders.create','folders.rename','folders.delete','folders.set_chats'])
def test_manual_folder_admission_fences_a_held_original_rule_read(method):
    async def case():
        h=await Harness.create();entered,release=asyncio.Event(),asyncio.Event()
        async def hold(request):
            if type(request) is GET:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(rules.READ);await entered.wait()
        saved=h.plugin._folder_rules_boundary.reads[rid]
        # A failed legacy operation still invalidates before SDK decoding.
        from contact_hub_sdk.registry import METHODS
        h.plugin.capabilities[METHODS[method].capability]=False
        assert 'error' in await h.call(method,{'account_id':h.account.id})
        assert not saved['valid'] and rid not in h.responses
        assert h.account.id in h.plugin._chat_settings_pool['accounts'] and h.account.data['sync_lock'].locked()
        release.set();assert 'error' in await h.wait(rid)
        assert not h.plugin._chat_settings_pool['accounts']
        await h.close()
    run(case())


@pytest.mark.parametrize('method,rejection',[
    ('folders.list','older_version'),
    *[(method,state)
      for method in ('folders.list','folders.create','folders.rename','folders.delete','folders.set_chats')
      for state in ('auth_required','disconnected')],
])
@pytest.mark.parametrize('phase',['issued','provisional'])
def test_direct_legacy_folder_early_refusal_permanently_fences_original_rules(method,rejection,phase):
    async def case():
        h=await Harness.create();entered,release=asyncio.Event(),asyncio.Event()
        if phase=='issued':
            await read(h)
            old_final=h.intent(rules.METHOD)
            saved=h.account.data['folder_rules_authority']
            assert saved['published'] is True and saved['proof_id']==h.review_tuple['proof_id']
        else:
            async def hold(request):
                if type(request) is GET:entered.set();await release.wait()
            h.native.before=hold;rid=await h.begin(rules.READ);await entered.wait()
            saved=h.plugin._folder_rules_boundary.reads[rid]
            assert saved['snapshot'] is None and saved['proof_id'] is None
            assert rid not in h.responses and h.account.data['sync_lock'].locked()
        assert saved['valid'] is True and [type(v) for v in h.native.calls]==[SELF,GET]
        generation=h.account.data['folder_rules_generation']
        before=(len(h.native.calls),len(h.native.raw_requests),len(h.native.ordinary_calls))
        # A legacy admission revokes rules without stealing its own manual view.
        manual_view=object();manual_work={'view':manual_view}
        h.account.data['folder_read_work']=manual_work
        original_state,original_version=h.account.state,h.plugin.core_api_version
        expected={'older_version':rpc.NotSupported,'auth_required':rpc.AuthRequired,'disconnected':rpc.Unavailable}[rejection]
        if rejection=='older_version':h.plugin.core_api_version=(1,2,0)
        else:h.account.state=rejection
        handler=getattr(h.plugin,h.plugin._handlers[method])
        assert getattr(handler,'__ch_method__')==method
        try:
            with pytest.raises(expected):
                await handler(h.account,SimpleNamespace(account_id=h.account.id))
        finally:
            h.account.state,h.plugin.core_api_version=original_state,original_version
        assert h.account.state=='connected' and h.plugin.core_api_version==(1,15,0)
        assert not saved['valid'] and h.account.data.get('folder_rules_authority') is None
        assert h.account.data['folder_rules_generation']==generation+1
        assert h.account.data['folder_read_work'] is manual_work and manual_work['view'] is manual_view
        assert (len(h.native.calls),len(h.native.raw_requests),len(h.native.ordinary_calls))==before
        assert not h.native.upserts
        if phase=='issued':
            assert 'error' in await h.call(rules.METHOD,old_final)
        else:
            assert rid not in h.responses
            assert h.account.id in h.plugin._chat_settings_pool['accounts']
            assert h.account.data['sync_lock'].locked()
            release.set();assert 'error' in await h.wait(rid)
            assert h.review_tuple is None and saved.get('published') is not True
        assert not saved['valid'] and proofs.proof_count(h.plugin)==0
        assert (len(h.native.calls),len(h.native.raw_requests),len(h.native.ordinary_calls))==before
        assert not h.native.upserts and not h.plugin._chat_settings_pool['accounts']
        assert not h.account.data['sync_lock'].locked()
        await h.close()
    run(case())


def test_rule_admission_fences_old_manual_view_and_never_adopts_its_cache():
    async def case():
        h=await Harness.create();sentinel=object()
        h.account.data['folder_read_work']={'view':sentinel}
        await read(h)
        assert 'folder_read_work' not in h.account.data
        assert [type(v) for v in h.native.calls]==[SELF,GET]
        assert not h.native.ordinary_calls
        await h.close()
    run(case())


@pytest.mark.parametrize('defect',['serializer','reader','alias','registry','bool_reader','raw_function','publication_function','older','boolean','truthy_preview','extra','fresh_equal_caps','account_aba','raw_object'])
def test_original_installed_implementations_and_owner_identity_are_required(defect):
    async def case():
        h=await Harness.create();await read(h);before=len(h.native.calls)
        if defect=='serializer':SET._bytes=lambda self:b''
        elif defect=='reader':GET.from_reader=classmethod(lambda cls,reader:None)
        elif defect=='alias':functions.messages.UpdateDialogFilterRequest=object()
        elif defect=='registry':wire.tlobjects[SET.CONSTRUCTOR_ID]=object()
        elif defect=='bool_reader':
            from telethon.extensions import BinaryReader
            BinaryReader.tgread_bool=lambda self:True
        elif defect=='raw_function':
            from telegram_plugin import raw_transport
            async def forged(*args,**kwargs):return True
            raw_transport.raw=forged
        elif defect=='publication_function':type(h.plugin._folder_rules_boundary).publish_frame=lambda self,*args:None
        elif defect=='older':h.plugin.core_api_version=(1,14,0)
        elif defect=='boolean':h.plugin.capabilities['folders.rules']=True
        elif defect=='truthy_preview':h.plugin.capabilities['folders.rules.preview']=1
        elif defect=='extra':h.plugin.capabilities['folders.rules']['other']=False
        elif defect=='fresh_equal_caps':h.plugin.capabilities=copy.deepcopy(h.plugin.capabilities)
        elif defect=='account_aba':h.account.params=replace(h.account.params)
        else:h.account.data['folder_rules_authority']['read_ctx'].raw_params=copy.deepcopy(h.account.data['folder_rules_authority']['raw_params'])
        assert 'error' in await h.call(rules.METHOD)
        assert len(h.native.calls)==before and not h.native.upserts
        await h.close()
    run(case())


def test_duplicate_escaped_selector_and_ancestor_never_survive_projection():
    async def case():
        h=await Harness.create();await read(h);saved=h.account.data['folder_rules_authority'];before=len(h.native.calls)
        raw=('{"jsonrpc":"2.0","id":'+str(h.next_id)+',"method":"folders.preview_rules","params":{"account_id":'+json.dumps(h.account.id)+',"folder_id":"2","folder_\\u0069d":"2"}}\n').encode()
        assert 'error' in await h.wait(await h.begin(raw=raw))
        assert not saved['valid'] and len(h.native.calls)==before
        await h.close()
    run(case())


@pytest.mark.parametrize('selector',[None,'0','1','02','-2','2147483648',2,False,'local','archive'])
def test_noncanonical_or_protected_selector_refuses_before_native_work(selector):
    async def case():
        h=await Harness.create();await read(h);before=len(h.native.calls)
        assert 'error' in await h.call(rules.READ,{'account_id':h.account.id,'folder_id':selector})
        assert len(h.native.calls)==before and h.account.data.get('folder_rules_authority') is None
        await h.close()
    run(case())


def test_old_negotiation_has_ordinary_folder_read_but_no_reviewed_rule_authority():
    async def case():
        from clear_history_native import Harness as ClearHarness
        from group_metadata_native import codec
        h=await ClearHarness.create();h.native=Native()
        async def ordinary(request):
            if type(request) is GET:return codec(h.native.definitions())
            return await h.native.ordinary(request)
        h.client.side_effect=ordinary
        assert 'folders.rules' not in h.plugin.capabilities and h.plugin.capabilities['folders'] is True
        legacy=await h.call('folders.list',{'account_id':h.account.id})
        assert 'result' in legacy and len(legacy['result']['folders'])==3,legacy
        result=await h.call(rules.READ,{'account_id':h.account.id,'folder_id':'2'})
        assert 'error' in result and not h.native.calls
        await h.close()
    run(case())


def test_held_legacy_read_uses_same_actual_lock_and_cannot_republish_after_rule_admission():
    async def case():
        from group_metadata_native import codec
        h=await Harness.create();entered,release=asyncio.Event(),asyncio.Event()
        original=h.client.side_effect
        async def ordinary(request):
            if type(request) is GET:
                entered.set();await release.wait()
                return codec(h.native.definitions())
            return await original(request)
        h.client.side_effect=ordinary
        legacy=await h.begin('folders.list',{'account_id':h.account.id});await entered.wait()
        old=h.account.data['folder_read_work']
        assert h.account.data['sync_lock'].locked()
        current=await h.begin(rules.READ)
        assert 'folder_read_work' not in h.account.data and old.get('view') is None
        assert h.account.id in h.plugin._chat_settings_pool['accounts']
        release.set()
        assert 'error' in await h.wait(legacy)
        value=await h.wait(current);assert value['result']['can_edit'] is True,value
        assert old.get('view') is None and not h.native.upserts
        assert [type(v) for v in h.native.calls]==[SELF,GET]
        assert not h.account.data['sync_lock'].locked()
        await h.close()
    run(case())


def test_legacy_manual_view_survives_its_own_rule_authority_fencing_helper():
    async def case():
        # The new fencing helper must not discard the legacy write's own view.
        h=await Harness.create();await read(h)
        from telegram_plugin import folders
        from group_metadata_native import codec
        applied=[]
        async def ordinary(request):
            if type(request) is GET:
                value=h.native.definitions()
                if applied:value.filters[1]=copy.deepcopy(applied[-1])
                return codec(value)
            if type(request) is SET:
                applied.append(copy.deepcopy(request.filter))
                return True
            return await h.native.ordinary(request)
        h.client.side_effect=ordinary
        h.native.definition_hook=lambda value:manual(value)
        result=await h.call('folders.list',{'account_id':h.account.id})
        assert 'result' in result,result
        work=h.account.data['folder_read_work'];view=work['view']
        assert view is not None and h.account.data.get('folder_rules_authority') is None
        result=await h.call('folders.rename',{'account_id':h.account.id,'folder_id':'2','title':'Renamed'})
        assert 'result' in result,result
        assert h.account.data['folder_read_work'] is work and work['view'] is None
        await h.close()
    def manual(value):
        target=value.filters[1]
        for field,_ in wire.CATEGORIES:setattr(target,field,False)
        target.exclude_muted=target.exclude_read=target.exclude_archived=False
        return value
    run(case())


@pytest.mark.parametrize('count',[0,4096])
def test_original_reference_counts_are_exact_full_vector_sizes_at_bounds(count):
    async def case():
        h=await Harness.create()
        def baseline(value):
            target=value.filters[1]
            target.include_peers=[tl.InputPeerUser(20001+i,10+i) for i in range(count)]
            target.pinned_peers=[];target.exclude_peers=[]
            return value
        h.native.definition_hook=baseline
        value=await h.call();assert value['result']['can_edit'] is True,value
        assert value['result']['folder']['reference_counts']=={'included':count,'pinned':0,'excluded':0}
        assert [type(v) for v in h.native.calls]==[SELF,GET]
        result=await h.call(rules.METHOD);assert 'result' in result,result
        assert len(h.native.upserts[0].filter.include_peers)==count
        await h.close()
    run(case())


def test_missing_original_folder_is_not_an_empty_supported_result():
    async def case():
        h=await Harness.create()
        value=await h.call(rules.READ,{'account_id':h.account.id,'folder_id':'4'})
        assert value['error']['data']['code']=='NOT_FOUND',value
        assert h.account.data.get('folder_rules_authority') is None and not h.native.upserts
        await h.close()
    run(case())


def test_expired_unused_proof_is_revoked_without_new_request_and_cannot_renew():
    async def case():
        h=await Harness.create();await read(h);saved=h.account.data['folder_rules_authority']
        original_expiry=saved['expires'];rules.expire(saved)
        assert not saved['valid'] and h.account.data.get('folder_rules_authority') is None
        assert saved['expires']==original_expiry and proofs.proof_count(h.plugin)==0
        before=len(h.native.calls);assert 'error' in await h.call(rules.METHOD)
        assert len(h.native.calls)==before and not h.native.upserts
        await h.close()
    run(case())


@pytest.mark.parametrize('defect',['over4096','over_total','over128','entity_bound','title_bound','self_hash'])
def test_original_resource_and_reference_bounds_refuse_without_truncation(defect):
    async def case():
        h=await Harness.create()
        def changed(value):
            target=value.filters[1]
            if defect=='over4096':target.include_peers=[tl.InputPeerUser(i+20001,i+10) for i in range(4097)]
            elif defect=='over_total':
                value.filters=[tl.DialogFilter(i+2,tl.TextWithEntities('Synthetic',[]),[],
                    [tl.InputPeerUser(k+20001,k+10) for k in range(4096)],[],contacts=True) for i in range(5)]
            elif defect=='over128':value.filters=[tl.DialogFilterDefault() for _ in range(129)]
            elif defect=='entity_bound':target.title.entities=[tl.MessageEntityCustomEmoji(0,1,123) for _ in range(1025)]
            elif defect=='title_bound':target.title=tl.TextWithEntities('X'*4097,[])
            else:target.include_peers=[tl.InputPeerUser(100,2)]
            return value
        h.native.definition_hook=changed
        value=await h.call();assert 'error' in value,value
        assert not h.native.upserts and h.account.data.get('folder_rules_authority') is None
        await h.close()
    run(case())


def test_complete_128_known_definitions_preserve_all_siblings_without_hydration():
    async def case():
        h=await Harness.create()
        def baseline(value):
            value.filters.extend(tl.DialogFilter(i,tl.TextWithEntities('Synthetic '+str(i),[]),[],
                [tl.InputPeerUser(17,77)],[],contacts=True) for i in range(4,129))
            return value
        h.native.definition_hook=baseline
        value=await h.call();assert value['result']['can_edit'] is True,value
        assert len(h.native.definitions().filters)==128
        result=await h.call(rules.METHOD);assert 'result' in result,result
        assert [type(v) for v in h.native.calls]==[SELF,GET,SELF,GET,SET]
        assert len(h.native.upserts)==1 and not h.native.ordinary_calls
        await h.close()
    run(case())
