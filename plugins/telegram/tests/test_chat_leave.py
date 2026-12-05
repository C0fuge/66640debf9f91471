"""Original Native leave regression sources. Execute only in isolated Actions."""
import asyncio
import copy
import json
from dataclasses import replace
import pytest
from contact_hub_sdk import current_request, errors as rpc, types as dto
from contact_hub_sdk.transport import encode_frame
from telethon import functions, types as tl
from native_case import run
from chat_leave_native import Harness,Native,BASIC,CHANNEL,SELF,FULL,CHANNEL_FULL,PARTICIPANT
from telegram_plugin import chat_leave as leave,chat_leave_wire as wire,group_member_invite as proofs


async def read_authority(h):
    view=await h.call();m=metadata(view)
    assert m['can_leave'] is True and m['kind']==h.native.kind
    assert type(m['read_id']) is int and m['read_id']==view['id']
    assert type(m['proof_id']) is str and len(m['proof_id'])==64
    assert h.review_tuple=={k:m[k] for k in ('proof_id','read_id')}
    return view


@pytest.mark.parametrize('defect',['none','missing_inviter','missing_self'])
def test_original_synthetic_self_admin_shared_flag_pair_roundtrips_or_rejects(defect):
    from telethon.extensions import BinaryReader
    native=Native('supergroup');native.role='admin';row=native.membership_row()
    assert row.user_id==native.own.id and row.promoted_by==row.inviter_id==17 and row.is_self is True
    if defect=='missing_inviter':row.inviter_id=None
    elif defect=='missing_self':row.is_self=None
    if defect!='none':
        with pytest.raises(AssertionError,match='is_self, inviter_id'):bytes(row)
    else:
        raw=bytes(row)
        assert int.from_bytes(raw[4:8],'little')==2
        decoded=BinaryReader(raw).tgread_object()
        assert type(decoded) is tl.ChannelParticipantAdmin and decoded.is_self is True
        assert decoded.user_id==native.own.id and decoded.inviter_id==decoded.promoted_by==17
        assert decoded.can_edit is False and decoded.rank is None and decoded.admin_rights.other is True
        assert wire.validate(decoded) is decoded and bytes(decoded)==raw


@pytest.mark.parametrize('cls',[tl.ChatAdminRights,tl.ChatBannedRights])
@pytest.mark.parametrize('defect',['constructor','registry','hook','hook_code','original_code','original_closure'])
def test_original_rights_decoder_hook_and_generated_implementation_remain_pinned(cls,defect):
    async def case():
        # Isolated child: every mutation below is confined to this native case.
        h=await Harness.create()
        record=next(row for row in wire._RIGHTS_READERS if row[0] is cls)
        _,attr,hook,code,cells,original,original_code=record
        assert wire._rights_pinned() and wire.pinned()
        assert wire._fn(cls.from_reader) is hook and original.__self__ is cls
        assert wire._source_implementation(cls,'from_reader') is original
        await read_authority(h);before=len(h.native.calls)
        if defect=='constructor':cls.CONSTRUCTOR_ID^=1
        elif defect=='registry':wire.tlobjects[cls.CONSTRUCTOR_ID]=object()
        elif defect=='hook':
            cls.from_reader=classmethod(lambda cls,reader:None)
        elif defect=='hook_code':
            # Keep the original free-variable signature while replacing code.
            def replacement(original):
                def changed(cls,reader):return original(reader)
                return changed
            hook.__code__=replacement(original).__code__
        elif defect=='original_code':
            def changed(cls,reader):return None
            wire._fn(original).__code__=changed.__code__
        else:cells[0].cell_contents=None
        assert not wire.pinned()
        result=await h.call(leave.METHOD)
        assert 'error' in result and len(h.native.calls)==before and not h.native.leaves
        await h.close()
    run(case())


@pytest.mark.parametrize('index',[0,1,2])
@pytest.mark.parametrize('defect',['function','code'])
def test_original_custom_message_constructors_cannot_be_substituted_after_review(index,defect):
    async def case():
        h=await Harness.create();await read_authority(h);before=len(h.native.calls)
        cls,fn,_,_=wire._MESSAGE_CONSTRUCTORS[index]
        def changed(self,*args,**kwargs):pass
        if defect=='function':cls.__init__=changed
        else:fn.__code__=changed.__code__
        assert not wire.pinned()
        result=await h.call(leave.METHOD)
        assert 'error' in result and len(h.native.calls)==before and not h.native.leaves
        await h.close()
    run(case())


