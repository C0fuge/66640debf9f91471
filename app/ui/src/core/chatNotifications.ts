import { closed } from "./groupCreate";
import { pinnedAccount } from "./pinnedOrder";

export const chatNotificationModes = ["default", "always", "never"] as const;
export type ChatNotificationMode = typeof chatNotificationModes[number];
export type NotificationThread = { accountId: string; chatId: string; topicId: null };
export type NotificationSoundView = { thread: NotificationThread; customSound: boolean; revision: string };
export type SetChatNotificationSound = { thread: NotificationThread; expectedRevision: string };
export type NotificationModeView = { thread: NotificationThread; mode: ChatNotificationMode; revision: string };
export type SetChatNotificationMode = Omit<NotificationModeView, "revision"> & { expectedMode: ChatNotificationMode; expectedRevision: string };
export type NotificationException = Omit<NotificationModeView, "revision"> & { title: string; muted: boolean; customSound: boolean };
export type NotificationExceptionsParams = { cursor?: string | null };
export type NotificationExceptionsPage = { items: NotificationException[]; nextCursor?: string };

export const chatNotificationMethods = ["getChatNotificationMode", "setChatNotificationMode", "listChatNotificationExceptions",
  "getChatNotificationSound", "chooseChatNotificationSound", "resetChatNotificationSound"] as const;
export type ChatNotificationMethod = typeof chatNotificationMethods[number];

export const isChatNotificationMode = (value: unknown): value is ChatNotificationMode =>
  chatNotificationModes.some(mode => mode === value);
export function notificationThreadKey(thread: NotificationThread) {
  return JSON.stringify([thread.accountId, thread.chatId]);
}

function validThread(value: unknown): value is NotificationThread {
  return closed(value, ["accountId", "chatId", "topicId"])
    && pinnedAccount(value.accountId) && pinnedAccount(value.chatId) && value.topicId === null;
}

function validCursor(value: unknown): value is string {
  return typeof value === "string" && value.length > 0 && value.length <= 41 && !/[^ -~]/.test(value);
}

function validRevision(value: unknown): value is string {
  return typeof value === "string" && value.length === 64 && /^[0-9a-f]+$/.test(value);
}

export function validChatNotificationParams(method: ChatNotificationMethod, value: unknown): boolean {
  if (method === "listChatNotificationExceptions") {
    return closed(value, []) || closed(value, ["cursor"]) && (value.cursor === null || validCursor(value.cursor));
  }
  if (method === "setChatNotificationMode") {
    return closed(value, ["thread", "mode", "expectedMode", "expectedRevision"]) && validThread(value.thread)
      && isChatNotificationMode(value.mode) && isChatNotificationMode(value.expectedMode) && validRevision(value.expectedRevision);
  }
  if (method === "chooseChatNotificationSound" || method === "resetChatNotificationSound") {
    return closed(value, ["thread", "expectedRevision"]) && validThread(value.thread) && validRevision(value.expectedRevision);
  }
  return closed(value, ["thread"]) && validThread(value.thread);
}

export function validChatNotificationView(value: unknown, thread: NotificationThread,
  requested?: { mode: ChatNotificationMode; expectedRevision: string }):
  value is NotificationModeView {
  return closed(value, ["thread", "mode", "revision"]) && validThread(value.thread) && validRevision(value.revision)
    && notificationThreadKey(value.thread) === notificationThreadKey(thread)
    && isChatNotificationMode(value.mode) && (!requested || value.mode === requested.mode && value.revision === requested.expectedRevision);
}

export function validChatNotificationSound(value: unknown, thread: NotificationThread): value is NotificationSoundView {
  return closed(value, ["thread", "customSound", "revision"]) && validThread(value.thread) && validRevision(value.revision)
    && notificationThreadKey(value.thread) === notificationThreadKey(thread) && typeof value.customSound === "boolean";
}

export function validNotificationExceptions(value: unknown): value is NotificationExceptionsPage {
  if (!(closed(value, ["items"]) || closed(value, ["items", "nextCursor"]) && validCursor(value.nextCursor))
    || !Array.isArray(value.items) || value.items.length > 100) return false;
  const seen = new Set<string>();
  for (const item of value.items) {
    if (!closed(item, ["thread", "title", "mode", "muted", "customSound"]) || !validThread(item.thread)
      || typeof item.title !== "string" || item.title.length > 1024 || !isChatNotificationMode(item.mode)
      || typeof item.muted !== "boolean" || typeof item.customSound !== "boolean"
      || item.mode === "default" && !item.muted && !item.customSound) return false;
    const key = notificationThreadKey(item.thread);
    if (seen.has(key)) return false;
    seen.add(key);
  }
  return true;
}
