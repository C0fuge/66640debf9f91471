import type { CoreClient, FileStage } from "../../core";
import {
  fileImportAvailable, fileImportChunkSize, recordingStageKind, validFileImportBegin, validFileImportOffset,
  type FileImportSession, type FileImportTarget, type RecordingKind,
} from "../../core/fileImport";
import { failureCode, threadId } from "../thread/shared";
import { outcomeUnknown } from "../thread/actions";
import { isFileStage } from "./fileIngress";

export type FileImportSource = "paste" | "drop";
type TransferSource = FileImportSource | RecordingKind;
export interface FileImportInput {
  available: () => boolean;
  receive: (files: ArrayLike<File>, source: FileImportSource) => boolean;
}
export const maxFilesPerImport = 10;
type FileBytes = Pick<File, "name" | "size" | "slice">;
interface Progress extends FileImportSession {
  source: TransferSource;
  position: number;
  total: number;
  cancelling: boolean;
}
export interface FileImportResult { status: "ready" | "cancelled" | "failed" | "unknown"; completed: number }

function base64(bytes: ArrayBuffer) {
  return btoa(String.fromCharCode(...new Uint8Array(bytes)));
}

export function sameFileImportSession(a: FileImportSession, b: FileImportSession) {
  return a.sessionId === b.sessionId && threadId(a.thread) === threadId(b.thread);
}

function createFileImportQueue(client: CoreClient) {
  let progress: Progress | null = null;
  const listeners = new Set<() => void>();
  const publish = (next: Progress | null) => { progress = next; listeners.forEach(listener => listener()); };

  return {
    snapshot: () => progress,
    subscribe(listener: () => void) { listeners.add(listener); return () => { listeners.delete(listener); }; },
    start(files: readonly FileBytes[], source: TransferSource, session: FileImportSession,
      current: () => boolean, newKey: () => string = () => crypto.randomUUID(), onRecordingPrepared?: (stage: FileStage) => void) {
      if (progress || !fileImportAvailable(client) || !files.length || files.length > maxFilesPerImport || !current()) return null;
      const purpose = source === "voice" || source === "video_note" ? source : null;
      if (purpose && (files.length !== 1 || !onRecordingPrepared)) return null;
      const cancelImport = client.cancelFileImport.bind(client);
      const scope = { thread: { ...session.thread }, sessionId: session.sessionId };
      let completed = 0, cancelled = false, began = false;
      let target: FileImportTarget | null = null;
      let cancellation: Promise<boolean> | null = null;

      function cancelOriginal() {
        const original = target;
        if (!original) return Promise.resolve(!began);
        return cancellation ??= (async () => {
          try { return await cancelImport(original) === null; }
          catch { return false; }
        })();
      }
      function stop() {
        if (cancelled) return;
        cancelled = true;
        if (progress) publish({ ...progress, cancelling: true });
        void cancelOriginal();
      }
      const active = () => !cancelled && current();
      const checkpoint = async (): Promise<FileImportResult> => ({
        status: await cancelOriginal() ? "cancelled" : "unknown", completed,
      });

      publish({ ...scope, source, position: 1, total: files.length, cancelling: false });
      const done = (async (): Promise<FileImportResult> => {
        try {
          for (const file of files) {
            if (!active()) return await checkpoint();
            const requestKey = newKey();
            if (completed) publish({ ...scope, source, position: completed + 1, total: files.length, cancelling: false });
            began = true;
            const started = await client.beginFileImport({ ...scope, requestKey, name: file.name, size: String(file.size),
              ...(purpose ? { purpose } : {}) });
            if (!validFileImportBegin(started)) return { status: "unknown", completed };
            target = { ...scope, importId: started.importId };
            let offset = 0;
            while (offset < file.size) {
              if (!active()) return await checkpoint();
              const end = Math.min(file.size, offset + fileImportChunkSize);
              const chunk = await file.slice(offset, end).arrayBuffer();
              if (!active()) return await checkpoint();
              if (chunk.byteLength !== end - offset) throw { code: "invalid_request" };
              const response = await client.appendFileImport({ ...target, offset: String(offset), chunk: base64(chunk) });
              if (!validFileImportOffset(response, end)) throw { outcomeUnknown: true };
              offset = end;
            }
            if (!active()) return await checkpoint();
            const stage = await client.finishFileImport(target);
            if (!active()) return await checkpoint();
            if (!isFileStage(stage) || !sameFileImportSession(scope, stage) || stage.stageId !== target.importId || stage.requestKey !== requestKey
              || recordingStageKind(stage) !== purpose || stage.bytes !== String(file.size) && stage.state === "ready") throw { outcomeUnknown: true };
            if (stage.state !== "ready") throw stage.error?.outcomeUnknown === true ? { outcomeUnknown: true } : { code: "conflict" };
            if (purpose) onRecordingPrepared?.(stage);
            ++completed;
            target = null;
            cancellation = null;
            began = false;
          }
          return { status: "ready", completed };
        } catch (cause) {
          const uncertain = outcomeUnknown(cause) || failureCode(cause) === undefined;
          const stopped = target ? await cancelOriginal() : !uncertain;
          return { status: uncertain || !stopped ? "unknown" : active() ? "failed" : "cancelled", completed };
        } finally {
          publish(null);
        }
      })();
      return { done, cancel: stop };
    },
  };
}

const queues = new WeakMap<CoreClient, ReturnType<typeof createFileImportQueue>>();
export function fileImportQueue(client: CoreClient) {
  let queue = queues.get(client);
  if (!queue) {
    queue = createFileImportQueue(client);
    queues.set(client, queue);
  }
  return queue;
}
