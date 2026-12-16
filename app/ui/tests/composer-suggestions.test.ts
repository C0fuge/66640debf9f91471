import assert from "node:assert/strict";
import { test } from "node:test";
import type { AccountSummary, ChatSummary, CoreClient, MemberPage, MemberPreview, PluginSummary, TextEntity, ThreadKey } from "../src/core";
import { createClient } from "../src/core/adapters/client";
import { editDraftEntities } from "../src/components/composer/drafts";
import {
  applyComposerChoice, composerToken, emojiChoices, mentionChoices, readMentionMembers, supportsLinkedMentions, supportsMentionSuggestions,
} from "../src/components/composer/suggestions";

const group: ThreadKey = { accountId: "owner", chatId: "group", topicId: null };
const user = (userId: string, username: string | null, displayName: string | null, role: MemberPreview["role"] = "member"): MemberPreview => ({
  userId, username, displayName, role, firstName: null, lastName: null, isBot: null, isContact: null, rank: null, joinedAt: null,
});
const page = (items: MemberPreview[], nextCursor: string | null = null, thread = group): MemberPage => ({
  thread, filter: "all", items, nextCursor, total: null,
});
const client = (listChatMembers: CoreClient["listChatMembers"]) => ({
  ...createClient(async () => ({ ok: false, error: { code: "unsupported" } }), async () => () => {}),
  listChatMembers,
});

test("shortcodes are local and boundaries require an exact collapsed UTF-16 caret", () => {
  const text = "😀 :sm!";
  assert.deepEqual(composerToken(text, 6, 6), { symbol: ":", start: 3, end: 6, query: "sm" });
  for (const [value, start, end] of [
    ["😀 :sm", 1, 1], ["@alice", 3, 3], [" :sm", 2, 4], ["hi@a", 4, 4], ["12:30", 5, 5],
    ["  :", 3, 3], [":sm\n", 4, 4], [":sm:", 3, 3], ["a @alice_2", 7, 7], ["@al@bob", 3, 3],
  ] as const) assert.equal(composerToken(value, start, end), null, JSON.stringify(value));
  assert.deepEqual(composerToken("😄 @Ал", 6, 6), { symbol: "@", start: 3, end: 6, query: "Ал" });
  const matches = emojiChoices("sm");
  assert.deepEqual(matches[0], { kind: "emoji", code: "smile", emoji: "😄" });
  assert.equal(emojiChoices("not_a_ch_shortcode").length, 0);
  assert.equal(emojiChoices("heart").length <= 6, true);
});

test("only exact active members can be suggested; streamer matches handles alone", () => {
  const members = [
    user("1", "samwise", "Sam Gamgee"),
    user("2", "person", "Clipped Sam"),
    user("3", null, "Sam Without Handle"),
    user("4", "sam_bad-name", "Invalid Sam"),
    user("5", "samleft", "Left Sam", "left"),
    user("6", "sambanned", "Banned Sam", "banned"),
    user("7", "samdouble", "Sam Duplicate"),
    user("8", "SamDouble", "Double"),
    user("9", "samproxy", "Name\u202ed"),
    user("9223372036854775808", null, "Sam Overflow"),
    user("0010", null, "Sam Bad ID"),
    user("11", null, "Sam Hidden\u202e"),
    user("12", null, "Sam Left", "left"),
  ];
  assert.deepEqual(mentionChoices(members, "sam", true), [
    { kind: "mention", username: "samwise", name: "Sam Gamgee" },
    { kind: "mention", username: "samproxy", name: null },
    { kind: "mention", username: "person", name: "Clipped Sam" },
  ]);
  assert.deepEqual(mentionChoices(members, "sam", true, true).slice(3), [
    { kind: "linkedMention", name: "Sam Without Handle", userId: "3" },
  ]);
  assert.deepEqual(mentionChoices(members, "sam", false, true), [
    { kind: "mention", username: "samwise", name: null },
    { kind: "mention", username: "samproxy", name: null },
  ]);
});

test("mention availability needs matching connected account, group, and positive member/entity capabilities", () => {
  const api = client(async () => page([]));
  const chat = { thread: group, kind: "group" } as ChatSummary;
  const account: AccountSummary = {
    accountId: "owner", pluginId: "telegram", label: "Owner", phase: "running", enabled: true, state: "connected", reconnecting: false,
  };
  const plugin: PluginSummary = {
    pluginId: "telegram", name: "Telegram", brandColor: null, phase: "running",
    capabilities: { members: true, "send.entities": { types: ["bold", "mention"] } }, authMethods: [], settingsSchema: null,
  };
  assert.equal(supportsMentionSuggestions(api, chat, account, plugin), true);
  assert.equal(supportsLinkedMentions(plugin), false);
  const linked = { ...plugin, capabilities: { members: true, "send.entities": { types: ["mention", "mention_name"] } } };
  assert.equal(supportsLinkedMentions(linked), true);
  assert.equal(supportsLinkedMentions({ ...linked, pluginId: "max" }), false);
  assert.equal(supportsMentionSuggestions(api, { ...chat, kind: "dm" }, account, plugin), false);
  assert.equal(supportsMentionSuggestions(api, chat, { ...account, accountId: "elsewhere" }, plugin), false);
  assert.equal(supportsMentionSuggestions(api, chat, { ...account, reconnecting: true }, plugin), false);
  assert.equal(supportsMentionSuggestions(api, chat, account, { ...plugin, capabilities: { members: true, "send.entities": { types: [] } } }), false);
  assert.equal(supportsMentionSuggestions(api, chat, account, { ...plugin, capabilities: { "send.entities": true } }), false);
});

