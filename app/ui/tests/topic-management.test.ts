import assert from "node:assert/strict";
import test from "node:test";
import type { AccountSummary, CoreClient, PluginSummary, ThreadKey, TopicPatch, TopicSummary } from "../src/core";
import { TopicManagement, topicColors, topicManagementFor, topicWriteAccess, validTopicId, validTopicTitle } from "../src/components/thread/topicManagement";
import { createClient } from "../src/core/adapters/client";
import { draftFor } from "../src/components/composer/drafts";
const parent: ThreadKey = { accountId: "fixture", chatId: "forum", topicId: null };
const topic = (id = "2", title = "Actual <topic> 😀"): TopicSummary => ({ thread: { ...parent, topicId: id }, title,
  iconEmoji: null, iconCustomEmojiId: null, iconColor: topicColors[0], isGeneral: id === "1", pinned: false, closed: false, hidden: false,
  unreadCount: "9223372036854775807", unreadMentions: "0", unreadReactions: "0", lastMessageAt: "-9223372036854775808", lastMessagePreview: null });
const core = (methods: Partial<CoreClient>) => methods as CoreClient;
const create = { kind: "create" as const, title: "  Literal <new> 😀  ", color: topicColors[0] };
const consume = () => true, current = () => true;

test("native title bytes, Unicode and six fallback colors are exact", () => {
  assert.equal(validTopicTitle("😀".repeat(32)), true); assert.equal(validTopicTitle("😀".repeat(33)), false);
  assert.equal(validTopicTitle("я".repeat(64)), true); assert.equal(validTopicTitle("я".repeat(65)), false);
  for (const title of ["  ", "", "\ud800", "x\udc00"]) assert.equal(validTopicTitle(title), false);
  assert.equal(validTopicTitle(create.title), true);
  assert.deepEqual(topicColors, [0x6fb9f0, 0xffd67e, 0xcb86db, 0x8eee98, 0xff93b2, 0xfb6f5f]);
  for (const id of ["1", "2", "2147483647"]) assert.equal(validTopicId(id), true);
  for (const id of ["0", "01", "-1", "2147483648", "local:2", "2.0"]) assert.equal(validTopicId(id), false);
});
test("capabilities and live account enable affordances without inferring native permission", () => {
  const client = core({ createChatTopic: async () => topic(), editChatTopic: async () => topic(), pinChatTopic: async () => topic() });
  const account = { accountId: "fixture", enabled: true, phase: "running", state: "connected", reconnecting: false } as AccountSummary;
  const plugin = { phase: "running", capabilities: { "topics.manage": true, "topics.pin": true } } as unknown as PluginSummary;
  assert.deepEqual(topicWriteAccess(client, account, plugin, true), { create: true, edit: true, pin: true });
  assert.equal(topicWriteAccess(client, { ...account, enabled: false }, plugin, true).create, false);
  assert.equal(topicWriteAccess(client, account, plugin, false).edit, false);
  assert.equal(topicWriteAccess(client, account, { ...plugin, capabilities: { topics: true } }, true).pin, false);
});
test("create submits literal immutable intent only after consuming proof; success requires explicit Open", async () => {
  const calls: unknown[] = []; let consumed = false;
  const client = core({ createChatTopic: async params => { assert.equal(consumed, true); calls.push(params); return topic("25", params.title); } });
  const manager = new TopicManagement(client, parent); manager.editDraft({ title: create.title, color: create.color });
  await manager.perform(create, "remote-proof", () => { consumed = true; return true; }, current);
  assert.deepEqual(calls, [{ thread: parent, title: create.title, iconColor: create.color, actionContext: "remote-proof" }]);
  assert.equal(manager.snapshot().title, create.title); assert.equal(manager.resultForOpen()?.thread.topicId, "25");
  assert.equal(manager.snapshot().busy, false); manager.invalidate(); assert.equal(manager.resultForOpen(), null);
});
test("missing or consumed proof and malformed action never dispatch; exact false patch is retained", async () => {
  const calls: unknown[] = []; const client = core({ editChatTopic: async params => { calls.push(params); return { ...topic(), closed: false }; }, createChatTopic: async () => { throw Error("must not dispatch"); } });
  const manager = new TopicManagement(client, parent);
  await manager.perform(create, "", consume, current); await manager.perform(create, "proof", () => false, current);
  for (const patch of [{ title: "Valid", closed: false }, {}, { hidden: false }, { closed: null }]) {
    await manager.perform({ kind: "edit", topic: topic(), patch: patch as unknown as TopicPatch }, "proof", consume, current);
  }
  assert.equal(calls.length, 0);
  await manager.perform({ kind: "edit", topic: { ...topic(), closed: true }, patch: { closed: false } }, "proof", consume, current);
  assert.deepEqual(calls, [{ thread: topic().thread, patch: { closed: false }, actionContext: "proof" }]);
});
test("General hide is standalone and coupled native closed state remains observed", async () => {
  const calls: unknown[] = []; const general = topic("1");
  const manager = new TopicManagement(core({ editChatTopic: async params => { calls.push(params); return { ...general, hidden: true, closed: true }; } }), parent);
  await manager.perform({ kind: "edit", topic: general, patch: { hidden: true } }, "proof", consume, current);
  assert.deepEqual(calls, [{ thread: general.thread, patch: { hidden: true }, actionContext: "proof" }]);
  assert.equal(manager.snapshot().result?.topic.closed, true); assert.equal(manager.snapshot().result?.topic.hidden, true);
});
test("matching own-cache notification does not invalidate a pending mutation; hard scope change does", async () => {
  let settle!: (value: TopicSummary) => void, scope = 1;
  const manager = new TopicManagement(core({ createChatTopic: async () => new Promise(resolve => { settle = resolve; }) }), parent);
  const original = scope, pending = manager.perform(create, "proof", consume, () => scope === original);
  // A soft topics event does not change this generation or call invalidate.
  settle(topic("25", create.title)); await pending; assert.equal(manager.resultForOpen()?.thread.topicId, "25");
  const next = manager.perform(create, "proof-2", consume, () => scope === original); ++scope; settle(topic("26", create.title)); await next;
  assert.equal(manager.snapshot().result, null); assert.equal(manager.snapshot().unknownCreate, true);
});
test("disposed same-ID ledger never resurrects old receipt and retains actual busy until settlement", async () => {
  let settle!: (value: TopicSummary) => void, calls = 0;
  const client = core({ createChatTopic: async () => { ++calls; return new Promise(resolve => { settle = resolve; }); } });
  const manager = topicManagementFor(client, parent); manager.editDraft({ title: create.title });
  const pending = manager.perform(create, "proof", consume, current); manager.invalidate();
  const reopened = topicManagementFor(client, { ...parent }); assert.equal(reopened, manager); assert.equal(reopened.snapshot().busy, true);
  await reopened.perform(create, "fresh-proof", consume, current); assert.equal(calls, 1);
  settle(topic("25", create.title)); await pending;
  assert.equal(reopened.snapshot().busy, false); assert.equal(reopened.resultForOpen(), null); assert.equal(reopened.snapshot().unknownTitle, create.title);
});
test("unknown creation retains title/color, never retries or treats same-title cache as proof", async () => {
  let calls = 0;
  const manager = new TopicManagement(core({ createChatTopic: async params => { ++calls; if (calls === 1) throw { code: "unavailable", outcomeUnknown: true, message: "private raw cause" }; return topic("27", params.title); } }), parent);
  manager.editDraft({ title: create.title, color: create.color }); await manager.perform(create, "proof", consume, current);
  assert.equal(manager.snapshot().unknownCreate, true); assert.equal(manager.snapshot().title, create.title); assert.equal(manager.snapshot().color, create.color);
  assert.equal(manager.resultForOpen(), null); await manager.perform(create, "new-proof", consume, current); assert.equal(calls, 1);
  manager.invalidate(); assert.equal(manager.snapshot().unknownCreate, true); manager.separateCreation();
  await manager.perform(create, "separate-proof", consume, current); assert.equal(calls, 2); assert.equal(manager.resultForOpen()?.thread.topicId, "27");
});
test("malformed, foreign, wrong identity or unconfirmed result is unknown rather than optimistic success", async () => {
  for (const result of [null, { ...topic("25", create.title), thread: { ...parent, accountId: "other", topicId: "25" } },
    topic("1", create.title), topic("25", "wrong title"), { ...topic("25", create.title), unreadCount: "9223372036854775808" }]) {
    const manager = new TopicManagement(core({ createChatTopic: async () => result as TopicSummary }), parent);
    await manager.perform(create, "proof", consume, current); assert.equal(manager.snapshot().unknownCreate, true); assert.equal(manager.resultForOpen(), null);
  }
  const manager = new TopicManagement(core({ pinChatTopic: async () => topic() }), parent);
  await manager.perform({ kind: "pin", topic: topic(), pinned: true }, "proof", consume, current);
  assert.equal(manager.resultForOpen(), null); assert.match(manager.snapshot().notice, /may have completed/);
});
test("definite refusal preserves editable form without unknown creation; unrelated composer drafts stay independent", async () => {
  const client = core({ createChatTopic: async () => { throw { code: "unsupported", message: "private native refusal" }; } });
  const manager = topicManagementFor(client, parent); manager.editDraft({ title: create.title, color: create.color });
  const text = draftFor(client, topic().thread); text.update({ text: "Existing full-thread draft", uncertain: "review" });
  await manager.perform(create, "proof", consume, current); assert.equal(manager.snapshot().unknownCreate, false);
  assert.equal(manager.snapshot().title, create.title); assert.doesNotMatch(manager.snapshot().notice, /private/);
  assert.equal(text.snapshot().text, "Existing full-thread draft"); assert.equal(text.snapshot().uncertain, "review");
});
test("well-shaped canonical creation with a different genuine fallback color stays unknown and never offers Open", async () => {
  const manager = new TopicManagement(core({ createChatTopic: async () => ({ ...topic("25", create.title), iconColor: topicColors[1] }) }), parent);
  manager.editDraft({ title: create.title, color: create.color });
  await manager.perform(create, "proof", consume, current);
  assert.equal(manager.snapshot().unknownCreate, true); assert.equal(manager.resultForOpen(), null);
  assert.equal(manager.snapshot().title, create.title); assert.equal(manager.snapshot().color, create.color);
});
test("all three adapter operations classify a lost transport as mutation uncertainty without replay", async () => {
  const requests: unknown[] = [], client = createClient(async request => { requests.push(request); throw Error("private transport"); }, async () => () => {});
  for (const call of [() => client.createChatTopic({ thread: parent, title: create.title, iconColor: create.color, actionContext: "proof" }),
    () => client.editChatTopic({ thread: topic().thread, patch: { closed: false }, actionContext: "proof" }),
    () => client.pinChatTopic({ thread: topic().thread, pinned: false, actionContext: "proof" })]) await assert.rejects(call(), cause => (cause as { outcomeUnknown?: boolean }).outcomeUnknown === true);
  assert.equal(requests.length, 3);
});
