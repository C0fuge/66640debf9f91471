import type { AccountSummary, CoreClient, MediaAccess, MediaJob, MediaJobPage, MediaStart, Message, PluginSummary, ThreadKey } from "../../core";
import { isObject } from "../../core/adapters/client";
import { outcomeUnknown } from "./actions";
import { isAttachmentId, selectAlbumAttachment } from "./albumAttachments";
import { failureCode, threadId } from "./shared";

const states = new Set(["queued", "running", "choosing", "committing", "cancelling", "succeeded", "failed", "cancelled", "unknown"]);
const reasons = new Set(["notCached", "unsafeCache", "changed", "tooLarge", "destinationExists", "unsupportedDestination", "unavailable", "internal"]);
export const terminalMediaStates = new Set(["succeeded", "failed", "cancelled", "unknown"]);
export interface MediaIntent extends MediaStart { kind: "download" | "save"; phase: "starting" | "unknown" }
interface Ledger {
  sessionId: string | null;
  pending: Map<string, MediaIntent>;
  scopes: Map<string, ThreadKey>;
  uncertainCancels: Map<string, number>;
  cancelling: Set<string>;
  readEpoch: number;
  downloads: Map<string, { identity: string; job: MediaJob }>;
  downloadIntents: Map<string, string>;
  listeners: Set<() => void>;
}
const ledgers = new WeakMap<CoreClient, Ledger>();
function ledger(client: CoreClient) {
  let value = ledgers.get(client);
  if (!value) {
    value = { sessionId: null, pending: new Map(), scopes: new Map(), uncertainCancels: new Map(), cancelling: new Set(), readEpoch: 0,
      downloads: new Map(), downloadIntents: new Map(), listeners: new Set() };
    ledgers.set(client, value);
  }
  return value;
}
const opaque = (value: unknown): value is string => typeof value === "string" && value.length > 0 && new TextEncoder().encode(value).length <= 256;
const bytes = (value: unknown) => value === null || typeof value === "string" && /^(0|[1-9][0-9]{0,19})$/.test(value) && BigInt(value) <= 18446744073709551615n;
const sameThread = (a: ThreadKey, b: ThreadKey) => threadId(a) === threadId(b);
const cancelKey = (job: MediaJob) => JSON.stringify([job.sessionId, threadId(job.thread), job.id, job.requestKey, job.kind, job.messageId, job.attachmentId]);
const invalidReply = () => ({ code: "unavailable", outcomeUnknown: true });
type MediaTarget = Pick<MediaStart, "thread" | "messageId" | "attachmentId">;
const downloadKey = (target: MediaTarget) => JSON.stringify([threadId(target.thread), target.messageId, target.attachmentId]);

