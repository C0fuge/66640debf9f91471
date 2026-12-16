import { translate, type Locale } from "../../i18n";
import type { CoreChange, CoreClient, FileStage, FileStagePage, Inventory, OutboxItem, ReplySelection, ThreadKey } from "../../core";
import { isObject } from "../../core/adapters/client";
import { validConversationRead } from "../../core/conversationRead";
import type { ComposerDraftReply } from "../../core/composerDraft";
import { recordingStageKind, validCaption, validScheduledAlbumReceipt, validScheduledAlbumRequest, validScheduledFileOutcome, validScheduledFileRequest,
  type ScheduledAlbumRequest } from "../../core/fileImport";
import { failureCode, threadId } from "../thread/shared";

export { validCaption } from "../../core/fileImport";

const states = new Set(["choosing", "copying", "ready", "verifying", "enqueuing", "enqueued", "admissionUnknown", "cancelling", "cancelled", "failed", "albumSending", "albumSent", "albumUnknown"]);
const reasons = new Set(["unavailable", "chooserUncertain", "unsafeSource", "invalidVideo", "sourceChanged", "stageChanged", "tooLarge", "capacity", "targetChanged", "interrupted", "storage", "admissionUnknown", "integrity"]);
const hex = (v: unknown): v is string => typeof v === "string" && /^[0-9a-f]{32}$/.test(v);
const key = (v: unknown): v is string => typeof v === "string" && /^[A-Za-z0-9_-]{1,64}$/.test(v);
const opaque = (v: unknown): v is string => typeof v === "string" && v.length > 0 && new TextEncoder().encode(v).length <= 256;
const bytes = (v: unknown): v is string => typeof v === "string" && /^(0|[1-9][0-9]{0,19})$/.test(v) && BigInt(v) <= 18446744073709551615n;
const same = (a: ThreadKey, b: ThreadKey) => threadId(a) === threadId(b);
const bounded = (v: unknown) => { try { return new TextEncoder().encode(JSON.stringify(v)).length <= 128 * 1024; } catch { return false; } };
const unknown = () => ({ code: "unavailable", outcomeUnknown: true });
export interface FileIntent { thread: ThreadKey; sessionId: string; requestKey: string; pending: boolean }
interface Action {
  thread: ThreadKey; sessionId: string; stageId: string; kind: "send" | "cancel" | "scheduleAlbum"; pending: boolean;
  scheduleAt?: string; acknowledged?: true;
}
interface Ledger { starts: Map<string, FileIntent>; actions: Map<string, Action>; drafts: Map<string, FileSend> }
const ledgers = new WeakMap<CoreClient, Ledger>();
function ledger(client: CoreClient) {
  let l = ledgers.get(client);
  if (!l) { l = { starts: new Map(), actions: new Map(), drafts: new Map() }; ledgers.set(client, l); }
  return l;
}
const actionKey = (s: Pick<FileStage, "sessionId" | "thread" | "stageId">) => JSON.stringify([s.sessionId, threadId(s.thread), s.stageId]);
export const fileInProgress = (s: FileStage) => ["choosing", "copying", "verifying", "enqueuing", "cancelling", "albumSending"].includes(s.state);

