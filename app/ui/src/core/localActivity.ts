import { mediaThread } from "./emojiMedia";
import { closed } from "./groupCreate";
import type { ProfileSummary, ThreadKey } from ".";

export const activityKinds = ["online", "offline_was_online", "typing", "message", "edit", "read", "reaction"] as const;
export type LocalActivityKind = typeof activityKinds[number];
export interface LocalActivityView {
  thread: ThreadKey;
  userId: string;
  incarnation: string;
  status: ProfileSummary["status"];
  entries: { at: string; kind: LocalActivityKind }[];
}
export type ClearLocalActivity = Pick<LocalActivityView, "thread" | "userId" | "incarnation">;
export type LocalActivityMethod = "getLocalActivity" | "clearLocalActivity";

export function activityUserId(value: unknown): value is string {
  return typeof value === "string" && value.length > 0 && !value.startsWith("local:")
    && new TextEncoder().encode(value).length <= 256;
}

function activityTime(value: unknown): value is string {
  return typeof value === "string" && /^[1-9][0-9]{0,15}$/.test(value) && Number(value) <= 8_640_000_000_000_000;
}

export function nativeLastSeenIsVague(status: ProfileSummary["status"], now: number): boolean {
  if (status?.state === "online") return status.until !== null && Number(status.until) <= now;
  return status?.state !== "offline" || !activityTime(status.lastSeenAt) || Number(status.lastSeenAt) > now;
}

export function validLocalActivity(value: unknown, thread: ThreadKey): value is LocalActivityView {
  if (!closed(value, ["thread", "userId", "incarnation", "status", "entries"])
    || !mediaThread(value.thread) || value.thread.topicId !== null || thread.topicId !== null
    || value.thread.accountId !== thread.accountId || value.thread.chatId !== thread.chatId
    || !activityUserId(value.userId) || typeof value.incarnation !== "string"
    || !/^[1-9][0-9]{0,18}$/.test(value.incarnation)
    || !Array.isArray(value.entries) || value.entries.length > 10) return false;
  const status = value.status;
  if (status !== null && (!closed(status, ["state", "lastSeenAt", "until"])
    || typeof status.state !== "string" || status.state.length > 64
    || (status.lastSeenAt !== null && !activityTime(status.lastSeenAt))
    || (status.until !== null && !activityTime(status.until)))) return false;
  const entries = value.entries;
  return entries.every((entry, index) => closed(entry, ["at", "kind"]) && activityTime(entry.at)
    && activityKinds.some(kind => kind === entry.kind)
    && (index === 0 || Number(entries[index - 1].at) >= Number(entry.at)));
}