@pytest.mark.parametrize('service',[False,True])
@pytest.mark.parametrize('defect',['none','extra','private_state','unused_public','peer','sender','broadcast'])
def test_original_received_message_and_service_require_exact_detached_constructor_state(service,defect):
    from telethon.extensions import BinaryReader
    from stub import NOW
    cls=tl.MessageService if service else tl.Message
    args={'id':7,'peer_id':tl.PeerChat(81),'date':NOW,'from_id':tl.PeerUser(17)}
    if service:args['action']=tl.MessageActionChatDeleteUser(100)
    else:args['message']='Synthetic only'
    raw=bytes(cls(**args));value=BinaryReader(raw).tgread_object()
    assert type(value) is cls and wire.pinned()
    if defect=='extra':value.unexpected=None
    elif defect=='private_state':value._client=object()
    elif defect=='unused_public':setattr(value,'message' if service else 'action','detached extra')
    elif defect=='peer':value._chat_peer=tl.PeerChat(81)
    elif defect=='sender':value._sender_id=18
    elif defect=='broadcast':value._broadcast=True
    if defect=='none':assert wire.validate(value) is value and bytes(value)==raw
    else:
        with pytest.raises(rpc.Unavailable):wire.validate(value)


@pytest.mark.parametrize('kind',['admin','banned'])
@pytest.mark.parametrize('defect',['none','constructed','stolen','extra','mutated','nonbool','unknown_bit'])
def test_original_rights_bytes_accept_only_exact_received_provenance(kind,defect):
    import struct
    from telethon.extensions import BinaryReader
    from telegram_plugin import permissions_wire
    cls=tl.ChatAdminRights if kind=='admin' else tl.ChatBannedRights
    marker='_ch_admin_permissions_wire' if kind=='admin' else '_ch_permissions_wire'
    mask=1<<31 if defect=='unknown_bit' else 1<<5
    raw=struct.pack('<II',cls.CONSTRUCTOR_ID,mask)+(struct.pack('<i',0) if kind=='banned' else b'')
    value=BinaryReader(raw).tgread_object()
    assert wire._rights_pinned()
    if defect=='constructed':value=cls() if kind=='admin' else cls(0)
    elif defect=='stolen':
        other=BinaryReader(raw).tgread_object();setattr(other,marker,getattr(value,marker));value=other
    elif defect=='extra':value.unexpected=False
    elif defect=='mutated':setattr(value,'invite_users' if kind=='admin' else 'send_games',False)
    elif defect=='nonbool':setattr(value,'invite_users' if kind=='admin' else 'send_games',1)
    if defect=='none':
        evidence=permissions_wire.admin_evidence(value) if kind=='admin' else permissions_wire.evidence(value)
        assert evidence is not None and wire.validate(value) is value and bytes(value)==raw
    else:
        with pytest.raises(rpc.Unavailable):wire.validate(value)


def metadata(result):
    assert 'result' in result,result
    return result['result']['conversation']['ext']['telegram']['chat_leave']


def unknown(result):
    assert 'result' not in result and result['error']['data']['outcome']=='unknown',result
    assert result['error']['data']['retry_safe'] is False


