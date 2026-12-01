import assert from "node:assert/strict";
import test from "node:test";
import type { AccountSummary,ChatSummary,CoreClient,GroupPermissionsView,PluginSummary,ThreadKey } from "../src/core";
import { groupPermissionKeys,groupPermissionsAccess,groupPermissionsSession,validGroupPermissions,validPermissionPatch } from "../src/components/groups/groupPermissions";
import { groupActionLedger } from "../src/components/groups/groupActionLedger";
import { groupMetadataSession } from "../src/components/groups/groupMetadata";
import { groupSlowModeSession } from "../src/components/groups/groupSlowMode";
import { groupInviteLinkSession } from "../src/components/groups/groupInviteLink";
import { flagSession } from "../src/components/chatFlags";
import { chatSettingsWork } from "../src/components/chatSettingsWork";
const thread:ThreadKey={accountId:"account",chatId:"group",topicId:null},keys=["invite_users","pin_messages","change_info"];
const account:AccountSummary={accountId:"account",pluginId:"plugin",label:"Fixture account",enabled:true,phase:"running",state:"connected",reconnecting:false};
const plugin:PluginSummary={pluginId:"plugin",name:"Fixture",brandColor:null,phase:"running",capabilities:{"chat.get":{},"group.permissions":{keys}},authMethods:[],settingsSchema:null};
const row:ChatSummary={thread,title:"Cached title",kind:"supergroup",archived:false,pinned:false,muted:null,canPost:true,isForum:true,unreadCount:0,markedUnread:null,lastMessageAt:null,lastMessagePreview:null,lastMessageKind:null};
const access={read:true,set:true,keys},core=(methods:Partial<CoreClient>)=>methods as CoreClient;
const view=(patch:Partial<GroupPermissionsView>={}):GroupPermissionsView=>({thread:{...thread},context:"original-permissions-proof",title:"Fresh <group> & title",kind:"supergroup",permissions:{invite_users:true,pin_messages:false,change_info:false},keys:[...keys],canSet:true,...patch});
function session(client:CoreClient,target=thread,allowed=()=>access){const state=groupPermissionsSession(client,target,allowed);state.activate();return state;}

