import assert from "node:assert/strict";
import test from "node:test";
import type { CachedMediaDescriptor,CachedMediaSource,CoreChange,CoreClient,LookupView,ProfilePhotoView,ProfileView,ThreadKey } from "../src/core";
import { createNativeClient } from "../src/core/adapters/native";
import { nativeImageSource,validMediaResource,disposeMediaResource } from "../src/core/mediaSource";
import { photoContext,photoUserId,validProfilePhoto,validProfilePhotoDescriptor,validProfilePhotoParams } from "../src/core/profilePhotos";
import { profilePhoto } from "../src/components/profiles/profilePhoto";
import { validProfile,profileRead,watchProfile } from "../src/components/profiles/profileRead";
import { validLookup,contactLookup,watchLookup } from "../src/components/profiles/contactLookup";
import { cachedMediaWork,type ProfilePhotoTarget } from "../src/components/thread/cachedMedia";
import { cachedMediaPlayer } from "../src/components/thread/cachedMediaPlayer";
import { userWork } from "../src/components/profiles/userControls";
const accountId="synthetic",userId="17",context="a".repeat(32),token="b".repeat(32);
const target=():ProfilePhotoTarget=>({purpose:"profilePhoto",accountId,userId,photoContext:context});
const descriptor=():CachedMediaDescriptor=>({sessionId:token,kind:"image",mime:"image/png",byteLength:"24"});
const result=(value:CachedMediaDescriptor|null=descriptor()):ProfilePhotoView=>({accountId,userId,descriptor:value});
const core=(value:Partial<CoreClient>)=>value as CoreClient;
const tick=async()=>{for(let index=0;index<30;++index)await Promise.resolve();};
const profile=():ProfileView=>({accountId,photoContext:context,profile:{userId,displayName:"Literal <person>",firstName:null,lastName:null,username:null,phone:null,bio:null,birthday:null,
  isBlocked:false,isContact:null,isPremium:null,commonChatsCount:null,status:null}});
const lookup=():LookupView=>({accountId,photoContext:context,contactContext:null,contact:{userId,displayName:"Literal <person>",firstName:null,lastName:null,username:null,phone:null,
  isContact:null,isBot:false,isDeleted:false,isVerified:null,isPremium:null},conversation:null});

