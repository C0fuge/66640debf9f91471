import { ArrowDown, Download, Ellipsis, RefreshCw, X } from "lucide-react";
import { MessagePreview } from "../../preferences/MessagePreview";
import { useLocale } from "../../i18n";
import { useId, useLayoutEffect, useRef, useState } from "react";
import type { AccountSummary, CoreClient, MediaAccess, MediaJob, MediaJobPage, Message, PluginSummary, ThreadKey } from "../../core";
import { attachmentBytes } from "./AttachmentSummary";
import { outcomeUnknown } from "./actions";
import { albumAttachments, selectAlbumAttachment } from "./albumAttachments";
import { acknowledgeOldMediaIntent, cancelMediaReceipt, isMediaJobPage, learnMediaPage, mediaCancelNeedsRead, mediaJobError, mediaJobProgress,
  mediaPermissions, observedMediaScopes, pendingMediaIntents, sameMediaReceipt, sameMediaTarget, startMediaIntent, terminalMediaStates, type MediaIntent } from "./mediaJobs";
import { failureText, threadId } from "./shared";
import { useAccountReads } from "./useAccountReads";

export interface MediaSelection { thread: ThreadKey; message: Message | null; attachmentId?: string }
interface Props {
  selection: MediaSelection; client: CoreClient; plugin?: PluginSummary | null; account?: AccountSummary | null;
  mediaAccess?: MediaAccess; changed: boolean; saveOnly?: boolean; current?: () => boolean; close: () => void;
}

export function AttachmentActions({ thread, message, attachmentId, client, plugin, mediaAccess, disabled, select }: {
  thread: ThreadKey; message: Message; attachmentId?: string; client: CoreClient; plugin?: PluginSummary | null; mediaAccess?: MediaAccess;
  disabled: boolean; select: (selection: MediaSelection) => void;
}) {
  const { t } = useLocale();
  const exact = { ...thread, topicId: message.topicId };
  const cap = plugin?.capabilities?.["media.download"];
  const downloadable = (cap === true || typeof cap === "object" && cap !== null)
    && (attachmentId === undefined || plugin?.capabilities?.["media.attachments"] === true);
  const attachment = attachmentId === undefined ? message.attachment || message.mediaKind : selectAlbumAttachment(message, attachmentId);
  if (typeof client.listMediaJobs !== "function" || message.deleted || message.messageId.startsWith("local:")
    || ["sending", "failed"].includes(message.delivery ?? "") || !attachment
    || !(downloadable || mediaAccess?.saveCopy || pendingMediaIntents(client, exact, message.messageId, attachmentId).length)) return null;
  return <button type="button" className="thread-attachment-action" data-download={downloadable} disabled={disabled}
    aria-label={t("Attachment actions")} aria-haspopup="dialog" title={t("Attachment actions")}
    onClick={() => select({ thread: exact, message, attachmentId })}>
    {downloadable ? <ArrowDown size={32} strokeWidth={1.6} aria-hidden="true" /> : <Ellipsis size={16} aria-hidden="true" />}
  </button>;
}

export function MediaJobsPanel(props: Props) {

  const [scope, setScope] = useState(props.selection.thread);
  return <MediaJobsDialog key={threadId(scope)} {...props} selection={{ ...props.selection, thread: scope }}
    scopes={observedMediaScopes(props.client, props.selection.thread)} chooseScope={setScope} />;
}

