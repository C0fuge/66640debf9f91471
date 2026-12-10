import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { CoreClient, HistoryPage, SearchHit, ThreadKey } from "../../core";
import { useLocale } from "../../i18n";
import { MessagePreview } from "../../preferences/MessagePreview";
import { cachedDateCutoff, cachedSearch, snippetParts, watchCachedSearch } from "./cachedSearch";
import { messageDate } from "./history";
import { threadId } from "./shared";

export function CachedSearchPanel({ client, thread, visible, historyBusy, serverHistory, beginNavigation, opened, clearHighlight, close }: {
  client: CoreClient; thread: ThreadKey; visible: boolean; historyBusy: boolean; serverHistory?: boolean;
  beginNavigation: () => () => boolean;
  opened: (page: HistoryPage) => void; clearHighlight: () => void; close: () => void;
}) {
  const { t, renderNotice, locale } = useLocale(), heading = useId(), inputId = useId(), dateId = useId();
  const [date, setDate] = useState("");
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
  useLayoutEffect(() => {
    if (!serverHistory) { session.invalidateSample(); render(value => value + 1); }
  }, [serverHistory, session]);
  // Remain mounted while hidden: closing/reopening cannot admit another request
  // before a superseded actual call has settled.
  if (!visible) return null;
  const disabled = historyBusy || state.busy || !watching?.watching;
  const cutoff = cachedDateCutoff(date);
  const before = cutoff ? Date.parse(cutoff.query.slice("before:".length)) - cutoff.utcOffsetMinutes * 60_000 : 0;
  const beforeAt = before > 0 ? new Date(before).toISOString() : null;
  const searchText = state.dateFiltered ? "" : state.query;
  const oversized = new TextEncoder().encode(searchText).length > 4096;
  async function open(hit: SearchHit) {
    if (disabled) return;
    const currentNavigation = beginNavigation();
    const page = await current?.open(hit);
    if (page && currentNavigation()) opened(page);
  }
  return <section className="cached-search-panel" aria-labelledby={heading} onKeyDown={event => {
    if (event.key !== "Escape" || event.defaultPrevented || event.nativeEvent.isComposing) return;
    event.preventDefault();
    event.stopPropagation();
    clearHighlight();
    close();
    event.currentTarget.closest(".thread-pane")?.querySelector<HTMLButtonElement>(".thread-search-button")?.focus();
  }}>
    <div className="cached-search-body" tabIndex={0} aria-label={t("Saved message results")}>
    <div className="cached-search-heading"><h3 id={heading}>{t("Search saved messages")}</h3>
      <button type="button" onClick={() => { clearHighlight(); close(); }}>{t("Close search")}</button></div>
    <p className="thread-secondary">{t("Only saved messages in this conversation are searched. The cache may be incomplete.")}</p>
    <form className="cached-search-form" onSubmit={event => {
      event.preventDefault();
      if (disabled) return;
      session.configure(searchText);
      void current?.read(true);
    }}>
      <label htmlFor={inputId}>{t("Search query")}</label>
      <input id={inputId} value={searchText} onChange={event => { session.configure(event.target.value); clearHighlight(); render(value => value + 1); }} />
      <button type="submit" disabled={disabled || oversized}>{t("Search saved messages")}</button>
    </form>
    <form className="cached-search-date-form" onSubmit={event => {
      event.preventDefault();
      if (disabled || !cutoff) return;
      session.configure(cutoff.query, cutoff.utcOffsetMinutes);
      clearHighlight();
      void current?.read(true);
    }}>
      <label htmlFor={dateId}>{t("Messages through date")}</label>
      <input id={dateId} type="date" lang={locale} min="1970-01-01" max="9999-12-30" value={date} onChange={event => { session.invalidateSample(); setDate(event.target.value); }} />
      <button type="submit" disabled={disabled || !cutoff}>{t("Find by date")}</button>
      {serverHistory && <button type="button" disabled={disabled || beforeAt === null} onClick={() => {
        if (!disabled && beforeAt) void current?.sampleBefore(beforeAt);
      }}>{t("Check server history")}</button>}
    </form>
    {serverHistory && (state.sample || state.sampleNotice) && <section className="cached-search-sample" aria-label={t("Messages returned by MAX")}>
      <h4>{t("Messages returned by MAX")}</h4>
      <p className="thread-secondary">{t("The server may return only part of the history.")}</p>
      {state.sampleNotice && <p role="status">{renderNotice(state.sampleNotice)}</p>}
      {state.sample?.items.length === 0 && <p>{t("No messages in this server sample.")}</p>}
      <ul className="cached-search-results">{state.sample?.items.map(item => <li key={item.messageId}>
        <div className="cached-search-sample-item">
          {item.senderName && <b dir="auto">{item.senderName}</b>}
          <span dir="auto">{item.text ? <MessagePreview>{item.text}</MessagePreview> : t(item.hasAttachment ? "Attachment" : "Message without text")}</span>
          <span className="thread-secondary">{messageDate(item.sentAt, locale)?.day ?? t("Unknown date")}</span>
        </div>
      </li>)}</ul>
    </section>}
    {!watching?.watching && !watching?.failed && <p role="status">{t("Watching account changes…")}</p>}
    {watching?.failed && <p role="status">{t("Could not watch account changes. Close and reopen search.")}</p>}
    {oversized && <p role="status">{t("Use a shorter search query.")}</p>}
    {state.busy && <p role="status">{t(state.sampling ? "Checking server history…" : "Reading saved messages…")}</p>}
    {state.notice && !watching?.failed && <p role="status">{renderNotice(state.notice)} {t("Search again before opening or loading more results.")}</p>}
    {state.invalidFilters.length > 0 && <p role="status">{t("Ignored filters:")} <span dir="auto">{state.invalidFilters.join(", ")}</span></p>}
    {state.loaded && !state.stale && !state.busy && state.items.length === 0 && <p>{t("No matching saved messages.")}</p>}
    <ul className="cached-search-results" aria-label={t("Saved message results")}>{state.items.map(hit =>
      <li key={JSON.stringify([hit.thread.topicId, hit.messageId])}>
        <button type="button" data-result-id={hit.messageId} disabled={disabled || !state.canOpen} onClick={() => void open(hit)}>
          <span dir="auto"><MessagePreview>{snippetParts(hit.snippet, hit.snippetHighlights).map((part, index) => part.match ? <mark key={index}>{part.text}</mark> : <span key={index}>{part.text}</span>)}</MessagePreview></span>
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
