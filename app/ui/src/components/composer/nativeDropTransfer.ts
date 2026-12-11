import type { CoreClient, FileStage } from "../../core";
import { failureCode } from "../thread/shared";
import { outcomeUnknown } from "../thread/actions";
import { sameFileImportSession, type FileImportResult } from "./fileImport";
import { fileInProgress, isFileStage, isFileStagePage } from "./fileIngress";
import type { NativeDropOffer } from "./useNativeFileDrop";

export function nativeDropChanges() {
  let version = 0;
  const waiters = new Set<() => void>();
  return {
    version: () => version,
    observe() { ++version; waiters.forEach(wake => wake()); },
    wait(original: number, signal: AbortSignal) {
      if (original !== version || signal.aborted) return Promise.resolve();
      return new Promise<void>(resolve => {
        function wake() {
          waiters.delete(wake);
          signal.removeEventListener("abort", wake);
          resolve();
        }
        waiters.add(wake);
        signal.addEventListener("abort", wake, { once: true });
      });
    },
  };
}

export type NativeDropResult = FileImportResult | { status: "stopped"; completed: number };

const pending = new WeakSet<CoreClient>();
export const nativeDropBusy = (client: CoreClient) => pending.has(client);

export async function stageNativeBatch(client: CoreClient, offer: NativeDropOffer, changes: ReturnType<typeof nativeDropChanges>,
  current: () => boolean, progress: (position: number) => void, newKey = () => crypto.randomUUID()): Promise<NativeDropResult> {
  const desktop = client.nativeFileDrop;
  if (!desktop || pending.has(client) || !current() || !offer.current()) return { status: "cancelled", completed: 0 };
  pending.add(client);
  let completed = 0, started = false, admitted = false;
  const stopped = (): NativeDropResult => ({ status: started ? "stopped" : "cancelled", completed });
  const active = () => current() && offer.current() && !offer.signal.aborted;
  try {
    for (const dropId of offer.dropIds) {
      if (!active()) return stopped();
      progress(completed + 1);
      const requestKey = newKey();
      started = true;
      admitted = false;
      const reply = await desktop.stage(offer.scope, dropId, requestKey);
      if (!active()) return stopped();
      if (!isFileStage(reply) || !sameFileImportSession(offer.scope, reply) || reply.requestKey !== requestKey) throw { outcomeUnknown: true };
      admitted = true;
      let stage: FileStage = reply;
      while (fileInProgress(stage)) {
        const version = changes.version();
        const page = await client.listFileStages({ thread: offer.scope.thread, cursor: null, requestKey });
        if (!active()) return stopped();
        if (!isFileStagePage(page, offer.scope.thread, requestKey) || page.sessionId !== offer.scope.sessionId
          || page.items[0]?.stageId !== stage.stageId) throw { outcomeUnknown: true };
        stage = page.items[0];
        if (fileInProgress(stage)) await changes.wait(version, offer.signal);
        if (!active()) return stopped();
      }
      if (stage.state !== "ready") {
        const refused = stage.state === "cancelled" && stage.error?.outcomeUnknown !== true
          || stage.state === "failed" && stage.error?.outcomeUnknown === false;
        return { status: refused ? "failed" : "unknown", completed };
      }
      ++completed;
    }
    return { status: "ready", completed };
  } catch (cause) {
    if (!active()) return stopped();
    return { status: admitted || outcomeUnknown(cause) || failureCode(cause) === undefined ? "unknown" : "failed", completed };
  } finally {
    pending.delete(client);
    if (completed !== offer.dropIds.length) offer.discard();
  }
}