test("profile and lookup require a nullable purpose token independent of unrelated optional contexts",()=>{
  assert.equal(validProfile(profile(),accountId),true);assert.equal(validLookup(lookup(),accountId,"username"),true);
  assert.equal(validProfile({...profile(),photoContext:null,profile:{...profile().profile,userId:"legacy-numeric-unknown"}},accountId),true);
  assert.equal(validLookup({...lookup(),photoContext:null,contact:{...lookup().contact!,isBot:null}},accountId,"phone"),true);
  for(const proof of [undefined,"",3,"c".repeat(31),"C".repeat(32),"z".repeat(32),"x".repeat(4096)]){
    assert.equal(validProfile({...profile(),photoContext:proof},accountId),false);
    assert.equal(validLookup({...lookup(),photoContext:proof},accountId,"username"),false);
  }
  for(const id of ["0","-1","01","+17","9223372036854775808","user"]){
    assert.equal(photoUserId(id),false);
    assert.equal(validProfile({...profile(),profile:{...profile().profile,userId:id}},accountId),false);
    assert.equal(validLookup({...lookup(),contact:{...lookup().contact!,userId:id}},accountId,"username"),false);
  }
  assert.equal(photoUserId("9223372036854775807"),true);
  for(const change of [{isBot:true},{isBot:null},{isDeleted:true},{isDeleted:null}])assert.equal(validLookup({...lookup(),contact:{...lookup().contact!,...change}},accountId,"username"),false);
  for(const value of [{...lookup(),contact:null},{...lookup(),contact:null,conversation:{chatId:"group",kind:"group",title:null,username:null,isForum:null}}])assert.equal(validLookup(value,accountId,"username"),false);
  assert.equal(photoContext(context),true);
});
test("closed request/result and exact four-field image descriptor enforce the finite static photo seam",()=>{
  assert.equal(validProfilePhotoParams({accountId,photoContext:context}),true);
  for(const params of [{accountId},{accountId,photoContext:null},{accountId,photoContext:context,userId},{accountId,photoContext:context,path:"/private"}])assert.equal(validProfilePhotoParams(params),false);
  assert.equal(validProfilePhoto(result(),accountId,userId),true);assert.equal(validProfilePhoto(result(null),accountId,userId),true);
  for(const value of [{...result(),accountId:"foreign"},{...result(),userId:"18"},{accountId,userId},{...result(),path:"/private"},{...result(),descriptor:undefined}])assert.equal(validProfilePhoto(value,accountId,userId),false);
  for(const value of [{...descriptor(),historyGeneration:null},{...descriptor(),path:"/private"},{...descriptor(),kind:"video"},{...descriptor(),mime:"image/svg+xml"},
    {...descriptor(),byteLength:"0"},{...descriptor(),byteLength:"024"},{...descriptor(),byteLength:"2097153"},{...descriptor(),sessionId:"bad"}])assert.equal(validProfilePhotoDescriptor(value),false);
  assert.equal(validProfilePhotoDescriptor({...descriptor(),byteLength:"2097152"}),true);
});
test("native operation sends immutable exact read parameters and sanitizes transport loss without mutation status",async()=>{
  let release!:(value:unknown)=>void;const calls:unknown[]=[],input={accountId,photoContext:context};
  const client=createNativeClient(async(_,args)=>{calls.push(JSON.parse(args.raw as string));return await new Promise(resolve=>{release=resolve;});});
  const held=client.openProfilePhoto(input);input.accountId="changed";input.photoContext="c".repeat(32);release({ok:true,value:result()});
  assert.deepEqual(await held,result());assert.deepEqual(calls,[{method:"openProfilePhoto",params:{accountId,photoContext:context}}]);
  for(const invalid of [{accountId},{accountId,photoContext:context,extra:true}])await assert.rejects(client.openProfilePhoto(invalid as never));assert.equal(calls.length,1);
  const lost=createNativeClient(async()=>{throw Error("private path");});
  await assert.rejects(lost.openProfilePhoto({accountId,photoContext:context}),cause=>{assert.equal((cause as {outcomeUnknown?:boolean}).outcomeUnknown,undefined);assert.equal(JSON.stringify(cause).includes("private"),false);return true;});
});
test("native decoder closes the exact token on malformed/foreign descriptors and rejects duplicate raw response fields",async()=>{
  for(const value of [{...result(),accountId:"other"},{...result(),extra:true},{...result(),descriptor:{...descriptor(),mime:"image/svg+xml"}},{...result(),descriptor:{...descriptor(),historyGeneration:null}}]){
    const closes:string[]=[],client=createNativeClient(async(_,args)=>{const request=JSON.parse(args.raw as string);if(request.method==="closeCachedMedia"){closes.push(request.params.sessionId);return {ok:true,value:null};}return {ok:true,value};});
    await assert.rejects(client.openProfilePhoto({accountId,photoContext:context}));assert.deepEqual(closes,[token]);
  }
  const duplicate=createNativeClient(async()=>'{"ok":true,"value":{"accountId":"synthetic","userId":"17","descriptor":null,"descriptor":null}}');
  await assert.rejects(duplicate.openProfilePhoto({accountId,photoContext:context}));
});
test("photo reads perform no IO until an explicit valid original card request; only genuine null is empty",async()=>{
  let calls=0,sources=0;const photo=profilePhoto(core({openProfilePhoto:async()=>{++calls;return result(null);},cachedMediaSource:async value=>{++sources;return nativeImageSource(value);}}));
  assert.equal(calls,0);await photo.open(target(),()=>false);await photo.open({...target(),photoContext:"wrong-purpose"},()=>true);assert.equal(calls,0);
  await photo.open(target(),()=>true);assert.equal(calls,1);assert.equal(sources,0);assert.equal(photo.snapshot().notice,"No photo was returned for this request.");
  await photo.open(target(),()=>true);assert.equal(calls,1,"close is explicit before another request");
  photo.invalidate();await photo.open(target(),()=>true);assert.equal(calls,2);
  const noAdapter=profilePhoto(core({openProfilePhoto:async()=>{++calls;return result();}}));await noAdapter.open(target(),()=>true);assert.equal(calls,2);
});
test("unsupported/read errors never turn into empty success and expose no native details",async()=>{
  for(const code of ["unsupported","not_found","unavailable"]){const photo=profilePhoto(core({openProfilePhoto:async()=>{throw {code,message:"private native payload"};},cachedMediaSource:async value=>nativeImageSource(value)}));
    await photo.open(target(),()=>true);assert.ok(photo.snapshot().notice);assert.doesNotMatch(photo.snapshot().notice,/No photo was returned|private/);assert.equal(photo.snapshot().source,null);
  }
});
test("wrong original user and malformed success close their exact session before any image source adoption",async()=>{
  for(const value of [{...result(),userId:"18"},{...result(),descriptor:{...descriptor(),mime:"image/svg+xml"}}]){
    const closed:string[]=[],photo=profilePhoto(core({openProfilePhoto:async()=>value as ProfilePhotoView,closeCachedMedia:async({sessionId})=>{closed.push(sessionId);return null;},cachedMediaSource:async()=>assert.fail("not a proven photo")}));
    await photo.open(target(),()=>true);assert.deepEqual(closed,[token]);assert.equal(photo.snapshot().source,null);assert.doesNotMatch(photo.snapshot().notice,/No photo was returned/);
  }
});
test("lost card retains shared actual open lane across replacement until reply settlement; late session closes once",async()=>{
  let release!:(value:ProfilePhotoView)=>void,calls=0,sources=0;const closed:string[]=[],client=core({openProfilePhoto:()=>{++calls;return new Promise(resolve=>{release=resolve;});},
    closeCachedMedia:async({sessionId})=>{closed.push(sessionId);return null;},cachedMediaSource:async value=>{++sources;return nativeImageSource(value);}});
  const first=profilePhoto(client),held=first.open(target(),()=>true);first.invalidate();const second=profilePhoto(client);await second.open(target(),()=>true);
  assert.equal(cachedMediaWork(client).busy(),true);assert.equal(calls,1);release(result());await held;
  assert.equal(sources,0);assert.deepEqual(closed,[token]);assert.equal(first.snapshot().source,null);assert.equal(second.snapshot().source,null);assert.equal(cachedMediaWork(client).busy(),false);
});
test("source materialization retains same shared lane; disposed late resource cannot resurrect a closed image",async()=>{
  let release!:(value:CachedMediaSource)=>void;const closed:string[]=[],resources:CachedMediaSource[]=[],client=core({openProfilePhoto:async()=>result(),
    closeCachedMedia:async({sessionId})=>{closed.push(sessionId);return null;},cachedMediaSource:()=>new Promise(resolve=>{release=resolve;})});
  const photo=profilePhoto(client),held=photo.open(target(),()=>true);await tick();photo.invalidate();assert.deepEqual(closed,[token]);
  const replacement=profilePhoto(client);await replacement.open(target(),()=>true);assert.equal(cachedMediaWork(client).busy(),true);
  const resource=nativeImageSource(descriptor());resources.push(resource);release(resource);await held;assert.equal(validMediaResource(resource,descriptor()),false);
  assert.deepEqual(closed,[token]);assert.equal(photo.snapshot().source,null);assert.equal(replacement.snapshot().source,null);assert.equal(cachedMediaWork(client).busy(),false);
});
test("source rejection/forgery/decode failure retain cleanup and detach before disposal; StrictMode ref replay restores only live sources",async()=>{
  const closed:string[]=[],client=core({openProfilePhoto:async()=>result(),closeCachedMedia:async({sessionId})=>{closed.push(sessionId);return null;},cachedMediaSource:async value=>nativeImageSource(value)});
  const photo=profilePhoto(client);await photo.open(target(),()=>true);let attribute=photo.snapshot().source;const player=cachedMediaPlayer(()=>photo.snapshot().source);
  const element={getAttribute:()=>attribute,setAttribute:(_name:string,value:string)=>{attribute=value;},removeAttribute:()=>{attribute=null;}} as unknown as HTMLImageElement;
  player.retain(element);player.retain(null);assert.equal(attribute,null);player.retain(element);assert.equal(attribute,photo.snapshot().source,"StrictMode replay restores the original owned source");
  player.clear();photo.decodeFailed();assert.equal(attribute,null);assert.deepEqual(closed,[token]);player.retain(null);player.retain(element);assert.equal(attribute,null,"old host refs cannot restore a revoked source");
  let unsafe=0;const forged=profilePhoto(core({...client,cachedMediaSource:async()=>({url:"https://untrusted.invalid/image",dispose(){++unsafe;}})}));
  await forged.open(target(),()=>true);assert.equal(unsafe,0);assert.equal(forged.snapshot().source,null);assert.equal(closed.length,2);
});
test("delayed/failed watch cannot admit a photo; related user action and sender retirement revoke its original predicate",async()=>{
  let subscribe!:(stop:()=>void)=>void,listener!:(change:CoreChange)=>void,calls=0;
  const client=core({subscribe:next=>{listener=next;return new Promise(resolve=>{subscribe=resolve;});},getOwnProfile:async()=>profile(),openProfilePhoto:async()=>{++calls;return result(null);},cachedMediaSource:async value=>nativeImageSource(value),setUserBlocked:async()=>null});
  const session=profileRead(client,{kind:"own",accountId}),watch=watchProfile(client,{kind:"own",accountId},session,()=>{},()=>true),photo=profilePhoto(client);
  await photo.open(target(),watch.current());assert.equal(calls,0);subscribe(()=>{});await tick();const original=watch.current();await photo.open(target(),original);assert.equal(calls,1);
  await userWork(client).write({accountId,userId,userContext:"unrelated-user-proof",blocked:true},watch.origin());assert.equal(original(),false);watch.dispose();
  for(const kind of ["historyClear","topics"] as const){const thread:ThreadKey={accountId,chatId:"chat",topicId:null};
    const sender={kind:"sender" as const,thread,selection:{messageId:"message",rowKey:"1",ownerContext:{accountId,sessionId:context,contextToken:token}}};
    const senderClient={...client,subscribe:async(next:(change:CoreChange)=>void)=>{listener=next;return()=>{};},getSenderProfile:async()=>profile()},source=profileRead(senderClient,sender),watch=watchProfile(senderClient,sender,source,()=>{},()=>true);await tick();const current=watch.current();
    listener({kind,accountId,chatId:"different"});assert.equal(current(),true);listener({kind,accountId,chatId:thread.chatId});assert.equal(current(),false);assert.equal(source.snapshot().value,null);watch.dispose();
  }
});
test("lookup edits and account reset revoke photo generation without another lookup or photo request",async()=>{
  let listener!:(change:CoreChange)=>void;const client=core({subscribe:async next=>{listener=next;return()=>{};},lookupUsername:async()=>lookup()});
  const session=contactLookup(client,accountId),watch=watchLookup(client,accountId,session,()=>{},()=>true,()=>{});await tick();await watch.read("username","literal_alias");
  const before=watch.current();assert.equal(before(),true);session.edit();assert.equal(before(),false);await watch.read("username","other_alias");const next=watch.current();listener({kind:"reset"});assert.equal(next(),false);assert.equal(session.snapshot().value,null);watch.dispose();
});

