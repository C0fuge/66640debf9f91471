import type { AccountSummary, ChatSummary, PluginSummary, UnreadAttentionKind, UnreadAttentionList, UnreadAttentionMethod } from "./index";
import { closed } from "./groupCreate";
import { mediaThread } from "./emojiMedia";

const unreadAttentionLimit = 200;
const reviewId = (value: unknown) => typeof value === "string" && /^[0-9a-f]{32}$/.test(value);

export function unreadAttentionId(value: unknown): value is string {
  return typeof value === "string" && /^[1-9][0-9]{0,9}$/.test(value) && Number(value) <= 2147483647;
}

function orderedIds(value: unknown): value is string[] {
  if (!Array.isArray(value) || value.length > unreadAttentionLimit) return false;
  let previous = 0;
  for (const id of value) {
    if (!unreadAttentionId(id) || Number(id) <= previous) return false;
    previous = Number(id);
  }
  return true;
}

export function validUnreadAttentionList(value: unknown): value is UnreadAttentionList {
  return closed(value, ["reviewId", "messageIds", "complete"]) && reviewId(value.reviewId) && orderedIds(value.messageIds)
    && typeof value.complete === "boolean" && (!value.complete || value.messageIds.length < unreadAttentionLimit);
}

export function validUnreadAttentionParams(method: UnreadAttentionMethod, value: unknown) {
  const keys = ["thread", "kind"];
  if (method === "openUnreadAttention") keys.push("reviewId", "messageId", "limit");
  if (method === "markUnreadAttentionRead") keys.push("reviewId", "messageIds");
  if (!closed(value, keys) || !mediaThread(value.thread) || value.thread.topicId !== null && !unreadAttentionId(value.thread.topicId)
    || value.kind !== "mention" && value.kind !== "reaction") return false;
  if (method === "openUnreadAttention") return reviewId(value.reviewId) && unreadAttentionId(value.messageId)
    && typeof value.limit === "number" && Number.isInteger(value.limit) && value.limit >= 1 && value.limit <= 100;
  if (method === "markUnreadAttentionRead") return reviewId(value.reviewId) && orderedIds(value.messageIds) && value.messageIds.length > 0
    && value.messageIds.length < unreadAttentionLimit;
  return true;
}

export function unreadAttentionSupport(kind: UnreadAttentionKind, chat: ChatSummary, account?: AccountSummary | null, plugin?: PluginSummary | null) {
  if (account?.accountId !== chat.thread.accountId || account.pluginId !== "telegram" || plugin?.pluginId !== "telegram"
    || plugin.capabilities?.[kind === "mention" ? "mentions.unread" : "reactions.unread"] !== true) return false;
  if (chat.thread.topicId !== null && (chat.isForum !== true || plugin.capabilities.topics !== true || !unreadAttentionId(chat.thread.topicId))) return false;
  return kind === "mention" ? ["group", "supergroup", "basicGroup"].includes(chat.kind)
    : ["private", "direct", "dm", "group", "supergroup", "basicGroup", "channel"].includes(chat.kind);
}