export function subscribeMediaDownloads(client: CoreClient, listener: () => void) {
  const { listeners } = ledger(client);
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function observedMediaDownload(client: CoreClient, target: MediaTarget, identity: string) {
  const current = ledger(client).downloads.get(downloadKey(target));
  return current?.identity === identity ? current.job : undefined;
}

export function forgetMediaDownloads(client: CoreClient, scope?: { accountId: string; chatId?: string }) {
  const value = ledger(client);
  const matches = (thread: ThreadKey) => !scope || thread.accountId === scope.accountId
    && (scope.chatId === undefined || thread.chatId === scope.chatId);
  for (const [key, { job }] of value.downloads) {
    if (matches(job.thread)) value.downloads.delete(key);
  }
  for (const [key, intent] of value.pending) {
    if (matches(intent.thread)) value.downloadIntents.delete(key);
  }
  value.listeners.forEach(listener => listener());
}

function learnDownload(value: Ledger, job: MediaJob, identity?: string) {
  if (job.kind !== "download" || value.sessionId !== job.sessionId) return;
  const key = downloadKey(job);
  const previous = value.downloads.get(key);
  const same = previous && sameMediaReceipt(job, previous.job) ? previous : undefined;
  const attach = identity ?? same?.identity;
  if (attach === undefined || same && (same.job === job || terminalMediaStates.has(same.job.state)
    || same.job.cancelRequested && !job.cancelRequested && !terminalMediaStates.has(job.state))) return;
  value.downloads.set(key, { identity: attach, job });
  value.listeners.forEach(listener => listener());
}

export function sameMediaTarget(a: MediaTarget, b: MediaTarget) {
  return sameThread(a.thread, b.thread) && a.messageId === b.messageId && a.attachmentId === b.attachmentId;
}

export function sameMediaReceipt(job: MediaJob, expected: MediaJob | MediaIntent) {
  return job.sessionId === expected.sessionId && job.requestKey === expected.requestKey && job.kind === expected.kind
    && sameMediaTarget(job, expected) && (!("id" in expected) || job.id === expected.id);
}

export function mediaJobProgress(job: MediaJob) {
  if (job.doneBytes === null || job.totalBytes === null) return undefined;
  const done = BigInt(job.doneBytes), total = BigInt(job.totalBytes);
  return total > 0n && done <= total ? Number(done * 1000n / total) : undefined;
}

export function isMediaJob(value: unknown): value is MediaJob {
  if (!isObject(value) || !isObject(value.thread)) return false;
  return opaque(value.id) && opaque(value.sessionId) && typeof value.requestKey === "string" && /^[A-Za-z0-9_-]{1,64}$/.test(value.requestKey)
    && opaque(value.thread.accountId) && opaque(value.thread.chatId) && (value.thread.topicId === null || opaque(value.thread.topicId))
    && opaque(value.messageId) && (value.attachmentId === undefined || isAttachmentId(value.attachmentId))
    && (value.kind === "download" || value.kind === "save") && states.has(String(value.state))
    && typeof value.cancelRequested === "boolean" && bytes(value.doneBytes) && bytes(value.totalBytes)
    && (value.error === null || isObject(value.error) && failureCode(value.error) !== undefined
      && reasons.has(String(value.error.reason)) && typeof value.error.outcomeUnknown === "boolean");
}

export function isMediaJobPage(value: unknown, thread: ThreadKey, requestKey: string | null): value is MediaJobPage {
  return isObject(value) && opaque(value.sessionId) && Array.isArray(value.jobs) && value.jobs.length <= (requestKey === null ? 16 : 1)
    && new Set(value.jobs.map(job => isObject(job) ? job.id : null)).size === value.jobs.length
    && value.jobs.every(job => isMediaJob(job) && job.sessionId === value.sessionId && sameThread(job.thread, thread)
      && (requestKey === null || job.requestKey === requestKey))
    && (value.nextCursor === null || requestKey === null && typeof value.nextCursor === "string" && value.nextCursor.length > 0 && value.nextCursor.length <= 4096)
    && Number.isSafeInteger(value.remainingRequestKeys) && Number(value.remainingRequestKeys) >= 0 && Number(value.remainingRequestKeys) <= 4096;
}

export function pendingMediaIntents(client: CoreClient, thread: ThreadKey, messageId?: string, attachmentId?: string) {
  return [...ledger(client).pending.values()].filter(intent => messageId === undefined ? sameThread(intent.thread, thread)
    : sameMediaTarget(intent, { thread, messageId, attachmentId }));
}

export function observedMediaScopes(client: CoreClient, thread: ThreadKey) {
  const value = ledger(client);
  const scopes = new Map([[threadId(thread), thread], ...[...value.scopes],
    ...[...value.pending.values()].map(intent => [threadId(intent.thread), intent.thread] as const)]);
  return [...scopes.values()].filter(scope => scope.accountId === thread.accountId && scope.chatId === thread.chatId);
}

// Apply only after the mounted reader's generation/selection guard accepts a page.
export function mediaReadEpoch(client: CoreClient) { return ledger(client).readEpoch; }

export function learnMediaPage(client: CoreClient, thread: ThreadKey, page: MediaJobPage, readEpoch = mediaReadEpoch(client)) {
  const value = ledger(client);
  if (value.sessionId !== page.sessionId) {
    value.scopes.clear();
    value.uncertainCancels.clear();
    value.sessionId = page.sessionId;
    value.downloads.clear();
    value.listeners.forEach(listener => listener());
  }
  if (page.jobs.length && value.scopes.size < 4096) value.scopes.set(threadId(thread), { ...thread });
  for (const job of page.jobs) {
    const intent = value.pending.get(job.requestKey);
    if (intent && sameMediaReceipt(job, intent)) {
      value.pending.delete(job.requestKey);
      learnDownload(value, job, value.downloadIntents.get(job.requestKey));
      value.downloadIntents.delete(job.requestKey);
    } else learnDownload(value, job);
    const key = cancelKey(job);
    const blockedUntil = value.uncertainCancels.get(key);
    if (blockedUntil !== undefined && readEpoch >= blockedUntil) {
      value.uncertainCancels.delete(key);
      value.listeners.forEach(listener => listener());
    }
  }
}

export function acknowledgeOldMediaIntent(client: CoreClient, intent: MediaIntent, currentSession: string) {
  const value = ledger(client);
  if (intent.sessionId !== currentSession && value.pending.get(intent.requestKey) === intent) {
    value.pending.delete(intent.requestKey);
    value.downloadIntents.delete(intent.requestKey);
  }
}

export async function startMediaIntent(client: CoreClient, thread: ThreadKey, messageId: string, kind: "download" | "save",
  page: MediaJobPage, newKey: () => string = () => crypto.randomUUID(), attachmentId?: string, downloadIdentity?: string): Promise<MediaJob> {
  const value = ledger(client);
  if (attachmentId !== undefined && !isAttachmentId(attachmentId)) throw { code: "invalid_request" };
  if (page.remainingRequestKeys === 0 || value.pending.size >= 4096 || pendingMediaIntents(client, thread, messageId, attachmentId).length
    || value.scopes.size >= 4096 && !value.scopes.has(threadId(thread))) throw { code: "conflict" };
  const requestKey = newKey();
  if (!/^[A-Za-z0-9_-]{1,64}$/.test(requestKey) || value.pending.has(requestKey)) throw { code: "invalid_request" };
  const params: MediaStart = { thread: { ...thread }, messageId, sessionId: page.sessionId, requestKey };
  if (attachmentId !== undefined) params.attachmentId = attachmentId;
  const intent: MediaIntent = { ...params, kind, phase: "starting" };
  value.pending.set(requestKey, intent); // Reserve before the first dispatch/await.
  if (kind === "download" && downloadIdentity !== undefined) value.downloadIntents.set(requestKey, downloadIdentity);
  value.scopes.set(threadId(thread), params.thread);
  try {
    const job = kind === "download" ? await client.startMediaDownload(params) : await client.startMediaSave(params);
    if (!isMediaJob(job) || job.sessionId !== params.sessionId || job.requestKey !== requestKey
      || job.kind !== kind || !sameMediaTarget(job, params)) throw invalidReply();
    if (value.pending.get(requestKey) === intent) {
      value.pending.delete(requestKey);
      learnDownload(value, job, value.downloadIntents.get(requestKey));
      value.downloadIntents.delete(requestKey);
    }
    return job;
  } catch (cause) {
    if (outcomeUnknown(cause) || failureCode(cause) === undefined) intent.phase = "unknown";
    else if (value.pending.get(requestKey) === intent) {
      value.pending.delete(requestKey);
      value.downloadIntents.delete(requestKey);
    }
    throw cause;
  }
}

export function mediaCancelNeedsRead(client: CoreClient, job: MediaJob) {
  const value = ledger(client);
  return value.cancelling.has(cancelKey(job)) || value.uncertainCancels.has(cancelKey(job));
}
export async function cancelMediaReceipt(client: CoreClient, job: MediaJob): Promise<MediaJob> {
  const value = ledger(client);
  const key = cancelKey(job);
  if (mediaCancelNeedsRead(client, job)) throw { code: "conflict" };
  value.cancelling.add(key);
  try {
    const next = await client.cancelMediaJob({ thread: job.thread, sessionId: job.sessionId, jobId: job.id });
    if (!isMediaJob(next) || !sameMediaReceipt(next, job)) throw invalidReply();
    learnDownload(value, next);
    return next;
  } catch (cause) {
    if (outcomeUnknown(cause) || failureCode(cause) === undefined) value.uncertainCancels.set(key, ++value.readEpoch);
    throw cause;
  } finally { value.cancelling.delete(key); }
}

export function mediaPermissions(client: CoreClient, plugin: PluginSummary | null | undefined, account: AccountSummary | null | undefined,
  access: MediaAccess | undefined, message: Message, attachmentId?: string) {
  const attachment = attachmentId === undefined ? message.attachment : selectAlbumAttachment(message, attachmentId);
  const confirmed = !message.deleted && !message.messageId.startsWith("local:") && !["sending", "failed"].includes(message.delivery ?? "")
    && !!(attachment || attachmentId === undefined && message.mediaKind);
  const cap = plugin?.capabilities?.["media.download"];
  const tooLarge = !!attachment?.bytes && bytes(attachment.bytes) && BigInt(attachment.bytes) > 2147483648n;
  return { download: confirmed && !tooLarge && !!account?.enabled && account.phase === "running" && plugin?.phase === "running"
      && (attachmentId === undefined || plugin.capabilities?.["media.attachments"] === true)
      && (cap === true || typeof cap === "object" && cap !== null) && typeof client.startMediaDownload === "function",
    save: confirmed && !tooLarge && !!account?.enabled && access?.saveCopy === true && typeof client.startMediaSave === "function" };
}

const jobErrors: Record<string, string> = {
  notCached: "The attachment is not cached. Download it before saving a copy.",
  unsafeCache: "The cached attachment could not be safely accessed.", changed: "The attachment changed before the operation completed.",
  tooLarge: "This attachment exceeds the 2 GiB limit.", destinationExists: "That name already exists. Choose an unused name for a new copy.",
  unsupportedDestination: "This destination cannot safely publish a new copy.", unavailable: "The operation is unavailable.",
  internal: "The operation could not be completed.",
};
export function mediaJobError(job: MediaJob) {
  const error = job.error;
  return error ? (error.outcomeUnknown ? "The result is unknown. A saved copy may already exist; review before another action. " : "") + jobErrors[error.reason] : "";
}
