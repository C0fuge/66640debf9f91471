import assert from "node:assert/strict";
import test from "node:test";
import type { CoreChange, CoreClient, HistoryPage, Message, SearchHit, SearchPage, SearchRequest, ThreadKey } from "../src/core";
import { cachedDateCutoff, cachedSearch, snippetParts, validCachedHistory, validHighlights, validSearchPage, watchCachedSearch } from "../src/components/thread/cachedSearch";
import { createClient } from "../src/core/adapters/client";

const thread: ThreadKey = { accountId: "fixture", chatId: "chat", topicId: null };
const hit = (id = "message", topicId: string | null = null): SearchHit => ({ thread: { ...thread, topicId }, messageId: id, sentAt: "0", snippet: "A😀 <script> literal", snippetHighlights: [{ offset: 1, length: 2 }] });
const page = (hits = [hit()], nextOffset: number | null = null): SearchPage => ({ hits, nextOffset, context: "original-session", invalidFilters: [] });
const message: Message = { rowKey: "55", messageId: "message", topicId: null, direction: "in", sentAt: "0", senderName: "Sender",
  text: "Actual cached body", entities: [], mediaKind: null, edited: false, deleted: false, delivery: null, replyTo: null };
const history = (): HistoryPage => ({ target: "message", ownerContext: { accountId: "fixture", sessionId: "session", contextToken: "owner" },
  items: [{ kind: "message", message: { ...message } }], moreOlder: true, moreNewer: true });
const core = (methods: Partial<CoreClient>) => methods as CoreClient;
const tick = async () => { for (let index = 0; index < 8; ++index) await Promise.resolve(); };

