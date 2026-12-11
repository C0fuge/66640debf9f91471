import type { OutboxItem, ThreadKey } from "./index";

export const earliestScheduleDelay = 60_000;
export const latestScheduledTime = "2147483647000";

export function scheduledTime(value: unknown): value is string {
  if (typeof value !== "string" || !/^[1-9]\d{0,12}$/.test(value)) return false;
  const time = BigInt(value);
  return time % 1000n === 0n && time <= BigInt(latestScheduledTime) && time !== 2147483646000n;
}

export function validSchedulePlan(value: unknown, now = Date.now()): value is string {
  return scheduledTime(value) && Number(value) >= now + earliestScheduleDelay;
}

const object = (value: unknown): value is Record<string, unknown> =>
  value !== null && typeof value === "object" && !Array.isArray(value);
function decimal(value: unknown): value is string {
  return typeof value === "string" && /^-?(0|[1-9]\d{0,18})$/.test(value)
    && BigInt(value) >= -9223372036854775808n && BigInt(value) <= 9223372036854775807n;
}
const identifier = (value: unknown): value is string => typeof value === "string" && value.length > 0
  && value.length <= 256 && new TextEncoder().encode(value).length <= 256;

function validScheduledOutcome(value: Record<string, unknown>) {
  if (value.state !== "sent") return !Object.hasOwn(value, "scheduledMessageId")
    && (value.outcomeUnknown === false || value.state === "failed");
  const id = value.scheduledMessageId;
  return value.outcomeUnknown === false && Object.hasOwn(value, "scheduledMessageId")
    && identifier(id) && !id.startsWith("local:") && !/[\ud800-\udfff]/u.test(id);
}

export function validTextAcceptance(value: unknown, thread: ThreadKey, scheduleAt?: string): value is OutboxItem {
  if (!object(value) || !object(value.thread)) return false;
  return value.kind === "sendText" && identifier(value.id)
    && value.thread.accountId === thread.accountId && value.thread.chatId === thread.chatId && value.thread.topicId === thread.topicId
    && typeof value.state === "string" && ["queued", "sending", "sent", "failed", "cancelled"].includes(value.state)
    && typeof value.outcomeUnknown === "boolean" && value.doneBytes === null && value.totalBytes === null
    && (value.nextAttemptAt === null || value.state === "queued" && decimal(value.nextAttemptAt))
    && (scheduleAt === undefined
      ? !Object.hasOwn(value, "scheduleAt") && !Object.hasOwn(value, "scheduledMessageId")
        && (value.echoRowKey === null || decimal(value.echoRowKey) && BigInt(value.echoRowKey) > 0n)
      : scheduledTime(scheduleAt) && value.scheduleAt === scheduleAt && value.echoRowKey === null && validScheduledOutcome(value));
}

export function scheduledTextOutboxStatus(item: OutboxItem, scope: ThreadKey) {
  if (!Object.hasOwn(item, "scheduleAt") && !Object.hasOwn(item, "scheduledMessageId")) return null;
  const { thread, scheduleAt } = item;
  if (thread.accountId !== scope.accountId || thread.chatId !== scope.chatId
    || scope.topicId !== null && thread.topicId !== scope.topicId
    || !scheduledTime(scheduleAt) || !validTextAcceptance(item, thread, scheduleAt) || item.outcomeUnknown) return "unconfirmed";
  return item.state === "sent" ? "confirmed" : null;
}
