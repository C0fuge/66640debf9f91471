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
