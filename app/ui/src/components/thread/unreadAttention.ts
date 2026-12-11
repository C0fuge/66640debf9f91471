import type { CoreClient, HistoryPage, UnreadAttentionList, UnreadAttentionScope } from "../../core";
import { validUnreadAttentionList } from "../../core/unreadAttention";
import { validCachedHistory } from "./cachedSearch";
import { outcomeUnknown } from "./actions";
import { failureCode, threadId } from "./shared";

const attentionNotConfirmed = "Could not confirm marking these messages read. Check the unread count.";

type MarkState = { pending: boolean; uncertain: Set<string> };
const clientMarks = new WeakMap<CoreClient, Map<string, MarkState>>();
const markCapacity = 256;

function markLedger(client: CoreClient) {
  let marks = clientMarks.get(client);
  if (!marks) {
    marks = new Map();
    clientMarks.set(client, marks);
  }
  return marks;
}

export function unreadAttentionSession(client: CoreClient) {
  // Review progress is mounted-view state. The fact an original write may have
  // happened survives that view, including transport/lock resets and remounts.
  let epoch = 0;
  const batches = new Map<string, UnreadAttentionList & { visited: number }>();
  const marks = markLedger(client);
  const scopeKey = ({ thread, kind }: UnreadAttentionScope) => JSON.stringify([threadId(thread), kind]);

  return {
    invalidate() {
      ++epoch;
      batches.clear();
    },
    async visit(scope: UnreadAttentionScope, mayMark: boolean, visible: () => boolean,
      display: (page: HistoryPage, current: () => boolean) => Promise<(() => boolean) | null>) {
      const { listUnreadAttention: list, openUnreadAttention: open, markUnreadAttentionRead: mark } = client;
      if (!list || !open || !mark || !visible()) return "";
      const key = scopeKey(scope);
      const original = epoch;
      const current = () => original === epoch && visible();
      let batch = batches.get(key);
      let stillDisplayed: (() => boolean) | null;
      try {
        if (!batch) {
          const value = await list.call(client, scope);
          if (!current()) return "";
          if (!validUnreadAttentionList(value)) return "Unread messages could not be opened.";
          if (!value.messageIds.length) return "No unread message targets were returned.";
          batch = { reviewId: value.reviewId, messageIds: value.messageIds.slice(), complete: value.complete, visited: 0 };
          batches.set(key, batch);
        }
        const messageId = batch.messageIds[batch.visited];
        const page = await open.call(client, { ...scope, reviewId: batch.reviewId, messageId, limit: 50 });
        if (!current()) {
          if (batches.get(key) === batch) batches.delete(key);
          return "";
        }
        if (!validCachedHistory(page, scope.thread, messageId)
          || !page.items.some(item => item.kind === "message" && item.message.messageId === messageId && !item.message.deleted)) {
          throw { code: "conflict" };
        }
        stillDisplayed = await display(page, current);
        if (!stillDisplayed || !current()) {
          if (batches.get(key) === batch) batches.delete(key);
          return current() ? "Unread messages could not be opened." : "";
        }
        if (++batch.visited < batch.messageIds.length) return "";
        batches.delete(key);
      } catch {
        if (batches.get(key) === batch) batches.delete(key);
        return current() ? "Unread messages could not be opened." : "";
      }
      if (!mayMark) return "Open a topic to mark its unread messages.";
      if (!batch.complete) return "Could not verify the full unread list. The unread count was kept.";
      const overlapsUnconfirmed = (state: MarkState | undefined) =>
        state && batch.messageIds.some(id => state.uncertain.has(id));
      if (overlapsUnconfirmed(marks.get(key))) return attentionNotConfirmed;

      try {
        const ghost = await client.getGhostMode?.({});
        if (!current()) return "";
        if (ghost?.enabled === true) return "Unread counts were kept in ghost mode.";
        if (ghost?.enabled !== false) return "Marking these messages read is unavailable.";
      } catch {
        return current() ? "Marking these messages read is unavailable." : "";
      }
      // A replacement view can finish the same batch while the preference read
      // is pending. Recheck both the displayed target and the receipt before dispatch.
      if (!current() || !stillDisplayed()) return "";
      const prior = marks.get(key);
      if (overlapsUnconfirmed(prior)) return attentionNotConfirmed;
      if (prior?.pending || (prior ? prior.uncertain.size + batch.messageIds.length > 2000 : marks.size >= markCapacity)) {
        return "Marking these messages read is unavailable.";
      }
      const state = prior ?? { pending: false, uncertain: new Set<string>() };
      state.pending = true;
      marks.set(key, state);
      try {
        if (await mark.call(client, { ...scope, reviewId: batch.reviewId, messageIds: batch.messageIds }) !== null) throw { outcomeUnknown: true };
        return "";
      } catch (error) {
        const refused = ["invalid_request", "unsupported", "conflict", "not_found"].includes(failureCode(error) ?? "");
        if (outcomeUnknown(error) || !refused) {
          for (const id of batch.messageIds) state.uncertain.add(id);
          return current() ? attentionNotConfirmed : "";
        }
        return current() ? "Marking these messages read is unavailable." : "";
      } finally {
        state.pending = false;
        if (!state.uncertain.size) marks.delete(key);
      }
    },
  };
}
