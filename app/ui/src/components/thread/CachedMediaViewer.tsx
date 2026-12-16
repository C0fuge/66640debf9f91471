import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { CachedMediaDescriptor, CoreClient, HistoryPage } from "../../core";
import { useLocale, type MessageKey } from "../../i18n";
import { attachmentBytes } from "./AttachmentSummary";
import { cachedMediaMoveObserved, cachedMediaObserved, cachedMediaView, type CachedMediaTarget, type cachedGalleryHistory } from "./cachedMedia";
import { CachedImageCanvas } from "./CachedImageCanvas";
import { cachedMediaPlayer } from "./cachedMediaPlayer";
import { mediaJobError, mediaJobProgress, terminalMediaStates } from "./mediaJobs";
import { useCachedFullscreen } from "./useCachedFullscreen";
import { viewerDownload, type ViewerDownloadSelection, type ViewerDownloadStatus } from "./viewerDownload";
import "./cached-media.css";

export type CachedViewerAction = "show" | "save" | "forward" | "delete";
const actionLabels: Record<CachedViewerAction, MessageKey> = {
  show: "Show in chat", save: "Save a copy", forward: "Forward message", delete: "Delete message",
};
interface ViewerProps {
  client: CoreClient;
  target: CachedMediaTarget;
  gallery: readonly CachedMediaTarget[];
  page: HistoryPage | null;
  history: ReturnType<typeof cachedGalleryHistory>;
  actions: (target: CachedMediaTarget) => readonly CachedViewerAction[];
  prepareAction: (action: CachedViewerAction, target: CachedMediaTarget) => (() => boolean) | null;
  prepareDownload: (target: CachedMediaTarget) => ViewerDownloadSelection | null;
  close: () => void;
}

