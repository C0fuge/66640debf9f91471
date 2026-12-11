import assert from "node:assert/strict";
import test from "node:test";
import { isChange } from "../src/core/adapters/client";
import { chatActivityFor, expireChatActivity, latestChatActivity, noChatActivity, projectChatActivity, type ChatActivityChange } from "../src/core/chatActivity";

const wall = 1_700_000_000_000;
const now = 123;
const root = { accountId: "owner", chatId: "group", topicId: null };
const topic = { ...root, topicId: "topic" };
const typing = { ...root, kind: "chatActivity", userId: "10", action: "typing", expiresAt: String(wall + 6000) } as const;
const update = (entries: typeof noChatActivity, next: ChatActivityChange) => projectChatActivity(entries, root.accountId, next, wall, now);
const cancel = { ...typing, action: "cancel", expiresAt: null } as const;

test("chat activity admits only the closed raw variant with bounded identities, actions and deadlines", () => {
  for (const action of ["typing", "recording_voice", "recording_video", "uploading", "choosing_sticker", "playing", "speaking"]) {
    assert.equal(isChange({ ...typing, action }), true);
  }
  assert.equal(isChange(cancel), true);
  assert.equal(isChange({ kind: "accountActivityReset", accountId: "owner" }), true);
  assert.equal(isChange({ kind: "accountActivityReset", accountId: "", reason: "disconnect" }), false);
  assert.equal(isChange({ kind: "accountActivityReset", accountId: "owner", chatId: "group" }), false);
  assert.equal(isChange({ kind: "accountActivityReset", accountId: "a".repeat(257) }), false);
  for (const invalid of [
    { ...typing, userId: "" }, { ...typing, chatId: "\u0000" }, { ...typing, topicId: "a".repeat(257) },
    { ...typing, accountId: null }, { ...typing, userId: 10 }, { ...typing, displayName: "Sender" },
    { ...typing, action: "online" }, { ...typing, expiresAt: null }, { ...typing, expiresAt: wall },
    { ...typing, expiresAt: "9007199254740992" }, { ...typing, expiresAt: "01" }, { ...typing, expiresAt: "-1" },
    { ...cancel, expiresAt: String(wall) }, (({ topicId, ...missing }) => missing)(typing),
  ]) {
    assert.equal(isChange(invalid), false);
  }
});

test("actor names are optional first words and never belong to cancellation", () => {
  for (const actorName of ["Ada", "نورا", "Мария", "<literal>", "😀".repeat(64)]) {
    assert.equal(isChange({ ...typing, actorName }), true);
  }
  for (const actorName of [
    "", null, undefined, "Ada May", "A\u00a0B", "A\u0085B", "\rA", "A\u061c", "Ada\u202e",
    "A\u2066B", "A\ufeffB", "A\ud800", "字".repeat(65), "😀".repeat(65),
  ]) assert.equal(isChange({ ...typing, actorName }), false);
  assert.equal(isChange({ ...cancel, actorName: "Ada" }), false);
  assert.equal(isChange({ ...cancel, actorName: undefined }), false);
});

test("latest action carries only its own proven actor and cancellation restores the other exact observation", () => {
  let activity = update(noChatActivity, { ...typing, actorName: "Ada" });
  activity = update(activity, { ...typing, userId: "20", action: "speaking", actorName: "نورا" });
  activity = update(activity, { ...typing, chatId: "foreign", actorName: "Private" });
  assert.equal(latestChatActivity(activity, root, true, now)?.actorName, "نورا");
  assert.equal(latestChatActivity(activity, root, true, now)?.action, "speaking");
  assert.equal(update(activity, { ...cancel, accountId: "foreign", userId: "20" }), activity);
  const remaining = update(activity, { ...cancel, userId: "20" });
  assert.equal(latestChatActivity(remaining, root, true, now)?.actorName, "Ada");
  assert.equal(chatActivityFor(remaining, root, false, now), "typing");
  const anonymous = update(remaining, { ...typing, action: "uploading" });
  assert.equal(latestChatActivity(anonymous, root, true, now)?.actorName, undefined);
  assert.equal(latestChatActivity(anonymous, root, true, now)?.action, "uploading");
  assert.equal(latestChatActivity(activity, root, true, now + 6000), null);
});

test("cancel changes only the original actor, account, chat and topic and reveals other live actors", () => {
  let activity = update(noChatActivity, typing);
  activity = update(activity, { ...typing, userId: "20", action: "recording_voice" });
  activity = update(activity, { ...typing, ...topic, action: "uploading" });
  activity = update(activity, { ...typing, chatId: "other", action: "choosing_sticker" });
  assert.equal(chatActivityFor(activity, root, false, now), "recording_voice");
  assert.equal(chatActivityFor(activity, root, true, now), "uploading");
  assert.equal(chatActivityFor(activity, topic, false, now), "uploading");
  assert.equal(chatActivityFor(activity, { ...root, accountId: "foreign" }, true, now), null);
  const foreignCancel = update(activity, { ...cancel, accountId: "foreign", userId: "20" });
  assert.equal(foreignCancel, activity);
  const oneCanceled = update(activity, { ...cancel, userId: "20" });
  assert.equal(chatActivityFor(oneCanceled, root, false, now), "typing");
  assert.equal(chatActivityFor(oneCanceled, topic, false, now), "uploading");
  const topicCanceled = update(oneCanceled, { ...cancel, ...topic });
  assert.equal(chatActivityFor(topicCanceled, root, true, now), "typing");
  assert.equal(chatActivityFor(topicCanceled, { ...root, chatId: "other" }, false, now), "choosing_sticker");
});

test("expiry is bounded and monotonic; stale frames cannot replace a live action", () => {
  let activity = update(noChatActivity, typing);
  assert.equal(chatActivityFor(activity, root, false, now + 5999), "typing");
  assert.equal(chatActivityFor(activity, root, false, now + 6000), null);
  assert.equal(expireChatActivity(activity, now + 6000).length, 0);
  assert.equal(update(activity, { ...typing, action: "speaking", expiresAt: String(wall) }), activity);
  assert.equal(update(activity, { ...typing, action: "speaking", expiresAt: String(wall + 6001) }), activity);
  activity = projectChatActivity(activity, "owner", { ...typing, expiresAt: String(wall + 6000) }, wall + 5000, now + 5000);
  assert.equal(expireChatActivity(activity, now + 6000).length, 0);
});

test("reset, uncertain lifecycle and exact removal clear only affected scopes", () => {
  const activity = update(update(noChatActivity, typing), { ...typing, chatId: "other" });
  for (const kind of ["reset", "inventory", "storageUnavailable"] as const) {
    assert.equal(projectChatActivity(activity, "owner", { kind }, wall, now).length, 0);
  }
  for (const kind of ["account", "accountSignOutInvalidated"] as const) {
    assert.equal(projectChatActivity(activity, "owner", { kind, accountId: "owner" }, wall, now), activity);
  }
  for (const kind of ["chatInvalidated", "topics"] as const) {
    assert.equal(projectChatActivity(activity, "owner", { kind, accountId: "owner", chatId: "group" }, wall, now), activity);
  }
  assert.equal(projectChatActivity(activity, "owner", { kind: "accountActivityReset", accountId: "foreign" }, wall, now), activity);
  assert.equal(projectChatActivity(activity, "owner", { kind: "accountActivityReset", accountId: "owner" }, wall, now).length, 0);
  assert.deepEqual(projectChatActivity(activity, "owner", { kind: "historyClear", accountId: "owner", chatId: "group" }, wall, now)
    .map(row => row.chatId), ["other"]);
});
