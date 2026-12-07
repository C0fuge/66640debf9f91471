import test from "node:test";
import assert from "node:assert/strict";
import type { listen } from "@tauri-apps/api/event";
import { createNativeClient,validNotificationThread } from "../src/core/adapters/native";
import { defaultPreferences,normalizePreferencesView,validPreferences } from "../src/preferences/model";

test("notification targets keep exact opaque account/chat/topic identities",()=>{
  const thread={accountId:"account:one",chatId:"same",topicId:"topic:one"};
  assert(validNotificationThread(thread));assert(validNotificationThread({...thread,topicId:null}));
  for(const bad of [{...thread,accountId:""},{...thread,chatId:3},{...thread,topicId:undefined},
    {...thread,extra:"ignored"},{...thread,accountId:"я".repeat(129)}])assert(!validNotificationThread(bad));
});

test("native navigation subscribes before consuming pending click and cleans up",async()=>{
  const target={accountId:"second",chatId:"same",topicId:"42"};
  let callback:(()=>void)|undefined,unsubscribed=false,reads=0;
  const client=createNativeClient(async(command,args)=>{
    assert.equal(command,"take_notification_open");assert.deepEqual(args,{});assert(callback);
    reads++;return reads===1?target:{...target,accountId:"other",topicId:null};
  },(async(name:string,listener:()=>void)=>{assert.equal(name,"desktop-notification-open");callback=listener;return()=>{unsubscribed=true;};}) as unknown as typeof listen);
  const selected:unknown[]=[];const stop=await client.onNotificationOpen(value=>selected.push(value));
  await new Promise(resolve=>setImmediate(resolve));assert.deepEqual(selected,[target]);
  callback!();await new Promise(resolve=>setImmediate(resolve));assert.equal(selected.length,2);
  stop();assert(unsubscribed);callback!();await new Promise(resolve=>setImmediate(resolve));assert.equal(selected.length,2);
});

test("notification preferences reject malformed policy and preserve explicit opt-outs",()=>{
  const off={...defaultPreferences,notifications:{enabled:false,reactions:false,sound:false,excludedAccounts:["second"]}};
  assert(validPreferences(off));assert.deepEqual(normalizePreferencesView({revision:"1",preferences:off})?.preferences,off);
  assert(!validPreferences({...off,notifications:{...off.notifications,excludedAccounts:["same","same"]}}));
  assert(!validPreferences({...off,notifications:{...off.notifications,previews:true}}));
});
