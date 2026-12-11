import type { CoreClient, CoreOperations, ThreadKey } from "./index";
import { closed } from "./groupCreate";
import { mediaThread } from "./emojiMedia";

export const fileImportMethods = ["beginFileImport", "appendFileImport", "finishFileImport", "cancelFileImport"] as const;
export type FileImportMethod = (typeof fileImportMethods)[number];
export type FileImportClient = CoreClient & Pick<CoreOperations, FileImportMethod>;
export interface FileImportSession { thread: ThreadKey; sessionId: string }
export interface FileImportTarget extends FileImportSession { importId: string }
export interface BeginFileImport extends FileImportSession { requestKey: string; name: string; size: string }
export interface AppendFileImport extends FileImportTarget { offset: string; chunk: string }

export const fileImportChunkSize = 48 * 1024;
export const fileImportMaxBytes = 2 ** 31;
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
  if (!closed(value, fields) || !mediaThread(value.thread) || value.thread.chatId.startsWith("local:") || !token(value.sessionId)) return false;
  if (method === "beginFileImport") {
    return typeof value.requestKey === "string" && value.requestKey.length >= 1 && value.requestKey.length <= 64 && !/[^A-Za-z0-9_-]/u.test(value.requestKey)
      && validFileImportName(value.name) && decimal(value.size) && value.size !== "0";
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

export function validFileImportReply(method: FileImportMethod, value: unknown, input: unknown): boolean {
  if (method === "beginFileImport") return validFileImportBegin(value);
  if (method === "cancelFileImport") return value === null;
  if (method === "finishFileImport") {
    const target = input as FileImportTarget;
    return closed(value, ["thread", "sessionId", "stageId", "requestKey", "state", "name", "bytes", "copiedBytes", "format", "outboxId", "outboxRow", "error"])
      && value.sessionId === target.sessionId && value.stageId === target.importId && mediaThread(value.thread)
      && value.thread.accountId === target.thread.accountId && value.thread.chatId === target.thread.chatId
      && value.thread.topicId === target.thread.topicId;
  }
  const { offset, chunk } = input as AppendFileImport;
  return validFileImportOffset(value, Number(offset) + decodeLength(chunk));
}