function JobRow({ job, client, disabled, showMember, cancel, check }: {
  job: MediaJob; client: CoreClient; disabled: boolean; showMember: boolean; cancel: () => void; check: () => void;
}) {
  const { t, renderNotice, locale } = useLocale();
  const done = attachmentBytes(job.doneBytes, locale), total = attachmentBytes(job.totalBytes, locale);
  const labels: Record<MediaJob["state"], string> = { queued: "Queued", running: job.kind === "download" ? "Downloading" : "Saving copy",
    choosing: "Choosing destination", committing: "Finishing copy", cancelling: "Cancellation requested; waiting for completion",
    succeeded: job.kind === "download" ? "Download completed" : "Saved a new copy", failed: "Failed", cancelled: "Cancelled", unknown: "Outcome unknown" };
  const error = mediaJobError(job);
  const progress = mediaJobProgress(job);
  return <li className="media-job" data-state={job.state} data-job-id={job.id}>
    <strong>{job.kind === "download" ? t("Download") : t("Save copy")} · {t("Message")} <span dir="auto">{job.messageId}</span>
      {showMember && job.attachmentId && <> · <span dir="auto">{t("Attachment {number}", { number: job.attachmentId })}</span></>}</strong>
    <span role="status">{renderNotice(labels[job.state])}</span>
    {(done !== null || total !== null) && <span>{done ?? t("Progress unknown")}{total !== null && ` / ${total}`}</span>}
    {!terminalMediaStates.has(job.state) && <progress max={1000} value={progress} aria-label={job.kind === "download" ? t("Download progress") : t("Save copy progress")} />}
    {error && <p>{renderNotice(error)}</p>}
    {job.state === "unknown" && !error && <p>{t("The result is unknown. A saved copy may already exist; review before another action.")}</p>}
    <div className="message-action-buttons">
      <button type="button" disabled={disabled} onClick={check}>{t("Check job")}</button>
      {!terminalMediaStates.has(job.state) && <button type="button" className="cancel-media-job" title={t("Cancel job")} aria-label={t("Cancel job")}
        disabled={disabled || job.cancelRequested || mediaCancelNeedsRead(client, job)} onClick={cancel}>
        <X size={32} strokeWidth={1.5} aria-hidden="true" />
        <svg width="44" height="44" aria-hidden="true">
          <circle cx="22" cy="22" r="17.5" pathLength="1000" strokeDasharray={progress === undefined ? "240 760" : `${progress} ${1000 - progress}`} />
        </svg>
      </button>}
    </div>
  </li>;
}