test("session pages require original token, scope, advancing offset, exact observations and safe UTF16", () => {
  assert.equal(validSearchPage(page(), thread, 0, null), true);
  assert.equal(validSearchPage(page([hit("message", "topic")]), thread, 0, null), true);
  for (const value of [{ ...page(), context: null }, { ...page(), invalidFilters: null }, { ...page(), context: "other" },
    { ...page(), hits: [hit(), hit()] }, { ...page(), nextOffset: 1 }, { ...page(), hits: [{ ...hit(), thread: { ...thread, accountId: "other" } }] }]) {
    assert.equal(validSearchPage(value, thread, 0, "original-session"), false);
  }
  assert.equal(validHighlights([{ offset: 2, length: 1 }], "A😀"), false);
  assert.equal(validHighlights([{ offset: 1, length: 1 }], "A😀"), false);
  assert.equal(validHighlights([{ offset: 0, length: 3 }, { offset: 2, length: 1 }], "A😀"), false);
  assert.deepEqual(snippetParts("A😀 <x>", [{ offset: 1, length: 2 }]), [{ text: "A", match: false }, { text: "😀", match: true }, { text: " <x>", match: false }]);
});
test("exact cached opening requires real target row, scope and owner; snippets cannot become rows", () => {
  assert.equal(validCachedHistory(history(), thread, "message"), true);
  for (const value of [{ ...history(), target: null }, { ...history(), items: [] }, { ...history(), ownerContext: null },
    { ...history(), items: [{ kind: "message", message: hit() }] }, { ...history(), items: [history().items[0], history().items[0]] },
    { ...history(), ownerContext: { ...history().ownerContext, accountId: "other" } },
    { ...history(), items: [{ kind: "message", message: { ...message, poll: { options: null } } }] }]) assert.equal(validCachedHistory(value, thread, "message"), false);
  assert.equal(validCachedHistory(history(), { ...thread, topicId: "topic" }, "message"), false);
});
test("explicit sessions preserve numeric offsets, raw query, timezone and original context for whole-chat opening", async () => {
  const requests: unknown[] = [], opens: unknown[] = [];
  const session = cachedSearch(core({ search: async params => { requests.push(params); return page([hit("message", "topic")], params.offset === 0 ? 32 : null); },
    openCachedMessage: async params => { opens.push(params); return history(); } }), thread);
  session.configure(" literal before:bad "); await session.read(true); await session.read(false);
  assert.equal(session.snapshot().items.length, 1, "successive offset snapshots are de-duplicated");
  assert.equal((requests[0] as { context: unknown }).context, null); assert.equal((requests[1] as { context: unknown }).context, "original-session");
  assert.equal((requests[1] as { offset: number }).offset, 32); assert.equal((requests[1] as { query: string }).query, " literal before:bad ");
  assert.ok(await session.open(session.snapshot().items[0]));
  assert.deepEqual(opens, [{ thread, messageId: "message", limit: 50, context: "original-session" }]);
});
test("date browsing keeps its exclusive next-day cutoff throughout the cached session", async () => {
  for (const invalid of ["", "2025-02-29", "2024-2-29", "1969-12-31", "9999-12-31"]) assert.equal(cachedDateCutoff(invalid), null);
  const cutoff = cachedDateCutoff("2024-02-29")!;
  assert.equal(cutoff.query, "before:2024-03-01");
  assert.equal(Date.UTC(2024, 2, 1) - cutoff.utcOffsetMinutes * 60_000, new Date(2024, 2, 1).getTime());
  const requests: SearchRequest[] = [];
  const session = cachedSearch(core({ search: async params => {
    requests.push(params);
    return page([hit()], params.offset === 0 ? 32 : null);
  } }), thread);
  session.configure(cutoff.query, cutoff.utcOffsetMinutes);
  await session.read(true);
  await session.read(false);
  assert.deepEqual(requests.map(({ query, utcOffsetMinutes, context }) => ({ query, utcOffsetMinutes, context })), [
    { ...cutoff, context: null }, { ...cutoff, context: "original-session" },
  ]);
  session.configure(cutoff.query);
  assert.equal(session.snapshot().canOpen, false, "switching back to the ordinary query revokes date results");
});
test("eight pages cap even when all results duplicate; continuation failure requires a new search", async () => {
  let calls = 0;
  const session = cachedSearch(core({ search: async params => { ++calls; return page([hit()], params.offset + 32); } }), thread);
  session.configure("saved"); await session.read(true); for (let index = 0; index < 12; ++index) await session.read(false);
  assert.equal(calls, 8); assert.equal(session.snapshot().capped, true); assert.equal(session.snapshot().items.length, 1);
  const failed = cachedSearch(core({ search: async params => { if (params.context) throw { code: "conflict" }; return page([hit()], 32); } }), thread);
  failed.configure("saved"); await failed.read(true); await failed.read(false); assert.equal(failed.snapshot().stale, true);
  assert.equal(await failed.open(failed.snapshot().items[0]), null);
});
test("query/close invalidation rejects late replies while actual pending admission stays occupied", async () => {
  let release!: (value: SearchPage) => void, calls = 0;
  const session = cachedSearch(core({ search: async () => { ++calls; return new Promise(resolve => { release = resolve; }); } }), thread);
  session.configure("old"); const pending = session.read(true); session.configure("new");
  await session.read(true); assert.equal(calls, 1); assert.equal(session.snapshot().busy, true);
  release(page()); await pending; assert.equal(session.snapshot().busy, false); assert.deepEqual(session.snapshot().items, []);
});
test("late or failed exact open does not replace history and never retries without original token", async () => {
  let release!: (value: HistoryPage) => void, calls = 0;
  const session = cachedSearch(core({ search: async () => page(), openCachedMessage: async params => { ++calls; assert.equal(params.context, "original-session"); return new Promise(resolve => { release = resolve; }); } }), thread);
  session.configure("saved"); await session.read(true); const pending = session.open(session.snapshot().items[0]); session.invalidate();
  assert.equal(session.snapshot().busy, true); release(history()); assert.equal(await pending, null); assert.equal(calls, 1);
});
test("watch must settle before reads, rejects subscriptions, handles lifecycle not locale, and disposes late listeners", async () => {
  let subscribe!: (value: () => void) => void, event!: (value: CoreChange) => void, calls = 0, stopped = 0;
  const client = core({ search: async () => { ++calls; return page(); }, subscribe: listener => { event = listener; return new Promise(resolve => { subscribe = resolve; }); } });
  const session = cachedSearch(client, thread), watcher = watchCachedSearch(client, thread, session, () => {});
  session.configure("saved"); await watcher.read(true); assert.equal(calls, 0); subscribe(() => { ++stopped; }); await tick();
  await watcher.read(true); event({ kind: "preferences" }); assert.equal(session.snapshot().loaded, true);
  event({ kind: "account", accountId: "other" }); assert.equal(session.snapshot().loaded, true);
  event({ kind: "account", accountId: "fixture" }); assert.equal(session.snapshot().loaded, false);
  watcher.dispose(); assert.equal(stopped, 1);
  const rejected = watchCachedSearch(core({ search: async () => { ++calls; return page(); }, subscribe: async () => { throw Error("secret"); } }), thread, session, () => {});
  await tick(); await rejected.read(true); assert.equal(rejected.snapshot().failed, true); assert.equal(calls, 1); rejected.dispose();
});
test("empty and oversized queries issue no request; diagnostics remain literal observations", async () => {
  let calls = 0;
  const session = cachedSearch(core({ search: async () => { ++calls; return { ...page(), invalidFilters: ["before:<script>"] }; } }), thread);
  session.configure("  "); await session.read(true); session.configure("😀".repeat(1025)); await session.read(true); assert.equal(calls, 0);
  session.configure("before:<script> saved"); await session.read(true); assert.deepEqual(session.snapshot().invalidFilters, ["before:<script>"]);
});
test("disposed watch still notifies actual settlement so a reopened shared session releases busy UI", async () => {
  let release!: (value: SearchPage) => void, renders = 0;
  const client = core({ search: async () => new Promise(resolve => { release = resolve; }), subscribe: async () => () => {} });
  const session = cachedSearch(client, thread), first = watchCachedSearch(client, thread, session, () => { ++renders; });
  await tick(); session.configure("saved"); const pending = first.read(true); first.dispose();
  const second = watchCachedSearch(client, thread, session, () => { ++renders; }); await tick();
  assert.equal(session.snapshot().busy, true); const before = renders; release(page()); await pending;
  assert.equal(session.snapshot().busy, false); assert.equal(renders, before + 1); assert.equal(session.snapshot().loaded, false); second.dispose();
});
test("adapter preserves optional context presence and cache read transport failures are never mutation uncertainty", async () => {
  const requests: unknown[] = [];
  const client = createClient(async request => { requests.push(request); return { ok: true, value: page() }; }, async () => () => {});
  const params = { thread, query: "saved", offset: 0, limit: 32, utcOffsetMinutes: 0 };
  await client.search(params); await client.search({ ...params, context: null });
  assert.equal(Object.hasOwn((requests[0] as { params: object }).params, "context"), false);
  assert.equal(Object.hasOwn((requests[1] as { params: object }).params, "context"), true);
  const failed = createClient(async () => { throw Error("private transport"); }, async () => () => {});
  await assert.rejects(failed.openCachedMessage({ thread, messageId: "message", limit: 50, context: "original-session" }), cause => {
    assert.equal((cause as { outcomeUnknown?: boolean }).outcomeUnknown, undefined); return true;
  });
});

