import { useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { AccountSummary, CoreClient, PluginSummary, ThreadKey } from "../../core";
import { savedGifListLimit, savedGifsSupported, validGifSearch, type SavedGif } from "../../core/savedGifs";
import { useLocale } from "../../i18n";
import { isObject } from "../../core/adapters/client";
import { cachedMediaPlayer } from "../thread/cachedMediaPlayer";
import { AccountDialog } from "./AccountDialog";
import { savedGifViewer } from "./savedGifs";
import "./stickers.css";

export function savedGifsAvailable(account: AccountSummary, plugin: PluginSummary) {
  return savedGifsSupported(plugin) && account.pluginId === plugin.pluginId && account.enabled
    && account.phase === "running" && account.state === "connected" && !account.reconnecting && plugin.phase === "running";
}

export function SavedGifsPanel({client, account, available, close, searchEnabled = false, target = null}: {
  client: CoreClient; account: AccountSummary; available: boolean; close: () => void;
  searchEnabled?: boolean; target?: {thread:ThreadKey;title:string} | null;
}) {
  const {t, formatNumber} = useLocale();
  const previewHeading = useId();
  const previewClose = useRef<HTMLButtonElement>(null);
  const previewOpener = useRef<HTMLButtonElement>(null);
  const watching = useRef(false);
  const [, render] = useState(0);
  const [watchFailed, setWatchFailed] = useState(false);
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<SavedGif | null>(null);
  const [sendState, setSendState] = useState<"sending" | "sent" | "refused" | "unknown" | null>(null);
  const sendActive = useRef(false);
  const thread = target?.thread ?? null;
  const {viewer, player} = useMemo(() => {
    const viewer = savedGifViewer(client, account.accountId, (): void => player.clear());
    const player = cachedMediaPlayer(viewer.source);
    return {viewer, player};
  }, [client, account.accountId]);
  const state = viewer.snapshot();
  const canPlay = typeof client.cachedMediaSource === "function";
  const current = () => watching.current;

  useLayoutEffect(() => {
    if (!available) return;
    let active = true;
    let unsubscribe: (() => void) | undefined;
    const update = () => render(value => value + 1);
    const stop = viewer.subscribe(update);
    setWatchFailed(false);
    void client.subscribe(change => {
      if (active && (change.kind === "reset" || change.kind === "inventory" || change.kind === "storageUnavailable"
        || change.kind === "account" && change.accountId === account.accountId)) {
        viewer.invalidate();
        setSelected(null);
      }
    }).then(unwatch => {
      if (!active) { unwatch(); return; }
      unsubscribe = unwatch;
      watching.current = true;
      update();
    }).catch(() => {
      if (active) setWatchFailed(true);
    });
    return () => {
      active = false;
      watching.current = false;
      unsubscribe?.();
      stop();
      viewer.invalidate();
    };
  }, [client, account.accountId, available, viewer]);

  const size = (gif: SavedGif) => t("{width} × {height} · {seconds} s", {
    width: formatNumber(gif.width), height: formatNumber(gif.height), seconds: formatNumber(gif.duration),
  });
  const list = available ? state.list : null;
  const open = available ? state.preview : null, source = open?.resource.url;
  useLayoutEffect(() => {
    if (source) previewClose.current?.focus();
  }, [source]);
  function closePreview() {
    viewer.closePreview();
    const opener = previewOpener.current;
    if (opener?.isConnected && !opener.disabled) opener.focus();
  }
  function openPreview(gif: SavedGif, mode: "thumbnail" | "clip", opener: HTMLButtonElement) {
    previewOpener.current = opener;
    void viewer.open(gif, mode, current);
  }
  function load(term: string | null = null, cursor: string | null = null) {
    if (sendActive.current) return;
    setSelected(null);
    if (sendState !== "unknown") setSendState(null);
    void viewer.load(current, thread, term, cursor);
  }
  async function send() {
    if (sendActive.current || !client.sendGif || !thread || !selected || !list?.gifs.includes(selected) || !current() || !available) return;
    sendActive.current = true;
    setSendState("sending");
    setSelected(null);
    viewer.invalidate();
    try {
      await client.sendGif({thread, context:list.context, gifId:selected.id});
      if (current()) setSendState("sent");
    } catch (error) {
      if (current()) setSendState(isObject(error) && error.outcomeUnknown === true ? "unknown" : "refused");
    } finally { sendActive.current = false; }
  }

  const search = state.search;
  const searching = searchEnabled && typeof client.searchGifs === "function";
  const canLoad = available && watching.current && !state.listing && sendState !== "sending";
  const searchInput = {accountId:account.accountId, query:query.trim(), cursor:null, thread};

  return <AccountDialog title={t(target || searching ? "GIFs" : "Saved GIFs")} close={close}>
      {account.label && <p dir="auto">{account.label}</p>}
      {!available && <p role="status">{t("Saved GIFs are unavailable for this account.")}</p>}
      {available && !watching.current && <p role="status">{t(watchFailed ? "Could not watch account changes. Close and reopen saved GIFs." : "Watching account changes…")}</p>}
      {target && <p dir="auto">{target.title}</p>}
      <button type="button" disabled={!canLoad} onClick={() => load()}>
        {t(list && !search ? "Refresh saved GIFs" : "Load saved GIFs")}
      </button>
      {searching && <form className="media-catalog-search" onSubmit={event => {
        event.preventDefault();
        if (canLoad && validGifSearch(searchInput)) load(searchInput.query);
      }}>
        <label>{t("Search Telegram GIFs")}<input value={query} maxLength={512} onChange={event => setQuery(event.target.value)} disabled={!available}/></label>
        <button type="submit" disabled={!canLoad || !validGifSearch(searchInput)}>{t("Search")}</button>
      </form>}
      {state.listing && <p role="status">{t(searching ? "Loading GIFs…" : "Loading saved GIFs…")}</p>}
      {sendState && <p role="status">{t(({
        sending:"Sending GIF…", sent:"GIF sent.", refused:"The GIF could not be sent.",
        unknown:"The GIF may have been sent. Check the conversation before sending again.",
      } as const)[sendState])}</p>}
      {selected && target && <div className="sticker-static-preview">
        <p dir="auto">{t("Send this GIF to {chat}?", {chat:target.title})} {size(selected)}</p>
        <button type="button" disabled={!canLoad} onClick={() => void send()}>{t("Confirm GIF send")}</button>
        <button type="button" onClick={() => setSelected(null)}>{t("Cancel")}</button>
      </div>}
      {state.opening && <p role="status">{t("Opening saved GIF…")}</p>}
      {state.notice && <p role="status">{t(state.notice)}</p>}
      {open && source && <section className="sticker-static-preview sticker-video-preview" aria-labelledby={previewHeading}>
        <h3 id={previewHeading}>{t("Saved GIF preview")}</h3>
        <p>{size(open.gif)}</p>
        {open.descriptor.kind === "video"
          ? <video key={source} ref={player.retain} controls loop preload="metadata" aria-label={t("Saved GIF preview")} onError={() => viewer.decodeFailed(source)}/>
          : <img key={source} ref={player.retain} alt={t("Saved GIF preview")} onError={() => viewer.decodeFailed(source)}/>}
        <button type="button" ref={previewClose} onClick={closePreview}>{t("Close preview")}</button>
      </section>}
      {list && !list.gifs.length && <p>{t(search ? "No GIF results to display." : "No supported saved GIFs to display.")}</p>}
      {!search && list?.gifs.length === savedGifListLimit &&
        <p>{t("Showing {count} saved GIFs. There may be more.", {count: formatNumber(list.gifs.length)})}</p>}
      {!!list?.gifs.length && <>
        {!canPlay && <p>{t("GIF previews are unavailable in this connection.")}</p>}
        <ul className="sticker-choice-list" aria-label={t(search ? "GIF search results" : "Saved GIFs")}>{list.gifs.map(gif =>
          <li key={gif.id}>
            <p>{size(gif)}</p>
            {canPlay && <>
              <button type="button" disabled={!available || state.opening || state.busyMedia} onClick={event => openPreview(gif, "thumbnail", event.currentTarget)}>{t("Open GIF thumbnail")}</button>
              <button type="button" disabled={!available || state.opening || state.busyMedia} onClick={event => openPreview(gif, "clip", event.currentTarget)}>{t("Open GIF video")}</button>
            </>}
            {target && <button type="button" disabled={!canLoad || sendState === "unknown"}
              onClick={() => setSelected(gif)}>{t("Send GIF")}</button>}
          </li>)}
        </ul>
      </>}
      {search?.nextCursor && <button type="button" disabled={!canLoad} onClick={() => load(search.query, search.nextCursor)}>
        {t("Next GIF results")}
      </button>}
  </AccountDialog>;
}