export function CachedMediaViewer({ client, target, gallery, page, history, actions, prepareAction, prepareDownload, close }: ViewerProps) {
  const { t, renderNotice, locale } = useLocale();
  const heading = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  const live = useRef(false);
  const revoked = useRef(false);
  const observed = useRef(page);
  const handingOff = useRef(false);
  const pending = useRef<{ from: CachedMediaTarget; to: CachedMediaTarget; revision: number } | null>(null);
  const audio = useRef<HTMLAudioElement | null>(null);
  const playedAudio = useRef<CachedMediaDescriptor | null>(null);
  const continuousAudio = useRef<{ to: CachedMediaTarget; valid: () => boolean } | null>(null);
  const controller = useMemo(() => cachedMediaView(client, target), [client, target]);
  const fullscreen = useCachedFullscreen(controller);
  const [, render] = useState(0);
  const [watching, setWatching] = useState(false);
  const [downloadStatus, setDownloadStatus] = useState<ViewerDownloadStatus>(null);
  const download = useMemo(() => viewerDownload(client, setDownloadStatus), [client]);
  const nativePending = useRef<CachedMediaDescriptor | null>(null);
  const [nativeAction, setNativeAction] = useState<{
    descriptor: CachedMediaDescriptor;
    kind: "copy" | "folder";
    status: "pending" | "done" | "failed";
  }>();

  const state = controller.snapshot();
  const { clear: clearPlayer, retain: retainPlayer } = useMemo(() => cachedMediaPlayer(() => controller.snapshot().source), [controller]);

  const retainAudio = useCallback((element: HTMLAudioElement | null) => {
    audio.current = element;
    retainPlayer(element);
  }, [retainPlayer]);

  function disarmAudio() {
    playedAudio.current = null;
    continuousAudio.current = null;
  }
  function revoke(notice?: string) {
    revoked.current = true;
    download.detach();
    setDownloadStatus(null);
    fullscreen.leave();
    disarmAudio();
    clearPlayer();
    controller.invalidate(notice);
  }
  useLayoutEffect(() => {
    observed.current = page;
    const move = pending.current;
    const currentTarget = controller.snapshot().target;
    if (currentTarget.audioKind && !cachedMediaObserved(currentTarget, page, true)) disarmAudio();
    if (!revoked.current && (!cachedMediaObserved(currentTarget, page)
      || move && move.revision === history.revision() && !cachedMediaMoveObserved(move.from, move.to, page))) {
      revoke("This saved attachment changed. Close the viewer and open it again.");
    }
  }, [page, controller, history]);
  useLayoutEffect(() => history.subscribe(() => {
    disarmAudio();
    if (pending.current && !revoked.current) {
      fullscreen.leave();
      clearPlayer();
      controller.invalidate("History changed during navigation. Wait for it to reload before choosing another attachment.");
    }
    render(value => value + 1);
  }), [history, clearPlayer, controller, fullscreen.leave]);
  useLayoutEffect(() => {
    const element = dialog.current!;
    live.current = true;
    element.showModal();
    fullscreen.stage.current?.focus();
    return () => { live.current = false; download.detach(); disarmAudio(); clearPlayer(); element.close(); };
  }, [clearPlayer, download, fullscreen.stage]);

  useEffect(() => controller.subscribe(() => render(value => value + 1)), [controller]);
  useEffect(() => {
    let disposed = false;
    let stop: (() => void) | undefined;
    setWatching(false);
    void (async () => {
      try {
        const unsubscribe = await client.subscribe(change => {
          if (disposed) return;
          // Account/run events alone do not revoke this offline cached attachment.
          if (change.kind === "reset" || change.kind === "storageUnavailable"
            || change.kind === "historyClear" && change.accountId === target.thread.accountId && change.chatId === target.thread.chatId) {
            revoke("The cached viewer is no longer available. Close it and open the attachment again.");
          } else download.observe(change);
        });
        if (disposed) { unsubscribe(); return; }
        stop = unsubscribe;
        setWatching(true);
        await controller.open(() => !disposed && live.current && !revoked.current);
      } catch {
        if (!disposed) revoke("Could not watch the cached viewer. Close it and open the attachment again.");
      }
    })();
    return () => { disposed = true; stop?.(); clearPlayer(); controller.invalidate(controller.snapshot().notice); };
  }, [client, controller, download]);

  function closeViewer() {
    if (nativePending.current) return;
    revoke();
    close();
  }
  function failed() {
    if (controller.snapshot().descriptor !== state.descriptor) return;
    fullscreen.leave();
    disarmAudio();
    clearPlayer();
    controller.decodeFailed();
  }

  const index = gallery.indexOf(state.target);
  const previous = index < 0 ? undefined : gallery[index - 1];
  const next = index < 0 ? undefined : gallery[index + 1];
  function canMove(to: CachedMediaTarget | undefined): to is CachedMediaTarget {
    return !!to && watching && !state.busy && !nativePending.current && !handingOff.current && !state.navigationBlocked && !revoked.current
      && history.current(page) && cachedMediaMoveObserved(state.target, to, page);
  }
  function navigate(to: CachedMediaTarget | undefined, keepPlaying = false) {
    if (pending.current || !canMove(to)) return;
    const move = { from: state.target, to, revision: history.revision() };
    const valid = () => live.current && !revoked.current && move.revision === history.revision()
      && history.current(observed.current) && cachedMediaMoveObserved(move.from, move.to, observed.current);
    if (!valid()) return;
    download.detach();
    setDownloadStatus(null);
    disarmAudio();
    const continuation = keepPlaying && to.audioKind ? { to, valid } : null;
    continuousAudio.current = continuation;
    pending.current = move;
    void controller.move(to, valid, clearPlayer).finally(() => {
      pending.current = null;
      if (continuousAudio.current === continuation && controller.snapshot().descriptor?.kind !== "audio") continuousAudio.current = null;
    });
  }
  const { descriptor, source } = state;
  const offerDownload = watching && state.missing && !revoked.current && !downloadStatus && prepareDownload(state.target);
  function downloadReady(original: CachedMediaTarget) {
    const snapshot = controller.snapshot();
    return live.current && !revoked.current && snapshot.target === original && snapshot.missing && !snapshot.busy
      && !pending.current && cachedMediaObserved(original, observed.current, true);
  }
  const canStartDownload = () => downloadReady(state.target) && history.current(observed.current);
  useEffect(() => {
    if (!downloadReady(state.target)) return;
    const open = download.takeOpen(history.current(observed.current));
    if (!open) return;
    const current = () => open.current() && live.current && !revoked.current
      && controller.snapshot().target === state.target && cachedMediaObserved(state.target, observed.current, true);
    void (async () => {
      try {
        let proof = observed.current;
        while (current() && !history.current(proof) && open.refresh) {
          const refreshed = await open.refresh(current).catch(() => null);
          if (refreshed === undefined) continue;
          if (!refreshed) {
            if (current()) setDownloadStatus("Download completed. Close the viewer and open the attachment again.");
            return;
          }
          proof = refreshed;
        }
        if (current() && history.current(proof)) await controller.openDownloaded(open.generation, current);
      } finally { open.release(); }
    })();
  }, [controller, download, downloadStatus, history, page, state.target, state.missing, state.busy]);
  const downloadJob = typeof downloadStatus === "object" ? downloadStatus : null;
  const downloadNotice = typeof downloadStatus === "string" ? downloadStatus : downloadJob &&
    (downloadJob.state === "succeeded" ? "Download completed" : downloadJob.state === "failed" ? mediaJobError(downloadJob) || "Failed"
      : downloadJob.state === "cancelled" ? "Cancelled" : downloadJob.cancelRequested ? "Cancellation requested; waiting for completion"
      : downloadJob.state === "queued" ? "Queued" : "Downloading");
  function canHandoff() {
    return live.current && !revoked.current && watching && !state.busy && !pending.current && !nativePending.current && !handingOff.current
      && !!descriptor && !!source && controller.snapshot().descriptor === descriptor
      && history.current(observed.current) && cachedMediaObserved(state.target, observed.current, true);
  }
  async function handoff(action: CachedViewerAction) {
    if (!canHandoff()) return;
    const finish = prepareAction(action, state.target);
    if (!finish) return;
    handingOff.current = true;
    disarmAudio();
    try {
      const [closed] = await Promise.all([controller.closeForHandoff(clearPlayer), fullscreen.leave()]);
      if (!live.current || revoked.current) return;
      if (!closed) revoke("Could not close the previous attachment. Close the viewer and open it again.");
      else if (!finish()) revoke("This saved attachment changed. Close the viewer and open it again.");
    } finally { handingOff.current = false; }
  }
  const availableActions = canHandoff() ? actions(state.target) : [];
  function currentMedia() {
    return live.current && !revoked.current && watching && !state.busy && !!source && !!descriptor
      && controller.snapshot().descriptor === descriptor;
  }
  function currentVisualMedia() {
    return (descriptor?.kind === "image" || descriptor?.kind === "video") && currentMedia();
  }
  const canCopy = !!client.copyCachedImage && descriptor?.kind === "image" && currentMedia();
  const canShowFolder = !!client.showCachedMediaFolder && currentMedia();
  const currentNativeAction = nativeAction?.descriptor === descriptor ? nativeAction : undefined;
  async function runNativeAction(kind: "copy" | "folder") {
    if (!descriptor || !(kind === "copy" ? canCopy : canShowFolder) || !currentMedia() || nativePending.current
      || !history.current(observed.current) || !cachedMediaObserved(state.target, observed.current, true)) return;
    nativePending.current = descriptor;
    setNativeAction({ descriptor, kind, status: "pending" });
    try {
      if (kind === "copy") await client.copyCachedImage!(descriptor);
      else await client.showCachedMediaFolder!(descriptor);
      if (currentMedia()) setNativeAction({ descriptor, kind, status: "done" });
    } catch {
      if (currentMedia()) setNativeAction({ descriptor, kind, status: "failed" });
    } finally {
      if (nativePending.current === descriptor) nativePending.current = null;
    }
  }
  useLayoutEffect(() => {
    if (!state.busy && !descriptor) fullscreen.leave();
  }, [state.busy, descriptor, fullscreen.leave]);
  function videoKeyboard(key: string) {
    if (!currentVisualMedia() || descriptor?.kind !== "video") return false;
    const video = fullscreen.stage.current?.querySelector("video");
    if (!video || video.readyState < 1 || video.getAttribute("src") !== source) return false;
    if (key === "m") video.muted = !video.muted;
    else if (key === "j" || key === "l") {
      if (!Number.isFinite(video.duration)) return false;
      video.currentTime = Math.max(0, Math.min(video.duration, video.currentTime + (key === "j" ? -10 : 10)));
    } else if (key === " ") {
      if (video.paused) void video.play().catch(() => {});
      else video.pause();
    } else return false;
    return true;
  }
  function audioCurrent(element: HTMLAudioElement) {
    return live.current && !revoked.current && audio.current === element && state.target.audioKind !== undefined && descriptor?.kind === "audio"
      && controller.snapshot().descriptor === descriptor && source !== null && element.getAttribute("src") === source;
  }
  function playingAudio() {
    return audio.current !== null && !audio.current.paused && descriptor === playedAudio.current && audioCurrent(audio.current);
  }
  useEffect(() => {
    const continuation = continuousAudio.current;
    const element = audio.current;
    if (!continuation || !element || continuation.to !== state.target || descriptor?.kind !== "audio") return;
    // The passive StrictMode pass can detach/re-attach a new host ref. The
    // player clears src during replay, which would abort an earlier play.
    queueMicrotask(() => {
      if (continuousAudio.current !== continuation) return;
      continuousAudio.current = null;
      if (!continuation.valid() || !audioCurrent(element)) return;
      // A platform policy can refuse autoplay; leave native Play available.
      void element.play().catch(() => {});
    });
  }, [descriptor, source, state.target]);
  return <dialog ref={dialog} className="cached-media-viewer" aria-labelledby={heading}
    onCancel={event => {
      event.preventDefault();
      const native = event.currentTarget.ownerDocument.fullscreenElement;
      if (!fullscreen.escape() && !(native && fullscreen.stage.current?.contains(native))) closeViewer();
    }}
    onKeyDown={event => {
      if (!event.defaultPrevented && event.key === "Escape" && fullscreen.escape()) { event.preventDefault(); return; }
      const origin = event.target instanceof Element ? event.target : null;
      if (event.defaultPrevented || event.repeat || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey
        || origin?.closest("video,audio,input,textarea,select,[contenteditable=true]")) return;
      const key = event.key.toLowerCase();
      if (key === " " && origin?.closest("button,a[href],summary,[role=button],[role=link]")) return;
      if (event.nativeEvent.isTrusted
        && (key === "f" ? fullscreen.toggle(currentVisualMedia) : ["m", "j", "l", " "].includes(key) && videoKeyboard(key))) {
        event.preventDefault(); return;
      }
      const to = ["ArrowLeft", "ArrowUp", "PageUp"].includes(event.key) ? previous
        : ["ArrowRight", "ArrowDown", "PageDown"].includes(event.key) ? next : undefined;
      if (canMove(to)) { event.preventDefault(); navigate(to, playingAudio()); }
    }}>
    <div className="cached-media-stage" ref={fullscreen.stage} tabIndex={-1}>
      <header><h2 id={heading}>{t("Saved attachment")}</h2></header>
      <div className={`cached-media-body${descriptor?.kind === "image" && source ? " cached-media-image-body"
        : descriptor?.kind === "video" && source ? " cached-media-video-body" : ""}`}>
        {state.target.name && <p className="cached-media-name" dir="auto">{state.target.name}</p>}
        {!watching && !state.notice && <p role="status">{t("Preparing the cached viewer…")}</p>}
        {state.busy && <p role="status">{t(handingOff.current ? "Closing saved attachment…" : "Opening saved attachment…")}</p>}
        {state.notice && !(state.missing && downloadStatus) && <p role="status">
          {offerDownload ? t("This attachment is not saved here.") : renderNotice(state.notice)}
        </p>}
        {!descriptor && downloadNotice && <p role="status">{renderNotice(downloadNotice)}</p>}
        {downloadJob && !terminalMediaStates.has(downloadJob.state) &&
          <progress max={1000} value={mediaJobProgress(downloadJob)} aria-label={t("Download progress")} />}
        {currentNativeAction?.kind === "copy" && currentNativeAction.status === "done" && <p role="status">{t("Image copied")}</p>}
        {currentNativeAction?.status === "failed" && <p role="status">{t(currentNativeAction.kind === "copy"
          ? "Could not copy the image." : "Could not open the saved folder.")}</p>}
        {fullscreen.failed && descriptor && source && <p role="status">{t("Could not enter full screen.")}</p>}
        {descriptor && source && <>
          <p>{t(descriptor.kind === "image" ? "Saved image" : descriptor.kind === "audio" ? "Saved audio" : "Saved video")} · {attachmentBytes(descriptor.byteLength, locale)}</p>
          {descriptor.kind === "image" ? <CachedImageCanvas key={`${descriptor.sessionId}:${state.target.fingerprint}`} source={source} retainPlayer={retainPlayer} onError={failed}/>
            : descriptor.kind === "audio" ? <audio key={descriptor.sessionId} ref={retainAudio} src={source} controls preload="metadata" autoPlay={false}
              aria-label={t("Saved audio")} onError={failed}
              onPlay={event => {
                if (event.nativeEvent.isTrusted && audioCurrent(event.currentTarget) && history.current(observed.current)
                  && cachedMediaObserved(state.target, observed.current, true)) playedAudio.current = descriptor;
              }}
              onEnded={event => {
                if (!event.nativeEvent.isTrusted || !event.currentTarget.ended || descriptor !== playedAudio.current || !audioCurrent(event.currentTarget)) return;
                playedAudio.current = null;
                navigate(next, true);
              }}/>
            : <video ref={retainPlayer} src={source} controls preload="metadata" autoPlay={false} playsInline aria-label={t("Saved video")} onError={failed}/>}
        </>}
      </div>
      <footer>
        {offerDownload && <button type="button"
          aria-disabled={state.busy || !history.current(page) || !cachedMediaObserved(state.target, page, true)}
          onClick={event => {
            if (!event.nativeEvent.isTrusted || !canStartDownload()) return;
            fullscreen.stage.current?.focus();
            void download.start(offerDownload, canStartDownload);
          }}>{t("Download and open")}</button>}
        {(availableActions.length > 0 || canCopy || canShowFolder) && <div className="cached-media-actions">
          {canCopy && <button type="button" disabled={currentNativeAction?.status === "pending"}
            onClick={event => { if (event.nativeEvent.isTrusted) void runNativeAction("copy"); }}>{t("Copy image")}</button>}
          {canShowFolder && <button type="button" disabled={currentNativeAction?.status === "pending"}
            onClick={event => { if (event.nativeEvent.isTrusted) void runNativeAction("folder"); }}>{t("Show in folder")}</button>}
          {availableActions.map(action => <button type="button" key={action} onClick={() => void handoff(action)}>
            {t(actionLabels[action])}
          </button>)}
        </div>}
        {index >= 0 && gallery.length > 1 && <div className="cached-media-navigation">
          <button type="button" aria-disabled={!canMove(previous)} onClick={() => navigate(previous, playingAudio())}>{t(target.audioKind ? "Previous track" : "Previous attachment")}</button>
          <button type="button" aria-disabled={!canMove(next)} onClick={() => navigate(next, playingAudio())}>{t(target.audioKind ? "Next track" : "Next attachment")}</button>
        </div>}
        {fullscreen.available && (fullscreen.active || currentVisualMedia()) && <button type="button" aria-keyshortcuts="F"
          aria-disabled={fullscreen.busy} onClick={() => fullscreen.toggle(currentVisualMedia)}>
          {t(fullscreen.active ? "Exit full screen" : "Full screen")}
        </button>}
        <button type="button" disabled={currentNativeAction?.status === "pending"} onClick={closeViewer}>{t("Close viewer")}</button>
      </footer>
    </div>
  </dialog>;
}
