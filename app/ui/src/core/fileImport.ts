import type { CoreClient, CoreOperations, FileStage, ReplySelection, StagedAlbumReceipt, ThreadKey } from "./index";
import { validConversationRead } from "./conversationRead";
import { closed } from "./groupCreate";
import { mediaThread } from "./emojiMedia";
import { telegramScheduledId, validSchedulePlan } from "./textSchedule";

export const fileImportMethods = ["beginFileImport", "appendFileImport", "finishFileImport", "cancelFileImport"] as const;
export type FileImportMethod = (typeof fileImportMethods)[number];
export type FileImportClient = CoreClient & Pick<CoreOperations, FileImportMethod>;
export interface FileImportSession { thread: ThreadKey; sessionId: string }
export interface FileImportTarget extends FileImportSession { importId: string }
export interface BeginFileImport extends FileImportSession { requestKey: string; name: string; size: string; purpose?: RecordingKind }
export interface AppendFileImport extends FileImportTarget { offset: string; chunk: string }
export interface RecordingEnqueue extends FileImportSession { stageId: string; replyTo?: ReplySelection | null }
export const recordingKinds = ["voice", "video_note"] as const;
export type RecordingKind = typeof recordingKinds[number];
export const recordingFileNames = { voice: "voice.ogg", video_note: "video-note.mp4" } as const;
const recordingFlags = { voice: "voice", video_note: "videoNote" } as const;

export const fileImportChunkSize = 48 * 1024;
export const fileImportMaxBytes = 2 ** 31;
export const maxVoiceBytes = 32 * 1024 * 1024;
export const maxVoiceDuration = 15 * 60 * 1000;
export const maxVideoNoteBytes = 32 * 1024 * 1024;
export const maxVideoNoteDuration = 60 * 1000;

export function recordingStageKind(stage: { voice?: unknown; videoNote?: unknown }): RecordingKind | null {
  return stage.voice === true ? "voice" : stage.videoNote === true ? "video_note" : null;
}
const base64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const token = (value: unknown): value is string => typeof value === "string" && value.length === 32 && /^[0-9a-f]{32}$/u.test(value);
const decimal = (value: unknown): value is string => typeof value === "string" && /^(0|[1-9][0-9]{0,9})$/u.test(value)
  && Number(value) <= fileImportMaxBytes && String(Number(value)) === value;

export function fileImportAvailable(client: CoreClient): client is FileImportClient {
  return fileImportMethods.every(method => typeof client[method] === "function");
}

export function validFileImportName(name: unknown): name is string {
  return typeof name === "string" && name.length > 0 && name !== "." && name !== ".."
    && new TextEncoder().encode(name).length <= 255
    && !/[\u0000-\u001f\u007f-\u009f/\\\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069\ud800-\udfff]/u.test(name);
}

function decodeLength(chunk: unknown) {
  if (typeof chunk !== "string" || chunk.length === 0 || chunk.length % 4 !== 0
    || chunk.length > fileImportChunkSize / 3 * 4 || /[^A-Za-z0-9+/=]/u.test(chunk)) return 0;
  const padding = chunk.endsWith("==") ? 2 : chunk.endsWith("=") ? 1 : 0;
  const data = chunk.slice(0, chunk.length - padding);
  if (data.includes("=") || padding && base64.indexOf(data.at(-1)!) % (padding === 1 ? 4 : 16) !== 0) return 0;
  return chunk.length / 4 * 3 - padding;
}

