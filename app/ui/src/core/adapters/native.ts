import { clearHistoryMethods,type ClearHistoryMethod } from "../clearHistory";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createClient, failure, isChange } from "./client";
import type { CachedMediaDescriptor } from "../index";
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
  return {...client,async cachedMediaSource(input:CachedMediaDescriptor){
    const descriptor={...input};
    if(!validCachedMedia(descriptor))throw failure("unsupported");
    if(descriptor.kind==="image")return nativeImageSource(descriptor);
    let body:unknown;
    try{body=await invokeCore("cached_media_bytes",{sessionId:descriptor.sessionId,expectedMime:descriptor.mime,expectedLength:descriptor.byteLength});}
    catch{throw failure("unavailable");}
    return binaryMediaSource(descriptor,body);
  }};
}
