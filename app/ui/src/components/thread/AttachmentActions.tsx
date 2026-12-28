import { ArrowDown, Check, Ellipsis, FolderOpen, RefreshCw, X } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import type { AccountSummary, CoreClient, MediaAccess, MediaJob, Message, PluginSummary, ThreadKey } from "../../core";
import { useLocale } from "../../i18n";
import { attachmentRevealKey } from "./AttachmentSummary";
import { selectAlbumAttachment } from "./albumAttachments";
import { cancelMediaReceipt, isMediaJobPage, learnMediaPage, mediaCancelNeedsRead, mediaJobError, mediaJobProgress, mediaReadEpoch,
  mediaPermissions, observedMediaDownload, pendingMediaIntents, sameMediaReceipt, sameMediaTarget, startMediaIntent,
  subscribeMediaDownloads, terminalMediaStates } from "./mediaJobs";
import type { MediaSelection } from "./MediaJobsPanel";
import { failureText } from "./shared";

const unknownDownload = "The download outcome is unknown. Check Attachment jobs.";
const unknownCancel = "The cancellation result is unknown. Check the job before another cancellation.";

export function AttachmentActions({ thread, message, attachmentId, client, plugin, account, mediaAccess,
  disabled, select, openSaved, viewerBusy, mediaCurrent }: {
  thread: ThreadKey; message: Message; attachmentId?: string; client: CoreClient; plugin?: PluginSummary | null;
  account?: AccountSummary | null; mediaAccess?: MediaAccess; disabled: boolean; select: (selection: MediaSelection) => void;
  openSaved?: () => void; viewerBusy: boolean; mediaCurrent: () => boolean;
}) {
  const { t, renderNotice } = useLocale();
  const exact = { ...thread, topicId: message.topicId };
  const target = { thread: exact, messageId: message.messageId, attachmentId };
  const identity = attachmentRevealKey(exact, message, attachmentId);
  const observe = useCallback((listener: () => void) => subscribeMediaDownloads(client, listener), [client]);
  const job = useSyncExternalStore(observe, () => observedMediaDownload(client, target, identity));
  const pending = pendingMediaIntents(client, exact, message.messageId, attachmentId);
  const [notice, setNotice] = useState<{ identity: string; text: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const operation = useRef<object | null>(null);
  const current = useRef<object | null>(null);
  const canList = typeof client.listMediaJobs === "function";
  const canDownload = canList && account?.accountId === exact.accountId && account.pluginId === plugin?.pluginId
    && mediaPermissions(client, plugin, account, mediaAccess, message, attachmentId).download;
  const available = useRef(false);
  useLayoutEffect(() => { available.current = canDownload && !disabled; }, [canDownload, disabled]);
  useLayoutEffect(() => {
    current.current = {};
    setBusy(false);
    return () => { current.current = null; operation.current = null; };
  }, [client, identity, account?.pluginId]);
  const liveJob = job && !terminalMediaStates.has(job.state) ? job : undefined;
  const receiptKey = liveJob && JSON.stringify([liveJob.sessionId, liveJob.id, liveJob.requestKey]);
  const updateJob = useRef(liveJob);
  useLayoutEffect(() => { updateJob.current = liveJob; }, [liveJob]);

  useEffect(() => {
    const expected = updateJob.current;
    if (!expected || !canList) return;
    let active = true;
    let reading = false, dirty = false;
    let stop: (() => void) | undefined;
    const mounted = current.current;
    const valid = () => active && mounted === current.current;
    const refresh = async () => {
      if (!valid()) return;
      dirty = true;
      if (reading) return;
      reading = true;
      try {
        while (dirty && valid() && updateJob.current && sameMediaReceipt(updateJob.current, expected)) {
          dirty = false;
          const next = await readDownload(client, expected, valid);
          if (valid()) setNotice(next ? null : { identity, text: unknownDownload });
        }
      } catch {
        if (valid()) setNotice({ identity, text: unknownDownload });
      } finally { reading = false; }
    };
    void client.subscribe(change => {
      if (change.kind === "account" && change.accountId === expected.thread.accountId) void refresh();
    }).then(unsubscribe => {
      if (!valid()) { unsubscribe(); return; }
      stop = unsubscribe;
      // The first progress event can arrive before this circle mounts.
      void refresh();
    }, () => { if (valid()) setNotice({ identity, text: unknownDownload }); });
    return () => { active = false; stop?.(); };
  }, [client, identity, receiptKey, canList, account?.pluginId]);

  function run(task: (valid: () => boolean) => Promise<void>) {
    const mounted = current.current;
    if (!mounted || operation.current) return;
    const token = {};
    operation.current = token;
    setBusy(true);
    setNotice(null);
    const valid = () => current.current === mounted;
    void task(valid).catch(cause => {
      if (valid()) setNotice({ identity, text: failureText(cause) });
    }).finally(() => {
      if (operation.current !== token) return;
      operation.current = null;
      setBusy(false);
    });
  }
  function start() {
    if (!available.current || !mediaCurrent() || pending.length || liveJob || job?.state === "unknown" || job?.error?.outcomeUnknown) return;
    run(async valid => {
      const readEpoch = mediaReadEpoch(client);
      const page = await client.listMediaJobs({ thread: exact, cursor: null, requestKey: null });
      if (!valid() || !available.current || !mediaCurrent()) return;
      if (!isMediaJobPage(page, exact, null)) throw { code: "unavailable" };
      learnMediaPage(client, exact, page, readEpoch);
      if (page.jobs.some(item => sameMediaTarget(item, target) && !terminalMediaStates.has(item.state))) {
        setNotice({ identity, text: "An attachment job is already running. Check Attachment jobs." });
        return;
      }
      try {
        await startMediaIntent(client, exact, message.messageId, "download", page, undefined, attachmentId, identity);
      } catch (cause) {
        if (valid()) setNotice({ identity, text: pendingMediaIntents(client, exact, message.messageId, attachmentId).length
          ? unknownDownload : failureText(cause) });
      }
    });
  }
  function cancel(expected: MediaJob) {
    if (expected.cancelRequested || mediaCancelNeedsRead(client, expected) || disabled || !mediaCurrent()) return;
    run(async valid => {
      try {
        await cancelMediaReceipt(client, expected);
      } catch (cause) {
        if (valid()) setNotice({ identity, text: mediaCancelNeedsRead(client, expected) ? unknownCancel : failureText(cause) });
      }
    });
  }

  const attachment = attachmentId === undefined ? message.attachment || message.mediaKind : selectAlbumAttachment(message, attachmentId);
  if (message.deleted || message.messageId.startsWith("local:") || ["sending", "failed"].includes(message.delivery ?? "") || !attachment) return null;
  const cap = plugin?.capabilities?.["media.download"];
  const hasDownload = (cap === true || typeof cap === "object" && cap !== null)
    && (attachmentId === undefined || plugin?.capabilities?.["media.attachments"] === true);
  const menu = canList && (hasDownload || mediaAccess?.saveCopy || job || pending.length);
  const report = notice?.identity === identity ? notice.text : null;
  const unresolved = pending.some(intent => intent.phase === "unknown") || job?.state === "unknown"
    || job?.error?.outcomeUnknown || report === unknownDownload;
  const starting = !liveJob && (busy || pending.some(intent => intent.phase === "starting"));
  const blocked = disabled || busy || starting || !!pending.length || !!unresolved;
  const complete = job?.state === "succeeded" && !job.error;
  const retry = job?.state === "failed" || job?.state === "cancelled";
  const showDirect = canDownload || liveJob || complete;
  const showActions = () => select({ thread: exact, message, attachmentId });
  const actionLabel = complete ? t(openSaved ? "Open saved media" : "Download completed") : liveJob ? t("Cancel job")
    : starting ? t("Awaiting a receipt") : retry ? t("Retry") : t("Download attachment");
  const progress = liveJob ? mediaJobProgress(liveJob) : undefined;
  const status = report || (unresolved ? unknownDownload : liveJob?.cancelRequested
    ? "Cancellation requested; waiting for completion" : retry && job ? mediaJobError(job) || (job.state === "failed" ? "Failed" : "Cancelled") : null);
  return <>
    {showDirect && <span className="thread-inline-transfer" data-complete={complete}>
      <button type="button" className={complete && openSaved ? "thread-attachment-action saved-media-action" : "thread-attachment-action"}
        disabled={blocked || (complete ? viewerBusy
          : liveJob ? liveJob.cancelRequested || mediaCancelNeedsRead(client, liveJob) || !!report : !canDownload)}
        aria-label={actionLabel} title={status ? renderNotice(status) : actionLabel}
        onClick={complete ? openSaved ?? showActions : liveJob ? () => cancel(liveJob) : start}>
        {complete ? (openSaved ? <><FolderOpen size={24} aria-hidden="true" /><span>{t("Open saved media")}</span></> : <Check size={24} aria-hidden="true" />)
          : liveJob ? <X size={25} aria-hidden="true" />
          : !starting && (retry ? <RefreshCw size={24} aria-hidden="true" /> : <ArrowDown size={32} strokeWidth={1.6} aria-hidden="true" />)}
      </button>
      {(liveJob || starting) && <svg className="thread-inline-progress" role="progressbar" aria-label={t("Download progress")}
        aria-valuemin={0} aria-valuemax={1000} aria-valuenow={progress} width="44" height="44">
        <circle cx="22" cy="22" r="17.5" pathLength="1000" strokeDasharray={progress === undefined ? "240 760" : `${progress} ${1000 - progress}`} />
      </svg>}
    </span>}
    {(menu || !complete && openSaved) && <span className="thread-attachment-secondary">
      {!complete && openSaved && <button type="button" title={t("Open saved media")} className="thread-attachment-action saved-media-action"
        disabled={disabled || viewerBusy} onClick={openSaved}><FolderOpen size={18} aria-hidden="true" /><span>{t("Open saved media")}</span></button>}
      {!!menu && <button type="button" className="thread-attachment-action" disabled={disabled}
        aria-label={t("Attachment actions")} aria-haspopup="dialog" title={t("Attachment actions")}
        onClick={showActions}><Ellipsis size={16} aria-hidden="true" /></button>}
    </span>}
    {status && <span className="thread-inline-transfer-status" role="status">{renderNotice(status)}</span>}
  </>;
}

async function readDownload(client: CoreClient, expected: MediaJob, valid: () => boolean) {
  const { thread, requestKey } = expected;
  const readEpoch = mediaReadEpoch(client);
  const page = await client.listMediaJobs({ thread, cursor: null, requestKey });
  if (!valid() || !isMediaJobPage(page, thread, requestKey)) return null;
  const job = page.jobs[0];
  if (!job || !sameMediaReceipt(job, expected)) return null;
  learnMediaPage(client, thread, page, readEpoch);
  return job;
}
