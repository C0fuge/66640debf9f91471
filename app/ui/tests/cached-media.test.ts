import assert from "node:assert/strict";
import test from "node:test";
import type { CachedMediaDescriptor,CoreClient,HistoryPage,Message,ThreadKey } from "../src/core";
import { cachedGalleryHistory,cachedMediaFingerprint,cachedMediaGallery,cachedMediaMoveObserved,cachedMediaObserved,cachedMediaOwnerChanged,cachedMediaScopeInvalidated,cachedMediaTarget,cachedMediaToken,cachedMediaView,cachedMediaWork,validCachedMedia } from "../src/components/thread/cachedMedia";
import { createNativeClient } from "../src/core/adapters/native";
import { createClient, isChange } from "../src/core/adapters/client";
import { binaryMediaSource,blobMediaSource,nativeImageSource,validMediaResource,disposeMediaResource } from "../src/core/mediaSource";
import { cachedMediaPlayer } from "../src/components/thread/cachedMediaPlayer";
const thread:ThreadKey={accountId:"owner",chatId:"chat",topicId:null},owner={accountId:"owner",sessionId:"a".repeat(32),contextToken:"b".repeat(32)};
const message:Message={rowKey:"1",messageId:"message",topicId:"topic",direction:"in",senderName:"Sender",sentAt:"0",text:"Literal <caption>",entities:[],mediaKind:"photo",
  attachment:{kind:"photo",name:"Literal <image>.png",mime:"image/png",bytes:"5",width:1,height:1,durationSeconds:null,hasSpoiler:false},edited:false,deleted:false,delivery:null,replyTo:null};
const target=()=>cachedMediaTarget(thread,message,owner)!,descriptor=(kind:"image"|"audio"|"video"="image"):CachedMediaDescriptor=>({sessionId:"c".repeat(32),kind,mime:kind==="image"?"image/png":kind==="audio"?"audio/wav":"video/webm",byteLength:"5"});
const core=(values:Partial<CoreClient>)=>({cachedMediaSource:async(value:CachedMediaDescriptor)=>nativeImageSource(value),...values}) as CoreClient;

test("cached media distinguishes review invalidation from admitted account sign-out", () => {
  const accountId = thread.accountId;
  const review = { kind: "accountSignOutInvalidated", accountId } as const;
  const started = { kind: "accountSignOutStarted", accountId } as const;
  assert.equal(isChange(review), true);
  assert.equal(isChange(started), true);
  assert.equal(isChange({ ...started, context: "private" }), false);
  assert.equal(cachedMediaScopeInvalidated(thread, review), false);
  assert.equal(cachedMediaScopeInvalidated(thread, started), true);
  assert.equal(cachedMediaScopeInvalidated(thread, { ...started, accountId: "foreign" }), false);
  assert.equal(cachedMediaScopeInvalidated(thread, { kind: "chatInvalidated", accountId, chatId: thread.chatId }), true);
});

test("StrictMode host ref replay restores the same live image/media source, never a revoked source",async()=>{
  for(const media of [false,true]){
    const value=descriptor(media?"audio":"image"),resource=media?binaryMediaSource(value,new Uint8Array(5)):nativeImageSource(value);let closes=0;
    const viewer=cachedMediaView(core({openCachedMedia:async()=>value,cachedMediaSource:async()=>resource,closeCachedMedia:async()=>{++closes;return null;}}),target());
    await viewer.open(()=>true);const source=viewer.snapshot().source!;let attribute:string|null=source;const events:string[]=[];
    const element={getAttribute:()=>attribute,setAttribute:(_name:string,value:string)=>{events.push("src:"+value);attribute=value;},
      removeAttribute:()=>{events.push("remove");attribute=null;},
      ...(media?{pause:()=>events.push("pause"),load:()=>events.push("load")}: {})} as unknown as HTMLImageElement|HTMLMediaElement;
    const player=cachedMediaPlayer(()=>viewer.snapshot().source);player.retain(element);assert.deepEqual([...events],[],"initial JSX source needs no extra load");
    // React 19 replays a newly mounted ref without reapplying unchanged props.
    player.retain(null);assert.equal(attribute,null);assert.deepEqual([...events],media?["pause","remove","load"]:["remove"]);
    player.retain(element);assert.equal(attribute,source);assert.deepEqual([...events],media?["pause","remove","load","src:"+source,"load"]:["remove","src:"+source]);
    // Disposal must observe a detached decoder, and later ref setup must read
    // current ownership rather than a URL captured before the invalidation.
    player.clear();assert.equal(attribute,null);viewer.invalidate();assert.equal(validMediaResource(resource,value),false);assert.equal(closes,1);
    player.retain(null);player.retain(element);assert.equal(attribute,null);
    assert.equal(events.filter(event=>event.startsWith("src:")).length,1,"revoked URL is never reattached");
  }
});

