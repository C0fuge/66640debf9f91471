import type { CoreClient, HistoryPage, HistorySample, SearchHit, SearchPage, SearchSessionRequest, ThreadKey, Utf16Span } from "../../core";
import { isObject } from "../../core/adapters/client";
import { isReactionSnapshot } from "./reactions";
import { failureText } from "./shared";

const bytes = (value: string) => new TextEncoder().encode(value).length;
const opaque = (value: unknown, max = 256): value is string => typeof value === "string" && value.length > 0 && bytes(value) <= max;
const text = (value: unknown) => value === null || typeof value === "string";
const uint = (value: unknown): value is string => typeof value === "string" && /^(0|[1-9]\d{0,19})$/.test(value) && BigInt(value) <= 18446744073709551615n;
const millis = (value: unknown): value is string => typeof value === "string" && /^(0|-?[1-9]\d{0,18})$/.test(value)
  && BigInt(value) >= -9223372036854775808n && BigInt(value) <= 9223372036854775807n;
function boundary(value: string, offset: number) {
  return offset === 0 || offset === value.length || !(value.charCodeAt(offset - 1) >= 0xd800 && value.charCodeAt(offset - 1) <= 0xdbff
    && value.charCodeAt(offset) >= 0xdc00 && value.charCodeAt(offset) <= 0xdfff);
}
export function validHighlights(value: unknown, source: string): value is Utf16Span[] {
  if (!Array.isArray(value)) return false;
  let end = 0;
  return value.every(span => {
    if (!isObject(span) || !Number.isSafeInteger(span.offset) || !Number.isSafeInteger(span.length)) return false;
    const start = Number(span.offset), length = Number(span.length), next = start + length;
    if (start < end || length <= 0 || next > source.length || !boundary(source, start) || !boundary(source, next)) return false;
    end = next; return true;
  });
}
export function snippetParts(source: string, spans: Utf16Span[]) {
  const parts: { text: string; match: boolean }[] = [];
  let end = 0;
  for (const span of spans) {
    if (span.offset > end) parts.push({ text: source.slice(end, span.offset), match: false });
    end = span.offset + span.length;
    parts.push({ text: source.slice(span.offset, end), match: true });
  }
  if (end < source.length) parts.push({ text: source.slice(end), match: false });
  return parts;
}
const inScope = (value: unknown, scope: ThreadKey) => isObject(value) && value.accountId === scope.accountId && value.chatId === scope.chatId
  && (value.topicId === null || opaque(value.topicId)) && (scope.topicId === null || value.topicId === scope.topicId);
export function validSearchPage(value: unknown, scope: ThreadKey, offset: number, context: string | null): value is SearchPage & { context: string; invalidFilters: string[] } {
  if (!isObject(value) || !opaque(value.context, 4096) || context !== null && value.context !== context
    || !(value.nextOffset === null || value.nextOffset === offset + 32)
    || !Array.isArray(value.invalidFilters) || !value.invalidFilters.every(item => typeof item === "string")
    || !Array.isArray(value.hits) || value.hits.length > 32) return false;
  const ids = new Set<string>();
  return value.hits.every(hit => {
    if (!isObject(hit) || !inScope(hit.thread, scope) || !opaque(hit.messageId) || !millis(hit.sentAt)
      || typeof hit.snippet !== "string" || !validHighlights(hit.snippetHighlights, hit.snippet)) return false;
    const key = JSON.stringify([hit.thread, hit.messageId]);
    if (ids.has(key)) return false;
    ids.add(key); return true;
  });
}
function entities(value: unknown) {
  return Array.isArray(value) && value.every(entity => isObject(entity) && typeof entity.type === "string"
    && Number.isSafeInteger(entity.offset) && Number(entity.offset) >= 0 && Number.isSafeInteger(entity.length) && Number(entity.length) >= 0
    && ["url", "userId", "language", "customEmojiId"].every(key => entity[key] === undefined || typeof entity[key] === "string")
    && (entity.collapsed === undefined || typeof entity.collapsed === "boolean"));
}
function attachment(value: unknown) {
  return value === undefined || value === null || isObject(value) && typeof value.kind === "string" && text(value.name) && text(value.mime)
    && (value.bytes === null || uint(value.bytes)) && typeof value.hasSpoiler === "boolean"
    && ["width", "height", "durationSeconds"].every(key => value[key] === null || Number.isSafeInteger(value[key]) && Number(value[key]) >= 0);
}
function poll(value: unknown) {
  return value === undefined || value === null || isObject(value) && text(value.id) && typeof value.question === "string"
    && Array.isArray(value.options) && value.options.every(option => isObject(option) && opaque(option.id) && typeof option.text === "string"
      && (option.votes === null || uint(option.votes)) && ["chosen", "correct"].every(key => option[key] === null || typeof option[key] === "boolean"))
    && (value.totalVoters === null || uint(value.totalVoters)) && ["closed", "multiple", "quiz", "anonymous"].every(key => typeof value[key] === "boolean")
    && (value.closeAt === null || millis(value.closeAt)) && text(value.solution) && entities(value.solutionEntities);
}
// A search snippet never becomes a Message. Only a complete, scoped History page
// with its genuine ownerContext can replace the ordinary history window.
export function validCachedHistory(value: unknown, scope: ThreadKey, messageId: string): value is HistoryPage {
  if (!isObject(value) || value.target !== messageId || typeof value.moreOlder !== "boolean" || typeof value.moreNewer !== "boolean"
    || !isObject(value.ownerContext) || value.ownerContext.accountId !== scope.accountId
    || !opaque(value.ownerContext.sessionId) || !opaque(value.ownerContext.contextToken)
    || !Array.isArray(value.items) || value.items.length > 202) return false;
  let matches = 0;
  const keys = new Set<string>(), ids = new Set<string>();
  return value.items.every(item => {
    if (!isObject(item)) return false;
    if (item.kind === "gap") return opaque(item.gapId);
    if (item.kind !== "message" || !isObject(item.message)) return false;
    const message = item.message;
    if (!opaque(message.rowKey) || !opaque(message.messageId) || keys.has(message.rowKey) || ids.has(message.messageId)
      || !(message.topicId === null || opaque(message.topicId)) || scope.topicId !== null && message.topicId !== scope.topicId
      || !millis(message.sentAt) || !["in", "out"].includes(String(message.direction)) || !text(message.senderName) || !text(message.text)
      || !text(message.mediaKind) || !text(message.delivery) || typeof message.edited !== "boolean" || typeof message.deleted !== "boolean"
      || !entities(message.entities) || !attachment(message.attachment) || !poll(message.poll)
      || !(message.replyTo === null || isObject(message.replyTo) && opaque(message.replyTo.messageId) && (message.replyTo.chatId === null || opaque(message.replyTo.chatId)))
      || !(message.reactions === undefined || message.reactions === null || isReactionSnapshot(message.reactions))
      || !(message.isPinned === undefined || typeof message.isPinned === "boolean")) return false;
    keys.add(message.rowKey); ids.add(message.messageId);
    if (message.messageId === messageId) ++matches;
    return true;
  }) && matches === 1;
}