@pytest.mark.parametrize('kind',['basicGroup','supergroup','broadcast'])
@pytest.mark.parametrize('role',['member','admin'])
@pytest.mark.parametrize('combined',[False,True])
def test_original_self_membership_and_single_corresponding_mutation(kind,role,combined):
    async def case():
        h=await Harness.create(kind);h.native.role=role;h.native.combined=combined
        view=await h.call();m=metadata(view)
        assert set(m)=={'version','can_leave','kind','peer_label','proof_id','read_id'}
        assert m['can_leave'] is True and m['kind']==kind and m['peer_label']==h.native.title
        assert m['read_id']==view['id'] and len(m['proof_id'])==64
        assert h.plugin._chat_leave_boundary.reads[view['id']]['snapshot'].role==role
        old=copy.deepcopy(h.review_tuple);before=len(h.native.calls)
        result=await h.call(leave.METHOD)
        assert result['result']=={'chat_leave':{'version':1,**old}}
        assert len(h.native.leaves)==1
        req=h.native.leaves[0]
        assert type(req) is (BASIC if kind=='basicGroup' else CHANNEL)
        if kind=='basicGroup':
            assert req.revoke_history is False and type(req.user_id) is tl.InputUserSelf
            # Constructor + flags. No revoke_history flag was serialized.
            assert int.from_bytes(h.native.leave_bytes[0][4:8],'little')==0
            assert not h.native.photo_role_reads and not h.native.leave_role_reads
        else:
            assert type(req.channel) is tl.InputChannel and req.channel==tl.InputChannel(81,77)
            assert len(h.native.leave_role_reads)==2
            assert all(type(r.channel) is tl.InputChannel and r.channel==req.channel
                and type(r.participant) is tl.InputPeerSelf for r in h.native.leave_role_reads)
            assert len(h.native.photo_role_reads)==(1 if kind=='supergroup' else 0)
            assert all(type(r.participant) is tl.InputPeerUser
                and r.participant==tl.InputPeerUser(h.native.own.id,h.native.own.access_hash) for r in h.native.photo_role_reads)
            assert 'group_photo' not in view['result']['conversation']['ext']['telegram']
        assert sum(type(r) in (BASIC,CHANNEL) for r in h.native.calls[before:])==1
        assert not any(type(r) in (functions.messages.DeleteHistoryRequest,functions.channels.DeleteHistoryRequest,
            functions.messages.DeleteChatRequest,functions.channels.DeleteChannelRequest,functions.channels.EditBannedRequest) for r in h.native.calls)
        assert not h.plugin._chat_settings_pool['accounts'] and not h.account.data['sync_lock'].locked()
        assert h.sender._updates_queue.empty()
        h.account.conversations_upsert.assert_not_awaited()
        h.client.get_me.assert_not_awaited();h.client.get_input_entity.assert_not_awaited()
        again=await h.call(leave.METHOD,{'account_id':h.account.id,'chat_id':h.native.chat_id,'delete':False,'review':old})
        assert 'error' in again and len(h.native.leaves)==1
        await h.close()
    run(case())


@pytest.mark.parametrize('kind',['basicGroup','supergroup','broadcast'])
@pytest.mark.parametrize('change',['title','self','role','peer'])
def test_fresh_original_preflight_changes_cannot_dispatch(kind,change):
    async def case():
        h=await Harness.create(kind);await read_authority(h)
        if change=='title':h.native.title='Other original'
        elif change=='self':h.native.own.access_hash=2
        elif change=='role':h.native.role='admin'
        else:
            h.native.entity_hook=lambda row:(setattr(row,'id',82) or row)
        result=await h.call(leave.METHOD)
        assert 'error' in result and not h.native.leaves
        await h.close()
    run(case())


@pytest.mark.parametrize('value',[None,True,0,1,'false',{},[]])
def test_delete_must_be_original_explicit_false_before_any_mutation(value):
    async def case():
        h=await Harness.create();await read_authority(h);before=len(h.native.calls)
        p=h.intent(leave.METHOD);p['delete']=value
        result=await h.call(leave.METHOD,p)
        assert 'error' in result and len(h.native.calls)==before and not h.native.leaves
        await h.close()
    run(case())


@pytest.mark.parametrize('variant',['missing_delete','extra','topic','duplicate_delete','escaped_review','duplicate_params','foreign_tuple'])
def test_closed_original_final_and_duplicate_fields_never_reach_sender(variant):
    async def case():
        h=await Harness.create();await read_authority(h);p=h.intent(leave.METHOD);before=len(h.native.calls)
        if variant=='missing_delete':p.pop('delete')
        elif variant=='extra':p['force']=True
        elif variant=='topic':p['topic_id']=None
        elif variant=='foreign_tuple':p['review']['read_id']+=1
        if variant in ('duplicate_delete','escaped_review','duplicate_params'):
            raw=json.dumps({'jsonrpc':'2.0','id':h.next_id,'method':leave.METHOD,'params':p})
            if variant=='duplicate_delete':raw=raw.replace('"delete": false','"delete": true,"delete": false')
            elif variant=='escaped_review':raw=raw.replace('"review":','"rev\\u0069ew":null,"review":')
            else:raw=raw.replace('"params":','"params":{},"params":')
            assert raw!=json.dumps({'jsonrpc':'2.0','id':h.next_id,'method':leave.METHOD,'params':p})
            result=await h.wait(await h.begin(leave.METHOD,p,raw=raw.encode()))
        else:result=await h.call(leave.METHOD,p)
        assert 'error' in result and len(h.native.calls)==before and not h.native.leaves
        await h.close()
    run(case())


