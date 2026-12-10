import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { CachedMediaDescriptor, CoreClient, HistoryPage } from "../../core";
import { useLocale } from "../../i18n";
import { attachmentBytes } from "./AttachmentSummary";
import { cachedMediaMoveObserved, cachedMediaObserved, cachedMediaView, type CachedMediaTarget, type cachedGalleryHistory } from "./cachedMedia";
import { CachedImageCanvas } from "./CachedImageCanvas";
import { cachedMediaPlayer } from "./cachedMediaPlayer";
import "./cached-media.css";

interface ViewerProps {
  client: CoreClient;
  target: CachedMediaTarget;
  gallery: readonly CachedMediaTarget[];
  page: HistoryPage | null;
  history: ReturnType<typeof cachedGalleryHistory>;
  close: () => void;
}

export function CachedMediaViewer({ client, target, gallery, page, history, close }: ViewerProps) {
  const { t, renderNotice, locale } = useLocale();
  const heading = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  const live = useRef(false);
  const revoked = useRef(false);
  const observed = useRef(page);
  const pending = useRef<{ from: CachedMediaTarget; to: CachedMediaTarget; revision: number } | null>(null);
  const audio = useRef<HTMLAudioElement | null>(null);
  const playedAudio = useRef<CachedMediaDescriptor | null>(null);
  const continuousAudio = useRef<{ to: CachedMediaTarget; valid: () => boolean } | null>(null);
  const controller = useMemo(() => cachedMediaView(client, target), [client, target]);
  const [, render] = useState(0);
  const [watching, setWatching] = useState(false);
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
      clearPlayer();
      controller.invalidate("History changed during navigation. Wait for it to reload before choosing another attachment.");
    }
    render(value => value + 1);
  }), [history, clearPlayer, controller]);
  useLayoutEffect(() => {
    const element = dialog.current!;
    live.current = true;
    element.showModal();
    return () => { live.current = false; disarmAudio(); clearPlayer(); element.close(); };
  }, [clearPlayer]);

  useEffect(() => controller.subscribe(() => render(value => value + 1)), [controller]);
  useEffect(() => {
    let disposed = false;
    let stop: (() => void) | undefined;
    setWatching(false);
    void (async () => {
      try {
        const unsubscribe = await client.subscribe(change => {
          // Account/run events alone do not revoke this offline cached attachment.
          if (!disposed && (change.kind === "reset" || change.kind === "storageUnavailable"
            || change.kind === "historyClear" && change.accountId === target.thread.accountId && change.chatId === target.thread.chatId)) {
            revoke("The cached viewer is no longer available. Close it and open the attachment again.");
          }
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
  }, [client, controller]);

  function closeViewer() { revoke(); close(); }
  function failed() {
    if (controller.snapshot().descriptor !== state.descriptor) return;
    disarmAudio();
    clearPlayer();
    controller.decodeFailed();
  }

  const index = gallery.indexOf(state.target);
  const previous = index < 0 ? undefined : gallery[index - 1];
  const next = index < 0 ? undefined : gallery[index + 1];
  function canMove(to: CachedMediaTarget | undefined): to is CachedMediaTarget {
    return !!to && watching && !state.busy && !state.navigationBlocked && !revoked.current
      && history.current(page) && cachedMediaMoveObserved(state.target, to, page);
  }
  function navigate(to: CachedMediaTarget | undefined, keepPlaying = false) {
    if (pending.current || !canMove(to)) return;
    const move = { from: state.target, to, revision: history.revision() };
    const valid = () => live.current && !revoked.current && move.revision === history.revision()
      && history.current(observed.current) && cachedMediaMoveObserved(move.from, move.to, observed.current);
    if (!valid()) return;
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
    onCancel={event => { event.preventDefault(); closeViewer(); }}
    onKeyDown={event => {
      if (event.defaultPrevented || event.repeat || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey
        || event.target instanceof Element && event.target.closest("video,audio,input,textarea,select,[contenteditable=true]")) return;
      const to = event.key === "ArrowLeft" ? previous : event.key === "ArrowRight" ? next : undefined;
      if (canMove(to)) { event.preventDefault(); navigate(to, playingAudio()); }
    }}>
    <header><h2 id={heading}>{t("Saved attachment")}</h2></header>
    <div className={"cached-media-body" + (descriptor?.kind === "image" && source ? " cached-media-image-body" : "")}>
      {state.target.name && <p className="cached-media-name" dir="auto">{state.target.name}</p>}
      {!watching && !state.notice && <p role="status">{t("Preparing the cached viewer…")}</p>}
      {state.busy && <p role="status">{t("Opening saved attachment…")}</p>}
      {state.notice && <p role="status">{renderNotice(state.notice)}</p>}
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
      {index >= 0 && gallery.length > 1 && <div className="cached-media-navigation">
        <button type="button" aria-disabled={!canMove(previous)} onClick={() => navigate(previous, playingAudio())}>{t(target.audioKind ? "Previous track" : "Previous attachment")}</button>
        <button type="button" aria-disabled={!canMove(next)} onClick={() => navigate(next, playingAudio())}>{t(target.audioKind ? "Next track" : "Next attachment")}</button>
      </div>}
      <button type="button" autoFocus onClick={closeViewer}>{t("Close viewer")}</button>
    </footer>
  </dialog>;
}
