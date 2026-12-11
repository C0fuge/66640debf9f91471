import type { CoreClient, HistoryPage, ThreadKey } from "../../core";
import { validCachedHistory } from "./cachedSearch";
import { failureCode } from "./shared";

export type OpenPreview = (messageId:string,context:string,current:()=>boolean)=>Promise<string|null>;
export const cachedPreviewContext=(value:unknown):value is string=>typeof value==="string"&&value.length>0&&new TextEncoder().encode(value).length<=4096;
// One actual open shared by the two preview panels, retained while either modal
// closes/reopens. Invalidating an intent does not pretend its request settled.
export function previewNavigation(client:CoreClient,thread:ThreadKey) {
  let busy=false,epoch=0;const listeners=new Set<()=>void>();
  const changed=()=>listeners.forEach(listener=>listener());
  async function openWith(messageId: string, current: () => boolean, read: () => Promise<HistoryPage>, adopt: (page: HistoryPage) => void): Promise<string | null> {
    if (busy || !current()) return null;
    const original = ++epoch;
    busy = true;
    changed();
    const active = () => original === epoch && current();
    try {
      const page = await read();
      if (!active()) return null;
      if (!validCachedHistory(page, thread, messageId)) throw { code: "internal" };
      adopt(page);
      return null;
    } catch (cause) {
      if (!active()) return null;
      switch (failureCode(cause)) {
        case "not_found": return "This message is not saved here.";
        case "conflict": return "This saved-message link expired or changed. Refresh previews.";
        case "unavailable": return "Saved messages cannot be opened right now.";
        default: return "Could not open this saved message.";
      }
    } finally { busy = false; changed(); }
  }
  return {
    busy: () => busy,
    subscribe(listener: () => void) { listeners.add(listener); return () => { listeners.delete(listener); }; },
    invalidate() { ++epoch; },
    openWith,
    open(messageId: string, context: string, current: () => boolean, adopt: (page: HistoryPage) => void) {
      if (!cachedPreviewContext(context)) return Promise.resolve(null);
      return openWith(messageId, current, () => client.openCachedMessage({ thread, messageId, limit: 50, context }), adopt);
    },
  };
}
