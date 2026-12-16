import assert from "node:assert/strict";
import { test } from "node:test";
import type { CoreRequest } from "../src/core";
import { createClient, isChange } from "../src/core/adapters/client";
import { validChatWallpaper, validChatWallpaperParams, wallpaperPresets } from "../src/core/chatWallpaper";

const thread = { accountId: "first", chatId: "same", topicId: null } as const;
const revision = "a".repeat(64);
const next = "b".repeat(64);
const defaultView = { thread, revision, preset: null, image: null };
const image = { mime: "image/png", bytesBase64: "iVBORw0KGgo=" };
const choice = { thread, expectedRevision: revision };
const listen = async () => () => {};

test("chat background accepts exactly one local choice for the original whole chat", () => {
  assert.equal(validChatWallpaper(defaultView, thread), true);
  for (const preset of wallpaperPresets) assert.equal(validChatWallpaper({ ...defaultView, preset }, thread), true);
  assert.equal(validChatWallpaper({ ...defaultView, image }, thread), true);
  for (const invalid of [
    { ...defaultView, thread: { ...thread, topicId: "topic" } },
    { ...defaultView, thread: { ...thread, accountId: "second" } },
    { ...defaultView, revision: revision + "\n" },
    { ...defaultView, preset: "builtin:honey" },
    { ...defaultView, preset: "honey", image },
    { ...defaultView, image: { ...image, path: "/fake/example.png" } },
    { ...defaultView, image: { ...image, mime: "image/svg+xml" } },
    { ...defaultView, image: { ...image, bytesBase64: "ab=c" } },
    { ...defaultView, image: { ...image, bytesBase64: "a".repeat(2796204) } },
  ]) assert.equal(validChatWallpaper(invalid, thread), false);
  assert.equal(isChange({ kind: "chatWallpaperChanged", accountId: "first", chatId: "same" }), true);
  assert.equal(isChange({ kind: "chatWallpaperChanged", accountId: "first", chatId: "same", image }), false);
  for (const chatId of ["", "local:section", "\ud800", "文".repeat(86)]) {
    assert.equal(validChatWallpaperParams("getChatWallpaper", { thread: { ...thread, chatId } }), false);
    assert.equal(isChange({ kind: "chatWallpaperChanged", accountId: "first", chatId }), false);
  }
  for (const chatId of ["☀\u202e", "🌊".repeat(64)]) {
    assert.equal(validChatWallpaperParams("getChatWallpaper", { thread: { ...thread, chatId } }), true);
    assert.equal(isChange({ kind: "chatWallpaperChanged", accountId: "first", chatId }), true);
  }
});

test("chat background calls preserve the original revision and reject mismatched saves", async () => {
  let reply: unknown = { ok: true, value: defaultView };
  const calls: CoreRequest[] = [];
  const client = createClient(async request => { calls.push(request); return reply; }, listen);
  assert.deepEqual(await client.getChatWallpaper!({ thread }), defaultView);
  reply = { ok: true, value: { ...defaultView, preset: "honey", revision: next } };
  const request = { ...choice, preset: "honey" } as const;
  assert.equal((await client.setChatWallpaper!(request)).preset, "honey");
  await assert.rejects(client.setChatWallpaper!({ ...request, thread: { ...thread, topicId: "topic" } } as never),
    { code: "invalid_request" });
  await assert.rejects(client.chooseChatWallpaper!({ ...choice, path: "/fake/example.png" } as never), { code: "invalid_request" });
  reply = { ok: true, value: null };
  assert.equal(await client.chooseChatWallpaper!(choice), null);
  assert.deepEqual(calls, [
    { method: "getChatWallpaper", params: { thread } },
    { method: "setChatWallpaper", params: request },
    { method: "chooseChatWallpaper", params: choice },
  ]);
  reply = { ok: true, value: { ...defaultView, image, revision: next } };
  assert.equal((await client.chooseChatWallpaper!(choice))?.image?.mime, "image/png");
  const unknown = { code: "unavailable", outcomeUnknown: true, retrySafe: false };
  await assert.rejects(client.setChatWallpaper!(request), unknown);
  reply = { ok: true, value: { ...defaultView, image, thread: { ...thread, accountId: "second" } } };
  await assert.rejects(client.chooseChatWallpaper!(choice), unknown);
  reply = { ok: true, value: null, path: "/fake/example.png" };
  await assert.rejects(client.chooseChatWallpaper!(choice), unknown);
});