export function cachedDateCutoff(date: string) {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(date)) return null;
  const next = new Date(`${date}T00:00:00Z`);
  if (!Number.isFinite(next.getTime()) || next.getUTCFullYear() < 1970 || next.toISOString().slice(0, 10) !== date) return null;
  next.setUTCDate(next.getUTCDate() + 1);
  if (next.getUTCFullYear() > 9999) return null;
  const utcMidnight = next.getTime();
  const localBoundary = new Date(next.getUTCFullYear(), next.getUTCMonth(), next.getUTCDate());
  let end = localBoundary.getTime();
  if (localBoundary.getDate() !== next.getUTCDate() || localBoundary.getHours() || localBoundary.getMinutes() || localBoundary.getSeconds()) {
    // Date shifts an invalid midnight forward by the entire clock change.
    // Find the actual start of the day when that shift lands inside it.
    let before = end - 172_800_000;
    while (end - before > 1) {
      const midpoint = before + Math.floor((end - before) / 2);
      const local = new Date(midpoint);
      const day = Date.UTC(local.getFullYear(), local.getMonth(), local.getDate());
      if (day >= utcMidnight) end = midpoint;
      else before = midpoint;
    }
  }
  const utcOffsetMinutes = (utcMidnight - end) / 60_000;
  if (!Number.isInteger(utcOffsetMinutes) || Math.abs(utcOffsetMinutes) > 1440) return null;
  return { query: `before:${next.toISOString().slice(0, 10)}`, utcOffsetMinutes };
}

function validSample(value: unknown, scope: ThreadKey, beforeAt: string): value is HistorySample {
  if (!isObject(value) || !isObject(value.thread) || !inScope(value.thread, scope) || value.thread.topicId !== null
    || value.beforeAt !== beforeAt || !Array.isArray(value.items) || value.items.length > 100) return false;
  const boundary = BigInt(Date.parse(beforeAt));
  const ids = new Set<string>();
  return value.items.every(item => {
    if (!isObject(item) || !opaque(item.messageId) || ids.has(item.messageId)
      || !millis(item.sentAt) || BigInt(item.sentAt) >= boundary || !text(item.text) || !text(item.senderName)
      || typeof item.hasAttachment !== "boolean") return false;
    ids.add(item.messageId);
    return true;
  });
}

