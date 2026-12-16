import type { CoreClient, ReplySelection, ThreadKey } from "../../core";
import { threadId } from "./shared";

export type AutomaticReadIntent = {
  readonly thread: ThreadKey;
  readonly preferenceCurrent: () => boolean;
  used: boolean;
  cancelled: boolean;
} & ({ trigger: "open" } | { trigger: "return"; readonly readScopeIdentity: string } | {
  trigger: "incoming";
  readonly target: Pick<ReplySelection, "messageId" | "rowKey"> & { readScopeRevision: string };
});

const dialogSelector = 'dialog[open], [role="dialog"][aria-modal="true"]';
const visibleDialog = () => Array.from(document.querySelectorAll<HTMLElement>(dialogSelector))
  .some(dialog => dialog.getClientRects().length > 0);

export const foreground = () => document.visibilityState === "visible" && document.hasFocus();

export function regularConversation(viewport: HTMLElement | null) {
  return !!viewport?.getClientRects().length && !visibleDialog()
    && !viewport.closest(".thread-pane")?.querySelector(".cached-search-panel");
}

export function visibleConversation(viewport: HTMLElement | null) {
  return foreground() && regularConversation(viewport);
}

export function watchReadModal(revoke: () => void) {
  const observer = new MutationObserver(changes => {
    if (visibleDialog() || changes.some(change => change.target instanceof HTMLDialogElement
      && change.attributeName === "open" && change.oldValue !== null)) revoke();
  });
  observer.observe(document.body, { subtree: true, childList: true, attributeFilter: ["open"], attributeOldValue: true });
  return () => observer.disconnect();
}

export function watchOpenReadVisibility(revoke: () => void) {
  const hidden = () => { if (document.visibilityState !== "visible") revoke(); };
  const stop = watchReadModal(revoke);
  window.addEventListener("blur", revoke);
  document.addEventListener("visibilitychange", hidden);
  return () => {
    stop();
    window.removeEventListener("blur", revoke);
    document.removeEventListener("visibilitychange", hidden);
  };
}

export function watchReadForeground(left: () => void, returned: () => void) {
  let away = !foreground();
  const blur = (event: Event) => {
    if (!event.isTrusted || away) return;
    away = true;
    left();
  };
  const focus = (event: Event) => {
    if (!event.isTrusted || !away || !foreground()) return;
    away = false;
    returned();
  };
  const visibility = (event: Event) => {
    if (document.visibilityState === "visible") focus(event);
    else blur(event);
  };
  window.addEventListener("blur", blur);
  window.addEventListener("focus", focus);
  document.addEventListener("visibilitychange", visibility);
  return () => {
    window.removeEventListener("blur", blur);
    window.removeEventListener("focus", focus);
    document.removeEventListener("visibilitychange", visibility);
  };
}

export function visibleReadTarget(viewport: HTMLElement | null, selection: ReplySelection) {
  if (!viewport) return false;
  const row = Array.from(viewport.querySelectorAll<HTMLElement>("[data-message-id]"))
    .find(element => element.dataset.messageId === selection.messageId && element.dataset.messageRow === selection.rowKey);
  if (!row) return false;
  const box = row.getBoundingClientRect();
  const bounds = viewport.getBoundingClientRect();
  const left = Math.max(0, bounds.left, box.left), right = Math.min(innerWidth, bounds.right, box.right);
  const top = Math.max(0, bounds.top, box.top), bottom = Math.min(innerHeight, bounds.bottom, box.bottom);
  const hit = right > left && bottom > top ? document.elementFromPoint((left + right) / 2, (top + bottom) / 2) : null;
  return !!hit && row.contains(hit);
}

export async function paintedReadTarget(current: () => boolean, rendered: () => boolean, target: () => boolean) {
  return new Promise<boolean>(resolve => {
    let frame = 0;
    const finish = (visible: boolean) => {
      clearTimeout(timeout);
      cancelAnimationFrame(frame);
      resolve(visible);
    };
    const timeout = setTimeout(() => finish(false), 350);
    function check() {
      if (!current()) { finish(false); return; }
      if (rendered()) { finish(target()); return; }
      // Reopening a hidden viewport can require a ResizeObserver update and a
      // React commit before the virtualizer renders its first window of rows.
      frame = requestAnimationFrame(check);
    }
    frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(check);
    });
  });
}

// A lost receipt may already have marked messages through this exact scope.
// Retain that observation across remounts, without retaining proofs or messages.
const uncertain = new WeakMap<CoreClient, Set<string>>();
export function claimOpenRead(client: CoreClient, thread: ThreadKey) {
  let scopes = uncertain.get(client);
  if (!scopes) {
    scopes = new Set();
    uncertain.set(client, scopes);
  }
  const key = threadId(thread);
  if (scopes.has(key) || scopes.size >= 256) return null;
  scopes.add(key);
  return (unknown: boolean) => { if (!unknown) scopes.delete(key); };
}
