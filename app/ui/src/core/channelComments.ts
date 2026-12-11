import type { ChannelCommentReceipt, ChannelCommentRequest, TextEntity } from "./index";
import { closed } from "./groupCreate";
import { validConversationRead } from "./conversationRead";
import { draftBoundary, isDraftTextEntity } from "./composerDraft";
import { mediaThread } from "./emojiMedia";
import { pinnedAccount, pinnedToken } from "./pinnedOrder";

const entityTypes = ["bold", "italic", "underline", "strike", "code", "spoiler"];
const validUnicode = (value: string) => !/[\uD800-\uDFFF]/u.test(value);
export const commentContext = pinnedToken;
export const channelCommentCount = (value: unknown): value is number =>
  typeof value === "number" && Number.isSafeInteger(value) && value >= 0;

export function commentText(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0 && validUnicode(value)
    && !value.includes("\0") && [...value].length <= 4096;
}

function commentEntities(value: unknown, text: string): value is TextEntity[] {
  return Array.isArray(value) && value.length <= 256 && value.every(entity =>
    closed(entity, ["type", "offset", "length"]) && typeof entity.type === "string" && entityTypes.includes(entity.type)
    && typeof entity.offset === "number" && typeof entity.length === "number" && Number.isSafeInteger(entity.length) && entity.length > 0
    && draftBoundary(text, entity.offset) && draftBoundary(text, entity.offset + entity.length));
}

function platformId(value: unknown): value is string {
  return pinnedAccount(value) && !value.startsWith("local:");
}

export function validChannelCommentRequest(value: unknown): value is ChannelCommentRequest {
  if (!closed(value, ["thread", "selection", "context", "text"]) && !closed(value, ["thread", "selection", "context", "text", "entities"])) return false;
  return mediaThread(value.thread) && value.thread.topicId === null && platformId(value.thread.chatId)
    && validConversationRead({ thread: value.thread, selection: value.selection }) && commentContext(value.context)
    && commentText(value.text) && (!Object.hasOwn(value, "entities") || commentEntities(value.entities, value.text));
}

export function validChannelCommentReceipt(value: unknown, input: ChannelCommentRequest, discussion?: string): value is ChannelCommentReceipt {
  if (!closed(value, ["source", "sourceMessageId", "threadChatId", "item"]) || !mediaThread(value.source)
    || value.source.accountId !== input.thread.accountId || value.source.chatId !== input.thread.chatId || value.source.topicId !== null
    || value.sourceMessageId !== input.selection.messageId || !platformId(value.threadChatId) || value.threadChatId === value.source.chatId
    || discussion !== undefined && value.threadChatId !== discussion) return false;
  const { item } = value;
  return closed(item, ["messageId", "topicId", "direction", "sentAt", "senderName", "text", "entities", "mediaKind", "attachment"])
    && platformId(item.messageId) && (item.topicId === null || platformId(item.topicId)) && item.direction === "out"
    && typeof item.sentAt === "string" && /^(0|-?[1-9][0-9]{0,18})$/.test(item.sentAt)
    && BigInt(item.sentAt) >= -9223372036854775808n && BigInt(item.sentAt) <= 9223372036854775807n
    && (item.senderName === null || typeof item.senderName === "string" && validUnicode(item.senderName)
      && new TextEncoder().encode(item.senderName).length <= 4096)
    && item.text === input.text && Array.isArray(item.entities) && item.entities.length <= 256
    && item.entities.every(entity => isDraftTextEntity(entity, input.text))
    && item.mediaKind === null && item.attachment === null;
}
