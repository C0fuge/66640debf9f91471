import { useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { AccountSummary, CoreClient, PluginSummary } from "../../core";
import { savedGifListLimit, savedGifsSupported, type SavedGif } from "../../core/savedGifs";
import { useLocale } from "../../i18n";
import { cachedMediaPlayer } from "../thread/cachedMediaPlayer";
import { AccountDialog } from "./AccountDialog";
import { savedGifViewer } from "./savedGifs";
import "./stickers.css";

export function savedGifsAvailable(account: AccountSummary, plugin: PluginSummary) {
  return savedGifsSupported(plugin) && account.pluginId === plugin.pluginId && account.enabled
    && account.phase === "running" && account.state === "connected" && !account.reconnecting && plugin.phase === "running";
}

export function SavedGifsPanel({client, account, available, close}: {
  client: CoreClient; account: AccountSummary; available: boolean; close: () => void;
}) {
  const {t, formatNumber} = useLocale();
  const previewHeading = useId();
  const previewClose = useRef<HTMLButtonElement>(null);
  const previewOpener = useRef<HTMLButtonElement>(null);
  const watching = useRef(false);
  const [, render] = useState(0);
  const [watchFailed, setWatchFailed] = useState(false);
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
        || change.kind === "account" && change.accountId === account.accountId)) viewer.invalidate();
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

  return <AccountDialog title={t("Saved GIFs")} close={close}>
      {account.label && <p dir="auto">{account.label}</p>}
      {!available && <p role="status">{t("Saved GIFs are unavailable for this account.")}</p>}
      {available && !watching.current && <p role="status">{t(watchFailed ? "Could not watch account changes. Close and reopen saved GIFs." : "Watching account changes…")}</p>}
      <button type="button" disabled={!available || !watching.current || state.listing} onClick={() => void viewer.load(current)}>
        {t(list ? "Refresh saved GIFs" : "Load saved GIFs")}
      </button>
      {state.listing && <p role="status">{t("Loading saved GIFs…")}</p>}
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
      {list && !list.gifs.length && <p>{t("No supported saved GIFs to display.")}</p>}
      {list?.gifs.length === savedGifListLimit &&
        <p>{t("Showing {count} saved GIFs. There may be more.", {count: formatNumber(list.gifs.length)})}</p>}
      {!!list?.gifs.length && <>
        {!canPlay && <p>{t("GIF previews are unavailable in this connection.")}</p>}
        <ul className="sticker-choice-list" aria-label={t("Saved GIFs")}>{list.gifs.map(gif =>
          <li key={gif.id}>
            <p>{size(gif)}</p>
            {canPlay && <>
              <button type="button" disabled={!available || state.opening || state.busyMedia} onClick={event => openPreview(gif, "thumbnail", event.currentTarget)}>{t("Open GIF thumbnail")}</button>
              <button type="button" disabled={!available || state.opening || state.busyMedia} onClick={event => openPreview(gif, "clip", event.currentTarget)}>{t("Open GIF video")}</button>
            </>}
          </li>)}
        </ul>
      </>}
  </AccountDialog>;
}
