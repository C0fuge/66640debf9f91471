import { useEffect, useRef, useState } from "react";
import type { AccountSummary, CoreClient, GlobalSearchHit, GlobalSearchRequest } from "../core";
import { useLocale } from "../i18n";
import { globalHitKey, MAX_GLOBAL_QUERY_BYTES, openGlobalHit, validGlobalSearchPage, type GlobalDestination } from "./globalSearch";
import { snippetParts } from "./thread/cachedSearch";
import { messageDate } from "./thread/history";
import { failureText } from "./thread/shared";
import "./global-search.css";

interface ResultRow {
  hit: GlobalSearchHit;
  context: string;
}

export function GlobalSearchPanel({ client, accounts, masked, select, close }: {
  client: CoreClient;
  accounts: AccountSummary[];
  masked?: boolean;
  select: (destination: GlobalDestination) => void;
  close: () => void;
}) {
  const { t, renderNotice, locale } = useLocale();
  const dialog = useRef<HTMLDialogElement>(null);
  const epoch = useRef(0);
  const active = useRef(false);
  const running = useRef(false);
  const controller = useRef<GlobalSearchRequest | null>(null);
  const [query, setQuery] = useState("");
  const [account, setAccount] = useState("");
  const [rows, setRows] = useState<ResultRow[]>([]);
  const [filters, setFilters] = useState<string[]>([]);
  const [offset, setOffset] = useState<number | null>(null);
  const [watching, setWatching] = useState(false);
  const [busy, setBusy] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [notice, setNotice] = useState("");
  const canSearch = query.trim().length > 0 && new TextEncoder().encode(query).length <= MAX_GLOBAL_QUERY_BYTES;

  function reset(reason = "") {
    ++epoch.current;
    controller.current = null;
    setRows([]);
    setFilters([]);
    setOffset(null);
    setLoaded(false);
    setNotice(reason);
  }

  useEffect(() => {
    active.current = true;
    let mounted = true;
    let unsubscribe: (() => void) | undefined;
    const modal = dialog.current;
    modal?.showModal();
    void client.subscribe(change => {
      if (mounted && ["reset", "inventory", "historyClear", "storageUnavailable", "appLockChanged", "topics"].includes(change.kind)) {
        reset("Saved messages changed. Search again.");
      }
    }).then(stop => {
      if (mounted) { unsubscribe = stop; setWatching(true); }
      else stop();
    }, () => { if (mounted) setNotice("Could not watch saved-message changes."); });
    return () => {
      mounted = false;
      active.current = false;
      ++epoch.current;
      unsubscribe?.();
      modal?.close();
    };
  }, [client]);

  async function search(nextOffset: number | null) {
    if (!watching || running.current || !client.searchAll || !canSearch) return;
    const next = nextOffset === null
      ? { query, accountId: account || null, offset: 0, utcOffsetMinutes: -new Date().getTimezoneOffset() }
      : controller.current && { ...controller.current, offset: nextOffset };
    if (!next) return;
    if (nextOffset === null) reset();
    const current = ++epoch.current;
    controller.current = next;
    running.current = true;
    setBusy(true);
    setNotice("");
    try {
      const page = await client.searchAll(next);
      if (!active.current || current !== epoch.current) return;
      if (!validGlobalSearchPage(page, next)) throw { code: "internal" };
      setRows(previous => {
        const remaining = nextOffset === null ? [] : previous;
        const seen = new Set(remaining.map(({ hit }) => globalHitKey(hit)));
        const context = page.context;
        if (context === null) return remaining;
        return [...remaining, ...page.hits.filter(hit => !seen.has(globalHitKey(hit))).map(hit => ({ hit, context }))];
      });
      setFilters(page.invalidFilters);
      setOffset(page.nextOffset);
      setLoaded(true);
    } catch (cause) {
      if (active.current && current === epoch.current) setNotice(failureText(cause));
    } finally {
      running.current = false;
      if (active.current) setBusy(false);
    }
  }

  async function open(row: ResultRow) {
    if (!watching || running.current) return;
    const requestEpoch = ++epoch.current;
    const current = () => active.current && epoch.current === requestEpoch;
    running.current = true;
    setBusy(true);
    setNotice("");
    try {
      const destination = await openGlobalHit(client, row.hit, row.context, current);
      if (current() && destination) select(destination);
    } catch (cause) {
      if (current()) setNotice(failureText(cause));
    } finally {
      running.current = false;
      if (active.current) setBusy(false);
    }
  }

  return <dialog ref={dialog} className="global-search" aria-labelledby="global-search-title" onCancel={event => {
    event.preventDefault();
    close();
  }}>
    <header>
      <h2 id="global-search-title">{t("Search messages")}</h2>
      <button type="button" onClick={close}>{t("Close search")}</button>
    </header>
    <form onSubmit={event => { event.preventDefault(); void search(null); }}>
      <label>{t("Saved messages across accounts")}
        <input type="search" autoFocus value={query} onChange={event => { setQuery(event.target.value); reset(); }}
          placeholder="from:me in:&quot;…&quot; media:photo" />
      </label>
      <label>{t("Account filter")}
        <select value={account} onChange={event => { setAccount(event.target.value); reset(); }}>
          <option value="">{t("All accounts")}</option>
          {accounts.map(entry => <option key={entry.accountId} value={entry.accountId}>{entry.label || entry.accountId}</option>)}
        </select>
      </label>
      <button type="submit" disabled={!watching || busy || !canSearch}>{t("Search")}</button>
    </form>
    {notice && <p role="status">{renderNotice(notice)}</p>}
    {filters.length > 0 && <p>{t("Ignored search filters")} · {filters.join(", ")}</p>}
    {loaded && !rows.length && offset === null && <p>{t("No saved messages found.")}</p>}
    {rows.length > 0 && <ul aria-label={t("Search results")}>
      {rows.map(row => {
        const { hit } = row;
        const label = accounts.find(entry => entry.accountId === hit.thread.accountId)?.label || hit.thread.accountId;
        const date = messageDate(hit.sentAt, locale);
        return <li key={globalHitKey(hit)}>
          <button type="button" disabled={busy} onClick={() => void open(row)}>
            <strong dir="auto">{hit.chatTitle || hit.thread.chatId}</strong>
            <small dir="auto">{label}{date ? ` · ${date.day} ${date.time}` : ""}</small>
            {masked ? <span>{t("Message preview hidden")}</span> : <span dir="auto">
              {snippetParts(hit.snippet, hit.snippetHighlights).map(({ text, match }, index) => match ? <mark key={index}>{text}</mark> : text)}
            </span>}
          </button>
        </li>;
      })}
    </ul>}
    {offset !== null && <button type="button" disabled={busy} onClick={() => void search(offset)}>{t("More results")}</button>}
  </dialog>;
}
