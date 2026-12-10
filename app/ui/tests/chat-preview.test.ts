import assert from "node:assert/strict";
import test from "node:test";
import type { ChatSummary } from "../src/core";
import { createClient } from "../src/core/adapters/client";
import { validRelationshipChats } from "../src/core/relationshipCategories";
import { validFolderChats } from "../src/components/folders/folderReads";

const account = { accountId: "owner", archived: null };
const row: ChatSummary = {
  thread: { accountId: account.accountId, chatId: "room", topicId: null },
  title: "Test group", kind: "group", archived: false, pinned: false, muted: false, canPost: true,
  isForum: false, unreadCount: 0, markedUnread: false, lastMessageAt: null, lastMessagePreview: null, lastMessageKind: null,
};
const folders = { accountId: account.accountId, folderId: "folder", context: "context", query: "" };
const folderView = (chat: unknown) => ({
  ...folders, items: [{ chat, folderPinned: false }], truncated: false,
  stats: { known: "1", unknown: "0", missingExplicit: "0" },
});

test("chat, category and folder projections accept optional saved previews with bounded Unicode scalars", async () => {
  for (const chat of [row, { ...row, draftPreview: "😀".repeat(256), lastMessageSender: "Иван <отправитель>" },
    { ...row, lastMessageFromSelf: true }]) {
    const client = createClient(async () => ({ ok: true, value: [chat] }), async () => () => {});
    assert.deepEqual(await client.listChats(account), [chat]);
    assert.ok(client.listRelationshipChats);
    assert.deepEqual(await client.listRelationshipChats({ ...account, categoryId: "1" }), [chat]);
    assert.equal(validFolderChats(folderView(chat), account.accountId, folders.folderId, folders.context, ""), true);
  }
});

test("chat, category and folder projections reject malformed preview metadata", async () => {
  for (const fields of [
    { draftPreview: "", lastMessageSender: "Name" }, { draftPreview: null }, { draftPreview: "😀".repeat(257) },
    { draftPreview: "a\ud800" }, { draftPreview: "  sample" }, { lastMessageSender: "\u0085" }, { lastMessageSender: "Name\ufeff" },
    { lastMessageSender: { label: "Name" } }, { lastMessageFromSelf: false }, { lastMessageFromSelf: true, lastMessageSender: "Name" },
    { kind: "dm", lastMessageSender: "Name" }, { kind: "channel", lastMessageFromSelf: true },
  ]) {
    const chat = { ...row, ...fields };
    const client = createClient(async () => ({ ok: true, value: [chat] }), async () => () => {});
    await assert.rejects(client.listChats(account), { code: "unavailable" });
    assert.equal(validRelationshipChats([chat], { ...account, categoryId: "1" }), false);
    assert.equal(validFolderChats(folderView(chat), account.accountId, folders.folderId, folders.context, ""), false);
  }
});
