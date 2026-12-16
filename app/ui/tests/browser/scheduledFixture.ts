import type { CoreChange, CoreOperations, CoreRequest, PluginSummary, ScheduledRow, ThreadKey } from "../../src/core";

// Synthetic backend only. Real native provenance/admission is covered separately.
export function scheduledFixture(plugin: PluginSummary, listeners: Set<(change: CoreChange) => void>) {
  const methods = ["listScheduledMessages", "editScheduledMessage", "deleteScheduledMessage", "sendScheduledMessageNow"] as const;
  const calls: CoreRequest[] = [], queues = new Map<string, ScheduledRow[]>(), proofs = new Map<string, { thread: ThreadKey; used: boolean; rows: ScheduledRow[] }>();
  const busy = new Set<string>(); let serial = 0, enabled = false;
  let readMode = "normal", writeMode = "normal", release: (() => void) | null = null;
  const original = new Map<string, NonNullable<PluginSummary["capabilities"]>[string] | undefined>();
  const key = (thread: ThreadKey) => JSON.stringify([thread.accountId, thread.chatId]);
  const rows = (thread: ThreadKey) => {
    const identity = key(thread); let items = queues.get(identity);
    if (!items) {
      const scheduledAt = String(Math.floor(Date.now()/1000)*1000 + 3600000);
      items = [{ scheduledId: "27", scheduledAt, text: "Literal <scheduled> 😀", mediaKind: null, unsupportedReason: null, canManage: true, canEdit: true },
        { scheduledId: "28", scheduledAt: null, text: null, mediaKind: "photo", unsupportedReason: "unavailableTime", canManage: false, canEdit: false },
        { scheduledId: "29", scheduledAt, text: null, mediaKind: "photo", unsupportedReason: null, canManage: true, canEdit: false }];
      queues.set(identity, items);
    }
    return items;
  };
  async function mutate(request: Extract<CoreRequest, { method: typeof methods[1] | typeof methods[2] | typeof methods[3] }>) {
    calls.push(structuredClone(request)); const { thread, selection } = request.params, proof = proofs.get(selection.actionContext);
    const editing = request.method === "editScheduledMessage";
    if (!enabled || editing && plugin.capabilities?.["scheduled.edit"] !== true || busy.has(thread.accountId) || !proof || proof.used
      || JSON.stringify(proof.thread) !== JSON.stringify(thread)
      || !proof.rows.find(row => row.scheduledId === selection.scheduledId && (editing ? row.canEdit : row.canManage))) throw { code: "conflict" };
    proof.used = true; busy.add(thread.accountId); const mode = writeMode; writeMode = "normal";
    try {
      if (mode === "hold") await new Promise<void>(resolve => { release = resolve; });
      if (mode === "refused") throw { code: "unsupported" };
      if (mode === "lost") throw { code: "unavailable", outcomeUnknown: true };
      const items = rows(thread), index = items.findIndex(row => row.scheduledId === selection.scheduledId); if (index < 0) throw { code: "conflict" };
      if (request.method === "editScheduledMessage") {
        const params = request.params; items[index] = { ...items[index], text: params.text ?? items[index].text, scheduledAt: params.scheduleAt ?? items[index].scheduledAt };
      } else items.splice(index, 1);
      if (mode === "malformed") return {} as unknown as null;
      return null;
    } finally { busy.delete(thread.accountId); }
  }
  const operations: Pick<CoreOperations, typeof methods[number]> = {
    async listScheduledMessages(params) {
      calls.push(structuredClone({ method: "listScheduledMessages", params }));
      if (!enabled || busy.has(params.thread.accountId)) throw { code: "unsupported" };
      busy.add(params.thread.accountId);
      for (const proof of proofs.values()) if (proof.thread.accountId === params.thread.accountId) proof.used = true;
      const mode = readMode; readMode = "normal";
      try {
        if (mode === "hold") await new Promise<void>(resolve => { release = resolve; });
        if (mode === "error") throw { code: "unsupported" };
        const items = mode === "empty" ? [] : structuredClone(rows(params.thread)), actionContext = mode === "readonly" ? null : `scheduled-proof-${++serial}`;
        if (actionContext) proofs.set(actionContext, { thread: structuredClone(params.thread), used: false, rows: structuredClone(items) });
        return { thread: structuredClone(params.thread), items, coverage: mode === "malformed" ? "prefix" as "complete" : "complete", actionContext };
      } finally { busy.delete(params.thread.accountId); }
    },
    editScheduledMessage: params => mutate({ method: "editScheduledMessage", params }),
    deleteScheduledMessage: params => mutate({ method: "deleteScheduledMessage", params }),
    sendScheduledMessageNow: params => mutate({ method: "sendScheduledMessageNow", params }),
  };
  return { operations, controls: {
    scheduledEnabled(value: boolean) {
      enabled = value;
      for (const cap of ["scheduled", "scheduled.edit"]) {
        if (value) { if (!original.has(cap)) original.set(cap, plugin.capabilities?.[cap]); plugin.capabilities![cap] = true; }
        else { const previous = original.get(cap); if (previous === undefined) delete plugin.capabilities![cap]; else plugin.capabilities![cap] = previous; }
      }
      listeners.forEach(listener => listener({ kind: "inventory" }));
    },
    scheduledEditing(value: boolean) { if (value) plugin.capabilities!["scheduled.edit"] = true; else delete plugin.capabilities!["scheduled.edit"]; listeners.forEach(listener => listener({ kind: "inventory" })); },
    scheduledCalls: () => structuredClone(calls),
    nextScheduledRead(mode: string) { readMode = mode; }, nextScheduledWrite(mode: string) { writeMode = mode; },
    releaseScheduled() { const finish = release; release = null; finish?.(); },
    scheduledSourceChanged(accountId: string) { for (const proof of proofs.values()) if (proof.thread.accountId === accountId) proof.used = true; listeners.forEach(listener => listener({ kind: "account", accountId })); },
    resetScheduled() { queues.clear(); proofs.clear(); },
  } };
}
