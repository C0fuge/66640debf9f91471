import test from "node:test";
import assert from "node:assert/strict";
import type { listen } from "@tauri-apps/api/event";
import { createNativeClient,validNotificationThread } from "../src/core/adapters/native";
import { defaultPreferences,defaultQuietHours,normalizePreferencesView,samePreferences,validPreferences } from "../src/preferences/model";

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
    reads++;
    if (reads === 1) return target;
    if (reads === 2) return { thread: { ...target, accountId: "other", topicId: null }, compose: true };
    return { thread: target, compose: true, extra: true };
  },(async(name:string,listener:()=>void)=>{assert.equal(name,"desktop-notification-open");callback=listener;return()=>{unsubscribed=true;};}) as unknown as typeof listen);
  const selected:unknown[]=[];const stop=await client.onNotificationOpen((thread, compose)=>selected.push({ thread, compose }));
  await new Promise(resolve=>setImmediate(resolve));assert.deepEqual(selected,[{ thread: target, compose: undefined }]);
  callback!();await new Promise(resolve=>setImmediate(resolve));
  assert.deepEqual(selected[1], { thread: { ...target, accountId: "other", topicId: null }, compose: true });
  callback!();await new Promise(resolve=>setImmediate(resolve));assert.equal(selected.length,2);
  stop();assert(unsubscribed);callback!();await new Promise(resolve=>setImmediate(resolve));assert.equal(selected.length,2);
});

test("notification preferences reject malformed policy and preserve explicit opt-outs",()=>{
  const off={...defaultPreferences,notifications:{enabled:false,reactions:false,sound:false,excludedAccounts:["second"]}};
  assert(validPreferences(off));assert.deepEqual(normalizePreferencesView({revision:"1",preferences:off})?.preferences,off);
  assert(!validPreferences({...off,notifications:{...off.notifications,excludedAccounts:["same","same"]}}));
  assert(!validPreferences({...off,notifications:{...off.notifications,previews:true}}));
});

test("notification quiet hours are optional, exact and equivalent to the disabled default only",()=>{
  const withNotifications=(change:Record<string,unknown>)=>({
    ...defaultPreferences,notifications:{...defaultPreferences.notifications,...change},
  });
  const overnight=withNotifications({quietHours:{enabled:true,start:"23:45",end:"06:10"},mentionMuted:true});
  assert(validPreferences(overnight));
  assert.deepEqual(normalizePreferencesView({revision:"2",preferences:overnight})?.preferences,overnight);
  assert(!samePreferences(overnight,defaultPreferences));
  const disabled=withNotifications({quietHours:defaultQuietHours,mentionMuted:false});
  assert(validPreferences(disabled));assert(samePreferences(disabled,defaultPreferences));
  const storedInactive=withNotifications({quietHours:{enabled:false,start:"05:15",end:"05:15"}});
  assert(validPreferences(storedInactive));assert(!samePreferences(storedInactive,defaultPreferences));
  for(const start of ["1:05","24:00","03:61","03:09:00","01:24\n","１２:４５"]) {
    assert(!validPreferences(withNotifications({quietHours:{enabled:false,start,end:"01:00"}})));
  }
  for(const bad of [{quietHours:null},{quietHours:{enabled:false,start:"01:00"}},{quietHours:{...defaultQuietHours,tz:"UTC"}},
    {quietHours:{...defaultQuietHours,enabled:0}},{mentionMuted:null},{mentionMuted:"false"}]) {
    assert(!validPreferences(withNotifications(bad)));
  }
});