export function validFileImportParams(method: FileImportMethod, value: unknown): boolean {
  const identity = ["thread", "sessionId"];
  const fields = method === "beginFileImport" ? [...identity, "requestKey", "name", "size"]
    : method === "appendFileImport" ? [...identity, "importId", "offset", "chunk"] : [...identity, "importId"];
  const withPurpose = method === "beginFileImport" && closed(value, [...fields, "purpose"]);
  if (!closed(value, withPurpose ? [...fields, "purpose"] : fields)
    || !mediaThread(value.thread) || value.thread.chatId.startsWith("local:") || !token(value.sessionId)) return false;
  if (method === "beginFileImport") {
    const purpose = withPurpose ? value.purpose : null;
    return typeof value.requestKey === "string" && value.requestKey.length >= 1 && value.requestKey.length <= 64 && !/[^A-Za-z0-9_-]/u.test(value.requestKey)
      && validFileImportName(value.name) && decimal(value.size) && value.size !== "0"
      && (!withPurpose || (purpose === "voice" || purpose === "video_note") && value.name === recordingFileNames[purpose]
        && Number(value.size) <= (purpose === "voice" ? maxVoiceBytes : maxVideoNoteBytes));
  }
  if (!token(value.importId)) return false;
  if (method !== "appendFileImport") return true;
  const length = decodeLength(value.chunk);
  return length > 0 && decimal(value.offset) && Number(value.offset) + length <= fileImportMaxBytes;
}

export function validFileImportBegin(value: unknown): value is { importId: string; nextOffset: "0" } {
  return closed(value, ["importId", "nextOffset"]) && token(value.importId) && value.nextOffset === "0";
}

export function validFileImportOffset(value: unknown, next: number): value is { nextOffset: string } {
  return closed(value, ["nextOffset"]) && value.nextOffset === String(next);
}

export function validRecordingEnqueue(value: unknown): value is RecordingEnqueue {
  const scope = ["thread", "sessionId", "stageId"];
  if ((!closed(value, scope) && !closed(value, [...scope, "replyTo"])) || !mediaThread(value.thread)
    || value.thread.chatId.startsWith("local:") || !token(value.sessionId) || !token(value.stageId)) return false;
  return !Object.hasOwn(value, "replyTo") || value.replyTo === null
    || validConversationRead({ thread: value.thread, selection: value.replyTo });
}

const fileStageFields = ["thread", "sessionId", "stageId", "requestKey", "state", "name", "bytes", "copiedBytes", "format", "outboxId", "outboxRow", "error"];
type StageIdentity = FileImportSession & { stageId: string };
function exactStage(value: Record<string, unknown>, target: StageIdentity) {
  return value.sessionId === target.sessionId && value.stageId === target.stageId && mediaThread(value.thread)
    && value.thread.accountId === target.thread.accountId && value.thread.chatId === target.thread.chatId
    && value.thread.topicId === target.thread.topicId;
}

export const validCaption = (caption: string) => Array.from(caption).length <= 1024 && new TextEncoder().encode(caption).length <= 4096;
type ScheduledFileRequest = StageIdentity & { caption: string; asFile: boolean; spoiler: boolean; scheduleAt: string; replyTo?: ReplySelection };
export type ScheduledAlbumRequest = FileImportSession & { stageIds: string[]; caption: string; scheduleAt: string; replyTo?: ReplySelection };

export function validScheduledAlbumRequest(value: unknown): value is ScheduledAlbumRequest {
  const keys = ["thread", "sessionId", "stageIds", "caption", "scheduleAt"];
  if ((!closed(value, keys) && !closed(value, [...keys, "replyTo"])) || !mediaThread(value.thread)
    || value.thread.chatId.startsWith("local:") || !token(value.sessionId) || !validSchedulePlan(value.scheduleAt)
    || typeof value.caption !== "string" || !validCaption(value.caption) || /[\ud800-\udfff]/u.test(value.caption)) return false;
  const ids = value.stageIds;
  return Array.isArray(ids) && ids.length >= 2 && ids.length <= 10 && Array.from(ids).every(token) && new Set(ids).size === ids.length
    && (!Object.hasOwn(value, "replyTo") || validConversationRead({ thread: value.thread, selection: value.replyTo }));
}

export function validScheduledAlbumReceipt(value: unknown, request: ScheduledAlbumRequest): value is Extract<StagedAlbumReceipt, { status: "scheduled" }> {
  if (!closed(value, ["status", "scheduleAt", "scheduledMessageIds"]) || value.status !== "scheduled"
    || value.scheduleAt !== request.scheduleAt) return false;
  const ids = value.scheduledMessageIds;
  return Array.isArray(ids) && ids.length === request.stageIds.length && Array.from(ids).every(telegramScheduledId) && new Set(ids).size === ids.length;
}

