import type { CoreChange, CoreClient, HistoryPage, MediaJob, MediaStart } from "../../core";
import { isMediaJobPage, learnMediaPage, mediaReadEpoch, pendingMediaIntents, sameMediaReceipt, sameMediaTarget, startMediaIntent,
  terminalMediaStates } from "./mediaJobs";
import { failureText } from "./shared";

export interface ViewerDownloadSelection {
  target: Pick<MediaStart, "thread" | "messageId" | "attachmentId">;
  generation: string;
  current: () => boolean;
  // An ordinary invalidation during the read leaves the current attempt dirty.
  refresh?: (current: () => boolean) => Promise<HistoryPage | null | undefined>;
  retain?: () => () => void;
}

export type ViewerDownloadStatus = string | MediaJob | null;
const viewerDownloadUnknown = "The download outcome is unknown. Check Attachment jobs.";

interface Download extends ViewerDownloadSelection {
  job: MediaJob | null;
  dirty: boolean;
  reading: boolean;
  opening: boolean;
  release?: () => void;
}

// Account invalidations carry no job identity. A notification can request an
// exact read, but only the original receipt can authorize a viewer reopen.
export function viewerDownload(client: CoreClient, update: (status: ViewerDownloadStatus) => void) {
  let download: Download | null = null;
  function detach() {
    download?.release?.();
    download = null;
  }
  function finish(status: string) {
    detach();
    update(status);
  }
  function current(attempt: Download) {
    if (download !== attempt) return false;
    if (attempt.current()) return true;
    finish("The attachment changed before the operation completed.");
    return false;
  }
  function accept(attempt: Download, job: MediaJob) {
    if (job.state === "unknown" || job.error?.outcomeUnknown || job.state === "succeeded" && job.error) {
      finish(viewerDownloadUnknown);
      return;
    }
    attempt.job = job;
    if (terminalMediaStates.has(job.state) && job.state !== "succeeded") attempt.release?.();
    update(job);
  }
  async function refresh(attempt: Download) {
    if (attempt.reading || !attempt.job || terminalMediaStates.has(attempt.job.state) || !current(attempt)) return;
    attempt.reading = true;
    const expected = attempt.job;
    const { thread, requestKey } = expected;
    try {
      while (download === attempt && attempt.dirty && attempt.job && !terminalMediaStates.has(attempt.job.state)) {
        attempt.dirty = false;
        const readEpoch = mediaReadEpoch(client);
        const page = await client.listMediaJobs({ thread, cursor: null, requestKey });
        if (!current(attempt)) return;
        const job = isMediaJobPage(page, thread, requestKey) ? page.jobs[0] : undefined;
        if (!job || !sameMediaReceipt(job, expected)) { finish(viewerDownloadUnknown); return; }
        learnMediaPage(client, thread, page, readEpoch);
        accept(attempt, job);
      }
    } catch {
      if (current(attempt)) finish(viewerDownloadUnknown);
    } finally { attempt.reading = false; }
  }

  return {
    async start(selection: ViewerDownloadSelection, ready: () => boolean) {
      if (download || !ready() || !selection.current()) return;
      const attempt: Download = { ...selection, job: null, dirty: false, reading: false, opening: false };
      download = attempt;
      attempt.release = attempt.retain?.();
      update("Awaiting a receipt");
      const { thread, messageId, attachmentId } = attempt.target;
      try {
        const readEpoch = mediaReadEpoch(client);
        const page = await client.listMediaJobs({ thread, cursor: null, requestKey: null });
        if (!current(attempt)) return;
        if (!ready()) { finish("The attachment changed before the operation completed."); return; }
        if (!isMediaJobPage(page, thread, null)) throw { code: "unavailable" };
        learnMediaPage(client, thread, page, readEpoch);
        if (page.jobs.some(job => sameMediaTarget(job, attempt.target) && !terminalMediaStates.has(job.state))) {
          finish("An attachment job is already running. Check Attachment jobs.");
          return;
        }
        const job = await startMediaIntent(client, thread, messageId, "download", page, undefined, attachmentId);
        if (!current(attempt)) return;
        accept(attempt, job);
        if (attempt.dirty) void refresh(attempt);
      } catch (cause) {
        if (current(attempt)) finish(pendingMediaIntents(client, thread, messageId, attachmentId).length
          ? viewerDownloadUnknown : failureText(cause));
      }
    },
    observe(change: CoreChange) {
      const attempt = download;
      if (!attempt || !current(attempt) || change.kind !== "account" || change.accountId !== attempt.target.thread.accountId) return;
      attempt.dirty = true;
      void refresh(attempt);
    },
    takeOpen(fresh: boolean) {
      const attempt = download;
      if (!attempt || attempt.opening || attempt.job?.state !== "succeeded" || !(fresh || attempt.refresh) || !current(attempt)) return null;
      attempt.opening = true;
      return { current: () => download === attempt && attempt.current(), generation: attempt.generation,
        refresh: attempt.refresh, release: () => attempt.release?.() };
    },
    detach,
  };
}
