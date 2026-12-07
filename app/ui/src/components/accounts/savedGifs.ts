import { validGifSearchPage, validSavedGifs, type SavedGif, type SavedGifs, type SavedGifSelection } from "../../core/savedGifs";
import { disposeMediaResource } from "../../core/mediaSource";
import type { CachedMediaDescriptor, CachedMediaSource, CoreClient, ThreadKey } from "../../core";
import { cachedMediaWork } from "../thread/cachedMedia";

type Preview = { descriptor: CachedMediaDescriptor; resource: CachedMediaSource; gif: SavedGif };
type Notice = "Could not search Telegram GIFs." | "Could not load saved GIFs." | "Could not open this saved GIF." | "This GIF could not be displayed.";

export function savedGifViewer(client: CoreClient, accountId: string, clearPlayer: () => void) {
  const work = cachedMediaWork(client);
  const listeners = new Set<() => void>();
  const changed = () => listeners.forEach(listener => listener());
  let list: SavedGifs | null = null;
  let search: {query:string;nextCursor:string|null} | null = null;
  let preview: Preview | null = null;
  let close: (() => Promise<void>) | null = null;
  let notice: Notice | null = null;
  let listing = false, opening = false;
  let listEpoch = 0, previewEpoch = 0;

  function closePreview() {
    ++previewEpoch;
    clearPlayer();
    const previous = preview, release = close;
    preview = null;
    close = null;
    notice = null;
    disposeMediaResource(previous?.resource);
    if (release) void release();
    changed();
  }

  function invalidate() {
    ++listEpoch;
    list = null;
    search = null;
    closePreview();
  }

  return {
    snapshot: () => ({list, search, preview, listing, opening, busyMedia: work.busy(), notice}),
    source: () => preview?.resource.url ?? null,
    subscribe(listener: () => void) {
      listeners.add(listener);
      const stop = work.subscribe(listener);
      return () => { listeners.delete(listener); stop(); };
    },
    invalidate,
    closePreview,
    decodeFailed(source: string) {
      if (preview?.resource.url !== source) return;
      closePreview();
      notice = "This GIF could not be displayed.";
      changed();
    },
    async load(available: () => boolean, thread: ThreadKey | null = null,
      query: string | null = null, cursor: string | null = null) {
      if (listing || !available()) return;
      listing = true;
      invalidate();
      const epoch = listEpoch;
      const current = () => available() && epoch === listEpoch;
      try {
        if (query !== null) {
          if (!client.searchGifs) throw Error();
          const result = await client.searchGifs({accountId, query, cursor, thread});
          if (!current()) return;
          if (!validGifSearchPage(result)) throw Error();
          list = {context:result.context, gifs:structuredClone(result.gifs)};
          search = {query, nextCursor:result.nextCursor};
        } else {
          const result = thread ? await client.listThreadGifs?.({thread}) : await client.listSavedGifs({accountId});
          if (!current()) return;
          if (!validSavedGifs(result)) throw Error();
          list = structuredClone(result);
        }
      } catch {
        if (current()) notice = query === null ? "Could not load saved GIFs." : "Could not search Telegram GIFs.";
      } finally {
        listing = false;
        changed();
      }
    },
    async open(gif: SavedGif, mode: SavedGifSelection["mode"], available: () => boolean) {
      if (!list?.gifs.includes(gif) || opening || work.busy() || !available()
        || typeof client.cachedMediaSource !== "function") return;
      const {context} = list;
      opening = true;
      closePreview();
      const epoch = previewEpoch;
      const current = () => available() && epoch === previewEpoch;
      try {
        const result = await work.open({purpose:"savedGif", accountId, context, gifId:gif.id, mode}, current,
          release => { close = release; });
        if (!result) return;
        if (!current()) {
          disposeMediaResource(result.resource);
          await result.close();
          return;
        }
        close = result.close;
        preview = {descriptor: result.descriptor, resource: result.resource, gif};
      } catch {
        if (current()) {
          close = null;
          notice = "Could not open this saved GIF.";
        }
      } finally {
        opening = false;
        changed();
      }
    },
  };
}