@pytest.mark.parametrize('kind,field,value',[
    ('basicGroup','creator',True),('basicGroup','left',True),('basicGroup','deactivated',True),
    ('basicGroup','migrated_to',tl.InputChannel(90,99)),('supergroup','creator',True),
    ('supergroup','left',True),('supergroup','forum',True),('supergroup','gigagroup',True),
    ('supergroup','monoforum',True),('supergroup','linked_community_id',99),('broadcast','creator',True),
])
def test_unsupported_peer_never_issues_leave_authority(kind,field,value):
    async def case():
        h=await Harness.create(kind)
        h.native.entity_hook=lambda row:(setattr(row,field,value) or row)
        result=await h.call()
        if 'result' in result:
            m=metadata(result);assert m==leave.unavailable_metadata()
        else:assert 'error' in result
        assert not h.native.leaves
        await h.close()
    run(case())


@pytest.mark.parametrize('variant',['raw_invalid','raw_scope','direct','new_read','retained_id'])
def test_all_original_admissions_invalidate_old_tuple_without_adopting_equal_observation(variant):
    async def case():
        h=await Harness.create();view=await read_authority(h);old=copy.deepcopy(h.review_tuple)
        saved=h.plugin._chat_leave_boundary.reads[view['id']]
        if variant=='raw_invalid':await h.call('contacts.info',{'account_id':h.account.id,'user_id':None})
        elif variant=='raw_scope':
            raw=json.dumps({'jsonrpc':'2.0','id':h.next_id,'method':'contacts.info','params':{'account_id':h.account.id,'user_id':None}})
            raw=raw.replace('"account_id":','"account_id":"other","account_id":')
            await h.wait(await h.begin('contacts.info',raw=raw.encode()))
        elif variant=='new_read':await h.call()
        elif variant=='retained_id':
            await h.conn._dispatch(encode_frame({'jsonrpc':'2.0','id':view['id'],'method':'ping','params':{}}))
        else:
            intent=dto.ChatsLeaveParams(account_id=h.account.id,chat_id=h.native.chat_id,delete=False)
            assert current_request() is None and intent.review is None and saved['valid'] is True
            generation=h.account.data['chat_leave_generation'];before=len(h.native.calls)
            with pytest.raises(rpc.Unavailable,match='Review the original joined peer again'):
                await h.plugin.leave_chat(h.account,intent)
            assert h.account.data['chat_leave_generation']>generation
            assert len(h.native.calls)==before and not h.native.leaves
        assert saved['valid'] is False
        result=await h.call(leave.METHOD,{'account_id':h.account.id,'chat_id':h.native.chat_id,'delete':False,'review':old})
        assert 'error' in result and not h.native.leaves
        await h.close()
    run(case())


@pytest.mark.parametrize('variant',['short','too_long','trailing','wrong_type','rpc_error'])
def test_only_genuine_bounded_original_updates_acknowledges_no_other_frame_or_error(variant):
    async def case():
        h=await Harness.create();await read_authority(h)
        if variant=='rpc_error':h.native.reject=(400,'USER_NOT_PARTICIPANT')
        elif variant=='too_long':h.native.ack_hook=lambda value:tl.UpdatesTooLong()
        elif variant=='short':h.native.ack_hook=lambda value:tl.UpdateShort(tl.UpdateChannel(81),value.date)
        elif variant=='trailing':h.native.ack_hook=lambda value:bytes(value)+b'junk'
        else:h.native.ack_hook=lambda value:tl.messages.AffectedHistory(1,1,0)
        result=await h.call(leave.METHOD);unknown(result)
        assert len(h.native.leaves)==1
        assert not h.plugin._chat_settings_pool['accounts']
        receipt=h.plugin._chat_leave_receipts[h.review_tuple['proof_id']]
        assert receipt['status']=='unknown' and receipt['expires'] is None
        await h.close()
    run(case())


