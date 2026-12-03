import type { CoreClient, MediaSearchKind, MediaSearchPage, PinnedPreview, PluginSummary, ThreadKey } from "../../core";
import { validPinnedPage } from "./pinnedPages";
import { failureText } from "./shared";

const defaults: MediaSearchKind[] = ["photo", "video", "music", "voice", "document", "link"];
const known: MediaSearchKind[] = [...defaults, "gif", "round"];
export function mediaKinds(plugin?: PluginSummary | null): MediaSearchKind[] {
  const capability = plugin?.capabilities?.["media.search"];
  if (capability === true) return [...defaults];
  if (!capability || typeof capability !== "object" || Array.isArray(capability)) return [];
  if (capability.kinds === undefined || capability.kinds === null) return [...defaults];
  if (!Array.isArray(capability.kinds) || !capability.kinds.every(kind => typeof kind === "string")) return [];
  return known.filter(kind => (capability.kinds as unknown[]).includes(kind));
}
export function queryValid(query: string | null) { return query === null || new TextEncoder().encode(query).length <= 8192; }
export function validMediaPage(value: unknown, thread: ThreadKey, kind: MediaSearchKind, query: string | null): value is MediaSearchPage {
  return validPinnedPage(value, thread) && "kind" in value && value.kind === kind && "query" in value && value.query === query
    && value.items.every(item => item.sentAt !== "-0");
}
export function sharedMedia(client: CoreClient, thread: ThreadKey, initialKind: MediaSearchKind) {
  let kind = initialKind, query: string | null = null, epoch = 0, pages = 0, generation = 0;
  let items: PinnedPreview[] = [], cursor: string | null = null, busy = false, loaded = false, stale = false, notice = "";
  const cursors = new Set<string>();
  const snapshot = () => ({kind, query, generation, items, busy, loaded, stale, notice, more: cursor !== null,
    capped: cursor !== null && (pages >= 8 || items.length >= 256),
    canLoad: loaded && !busy && !stale && cursor !== null && pages < 8 && items.length < 256});
  function invalidate(reason = "The account changed. Refresh shared media.") {
    ++epoch; ++generation; items = []; cursor = null; pages = 0; loaded = false; stale = true; cursors.clear(); notice = reason;
    // Preserve busy until the actual pending call settles, including stale generations.
  }
  return {
    snapshot, invalidate,
    current(item:PinnedPreview){const original=epoch;return()=>original===epoch&&loaded&&!stale&&items.includes(item);},
    configure(nextKind: MediaSearchKind, nextQuery: string | null) {
      if (kind === nextKind && query === nextQuery) return;
      kind = nextKind; query = nextQuery; invalidate("Search inputs changed. Search again.");
    },
    async read(reset: boolean) {
      if (busy || !queryValid(query) || !reset && !snapshot().canLoad) return;
      const original = ++epoch, requested = reset ? null : cursor, requestedKind = kind, requestedQuery = query;
      const previous = reset ? [] : items;
      if (reset) { ++generation; items = []; cursor = null; loaded = false; pages = 0; cursors.clear(); }
      busy = true; notice = "";
      try {
        const page = await client.searchMedia({thread, kind: requestedKind, query: requestedQuery, limit: 32, cursor: requested});
        if (original !== epoch) return;
        if (!validMediaPage(page, thread, requestedKind, requestedQuery)) throw {code:"internal"};
        const ids = new Set(previous.map(item => item.messageId));
        for (const item of page.items) { if (ids.has(item.messageId)) throw {code:"conflict"}; ids.add(item.messageId); }
        if (page.nextCursor !== null && (page.nextCursor === requested || cursors.has(page.nextCursor))) throw {code:"conflict"};
        if (page.nextCursor !== null) cursors.add(page.nextCursor);
        items = [...previous, ...page.items]; cursor = page.nextCursor; pages = reset ? 1 : pages + 1; loaded = true; stale = false;
      } catch (cause) { if (original === epoch) { stale = true; notice = failureText(cause) + " Refresh shared media before loading more."; } }
      finally { busy = false; }
    },
  };
}

export function watchMedia(client: CoreClient, thread: ThreadKey, session: ReturnType<typeof sharedMedia>,
  changed: () => void, available: () => boolean) {
  let disposed = false, watching = false, failed = false, unsubscribe: (() => void) | undefined;
  void (async () => {
    try {
      const stop = await client.subscribe(change => {
        if (!disposed && (change.kind === "reset" || change.kind === "inventory" || change.kind === "storageUnavailable" || change.kind === "account" && change.accountId === thread.accountId
          || (change.kind === "topics" || change.kind === "historyClear") && change.accountId === thread.accountId && change.chatId === thread.chatId)) {
          session.invalidate(); changed();
        }
      });
      if (disposed) { stop(); return; }
      unsubscribe = stop; watching = true; changed();
    } catch { if (!disposed) { failed = true; session.invalidate(); changed(); } }
  })();
  return {
    snapshot: () => ({watching, failed}),
    async read(reset: boolean) {
      if (disposed || !watching || !available()) return;
      const pending = session.read(reset); changed(); await pending; changed();
    },
    current(item:PinnedPreview){const current=session.current(item);return()=>!disposed&&watching&&available()&&current();},
    dispose() { disposed = true; watching = false; session.invalidate(); unsubscribe?.(); },
  };
}
