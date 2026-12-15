import { useCallback, useLayoutEffect, useRef, useState } from "react";
import type { CoreChange, CoreClient, ThreadKey } from "../../core";
import type { LocalFolder } from "../../core/localFolders";
import { useLocale } from "../../i18n";
import { failureCode } from "../thread/shared";
import { useSnapshot } from "../useSnapshot";
import { localFolderChange } from "./useLocalFolders";

export function LocalFolderMembership({ client, thread, folders }: {
  client: CoreClient; thread: ThreadKey; folders: LocalFolder[];
}) {
  const { t } = useLocale();
  const { accountId, chatId, topicId } = thread;
  const active = useRef(false);
  const pending = useRef(false);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<"conflict" | "failure" | null>(null);
  useLayoutEffect(() => { active.current = true; return () => { active.current = false; }; }, []);
  const read = useCallback(() => client.getLocalFolderMembership!({ thread: { accountId, chatId, topicId } }),
    [client, accountId, chatId, topicId]);
  const relevant = useCallback((change: CoreChange) => localFolderChange(change) || change.kind === "inventory"
    || "accountId" in change && change.accountId === accountId && (change.kind === "account"
      || change.kind === "historyClear" && change.chatId === chatId), [accountId, chatId]);
  const { data, error, retry } = useSnapshot(client, read, relevant);
  const [updated, setUpdated] = useState<{ base: typeof data; result: NonNullable<typeof data> }>();
  const current = updated && updated.base === data ? updated.result : data;

  async function toggle(folderId: string, member: boolean) {
    if (!current || error || pending.current || !client.setLocalFolderMembership) return;
    pending.current = true;
    setBusy(true);
    setNotice(null);
    try {
      const result = await client.setLocalFolderMembership({ thread, folderId, revision: current.revision, member });
      if (active.current) setUpdated({ base: data, result });
    } catch (cause) {
      if (!active.current) return;
      setNotice(failureCode(cause) === "conflict" ? "conflict" : "failure");
      retry();
    } finally {
      pending.current = false;
      if (active.current) setBusy(false);
    }
  }

  return <fieldset aria-busy={busy}>
    <legend>{t("Local folders")}</legend>
    {error ? <p role="status">{t("Could not load folder membership.")} <button type="button" onClick={retry}>{t("Retry")}</button></p>
      : current ? folders.map(folder => <label className="local-folder-member" key={folder.id}>
        <input type="checkbox" checked={current.folderIds.includes(folder.id)} aria-disabled={busy}
          onChange={event => void toggle(folder.id, event.target.checked)}/>
        <bdi>{folder.title}</bdi>
      </label>) : <p role="status">{t("Loading folder membership…")}</p>}
    {notice && <p role="status">{t(notice === "conflict" ? "Folder membership changed. Review it and try again."
      : "Could not update folder membership. Check the current selection.")}</p>}
  </fieldset>;
}