def test_actual_caller_loss_holds_original_sender_lane_and_lock_until_its_real_result():
    async def case():
        h=await Harness.create();await read_authority(h)
        entered,release=asyncio.Event(),asyncio.Event()
        async def hold(request):
            if type(request) is BASIC:entered.set();await release.wait()
        h.native.before=hold
        rid=await h.begin(leave.METHOD);await entered.wait()
        task,ctx=h.conn._inflight[rid];ctx._cancel.set();task.cancel()
        for _ in range(8):await asyncio.sleep(0)
        assert rid not in h.responses and h.plugin._chat_settings_pool['accounts']=={h.account.id}
        assert h.account.data['sync_lock'].locked()
        receipt=h.plugin._chat_leave_receipts[h.review_tuple['proof_id']]
        assert receipt['status']=='pending'
        release.set();unknown(await h.wait(rid))
        assert len(h.native.leaves)==1 and not h.plugin._chat_settings_pool['accounts']
        assert receipt['status']=='unknown'
        await h.close()
    run(case())


def test_combined_settings_capacity_false_metadata_and_metadata_only_review_wait():
    async def case():
        h=await Harness.create();view=await read_authority(h);m=metadata(view)
        saved=h.plugin._chat_leave_boundary.reads[view['id']]
        assert saved['expires']==saved['started']+60
        assert 'job' not in saved and 'identities' in saved['owner']
        assert not h.plugin._chat_settings_pool['tasks'] and not h.plugin._chat_settings_pool['accounts']
        assert not h.account.data['sync_lock'].locked()
        leave.expire(saved);proofs.revoke_proofs(h.account.data.get('chat_settings_work'))
        h.plugin._chat_leave_receipts={str(n):{'status':'unknown','expires':None} for n in range(64)}
        assert proofs.proof_count(h.plugin)==64
        value=await h.call();assert metadata(value)==leave.unavailable_metadata()
        assert len(h.plugin._chat_leave_receipts)==64 and not h.native.leaves
        await h.close()
    run(case())


def test_legacy_getter_topic_shape_retains_clear_metadata_without_leave_proof():
    async def case():
        h=await Harness.create()
        result=await h.call(leave.READ,{'account_id':h.account.id,'chat_id':h.native.chat_id,'topic_id':None})
        assert 'result' in result
        namespace=result['result']['conversation']['ext']['telegram']
        assert 'clear_history' in namespace and 'chat_leave' not in namespace
        assert not h.native.leaves
        await h.close()
    run(case())


def test_foreign_rpc_result_with_equal_updates_cannot_settle_held_original_leave():
    async def case():
        import struct
        from types import SimpleNamespace
        from telethon.extensions import BinaryReader
        from stub import NOW
        h=await Harness.create();await read_authority(h);entered,release=asyncio.Event(),asyncio.Event()
        async def hold(request):
            if type(request) is BASIC:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(leave.METHOD);await entered.wait()
        foreign=BinaryReader(struct.pack('<Iq',0xf35c6d01,2**50)+bytes(tl.Updates([],[],[],NOW,1))).tgread_object()
        h.local_connection.incoming.put_nowait(SimpleNamespace(obj=foreign,msg_id=2**50+1000))
        for _ in range(8):await asyncio.sleep(0)
        assert rid not in h.responses and h.account.id in h.plugin._chat_settings_pool['accounts']
        assert h.plugin._chat_leave_receipts[h.review_tuple['proof_id']]['status']=='pending'
        release.set();result=await h.wait(rid)
        assert result['result']=={'chat_leave':{'version':1,**h.review_tuple}}
        assert len(h.native.leaves)==1
        await h.close()
    run(case())


def test_provisional_read_revocation_cannot_publish_after_its_held_original_self_read():
    async def case():
        h=await Harness.create();entered,release=asyncio.Event(),asyncio.Event()
        async def hold(request):
            if type(request) is SELF:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin();await entered.wait()
        saved=h.plugin._chat_leave_boundary.reads[rid]
        other=await h.call('contacts.info',{'account_id':h.account.id,'user_id':None})
        assert 'error' in other and saved['valid'] is False
        assert rid not in h.responses and h.account.id in h.plugin._chat_settings_pool['accounts']
        release.set();result=await h.wait(rid)
        assert 'error' in result and not h.native.leaves
        assert not h.plugin._chat_settings_pool['accounts']
        await h.close()
    run(case())