export function validSentAlbumReceipt(value: unknown): value is Extract<StagedAlbumReceipt, { status: "sent" }> {
  return closed(value, ["status", "messageId"]) && value.status === "sent"
    && typeof value.messageId === "string" && value.messageId.length > 0 && value.messageId.length <= 256;
}

export function validScheduledFileRequest(value: unknown): value is ScheduledFileRequest {
  const keys = ["thread", "sessionId", "stageId", "caption", "asFile", "spoiler", "scheduleAt"];
  return (closed(value, keys) || closed(value, [...keys, "replyTo"]))
    && mediaThread(value.thread) && !value.thread.chatId.startsWith("local:") && token(value.sessionId) && token(value.stageId)
    && typeof value.caption === "string" && validCaption(value.caption) && !/[\ud800-\udfff]/u.test(value.caption)
    && typeof value.asFile === "boolean" && typeof value.spoiler === "boolean" && validSchedulePlan(value.scheduleAt)
    && (!Object.hasOwn(value, "replyTo") || validConversationRead({ thread: value.thread, selection: value.replyTo }));
}

export function validScheduledFileOutcome(value: unknown, target: StageIdentity): value is FileStage {
  if (!closed(value, fileStageFields) || !exactStage(value, target) || !validFileImportName(value.name)
    || !decimal(value.bytes) || value.bytes === "0" || value.copiedBytes !== value.bytes
    || typeof value.format !== "string" || !["jpeg", "png", "mp4", "other"].includes(value.format)
    || !(value.requestKey === null || typeof value.requestKey === "string" && /^[A-Za-z0-9_-]{1,64}$/.test(value.requestKey))) return false;
  const noOutbox = value.outboxRow === null && value.outboxId === null;
  const hasOutbox = token(value.outboxId) && typeof value.outboxRow === "string" && ["present", "missing", "unchecked"].includes(value.outboxRow);
  if (value.state === "admissionUnknown") return hasOutbox && closed(value.error, ["code", "reason", "outcomeUnknown"])
    && typeof value.error.code === "string" && ["invalid_request", "not_found", "unsupported", "conflict", "unavailable", "internal"].includes(value.error.code)
    && typeof value.error.reason === "string" && ["unavailable", "invalidVideo", "tooLarge", "targetChanged", "interrupted", "storage", "admissionUnknown", "integrity"].includes(value.error.reason)
    && value.error.outcomeUnknown === true;
  if (value.error !== null) return false;
  if (value.state === "verifying") return noOutbox;
  if (value.state === "enqueuing") return noOutbox || hasOutbox && value.outboxRow === "unchecked";
  return value.state === "enqueued" && hasOutbox;
}

export function validRecordingOutcome(value: unknown, target: StageIdentity, kind: RecordingKind) {
  const flag = recordingFlags[kind];
  return closed(value, [...fileStageFields, flag]) && value[flag] === true && exactStage(value, target)
    && (value.state === "verifying" || value.state === "enqueuing" || value.state === "enqueued" || value.state === "admissionUnknown"
      || (value.state === "ready" || value.state === "failed") && value.error !== null);
}

export function validFileImportReply(method: FileImportMethod, value: unknown, input: unknown): boolean {
  if (method === "beginFileImport") return validFileImportBegin(value);
  if (method === "cancelFileImport") return value === null;
  if (method === "finishFileImport") {
    const target = input as FileImportTarget;
    return (closed(value, fileStageFields) || closed(value, [...fileStageFields, "voice"]) && value.voice === true
      || closed(value, [...fileStageFields, "videoNote"]) && value.videoNote === true)
      && exactStage(value, { ...target, stageId: target.importId });
  }
  const { offset, chunk } = input as AppendFileImport;
  return validFileImportOffset(value, Number(offset) + decodeLength(chunk));
}
