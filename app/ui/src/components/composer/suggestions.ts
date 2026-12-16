import type { AccountSummary, ChatSummary, CoreClient, MemberPreview, PluginSummary, TextEntity, ThreadKey } from "../../core";
import { draftBoundary } from "../../core/composerDraft";
import { creationUsername } from "../../core/groupCreate";
import { memberName, memberPages } from "../thread/members";
import { threadId } from "../thread/shared";
import { replaceDraftEntities } from "./drafts";
import { emojiShortcodes } from "./emojiShortcodes";

const suggestionLimit = 6;
const memberPageLimit = 4;
const tokenTail = /(?:^|\s)([@:])([\p{L}\p{M}\p{N}_+-]{0,64})$/u;
const tokenContinuation = /^[\p{L}\p{M}\p{N}_+-]/u;
type Trigger = "@" | ":";
export interface ComposerToken {symbol: Trigger; start: number; end: number; query: string}
export type ComposerChoice =
  | { kind: "emoji"; code: string; emoji: string }
  | { kind: "mention"; username: string; name: string | null }
  | { kind: "linkedMention"; name: string; userId: string };

export function composerToken(text: string, start: number, end: number): ComposerToken | null {
  if (start !== end || !draftBoundary(text, end) || tokenContinuation.test(text.slice(end))) return null;
  const match = tokenTail.exec(text.slice(0, end));
  if (!match || match.index + match[0].length !== end) return null;
  const [, symbol, query] = match;
  if (symbol === "@" ? text[end] === "@" || /[+-]/u.test(query) : text[end] === ":" || !/^[a-zA-Z0-9_+-]+$/u.test(query)) return null;
  return { symbol: symbol as Trigger, start: end - query.length - 1, end, query };
}

export function emojiChoices(query: string): ComposerChoice[] {
  const term = query.toLowerCase();
  if (!term) return [];
  const matches = Object.entries(emojiShortcodes).filter(([alias]) => alias.startsWith(term) || alias.includes("_" + term));
  matches.sort(([a], [b]) => Number(b.startsWith(term)) - Number(a.startsWith(term))
    || (a.startsWith(term) ? a.length - b.length : 0) || a.localeCompare(b, "en"));
  const seen = new Set<string>();
  const choices: ComposerChoice[] = [];
  for (const [code, emoji] of matches) {
    if (seen.has(emoji)) continue;
    seen.add(emoji);
    choices.push({ kind: "emoji", code, emoji });
    if (choices.length === suggestionLimit) break;
  }
  return choices;
}

export function supportsMentionSuggestions(client: CoreClient, chat: ChatSummary, account: AccountSummary | null | undefined,
  plugin: PluginSummary | null | undefined): boolean {
  const entities = plugin?.capabilities?.["send.entities"];
  return typeof client.listChatMembers === "function" && ["group", "supergroup"].includes(chat.kind)
    && !chat.thread.chatId.startsWith("local:") && account?.accountId === chat.thread.accountId && account.enabled
    && account.phase === "running" && account.state === "connected" && !account.reconnecting
    && plugin?.pluginId === account.pluginId && plugin.phase === "running" && plugin.capabilities?.members === true
    && (entities === true || !!entities && typeof entities === "object" && Array.isArray(entities.types) && entities.types.includes("mention"));
}

export function supportsLinkedMentions(plugin: PluginSummary | null | undefined): boolean {
  const entities = plugin?.capabilities?.["send.entities"];
  return plugin?.pluginId === "telegram" && !!entities && typeof entities === "object"
    && Array.isArray(entities.types) && entities.types.includes("mention_name");
}

function validName(value: string) {
  return value.length > 0 && value.length <= 256 && !/[\p{Cc}\p{Cf}\ud800-\udfff]/u.test(value);
}

function validUserId(value: string) {
  return /^[1-9]\d{0,18}$/.test(value) && BigInt(value) <= 9223372036854775807n;
}

function usableMemberName(member: MemberPreview) {
  const value = memberName(member, "").trim();
  return validName(value) ? value : null;
}

