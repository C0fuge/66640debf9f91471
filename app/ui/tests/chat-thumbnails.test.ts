import assert from "node:assert/strict";
import test from "node:test";
import { createClient } from "../src/core/adapters/client";
import { validChatPreviewFields } from "../src/core/chatPreview";
import { validChatThumbnail, validChatThumbnailDescriptor } from "../src/core/chatThumbnails";
import type { CoreChange, CoreRequest } from "../src/core";

const thumbnail = { messageId: "msg-41", rowKey: "31", revision: "a".repeat(64), kind: "photo" as const };
const thread = { accountId: "owner", chatId: "chat", topicId: null };
const descriptor = { sessionId: "b".repeat(32), kind: "image", mime: "image/png", byteLength: "1024" };
const ok = (value: unknown) => ({ ok: true, value });
const close = { method: "closeCachedMedia", params: { sessionId: descriptor.sessionId } };

test("only exact cached thumbnails may accompany a matching ordinary chat preview", () => {
  for (const kind of ["photo", "video", "gif", "video_note", "sticker"]) {
    assert.equal(validChatPreviewFields({ lastMessageKind: kind, lastMessageThumbnail: { ...thumbnail, kind } }), true);
  }
  assert.equal(validChatPreviewFields({ lastMessageKind: "photo" }), true);
  for (const value of [
    null, undefined, { ...thumbnail, rowKey: "01" }, { ...thumbnail, rowKey: "9223372036854775808" },
    { ...thumbnail, messageId: "local:msg-41" }, { ...thumbnail, revision: "F".repeat(64) },
    { ...thumbnail, kind: "attachment" }, { ...thumbnail, url: "https://invalid.example/path" },
  ]) assert.equal(validChatThumbnail(value), false);
  assert.equal(validChatPreviewFields({ lastMessageKind: "video", lastMessageThumbnail: thumbnail }), false);
  assert.equal(validChatPreviewFields({ lastMessageKind: "photo", lastMessageThumbnail: thumbnail, lastMessageServiceAction: { kind: "pinned" } }), false);
});

test("chat thumbnail opens allow only closed exact whole-chat input and null or a bounded static image", async () => {
  const calls: CoreRequest[] = [];
  let value: unknown = null;
  const client = createClient(async request => { calls.push(request); return ok(value); }, async () => () => {});
  assert.equal(await client.openChatThumbnail!({ thread, thumbnail }), null);
  value = descriptor;
  assert.deepEqual(await client.openChatThumbnail!({ thread, thumbnail }), descriptor);
  for (const params of [
    { thread: { ...thread, topicId: "1" }, thumbnail },
    { thread, thumbnail: { ...thumbnail, revision: "wrong" } },
    { thread, thumbnail, path: "/fake/path" },
  ]) await assert.rejects(client.openChatThumbnail!(params), { code: "invalid_request" });
  assert.deepEqual(calls, Array.from({ length: 2 }, () => ({ method: "openChatThumbnail", params: { thread, thumbnail } })));
  for (const invalid of [
    { ...descriptor, byteLength: "2097153" }, { ...descriptor, mime: "image/svg+xml" },
    { ...descriptor, url: "https://invalid.example/url" }, { ...descriptor, historyGeneration: "41:7" },
    { ...descriptor, kind: "video", mime: "video/mp4" },
  ]) {
    assert.equal(validChatThumbnailDescriptor(invalid), false);
    value = invalid;
    await assert.rejects(client.openChatThumbnail!({ thread, thumbnail }), { code: "unavailable" });
    assert.deepEqual(calls.at(-1), close);
  }
  assert.equal(calls.filter(call => call.method === "closeCachedMedia").length, 5);
  value = [{ thread, lastMessageKind: "photo", lastMessageThumbnail: { ...thumbnail, path: "not-an-id" } }];
  await assert.rejects(client.listChats({ accountId: thread.accountId, archived: null }), { code: "unavailable" });
});

test("a real pending descriptor returned after history clear is closed before it reaches the list consumer", async () => {
  const calls: CoreRequest[] = [];
  let observer: (event: CoreChange) => void = () => {};
  let send: (reply: unknown) => void = () => {};
  const client = createClient(request => {
    calls.push(request);
    if (request.method === "openChatThumbnail") return new Promise(resolve => { send = resolve; });
    return Promise.resolve(ok(null));
  }, async listener => { observer = listener; return () => {}; });
  const unsubscribe = await client.subscribe(() => {});
  const pending = client.openChatThumbnail!({ thread, thumbnail });
  observer({ kind: "historyClear", accountId: thread.accountId, chatId: thread.chatId });
  send(ok(descriptor));
  await assert.rejects(pending, { code: "conflict" });
  assert.deepEqual(calls, [{ method: "openChatThumbnail", params: { thread, thumbnail } }, close]);
  unsubscribe();
});
