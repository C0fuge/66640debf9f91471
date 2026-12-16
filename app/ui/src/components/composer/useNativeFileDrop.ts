import { useCallback, useLayoutEffect, useRef, type RefObject } from "react";
import type { ThreadKey } from "../../core";
import {
  nativeDropContains, validNativeDropBounds, type NativeDropBounds, type NativeDropNotice,
  type NativeDropScope, type NativeFileDrop,
} from "../../core/nativeFileDrop";

export interface NativeDropOffer {
  scope: NativeDropScope;
  source: "drop" | "paste";
  dropIds: readonly string[];
  current(): boolean;
  signal: AbortSignal;
  cancel(): void;
  discard(): void;
  done(): void;
}

function surfaceBounds(element: HTMLElement): NativeDropBounds | null {
  const doc = element.ownerDocument, view = doc.defaultView;
  if (!view || !element.isConnected || doc.visibilityState !== "visible") return null;
  const rect = element.getBoundingClientRect();
  const bounds = { left: Math.max(rect.left, 0), top: Math.max(rect.top, 0),
    right: Math.min(rect.right, view.innerWidth), bottom: Math.min(rect.bottom, view.innerHeight) };
  return validNativeDropBounds(bounds) ? bounds : null;
}

function actualHit(element: HTMLElement, x: number, y: number) {
  const bounds = surfaceBounds(element);
  if (!bounds || !nativeDropContains(bounds, x, y)) return false;
  const hit = element.ownerDocument.elementFromPoint(x, y);
  return hit !== null && element.contains(hit) && !hit.closest("dialog[open]");
}

type Batch = { notice: NativeDropNotice; tokens: Map<number, string> };
type PasteFocus = { id: string; life: AbortController; bounds: NativeDropBounds | null };
interface View {
  scope: NativeDropScope;
  life: AbortController;
  bounds: NativeDropBounds | null;
  confirmed: boolean;
  scale: number;
  active: Batch | null;
  receiving: Batch | null;
  spent: Set<string>;
  pasteFocus: PasteFocus | null;
}

