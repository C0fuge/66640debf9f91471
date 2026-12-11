import { useCallback, useLayoutEffect, useRef, useState } from "react";

interface Entry { cancelled: boolean; current: () => boolean }

function owns(element: HTMLElement | null) {
  return element !== null && element.ownerDocument.fullscreenElement === element;
}

function exit(element: HTMLElement | null) {
  if (element && owns(element)) return element.ownerDocument.exitFullscreen();
  return Promise.resolve();
}

// The modal itself cannot enter fullscreen. Its content element is the one
// exclusive target, independent of gallery entries or native media controls.
export function useCachedFullscreen(viewer: object) {
  const stage = useRef<HTMLDivElement>(null);
  const entry = useRef<Entry | null>(null);
  const authorized = useRef<HTMLDivElement | null>(null);
  const [available, setAvailable] = useState(false);
  const [active, setActive] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);

  const leave = useCallback((element = stage.current) => {
    if (entry.current) entry.current.cancelled = true;
    if (authorized.current === element) authorized.current = null;
    return exit(element).catch(() => {});
  }, []);

  useLayoutEffect(() => {
    const element = stage.current!;
    const doc = element.ownerDocument;
    function observe() {
      const owned = owns(element);
      const pending = entry.current;
      if (owned && (authorized.current !== element || pending && !pending.current())) {
        void exit(element).catch(() => {});
        return;
      }
      if (doc.fullscreenElement === null && !pending) authorized.current = null;
      setActive(owned);
      setAvailable(doc.fullscreenEnabled === true && typeof element.requestFullscreen === "function"
        && typeof doc.exitFullscreen === "function" && (owned || doc.fullscreenElement === null));
    }
    setFailed(false);
    observe();
    doc.addEventListener("fullscreenchange", observe);
    return () => {
      doc.removeEventListener("fullscreenchange", observe);
      leave(element);
    };
  }, [viewer, leave]);

  function escape() {
    if (!owns(stage.current) && !entry.current) return false;
    leave();
    return true;
  }

  function toggle(canEnter: () => boolean) {
    const element = stage.current;
    if (!element || !available) return false;
    if (entry.current) return true;
    if (owns(element)) {
      leave(element);
      return true;
    }
    if (!canEnter() || element.ownerDocument.fullscreenElement !== null) return false;
    const pending: Entry = {
      cancelled: false,
      current: () => !pending.cancelled && element.isConnected && stage.current === element && canEnter(),
    };
    entry.current = pending;
    authorized.current = element;
    setBusy(true);
    setFailed(false);
    function releaseAuthorization() {
      if (entry.current === pending && authorized.current === element) authorized.current = null;
    }
    // Keep the request inside the button/keyboard user activation. A late
    // success may release only this exact content element.
    void (async () => {
      try {
        await element.requestFullscreen();
        if (!pending.current()) {
          releaseAuthorization();
          await exit(element);
        }
      } catch {
        releaseAuthorization();
        if (pending.current()) setFailed(true);
      } finally {
        if (entry.current === pending) entry.current = null;
        if (element.isConnected && stage.current === element) setBusy(false);
      }
    })();
    return true;
  }

  return { stage, available, active, busy, failed, leave, escape, toggle };
}
