import type { AccountSummary, ChatSummary, HistoryPage, PluginSummary, ReplySelection, ThreadKey } from "./index";
import { emojiId, mediaThread } from "./emojiMedia";
import { closed } from "./groupCreate";
import { cachedMediaToken } from "./mediaSource";
import { pinnedAccount } from "./pinnedOrder";

export type ConversationRead = { thread: ThreadKey; selection: ReplySelection };
export const validReadScopeToken = (value: unknown): value is string => typeof value === "string" && /^[0-9a-f]{64}$/.test(value);

export function validConversationRead(value: unknown): value is ConversationRead {
  if (!closed(value, ["thread", "selection"]) || !mediaThread(value.thread)) return false;
  const { selection, thread } = value;
  return closed(selection, ["messageId", "rowKey", "ownerContext"])
    && pinnedAccount(selection.messageId) && !selection.messageId.startsWith("local:") && emojiId(selection.rowKey)
    && closed(selection.ownerContext, ["accountId", "sessionId", "contextToken"])
    && selection.ownerContext.accountId === thread.accountId
    && cachedMediaToken(selection.ownerContext.sessionId) && cachedMediaToken(selection.ownerContext.contextToken);
}

export function conversationReadSupport(chat: ChatSummary, account?: AccountSummary | null, plugin?: PluginSummary | null) {
  return !!account && account.accountId === chat.thread.accountId && account.pluginId === plugin?.pluginId
    && plugin.capabilities?.read_receipts === true
    && (chat.thread.topicId === null ? chat.isForum !== true : chat.isForum === true && account.pluginId === "telegram");
}

/** Only call this for a verified current latest/refresh request, never a composed or targeted history page. */
export function latestConversationRead(thread: ThreadKey, page: HistoryPage | null, pluginId: string): ConversationRead | null {
  if (!page?.ownerContext || !page.readSelection || page.ownerContext.accountId !== thread.accountId
    || page.readSelection.ownerContext?.contextToken === page.ownerContext.contextToken
    || page.target != null || page.moreNewer !== false) return null;
  // MAX's latest page has an exact local tail even though older pages use a partial timestamp cursor.
  if (page.timestampHistory !== undefined && !(pluginId === "max" && page.timestampHistory === "partial")) return null;
  for (let index = page.items.length - 1; index >= 0; --index) {
    const item = page.items[index];
    // A gap after the candidate can conceal newer incoming messages. An
    // earlier marker does not itself prevent a read through the known tail.
    if (item.kind === "gap") return null;
    const message = item.message;
    if (message.topicId !== thread.topicId || message.direction !== "in" || message.deleted
      || message.messageId.startsWith("local:") || message.delivery === "sending" || message.delivery === "failed") continue;
    const input = { thread, selection: page.readSelection };
    return validConversationRead(input) && input.selection.messageId === message.messageId && input.selection.rowKey === message.rowKey ? input : null;
  }
  return null;
}