test("a settled independent main media session is preserved while a profile photo is opened and closed",async()=>{
  const mainToken="c".repeat(32),closed:string[]=[],client=core({openStickerThumbnail:async()=>({...descriptor(),sessionId:mainToken}),openProfilePhoto:async()=>result(),
    cachedMediaSource:async value=>nativeImageSource(value),closeCachedMedia:async({sessionId})=>{closed.push(sessionId);return null;}});
  const main=await cachedMediaWork(client).open({purpose:"stickerThumbnail",accountId,stickerId:"static",previewContext:"unrelated-sticker-proof"},()=>true,()=>{});assert.ok(main);
  const photo=profilePhoto(client);await photo.open(target(),()=>true);photo.invalidate();assert.deepEqual(closed,[token]);assert.equal(validMediaResource(main.resource,main.descriptor),true);
  disposeMediaResource(main.resource);await main.close();assert.deepEqual(closed,[token,mainToken]);
});
test("admitted related user work synchronously detaches and disposes photo before dispatch",async()=>{
  let attribute:string|null=null,invalidated=0;const photoClient=core({subscribe:async()=>()=>{},getOwnProfile:async()=>profile(),openProfilePhoto:async()=>result(),
    cachedMediaSource:async value=>nativeImageSource(value),closeCachedMedia:async()=>null,setUserBlocked:async()=>{assert.equal(attribute,null);assert.equal(photo.snapshot().source,null);return null;}});
  const photo=profilePhoto(photoClient),player=cachedMediaPlayer(()=>photo.snapshot().source),session=profileRead(photoClient,{kind:"own",accountId});
  const watch=watchProfile(photoClient,{kind:"own",accountId},session,()=>{},()=>true,()=>{++invalidated;player.clear();photo.invalidate();});await tick();
  await photo.open(target(),watch.current());attribute=photo.snapshot().source;player.retain({getAttribute:()=>attribute,setAttribute:(_name:string,value:string)=>{attribute=value;},removeAttribute:()=>{attribute=null;}} as unknown as HTMLImageElement);
  const before=invalidated;await userWork(photoClient).write({accountId,userId,userContext:"independent-user-proof",blocked:true},watch.origin());assert.ok(invalidated>before);watch.dispose();
});
