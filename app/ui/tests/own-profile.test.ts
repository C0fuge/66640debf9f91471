import assert from "node:assert/strict";
import test from "node:test";
import type { CoreChange,CoreClient,OwnProfileChange,OwnProfileEditView,OwnProfileFields,OwnProfileReceipt,OwnProfileReview,PluginSummary,ProfileView } from "../src/core";
import { createNativeClient } from "../src/core/adapters/native";
import { isChange } from "../src/core/adapters/client";
import { ownProfileAfter,ownProfileChanges,ownProfileSupported,preserveOwnProfile,validOwnProfileChange,validOwnProfileEdit,validOwnProfileParams,validOwnProfileReceipt,validOwnProfileReview } from "../src/core/ownProfile";
import { ownProfileEditor,watchOwnProfileEditor } from "../src/components/profiles/ownProfile";
import { profileRead,watchProfile } from "../src/components/profiles/profileRead";
import { userWork } from "../src/components/profiles/userControls";
const accountId="synthetic",userId="17",context="a".repeat(32),reviewContext="b".repeat(32),attempt="c".repeat(32);
const fields:OwnProfileFields={firstName:"Literal <own> & 😀",lastName:"Surname",bio:"Original bio"};
const view=():OwnProfileEditView=>({accountId,userId,accountLabel:"Original <account>",profile:{...fields},context,canEdit:true});
const patch=():OwnProfileChange=>({...preserveOwnProfile(),bio:{kind:"set",value:"Changed <bio>"}});
const review=(change=patch()):OwnProfileReview=>({accountId,userId,accountLabel:"Original <account>",before:{...fields},after:ownProfileAfter(fields,change),changedFields:ownProfileChanges(fields,ownProfileAfter(fields,change)),context:reviewContext});
const receipt=(status:OwnProfileReceipt["status"]="acknowledged"):OwnProfileReceipt=>({accountId,userId,attempt,status});
const core=(client:Partial<CoreClient>)=>client as CoreClient;
const tick=async()=>{for(let index=0;index<30;++index)await Promise.resolve();};
function fixture(){const events=new Set<(change:CoreChange)=>void>(),calls:string[]=[],discarded:string[]=[];let source=view();
  const client=core({subscribe:async listener=>{events.add(listener);return()=>{events.delete(listener);};},
    readOwnProfileEdit:async()=>{calls.push("read");return structuredClone(source);},
    reviewOwnProfileUpdate:async params=>{calls.push("review");return review(params.change);},
    updateOwnProfile:async()=>{calls.push("final");return receipt();},ownProfileUpdateStatus:async()=>{calls.push("status");return receipt();},
    discardOwnProfileUpdate:async params=>{calls.push("discard");discarded.push(params.context);return null;}});
  return {client,calls,discarded,events,emit:(change:CoreChange)=>events.forEach(listener=>listener(change)),setSource:(value:OwnProfileEditView)=>{source=value;}};
}
test("own profile exact capability, closed five operations and unknown fields never imply clear",()=>{
  const plugin:PluginSummary={pluginId:"synthetic",name:"Synthetic",brandColor:null,phase:"running",negotiatedApi:{major:1,minor:12},capabilities:{profile:true,"profile.edit":{review_profile:1,fields:["first_name","last_name","bio"]}},authMethods:[],settingsSchema:null};
  assert.equal(ownProfileSupported(plugin),true);
  for(const candidate of [{...plugin,negotiatedApi:{major:1,minor:11}},{...plugin,capabilities:{profile:true,"profile.edit":true}},{...plugin,capabilities:{...plugin.capabilities,"profile.edit":{review_profile:1,fields:["bio","first_name","last_name"]}}}])assert.equal(ownProfileSupported(candidate as PluginSummary),false);
  assert.equal(validOwnProfileParams("discardOwnProfileUpdate",{accountId,context}),true);
  for(const value of [{accountId,context,userId},{accountId,context:null},{accountId,context:context.toUpperCase()}])assert.equal(validOwnProfileParams("updateOwnProfile",value),false);
  assert.equal(validOwnProfileEdit(view(),accountId),true);
  assert.equal(validOwnProfileEdit({...view(),canEdit:false,userId:null,context:null,profile:null},accountId),true);
  for(const value of [{...view(),profile:{...fields,bio:null}},{...view(),profile:{...fields,lastName:undefined}},{...view(),userId:"01"},{...view(),native:{hash:"private"}}])assert.equal(validOwnProfileEdit(value,accountId),false);
  assert.equal(validOwnProfileReview(review(),accountId,userId),true);
  for(const value of [{...review(),changedFields:["bio","bio"]},{...review(),before:{...fields,bio:null}},{...review(),changedFields:[]},{...review(),context:null}])assert.equal(validOwnProfileReview(value,accountId,userId),false);
  assert.equal(validOwnProfileReceipt(receipt(),accountId,userId,attempt),true);
  assert.equal(validOwnProfileReceipt({...receipt(),status:"success"}),false);
  assert.equal(isChange({kind:"profileInvalidated",accountId,userId}),true);
  assert.equal(isChange({kind:"profileInvalidated",accountId,userId,context}),false);
});
test("all eighteen explicit intent combinations preserve or clear exact bytes and enforce UTF16 bounds",()=>{
  for(const firstName of [{kind:"preserve"},{kind:"set",value:"Changed first"}] as const)
    for(const lastName of [{kind:"preserve"},{kind:"set",value:"Changed last"},{kind:"clear"}] as const)
      for(const bio of [{kind:"preserve"},{kind:"set",value:"Changed bio"},{kind:"clear"}] as const){
        const change:OwnProfileChange={firstName,lastName,bio};assert.equal(validOwnProfileChange(change),true);
        const after=ownProfileAfter(fields,change);assert.equal(after.firstName,firstName.kind==="preserve"?fields.firstName:firstName.value);
        assert.equal(after.lastName,lastName.kind==="preserve"?fields.lastName:lastName.kind==="clear"?"":lastName.value);
        assert.equal(after.bio,bio.kind==="preserve"?fields.bio:bio.kind==="clear"?"":bio.value);
      }
  for(const value of ["", " ","x".repeat(65),"😀".repeat(33),"\uD800","a\0b"]){assert.equal(validOwnProfileChange({...preserveOwnProfile(),firstName:{kind:"set",value}}),false);}
  assert.equal(validOwnProfileChange({...preserveOwnProfile(),firstName:{kind:"set",value:"😀".repeat(32)}}),true);
  assert.equal(validOwnProfileChange({...preserveOwnProfile(),bio:{kind:"set",value:"😀".repeat(35)}}),true);
  for(const value of [{...patch(),firstName:{kind:"clear"}},{...patch(),bio:null},{...patch(),bio:{kind:"set",value:""}},{...patch(),bio:{kind:"preserve",value:""}},{...patch(),extra:true}])assert.equal(validOwnProfileChange(value),false);
  assert.equal(ownProfileAfter({...fields,bio:"x".repeat(900)},preserveOwnProfile()).bio.length,900);
});
test("native raw adapter rejects duplicate JSON, snapshots params and never replays lost or malformed final",async()=>{
  let release!:(value:unknown)=>void;const calls:unknown[]=[];
  const client=createNativeClient(async(command,args)=>{assert.equal(command,"core_request");calls.push(JSON.parse(args.raw as string));return await new Promise(resolve=>{release=resolve;});});
  const params={accountId,context},pending=client.updateOwnProfile(params);params.context="d".repeat(32);assert.deepEqual(calls,[{method:"updateOwnProfile",params:{accountId,context}}]);
  release('{"ok":true,"value":{"attempt":"'+attempt+'","accountId":"synthetic","userId":"17","status":"acknowledged","status":"unknown"}}');
  await assert.rejects(pending,(cause:{outcomeUnknown?:boolean;retrySafe?:boolean})=>cause.outcomeUnknown===true&&cause.retrySafe===false);assert.equal(calls.length,1);
  const lost=createNativeClient(async()=>{throw Error("private native path");});
  await assert.rejects(lost.updateOwnProfile({accountId,context}),(cause:{message?:string;outcomeUnknown?:boolean})=>cause.outcomeUnknown===true&&!cause.message?.includes("private"));
  const malformed=createNativeClient(async()=>({ok:true,value:{...receipt(),extra:"private"}}));await assert.rejects(malformed.updateOwnProfile({accountId,context}));
  const valid=createNativeClient(async()=>JSON.stringify({ok:true,value:receipt()}));assert.deepEqual(await valid.updateOwnProfile({accountId,context}),receipt());
});
test("watch admission is explicit, immutable review consumes read, Cancel/disposal discard exact contexts",async()=>{
  const f=fixture(),session=ownProfileEditor(f.client,accountId,userId);session.start();
  let ready!:(stop:()=>void)=>void;f.client.subscribe=async()=>await new Promise(resolve=>{ready=resolve;});
  const watcher=watchOwnProfileEditor(f.client,accountId,userId,session,()=>{},()=>true);
  await watcher.read();assert.equal(f.calls.length,0);ready(()=>{});await tick();assert.equal(f.calls.length,0);
  await watcher.read();const change=patch();session.edit(change);change.bio={kind:"clear"};await watcher.confirm();
  assert.deepEqual(session.snapshot().review?.after,review().after);assert.equal(session.snapshot().view?.context,null);
  session.edit({...preserveOwnProfile(),firstName:{kind:"set",value:"Cannot alter review"}});assert.deepEqual(session.snapshot().review?.after,review().after);
  session.cancelReview();await tick();assert.deepEqual(f.discarded,[reviewContext]);assert.equal(f.calls.includes("final"),false);assert.equal(session.canReview(),false);
  await watcher.read();session.edit(patch());watcher.dispose();await tick();assert.equal(f.discarded.at(-1),context);
  const remount=ownProfileEditor(f.client,accountId,userId);assert.equal(remount,session);assert.deepEqual(remount.snapshot().change,patch());assert.equal(remount.snapshot().stale,true);
  const other=ownProfileEditor(f.client,"other",userId);assert.deepEqual(other.snapshot().change,preserveOwnProfile());
});
test("late held read and review results are discarded without reopening or transferring owner drafts",async()=>{
  for(const stage of ["read","review"] as const){const f=fixture(),session=ownProfileEditor(f.client,accountId,userId);session.start();let release!:(value:OwnProfileEditView|OwnProfileReview)=>void;
    if(stage==="read")f.client.readOwnProfileEdit=async()=>await new Promise<OwnProfileEditView>(resolve=>{release=resolve as typeof release;});
    else{await session.read(()=>true);session.edit(patch());f.client.reviewOwnProfileUpdate=async()=>await new Promise<OwnProfileReview>(resolve=>{release=resolve as typeof release;});}
    const pending=stage==="read"?session.read(()=>true):session.confirm(()=>true);session.close();release(stage==="read"?view():review());await pending;await tick();
    assert.equal(session.snapshot().requested,false);assert.equal(session.snapshot().review,null);assert.equal(f.calls.includes("final"),false);assert.equal(f.discarded.at(-1),stage==="read"?context:reviewContext);
  }
});
test("held final owns the shared account lane until real settlement and unknown survives remount and manual status",async()=>{
  const f=fixture(),session=ownProfileEditor(f.client,accountId,userId),ledger=userWork(f.client);let release!:(value:OwnProfileReceipt)=>void;
  f.client.updateOwnProfile=async()=>await new Promise(resolve=>{release=resolve;});await session.read(()=>true);session.edit(patch());await session.confirm(()=>true);
  const pending=session.submit(()=>true);assert.equal(ledger.writing(accountId,"999"),true);assert.equal(ledger.ownProfileReceipts(accountId,userId)[0].status,"pending");session.close();
  await assert.rejects(ledger.ownProfileRead(accountId,userId));assert.equal(ledger.writing("other"),false);
  release(receipt("unknown"));await pending;assert.equal(ledger.writing(accountId),false);assert.equal(ledger.ownProfileReceipts(accountId,userId)[0].status,"unknown");
  const remount=ownProfileEditor(f.client,accountId,userId);assert.equal(remount.snapshot().review,null);assert.equal(f.calls.includes("status"),false);
  await ledger.ownProfileStatus(ledger.ownProfileReceipts(accountId,userId)[0].localId);assert.equal(ledger.ownProfileReceipts(accountId,userId)[0].status,"unknown","late acknowledgement cannot heal an unknown attempt");
});
test("64 retained receipts refuse before dispatch without evicting unknown and retain no field drafts",async()=>{
  const f=fixture(),ledger=userWork(f.client);let sequence=0;f.client.updateOwnProfile=async()=>({...receipt("unknown"),attempt:(++sequence).toString(16).padStart(32,"0")});
  for(let index=0;index<64;++index)await ledger.ownProfileFinal(accountId,userId,context,"Literal account");
  await assert.rejects(ledger.ownProfileFinal(accountId,userId,context,"Literal account"));const rows=ledger.ownProfileReceipts(accountId,userId);assert.equal(rows.length,64);
  assert.deepEqual(Object.keys(rows[0]).sort(),["accountId","accountLabel","attempt","checking","localId","status","userId"]);assert.equal(rows.every(row=>row.status==="unknown"),true);
});
test("narrow cross-client invalidation revokes only matching observations and fences a matching late read",async()=>{
  const f=fixture();let reads=0,photos=0;const observed=(id:string):ProfileView=>({accountId,profile:{userId:id,displayName:"Literal person",firstName:null,lastName:null,username:null,phone:null,bio:null,birthday:null,isBlocked:false,isContact:null,isPremium:null,commonChatsCount:null,status:null},photoContext:null});
  f.client.getOwnProfile=async()=>{++reads;return observed(userId);};const own=profileRead(f.client,{kind:"own",accountId}),watch=watchProfile(f.client,{kind:"own",accountId},own,()=>{},()=>true,()=>{++photos;});await tick();const before=reads,photoBefore=photos;
  f.emit({kind:"profileInvalidated",accountId,userId:"99"});assert.equal(own.snapshot().proofStale,false);assert.equal(photos,photoBefore);
  f.emit({kind:"profileInvalidated",accountId,userId});assert.equal(own.snapshot().proofStale,true);assert.equal(photos,photoBefore+1);assert.equal(reads,before);
  let release!:(value:ProfileView)=>void;f.client.getOwnProfile=async()=>await new Promise(resolve=>{release=resolve;});const pending=watch.read();f.emit({kind:"profileInvalidated",accountId,userId});release(observed(userId));await pending;assert.equal(own.snapshot().value,null);watch.dispose();
});
test("one admission event permits its own read, a second external event fences the held result",async()=>{
  const f=fixture(),session=ownProfileEditor(f.client,accountId,userId);let release!:(value:OwnProfileEditView)=>void;
  f.client.readOwnProfileEdit=async()=>{f.emit({kind:"profileInvalidated",accountId,userId});return await new Promise<OwnProfileEditView>(resolve=>{release=resolve;});};
  const watcher=watchOwnProfileEditor(f.client,accountId,userId,session,()=>{},()=>true);await tick();session.start();
  const pending=watcher.read();f.emit({kind:"profileInvalidated",accountId,userId});release(view());await pending;await tick();
  assert.equal(session.snapshot().view,null);assert.equal(session.canReview(),false);assert.equal(f.discarded.at(-1),context);watcher.dispose();
});
test("pending receipts share the four real user-work lanes and pure status alone settles a pending receipt",async()=>{
  const f=fixture(),ledger=userWork(f.client),releases:Array<()=>void>=[];let writes=0;
  f.client.updateOwnProfile=async params=>await new Promise<OwnProfileReceipt>(resolve=>{const index=releases.length;releases.push(()=>resolve({accountId:params.accountId,userId,attempt:(index+1).toString(16).padStart(32,"0"),status:"pending"}));});
  f.client.setUserBlocked=async()=>{++writes;return null;};const pending=[0,1,2,3].map(index=>ledger.ownProfileFinal(`account-${index}`,userId,context,"Literal account"));
  await assert.rejects(ledger.ownProfileRead("fifth",userId));const blocked=await ledger.write({accountId:"fifth",userId,userContext:context,blocked:true},()=>true);assert.equal(blocked?.kind,"refused");assert.equal(writes,0);
  releases.forEach(release=>release());await Promise.all(pending);assert.equal(ledger.writing("account-0"),true);
  const row=ledger.ownProfileReceipts("account-0",userId)[0];f.client.ownProfileUpdateStatus=async()=>({...receipt(),accountId:"foreign",attempt:row.attempt!});await ledger.ownProfileStatus(row.localId);assert.equal(ledger.writing("account-0"),true);
  f.client.ownProfileUpdateStatus=async()=>({...receipt(),accountId:"account-0",attempt:row.attempt!});await ledger.ownProfileStatus(row.localId);assert.equal(ledger.writing("account-0"),false);
  assert.equal(ledger.ownProfileReceipts("account-0",userId)[0].status,"acknowledged");assert.deepEqual(f.calls,[],"status never calls a native read or repeats final");
});
