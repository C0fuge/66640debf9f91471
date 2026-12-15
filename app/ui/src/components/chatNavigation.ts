import type { ChatSummary } from "../core";

export function chatStep(rows: ChatSummary[], current: string | null, direction: 1 | -1, unreadOnly: boolean, key = (row: ChatSummary) => row.thread.chatId) {
  const selected = rows.findIndex(row => key(row) === current);
  const from = selected >= 0 ? selected : direction > 0 ? -1 : rows.length;
  for (let index = from + direction; index >= 0 && index < rows.length; index += direction) {
    const row = rows[index];
    if (!unreadOnly || row.unreadCount > 0 || row.markedUnread) return index;
  }
  return -1;
}

export function chatStepKey(event: KeyboardEvent): { direction: 1 | -1; unreadOnly: boolean } | null {
  if (event.defaultPrevented || event.isComposing || event.metaKey) return null;
  if (event.ctrlKey && !event.altKey) {
    if (event.key === "Tab") return { direction: event.shiftKey ? -1 : 1, unreadOnly: false };
    if (!event.shiftKey && event.key === "PageDown") return { direction: 1, unreadOnly: false };
    if (!event.shiftKey && event.key === "PageUp") return { direction: -1, unreadOnly: false };
  }
  if (event.altKey && !event.ctrlKey && !event.shiftKey) {
    if (event.key === "ArrowDown") return { direction: 1, unreadOnly: true };
    if (event.key === "ArrowUp") return { direction: -1, unreadOnly: true };
  }
  return null;
}

export function chatFolderKey(event: KeyboardEvent): number | null {
  if (event.defaultPrevented || event.isComposing || !event.ctrlKey || event.altKey || event.metaKey || event.shiftKey) return null;
  return /^[0-9]$/.test(event.key) ? Number(event.key) : null;
}