test("MAX date sample is detached, bounded by the selected cutoff, and remains stale after invalidation", async () => {
  const cutoff = cachedDateCutoff("2024-02-29")!;
  const end = Date.parse(cutoff.query.slice("before:".length)) - cutoff.utcOffsetMinutes * 60_000;
  const beforeAt = new Date(end).toISOString();
  const requests: unknown[] = [];
  const preview = { thread, beforeAt, historyGeneration: "1:0",
    items: [{ messageId: "max:1", sentAt: String(end - 1), text: "<script>", senderName: null, hasAttachment: false }] };
  let release!: (value: typeof preview) => void;
  const session = cachedSearch(core({ sampleHistoryBefore: async params => {
    requests.push(params);
    return new Promise(resolve => { release = resolve; });
  } }), thread);
  const old = session.sampleBefore(beforeAt);
  session.invalidateSample();
  assert.equal(session.snapshot().busy, true);
  await session.sampleBefore(beforeAt);
  release(preview);
  await old;
  assert.equal(session.snapshot().sample, null);
  const current = session.sampleBefore(beforeAt);
  release(preview);
  await current;
  assert.deepEqual(session.snapshot().sample, preview);
  assert.deepEqual(session.snapshot().items, []);
  assert.equal(session.snapshot().canOpen, false);
  assert.equal(session.snapshot().more, false);
  const equalBoundary = session.sampleBefore(beforeAt);
  release({ ...preview, items: [{ ...preview.items[0], sentAt: String(end) }] });
  await equalBoundary;
  assert.equal(session.snapshot().sample, null);
  assert.deepEqual(requests, [{ thread, beforeAt }, { thread, beforeAt }, { thread, beforeAt }]);
});