export function useNativeFileDrop({ desktop, composer, pasteTarget, historyDropSurface, thread, sessionId, epoch, onOffer }: {
  desktop: NativeFileDrop | undefined; composer?: RefObject<HTMLElement | null>;
  pasteTarget?: RefObject<HTMLTextAreaElement | null>;
  historyDropSurface?: RefObject<HTMLElement | null>; thread: ThreadKey;
  sessionId: string | null; epoch: number; onOffer: (offer: NativeDropOffer) => boolean;
}) {
  const callback = useRef(onOffer);
  const installed = useRef<(() => void) | null>(null);
  useLayoutEffect(() => { callback.current = onOffer; }, [onOffer]);
  const invalidate = useCallback(() => installed.current?.(), []);
  useLayoutEffect(() => {
    const element = composer?.current;
    if (!desktop || !element || !sessionId) return;
    const history = historyDropSurface?.current;
    const textarea = pasteTarget?.current;
    const view = element.ownerDocument.defaultView!;
    const document = element.ownerDocument;
    let mounted = true, watching = false;
    let current: View | null = null;
    let stop: (() => void) | null = null;

    function release(owner: View) {
      if (current !== owner) return;
      current = null;
      owner.pasteFocus?.life.abort();
      owner.life.abort();
      void desktop!.disarm(owner.scope.viewId).catch(() => {});
      if (mounted) queueMicrotask(() => measure());
    }
    function measure(force = false) {
      if (!mounted || !watching) return;
      const editorBounds = surfaceBounds(element!);
      if (!editorBounds) { if (current) release(current); return; }
      const historyBounds = history ? surfaceBounds(history) : null;
      // The window admits a single bounding rectangle. The original hit is
      // checked against the two actual DOM surfaces before claiming any file.
      const bounds = historyBounds ? {
        left: Math.min(editorBounds.left, historyBounds.left), top: Math.min(editorBounds.top, historyBounds.top),
        right: Math.max(editorBounds.right, historyBounds.right), bottom: Math.max(editorBounds.bottom, historyBounds.bottom),
      } : editorBounds;
      const owner = current ??= { scope: { thread: { ...thread }, sessionId: sessionId!, viewId: crypto.randomUUID().replaceAll("-", "") },
        life: new AbortController(), bounds: null, confirmed: false, scale: 0, active: null, receiving: null, spent: new Set(), pasteFocus: null };
      if (!force && owner.bounds && owner.scale === view.devicePixelRatio && JSON.stringify(owner.bounds) === JSON.stringify(bounds)) {
        updatePasteFocus();
        return;
      }
      owner.scale = view.devicePixelRatio;
      owner.bounds = bounds;
      void desktop!.arm(owner.scope, bounds).then(accepted => {
        if (mounted && owner === current && owner.bounds === bounds) {
          owner.confirmed = accepted;
          setPasteFocus(accepted && editorHasFocus(), force);
        }
      }, () => {
        if (owner === current && owner.bounds === bounds) {
          owner.confirmed = false;
          updatePasteFocus();
        }
      });
    }
    function editorHasFocus() {
      // Native menus temporarily blur the document while its textarea stays active.
      // GTK separately cancels the clipboard authority when the actual window loses focus.
      return !!textarea && textarea.isConnected && !textarea.readOnly && !textarea.disabled
        && document.visibilityState === "visible" && document.activeElement === textarea;
    }
    const pastedIntoComposer = () => editorHasFocus() && document.hasFocus();
    function setPasteFocus(enabled: boolean, reaffirm = false) {
      const owner = current;
      if (!mounted || !owner) return;
      const bounds = enabled && textarea ? surfaceBounds(textarea) : null;
      if (!!owner.pasteFocus !== enabled) {
        owner.pasteFocus?.life.abort();
        owner.pasteFocus = enabled ? { id: crypto.randomUUID().replaceAll("-", ""), life: new AbortController(), bounds } : null;
      } else if (owner.pasteFocus && (reaffirm || JSON.stringify(owner.pasteFocus.bounds) !== JSON.stringify(bounds))) {
        owner.pasteFocus.bounds = bounds;
      } else return;
      void desktop!.setPasteFocus(owner.scope.viewId, owner.pasteFocus?.id ?? null, bounds).catch(() => {});
    }
    const updatePasteFocus = () => setPasteFocus(current?.confirmed === true && editorHasFocus());
    const blurPasteFocus = (event: FocusEvent) => {
      if (event.relatedTarget || document.activeElement !== textarea || document.hasFocus()) setPasteFocus(false);
    };
    function receive(notice: NativeDropNotice) {
      const owner = current;
      if (!mounted || !owner?.confirmed || owner.scope.viewId !== notice.viewId || owner.spent.has(notice.batchId)
        || owner.spent.size >= 4096) return;
      const discard = (batchId: string) => { void desktop!.discard(owner.scope.viewId, batchId).catch(() => {}); };
      const paste = notice.pasteFocusId === undefined ? null : owner.pasteFocus;
      const admitted = notice.pasteFocusId !== undefined
        ? paste?.id === notice.pasteFocusId && pastedIntoComposer()
          && (notice.x === undefined || (!!textarea && notice.y !== undefined && actualHit(textarea, notice.x, notice.y)))
        : notice.x !== undefined && notice.y !== undefined
          && (actualHit(element!, notice.x, notice.y) || !!history && actualHit(history, notice.x, notice.y));
      if (!admitted) {
        owner.spent.add(notice.batchId);
        if (owner.receiving?.notice.batchId === notice.batchId) owner.receiving = null;
        discard(notice.batchId);
        return;
      }
      if (owner.receiving?.notice.batchId !== notice.batchId) {
        if (owner.receiving) {
          owner.spent.add(owner.receiving.notice.batchId);
          discard(owner.receiving.notice.batchId);
        }
        owner.receiving = { notice, tokens: new Map() };
      }
      const batch = owner.receiving;
      if (batch.notice.total !== notice.total || batch.notice.x !== notice.x || batch.notice.y !== notice.y
        || batch.notice.pasteFocusId !== notice.pasteFocusId
        || batch.tokens.has(notice.index) || [...batch.tokens.values()].includes(notice.dropId)) {
        owner.spent.add(notice.batchId);
        discard(notice.batchId);
        owner.receiving = null;
        return;
      }
      batch.tokens.set(notice.index, notice.dropId);
      if (batch.tokens.size !== notice.total) return;
      owner.spent.add(notice.batchId);
      owner.receiving = null;
      if (owner.active) { discard(notice.batchId); return; }
      // Coordinates admit the original gesture. A claimed batch remains tied
      // to the same visible composer, even if its layout moves afterwards.
      const signal = paste?.life.signal ?? owner.life.signal;
      const guard = () => mounted && current === owner && owner.active === batch && !signal.aborted
        && surfaceBounds(element!) !== null && (!paste || (owner.pasteFocus === paste && pastedIntoComposer()));
      owner.active = batch;
      if (!callback.current({ scope: owner.scope, source: paste ? "paste" : "drop", dropIds: Array.from({ length: notice.total }, (_, index) => batch.tokens.get(index)!),
        current: guard, signal, cancel: () => release(owner), discard: () => discard(notice.batchId),
        done: () => { if (owner.active === batch) owner.active = null; } })) {
        discard(notice.batchId);
        owner.active = null;
      }
    }

    const updateGeometry = () => measure();
    const updateWindow = () => measure(true);
    const resize = new ResizeObserver(updateGeometry);
    resize.observe(element);
    if (textarea) resize.observe(textarea);
    if (history) resize.observe(history);
    resize.observe(document.documentElement);
    view.addEventListener("resize", updateWindow);
    view.visualViewport?.addEventListener("resize", updateWindow);
    view.addEventListener("scroll", updateGeometry, true);
    document.addEventListener("visibilitychange", updateGeometry);
    document.addEventListener("visibilitychange", updatePasteFocus);
    textarea?.addEventListener("focus", updatePasteFocus);
    textarea?.addEventListener("blur", blurPasteFocus);
    view.addEventListener("focus", updatePasteFocus);
    void desktop.listen(receive).then(unlisten => {
      if (!mounted) { unlisten(); return; }
      stop = unlisten;
      watching = true;
      measure();
    }, () => {});
    function dispose() {
      if (!mounted) return;
      mounted = false;
      resize.disconnect();
      view.removeEventListener("resize", updateWindow);
      view.visualViewport?.removeEventListener("resize", updateWindow);
      view.removeEventListener("scroll", updateGeometry, true);
      document.removeEventListener("visibilitychange", updateGeometry);
      document.removeEventListener("visibilitychange", updatePasteFocus);
      textarea?.removeEventListener("focus", updatePasteFocus);
      textarea?.removeEventListener("blur", blurPasteFocus);
      view.removeEventListener("focus", updatePasteFocus);
      stop?.();
      if (current) release(current);
    }
    installed.current = dispose;
    return () => { if (installed.current === dispose) installed.current = null; dispose(); };
  }, [composer, pasteTarget, historyDropSurface, desktop, epoch, sessionId, thread.accountId, thread.chatId, thread.topicId]);
  return invalidate;
}
