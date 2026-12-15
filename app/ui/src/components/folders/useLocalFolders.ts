import { useCallback, useLayoutEffect, useRef, useState } from "react";
import type { CoreChange, CoreClient } from "../../core";
import { LOCAL_FOLDER_QUERY_LIMIT, type LocalFolderPage } from "../../core/localFolders";
import { failureCode, threadId } from "../thread/shared";
import { useSnapshot } from "../useSnapshot";

export const localFolderChange = (e: CoreChange) => e.kind === "localFolders" || e.kind === "reset";

export function useLocalFolders(client: CoreClient, enabled: boolean) {
  const read = useCallback(async () => {
    try {
      return await client.listLocalFolders!({});
    } catch (error) {
      if (failureCode(error) === "unsupported") return null;
      throw error;
    }
  }, [client]);
  return useSnapshot(client, read, localFolderChange, undefined, enabled);
}

function appendPage(head: LocalFolderPage, next: LocalFolderPage): LocalFolderPage {
  const keys = new Set(head.items.map(row => threadId(row.thread)));
  return { ...next, items: [...head.items, ...next.items.filter(row => !keys.has(threadId(row.thread)))] };
}

export function useLocalFolderChats(client: CoreClient, folderId: string | null, query: string, masked: boolean) {
  const previewEpoch = useRef(0);
  const [epochs, setEpochs] = useState({ thumbnails: 0, rows: 0 });
  const loaded = useRef<{ folderId: string; query: string; pages: number } | null>(null);
  // While streaming, only chat titles can match a search in this folder.
  const requestQuery = masked ? "" : Array.from(query.trim()).slice(0, LOCAL_FOLDER_QUERY_LIMIT).join("");
  const read = useCallback(async () => {
    const epoch = previewEpoch.current;
    const params = { folderId: folderId!, query: requestQuery };
    const previous = loaded.current;
    const extent = previous && previous.folderId === folderId && previous.query === requestQuery ? previous.pages : 1;
    let page = await client.listLocalFolderChats!({ ...params, cursor: null });
    let pages = 1;
    while (pages < extent && page.nextCursor && epoch === previewEpoch.current) {
      page = appendPage(page, await client.listLocalFolderChats!({ ...params, cursor: page.nextCursor }));
      ++pages;
    }
    return { page, query: requestQuery, epoch, pages };
  }, [client, folderId, requestQuery]);
  const relevant = useCallback((e: CoreChange) => {
    const hideRows = e.kind === "reset" || e.kind === "historyClear" || e.kind === "accountActivityReset"
      || e.kind === "appLockChanged" || e.kind === "storageUnavailable"
      || e.kind === "composerDraft" && e.topicId === null;
    if (hideRows || e.kind === "account" || e.kind === "topics") {
      const thumbnails = ++previewEpoch.current;
      setEpochs(current => ({ thumbnails, rows: hideRows ? thumbnails : current.rows }));
      return true;
    }
    return localFolderChange(e) || e.kind === "inventory";
  }, []);
  const snapshot = useSnapshot(client, read, relevant, undefined, folderId !== null && !!client.listLocalFolderChats);
  const first = snapshot.data?.page.folderId === folderId && snapshot.data.query === requestQuery
    && snapshot.data.epoch >= epochs.rows ? snapshot.data : undefined;
  const [tail, setTail] = useState<{ first: typeof first; page: LocalFolderPage; pages: number }>();
  const appended = first && tail?.first === first ? tail : null;
  const current = appended?.page ?? first?.page;
  const [pending, setPending] = useState<{ first: typeof first; failed: boolean }>();
  const scope = useRef(first);
  const loading = useRef<typeof first>(undefined);
  useLayoutEffect(() => { scope.current = first; return () => { scope.current = undefined; }; }, [first]);
  useLayoutEffect(() => {
    if (folderId && first) loaded.current = { folderId, query: requestQuery, pages: appended?.pages ?? first.pages };
    else if (!folderId || loaded.current?.folderId !== folderId || loaded.current?.query !== requestQuery) loaded.current = null;
  }, [first, folderId, requestQuery, appended]);
  const pageError = !!first && pending?.first === first && pending.failed;
  const busy = !!first && pending?.first === first && !pending.failed;

  async function loadMore() {
    if (!first || !current?.nextCursor || loading.current === first || !client.listLocalFolderChats) return;
    loading.current = first;
    setPending({ first, failed: false });
    try {
      const page = await client.listLocalFolderChats({ folderId: current.folderId, query: requestQuery, cursor: current.nextCursor });
      if (scope.current !== first || previewEpoch.current !== first.epoch) return;
      setTail({ first, page: appendPage(current, page), pages: (appended?.pages ?? first.pages) + 1 });
      setPending(undefined);
    } catch {
      if (scope.current === first) setPending({ first, failed: true });
    } finally {
      if (loading.current === first) loading.current = undefined;
    }
  }

  const titleTerm = masked ? query.trim().toLocaleLowerCase() : "";
  const items = titleTerm && current ? current.items.filter(row =>
    (row.title || row.thread.chatId).toLocaleLowerCase().includes(titleTerm)) : current?.items;
  return { items, more: current?.nextCursor != null, busy, error: snapshot.error, pageError, retry: snapshot.retry, loadMore,
    previewEpoch: epochs.thumbnails, previewsCurrent: () => first?.epoch === previewEpoch.current };
}
