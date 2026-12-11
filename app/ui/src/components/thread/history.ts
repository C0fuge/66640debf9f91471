import type { Locale } from "../../i18n";
import type { HistoryItem, HistoryPage } from "../../core";

export const pageSize = 50;
export function historyKey(item: HistoryItem) {
  return item.kind === "gap" ? "gap:" + item.gapId : "message:" + item.message.rowKey;
}

export function distinctItems(items: HistoryItem[]) {
  const seen = new Set<string>();
  return items.filter(item => {
    const key = historyKey(item);
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

// An older page owns its leading gap. The old leading marker may have
// disappeared while the service crossed the boundary to fetch this page.
export function prependPage(older: HistoryPage, current: HistoryItem[]) {
  const firstMessage = current.findIndex(item => item.kind === "message");
  return distinctItems([...older.items, ...(firstMessage < 0 ? [] : current.slice(firstMessage))]);
}

export function messageDate(millis: string, locale: Locale = "en") {
  if (!/^-?\d+$/.test(millis)) return null;
  const date = new Date(Number(millis));
  if (!Number.isFinite(date.getTime())) return null;
  const language = locale === "ru" ? "ru-RU" : "en-US";
  return { day: new Intl.DateTimeFormat(language, { year: "numeric", month: "long", day: "numeric" }).format(date),
    time: new Intl.DateTimeFormat(language, { hour: "2-digit", minute: "2-digit" }).format(date), iso: date.toISOString() };
}

export function unreadStart(items: HistoryItem[], count: number) {
  if (!Number.isSafeInteger(count) || count < 1) return null;
  let oldest: string | null = null;
  for (let index = items.length - 1; index >= 0; --index) {
    const item = items[index];
    if (item.kind === "gap") break;
    const message = item.message;
    if (message.direction !== "in" || message.deleted || message.messageId.startsWith("local:")) continue;
    oldest = historyKey(item);
    if (--count === 0) return { key: oldest, partial: false };
  }
  return oldest === null ? null : { key: oldest, partial: true };
}

// The projection only supplies a group marker for actual cached Telegram media.
// A gap, different topic/sender, or ordinary message closes the observed run.
export function groupHistoryRows<T extends { item: HistoryItem; day: string | null; unread?: boolean }>(rows: T[]): T[][] {
  const groups: T[][] = [];
  for (const row of rows) {
    const current = groups.at(-1);
    const previous = current?.at(-1)?.item;
    if (current && previous?.kind === "message" && row.item.kind === "message" && !row.day && !row.unread) {
      const before = previous.message;
      const after = row.item.message;
      if (!before.serviceAction && !after.serviceAction && before.groupedId && before.groupedId === after.groupedId
        && before.topicId === after.topicId && before.direction === after.direction
        && before.senderName === after.senderName && current.length < 10) {
        current.push(row);
        continue;
      }
    }
    groups.push([row]);
  }
  return groups;
}
