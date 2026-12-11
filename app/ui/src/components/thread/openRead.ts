import type { CoreClient, ReplySelection, ThreadKey } from "../../core";
import { threadId } from "./shared";

export interface ReadOnOpen {
  readonly thread: ThreadKey;
  readonly preferenceCurrent: () => boolean;
  used: boolean;
  cancelled: boolean;
}

const dialogSelector = 'dialog[open], [role="dialog"][aria-modal="true"]';
const visibleDialog = () => Array.from(document.querySelectorAll<HTMLElement>(dialogSelector))
  .some(dialog => dialog.getClientRects().length > 0);

export function visibleConversation(viewport: HTMLElement | null) {
  return !!viewport?.getClientRects().length && document.visibilityState === "visible" && document.hasFocus() && !visibleDialog()
    && !viewport.closest(".thread-pane")?.querySelector(".cached-search-panel");
}

export function watchOpenReadVisibility(revoke: () => void) {
  const hidden = () => { if (document.visibilityState !== "visible") revoke(); };
  const observer = new MutationObserver(changes => {
    if (visibleDialog() || changes.some(change => change.target instanceof HTMLDialogElement
      && change.attributeName === "open" && change.oldValue !== null)) revoke();
  });
  observer.observe(document.body, { subtree: true, childList: true, attributeFilter: ["open"], attributeOldValue: true });
  window.addEventListener("blur", revoke);
  document.addEventListener("visibilitychange", hidden);
  return () => {
    observer.disconnect();
    window.removeEventListener("blur", revoke);
    document.removeEventListener("visibilitychange", hidden);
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

export async function paintedReadTarget(current: () => boolean, target: () => boolean) {
  return new Promise<boolean>(resolve => {
    let frame = 0;
    const finish = (visible: boolean) => {
      clearTimeout(timeout);
      cancelAnimationFrame(frame);
      resolve(visible);
    };
    const timeout = setTimeout(() => finish(false), 350);
    frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() => finish(current() && target()));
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
