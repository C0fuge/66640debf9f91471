import type { CoreClient } from "../../core";
import type { FileImportSession, RecordingKind } from "../../core/fileImport";
import { threadId } from "../thread/shared";

type Pending = { status: "pending" | "unknown"; requestKey: string; stageId: string; kind: RecordingKind };
const id = (scope: FileImportSession) => JSON.stringify([threadId(scope.thread), scope.sessionId]);
const capacity = 64;

function createAdmissions() {
  const records = new Map<string, Pending>();
  const listeners = new Set<() => void>();
  const publish = () => listeners.forEach(listener => listener());
  return {
    subscribe(listener: () => void) { listeners.add(listener); return () => { listeners.delete(listener); }; },
    get(scope: FileImportSession | null) { return scope ? records.get(id(scope)) ?? null : null; },
    room(scope: FileImportSession) { return records.size < capacity && !records.has(id(scope)); },
    admit(scope: FileImportSession, requestKey: string, stageId: string, kind: RecordingKind) {
      if (!this.room(scope)) return null;
      const record: Pending = { status: "pending", requestKey, stageId, kind };
      records.set(id(scope), record);
      publish();
      return record;
    },
    settle(scope: FileImportSession, record: Pending, unknown: boolean) {
      const key = id(scope);
      if (records.get(key) !== record) return;
      if (unknown) records.set(key, { ...record, status: "unknown" });
      else records.delete(key);
      publish();
    },
  };
}

const admissions = new WeakMap<CoreClient, ReturnType<typeof createAdmissions>>();
export function recordingAdmissions(client: CoreClient) {
  let ledger = admissions.get(client);
  if (!ledger) {
    ledger = createAdmissions();
    admissions.set(client, ledger);
  }
  return ledger;
}
