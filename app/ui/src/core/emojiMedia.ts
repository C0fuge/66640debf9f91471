import { closed } from "./groupCreate";
import { cachedMediaToken, emojiAnimationMime, validCachedMedia } from "./mediaSource";
import { pinnedAccount } from "./pinnedOrder";
import type { CachedMediaDescriptor, PluginSummary, ReplySelection, ThreadKey } from "./index";

export type EmojiSource =
  | {kind: "pack"; context: string; emojiId: string}
  | {kind: "message"; thread: ThreadKey; selection: ReplySelection; emojiId: string}
  | {kind: "animated"; emoji: string};

export interface EmojiPack {id: string; title: string; count: number}
export interface EmojiPackList {context: string; packs: EmojiPack[]}
export interface EmojiItem {id: string; emoji: string; format: "static" | "animated" | "video"; premium: boolean}
export interface EmojiPackView {context: string; pack: EmojiPack; items: EmojiItem[]}
export type EmojiCapability = "custom_emoji" | "emoji.animated";

export function emojiSupported(plugin: PluginSummary | null | undefined, capability: EmojiCapability) {
  return plugin?.pluginId === "telegram" && plugin.capabilities?.[capability] === true;
}

const length = (value: string) => new TextEncoder().encode(value).length;
export function emojiId(value: unknown): value is string {
  return typeof value === "string" && /^[1-9][0-9]{0,18}$/.test(value) && BigInt(value) <= 9223372036854775807n;
}

export function validEmojiSymbol(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0 && length(value) <= 128 && !value.includes("\0");
}

export function mediaThread(value: unknown): value is ThreadKey {
  return closed(value, ["accountId", "chatId", "topicId"]) && pinnedAccount(value.accountId)
    && pinnedAccount(value.chatId) && (value.topicId === null || pinnedAccount(value.topicId));
}

function pack(value: unknown): value is EmojiPack {
  return closed(value, ["id", "title", "count"]) && cachedMediaToken(value.id)
    && typeof value.title === "string" && value.title.trim().length > 0 && length(value.title) <= 512
    && typeof value.count === "number" && Number.isInteger(value.count) && value.count >= 0 && value.count <= 512;
}

export function validEmojiPacks(value: unknown): value is EmojiPackList {
  return closed(value, ["context", "packs"]) && cachedMediaToken(value.context)
    && Array.isArray(value.packs) && value.packs.length <= 256 && value.packs.every(pack)
    && new Set(value.packs.map(item => item.id)).size === value.packs.length;
}

export function validEmojiPack(value: unknown, packId: unknown): value is EmojiPackView {
  if (!closed(value, ["context", "pack", "items"]) || !cachedMediaToken(value.context)
    || !pack(value.pack) || value.pack.id !== packId || !Array.isArray(value.items) || value.items.length > 512) return false;
  const ids = new Set<string>();
  for (const item of value.items) {
    if (!closed(item, ["id", "emoji", "format", "premium"]) || !emojiId(item.id) || ids.has(item.id)
      || !validEmojiSymbol(item.emoji) || !["static", "animated", "video"].includes(String(item.format))
      || typeof item.premium !== "boolean") return false;
    ids.add(item.id);
  }
  return true;
}

export function validEmojiSource(value: unknown, account: string): value is EmojiSource {
  if (closed(value, ["kind", "emoji"])) return value.kind === "animated" && validEmojiSymbol(value.emoji);
  if (closed(value, ["kind", "context", "emojiId"]))
    return value.kind === "pack" && cachedMediaToken(value.context) && emojiId(value.emojiId);
  if (!closed(value, ["kind", "thread", "selection", "emojiId"]) || value.kind !== "message" || !emojiId(value.emojiId)
    || !mediaThread(value.thread) || value.thread.accountId !== account) return false;
  const selection = value.selection;
  return closed(selection, ["messageId", "rowKey", "ownerContext"])
    && emojiId(selection.messageId) && emojiId(selection.rowKey)
    && closed(selection.ownerContext, ["accountId", "sessionId", "contextToken"])
    && selection.ownerContext.accountId === account && cachedMediaToken(selection.ownerContext.sessionId)
    && cachedMediaToken(selection.ownerContext.contextToken);
}

export function validEmojiDescriptor(value: unknown, animatedOnly: boolean): value is CachedMediaDescriptor {
  return closed(value, ["sessionId", "kind", "mime", "byteLength"]) && validCachedMedia(value)
    && (value.kind === "animation" && value.mime === emojiAnimationMime
      || value.kind === "video" && value.mime === "video/webm" && BigInt(value.byteLength) <= 2097152n
      || value.kind === "image" && !animatedOnly && BigInt(value.byteLength) <= 2097152n);
}
