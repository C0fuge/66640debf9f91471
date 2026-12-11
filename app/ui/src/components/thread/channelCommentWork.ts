import type { CoreClient, ReplySelection, ThreadKey } from "../../core";
import { threadId } from "./shared";

type Phase = "pending" | "unknown";
const work = new WeakMap<CoreClient, ReturnType<typeof createCommentWork>>();

function createCommentWork() {
  const attempts = new Map<string, Phase>();
  const listeners = new Set<() => void>();
  const changed = () => listeners.forEach(listener => listener());
  return {
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },
    phase(key: string) { return attempts.get(key) ?? null; },
    begin(key: string) {
      if (attempts.has(key) || attempts.size >= 128) return null;
      attempts.set(key, "pending");
      changed();
      return (unknown: boolean) => {
        if (unknown) attempts.set(key, "unknown");
        else attempts.delete(key);
        changed();
      };
    },
  };
}

export function channelCommentWork(client: CoreClient, thread: ThreadKey, selection: ReplySelection) {
  let current = work.get(client);
  if (!current) {
    current = createCommentWork();
    work.set(client, current);
  }
  // A local history reload can mint another row for the same native post.
  // Keep the unresolved write on that post across new row/owner proofs.
  const key = JSON.stringify([threadId(thread), selection.messageId]);
  const ledger = current;
  return { subscribe: ledger.subscribe, phase: () => ledger.phase(key), begin: () => ledger.begin(key) };
}
