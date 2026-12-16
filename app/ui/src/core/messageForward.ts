import { closed } from "./groupCreate";
import type { CoreClient, CoreOperations, ReplySelection, ThreadKey } from "./index";

export interface ForwardRecipient {chatId: string; title: string; kind: "dm" | "group" | "channel"}
export interface ForwardReview {
  accountId: string;
  messageId: string;
  recipients: ForwardRecipient[];
  context: string | null;
  more: boolean;
  canDropAuthor?: true;
  messageIds?: string[];
}
export interface ForwardSource {thread: ThreadKey; selection: ReplySelection}
export interface ForwardReviewRequest extends ForwardSource {query: string; additionalSources?: ForwardSource[]}

export const forwardBatchLimit = 16;
export const forwardSelectionLimit = 16;
export interface ForwardBatchRequest {thread: ThreadKey; context: string; targetChatIds: string[]; dropAuthor?: true; messageCount?: number}
export type ForwardStatus = "sent" | "refused" | "unknown" | "notAttempted";
export interface ForwardBatchResult {items: {chatId: string; status: ForwardStatus; forwarded?: number}[]}

export type ForwardClient = CoreClient & Pick<CoreOperations, "reviewMessageForward" | "forwardMessage">;

export function forwardSupported(client: CoreClient): client is ForwardClient {
  return typeof client.reviewMessageForward === "function" && typeof client.forwardMessage === "function";
}

function object(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}
function identifier(value: unknown): value is string {
  return typeof value === "string" && value.length > 0 && !value.startsWith("local:")
    && new TextEncoder().encode(value).length <= 256 && !/[\u0000-\u001f\u007f]/u.test(value);
}
function recipient(value: unknown): value is ForwardRecipient {
  return object(value) && Object.keys(value).length === 3 && identifier(value.chatId)
    && typeof value.title === "string" && value.title.length > 0 && new TextEncoder().encode(value.title).length <= 1024
    && (value.kind === "dm" || value.kind === "group" || value.kind === "channel");
}
function forwardThread(value: unknown): value is ThreadKey {
  return closed(value, ["accountId", "chatId", "topicId"]) && identifier(value.accountId) && identifier(value.chatId)
    && (value.topicId === null || identifier(value.topicId));
}
function forwardSelection(value: unknown, thread: ThreadKey): value is ReplySelection {
  return closed(value, ["messageId", "rowKey", "ownerContext"]) && identifier(value.messageId)
    && typeof value.rowKey === "string" && /^[1-9]\d{0,18}$/.test(value.rowKey) && BigInt(value.rowKey) <= 9223372036854775807n
    && closed(value.ownerContext, ["accountId", "sessionId", "contextToken"]) && value.ownerContext.accountId === thread.accountId
    && [value.ownerContext.sessionId, value.ownerContext.contextToken].every(id => typeof id === "string" && /^[a-f0-9]{32}$/.test(id));
}
export function validForwardSelectionReviewRequest(value: unknown): value is ForwardReviewRequest {
  if (!closed(value, ["thread", "selection", "query", "additionalSources"]) || !forwardThread(value.thread)
    || !forwardSelection(value.selection, value.thread) || typeof value.query !== "string"
    || !Array.isArray(value.additionalSources) || value.additionalSources.length < 1
    || value.additionalSources.length >= forwardSelectionLimit) return false;
  const first = value.thread;
  const ids = new Set([value.selection.messageId]);
  for (const source of value.additionalSources) {
    if (!closed(source, ["thread", "selection"]) || !forwardThread(source.thread)
      || source.thread.accountId !== first.accountId || source.thread.chatId !== first.chatId
      || !forwardSelection(source.selection, source.thread) || ids.has(source.selection.messageId)) return false;
    ids.add(source.selection.messageId);
  }
  return true;
}
export function validForwardReview(value: unknown, source: ForwardReviewRequest | ForwardSource): value is ForwardReview {
  const additional = "additionalSources" in source ? source.additionalSources ?? [] : [];
  const ids = [source.selection.messageId, ...additional.map(item => item.selection.messageId)];
  const required = ["accountId", "messageId", "recipients", "context", "more", ...(additional.length ? ["messageIds"] : [])];
  if (!(closed(value, required) || closed(value, [...required, "canDropAuthor"]) && value.canDropAuthor === true)
    || value.accountId !== source.thread.accountId
    || value.messageId !== source.selection.messageId || typeof value.more !== "boolean"
    || additional.length > 0 && (!Array.isArray(value.messageIds) || value.messageIds.length !== ids.length
      || ids.some((id, index) => id !== (value.messageIds as unknown[])[index]))
    || !Array.isArray(value.recipients) || value.recipients.length > 100 || !value.recipients.every(recipient)) return false;
  return new Set(value.recipients.map(row => row.chatId)).size === value.recipients.length
    && (value.recipients.length === 0 ? value.context === null && !value.more
      : typeof value.context === "string" && /^[a-f0-9]{32}$/u.test(value.context));
}

function validMessageCount(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 2 && value <= forwardSelectionLimit;
}

export function validForwardBatchRequest(value: unknown): value is ForwardBatchRequest {
  if (!object(value)) return false;
  const required = ["thread", "context", "targetChatIds",
    ...(Object.hasOwn(value, "dropAuthor") ? ["dropAuthor"] : []),
    ...(Object.hasOwn(value, "messageCount") ? ["messageCount"] : [])];
  if (!closed(value, required) || Object.hasOwn(value, "dropAuthor") && value.dropAuthor !== true
    || Object.hasOwn(value, "messageCount") && !validMessageCount(value.messageCount) || !forwardThread(value.thread)
    || typeof value.context !== "string" || !/^[a-f0-9]{32}$/u.test(value.context)
    || !Array.isArray(value.targetChatIds) || value.targetChatIds.length < 1 || value.targetChatIds.length > forwardBatchLimit) return false;
  const seen = new Set<string>();
  for (const id of value.targetChatIds) {
    if (!identifier(id) || seen.has(id)) return false;
    seen.add(id);
  }
  return true;
}

export function validForwardBatchResult(value: unknown, targetChatIds: readonly string[], messageCount?: number): value is ForwardBatchResult {
  if (!closed(value, ["items"]) || !Array.isArray(value.items)
    || value.items.length !== targetChatIds.length || value.items.length < 1 || value.items.length > forwardBatchLimit) return false;
  let stopped = false, progressed = false;
  for (const [index, item] of value.items.entries()) {
    if (!closed(item, messageCount === undefined ? ["chatId", "status"] : ["chatId", "status", "forwarded"])
      || item.chatId !== targetChatIds[index]) return false;
    const count = messageCount === undefined ? Number(item.status === "sent") : item.forwarded;
    if (typeof count !== "number" || !Number.isInteger(count) || count < 0 || count > (messageCount ?? 1)
      || (item.status === "sent") !== (count === (messageCount ?? 1))) return false;
    if (stopped) {
      if (item.status !== "notAttempted" || count !== 0) return false;
    } else if (item.status === "refused" || item.status === "unknown" || item.status === "notAttempted") stopped = true;
    else if (item.status !== "sent") return false;
    if (item.status !== "notAttempted" || count > 0) progressed = true;
  }
  return progressed;
}