test("exact capability object and original advertised order; no sibling feature capability grants permission authority",()=>{
  const client=core({readGroupPermissions:async()=>view(),setGroupPermissions:async()=>null});assert.deepEqual(groupPermissionsAccess(client,account,plugin,row),access);
  assert.equal(groupPermissionKeys([...keys].reverse()),true);assert.equal(groupPermissionKeys(["invite_users","invite_users","change_info"]),false);
  for(const cap of [true,false,null,{}, {keys:keys.slice(1)},{keys:[...keys,"send_messages"]},{keys:["invite_users","pin_messages",true]},{keys,extra:true}]){
    const result=groupPermissionsAccess(client,account,{...plugin,capabilities:{"chat.get":true,"group.edit":true,"group.permissions":cap} as PluginSummary["capabilities"]},row);
    assert.equal(result.set,false);assert.deepEqual(result.keys,[]);
  }
  const reversed=[...keys].reverse();assert.deepEqual(groupPermissionsAccess(client,account,{...plugin,capabilities:{...plugin.capabilities,"group.permissions":{keys:reversed}}},row).keys,reversed);
  for(const changed of [{...row,kind:"private"},{...row,kind:"channel"},{...row,thread:{...thread,topicId:"topic"}},{...row,thread:{...thread,accountId:"foreign"}},{...row,thread:{...thread,chatId:"local:chat"}}])assert.equal(groupPermissionsAccess(client,account,plugin,changed).read,false);
  for(const changed of [{...account,reconnecting:true},{...account,enabled:false},{...account,state:"disconnected"},{...account,phase:"stopped" as AccountSummary["phase"]},{...account,pluginId:"other"}])assert.equal(groupPermissionsAccess(client,changed,plugin,row).read,false);
  assert.equal(groupPermissionsAccess(core({}),account,plugin,row).read,false);assert.equal(groupPermissionsAccess(client,account,{...plugin,capabilities:{"group.permissions":{keys}}},row).read,false);
});
test("all required DTO fields; exact three literal booleans or unknown, known false never becomes unknown",()=>{
  assert.equal(validGroupPermissions(view(),thread),true);
  assert.equal(validGroupPermissions(view({permissions:{invite_users:false,pin_messages:false,change_info:false},context:null,canSet:false}),thread),true);
  assert.equal(validGroupPermissions(view({permissions:null,title:null,kind:null,context:null,canSet:false,keys:[]}),thread),true);
  for(const field of Object.keys(view())){const malformed:Record<string,unknown>={...view()};delete malformed[field];assert.equal(validGroupPermissions(malformed,thread),false,field);}
  for(const patch of [{permissions:{}},{permissions:{invite_users:true}},{permissions:{invite_users:1,pin_messages:false,change_info:true}},{permissions:{invite_users:null,pin_messages:false,change_info:true}},
    {permissions:{invite_users:true,pin_messages:false,change_info:true,send_messages:true}},{permissions:null},{title:null},{kind:"broadcast"},{context:null},{canSet:false},{keys:[]},
    {keys:["invite_users","invite_users","change_info"]},{thread:{...thread,topicId:"topic"}},{extra:"private"},{title:"\0"},{title:String.fromCharCode(0xd800)},{title:"x".repeat(32*1024+1)}])assert.equal(validGroupPermissions({...view(),...patch},thread),false);
  for(const patch of [{invite_users:false},{pin_messages:true,change_info:false},{invite_users:true,pin_messages:false,change_info:false}])assert.equal(validPermissionPatch(patch),true);
  for(const patch of [{},null,[],{invite_users:0},{invite_users:undefined},{inviteUsers:true},{send_media:true},{until_date:0}])assert.equal(validPermissionPatch(patch),false);
});
test("pure explicit read, exact partial patch, frozen review/receipt and no optimistic map or automatic proof reissue",async()=>{
  let reads=0;const writes:unknown[]=[],client=core({readGroupPermissions:async()=>{++reads;return view();},setGroupPermissions:async params=>{writes.push(params);return null;}}),state=session(client);
  assert.equal(reads,0);assert.equal(state.review(),null);await state.read();assert.equal(state.snapshot().view?.permissions?.pin_messages,false);assert.equal(state.review(),null);
  state.edit("pin_messages",true);const action=state.review()!;assert.equal(Object.isFrozen(action),true);assert.equal(Object.isFrozen(action.permissions),true);assert.deepEqual(action.permissions,{pin_messages:true});
  await state.perform({...action,targetTitle:"Cached title"});assert.equal(writes.length,0);await state.perform(action);
  assert.deepEqual(writes,[{thread,context:"original-permissions-proof",permissions:{pin_messages:true}}]);assert.equal(reads,1);assert.equal(state.snapshot().stale,true);assert.equal(state.snapshot().view?.context,null);
  assert.deepEqual(state.snapshot().view?.permissions,{invite_users:true,pin_messages:false,change_info:false});assert.deepEqual(state.snapshot().draft,{pin_messages:true});
  const receipt=state.snapshot().receipts[0];assert.equal(Object.isFrozen(receipt.permissions),true);assert.throws(()=>{(receipt.permissions as {pin_messages?:boolean}).pin_messages=false;});assert.throws(()=>{receipt.targetLabel="Changed";});
  assert.equal(receipt.targetLabel,"Fresh <group> & title");assert.equal(receipt.phase,"acknowledged");await state.perform(action);assert.equal(writes.length,1);
  await state.read();await state.perform(action);assert.equal(writes.length,1,"new read does not reauthorize old review even when the target and patch match");state.dispose();
});
test("an earlier immutable review cannot move to another account, group, topic or remounted session",async()=>{
  const client=core({readGroupPermissions:async params=>view({thread:params.thread})}),original=session(client);await original.read();original.edit("pin_messages",true);const oldReview=original.review()!;original.dispose();
  const returned=session(client);await returned.read();assert.ok(returned.review());assert.equal(returned.canSubmit(oldReview),false);returned.dispose();
  const other=session(client,{accountId:"other",chatId:"other-group",topicId:null});await other.read();other.edit("pin_messages",true);assert.ok(other.review());assert.equal(other.canSubmit(oldReview),false);other.dispose();
});
test("readonly raw-evidence/authority observations keep known restrictions; failed/malformed/expired reads revoke authority and preserve local drafts",async()=>{
  let result:unknown=view();const state=session(core({readGroupPermissions:async()=>result as GroupPermissionsView}));await state.read();state.edit("invite_users",false);assert.ok(state.review());
  result=view({context:null,canSet:false});await state.read();assert.equal(state.snapshot().view?.permissions?.pin_messages,false);assert.equal(state.review(),null);assert.deepEqual(state.snapshot().draft,{invite_users:false});
  result=view({context:null,canSet:false,permissions:null,title:null,kind:null});await state.read();assert.equal(state.snapshot().view?.permissions,null);
  result={...view(),permissions:{invite_users:true}};await state.read();assert.equal(state.snapshot().stale,true);assert.equal(state.snapshot().view?.context,null);
  result=view({keys:[...keys].reverse()});await state.read();assert.equal(state.review(),null,"capability order drift cannot authorize a review");
  const originalNow=Date.now;try{let now=originalNow();Date.now=()=>now;result=view();await state.read();assert.ok(state.review());now+=60_000;assert.equal(state.review(),null);assert.deepEqual(state.snapshot().draft,{invite_users:false});}finally{Date.now=originalNow;state.dispose();}
  let finish!:(value:GroupPermissionsView)=>void;const late=session(core({readGroupPermissions:()=>new Promise(resolve=>{finish=resolve;})})),read=late.read();late.invalidate(true);finish(view());await read;assert.equal(late.snapshot().view,null);late.dispose();
});
test("TTL begins at read admission, including transport delay, and expired late responses cannot create authority",async()=>{
  const originalNow=Date.now;let finish!:(value:GroupPermissionsView)=>void;let now=originalNow();Date.now=()=>now;
  const state=session(core({readGroupPermissions:()=>new Promise(resolve=>{finish=resolve;})}));try{const read=state.read();now+=60_001;finish(view());await read;assert.equal(state.snapshot().view,null);assert.equal(state.snapshot().stale,true);}finally{state.dispose();Date.now=originalNow;}
});
test("pending attempt and immutable submitted patch survive remount A-B-A; unknown remains after read and needs separate new intent",async()=>{
  let finish!:(value:null)=>void,reads=0,writes=0;const client=core({readGroupPermissions:async()=>{++reads;return view();},setGroupPermissions:()=>{++writes;return new Promise(resolve=>{finish=resolve;});}}),original=session(client);
  await original.read();original.edit("pin_messages",true);const action=original.review()!,pending=original.perform(action);original.dispose();
  const beta=session(client,{accountId:"other",chatId:"other",topicId:null}),returned=session(client);assert.equal(returned.snapshot().busy,true);assert.deepEqual(returned.snapshot().draft,{pin_messages:true});
  await returned.read();assert.equal(reads,1);assert.equal(writes,1);assert.deepEqual(returned.snapshot().receipts[0].permissions,{pin_messages:true});finish(null);await pending;
  assert.equal(returned.snapshot().receipts[0].phase,"unknown");await returned.read();assert.equal(returned.snapshot().receipts[0].phase,"unknown");const next=returned.review()!;
  assert.equal(returned.canSubmit(next),false);await returned.perform(next);assert.equal(writes,1);const another=returned.perform(Object.freeze({...next,newIntent:true}));finish(null);await another;
  assert.deepEqual(returned.snapshot().receipts.map(receipt=>receipt.phase),["unknown","acknowledged"]);beta.dispose();returned.dispose();
});
test("all group families and flag/settings work share the lane, revoke proofs and clear both invite secret displays",async()=>{
  let finish!:(value:null)=>void;const link="https://t.me/+NONFUNCTIONAL_TEST_FIXTURE_ONLY_abc",client=core({readGroupPermissions:async()=>view(),setGroupPermissions:()=>new Promise(resolve=>{finish=resolve;}),
    readGroupMetadata:async()=>({thread,context:"metadata",title:"Fresh",about:"About",kind:"supergroup",canEditTitle:true,canEditAbout:true}),
    readGroupSlowMode:async()=>({thread,context:"slow",title:"Fresh",seconds:0,choices:[0,5,10,30,60,300,900,3600],canSet:true}),
    readGroupInviteLink:async()=>({thread,context:"invite",title:"Fresh",kind:"supergroup",link,canReuse:true,canRotate:true}),useGroupInviteLink:async()=>({link}),refreshChatFlags:async()=>{throw {code:"unsupported"};}});
  const permissions=session(client),metadata=groupMetadataSession(client,thread,"Cached",()=>({read:true,title:true,about:true})),slow=groupSlowModeSession(client,thread,()=>({read:true,set:true,choices:[0,5,10,30,60,300,900,3600]})),invite=groupInviteLinkSession(client,thread,()=>({read:true,use:true}));metadata.activate();slow.activate();invite.activate();
  await permissions.read();permissions.edit("pin_messages",true);await metadata.read();assert.equal(permissions.review(),null);metadata.edit("about","Persistent");
  await slow.read();assert.equal(metadata.snapshot().stale,true);await permissions.read();assert.equal(slow.snapshot().stale,true);
  await invite.read();assert.equal(permissions.review(),null);assert.equal(invite.snapshot().view?.link,link);await permissions.read();assert.equal(invite.snapshot().view,null);
  await invite.read();await invite.perform({revoke:false,targetTitle:"Fresh",revision:invite.snapshot().revision,newIntent:false});assert.equal(invite.snapshot().result,link);await permissions.read();assert.equal(invite.snapshot().result,null);
  const flags=flagSession(client,"plugin",thread,()=>({refresh:true,pinned:true,markedUnread:false,archived:false,muted:false,autoDeleteSeconds:false}));await flags.refresh();assert.equal(permissions.review(),null);
  await permissions.read();const pending=permissions.perform(permissions.review()!);assert.equal(metadata.snapshot().busy,true);assert.equal(slow.snapshot().busy,true);assert.equal(invite.snapshot().busy,true);
  await assert.rejects(chatSettingsWork(client).run(thread.accountId,async()=>null),{code:"conflict"});assert.equal(metadata.snapshot().draft.about,"Persistent");finish(null);await pending;
  permissions.dispose();metadata.dispose();slow.dispose();invite.dispose();
});
test("combined 64 four-family ledger never evicts pending/unknown; definite settlement alone frees a slot",async()=>{
  let writes=0;const client=core({readGroupPermissions:async()=>view(),setGroupPermissions:async()=>{++writes;return null;}}),ledger=groupActionLedger(client);
  for(let index=0;index<64;++index){const common={thread:{accountId:"other",chatId:String(index),topicId:null},targetLabel:"Other group",phase:"unknown" as const,notice:""};
    if(index%4===0)ledger.admit({...common,field:"title",value:"Exact"});else if(index%4===1)ledger.admit({...common,field:"slowMode",seconds:5});else if(index%4===2)ledger.admit({...common,field:"inviteLink",operation:"reuse"});else ledger.admit({...common,field:"permissions",permissions:{change_info:false}});}
  ledger.receipts[0].phase="pending";const state=session(client);await state.read();state.edit("pin_messages",true);assert.equal(state.snapshot().capacityBlocked,true);assert.equal(state.review(),null);
  const protectedIds=ledger.receipts.slice(0,63).map(receipt=>receipt.id);ledger.receipts[63].phase="refused";await state.perform(state.review()!);assert.equal(writes,1);assert.equal(ledger.receipts.length,64);assert.deepEqual(ledger.receipts.slice(0,63).map(receipt=>receipt.id),protectedIds);state.dispose();
});
test("malformed possible-dispatch success is unknown, trusted refusal consumes proof and no code retries",async()=>{
  for(const result of [undefined,{},true,false]){let writes=0;const state=session(core({readGroupPermissions:async()=>view(),setGroupPermissions:async()=>{++writes;return result as unknown as null;}}));await state.read();state.edit("pin_messages",true);await state.perform(state.review()!);assert.equal(state.snapshot().receipts[0].phase,"unknown");assert.equal(writes,1);assert.equal(state.review(),null);state.dispose();}
  const state=session(core({readGroupPermissions:async()=>view(),setGroupPermissions:async()=>{throw {code:"conflict"};}}));await state.read();state.edit("pin_messages",true);await state.perform(state.review()!);assert.equal(state.snapshot().receipts[0].phase,"refused");assert.equal(state.review(),null);state.dispose();
});
