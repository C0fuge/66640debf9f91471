import type { OutboxItem, ThreadKey } from "./index";

export const earliestScheduleDelay = 60_000;
export const latestScheduledTime = "2147483647000";
export const whenOnlineScheduledTime = "2147483646000";

export function scheduledTime(value: unknown): value is string {
  if (typeof value !== "string" || !/^[1-9]\d{0,12}$/.test(value)) return false;
  const time = BigInt(value);
  return time % 1000n === 0n && time <= BigInt(latestScheduledTime) && value !== whenOnlineScheduledTime;
}

export function validSchedulePlan(value: unknown, now = Date.now()): value is string {
  return scheduledTime(value) && Number(value) >= now + earliestScheduleDelay;
}

export const telegramScheduledId = (value: unknown): value is string =>
  typeof value === "string" && /^[1-9]\d{0,9}$/.test(value) && BigInt(value) <= 2147483647n;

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

function validAcceptance(value: unknown, thread: ThreadKey): value is Record<string, unknown> {
  if (!object(value) || !object(value.thread)) return false;
  return identifier(value.id)
    && value.thread.accountId === thread.accountId && value.thread.chatId === thread.chatId && value.thread.topicId === thread.topicId
    && typeof value.state === "string" && ["queued", "sending", "sent", "failed", "cancelled"].includes(value.state)
    && typeof value.outcomeUnknown === "boolean"
    && (value.nextAttemptAt === null || value.state === "queued" && decimal(value.nextAttemptAt));
}

export function validTextAcceptance(value: unknown, thread: ThreadKey, scheduleAt?: string): value is OutboxItem {
  return validAcceptance(value, thread) && value.kind === "sendText" && value.doneBytes === null && value.totalBytes === null
    && (scheduleAt === undefined
      ? !Object.hasOwn(value, "scheduleAt") && !Object.hasOwn(value, "scheduledMessageId")
        && (value.echoRowKey === null || decimal(value.echoRowKey) && BigInt(value.echoRowKey) > 0n)
      : scheduledTime(scheduleAt) && value.scheduleAt === scheduleAt && value.echoRowKey === null && validScheduledOutcome(value));
}

const progressBytes = (value: string | null) => value === null || decimal(value) && BigInt(value) >= 0n;
function validScheduledFileOutbox(item: OutboxItem, scheduleAt: string) {
  const { thread, doneBytes, totalBytes, scheduledMessageId } = item;
  return validAcceptance(item, thread) && item.kind === "sendFile" && item.scheduleAt === scheduleAt
    && item.echoRowKey === null && !Object.hasOwn(item, "messageId") && validScheduledOutcome(item)
    && progressBytes(doneBytes) && progressBytes(totalBytes)
    && (doneBytes === null || totalBytes === null || BigInt(doneBytes) <= BigInt(totalBytes))
    && (item.state !== "sent" || telegramScheduledId(scheduledMessageId));
}

const hasScheduleFields = (item: OutboxItem) => Object.hasOwn(item, "scheduleAt") || Object.hasOwn(item, "scheduledMessageId");
export const isScheduledFileOutboxItem = (item: OutboxItem) => item.kind === "sendFile" && hasScheduleFields(item);

export function scheduledOutboxStatus(item: OutboxItem, scope: ThreadKey) {
  if (!hasScheduleFields(item)) return null;
  const { thread, scheduleAt } = item;
  if (thread.accountId !== scope.accountId || thread.chatId !== scope.chatId
    || scope.topicId !== null && thread.topicId !== scope.topicId
    || !scheduledTime(scheduleAt) || item.outcomeUnknown
    || !(item.kind === "sendFile" ? validScheduledFileOutbox(item, scheduleAt) : validTextAcceptance(item, thread, scheduleAt))) return "unconfirmed";
  return item.state === "sent" ? "confirmed" : null;
}