test("completion preserves exact suffix and projects cosmetic spans across emoji and mention text", () => {
  const original = "😀 :sm / tail";
  const entities: TextEntity[] = [
    { type: "bold", offset: 3, length: 3 },
    { type: "italic", offset: 9, length: 4 },
  ];
  assert.deepEqual(applyComposerChoice(original, entities, composerToken(original, 6, 6)!, {
    kind: "emoji", code: "smile", emoji: "😄",
  }), {
    text: "😀 😄 / tail", position: 5, entities: [
      { type: "bold", offset: 3, length: 2 },
      { type: "italic", offset: 8, length: 4 },
    ],
  });
  const mention = "😀 @al done";
  const completed = applyComposerChoice(mention, [{ type: "bold", offset: 3, length: 8 }], composerToken(mention, 6, 6)!, {
    kind: "mention", username: "alice", name: "Alice",
  })!;
  assert.deepEqual(completed, {
    text: "😀 @alice done", position: 9, entities: [
      { type: "bold", offset: 3, length: 11 },
      { type: "mention", offset: 3, length: 6 },
    ],
  });
  assert.deepEqual(editDraftEntities(completed.text, "😀 @alixe done", completed.entities), [{ type: "bold", offset: 3, length: 11 }]);
  assert.deepEqual(editDraftEntities(completed.text, "😀 @alicedone", completed.entities), [{ type: "bold", offset: 3, length: 10 }]);
  assert.deepEqual(editDraftEntities(completed.text, "😀 x@alice done", completed.entities), [{ type: "bold", offset: 4, length: 11 }]);
  assert.deepEqual(editDraftEntities(completed.text, "Start " + completed.text, completed.entities), [
    { type: "bold", offset: 9, length: 11 }, { type: "mention", offset: 9, length: 6 },
  ]);
  assert.equal(applyComposerChoice("@al", [], composerToken("@al", 3, 3)!, {
    kind: "mention", username: "alice", name: null,
  })?.text, "@alice ");
  assert.equal(applyComposerChoice("@all", [], composerToken("@al", 3, 3)!, {
    kind: "mention", username: "alice", name: null,
  }), null);
});

test("a linked mention preserves the precise UTF-16 name span and loses its target when edited", () => {
  const text = "😀 @al!";
  const name = "Alice 🌿";
  const userId = "9223372036854775807";
  const token = composerToken(text, 6, 6)!;
  const completed = applyComposerChoice(text, [], token, { kind: "linkedMention", name, userId })!;
  const entity = { type: "mention_name", offset: 3, length: 8, userId };
  assert.deepEqual(completed, { text: "😀 Alice 🌿!", position: 11, entities: [entity] });
  assert.deepEqual(editDraftEntities(completed.text, "Hi " + completed.text, completed.entities), [{ ...entity, offset: 6 }]);
  assert.deepEqual(editDraftEntities(completed.text, "😀 Alixe 🌿!", completed.entities), []);
  assert.equal(applyComposerChoice(text, [], token, { kind: "linkedMention", name, userId: "0" }), null);
});

test("original group member pages are bounded and strictly scoped; an invalid later envelope exposes no choices", async () => {
  const observed: Parameters<CoreClient["listChatMembers"]>[0][] = [];
  const api = client(async request => {
    observed.push(request);
    const n = observed.length;
    return page([user("" + n, "alice" + n, null)], "opaque-" + n);
  });
  assert.equal((await readMentionMembers(api, { ...group, topicId: "topic" }, () => true))?.length, 4);
  assert.deepEqual(observed, [null, "opaque-1", "opaque-2", "opaque-3"].map(cursor => ({ thread: group, filter: "all", limit: 32, cursor })));
  const foreign = client(async request => request.cursor === null ? page([user("1", "alice", null)], "next")
    : page([user("2", "wrong", null)], null, { ...group, accountId: "foreign" }));
  await assert.rejects(readMentionMembers(foreign, group, () => true), /Unusable member page/);
});

test("a delayed original topic request cannot populate a replacement or dispatch its suffix", async () => {
  let original = true;
  let resolveOriginal!: (value: MemberPage) => void;
  const held = new Promise<MemberPage>(resolve => { resolveOriginal = resolve; });
  const requests: Parameters<CoreClient["listChatMembers"]>[0][] = [];
  const api = client(async request => {
    requests.push(request);
    if (requests.length === 1) return held;
    return page([user("2", "fresh", null)]);
  });
  const old = readMentionMembers(api, { ...group, topicId: "old-topic" }, () => original);
  original = false;
  const next = readMentionMembers(api, { ...group, topicId: "next-topic" }, () => true);
  assert.equal(requests.length, 1);
  resolveOriginal(page([user("1", "stale", null)], "do-not-read"));
  assert.equal(await old, null);
  assert.deepEqual((await next)?.map(member => member.username), ["fresh"]);
  assert.deepEqual(requests.map(request => request.cursor), [null, null]);
});