export function cachedSearch(client: CoreClient, scope: ThreadKey) {
  let epoch = 0, pages = 0, query = "", zone = 0, context: string | null = null, offset: number | null = null;
  let dateZone: number | undefined;
  let items: SearchHit[] = [], invalidFilters: string[] = [], busy = false, loaded = false, stale = false, notice = "";
  let sampleEpoch = 0, sample: HistorySample | null = null, sampleNotice = "", sampling = false;
  function invalidateSample() { ++sampleEpoch; sample = null; sampleNotice = ""; }
  const snapshot = () => ({ sample, sampleNotice, sampling, query, dateFiltered: dateZone !== undefined, items, invalidFilters, busy, loaded, stale, notice, pages,
    capped: pages >= 8, more: offset !== null && pages < 8, canOpen: loaded && !stale && !busy });
  function invalidate(reason = "Saved messages changed. Search again.") {
    invalidateSample();
    ++epoch; pages = 0; items = []; invalidFilters = []; context = null; offset = null; loaded = false; stale = true; notice = reason;
    // Do not release admission while a superseded actual request is pending.
  }
  return {
    snapshot, invalidate, invalidateSample,
    configure(value: string, utcOffsetMinutes?: number) {
      if (value !== query || utcOffsetMinutes !== dateZone) {
        query = value;
        dateZone = utcOffsetMinutes;
        invalidate("");
      }
    },
    async read(reset: boolean) {
      if (busy || bytes(query) > 4096 || !reset && (!snapshot().more || stale)) return;
      if (!query.trim()) { invalidate(""); return; }
      const original = ++epoch, submitted = query;
      if (reset) { pages = 0; items = []; invalidFilters = []; context = null; offset = null; loaded = false; zone = dateZone ?? -new Date().getTimezoneOffset(); }
      const requested = reset ? null : context, requestedOffset = reset ? 0 : offset!;
      busy = true; notice = "";
      try {
        const request: SearchSessionRequest = { thread: scope, query: submitted, offset: requestedOffset, limit: 32, utcOffsetMinutes: zone, context: requested };
        const page = await client.search(request);
        if (original !== epoch) return;
        if (!validSearchPage(page, scope, requestedOffset, requested)) throw { code: "internal" };
        const seen = new Set(items.map(hit => JSON.stringify([hit.thread.topicId, hit.messageId])));
        items = [...items, ...page.hits.filter(hit => { const key = JSON.stringify([hit.thread.topicId, hit.messageId]); if (seen.has(key)) return false; seen.add(key); return true; })];
        ++pages; context = page.context; offset = pages >= 8 ? null : page.nextOffset; invalidFilters = page.invalidFilters; loaded = true; stale = false;
      } catch (cause) { if (original === epoch) { stale = true; notice = failureText(cause); } }
      finally { busy = false; }
    },
    async sampleBefore(beforeAt: string) {
      if (busy || scope.topicId !== null || !client.sampleHistoryBefore
        || !Number.isSafeInteger(Date.parse(beforeAt)) || Date.parse(beforeAt) <= 0) return;
      invalidateSample();
      const original = sampleEpoch;
      busy = true;
      sampling = true;
      try {
        const value = await client.sampleHistoryBefore({ thread: scope, beforeAt });
        if (original !== sampleEpoch) return;
        if (!validSample(value, scope, beforeAt)) throw { code: "internal" };
        sample = value;
      } catch (cause) {
        if (original === sampleEpoch) sampleNotice = failureText(cause);
      } finally {
        busy = false;
        sampling = false;
      }
    },
    async open(hit: SearchHit): Promise<HistoryPage | null> {
      if (!snapshot().canOpen || !context || !items.includes(hit)) return null;
      const original = epoch, originalContext = context;
      busy = true; notice = "";
      try {
        const page = await client.openCachedMessage({ thread: scope, messageId: hit.messageId, limit: 50, context: originalContext });
        if (original !== epoch) return null;
        if (!validCachedHistory(page, scope, hit.messageId)) throw { code: "internal" };
        return page;
      } catch (cause) { if (original === epoch) { stale = true; notice = failureText(cause); } return null; }
      finally { busy = false; }
    },
  };
}

export function watchCachedSearch(client: CoreClient, scope: ThreadKey, session: ReturnType<typeof cachedSearch>, changed: () => void) {
  let disposed = false, watching = false, failed = false, stop: (() => void) | undefined;
  void (async () => {
    try {
      const unsubscribe = await client.subscribe(change => {
        if (!disposed && (change.kind === "reset" || change.kind === "inventory" || change.kind === "storageUnavailable"
          || change.kind === "account" && change.accountId === scope.accountId
          || (change.kind === "topics" || change.kind === "historyClear") && change.accountId === scope.accountId && change.chatId === scope.chatId)) {
          session.invalidate(); changed();
        }
      });
      if (disposed) { unsubscribe(); return; }
      stop = unsubscribe; watching = true; changed();
    } catch { if (!disposed) { failed = true; session.invalidate(); changed(); } }
  })();
  return {
    snapshot: () => ({ watching, failed }),
    // Settlement also rerenders a reopened panel sharing this session, even if
    // the watcher that admitted the old request has since been disposed.
    async read(reset: boolean) { if (disposed || !watching) return; const pending = session.read(reset); changed(); await pending; changed(); },
    async open(hit: SearchHit) { if (disposed || !watching) return null; const pending = session.open(hit); changed(); const page = await pending; changed(); return disposed ? null : page; },
    async sampleBefore(beforeAt: string) { if (disposed || !watching) return; const pending = session.sampleBefore(beforeAt); changed(); await pending; changed(); },
    dispose() { disposed = true; watching = false; session.invalidate(); stop?.(); },
  };
}
