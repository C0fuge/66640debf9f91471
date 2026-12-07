import { clearHistoryMethods,type ClearHistoryMethod } from "../clearHistory";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createClient, failure, isChange } from "./client";
import type { CachedMediaDescriptor, ThreadKey } from "../index";
import { binaryMediaSource,nativeImageSource,validCachedMedia } from "../mediaSource";

export function createNativeClient(invokeCore: (command: string, args: Record<string, unknown>) => Promise<unknown> = invoke, listenCore: typeof listen = listen) {
  const client=createClient(request => clearHistoryMethods.includes(request.method as ClearHistoryMethod)?invokeCore("clear_history_request",{raw:JSON.stringify(request)}):invokeCore("core_request", {raw:JSON.stringify(request)}), async listener => {
    try {
      const stop = await listenCore<unknown>("core-change", ({ payload }) => {
        listener(isChange(payload) ? payload : { kind: "reset" });
      });
      let active = true;
      return () => {
        if (active) {
          active = false;
          stop();
        }
      };
    } catch {
      throw failure("unavailable");
    }
  });
  return {...client,async onNotificationOpen(listener:(thread:ThreadKey)=>void){
    let active=true;
    const take=async()=>{
      try {
        const thread=await invokeCore("take_notification_open",{});
        if(active&&validNotificationThread(thread))listener(thread);
      } catch {}
    };
    const stop=await listenCore("desktop-notification-open",()=>{void take();});
    void take();
    return ()=>{active=false;stop();};
  },async cachedMediaSource(input:CachedMediaDescriptor){
    const descriptor={...input};
    if(!validCachedMedia(descriptor))throw failure("unsupported");
    if(descriptor.kind==="image")return nativeImageSource(descriptor);
    let body:unknown;
    try{body=await invokeCore("cached_media_bytes",{sessionId:descriptor.sessionId,expectedMime:descriptor.mime,expectedLength:descriptor.byteLength});}
    catch{throw failure("unavailable");}
    return binaryMediaSource(descriptor,body);
  }};
}

export function validNotificationThread(value:unknown):value is ThreadKey {
  if(!value||typeof value!=="object"||Array.isArray(value))return false;
  const row=value as Record<string,unknown>;
  const id=(v:unknown)=>typeof v==="string"&&v.length>0&&new TextEncoder().encode(v).length<=256;
  return Object.keys(row).length===3&&id(row.accountId)&&id(row.chatId)&&(row.topicId===null||id(row.topicId));
}
