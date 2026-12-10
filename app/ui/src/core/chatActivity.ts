import type { CoreChange, ThreadKey } from "./index";
import { closed } from "./groupCreate";
import { pinnedAccount } from "./pinnedOrder";

const actions = ["typing", "recording_voice", "recording_video", "uploading", "choosing_sticker", "playing", "speaking"] as const;
export type ChatActivityAction = typeof actions[number];
export type ChatActivityChange = ThreadKey & { kind: "chatActivity"; userId: string } & (
  { action: ChatActivityAction; expiresAt: string } | { action: "cancel"; expiresAt: null }
);

export function validChatActivityChange(value: unknown): value is ChatActivityChange {
  if (!closed(value, ["kind", "accountId", "chatId", "topicId", "userId", "action", "expiresAt"]) || value.kind !== "chatActivity"
    || !pinnedAccount(value.accountId) || !pinnedAccount(value.chatId) || !pinnedAccount(value.userId)
    || !(value.topicId === null || pinnedAccount(value.topicId))) return false;
  return value.action === "cancel" ? value.expiresAt === null
    : actions.some(action => action === value.action) && typeof value.expiresAt === "string"
      && /^(0|[1-9]\d{0,15})$/.test(value.expiresAt) && Number.isSafeInteger(Number(value.expiresAt));
}

export interface ChatActivity extends ThreadKey {
  userId: string;
  action: ChatActivityAction;
  deadline: number;
}

export const noChatActivity: readonly ChatActivity[] = [];
const maxLifetime = 6_000;
const maxActors = 256;

export function expireChatActivity(entries: readonly ChatActivity[], now: number): readonly ChatActivity[] {
  return entries.some(row => row.deadline <= now) ? entries.filter(row => row.deadline > now) : entries;
}

export function projectChatActivity(entries: readonly ChatActivity[], accountId: string, change: CoreChange,
  wall: number, now: number): readonly ChatActivity[] {
  if (change.kind === "reset" || change.kind === "inventory" || change.kind === "storageUnavailable") return noChatActivity;
  if (!("accountId" in change) || change.accountId !== accountId) return entries;
  const live = expireChatActivity(entries, now);
  if (change.kind === "accountActivityReset") return noChatActivity;
  if (change.kind === "historyClear") {
    return live.some(row => row.chatId === change.chatId) ? live.filter(row => row.chatId !== change.chatId) : live;
  }
  if (change.kind !== "chatActivity") return live;
  const sameActor = (row: ChatActivity) => row.accountId === accountId && row.chatId === change.chatId
    && row.topicId === change.topicId && row.userId === change.userId;
  if (change.action === "cancel") return live.some(sameActor) ? live.filter(row => !sameActor(row)) : live;
  const remaining = Number(change.expiresAt) - wall;
  if (remaining <= 0 || remaining > maxLifetime) return live;
  const { chatId, topicId, userId, action } = change;
  // Convert the App's absolute expiry on admission. Later wall-clock changes
  // cannot extend an already-received typing indicator.
  return [...live.filter(row => !sameActor(row)).slice(1 - maxActors),
    { accountId, chatId, topicId, userId, action, deadline: now + remaining }];
}

export function chatActivityFor(entries: readonly ChatActivity[], thread: ThreadKey, includeTopics: boolean, now: number): ChatActivityAction | null {
  for (let index = entries.length - 1; index >= 0; index--) {
    const { accountId, chatId, topicId, action, deadline } = entries[index];
    if (accountId === thread.accountId && chatId === thread.chatId && (includeTopics || topicId === thread.topicId) && deadline > now) return action;
  }
  return null;
}
