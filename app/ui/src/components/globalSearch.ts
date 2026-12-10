import type { ChatSummary, CoreClient, GlobalSearchHit, GlobalSearchPage, GlobalSearchRequest, HistoryPage, TopicSummary } from "../core";
import { validCachedHistory, validHighlights } from "./thread/cachedSearch";
import { validTopic } from "./thread/topics";

const bytes = (value: string) => new TextEncoder().encode(value).length;
const object = (value: unknown): value is Record<string, unknown> => value !== null && typeof value === "object" && !Array.isArray(value);
const id = (value: unknown): value is string => typeof value === "string" && value.length > 0 && bytes(value) <= 256;
export const MAX_GLOBAL_QUERY_BYTES = 4096;

export function validGlobalSearchPage(value: unknown, request: GlobalSearchRequest): value is GlobalSearchPage {
  if (!object(value) || value.accountId !== request.accountId || value.offset !== request.offset
    || !(value.nextOffset === null || value.nextOffset === request.offset + 16)
    || !Array.isArray(value.invalidFilters) || !value.invalidFilters.every(filter => typeof filter === "string")
    || !Array.isArray(value.hits) || value.hits.length > 16
    || (value.hits.length === 0 ? value.context !== null : typeof value.context !== "string" || !/^[0-9a-f]{32}$/.test(value.context))) return false;
  const keys = new Set<string>();
  return value.hits.every(hit => {
    if (!object(hit) || !object(hit.thread) || !id(hit.thread.accountId) || !id(hit.thread.chatId)
      || (hit.thread.topicId !== null && !id(hit.thread.topicId))
      || (request.accountId !== null && request.accountId !== hit.thread.accountId)
      || !id(hit.messageId) || hit.messageId.startsWith("local:")
      || (hit.chatTitle !== null && typeof hit.chatTitle !== "string")
      || typeof hit.sentAt !== "string" || !/^-?(0|[1-9]\d{0,18})$/.test(hit.sentAt)
      || typeof hit.snippet !== "string" || !validHighlights(hit.snippetHighlights, hit.snippet)) return false;
    const key = globalHitKey(hit as unknown as GlobalSearchHit);
    if (keys.has(key)) return false;
    keys.add(key);
    return true;
  });
}

export function globalHitKey(hit: GlobalSearchHit) {
  return JSON.stringify([hit.thread.accountId, hit.thread.chatId, hit.thread.topicId, hit.messageId]);
}

export interface GlobalDestination {
  parent: ChatSummary;
  topic: TopicSummary | null;
  page: HistoryPage;
}

export async function openGlobalHit(client: CoreClient, hit: GlobalSearchHit, context: string, current: () => boolean): Promise<GlobalDestination | null> {
  if (!current()) return null;
  const { thread, messageId } = hit;
  const rows = await client.listChats({ accountId: thread.accountId, archived: null });
  if (!current()) return null;
  const parent = rows.find(row => row.thread.accountId === thread.accountId && row.thread.chatId === thread.chatId && row.thread.topicId === null);
  if (!parent) throw { code: "not_found" };
  let topic: TopicSummary | null = null;
  if (thread.topicId !== null) {
    if (!client.getChatTopic || parent.isForum !== true) throw { code: "not_found" };
    topic = await client.getChatTopic({ thread });
    if (!current()) return null;
    if (!validTopic(topic, parent.thread) || topic.thread.topicId !== thread.topicId) throw { code: "conflict" };
  }
  // Open the same issued hit last. The core compares its original storage
  // owner, chat and topic identity, history generation and cached message row.
  const page = await client.openCachedMessage({ thread, messageId, limit: 50, context });
  if (!current()) return null;
  if (!validCachedHistory(page, thread, messageId)) throw { code: "conflict" };
  return { parent, topic, page };
}
