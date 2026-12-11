import type { ReplySelection, TextEntity, ThreadKey } from "./index";

export type ComposerDraftReply = ReplySelection & { preview: string; previewLabel?: "Message" | null };
export interface ComposerDraftView {
  thread: ThreadKey;
  revision: string;
  text: string;
  entities: TextEntity[];
  replyMessageId: string | null;
  reply: ComposerDraftReply | null;
}

export interface ComposerDraftEdit {
  text: string;
  entities: TextEntity[];
  replyMessageId: string | null;
  replyTo: ReplySelection | null;
}

const object = (v: unknown): v is Record<string, unknown> => v !== null && typeof v === "object" && !Array.isArray(v);
const id = (v: unknown): v is string => typeof v === "string" && v.length > 0
  && new TextEncoder().encode(v).length <= 256 && !/[\uD800-\uDFFF]/u.test(v);

export function draftBoundary(text: string, offset: number): boolean {
  return Number.isSafeInteger(offset) && offset >= 0 && offset <= text.length
    && (offset === 0 || !/[\uDC00-\uDFFF]/.test(text[offset] ?? ""));
}

export function isDraftTextEntity(value: unknown, text: string): value is TextEntity {
  if (!object(value) || typeof value.type !== "string" || value.type.length > 32
    || typeof value.offset !== "number" || typeof value.length !== "number" || value.length <= 0
    || !draftBoundary(text, value.offset) || !draftBoundary(text, value.offset + value.length)) return false;
  return Object.keys(value).every(key => {
    switch (key) {
      case "offset": case "length": case "type": return true;
      case "url": return typeof value.url === "string" && value.url.length <= 2048;
      case "language": return typeof value.language === "string" && value.language.length <= 256;
      case "userId": return id(value.userId);
      case "customEmojiId": return id(value.customEmojiId);
      case "collapsed": return typeof value.collapsed === "boolean";
      default: return false;
    }
  });
}

export function isComposerDraft(value: unknown, thread: ThreadKey): value is ComposerDraftView {
  if (!object(value) || !object(value.thread) || value.thread.accountId !== thread.accountId
    || value.thread.chatId !== thread.chatId || value.thread.topicId !== thread.topicId
    || typeof value.revision !== "string" || !/^[0-9a-f]{64}$/.test(value.revision)
    || typeof value.text !== "string" || [...value.text].length > 4096 || /[\uD800-\uDFFF]/u.test(value.text)
    || !(value.replyMessageId === null || id(value.replyMessageId) && !value.replyMessageId.startsWith("local:"))) return false;
  const text = value.text;
  if (!Array.isArray(value.entities) || value.entities.length > 256 || !value.entities.every(e => isDraftTextEntity(e, text))) return false;
  const reply = value.reply;
  if (reply === null) return true;
  return value.replyMessageId !== null && object(reply) && reply.messageId === value.replyMessageId
    && typeof reply.rowKey === "string" && /^[1-9]\d{0,18}$/.test(reply.rowKey) && BigInt(reply.rowKey) <= 9223372036854775807n
    && object(reply.ownerContext) && reply.ownerContext.accountId === thread.accountId
    && typeof reply.ownerContext.sessionId === "string" && /^[0-9a-f]{32}$/.test(reply.ownerContext.sessionId)
    && typeof reply.ownerContext.contextToken === "string" && /^[0-9a-f]{32}$/.test(reply.ownerContext.contextToken)
    && typeof reply.preview === "string" && reply.preview.length <= 360 && (reply.previewLabel === null || reply.previewLabel === "Message");
}
