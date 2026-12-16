import { strict as assert } from "node:assert";
import { test } from "node:test";
import type { CoreRequest } from "../src/core";
import { createClient, isChange } from "../src/core/adapters/client";
import { searchSettings } from "../src/preferences/settingsSearch";

const thread = { accountId: "first", chatId: "same", topicId: null } as const;
const other = { ...thread, accountId: "second" };
const revision = "4".repeat(64);
const listen = async () => () => {};

test("notification writes require the exact whole chat, original mode and matching receipt", async () => {
  const calls: CoreRequest[] = [];
  let reply: unknown = { ok: true, value: { thread, mode: "always", revision } };
  const client = createClient(async request => { calls.push(request); return reply; }, listen);
  assert.deepEqual(await client.getChatNotificationMode!({ thread }), { thread, mode: "always", revision });
  const request = { thread, expectedMode: "always", mode: "never", expectedRevision: revision } as const;
  reply = { ok: true, value: { thread, mode: "never", revision } };
  await client.setChatNotificationMode!(request);
  assert.deepEqual(calls, [
    { method: "getChatNotificationMode", params: { thread } },
    { method: "setChatNotificationMode", params: request },
  ]);
  await assert.rejects(client.setChatNotificationMode!({ ...request, thread: { ...thread, topicId: "topic" } } as never),
    { code: "invalid_request" });
  await assert.rejects(client.setChatNotificationMode!({ ...request, expectedMode: undefined } as never),
    { code: "invalid_request" });
  await assert.rejects(client.setChatNotificationMode!({ ...request, expectedRevision: "" }), { code: "invalid_request" });
  await assert.rejects(client.setChatNotificationMode!({ ...request, expectedRevision: revision + "\n" }), { code: "invalid_request" });
  assert.equal(calls.length, 2);

  for (const value of [
    { thread: other, mode: "never", revision }, { thread, mode: "always", revision },
    { thread, mode: "never", revision, extra: true }, { thread, mode: "never" },
    { thread, mode: "never", revision: "5".repeat(64) },
  ]) {
    reply = { ok: true, value };
    await assert.rejects(client.setChatNotificationMode!(request), { code: "unavailable", outcomeUnknown: true, retrySafe: false });
  }
  reply = { ok: false, error: { code: "conflict" } };
  await assert.rejects(client.setChatNotificationMode!(request), (error: { code: string; outcomeUnknown?: boolean }) =>
    error.code === "conflict" && error.outcomeUnknown === undefined);
});

test("notification sounds stay path-free and accept only exact whole-chat picker results", async () => {
  const calls: CoreRequest[] = [];
  const custom = { thread, customSound: true, revision };
  let result: unknown = custom;
  const client = createClient(async request => { calls.push(request); return { ok: true, value: result }; }, listen);
  const params = { thread, expectedRevision: revision };
  assert.deepEqual(await client.getChatNotificationSound!({ thread }), custom);
  assert.deepEqual(await client.chooseChatNotificationSound!(params), custom);
  result = null;
  assert.equal(await client.chooseChatNotificationSound!(params), null);
  result = { ...custom, customSound: false };
  assert.deepEqual(await client.resetChatNotificationSound!(params), result);
  assert.equal(calls.length, 4);
  await assert.rejects(client.chooseChatNotificationSound!({ ...params, path: "/synthetic/sound.wav" } as never), { code: "invalid_request" });
  await assert.rejects(client.resetChatNotificationSound!({ ...params, thread: { ...thread, topicId: "topic" } } as never), { code: "invalid_request" });
  assert.equal(calls.length, 4);
  for (const forged of [{ ...custom, thread: other }, { ...custom, path: "/synthetic/sound.wav" }, { ...custom, customSound: false }]) {
    result = forged;
    await assert.rejects(client.chooseChatNotificationSound!(params), { code: "unavailable", outcomeUnknown: true, retrySafe: false });
  }
  result = custom;
  await assert.rejects(client.resetChatNotificationSound!(params), { code: "unavailable", outcomeUnknown: true, retrySafe: false });
});

test("notification exception pages preserve cursor and account identity, refusing forged rows", async () => {
  const calls: CoreRequest[] = [];
  const muted = { thread, title: "Shared title", mode: "default", muted: true, customSound: false };
  const otherAccount = { ...muted, thread: other };
  let result: unknown = { items: [muted, otherAccount], nextCursor: "50-2" };
  const client = createClient(async request => { calls.push(request); return { ok: true, value: result }; }, listen);
  await client.listChatNotificationExceptions!({});
  await client.listChatNotificationExceptions!({ cursor: "50-2" });
  assert.deepEqual(calls, [
    { method: "listChatNotificationExceptions", params: {} },
    { method: "listChatNotificationExceptions", params: { cursor: "50-2" } },
  ]);
  await assert.rejects(client.listChatNotificationExceptions!({ cursor: "x".repeat(42) }), { code: "invalid_request" });

  for (const invalid of [
    { items: [muted, muted] }, { items: [{ ...muted, muted: 1 }] }, { items: [{ ...muted, muted: false }] },
    { items: [{ ...muted, thread: { ...thread, topicId: "topic" } }] }, { items: [], nextCursor: null },
  ]) {
    result = invalid;
    await assert.rejects(client.listChatNotificationExceptions!({}), { code: "unavailable" });
  }
});

test("the notification exceptions entry is localized and hidden on unavailable bridges", () => {
  assert.equal(searchSettings("notification exceptions", "en", [])[0]?.target, "notification-exceptions");
  assert.equal(searchSettings("исключения уведомлений", "ru", [])[0]?.label, "Исключения уведомлений");
  assert.deepEqual(searchSettings("notification exceptions", "en", ["notification-exceptions"]), []);
});

test("only exact scoped notification-mode changes enter the event stream", () => {
  const change = { kind: "chatNotificationModeChanged", accountId: thread.accountId, chatId: thread.chatId };
  assert.equal(isChange(change), true);
  assert.equal(isChange({ ...change, topicId: null }), false);
  assert.equal(isChange({ ...change, accountId: "" }), false);
});
