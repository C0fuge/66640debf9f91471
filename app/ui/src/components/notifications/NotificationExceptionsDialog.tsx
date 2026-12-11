import { X } from "lucide-react";
import { useCallback, useId, useLayoutEffect, useRef, useState } from "react";
import type { CoreChange, CoreClient } from "../../core";
import {
  notificationThreadKey, validNotificationExceptions,
  type NotificationException, type NotificationExceptionsPage,
} from "../../core/chatNotifications";
import { useLocale } from "../../i18n";
import { useStreamerMode } from "../../preferences/PreferencesProvider";
import { useSnapshot } from "../useSnapshot";
import { ChatNotificationEditor, notificationModeLabel } from "./ChatNotificationEditor";

const relevant = (change: CoreChange) =>
  change.kind === "reset" || change.kind === "inventory" || change.kind === "account" || change.kind === "chatInvalidated" || change.kind === "chatNotificationModeChanged";
const inventoryChanged = (change: CoreChange) => change.kind === "reset" || change.kind === "inventory" || change.kind === "account";
type Paging = { first: NotificationExceptionsPage; page: NotificationExceptionsPage; used: string[] };
type Selection = { item: NotificationException; index: number };

export function NotificationExceptionsDialog({ client, close }: { client: CoreClient; close: () => void }) {
  const { t, formatNumber } = useLocale();
  const streamer = useStreamerMode();
  const dialog = useRef<HTMLDialogElement>(null);
  const closeButton = useRef<HTMLButtonElement>(null);
  const heading = useId();
  const [selected, setSelected] = useState<Selection | null>(null);
  const [paging, setPaging] = useState<Paging | null>(null);
  const [pagingError, setPagingError] = useState<NotificationExceptionsPage | null>(null);
  const [loadingMore, setLoadingMore] = useState(false);
  const pending = useRef<NotificationExceptionsPage | null>(null);
  const read = useCallback(async () => {
    const value = await client.listChatNotificationExceptions?.({});
    if (!validNotificationExceptions(value)) throw { code: "unavailable" };
    return value;
  }, [client]);
  const { data: first, error, retry } = useSnapshot(client, read, relevant);
  const readInventory = useCallback(() => client.inventory({}), [client]);
  const { data: inventory } = useSnapshot(client, readInventory, inventoryChanged);
  const continuation = paging && paging.first === first ? paging : null;
  const page = continuation?.page ?? first;
  const items = page?.items ?? [];
  const selectedKey = selected && notificationThreadKey(selected.item.thread);
  const accountIds = Array.from(new Set(items.map(item => item.thread.accountId)));
  const currentFirst = useRef<NotificationExceptionsPage | undefined>(undefined);

  useLayoutEffect(() => {
    const element = dialog.current!;
    element.showModal();
    closeButton.current?.focus();
    return () => { currentFirst.current = undefined; element.close(); };
  }, []);
  useLayoutEffect(() => {
    currentFirst.current = first;
    pending.current = null;
    setLoadingMore(false);
  }, [first]);

  function label(item: NotificationException, index: number) {
    return streamer ? t("Chat {number}", { number: formatNumber(index + 1) }) : item.title || t("Chat");
  }

  function accountLabel(accountId: string) {
    const accounts = inventory?.accounts;
    const index = accounts?.findIndex(account => account.accountId === accountId) ?? -1;
    const account = index < 0 ? undefined : accounts?.[index];
    const otherIndex = accountIds.indexOf(accountId);
    const accountNumber = index >= 0 ? index + 1 : (accounts?.length ?? 0) + Math.max(otherIndex + 1, 1);
    const fallback = t("Account {number}", { number: formatNumber(accountNumber) });
    if (streamer || !account) return fallback;
    const platform = inventory?.plugins.find(plugin => plugin.pluginId === account.pluginId)?.name;
    const name = account.label?.trim() || fallback;
    return platform ? `${name} · ${platform}` : name;
  }

  function reload() {
    pending.current = null;
    setPaging(null);
    setPagingError(null);
    setLoadingMore(false);
    retry();
  }

  async function loadMore() {
    const cursor = page?.nextCursor;
    if (!first || !cursor || !page || !client.listChatNotificationExceptions || pending.current || error) return;
    pending.current = first;
    setLoadingMore(true);
    setPagingError(null);
    const currentPage = () => currentFirst.current === first && pending.current === first;
    try {
      const next = await client.listChatNotificationExceptions({ cursor });
      if (!currentPage()) return;
      const used = [...(continuation?.used ?? []), cursor];
      if (!validNotificationExceptions(next) || next.nextCursor && used.includes(next.nextCursor)) throw { code: "unavailable" };
      const keys = new Set(items.map(item => notificationThreadKey(item.thread)));
      if (next.items.some(item => keys.has(notificationThreadKey(item.thread)))) throw { code: "unavailable" };
      setPaging({ first, used, page: { items: [...items, ...next.items], nextCursor: next.nextCursor } });
    } catch {
      if (currentPage()) setPagingError(first);
    } finally {
      if (currentPage()) {
        pending.current = null;
        setLoadingMore(false);
      }
    }
  }

  return <dialog ref={dialog} className="account-dialog notification-exceptions-dialog" aria-labelledby={heading}
    onCancel={event => { event.preventDefault(); event.stopPropagation(); close(); }}>
    <header>
      <h2 id={heading}>{t("Notification exceptions")}</h2>
      <button type="button" className="account-close" ref={closeButton} aria-label={t("Close dialog")} onClick={close}>
        <X size={20} aria-hidden="true"/>
      </button>
    </header>
    <div className="account-dialog-body">
      {error || pagingError && pagingError === first
        ? <p role="status">{t("Could not load notification exceptions.")} <button type="button" onClick={reload}>{t("Reload")}</button></p>
        : !page ? <p role="status">{t("Loading notification exceptions…")}</p>
        : items.length === 0 ? <p role="status">{t("No notification exceptions.")}</p> : null}
      {items.length > 0 && <ul className="notification-exception-list">
        {items.map((item, index) => {
          const key = notificationThreadKey(item.thread);
          return <li key={key}><button type="button" aria-pressed={selectedKey === key} onClick={() => setSelected({ item, index })}>
            <strong><bdi>{label(item, index)}</bdi></strong>
            <small><bdi>{accountLabel(item.thread.accountId)}</bdi></small>
            <span className="notification-exception-summary">
              {item.mode !== "default" && <span>{t(notificationModeLabel[item.mode])}</span>}
              {item.muted && <span>{t("Muted in messenger")}</span>}
              {item.customSound && <span>{t("Custom sound")}</span>}
            </span>
          </button></li>;
        })}
      </ul>}
      {page?.nextCursor && <button type="button" disabled={loadingMore || !!error || pagingError === first} onClick={() => void loadMore()}>
        {t(loadingMore ? "Loading notification exceptions…" : "Load more exceptions")}
      </button>}
      {selected && <section className="notification-exception-detail" aria-label={t("Selected chat")}>
        <h3><bdi>{label(selected.item, selected.index)}</bdi></h3>
        <p><bdi>{accountLabel(selected.item.thread.accountId)}</bdi></p>
        <ChatNotificationEditor client={client} thread={selected.item.thread} focusOnLoad/>
      </section>}
    </div>
  </dialog>;
}