def test_four_actual_getter_jobs_share_existing_pool_and_caller_loss_does_not_release_them():
    async def case():
        from contact_hub_sdk import Account
        h=await Harness.create();entered,release=asyncio.Event(),asyncio.Event();accounts=[];rids=[]
        for index in range(5):
            account=Account(h.plugin,replace(h.account.params,account_id='synthetic-leave-'+str(index)))
            account.data={**h.account.data,'sync_lock':asyncio.Lock()};account.state='connected'
            account._accepted=True;account._accepted_ev.set();h.plugin.accounts[account.id]=account;accounts.append(account)
        async def hold(request):
            if type(request) is SELF:entered.set();await release.wait()
        h.native.before=hold
        for account in accounts[:4]:rids.append(await h.begin(leave.READ,{'account_id':account.id,'chat_id':h.native.chat_id}))
        await entered.wait()
        for _ in range(8):await asyncio.sleep(0)
        assert len(h.plugin._chat_settings_pool['accounts'])==4 and len(h.plugin._chat_settings_pool['tasks'])==4
        fifth=await h.call(leave.READ,{'account_id':accounts[4].id,'chat_id':h.native.chat_id})
        assert 'error' in fifth
        originals=[h.conn._inflight[rid] for rid in rids]
        for task,ctx in originals:ctx._cancel.set();task.cancel()
        for _ in range(8):await asyncio.sleep(0)
        assert len(h.plugin._chat_settings_pool['accounts'])==4
        release.set();await asyncio.gather(*(task for task,ctx in originals),return_exceptions=True)
        assert not h.plugin._chat_settings_pool['accounts'] and not h.plugin._chat_settings_pool['tasks']
        await h.close()
    run(case())


@pytest.mark.parametrize('completion',['local_error','local_result'])
def test_unmarked_sdk_completion_retains_original_transport_workers_until_actual_join(completion):
    async def case():
        from telegram_plugin import raw_transport
        h=await Harness.create();await read_authority(h);entered,release=asyncio.Event(),asyncio.Event()
        async def hold(request):
            if type(request) is BASIC:entered.set();await release.wait()
        h.native.before=hold;rid=await h.begin(leave.METHOD);await entered.wait()
        original=h.conn._inflight[rid];future=h.sent_states[-1].future
        if completion=='local_error':future.set_exception(OSError('Synthetic local receive loss'))
        else:future.set_result(raw_transport.Received(object()))
        h.conn._done_reading=True;original[0].cancel();release.set()
        for _ in range(8):await asyncio.sleep(0)
        assert h.conn._inflight[rid] is original and rid not in h.responses
        assert h.account.id in h.plugin._chat_settings_pool['accounts'] and h.account.data['sync_lock'].locked()
        for worker in h.transport_tasks:worker.cancel()
        await asyncio.gather(*h.transport_tasks,return_exceptions=True)
        await asyncio.gather(original[0],return_exceptions=True)
        assert not h.plugin._chat_settings_pool['accounts'] and not h.account.data['sync_lock'].locked()
        await h.close()
    run(case())


@pytest.mark.parametrize('variant',['older','truthy_get','boolean_leave','bad_kind_order','fresh_equal_caps','handler','boundary'])
def test_original_version_declarations_and_installed_handler_identity_cannot_be_substituted(variant):
    async def case():
        h=await Harness.create();await read_authority(h);before=len(h.native.calls)
        if variant=='older':h.plugin.core_api_version=(1,12,0)
        elif variant=='truthy_get':h.plugin.capabilities['chat.get']=1
        elif variant=='boolean_leave':h.plugin.capabilities['chat.leave']=True
        elif variant=='bad_kind_order':h.plugin.capabilities['chat.leave']['kinds'].reverse()
        elif variant=='fresh_equal_caps':h.plugin.capabilities=copy.deepcopy(h.plugin.capabilities)
        elif variant=='handler':
            h.plugin._handlers=dict(h.plugin._handlers);h.plugin._handlers[leave.METHOD]='chats_get'
        else:h.conn._dispatch=h.plugin._chat_leave_boundary.original
        if variant!='fresh_equal_caps':assert leave.supported(h.plugin) is False
        result=await h.call(leave.METHOD)
        assert 'error' in result and len(h.native.calls)==before and not h.native.leaves
        await h.close()
    run(case())