export function isFileStage(v: unknown): v is FileStage {
  if (!isObject(v) || Object.hasOwn(v, "voice") && v.voice !== true || Object.hasOwn(v, "videoNote") && v.videoNote !== true
    || v.voice === true && v.videoNote === true || !isObject(v.thread) || !hex(v.stageId) || !hex(v.sessionId)
    || !(v.requestKey === null || key(v.requestKey)) || !opaque(v.thread.accountId) || !opaque(v.thread.chatId)
    || !(v.thread.topicId === null || opaque(v.thread.topicId)) || !(typeof v.state === "string" && states.has(v.state))) return false;
  if (!(v.name === null || typeof v.name === "string" && v.name.length > 0 && new TextEncoder().encode(v.name).length <= 255
    && !/[\u0000-\u001f\u007f-\u009f/\\\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/.test(v.name) && ![".", ".."].includes(v.name))) return false;
  if (!(v.bytes === null || bytes(v.bytes) && BigInt(v.bytes) > 0n && BigInt(v.bytes) <= 2147483648n)
    || !(v.copiedBytes === null || bytes(v.copiedBytes))
    || v.bytes !== null && v.copiedBytes !== null && BigInt(v.copiedBytes as string) > BigInt(v.bytes as string)
    || !(v.format === null || typeof v.format === "string" && ["jpeg", "png", "mp4", "other"].includes(v.format))
    || !(v.outboxId === null || hex(v.outboxId)) || ![null, "present", "missing", "unchecked"].includes(v.outboxRow as string | null)) return false;
  if (["ready", "verifying", "enqueuing", "enqueued", "admissionUnknown", "albumSending", "albumSent", "albumUnknown"].includes(String(v.state))
    && (v.name === null || v.bytes === null || v.format === null)) return false;
  if (["enqueued", "admissionUnknown"].includes(String(v.state)) && (v.outboxId === null || v.outboxRow === null)) return false;
  return v.error === null || isObject(v.error) && failureCode(v.error) !== undefined && typeof v.error.reason === "string" && reasons.has(v.error.reason) && typeof v.error.outcomeUnknown === "boolean";
}
export function isFileStagePage(v: unknown, thread: ThreadKey, requestKey: string | null): v is FileStagePage {
  return isObject(v) && bounded(v) && hex(v.sessionId) && Array.isArray(v.items) && v.items.length <= (requestKey === null ? 16 : 1)
    && v.items.every(s => isFileStage(s) && s.sessionId === v.sessionId && same(s.thread, thread) && (requestKey === null || s.requestKey === requestKey))
    && new Set(v.items.map(s => s.stageId)).size === v.items.length
    && (v.nextCursor === null || requestKey === null && typeof v.nextCursor === "string" && v.nextCursor.length > 0 && v.nextCursor.length <= 4096)
    && Number.isSafeInteger(v.remainingRequestKeys) && Number(v.remainingRequestKeys) >= 0 && Number(v.remainingRequestKeys) <= 4096;
}
export function pendingFileStarts(client: CoreClient, thread: ThreadKey) {
  return [...ledger(client).starts.values()].filter(p => same(p.thread, thread));
}
export function fileAction(client: CoreClient, stage: FileStage) { return ledger(client).actions.get(actionKey(stage)); }
// Only call after the mounted exact-thread reader accepts its generation.
export function learnFilePage(client: CoreClient, page: FileStagePage) {
  const l = ledger(client);
  for (const stage of page.items) {
    const start = stage.requestKey === null ? undefined : l.starts.get(stage.requestKey);
    if (start && start.sessionId === stage.sessionId && same(start.thread, stage.thread)) l.starts.delete(start.requestKey);
    const a = l.actions.get(actionKey(stage));
    if (!a || a.pending) continue;
    if (a.kind === "scheduleAlbum") {
      if (["albumSent", "albumUnknown", "cancelled", "failed"].includes(stage.state)) l.actions.delete(actionKey(stage));
      continue;
    }
    const settled = ["cancelled", "failed", "enqueued", "admissionUnknown"].includes(stage.state);
    // Keep an unconfirmed schedule locked if verification starts and a later read shows Ready again.
    const resolvedSend = a.kind === "send" && (a.scheduleAt === undefined
      ? stage.state === "verifying" || stage.state === "enqueuing"
      : a.acknowledged && stage.state === "ready" && stage.error?.outcomeUnknown === false);
    if (settled || resolvedSend) l.actions.delete(actionKey(stage));
  }
}
export function reviewOldFileIntent(client: CoreClient, intent: FileIntent, currentSession: string) {
  if (!intent.pending && intent.sessionId !== currentSession && ledger(client).starts.get(intent.requestKey) === intent) ledger(client).starts.delete(intent.requestKey);
}
function definite(cause: unknown) { const code = failureCode(cause); return code !== undefined && !(isObject(cause) && cause.outcomeUnknown === true); }
export async function selectFile(client: CoreClient, thread: ThreadKey, page: FileStagePage, newKey: () => string = () => crypto.randomUUID()): Promise<FileStage> {
  const l = ledger(client);
  if (!hex(page.sessionId) || page.remainingRequestKeys === 0 || l.starts.size >= 4096 || pendingFileStarts(client, thread).length) throw { code: "conflict" };
  const requestKey = newKey();
  if (!key(requestKey) || l.starts.has(requestKey)) throw { code: "conflict" };
  const intent: FileIntent = { thread: { ...thread }, sessionId: page.sessionId, requestKey, pending: true };
  l.starts.set(requestKey, intent);
  try {
    const s = await client.startFileSelection({ thread: intent.thread, sessionId: intent.sessionId, requestKey });
    if (!bounded(s) || !isFileStage(s) || !same(s.thread, thread) || s.sessionId !== intent.sessionId || s.requestKey !== requestKey) throw unknown();
    l.starts.delete(requestKey); return s;
  } catch (cause) { if (definite(cause)) l.starts.delete(requestKey); throw cause; }
  finally { intent.pending = false; }
}
export interface FileSend { caption: string; asFile: boolean; spoiler: boolean; silent?: boolean }
type FileSendIntent = FileSend & { scheduleAt?: string; replyTo?: ReplySelection };
export interface FileScheduleReplySource { reply: ComposerDraftReply | null; replyMessageId: string | null; pending: boolean }

export function exactReplySelection(reply: ReplySelection): ReplySelection {
  return { messageId: reply.messageId, rowKey: reply.rowKey, ownerContext: { ...reply.ownerContext } };
}

export function fileScheduleReply(source: FileScheduleReplySource, thread: ThreadKey, supported: boolean) {
  if (source.pending) return undefined;
  const { reply, replyMessageId } = source;
  if (!reply && replyMessageId === null) return null;
  if (!supported || !reply || reply.messageId !== replyMessageId
    || !validConversationRead({ thread, selection: exactReplySelection(reply) })) return undefined;
  return reply;
}

export function fileDraft(client: CoreClient, stage: FileStage): FileSend {
  return ledger(client).drafts.get(actionKey(stage)) ?? { caption: "", asFile: false, spoiler: false };
}
export function rememberFileDraft(client: CoreClient, stage: FileStage, intent: FileSend) {
  const l = ledger(client), id = actionKey(stage);
  if (!l.drafts.has(id) && l.drafts.size >= 4096) return false;
  l.drafts.set(id, { ...intent });
  return true;
}
export async function changeFile(client: CoreClient, stage: FileStage, kind: "send" | "cancel", intent: FileSendIntent = { caption: "", asFile: false, spoiler: false }): Promise<FileStage> {
  const l = ledger(client), id = actionKey(stage), previous = l.actions.get(id);
  if (previous && (previous.pending || kind === "send" || previous.kind !== "send" || previous.scheduleAt !== undefined && !previous.acknowledged)) throw { code: "conflict" };
  if (kind === "send" && (stage.state !== "ready" || !validCaption(intent.caption))) throw { code: "invalid_request" };
  const scheduleAt = kind === "send" ? intent.scheduleAt : undefined;
  const { caption, asFile, spoiler, silent, replyTo } = intent;
  const target = { thread: { ...stage.thread }, sessionId: stage.sessionId, stageId: stage.stageId };
  const request = { ...target, caption, asFile, spoiler, ...(silent === true ? { silent } : {}),
    ...(scheduleAt !== undefined ? { scheduleAt } : {}), ...(Object.hasOwn(intent, "replyTo") ? { replyTo } : {}) };
  if (Object.hasOwn(intent, "replyTo") && scheduleAt === undefined
    || scheduleAt !== undefined && (recordingStageKind(stage) || !validScheduledFileRequest(request))) throw { code: "invalid_request" };
  if (l.actions.size >= 4096 && !previous) throw { code: "conflict" };
  const a: Action = { ...target, kind, pending: true, scheduleAt };
  l.actions.set(id, a);
  try {
    const s = kind === "send"
      ? await client.enqueueFile(request)
      : await client.cancelFileSelection(target);
    if (!bounded(s) || !isFileStage(s) || actionKey(s) !== id) throw unknown();
    if (scheduleAt !== undefined) {
      if (!validScheduledFileOutcome(s, target) || s.requestKey !== stage.requestKey || s.name !== stage.name
        || s.bytes !== stage.bytes || s.format !== stage.format) throw unknown();
      a.acknowledged = true;
    } else l.actions.delete(id);
    return s;
  } catch (cause) { if (definite(cause)) { if (previous) l.actions.set(id, previous); else l.actions.delete(id); } throw cause; }
  finally { a.pending = false; }
}

export async function scheduleStagedAlbum(client: CoreClient, stages: readonly FileStage[], input: ScheduledAlbumRequest) {
  const send = client.sendStagedAlbum;
  if (!send) throw { code: "unsupported" };
  if (!validScheduledAlbumRequest(input) || stages.length !== input.stageIds.length || stages.some((stage, index) =>
    stage.stageId !== input.stageIds[index] || stage.sessionId !== input.sessionId || !same(stage.thread, input.thread)
    || stage.state !== "ready" || !isAlbumStage(stage, "telegram"))) throw { code: "invalid_request" };
  const l = ledger(client);
  if (l.actions.size + stages.length > 4096 || stages.some(stage => l.actions.has(actionKey(stage)))) throw { code: "conflict" };
  const actions = stages.map(stage => {
    const id = actionKey(stage);
    const action: Action = { thread: { ...stage.thread }, sessionId: stage.sessionId, stageId: stage.stageId,
      kind: "scheduleAlbum", pending: true, scheduleAt: input.scheduleAt };
    l.actions.set(id, action);
    return { id, action };
  });
  try {
    const reviewed = structuredClone(input);
    const receipt = await send(structuredClone(reviewed));
    if (!validScheduledAlbumReceipt(receipt, reviewed)) throw unknown();
    for (const { action } of actions) action.acknowledged = true;
    return receipt;
  } catch (cause) {
    if (!definite(cause)) throw unknown();
    for (const { id } of actions) l.actions.delete(id);
    throw cause;
  } finally {
    for (const { action } of actions) action.pending = false;
  }
}

export function fileSendMaxBytes(cap: unknown) {
  if (cap === true || isObject(cap) && !Object.hasOwn(cap, "max_bytes")) return 2147483648;
  return isObject(cap) && typeof cap.max_bytes === "number" && Number.isInteger(cap.max_bytes) && cap.max_bytes > 0
    && BigInt(cap.max_bytes) <= 18446744073709551615n ? Math.min(cap.max_bytes, 2147483648) : null;
}

export function invalidatesFileScheduleReview(change: CoreChange, thread: ThreadKey) {
  return change.kind === "reset" || change.kind === "storageUnavailable" || change.kind === "inventory"
    || change.kind === "composerDraft" && same(change, thread)
    || (change.kind === "account" || change.kind === "accountActivityReset") && change.accountId === thread.accountId
    || (change.kind === "topics" || change.kind === "historyClear" || change.kind === "chatInvalidated")
      && change.accountId === thread.accountId && change.chatId === thread.chatId;
}

export function fileAccess(inventory: Inventory | null, thread: ThreadKey) {
  const a = inventory?.accounts.find(a => a.accountId === thread.accountId);
  const p = inventory?.plugins.find(p => p.pluginId === a?.pluginId);
  const cap = p?.capabilities?.["send.file"];
  const maxBytes = fileSendMaxBytes(cap);
  const enabled = (k: string) => p?.capabilities?.[k] === true || isObject(p?.capabilities?.[k]);
  const album = p?.capabilities?.["send.album"];
  const albumPlugin = a?.pluginId === "telegram" ? "telegram" as const
    : a?.pluginId === "max" && thread.topicId === null ? "max" as const : null;
  const albumLayout = albumPlugin === "telegram" ? "grouped_messages" : "single_message";
  const albumMax = albumPlugin !== null && p?.phase === "running" && p.negotiatedApi?.major === 1
    && p.negotiatedApi.minor >= (albumPlugin === "telegram" ? 17 : 18) && isObject(album) && Object.keys(album).length === 2
    && album.layout === albumLayout && typeof album.max === "number" && Number.isInteger(album.max)
    && album.max >= 2 && album.max <= 10 ? album.max : null;
  const canSend = !!a?.enabled && a.phase === "running" && p?.phase === "running" && maxBytes !== null;
  const apiMinor = p?.negotiatedApi?.major === 1 ? p.negotiatedApi.minor : 0;
  const telegramScheduling = canSend && a?.pluginId === "telegram" && a.state === "connected" && !a.reconnecting
    && Number.isSafeInteger(apiMinor) && p?.capabilities?.["send.schedule"] === true;
  const schedule = telegramScheduling && inventory?.composerAccess?.scheduleFile === true && apiMinor >= 19
    && p?.capabilities?.["send.schedule_file"] === true;
  return { albumMax, albumPlugin, albumVideo: isObject(cap) && cap.mp4_video === true, canSend,
    // The App verifies the stable version behind the numeric major/minor projection.
    schedule,
    scheduleFileReply: schedule && inventory?.composerAccess?.scheduleFileReply === true,
    scheduleAlbum: telegramScheduling && albumMax !== null && inventory?.composerAccess?.scheduleAlbum === true
      && apiMinor >= 20 && p?.capabilities?.["send.schedule_album"] === true,
    silent: inventory?.composerAccess?.silentFile === true && p?.capabilities?.["send.silent"] === true,
    silentAlbum: inventory?.composerAccess?.silentAlbum === true && p?.capabilities?.["send.silent"] === true,
    albumReply: inventory?.composerAccess?.albumReply === true,
    canChoose: inventory?.composerAccess?.chooseFile === true, canImport: inventory?.composerAccess?.importFile === true, maxBytes, asFile: enabled("send.as_file"), spoiler: enabled("send.spoiler") };
}
export function isAlbumStage(stage: FileStage, plugin: "max" | "telegram" | null, mp4Video = true) {
  if (plugin === null || recordingStageKind(stage)) return false;
  return (mp4Video && stage.format === "mp4") || (stage.format === "jpeg" || stage.format === "png")
    && stage.bytes !== null && (plugin === "telegram" || BigInt(stage.bytes) <= 16n * 1024n * 1024n);
}
export function stageNotice(s: FileStage) {
  if (s.state === "albumUnknown") return "Could not confirm album delivery. Check the conversation before sending again.";
  if (s.state === "failed" && s.error?.reason === "storage" && s.error.outcomeUnknown)
    return "File storage changes could not be confirmed. This copy remains counted. Reload file status; another selection is unavailable.";
  if (s.state === "admissionUnknown") return "Could not confirm whether this file was added to the outbox. Check its status; sending again could duplicate it.";
  if (s.state === "enqueued" && s.outboxRow === "missing") return "Added to outbox. Delivery record unavailable.";
  if (s.state === "enqueued" && s.outboxRow === "unchecked") return "Added to outbox. Delivery status could not be checked.";
  const messages: Record<string, string> = {
    capacity: "File storage is full. Some copies still count toward storage. Removing an unsent file may not free enough space.",
    chooserUncertain: "The file dialog did not confirm completion. Close it before restarting the app to choose another file.",
    unsafeSource: "This file location cannot be used. Choose a regular local file outside application data.",
    invalidVideo: "This MP4 has no readable video track. Choose another video or send it as a file.",
    sourceChanged: "The original file changed while it was copied. Choose it again when it is no longer changing.",
    stageChanged: "The saved copy changed and cannot be sent.", tooLarge: "This file exceeds the account’s file limit.",
    targetChanged: "This conversation or account changed. Check its current state.", interrupted: "File preparation was interrupted.",
    storage: "The file could not be stored or checked.", integrity: "The saved file record could not be verified.",
    unavailable: "File preparation is unavailable for this account.", admissionUnknown: "File admission could not be confirmed. Check its status before choosing again.",
  };
  return s.error ? messages[s.error.reason] : null;
}
export function uploadNotice(item: OutboxItem, locale: Locale = "en") {
  if (item.kind !== "sendFile" || item.state !== "sending" || !bytes(item.doneBytes)) return null;
  const done = BigInt(item.doneBytes);
  const total = bytes(item.totalBytes) && BigInt(item.totalBytes) >= done ? BigInt(item.totalBytes) : null;
  const number = new Intl.NumberFormat(locale === "ru" ? "ru-RU" : "en-US");
  return total === null ? translate(locale, "Uploaded {done} bytes", { done: number.format(done) })
    : translate(locale, "Uploaded {done} bytes of {total}", { done: number.format(done), total: number.format(total) });
}
