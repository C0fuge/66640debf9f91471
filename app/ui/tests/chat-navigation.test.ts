import assert from "node:assert/strict";
import { test } from "node:test";
import type { ChatSummary } from "../src/core";
import { chatFolderKey, chatStep, chatStepKey } from "../src/components/chatNavigation";

function row(chatId: string, unreadCount = 0, markedUnread = false): ChatSummary {
  return {
    thread: { accountId: "fixture", chatId, topicId: null }, title: chatId, kind: "dm",
    archived: false, pinned: false, muted: false, canPost: null, isForum: null, unreadCount,
    markedUnread, lastMessageAt: null, lastMessagePreview: null, lastMessageKind: null,
  };
}

test("chat shortcuts keep scope order, skip read rows and stop at either end", () => {
  const rows = [row("first", 1), row("read"), row("manual", 0, true), row("last")];
  assert.equal(chatStep(rows, null, 1, false), 0);
  assert.equal(chatStep(rows, "filtered-out", -1, false), 3);
  assert.equal(chatStep(rows, "first", 1, true), 2);
  assert.equal(chatStep(rows, "last", -1, true), 2);
  assert.equal(chatStep(rows, "manual", 1, true), -1);
  assert.equal(chatStep(rows, "first", -1, false), -1);
  assert.equal(chatStep(rows, "last", 1, false), -1);
});

test("global chat keys preserve native Tab and ignored or composing shortcuts", () => {
  const key = (key: string, flags: Partial<KeyboardEvent> = {}) => chatStepKey({ key, ...flags } as KeyboardEvent);
  assert.deepEqual(key("Tab", { ctrlKey: true }), { direction: 1, unreadOnly: false });
  assert.deepEqual(key("Tab", { ctrlKey: true, shiftKey: true }), { direction: -1, unreadOnly: false });
  assert.deepEqual(key("PageUp", { ctrlKey: true }), { direction: -1, unreadOnly: false });
  assert.deepEqual(key("ArrowDown", { altKey: true }), { direction: 1, unreadOnly: true });
  assert.equal(key("Tab"), null);
  assert.equal(key("ArrowDown", { altKey: true, ctrlKey: true }), null);
  assert.equal(key("Tab", { ctrlKey: true, defaultPrevented: true }), null);
  assert.equal(key("Tab", { ctrlKey: true, isComposing: true }), null);
});

test("folder shortcuts accept only the unmodified control digits", () => {
  const key = (key: string, flags: Partial<KeyboardEvent> = {}) => chatFolderKey({ key, ctrlKey: true, ...flags } as KeyboardEvent);
  assert.equal(key("0"), 0);
  assert.equal(key("9"), 9);
  assert.equal(key("1", { altKey: true }), null);
  assert.equal(key("1", { shiftKey: true }), null);
  assert.equal(key("10"), null);
});