export function mentionChoices(members: readonly MemberPreview[], query: string, showNames: boolean, linked = false): ComposerChoice[] {
  const names = new Map<string, Extract<ComposerChoice, { kind: "mention" }> | null>();
  const linkedNames: Extract<ComposerChoice, { kind: "linkedMention" }>[] = [];
  for (const member of members) {
    const { username } = member;
    if (member.role === "banned" || member.role === "left") continue;
    const name = showNames ? usableMemberName(member) : null;
    if (username && creationUsername(username)) {
      const key = username.toLowerCase();
      names.set(key, names.has(key) ? null : { kind: "mention", username, name });
    } else if (username === null && linked && name && validUserId(member.userId)) {
      linkedNames.push({ kind: "linkedMention", name, userId: member.userId });
    }
  }
  const term = query.toLowerCase();
  const matchesName = (name: string) => name.toLowerCase().split(/\s+/u).some(word => word.startsWith(term));
  const handles: ComposerChoice[] = [], memberNames: ComposerChoice[] = [];
  for (const [key, choice] of names) {
    if (!choice) continue;
    if (key.startsWith(term)) handles.push(choice);
    else if (choice.name && matchesName(choice.name)) memberNames.push(choice);
  }
  return [...handles, ...memberNames, ...linkedNames.filter(choice => matchesName(choice.name))].slice(0, suggestionLimit);
}

async function collectMembers(client: CoreClient, root: ThreadKey, current: () => boolean) {
  const session = memberPages(client, root);
  for (let page = 0; page < memberPageLimit; page++) {
    if (!current()) return null;
    await session.read(page === 0);
    if (!current()) return null;
    const view = session.snapshot();
    if (view.stale || !view.loaded) throw new Error("Unusable member page");
    if (!view.canLoad || page === memberPageLimit - 1) return view.items;
  }
  return null;
}

const membershipLanes = new WeakMap<CoreClient, Map<string, ReturnType<typeof collectMembers>>>();

export async function readMentionMembers(client: CoreClient, thread: ThreadKey, current: () => boolean) {
  const root = { ...thread, topicId: null };
  const id = threadId(root);
  let lanes = membershipLanes.get(client);
  if (!lanes) { lanes = new Map(); membershipLanes.set(client, lanes); }
  // Old appearances keep their actual call until it settles. A successor in
  // the same group must neither adopt that reply nor duplicate its read.
  while (current()) {
    const previous = lanes.get(id);
    if (previous) {
      try { await previous; } catch { /* The old appearance owns the error. */ }
      continue;
    }
    const original = collectMembers(client, root, current);
    lanes.set(id, original);
    try { return await original; }
    finally { if (lanes.get(id) === original) lanes.delete(id); }
  }
  return null;
}

export function applyComposerChoice(text: string, entities: readonly TextEntity[], token: ComposerToken, choice: ComposerChoice) {
  const current = composerToken(text, token.end, token.end);
  if (!current || current.start !== token.start || current.symbol !== token.symbol || current.query !== token.query
    || (choice.kind === "emoji" ? current.symbol !== ":" : current.symbol !== "@")) return null;
  if (choice.kind === "mention" && !creationUsername(choice.username)
    || choice.kind === "linkedMention" && (!validName(choice.name) || !validUserId(choice.userId))) return null;
  const value = choice.kind === "emoji" ? choice.emoji : choice.kind === "mention" ? "@" + choice.username : choice.name;
  const separator = choice.kind !== "emoji" && token.end === text.length ? " " : "";
  const inserted = value + separator;
  const next = text.slice(0, token.start) + inserted + text.slice(token.end);
  if (Array.from(next).length > 4096) return null;
  const spans = replaceDraftEntities(entities, token.start, token.end, inserted.length, true);
  if (choice.kind === "mention") spans.push({ type: "mention", offset: token.start, length: value.length });
  if (choice.kind === "linkedMention") {
    spans.push({ type: "mention_name", offset: token.start, length: value.length, userId: choice.userId });
  }
  if (spans.length > 256) return null;
  return { text: next, entities: spans, position: token.start + inserted.length };
}
