import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createClient, failure, isChange } from "./client";

export function createNativeClient(invokeCore: (command: string, args: Record<string, unknown>) => Promise<unknown> = invoke) {
  const client=createClient(request => invokeCore("core_request", { request }), async listener => {
    try {
      const stop = await listen<unknown>("core-change", ({ payload }) => {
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
  return {...client,cachedMediaUrl(sessionId:string){
    if(!/^[a-f0-9]{32}$/.test(sessionId))throw failure("invalid_request");
    return `ch-media://localhost/${sessionId}`;
  }};
}
