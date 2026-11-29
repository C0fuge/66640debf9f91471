import type { CoreClient, PinnedPage, PinnedPreview, ThreadKey } from "../../core";
import { failureText } from "./shared";

const object = (value: unknown): value is Record<string, unknown> => value !== null && typeof value === "object" && !Array.isArray(value);
const nullableText = (value: unknown) => value === null || typeof value === "string";
const id = (value: unknown): value is string => typeof value === "string" && value.length > 0
  && new TextEncoder().encode(value).length <= 256;
const optionalText = (value: unknown) => value === undefined || typeof value === "string";
const optionalBoolean = (value: unknown) => value === undefined || typeof value === "boolean";
const nullableNumber = (value: unknown) => value === null || typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
function decimal(value: unknown, signed: boolean): value is string {
  if (typeof value !== "string" || !(signed ? /^-?(0|[1-9]\d{0,18})$/ : /^(0|[1-9]\d{0,19})$/).test(value)) return false;
  const number = BigInt(value);
  return signed ? number >= -9223372036854775808n && number <= 9223372036854775807n : number <= 18446744073709551615n;
}
function attachment(value: unknown) {
  return value === null || object(value) && typeof value.kind === "string" && nullableText(value.name)
    && nullableText(value.mime) && (value.bytes === null || decimal(value.bytes, false))
    && nullableNumber(value.width) && nullableNumber(value.height) && nullableNumber(value.durationSeconds)
    && typeof value.hasSpoiler === "boolean";
}
export function validPinnedPage(value: unknown, thread: ThreadKey): value is PinnedPage {
  if (!object(value) || !object(value.thread) || value.thread.accountId !== thread.accountId
    || value.thread.chatId !== thread.chatId || value.thread.topicId !== thread.topicId
    || !Array.isArray(value.items) || value.items.length > 32 || !(value.nextCursor === null || typeof value.nextCursor === "string"
      && value.nextCursor.length > 0 && new TextEncoder().encode(value.nextCursor).length <= 4096)) return false;
  return value.items.every(item => object(item) && id(item.messageId) && !item.messageId.startsWith("local:")
    && (item.topicId === null || id(item.topicId)) && (thread.topicId === null || item.topicId === thread.topicId)
    && (item.direction === "in" || item.direction === "out") && decimal(item.sentAt, true)
    && nullableText(item.text) && nullableText(item.senderName) && nullableText(item.mediaKind)
    && attachment(item.attachment)
    && Array.isArray(item.entities) && item.entities.every(entity => object(entity) && typeof entity.type === "string"
      && Number.isSafeInteger(entity.offset) && Number(entity.offset) >= 0 && Number.isSafeInteger(entity.length) && Number(entity.length) >= 0
      && optionalText(entity.url) && optionalText(entity.userId) && optionalText(entity.language)
      && optionalText(entity.customEmojiId) && optionalBoolean(entity.collapsed)));
}

export function pinnedPages(client: CoreClient, thread: ThreadKey) {
  let items: PinnedPreview[] = [], cursor: string | null = null, pages = 0, epoch = 0;
  let busy = false, loaded = false, stale = false, notice = "";
  const cursors = new Set<string>();
  const snapshot = () => ({ items, busy, loaded, notice, stale,
    more: cursor !== null, capped: cursor !== null && (pages >= 8 || items.length >= 256),
    canLoad: loaded && !busy && !stale && cursor !== null && pages < 8 && items.length < 256 });
  return {
    snapshot,
    invalidate() {
      ++epoch; busy = false; stale = true; loaded = false; items = []; cursor = null; pages = 0; cursors.clear();
      notice = "The account changed. Refresh pinned messages.";
    },
    async read(reset: boolean) {
      if (busy || !reset && !snapshot().canLoad) return;
      const original = ++epoch;
      const previous = reset ? [] : items;
      const requested = reset ? null : cursor;
      busy = true; notice = "";
      try {
        const page = await client.listPinnedMessages({ thread, limit: 32, cursor: requested });
        if (original !== epoch) return;
        if (!validPinnedPage(page, thread)) throw { code: "internal" };
        const keys = new Set(previous.map(item => item.messageId));
        for (const item of page.items) {
          if (keys.has(item.messageId)) throw { code: "conflict" };
          keys.add(item.messageId);
        }
        if (page.nextCursor !== null && (page.nextCursor === requested || !reset && cursors.has(page.nextCursor))) throw { code: "conflict" };
        if (reset) cursors.clear();
        if (page.nextCursor !== null) cursors.add(page.nextCursor);
        items = [...previous, ...page.items]; cursor = page.nextCursor;
        pages = reset ? 1 : pages + 1; loaded = true; stale = false;
      } catch (cause) {
        if (original === epoch) { notice = failureText(cause) + " Refresh pinned messages before loading more."; stale = true; }
      } finally { if (original === epoch) busy = false; }
    },
  };
}
