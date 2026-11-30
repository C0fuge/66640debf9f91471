import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { CoreClient, HistoryPage, SearchHit, ThreadKey } from "../../core";
import { useLocale } from "../../i18n";
import { cachedSearch, snippetParts, watchCachedSearch } from "./cachedSearch";
import { messageDate } from "./history";
import { threadId } from "./shared";

export function CachedSearchPanel({ client, thread, visible, historyBusy, beginNavigation, opened, clearHighlight, close }: {
  client: CoreClient; thread: ThreadKey; visible: boolean; historyBusy: boolean;
  beginNavigation: () => () => boolean;
  opened: (page: HistoryPage) => void; clearHighlight: () => void; close: () => void;
}) {
  const { t, renderNotice, locale } = useLocale(), heading = useId(), inputId = useId();
  const [, render] = useState(0);
  const session = useMemo(() => cachedSearch(client, thread), [client, threadId(thread)]);
  const watch = useRef<{ session: typeof session; controller: ReturnType<typeof watchCachedSearch> } | null>(null);
  const current = watch.current?.session === session ? watch.current.controller : null;
  const state = session.snapshot(), watching = current?.snapshot();
  useEffect(() => {
    if (!visible) return;
    const controller = watchCachedSearch(client, thread, session, () => render(value => value + 1));
    watch.current = { session, controller };
    return () => { controller.dispose(); if (watch.current?.controller === controller) watch.current = null; };
  }, [session, visible]);
  useLayoutEffect(() => { if (!visible) { session.invalidate(""); render(value => value + 1); } }, [visible, session]);
  // Remain mounted while hidden: closing/reopening cannot admit another request
  // before a superseded actual call has settled.
  if (!visible) return null;
  const disabled = historyBusy || state.busy || !watching?.watching;
  async function open(hit: SearchHit) {
    if (disabled) return;
    const currentNavigation = beginNavigation();
    const page = await current?.open(hit);
    if (page && currentNavigation()) opened(page);
  }
  return <section className="cached-search-panel" aria-labelledby={heading}>
    <div className="cached-search-body" tabIndex={0} aria-label={t("Saved message results")}>
    <div className="cached-search-heading"><h3 id={heading}>{t("Search saved messages")}</h3>
      <button type="button" onClick={() => { clearHighlight(); close(); }}>{t("Close search")}</button></div>
    <p className="thread-secondary">{t("Only saved messages in this conversation are searched. The cache may be incomplete.")}</p>
    <form className="cached-search-form" onSubmit={event => { event.preventDefault(); if (!disabled) void current?.read(true); }}>
      <label htmlFor={inputId}>{t("Search query")}</label>
      <input id={inputId} value={state.query} onChange={event => { session.configure(event.target.value); clearHighlight(); render(value => value + 1); }} />
      <button type="submit" disabled={disabled || new TextEncoder().encode(state.query).length > 4096}>{t("Search saved messages")}</button>
    </form>
    {!watching?.watching && !watching?.failed && <p role="status">{t("Watching account changes…")}</p>}
    {watching?.failed && <p role="status">{t("Could not watch account changes. Close and reopen search.")}</p>}
    {new TextEncoder().encode(state.query).length > 4096 && <p role="status">{t("Use a shorter search query.")}</p>}
    {state.busy && <p role="status">{t("Reading saved messages…")}</p>}
    {state.notice && !watching?.failed && <p role="status">{renderNotice(state.notice)} {t("Search again before opening or loading more results.")}</p>}
    {state.invalidFilters.length > 0 && <p role="status">{t("Ignored filters:")} <span dir="auto">{state.invalidFilters.join(", ")}</span></p>}
    {state.loaded && !state.stale && !state.busy && state.items.length === 0 && <p>{t("No matching saved messages.")}</p>}
    <ul className="cached-search-results" aria-label={t("Saved message results")}>{state.items.map(hit =>
      <li key={JSON.stringify([hit.thread.topicId, hit.messageId])}>
        <button type="button" data-result-id={hit.messageId} disabled={disabled || !state.canOpen} onClick={() => void open(hit)}>
          <span dir="auto">{snippetParts(hit.snippet, hit.snippetHighlights).map((part, index) => part.match ? <mark key={index}>{part.text}</mark> : <span key={index}>{part.text}</span>)}</span>
          <span className="thread-secondary">{messageDate(hit.sentAt, locale)?.day ?? t("Unknown date")}</span>
          <span>{t("Open saved message")}</span>
        </button>
      </li>)}</ul>
    </div>
    <div className="cached-search-footer">
    {state.more && <button type="button" disabled={disabled || state.stale} onClick={() => void current?.read(false)}>{t("Load more saved messages")}</button>}
    {state.capped ? <p>{t("Review limit reached. More saved messages may match; narrow the query or search again.")}</p>
      : state.loaded && !state.stale && !state.more && <p>{t("End of current saved-message results.")}</p>}
    </div>
  </section>;
}
