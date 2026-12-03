import assert from "node:assert/strict";
import test from "node:test";
import type { CoreChange,CoreClient,CoreRequest,ThreadKey } from "../src/core";
import { createClient } from "../src/core/adapters/client";
import { createBrowserClient } from "../src/core/adapters/browser";
import { createNativeClient } from "../src/core/adapters/native";
import { clearHistorySession } from "../src/components/clearHistory";
const thread:ThreadKey={accountId:"account",chatId:"42",topicId:null};
class Socket {
 protocol="ch-core-v1";sent:{id:string;request:CoreRequest}[]=[];onopen?:()=>void;onclose?:()=>void;onmessage?:(e:{data:string})=>void;
 send(raw:string){const frame=JSON.parse(raw);if(frame.request)this.sent.push(frame);}close(){this.onclose?.();}receive(value:unknown){this.onmessage?.({data:JSON.stringify(value)});}open(){this.onopen?.();this.receive({ready:true});}
}
async function transport(kind:"socket"|"tauri"){
 const socket=new Socket(),calls:{request:CoreRequest;finish:(value:unknown)=>void}[]=[];
 let deliver!:(change:CoreChange)=>void;
 const listen:NonNullable<Parameters<typeof createNativeClient>[1]>=async(event,handler)=>{
  assert.equal(event,"core-change");deliver=payload=>handler({event:"core-change",id:1,payload} as Parameters<typeof handler>[0]);return()=>{};
 };
 const client=kind==="tauri"?createNativeClient(async(command,args)=>{
  assert.ok(command==="core_request"||command==="clear_history_request");assert.deepEqual(Object.keys(args),["raw"]);
  return new Promise(resolve=>calls.push({request:JSON.parse(args.raw as string),finish:value=>resolve({ok:true,value})}));
 },listen):createBrowserClient("synthetic",()=>socket as unknown as WebSocket);
 const subscribing=client.subscribe(()=>{});if(kind==="socket")socket.open();const stop=await subscribing;
 if(kind==="socket")deliver=change=>socket.receive({change});
 let cursor=0;
 function latest(){if(kind==="socket")for(const frame of socket.sent.slice(cursor)){calls.push({request:frame.request,finish:value=>socket.receive({id:frame.id,reply:{ok:true,value}})});++cursor;}return calls.at(-1)!;}
 return {client,calls,latest,reset(){deliver({kind:"reset"});},close(){stop();if(kind==="socket")socket.close();}};
}
const cases=(client:CoreClient,generation:string)=>[
 {name:"history",run:()=>client.history({thread,window:{kind:"latest"},limit:32}),value:{historyGeneration:generation,items:[{kind:"gap",gapId:"old-gap"}],moreOlder:true,moreNewer:true,ownerContext:null}},
 {name:"openCachedMessage",run:()=>client.openCachedMessage({thread,messageId:"123",context:"cached",limit:32}),value:{historyGeneration:generation,target:"123",items:[{kind:"gap",gapId:"old-navigation-gap"}],moreOlder:true,moreNewer:true,ownerContext:null}},
 {name:"search",run:()=>client.search({thread,query:"Synthetic",limit:32,offset:0,context:null,utcOffsetMinutes:0}),value:{historyGeneration:generation,hits:[],nextOffset:32,context:"old-context",invalidFilters:[]}},
 {name:"listPinnedMessages",run:()=>client.listPinnedMessages({thread,limit:32,cursor:null}),value:{historyGeneration:generation,thread,items:[],nextCursor:"old-pins"}},
 {name:"searchMedia",run:()=>client.searchMedia({thread,kind:"photo",query:null,limit:32,cursor:null}),value:{historyGeneration:generation,thread,kind:"photo",query:null,items:[],nextCursor:"old-media"}},
 {name:"openCachedMedia",run:()=>client.openCachedMedia({thread,selection:{messageId:"123",rowKey:"1",ownerContext:{accountId:"account",sessionId:"a".repeat(32),contextToken:"b".repeat(32)}}}),value:{historyGeneration:generation,sessionId:"c".repeat(32),kind:"image",mime:"image/png",byteLength:"5"}},
 {name:"listChats",run:()=>client.listChats({accountId:"account",archived:null}),value:[{lastMessagePreview:"Old cached text"}]},
 {name:"listFolderChats",run:()=>client.listFolderChats({accountId:"account",folderId:"folder",context:"cached",query:""}),value:{items:[{chat:{lastMessagePreview:"Old folder text"}}]}},
];
for(const kind of ["socket","tauri"] as const){
 test(`${kind}: lag reset rejects every original pre-clear projection without disconnect and allows fresh current reads`,async()=>{
  const io=await transport(kind);try{
   const seeded=cases(io.client,"12:1")[0],seed=seeded.run();io.latest().finish(seeded.value);await seed;
   const held=cases(io.client,"12:1").map(item=>{const work=item.run(),reply=io.latest();return {item,reply,rejected:assert.rejects(work,{code:"conflict"},item.name)};});
   const count=io.calls.length;io.reset();assert.equal(io.calls.length,count,"reset issues no clear, review, status or other RPC");
   for(const {item,reply} of held)reply.finish(item.value);await Promise.all(held.map(item=>item.rejected));
   for(const item of cases(io.client,"12:2")){const work=item.run();io.latest().finish(item.value);assert.deepEqual(await work,item.value,item.name);}
   // Reset alone asserts no committed generation. A fresh same-generation read
   // remains valid when lag lost an unrelated event, avoiding permanent denial.
   io.reset();const fresh=cases(io.client,"12:2")[0],work=fresh.run();io.latest().finish(fresh.value);assert.deepEqual(await work,fresh.value);
  }finally{io.close();}
 });
 test(`${kind}: one reset boundary precedes all listeners and permits synchronous fresh folder recovery`,async()=>{
  const io=await transport(kind);let replacement:Promise<unknown>|undefined;
  const first=await io.client.subscribe(change=>{if(change.kind==="reset")replacement=io.client.listFolderChats({accountId:"account",folderId:"folder",context:"fresh",query:""});});
  const last=await io.client.subscribe(()=>{});
  try{io.reset();assert.ok(replacement);const result={items:[{chat:{lastMessagePreview:"Fresh surviving text"}}]};io.latest().finish(result);assert.deepEqual(await replacement,result);}
  finally{first();last();io.close();}
 });
 test(`${kind}: reset retains pending/unknown receipts across remount and status never heals unknown`,async()=>{
  const io=await transport(kind),make=()=>{const state=clearHistorySession(io.client,thread,()=>({read:true,scope:"original-owner"}));state.activate();return state;};
  let state=make();try{
   const read=state.read();io.latest().finish({thread,accountLabel:"Synthetic account",peerLabel:"Synthetic human",kind:"dm",boundaryId:"123",context:"opaque",canClear:true});await read;
   const perform=state.perform(state.review()!),final=io.latest(),count=io.calls.length;
   io.reset();assert.equal(io.calls.length,count);state.dispose();state=make();assert.equal(state.snapshot().receipts[0].phase,"pending");
   final.finish({thread,attempt:"safe-reset-attempt",status:"pending"});await perform;assert.equal(state.snapshot().receipts[0].phase,"pending");
   const id=state.snapshot().receipts[0].id,status=state.status(id);io.latest().finish({thread,attempt:"safe-reset-attempt",status:"unknown"});await status;
   const before=io.calls.length;io.reset();state.dispose();state=make();assert.equal(io.calls.length,before);assert.equal(state.snapshot().receipts[0].phase,"unknown");
   const observe=state.status(id);io.latest().finish({thread,attempt:"safe-reset-attempt",status:"acknowledged"});await observe;assert.equal(state.snapshot().receipts[0].phase,"unknown");
   assert.deepEqual(io.calls.map(call=>call.request.method),["reviewClearHistory","clearHistory","clearHistoryStatus","clearHistoryStatus"]);
  }finally{state.dispose();io.close();}
 });
}

test("shared projection observation retains remaining listeners and retries a failed subscription",async()=>{
 let deliver!:(change:CoreChange)=>void,subscriptions=0,stops=0,firstEvents=0,lastEvents=0,refuse=true;
 const client=createClient(async()=>({ok:true,value:null}),async listener=>{++subscriptions;if(refuse)throw {code:"unavailable"};deliver=listener;return()=>{++stops;};});
 await assert.rejects(client.subscribe(()=>{}),{code:"unavailable"});refuse=false;
 const first=await client.subscribe(()=>{++firstEvents;}),last=await client.subscribe(()=>{++lastEvents;});assert.equal(subscriptions,2);
 first();first();deliver({kind:"reset"});assert.equal(firstEvents,0);assert.equal(lastEvents,1);assert.equal(stops,0);
 last();last();assert.equal(stops,1);const again=await client.subscribe(()=>{});assert.equal(subscriptions,3);again();assert.equal(stops,2);
});