test("cached viewer requires an actual positive cached row and original History selection, preserving parent scope",()=>{
  assert.deepEqual(target().thread,thread);assert.deepEqual(target().selection,{messageId:"message",rowKey:"1",ownerContext:owner});
  for(const changed of [{...message,deleted:true},{...message,messageId:"local:echo"},{...message,rowKey:"0"},{...message,rowKey:"01"},
    {...message,rowKey:"9223372036854775808"},{...message,delivery:"sending"},{...message,delivery:"failed"},{...message,attachment:null,mediaKind:null}])assert.equal(cachedMediaTarget(thread,changed,owner),null);
  assert.equal(cachedMediaTarget(thread,message,null),null);assert.equal(cachedMediaTarget(thread,message,{...owner,accountId:"other"}),null);
  assert.equal(cachedMediaTarget({...thread,topicId:"foreign"},message,owner),null);
});
test("descriptor admits only finite exact MIME/category/actual size observations, never a URL/path",()=>{
  for(const kind of ["image","audio","video"] as const)assert.equal(validCachedMedia(descriptor(kind)),true);
  assert.equal(validCachedMedia({...descriptor(),byteLength:"67108864"}),true);
  for(const value of [{...descriptor(),sessionId:"../path"},{...descriptor(),sessionId:"A".repeat(32)},{...descriptor(),sessionId:"c".repeat(31)},
    {...descriptor(),mime:"image/svg+xml"},{...descriptor(),mime:"image/png; charset=utf-8"},{...descriptor(),kind:"audio"},{...descriptor(),byteLength:"0"},
    {...descriptor(),byteLength:"01"},{...descriptor(),byteLength:"67108865"},{...descriptor(),url:"file:///private"}])assert.equal(validCachedMedia(value),false);
});
test("native image resource has one fixed token route and plain JSON client has no source hook",async()=>{
  const native=createNativeClient(),resource=await native.cachedMediaSource(descriptor());assert.equal(resource.url,"ch-media://localhost/"+"c".repeat(32));assert.equal(validMediaResource(resource,descriptor()),true);
  assert.throws(()=>JSON.stringify(resource));disposeMediaResource(resource);assert.equal(validMediaResource(resource,descriptor()),false);
  for(const token of ["c".repeat(32)+"?x","c".repeat(32)+"#x","%63".repeat(32),"C".repeat(32),"../private","localhost/"+"c".repeat(32)]){
    assert.equal(cachedMediaToken(token),false);await assert.rejects(native.cachedMediaSource({...descriptor(),sessionId:token}));}
  assert.equal(createClient(async()=>({ok:true,value:null}),async()=>()=>{}).cachedMediaSource,undefined);
});
test("desktop viewer commands send only a current descriptor's opaque session", async () => {
  const calls: unknown[] = [];
  const client = createNativeClient(async (command, args) => { calls.push({ command, args }); return null; });
  const image = descriptor();
  await client.copyCachedImage(image);
  await client.showCachedMediaFolder(descriptor("audio"));
  await assert.rejects(client.copyCachedImage(descriptor("video")));
  await assert.rejects(client.showCachedMediaFolder({ ...image, sessionId: "/fixture/foreign-file" }));
  assert.deepEqual(calls, [
    { command: "copy_cached_image", args: { sessionId: image.sessionId } },
    { command: "show_cached_media_folder", args: { sessionId: image.sessionId } },
  ]);
});