function MediaJobsDialog({ selection, client, plugin, account, mediaAccess, changed, saveOnly, current, close, scopes, chooseScope }: Props & {
  scopes: ThreadKey[]; chooseScope: (scope: ThreadKey) => void;
}) {
  const { t, renderNotice } = useLocale();
  const { thread, message, attachmentId } = selection;
  const albumNumber = message && attachmentId !== undefined
    ? albumAttachments(message).findIndex(item => item.attachmentId === attachmentId) + 1 : 0;
  const selectedTarget = message ? { thread, messageId: message.messageId, attachmentId } : null;
  const dialog = useRef<HTMLDialogElement>(null), heading = useId();
  const cursor = useRef<string | null>(null);
  const focus = useRef<MediaJob | null>(null);
  const [page, setPage] = useState<MediaJobPage | null>(null);
  const [focused, setFocused] = useState<MediaJob | null>(null);
  const [notice, setNotice] = useState("");

  async function lookup(expected: MediaJob | MediaIntent, active: () => boolean) {
    const { requestKey } = expected;
    const next = await client.listMediaJobs({ thread, cursor: null, requestKey });
    if (!active()) return null;
    if (!isMediaJobPage(next, thread, requestKey)) throw { code: "unavailable" };
    const job = next.jobs[0];
    if (job && !sameMediaReceipt(job, expected)) throw { code: "unavailable" };
    learnMediaPage(client, thread, next);
    setPage(current => current?.sessionId === next.sessionId ? { ...current, remainingRequestKeys: next.remainingRequestKeys } : { ...next, jobs: [], nextCursor: null });
    if (job) { focus.current = job; setFocused(job); }
    else if (focus.current?.requestKey === requestKey) { focus.current = null; setFocused(null); }
    return next;
  }

  async function read(active: () => boolean) {
    const next = await client.listMediaJobs({ thread, cursor: cursor.current, requestKey: null });
    if (!active()) return;
    if (!isMediaJobPage(next, thread, null)) throw { code: "unavailable" };
    learnMediaPage(client, thread, next);
    setPage(next);
    const current = focus.current;
    if (current) {
      const job = next.jobs.find(job => sameMediaReceipt(job, current));
      if (job) { focus.current = job; setFocused(job); }
      else if (current.sessionId === next.sessionId) await lookup(current, active);
      else { focus.current = null; setFocused(null); }
    }
  }
  const reads = useAccountReads(client, thread.accountId, read);
  useLayoutEffect(() => { const element = dialog.current!; element.showModal(); return () => element.close(); }, []);
  const pending = pendingMediaIntents(client, thread, message?.messageId, attachmentId);
  const scopedJobs = attachmentId === undefined ? page?.jobs ?? [] : page?.jobs.filter(job => selectedTarget && sameMediaTarget(job, selectedTarget)) ?? [];
  const listed = [...(focused && !scopedJobs.some(job => job.id === focused.id) ? [focused] : []), ...scopedJobs];
  // Keep the selected attachment ahead of unrelated history. Preserve the
  // backend order within each group and leave pagination untouched.
  const jobs = selectedTarget ? listed.sort((a, b) =>
    Number(sameMediaTarget(b, selectedTarget)) - Number(sameMediaTarget(a, selectedTarget))) : listed;
  const permissions = message ? mediaPermissions(client, plugin, account, mediaAccess, message, attachmentId) : { download: false, save: false };
  const blocked = reads.busy || !reads.subscribed || !!reads.error;
  const unresolved = message && pending.length > 0;
  const activeTarget = selectedTarget && jobs.some(job => sameMediaTarget(job, selectedTarget) && !terminalMediaStates.has(job.state));
  const startsBlocked = blocked || !page || page.remainingRequestKeys === 0 || !!unresolved || !!activeTarget || changed;

  const recentDownload = selectedTarget && jobs.find(job => job.kind === "download" && sameMediaTarget(job, selectedTarget));
  const retryDownload = recentDownload?.state === "failed" || recentDownload?.state === "cancelled";

  function start(kind: "download" | "save") {
    if (!message || !page || startsBlocked || current?.() === false) return;
    reads.run(async active => {
      try {
        const job = await startMediaIntent(client, thread, message.messageId, kind, page, undefined, attachmentId);
        if (!active()) return;
        focus.current = job; setFocused(job); cursor.current = null;
        setNotice("The job was accepted. Review its reported state below.");
        await read(active);
      } catch (cause) {
        if (!active()) return;
        setNotice(pendingMediaIntents(client, thread, message.messageId, attachmentId).length ?
          "The start result is unknown. Recover this request before another action." : failureText(cause));
      }
    });
  }
  function recover(intent: MediaIntent) {
    reads.run(async active => {
      const next = await lookup(intent, active);
      if (!next) return;
      setNotice(next.sessionId !== intent.sessionId ? "The app session changed. An earlier saved copy may exist; review before acknowledging this request."
        : next.jobs.length ? "Recovered the existing job. No operation was restarted."
          : "No receipt has appeared. The original start may still be pending; keep this request and check again.");
    });
  }
  function check(job: MediaJob) {
    reads.run(async active => {
      const next = await lookup(job, active);
      if (next) setNotice(next.jobs.length ? "Review the job's reported state." : "This job was not returned in the current app session.");
    });
  }
  function cancel(job: MediaJob) {
    reads.run(async active => {
      try {
        const next = await cancelMediaReceipt(client, job);
        if (!active()) return;
        focus.current = next; setFocused(next);
        setNotice("Review the reported state. A verified completion may win a late cancellation.");
        await read(active);
      } catch (cause) {
        if (active()) setNotice(outcomeUnknown(cause) || mediaCancelNeedsRead(client, job)
          ? "The cancellation result is unknown. Check the job before another cancellation." : failureText(cause));
      }
    });
  }

  return <dialog ref={dialog} className="message-action-dialog media-jobs-panel" aria-labelledby={heading}
    onCancel={event => { event.preventDefault(); close(); }}>
    <h2 id={heading}>{saveOnly ? t("Save a copy") : message ? t("Attachment actions") : t("Attachment jobs")}</h2>
    {albumNumber > 0 && !changed && <p>{t("Attachment {number}", { number: albumNumber })}</p>}
    {!message && scopes.length > 1 && <label>{t("Job scope")} <select value={threadId(thread)} disabled={reads.busy}
      onChange={event => { const scope = scopes.find(scope => threadId(scope) === event.target.value); if (scope) chooseScope(scope); }}>
      {scopes.map(scope => <option key={threadId(scope)} value={threadId(scope)}>{scope.topicId === null ? t("Main chat") : t("Topic {id}", { id: scope.topicId })}</option>)}
    </select></label>}
    {message?.text && !changed && <p className="media-job-caption" dir="auto"><MessagePreview>{message.entities?.some(entity => entity?.type === "spoiler") ? t("Spoiler") : message.text}</MessagePreview></p>}
    {changed && <p role="status">{t("The attachment changed. Close and reopen its actions before starting an operation.")}</p>}
    {message && <div className="media-job-starts">
      {!saveOnly && <button type="button" className="dialog-primary" aria-label={t("Download attachment")} disabled={startsBlocked || !permissions.download} onClick={() => start("download")}>
        {retryDownload ? <RefreshCw size={16} aria-hidden="true" /> : <Download size={16} aria-hidden="true" />}
        {t("Download attachment")}{retryDownload && <span> · {t("Retry")}</span>}
      </button>}
      {mediaAccess?.saveCopy === true && <>
        <p>{t("Save a new copy — existing files will not be replaced. Saving never downloads implicitly; a completed download may later be evicted from the cache.")}</p>
        <button type="button" disabled={startsBlocked || !permissions.save} onClick={() => start("save")}>{t("Save a new copy")}</button>
      </>}
    </div>}
    {page?.remainingRequestKeys === 0 && <p>{t("Session request limit reached. Existing jobs can still be checked and cancelled.")}</p>}
    {pending.map(intent => <div key={intent.requestKey} className="media-job-recovery">
      <p>{intent.kind === "download" ? t("Download") : t("Save-copy")} · {intent.phase === "starting" ? t("Awaiting a receipt") : t("Start outcome unknown")} · {t("Message")} <span dir="auto">{intent.messageId}</span>
        {attachmentId === undefined && intent.attachmentId && <> · <span dir="auto">{t("Attachment {number}", { number: intent.attachmentId })}</span></>}</p>
      {page && page.sessionId !== intent.sessionId ? <>
        <p>{t("An earlier saved copy may already exist. This previous-session request cannot be recovered here.")}</p>
        <button type="button" disabled={blocked} onClick={() => { acknowledgeOldMediaIntent(client, intent, page.sessionId); setNotice("Previous-session warning acknowledged. Another operation requires a new explicit action."); }}>{t("Acknowledge previous session")}</button>
      </> : <button type="button" disabled={blocked} onClick={() => recover(intent)}>{t("Recover request")}</button>}
    </div>)}
    {(reads.error || notice) && <p role="status">{renderNotice(reads.error || notice)}</p>}
    <ul className="media-job-list">{jobs.map(job => <JobRow key={job.id} job={job} client={client} disabled={blocked} showMember={attachmentId === undefined}
      cancel={() => cancel(job)} check={() => check(job)} />)}</ul>
    {page && !jobs.length && <p>{t("No jobs in this page.")}</p>}
    <div className="message-action-buttons">
      <button type="button" onClick={close}>{t("Close panel")}</button>
      <button type="button" disabled={reads.busy} onClick={() => { cursor.current = null; reads.reload(); }}>{t("Latest jobs")}</button>
      {page?.nextCursor && <button type="button" disabled={blocked} onClick={() => { cursor.current = page.nextCursor; reads.reload(); }}>{t("Earlier jobs")}</button>}
    </div>
  </dialog>;
}