test("open is one exact read, source is adapter-local, and invalidation requests idempotent native close",async()=>{
  const calls:unknown[]=[],closed:string[]=[];const client=core({openCachedMedia:async params=>{calls.push(params);return descriptor();},closeCachedMedia:async({sessionId})=>{closed.push(sessionId);return null;}});
  const viewer=cachedMediaView(client,target());await viewer.open(()=>true);assert.deepEqual(calls,[{thread,selection:target().selection}]);
  assert.equal(viewer.snapshot().source,"ch-media://localhost/"+"c".repeat(32));viewer.invalidate();assert.equal(viewer.snapshot().source,null);assert.equal(closed.length,1);viewer.invalidate();assert.equal(closed.length,1);
});
test("reopening a downloaded attachment requires the original native History generation before reading bytes", async () => {
  for (const generation of ["12:1", "12:2", undefined]) {
    const selected = target();
    const calls: unknown[] = [], closed: string[] = [];
    let reads = 0;
    const opened = descriptor();
    const client = core({
      openCachedMedia: async params => {
        calls.push(params);
        if (calls.length === 1) throw { code: "not_found" };
        return generation === undefined ? opened : { ...opened, historyGeneration: generation };
      },
      cachedMediaSource: async value => { ++reads; return nativeImageSource(value); },
      closeCachedMedia: async ({ sessionId }) => { closed.push(sessionId); return null; },
    });
    const viewer = cachedMediaView(client, selected);
    await viewer.open(() => true);
    await viewer.openDownloaded("12:1", () => true);
    assert.deepEqual(calls, [
      { thread, selection: selected.selection },
      { thread, selection: selected.selection, galleryFingerprint: selected.fingerprint },
    ]);
    assert.equal(reads, generation === "12:1" ? 1 : 0);
    assert.equal(!!viewer.snapshot().source, generation === "12:1");
    if (generation === "12:1") viewer.invalidate();
    assert.deepEqual(closed, [opened.sessionId]);
  }
});
test("album preview carries original scoped History selection and exact member",async()=>{
  const photo={...message.attachment!,attachmentId:"photo:2"},video={...photo,kind:"video",attachmentId:"video:2",mime:"video/webm"};
  const album={...message,attachment:null,attachments:[photo,video]};
  const target=cachedMediaTarget(thread,album,owner,photo.attachmentId)!;
  assert.equal(cachedMediaTarget(thread,album,owner,"photo:3"),null);
  assert.notEqual(target.fingerprint,cachedMediaFingerprint(album,video.attachmentId));
  assert.equal(target.fingerprint,cachedMediaFingerprint({...album,attachments:[photo,{...video,bytes:"9"}]},photo.attachmentId));
  const calls:unknown[]=[];
  const client=core({openCachedMedia:async params=>{calls.push(params);return descriptor();},closeCachedMedia:async()=>null});
  const viewer=cachedMediaView(client,target);await viewer.open(()=>true);
  assert.deepEqual(calls,[{thread,selection:target.selection,attachmentId:photo.attachmentId}]);
  assert.ok(viewer.snapshot().source);viewer.invalidate();
});
test("close/account switch cannot release a held actual open; late descriptor is closed instead of displayed",async()=>{
  let complete!:(value:CachedMediaDescriptor)=>void,calls=0;const closed:string[]=[];
  const client=core({openCachedMedia:()=>{++calls;return new Promise(resolve=>{complete=resolve;});},closeCachedMedia:async({sessionId})=>{closed.push(sessionId);return null;}});
  const old=cachedMediaView(client,target()),pending=old.open(()=>true);old.invalidate();
  const replacement=cachedMediaView(client,target());await replacement.open(()=>true);assert.equal(calls,1);assert.equal(cachedMediaWork(client).busy(),true);
  complete(descriptor());await pending;assert.equal(old.snapshot().source,null);assert.equal(replacement.snapshot().source,null);assert.deepEqual(closed,["c".repeat(32)]);assert.equal(cachedMediaWork(client).busy(),false);
});
test("malformed and forged resources close the session without trusting URL or dispose callbacks",async()=>{
  for(const mode of ["malformed","external","file","wrongToken"]){let closed=0,forged=0;const client=core({openCachedMedia:async()=>mode==="malformed"?{...descriptor(),mime:"image/svg+xml"}:descriptor(),
    closeCachedMedia:async()=>{++closed;return null;},cachedMediaSource:async()=>mode==="wrongToken"?nativeImageSource({...descriptor(),sessionId:"d".repeat(32)}):{url:mode==="external"?"https://outside.invalid/image":"file:///private",dispose(){++forged;}}});
    const viewer=cachedMediaView(client,target());await viewer.open(()=>true);assert.equal(viewer.snapshot().source,null);assert.equal(closed,1);assert.equal(forged,0);assert.ok(viewer.snapshot().notice);
  }
});
test("missing/unsupported/read failure has no auto retry/download or physical-write unknown claim",async()=>{
  for(const code of ["not_found","unsupported","unavailable","conflict"]){let calls=0;const viewer=cachedMediaView(core({openCachedMedia:async()=>{++calls;throw {code,private:"secret"};}}),target());
    await viewer.open(()=>true);assert.equal(calls,1);assert.equal(viewer.snapshot().source,null);assert.doesNotMatch(viewer.snapshot().notice,/secret|Outcome unknown|accepted/);
  }
});
test("decoder failure clears source and requests closure without reopening or rewriting media metadata",async()=>{
  let opens=0,closes=0;const viewer=cachedMediaView(core({openCachedMedia:async()=>{++opens;return descriptor();},closeCachedMedia:async()=>{++closes;return null;}}),target());
  await viewer.open(()=>true);viewer.decodeFailed();assert.equal(viewer.snapshot().source,null);assert.equal(closes,1);assert.equal(opens,1);assert.match(viewer.snapshot().notice,/cannot be displayed/);
});
test("unrelated text/read-tick/name changes preserve target, actual attachment/delete changes revoke it",()=>{
  const original=cachedMediaFingerprint(message);assert.equal(cachedMediaFingerprint({...message,text:"updated",edited:true,delivery:"read",senderName:"Renamed"}),original);
  assert.notEqual(cachedMediaFingerprint({...message,deleted:true}),original);assert.notEqual(cachedMediaFingerprint({...message,attachment:{...message.attachment!,bytes:"6"}}),original);
});
test("viewer JSON operations are reads on both success and lost transport",async()=>{
  const requests:unknown[]=[];const native=createNativeClient(async(_,args)=>{requests.push(JSON.parse(args.raw as string));return {ok:true,value:null};});
  await native.openCachedMedia({thread,selection:target().selection});await native.closeCachedMedia({sessionId:"c".repeat(32)});
  assert.deepEqual(requests.map(value=>(value as {method:string}).method),["openCachedMedia","closeCachedMedia"]);
  const lost=createNativeClient(async()=>{throw Error("lost read");});await assert.rejects(lost.openCachedMedia({thread,selection:target().selection}),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);
  await assert.rejects(lost.closeCachedMedia({sessionId:"c".repeat(32)}),cause=>(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined);
});


test("only an observed non-null different History owner revokes equal-label cached media",()=>{
  const original=target();
  for(const observed of [null,undefined,owner,{...owner}])assert.equal(cachedMediaOwnerChanged(original,observed),false);
  for(const observed of [{...owner,accountId:"replaced"},{...owner,sessionId:"d".repeat(32)},{...owner,contextToken:"e".repeat(32)}]){
    assert.equal(cachedMediaOwnerChanged(original,observed),true);
    assert.equal(original.fingerprint,cachedMediaFingerprint(message),"visible row fields deliberately stay identical");
  }
});

test("observed new owner clears an already displayed source without another open",async()=>{
  const closed:string[]=[];let opens=0;const original=target();
  const viewer=cachedMediaView(core({openCachedMedia:async()=>{++opens;return descriptor();},closeCachedMedia:async({sessionId})=>{closed.push(sessionId);return null;}}),original);
  await viewer.open(()=>true);assert.ok(viewer.snapshot().source);
  if(cachedMediaOwnerChanged(original,{...owner,contextToken:"d".repeat(32)}))viewer.invalidate();
  assert.equal(viewer.snapshot().source,null);assert.deepEqual(closed,[descriptor().sessionId]);assert.equal(opens,1);
});

test("same-row held open cannot display after a newly observed owner proof",async()=>{
  let finish!:(value:CachedMediaDescriptor)=>void;const closed:string[]=[];const original=target();let observed={...owner};
  const viewer=cachedMediaView(core({openCachedMedia:()=>new Promise(resolve=>{finish=resolve;}),closeCachedMedia:async({sessionId})=>{closed.push(sessionId);return null;}}),original);
  const pending=viewer.open(()=>!cachedMediaOwnerChanged(original,observed));observed={...owner,contextToken:"e".repeat(32)};
  if(cachedMediaOwnerChanged(original,observed))viewer.invalidate();
  finish(descriptor());await pending;assert.equal(viewer.snapshot().source,null);assert.deepEqual(closed,[descriptor().sessionId]);
});

test("native audio/video source uses only raw IPC bytes with exact negative MIME/length expectations",async()=>{
  for(const kind of ["audio","video"] as const){const calls:unknown[]=[],expected=descriptor(kind),body=new Uint8Array([1,2,3,4,5]);
    const native=createNativeClient(async(command,args)=>{calls.push({command,args});return kind==="audio"?body.buffer:body;});
    const source=await native.cachedMediaSource(expected);assert.equal(validMediaResource(source,expected),true);assert.match(source.url,/^blob:/);
    assert.deepEqual(calls,[{command:"cached_media_bytes",args:{sessionId:expected.sessionId,expectedMime:expected.mime,expectedLength:"5"}}]);source.dispose();
  }
});
test("binary adapter rejects JSON/base64/foreign views/wrong size and native errors without constructing a resource",async()=>{
  for(const body of [null,"AQIDBAU=",[1,2,3,4,5],{body:new Uint8Array(5)},new Blob(["12345"]),new DataView(new ArrayBuffer(5)),new ArrayBuffer(4),new Uint8Array(6)]){
    const native=createNativeClient(async()=>body);await assert.rejects(native.cachedMediaSource(descriptor("audio")));
  }
  let calls=0;const native=createNativeClient(async()=>{++calls;throw Error("private native details");});
  await assert.rejects(native.cachedMediaSource({...descriptor("audio"),mime:"video/webm"}));assert.equal(calls,0);
  await assert.rejects(native.cachedMediaSource(descriptor("audio")),cause=>(cause as {code?:string;outcomeUnknown?:boolean;message?:string}).code==="unavailable"
    &&(cause as {outcomeUnknown?:boolean}).outcomeUnknown===undefined&&!JSON.stringify(cause).includes("private"));assert.equal(calls,1);
});
test("descriptor equality is captured before awaited native bytes, not recaptured from mutable caller input",async()=>{
  let finish!:(value:ArrayBuffer)=>void;const input=descriptor("audio"),original={...input};const native=createNativeClient(()=>new Promise(resolve=>{finish=resolve;}));
  const pending=native.cachedMediaSource(input);input.mime="audio/mpeg";input.byteLength="6";finish(new ArrayBuffer(5));const source=await pending;
  assert.equal(validMediaResource(source,original),true);assert.equal(validMediaResource(source,input),false);source.dispose();
});
test("owned resource provenance cannot be copied, deserialized or rebound to another session/MIME",()=>{
  const expected=descriptor("audio"),source=blobMediaSource(expected,new Blob([new Uint8Array(5)],{type:expected.mime}));
  assert.equal(validMediaResource(source,expected),true);assert.equal(validMediaResource({...source},expected),false);assert.throws(()=>JSON.stringify(source));
  assert.equal(validMediaResource(source,{...expected,sessionId:"d".repeat(32)}),false);assert.equal(validMediaResource(source,{...expected,mime:"audio/mpeg"}),false);
  assert.throws(()=>blobMediaSource(expected,new Blob([new Uint8Array(5)],{type:"audio/mpeg"})));source.dispose();assert.equal(validMediaResource(source,expected),false);
});
test("actual client open lane spans held byte materialization; close revokes immediately but never admits overlapping open",async()=>{
  let finish!:(value:ReturnType<typeof blobMediaSource>)=>void,opens=0,closes=0;const expected=descriptor("audio");
  const client=core({openCachedMedia:async()=>{++opens;return expected;},cachedMediaSource:()=>new Promise(resolve=>{finish=resolve;}),closeCachedMedia:async()=>{++closes;return null;}});
  const old=cachedMediaView(client,target()),pending=old.open(()=>true);for(let index=0;index<10;++index)await Promise.resolve();
  assert.equal(cachedMediaWork(client).busy(),true);old.invalidate();assert.equal(closes,1,"known native token closes while binary read remains actual pending");
  const replacement=cachedMediaView(client,target());await replacement.open(()=>true);assert.equal(opens,1);assert.equal(cachedMediaWork(client).busy(),true);
  const source=blobMediaSource(expected,new Blob([new Uint8Array(5)],{type:expected.mime}));finish(source);await pending;
  assert.equal(validMediaResource(source,expected),false);assert.equal(closes,1);assert.equal(replacement.snapshot().source,null);assert.equal(cachedMediaWork(client).busy(),false);
});
test("late materialization checks original predicate even without a new descriptor response",async()=>{
  let finish!:(value:ReturnType<typeof blobMediaSource>)=>void,current=true,closes=0;const expected=descriptor("video");
  const viewer=cachedMediaView(core({openCachedMedia:async()=>expected,cachedMediaSource:()=>new Promise(resolve=>{finish=resolve;}),closeCachedMedia:async()=>{++closes;return null;}}),target());
  const pending=viewer.open(()=>current);for(let index=0;index<10;++index)await Promise.resolve();current=false;
  const source=binaryMediaSource(expected,new ArrayBuffer(5));finish(source);await pending;assert.equal(viewer.snapshot().source,null);assert.equal(validMediaResource(source,expected),false);assert.equal(closes,1);
});
test("adopted Blob resource disposes exactly once on decoder failure/repeated cleanup and never reopens",async()=>{
  const original=URL.revokeObjectURL;let revocations=0,closes=0,opens=0;URL.revokeObjectURL=url=>{++revocations;original.call(URL,url);};
  try{const expected=descriptor("audio"),source=binaryMediaSource(expected,new ArrayBuffer(5));const viewer=cachedMediaView(core({openCachedMedia:async()=>{++opens;return expected;},cachedMediaSource:async()=>source,closeCachedMedia:async()=>{++closes;return null;}}),target());
    await viewer.open(()=>true);await viewer.open(()=>true);assert.equal(opens,1);viewer.decodeFailed();viewer.invalidate();source.dispose();assert.equal(revocations,1);assert.equal(closes,1);assert.equal(viewer.snapshot().source,null);
  }finally{URL.revokeObjectURL=original;}
});


test("gallery keeps exact rows and album members within the original observed topic and gap run", () => {
  const photo = { ...message.attachment!, kind: "photo" as const, attachmentId: "photo:4" };
  const video = { ...photo, kind: "video" as const, attachmentId: "video:4", mime: "video/webm" };
  const grouped = { ...message, groupedId: "grouped" };
  const telegramVideo = { ...grouped, messageId: "video", rowKey: "2", mediaKind: "video", attachment: { ...message.attachment!, kind: "video" } };
  const album = { ...message, rowKey: "3", messageId: "album", attachment: null, attachments: [photo, video] };
  const spoiler = { ...message, rowKey: "4", messageId: "spoiler", attachment: { ...photo, hasSpoiler: true } };
  const audio = { ...message, rowKey: "5", messageId: "audio", mediaKind: "voice", attachment: { ...message.attachment!, kind: "voice" } };
  const elsewhere = { ...message, rowKey: "6", messageId: "other-topic", topicId: "other" };
  const echo = { ...message, rowKey: "7", messageId: "local:echo" };
  const later = { ...message, rowKey: "8", messageId: "past-gap" };
  const messageItem = (value: Message) => ({ kind: "message" as const, message: value });
  const page: HistoryPage = { ownerContext: owner, moreOlder: true, moreNewer: true, items: [
    grouped, telegramVideo, elsewhere, album, spoiler, audio, echo,
  ].map(messageItem) };
  page.items.push({ kind: "gap", gapId: "gap" }, messageItem(later));
  const original = cachedMediaTarget(thread, album, owner, video.attachmentId)!;
  const entries = cachedMediaGallery(original, page);
  assert.deepEqual(entries.map(item => [item.selection.messageId, item.attachmentId ?? null]), [
    ["message", null], ["video", null], ["album", "photo:4"], ["album", "video:4"],
  ]);
  assert.equal(entries.at(-1), original, "directly clicked inner attachment stays selected");
  assert.equal(cachedMediaMoveObserved(entries[1], entries[2], page), true);
  for (const to of [cachedMediaTarget(thread, elsewhere, owner)!, cachedMediaTarget(thread, later, owner)!,
    { ...entries[2], thread: { ...thread, chatId: "other-chat" } }]) {
    assert.equal(cachedMediaMoveObserved(entries[1], to, page), false);
  }
  assert.equal(cachedMediaMoveObserved(entries[1], entries[2], { ...page, items: [messageItem(telegramVideo), {kind:"gap",gapId:"new"}, messageItem(album)] }), false);
  assert.equal(cachedMediaMoveObserved(entries[1], entries[2], { ...page, ownerContext: { ...owner, contextToken: "e".repeat(32) } }), false);
  assert.equal(cachedMediaMoveObserved(entries[1], entries[2], { ...page, items: [messageItem(telegramVideo), messageItem({ ...album, attachments: [{ ...photo, name: "changed" }, video] })] }), false);
  assert.equal(cachedMediaObserved(original, { ...page, items: [] }), true, "losing the viewport alone keeps an already installed source");
  assert.equal(cachedMediaObserved(original, { ...page, items: [] }, true), false, "movement requires full current row evidence");
  assert.deepEqual(cachedMediaGallery(cachedMediaTarget(thread, audio, owner)!, page).map(item => item.selection.messageId), ["audio"]);
});

test("audio playlist follows only immediate observed same-kind tracks inside the original run", () => {
  const track = (rowKey: string, messageId: string, kind: "voice" | "music", spoiler = false): Message => ({
    ...message, rowKey, messageId, mediaKind: kind, attachment: { ...message.attachment!, kind, hasSpoiler: spoiler },
  });
  const item = (value: Message) => ({ kind: "message" as const, message: value });
  const first = track("2", "first", "voice"), second = track("4", "second", "voice");
  const music = track("3", "music", "music"), spoiler = track("5", "spoiler", "voice", true);
  const later = track("6", "later", "voice"), otherTopic = { ...later, rowKey: "7", messageId: "another-topic", topicId: "other" };
  const after = track("8", "after-other", "voice");
  const page: HistoryPage = { ownerContext: owner, moreOlder: true, moreNewer: true,
    items: [first, music, second, spoiler, later, otherTopic, after].map(item) };
  const original = cachedMediaTarget(thread, first, owner)!;
  const [start, next] = cachedMediaGallery(original, page);
  assert.deepEqual(cachedMediaGallery(original, page).map(entry => entry.selection.messageId), ["first", "second"]);
  assert.equal(next.audioKind, "voice");
  assert.equal(cachedMediaMoveObserved(start, next, page), true);
  assert.equal(cachedMediaMoveObserved(next, start, page), true);
  assert.equal(cachedMediaMoveObserved(next, cachedMediaTarget(thread, spoiler, owner)!, page), false);
  assert.deepEqual(cachedMediaGallery(cachedMediaTarget(thread, music, owner)!, page).map(entry => entry.selection.messageId), ["music"]);
  assert.deepEqual(cachedMediaGallery(cachedMediaTarget(thread, later, owner)!, page).map(entry => entry.selection.messageId), ["later"]);
  for (const boundary of [item(otherTopic), {kind:"gap" as const,gapId:"gap"}, item(track("9", "newly-observed", "voice")),
    item({ ...track("9", "unknown", "voice"), attachment: null }), item({ ...track("9", "local:pending", "voice"), delivery: "sending" })]) {
    assert.equal(cachedMediaMoveObserved(start, next, { ...page, items: [item(first), boundary, item(second)] }), false);
  }
  assert.equal(cachedMediaMoveObserved(start, next, { ...page, items: [item(first)] }), false);
});

test("gallery navigation reserves the actual lane through close and rejects missing close acknowledgement", async () => {
  for (const ok of [true, false]) {
    let release!: () => void;
    const held = new Promise<void>(resolve => { release = resolve; });
    const calls: string[] = [];
    const fingerprints: (string | undefined)[] = [];
    const client = core({
      openCachedMedia: async ({ selection, galleryFingerprint }) => { calls.push(selection.messageId); fingerprints.push(galleryFingerprint); return descriptor(); },
      closeCachedMedia: async () => { calls.push("close"); await held; if (!ok) throw Error("close lost"); return null; },
    });
    const initial = target();
    const viewer = cachedMediaView(client, initial);
    const next = cachedMediaTarget(thread, { ...message, rowKey: "2", messageId: "next" }, owner)!;
    await viewer.open(() => true);
    const replacing = viewer.move(next, () => true, () => calls.push("detach"));
    assert.equal(cachedMediaWork(client).busy(), true);
    assert.equal(viewer.snapshot().source, null);
    assert.deepEqual(calls, ["message", "detach", "close"]);
    await cachedMediaView(client, next).open(() => true);
    assert.equal(calls.length, 3, "another viewer cannot acquire the occupied lane");
    release();
    await replacing;
    assert.deepEqual(calls, ok ? ["message", "detach", "close", "next"] : ["message", "detach", "close"]);
    assert.deepEqual(fingerprints, ok ? [undefined, next.fingerprint] : [undefined]);
    assert.equal(viewer.snapshot().target, ok ? next : initial);
    assert.equal(viewer.snapshot().navigationBlocked, !ok);
    if (!ok) assert.match(viewer.snapshot().notice, /Could not close the previous attachment/);
    viewer.invalidate();
  }
});


test("gallery freshness is scoped and only a post-invalidation History request can renew it", () => {
  const history = cachedGalleryHistory(thread);
  const makePage = (): HistoryPage => ({ ownerContext: owner, items: [], moreOlder: false, moreNewer: false });
  const original = history.record(makePage(), history.revision());
  const outstanding = history.revision();
  let invalidations = 0;
  const stop = history.subscribe(() => { ++invalidations; });
  history.observe({ kind: "account", accountId: "foreign" });
  history.observe({ kind: "topics", accountId: thread.accountId, chatId: "foreign" });
  assert.equal(history.current(original), true);
  assert.equal(invalidations, 0);
  history.observe({ kind: "account", accountId: thread.accountId });
  assert.equal(invalidations, 1);
  assert.equal(history.current(original), false);
  assert.equal(history.current(history.record(makePage(), outstanding)), false);
  const refreshed = history.record(makePage(), history.revision());
  assert.equal(history.current(refreshed), true);
  history.observe({ kind: "topics", accountId: thread.accountId, chatId: thread.chatId });
  assert.equal(history.current(refreshed), false);
  assert.equal(invalidations, 2);
  stop();
  history.observe({ kind: "historyClear", accountId: thread.accountId, chatId: thread.chatId });
  assert.equal(invalidations, 2);
});
