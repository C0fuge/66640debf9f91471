import { FilePlus } from "lucide-react";
import { createPortal } from "react-dom";
import { useLocale, translate, type Locale } from "../../i18n";
import { useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type RefObject } from "react";
import type { ChatSummary, CoreChange, CoreClient, FileStage, FileStagePage, Inventory, ReplySelection } from "../../core";
import type { ComposerDraftReply } from "../../core/composerDraft";
import { useNativeFileDrop, type NativeDropOffer } from "./useNativeFileDrop";
import { nativeDropBusy, nativeDropChanges, stageNativeBatch, type NativeDropResult } from "./nativeDropTransfer";
import { fileImportAvailable, recordingStageKind, validFileImportName, validSentAlbumReceipt } from "../../core/fileImport";
import { validSchedulePlan } from "../../core/textSchedule";
import { fileImportQueue, maxFilesPerImport, type FileImportInput, type FileImportSource } from "./fileImport";
import { PlannedSendTime, ScheduledReplyPreview, ScheduleSendDialog } from "./ScheduleTextDialog";
import { failureText, threadId } from "../thread/shared";
import { useAccountReads } from "../thread/useAccountReads";
import { changeFile, exactReplySelection, fileAccess, fileAction, fileDraft, fileInProgress, fileScheduleReply, invalidatesFileScheduleReview,
  isAlbumStage, isFileStagePage, learnFilePage, pendingFileStarts, rememberFileDraft, reviewOldFileIntent, scheduleStagedAlbum,
  selectFile, stageNotice, validCaption, type FileScheduleReplySource, type FileSend } from "./fileIngress";

const labels: Record<FileStage["state"], string> = { choosing: "Choosing file…", copying: "Copying file…", ready: "Ready to send",
  verifying: "Checking saved file…", enqueuing: "Adding to outbox…", enqueued: "Added to outbox", admissionUnknown: "Admission unconfirmed",
  cancelling: "Cancelling…", cancelled: "Cancelled", failed: "File preparation failed",
  albumSending: "Sending album…", albumSent: "Album sent", albumUnknown: "Album delivery unconfirmed" };
function size(n: string | null, locale: Locale) {
  return n === null ? translate(locale, "Size unknown") : translate(locale, "{count} bytes", { count: new Intl.NumberFormat(locale === "ru" ? "ru-RU" : "en-US").format(BigInt(n)) });
}
type Access = ReturnType<typeof fileAccess>;
interface AlbumDraft { pageKey: string; ids: string[]; caption: string; silent: boolean; replyTo: ReplySelection | null }
interface AlbumScheduleReview { client: CoreClient; epoch: number; draft: AlbumDraft; stages: FileStage[]; reply: ComposerDraftReply | null }
interface AlbumScheduleStatus { confirmed: boolean; scheduleAt: string; sessionId: string; stageIds: string[] }
interface FileScheduleReview { client: CoreClient; epoch: number; draft: FileSend; stage: FileStage; reply: ComposerDraftReply | null }
type ReviewedFileSchedule = Pick<FileScheduleReview, "epoch" | "reply"> & { scheduleAt: string };
const albumScheduleUnknown = "Could not confirm album scheduling. Check Scheduled Messages before sending again.";
function sameReply(a: ReplySelection, b: ReplySelection) {
  return a.messageId === b.messageId && a.rowKey === b.rowKey
    && a.ownerContext.accountId === b.ownerContext.accountId && a.ownerContext.sessionId === b.ownerContext.sessionId
    && a.ownerContext.contextToken === b.ownerContext.contextToken;
}

function sameReviewedReply(review: ComposerDraftReply | null, current: ComposerDraftReply | null | undefined) {
  return review === null ? current === null : current != null && sameReply(review, current)
    && review.preview === current.preview && review.previewLabel === current.previewLabel;
}

function samePreparedFile(a: FileStage, b: FileStage) {
  return a.stageId === b.stageId && a.sessionId === b.sessionId && a.requestKey === b.requestKey
    && a.name === b.name && a.bytes === b.bytes && a.format === b.format && threadId(a.thread) === threadId(b.thread);
}

function StageRow({ client, stage, access, restricted, busy, mutate, album, schedule, albumSchedule }: {
  client: CoreClient; stage: FileStage; access: Access; restricted: boolean; busy: boolean;
  album?: { checked: boolean; full: boolean; toggle(): void };
  schedule: { available: boolean; epoch: number; title: string; reply: ComposerDraftReply | null | undefined; replyNotice: string | null;
    readReply: () => ComposerDraftReply | null | undefined };
  albumSchedule?: AlbumScheduleStatus;
  mutate: (stage: FileStage, kind: "send" | "cancel", intent?: FileSend, scheduled?: ReviewedFileSchedule) => void;
}) {
  const { t, renderNotice, locale } = useLocale();
  const [draft, setDraft] = useState(() => fileDraft(client, stage));
  const action = fileAction(client, stage);
  const [draftError, setDraftError] = useState<string | null>(null);
  const [review, setReview] = useState<FileScheduleReview | null>(null);
  const scheduleButton = useRef<HTMLButtonElement>(null);
  function update(change: Partial<typeof draft>) {
    const next = { ...draft, ...change };
    if (!rememberFileDraft(client, stage, next)) { setDraftError("File draft storage is full. Reopen the app before editing another file caption."); return; }
    setDraftError(null); setDraft(next);
  }
  const recording = recordingStageKind(stage);
  const editable = !recording && stage.state === "ready" && !action && !album?.checked;
  const tooLarge = access.maxBytes !== null && stage.bytes !== null && BigInt(stage.bytes) > BigInt(access.maxBytes);
  const send = editable && !busy && !restricted && access.canSend && !tooLarge && validCaption(draft.caption)
    && (!draft.asFile || access.asFile) && (!draft.spoiler || access.spoiler) && (!draft.silent || access.silent);
  const canSchedule = send && access.schedule && schedule.available && !draft.silent && schedule.reply !== undefined;
  const currentReview = review && review.client === client && review.epoch === schedule.epoch && review.draft === draft
    && samePreparedFile(review.stage, stage) && editable && !restricted && access.schedule && sameReviewedReply(review.reply, schedule.reply);
  useLayoutEffect(() => { if (review && !currentReview) setReview(null); }, [review, currentReview]);
  function closeSchedule() {
    setReview(null);
    requestAnimationFrame(() => { if (scheduleButton.current?.isConnected) scheduleButton.current.focus(); });
  }
  const canCancel = ["choosing", "copying", "ready", "verifying", "albumSent"].includes(stage.state) && !action?.pending
    && (!action || action.kind === "send" && (action.scheduleAt === undefined || action.acknowledged === true));
  const notice = stageNotice(stage);
  const status = albumSchedule?.confirmed && stage.state === "albumSent" ? "Album scheduled" : labels[stage.state];
  return <li className="composer-file-stage">
    <div className="composer-outbox-row"><strong>{recording === "voice" ? t("Voice recording") : recording === "video_note" ? t("Round video recording") : stage.name ?? t("Selected file")}</strong><span>{renderNotice(status)}</span></div>
    {stage.bytes !== null && <div className="composer-file-meta">{size(stage.bytes, locale)}
      {stage.format !== null && <span> · {stage.format === "other" ? t("File") : t("{format} header", { format: stage.format.toUpperCase() })}</span>}</div>}
    {stage.state === "copying" && <div className="composer-status">{stage.copiedBytes === null ? t("Copy progress unavailable.") : stage.bytes === null ? t("Copied {done}", { done: size(stage.copiedBytes, locale) }) : t("Copied {done} of {total}", { done: size(stage.copiedBytes, locale), total: size(stage.bytes, locale) })}</div>}
    {notice && !(albumSchedule && stage.state === "albumUnknown") && <div className="composer-warning" role="status">{renderNotice(notice)}</div>}
    {action?.scheduleAt && !albumSchedule && <div className="composer-file-meta">{t("Scheduled for")} <PlannedSendTime scheduleAt={action.scheduleAt} /></div>}
    {action && !action.pending && !action.acknowledged && !albumSchedule && <div className="composer-warning" role="status">
      {action.kind === "scheduleAlbum" ? t(albumScheduleUnknown) : action.kind === "send"
        ? t("The send request could not be confirmed. Reload file status; it will not be repeated automatically.")
        : t("The cancel request could not be confirmed. Reload file status; it will not be repeated automatically.")}
    </div>}
    {draftError && <div className="composer-warning" role="alert">{renderNotice(draftError)}</div>}
    {album && stage.state === "ready" && <label><input type="checkbox" checked={album.checked}
      disabled={busy || restricted || tooLarge || !!action || album.full && !album.checked}
      onChange={album.toggle} /> {t("Add to album")}</label>}
    {!recording && stage.state === "ready" && !album?.checked && <div className="composer-file-review">
      <label>{t("File caption")}<textarea rows={2} aria-label={t("File caption")} value={draft.caption} readOnly={!editable}
        onChange={e => update({ caption: e.target.value })} /></label>
      {!validCaption(draft.caption) && <span role="status">{t("Caption is too long (up to 1,024 characters).")}</span>}
      {(access.asFile || draft.asFile) && <label><input type="checkbox" checked={draft.asFile} disabled={!editable} onChange={e => update({ asFile: e.target.checked })} /> {t("Send as file")}</label>}
      {(access.spoiler || draft.spoiler) && <label><input type="checkbox" checked={draft.spoiler} disabled={!editable} onChange={e => update({ spoiler: e.target.checked })} /> {t("Spoiler")}</label>}
      {(access.silent || draft.silent) && <label><input type="checkbox" checked={draft.silent === true}
        disabled={!editable} onChange={event => update({ silent: event.target.checked })} /> {t("Send without sound")}</label>}
      {tooLarge && <span role="status">{t("This file exceeds the current account limit.")}</span>}
      <button type="button" disabled={!send} onClick={() => mutate(stage, "send", { ...draft })}>{t("Send file")}</button>
      {access.schedule && <button type="button" ref={scheduleButton} disabled={!canSchedule} onClick={event => {
        const reply = schedule.readReply();
        if (event.nativeEvent.isTrusted && canSchedule && schedule.reply !== undefined && reply !== undefined && sameReviewedReply(schedule.reply, reply)) {
          setReview({ client, stage, draft, epoch: schedule.epoch, reply: structuredClone(reply) });
        }
      }}>{t("Schedule file")}</button>}
      {access.schedule && schedule.replyNotice && <span role="status">{renderNotice(schedule.replyNotice)}</span>}
    </div>}
    {review && currentReview && <ScheduleSendDialog label={t("Schedule file")} title={schedule.title}
      enabled={canSchedule} close={closeSchedule} confirm={scheduleAt => {
        if (!canSchedule) return;
        setReview(null);
        mutate(stage, "send", review.draft, { scheduleAt, epoch: review.epoch, reply: review.reply });
      }}>
      {review.reply && <ScheduledReplyPreview reply={review.reply} />}
      <div className="scheduled-confirmation">
        <p dir="auto"><strong>{review.stage.name ?? t("Selected file")}</strong></p>
        {review.draft.caption && <p dir="auto">{review.draft.caption}</p>}
        {review.draft.asFile && <p>{t("Send as file")}</p>}
        {review.draft.spoiler && <p>{t("Spoiler")}</p>}
      </div>
    </ScheduleSendDialog>}
    {canCancel && <button type="button" disabled={busy} onClick={() => mutate(stage, "cancel")}>{stage.state === "albumSent" ? t("Remove temporary copy") : stage.state === "ready" ? t("Remove unsent file") : t("Cancel file preparation")}</button>}
  </li>;
}

export function FileComposer({ client, chat, readReplySource, importEnabled = false, importInput, nativeDropEnabled, composer, pasteTarget, historyDropSurface, onActivity,
  blocked = false, onRecordingSession, actions, closeActions }: {
  client: CoreClient; chat: ChatSummary; readReplySource: () => FileScheduleReplySource; importEnabled?: boolean; importInput?: RefObject<FileImportInput | null>;
  nativeDropEnabled?: boolean; composer?: RefObject<HTMLElement | null>; pasteTarget?: RefObject<HTMLTextAreaElement | null>;
  historyDropSurface?: RefObject<HTMLElement | null>;
  onActivity?: (active: boolean) => void;
  blocked?: boolean;
  actions: HTMLDivElement | null; closeActions: () => void;
  onRecordingSession?: (sessionId: string | null) => void;
}) {
  const { t, renderNotice, formatNumber } = useLocale();
  const [inventory, setInventory] = useState<Inventory | null>(null);
  const [page, setPage] = useState<FileStagePage | null>(null);
  const [open, setOpen] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [, changed] = useState(0);
  const [album, setAlbum] = useState<AlbumDraft | null>(null);
  const [albumReview, setAlbumReview] = useState<AlbumScheduleReview | null>(null);
  const [albumSchedule, setAlbumSchedule] = useState<AlbumScheduleStatus | null>(null);
  const albumScheduleButton = useRef<HTMLButtonElement>(null);
  const sending = useRef(false);
  const cursor = useRef<string | null>(null);
  const { thread } = chat;
  const replySource = readReplySource();
  const { reply } = replySource;
  const imports = useMemo(() => fileImportQueue(client), [client]);
  const activeImport = useSyncExternalStore(imports.subscribe, imports.snapshot);
  const ownImport = activeImport && (activeImport.source === "paste" || activeImport.source === "drop")
    && threadId(activeImport.thread) === threadId(thread) ? activeImport : null;
  const nativeChanges = useMemo(nativeDropChanges, [client, thread.accountId, thread.chatId, thread.topicId]);
  const nativeRun = useRef<NativeDropOffer | null>(null);
  const [nativeProgress, setNativeProgress] = useState<{ source: "paste" | "drop"; position: number; total: number; cancelling: boolean } | null>(null);
  const progress = ownImport ?? nativeProgress;
  const importEpoch = useRef(0);
  const [observedImport, setObservedImport] = useState(-1);
  const scheduleEpoch = useRef(0);
  const [observedSchedule, setObservedSchedule] = useState(-1);
  const importRun = useRef<{ cancel(): void } | null>(null);
  const [importNotice, setImportNotice] = useState<NativeDropResult | null>(null);
  const [importRefusal, setImportRefusal] = useState<"count" | "size" | "name" | null>(null);
  useLayoutEffect(() => () => { importRun.current?.cancel(); }, [client, thread.accountId, thread.chatId, thread.topicId]);

  function observeFileChanges(change: CoreChange) {
    if (invalidatesFileScheduleReview(change, thread)) {
      // Revoke the open date review before coalesced reads can miss a disconnect and reconnect.
      ++scheduleEpoch.current;
      setObservedSchedule(-1);
      if (change.kind === "accountActivityReset" || change.kind === "chatInvalidated" || change.kind === "composerDraft") reads.reload();
    }
    if (change.kind === "account" && change.accountId === thread.accountId) nativeChanges.observe();
    if (change.kind === "reset" || change.kind === "storageUnavailable" || change.kind === "inventory"
      || change.kind === "accountActivityReset" && change.accountId === thread.accountId
      || (change.kind === "topics" || change.kind === "historyClear")
        && change.accountId === thread.accountId && change.chatId === thread.chatId) {
      ++importEpoch.current;
      setObservedImport(-1);
      importRun.current?.cancel();
      invalidateNativeDrop();
    }
  }
  async function read(active: () => boolean) {
    const epoch = importEpoch.current;
    const scheduleReadEpoch = scheduleEpoch.current;
    const [inv, next] = await Promise.all([client.inventory({}), client.listFileStages({ thread, requestKey: null, cursor: cursor.current })]);
    if (!isFileStagePage(next, thread, null)) throw { code: "unavailable" };
    const items = [...next.items];
    for (const intent of pendingFileStarts(client, thread)) {
      const recovered = await client.listFileStages({ thread, requestKey: intent.requestKey, cursor: null });
      if (!isFileStagePage(recovered, thread, intent.requestKey) || recovered.sessionId !== next.sessionId) throw { code: "unavailable" };
      for (const s of recovered.items) if (!items.some(item => item.stageId === s.stageId)) items.unshift(s);
    }
    if (active()) {
      const recoveredSelection = pendingFileStarts(client, thread).some(intent => items.some(s => s.requestKey === intent.requestKey && s.sessionId === intent.sessionId));
      const observedActions = items.filter(s => fileAction(client, s));
      learnFilePage(client, { ...next, items });
      if (recoveredSelection || observedActions.some(s => !fileAction(client, s))) setNotice(null);
      setInventory(inv); setPage({ ...next, items }); changed(n => n + 1);
      if (epoch === importEpoch.current) setObservedImport(epoch);
      if (scheduleReadEpoch === scheduleEpoch.current) setObservedSchedule(scheduleReadEpoch);
    }
  }
  const reads = useAccountReads(client, thread.accountId, read, observeFileChanges);
  const access = fileAccess(inventory, thread);
  const scheduleAvailable = !blocked && reads.subscribed && !reads.error && observedSchedule === scheduleEpoch.current;
  const scheduleReply = fileScheduleReply(replySource, thread, access.scheduleFileReply);
  const readScheduleReply = () => fileScheduleReply(readReplySource(), thread, access.scheduleFileReply);
  const scheduleReplyNotice = scheduleReply === undefined && (reply || replySource.replyMessageId !== null)
    ? reply && !access.scheduleFileReply ? "This account cannot schedule a file as a reply." : "Review the reply target again."
    : null;
  const starts = pendingFileStarts(client, thread);
  const pageKey = page ? JSON.stringify([page.sessionId, threadId(thread), cursor.current]) : "";
  const albumDraft = album?.pageKey === pageKey ? album : null;
  const albumStages = (albumDraft?.ids ?? []).flatMap(id => {
    const stage = page?.items.find(stage => stage.stageId === id && stage.state === "ready" && isAlbumStage(stage, access.albumPlugin, access.albumVideo));
    return stage ? [stage] : [];
  });
  const albumIds = albumStages.map(stage => stage.stageId);
  const albumAvailable = !!client.sendStagedAlbum && page !== null && (access.canChoose || access.canImport && importEnabled || nativeDropEnabled === true && !!client.nativeFileDrop)
    && access.canSend && access.albumMax !== null;
  const albumReply = albumDraft?.replyTo;
  const staleAlbumReply = !!albumReply && (!access.albumReply || !reply || !sameReply(albumReply, reply));
  const canSendAlbum = !blocked && albumAvailable && !reads.busy && reads.subscribed && chat.canPost !== false
    && albumIds.length >= 2 && albumIds.length <= (access.albumMax ?? 0) && validCaption(albumDraft?.caption ?? "")
    && (!albumDraft?.silent || access.silentAlbum) && !staleAlbumReply;
  const canScheduleAlbum = canSendAlbum && scheduleAvailable && access.scheduleAlbum && !albumDraft?.silent
    && albumStages.every(stage => !fileAction(client, stage) && stage.bytes !== null && BigInt(stage.bytes) <= BigInt(access.maxBytes ?? 0));
  const currentAlbumReview = albumReview && albumReview.client === client && albumReview.epoch === scheduleEpoch.current
    && albumReview.draft === albumDraft && albumAvailable && access.scheduleAlbum && !staleAlbumReply && chat.canPost !== false
    && (!albumReview.reply || albumReview.reply.preview === reply?.preview && albumReview.reply.previewLabel === reply.previewLabel)
    && albumReview.stages.length === albumStages.length && albumReview.stages.every((stage, index) => samePreparedFile(stage, albumStages[index]));
  useLayoutEffect(() => { if (albumReview && !currentAlbumReview) setAlbumReview(null); }, [albumReview, currentAlbumReview]);

  function closeAlbumReview() {
    setAlbumReview(null);
    requestAnimationFrame(() => { if (albumScheduleButton.current?.isConnected) albumScheduleButton.current.focus(); });
  }
  function editAlbum(change: Partial<Omit<AlbumDraft, "pageKey">>) {
    setAlbum({ pageKey, ids: albumIds, caption: albumDraft?.caption ?? "", silent: albumDraft?.silent ?? false,
      replyTo: albumReply ?? null, ...change });
  }
  function toggleAlbum(id: string) {
    editAlbum({ ids: albumIds.includes(id) ? albumIds.filter(item => item !== id) : [...albumIds, id] });
  }
  function sendAlbum(scheduleAt?: string) {
    const send = client.sendStagedAlbum;
    if (!page || !send || !canSendAlbum || sending.current) return;
    if (scheduleAt !== undefined && (!albumReview || !currentAlbumReview || !canScheduleAlbum
      || albumReview.epoch !== scheduleEpoch.current || !validSchedulePlan(scheduleAt))) return;
    const draft = scheduleAt === undefined ? albumDraft : albumReview?.draft;
    const stages = scheduleAt === undefined ? albumStages : albumReview?.stages ?? [];
    const input = { thread, sessionId: page.sessionId, stageIds: stages.map(stage => stage.stageId), caption: draft?.caption ?? "",
      ...(draft?.replyTo ? { replyTo: draft.replyTo } : {}) };
    sending.current = true;
    setNotice(null);
    setAlbumSchedule(null);
    setAlbumReview(null);
    const started = reads.run(async active => {
      try {
        if (scheduleAt === undefined) {
          const receipt = await send({ ...input, ...(draft?.silent ? { silent: true as const } : {}) });
          if (!validSentAlbumReceipt(receipt)) throw { outcomeUnknown: true };
          if (active()) setNotice("Album sent");
        } else {
          const receipt = await scheduleStagedAlbum(client, stages, { ...input, scheduleAt });
          if (active()) setAlbumSchedule({ confirmed: true, scheduleAt: receipt.scheduleAt, sessionId: input.sessionId, stageIds: input.stageIds });
        }
        if (active()) setAlbum(null);
      } catch (cause) {
        if (active()) {
          if (cause && typeof cause === "object" && "outcomeUnknown" in cause && cause.outcomeUnknown === true) {
            setAlbum(null);
            if (scheduleAt === undefined) setNotice("Could not confirm album delivery. Check the conversation before sending again.");
            else setAlbumSchedule({ confirmed: false, scheduleAt, sessionId: input.sessionId, stageIds: input.stageIds });
          } else setNotice(failureText(cause));
        }
      } finally {
        sending.current = false;
        if (active()) reads.reload();
      }
    });
    if (!started) sending.current = false;
  }
  const hasActive = page?.items.some(fileInProgress) ?? false;
  const unsettled = page?.items.some(s => s.state === "failed" && s.error?.reason === "storage" && s.error.outcomeUnknown) ?? false;
  const fileActive = !!progress || reads.busy || hasActive || unsettled || starts.length > 0
    || (page?.items.some(stage => stage.state === "ready" || stage.state === "admissionUnknown" || stage.state === "albumUnknown") ?? false);
  useLayoutEffect(() => { onActivity?.(fileActive); }, [fileActive, onActivity]);
  const recordingSession = reads.subscribed && !reads.error && observedImport === importEpoch.current
    && page && (blocked || page.remainingRequestKeys > 0) ? page.sessionId : null;
  useLayoutEffect(() => { onRecordingSession?.(recordingSession); }, [recordingSession, onRecordingSession]);
  const choose = !blocked && access.canChoose && access.canSend && chat.canPost !== false && page !== null && page.remainingRequestKeys > 0
    && starts.length === 0 && !hasActive && !unsettled && reads.subscribed && !reads.busy && !reads.error;
  const nativeReady = nativeDropEnabled && !!client.nativeFileDrop && access.canSend && chat.canPost !== false
    && reads.subscribed && observedImport === importEpoch.current;
  const nativeCurrent = useRef({ ready: nativeReady, sessionId: page?.sessionId });
  useLayoutEffect(() => { nativeCurrent.current = { ready: nativeReady, sessionId: page?.sessionId }; }, [nativeReady, page?.sessionId]);
  const invalidateNativeDrop = useNativeFileDrop({ desktop: client.nativeFileDrop, composer, pasteTarget, historyDropSurface, thread, epoch: observedImport,
    sessionId: nativeReady ? page?.sessionId ?? null : null, onOffer: receiveNative });

  function receiveNative(offer: NativeDropOffer) {
    if (!nativeReady || observedImport !== importEpoch.current || !page || page.sessionId !== offer.scope.sessionId
      || reads.busy || reads.error || starts.length || hasActive || unsettled || imports.snapshot() || nativeDropBusy(client)) return false;
    setOpen(true);
    setImportNotice(null);
    const refused = offer.dropIds.length > page.remainingRequestKeys;
    setImportRefusal(refused ? "count" : null);
    if (refused) return false;
    const epoch = importEpoch.current;
    return reads.run(async active => {
      nativeRun.current = offer;
      try {
        const result = await stageNativeBatch(client, offer, nativeChanges, () => active() && nativeCurrent.current.ready === true
          && nativeCurrent.current.sessionId === offer.scope.sessionId && epoch === importEpoch.current, position => {
          setNativeProgress({ source: offer.source, position, total: offer.dropIds.length, cancelling: false });
        });
        if (active()) setImportNotice(result);
      } finally {
        offer.done();
        if (nativeRun.current === offer) nativeRun.current = null;
        if (active()) { setNativeProgress(null); cursor.current = null; reads.reload(); }
      }
    });
  }
  function cancelImport() {
    if (nativeRun.current) {
      setNativeProgress(value => value && { ...value, cancelling: true });
      nativeRun.current.cancel();
    } else importRun.current?.cancel();
  }

  const importReady = importEnabled && access.canImport && access.canSend && fileImportAvailable(client) && chat.canPost !== false
    && reads.subscribed && observedImport === importEpoch.current;
  const currentImport = useRef({ ready: importReady, sessionId: page?.sessionId });
  useLayoutEffect(() => {
    currentImport.current = { ready: importReady, sessionId: page?.sessionId };
    if (!importReady || !page || ownImport && ownImport.sessionId !== page.sessionId) importRun.current?.cancel();
  }, [importReady, page?.sessionId, ownImport?.sessionId]);
  function canReceive() {
    return !blocked && importReady && observedImport === importEpoch.current && !imports.snapshot() && !nativeDropBusy(client) && !!page && page.remainingRequestKeys > 0
      && !reads.busy && !reads.error && starts.length === 0 && !hasActive && !unsettled;
  }
  function receive(files: ArrayLike<File>, source: FileImportSource) {
    if (!canReceive() || !page || !files.length) return false;
    setOpen(true);
    setImportNotice(null);
    const count = Math.min(maxFilesPerImport, page.remainingRequestKeys);
    const selected = files.length <= count ? Array.from(files) : [];
    const refusal = selected.length === 0 ? "count"
      : selected.some(file => !Number.isSafeInteger(file.size) || file.size < 1 || file.size > (access.maxBytes ?? 0)) ? "size"
      : selected.some(file => !validFileImportName(file.name)) ? "name" : null;
    setImportRefusal(refusal);
    if (refusal) return true;
    const session = { thread, sessionId: page.sessionId };
    const epoch = importEpoch.current;
    return reads.run(async active => {
      const transfer = imports.start(selected, source, session, () => active() && currentImport.current.ready
        && currentImport.current.sessionId === session.sessionId && epoch === importEpoch.current);
      if (!transfer) return;
      importRun.current = transfer;
      try {
        const result = await transfer.done;
        if (active()) setImportNotice(result);
      } finally {
        if (importRun.current === transfer) importRun.current = null;
        if (active()) { cursor.current = null; reads.reload(); }
      }
    });
  }
  useLayoutEffect(() => {
    if (!importInput) return;
    const input = { available: canReceive, receive };
    importInput.current = input;
    return () => { if (importInput.current === input) importInput.current = null; };
  });
  function begin() {
    if (!choose || !page) return;
    setNotice(null); setImportNotice(null); setImportRefusal(null); setOpen(true);
    reads.run(async active => {
      try { await selectFile(client, thread, page); }
      catch (cause) { if (active()) setNotice(failureText(cause)); }
      finally { if (active()) { cursor.current = null; changed(n => n + 1); reads.reload(); } }
    });
  }
  function mutate(stage: FileStage, kind: "send" | "cancel", intent?: FileSend, scheduled?: ReviewedFileSchedule) {
    if (blocked || kind === "send" && recordingStageKind(stage)) return;
    if (scheduled && (!scheduleAvailable || scheduled.epoch !== scheduleEpoch.current || !access.schedule || reads.busy
      || chat.canPost === false || !validSchedulePlan(scheduled.scheduleAt) || !sameReviewedReply(scheduled.reply, readScheduleReply()))) return;
    const request = { ...(intent ?? fileDraft(client, stage)), ...(scheduled ? { scheduleAt: scheduled.scheduleAt } : {}),
      ...(scheduled?.reply ? { replyTo: exactReplySelection(scheduled.reply) } : {}) };
    setNotice(null);
    reads.run(async active => {
      try {
        const next = await changeFile(client, stage, kind, request);
        if (active()) setPage(p => p && p.sessionId === next.sessionId ? { ...p, items: p.items.map(s => s.stageId === next.stageId ? next : s) } : p);
      } catch (cause) { if (active()) setNotice(failureText(cause)); }
      finally { if (active()) { changed(n => n + 1); reads.reload(); } }
    });
  }
  function move(next: string | null) { cursor.current = next; reads.reload(); }
  const visibleNotice = reads.error || notice;
  return <div className="composer-files" data-thread={threadId(thread)}>
    {actions && createPortal(<button type="button" disabled={!choose}
      onClick={() => { closeActions(); begin(); }}><FilePlus size={17} aria-hidden="true" />{t("Choose file")}</button>, actions)}
    <div className="composer-file-toolbar">
      <button type="button" className="composer-disclosure" aria-expanded={open} onClick={() => setOpen(!open)}>{t("Files")}{page?.items.length ? ` · ${formatNumber(page.items.length)}` : ""} {open ? "▴" : "▾"}</button>
    </div>
    {open && <div className="composer-file-panel" aria-label={t("Files for this conversation")}>
      <p className="composer-file-meta">{t("Choose a file, review it, then send. Each account can hold up to 16 temporary files. Copies with uncertain delivery are kept.")}</p>
      {!access.canChoose && !importEnabled && <p className="composer-status">{t("File selection is available in the desktop app.")}</p>}
      {(importEnabled && access.canImport || nativeReady) && <p className="composer-file-meta">
        {t(importEnabled && access.canImport ? "Paste or drop files into the message composer." : "Drop files into the message composer.")}
      </p>}
      {progress && <div className="composer-status composer-import-progress">
        <span role="status">{progress.cancelling ? t("Cancelling file import…") : t(progress.source === "paste" ? "Preparing pasted file {current} of {total}…"
          : "Preparing dropped file {current} of {total}…", { current: formatNumber(progress.position), total: formatNumber(progress.total) })}</span>
        <button type="button" disabled={progress.cancelling} onClick={cancelImport}>{t("Cancel file import")}</button>
      </div>}
      {importRefusal && <p className="composer-warning" role="status">{t(importRefusal === "count" ? "Too many files for one import."
        : importRefusal === "size" ? "An empty file or a file over the account limit cannot be imported." : "A file name cannot be used for import.")}</p>}
      {importNotice && <div className="composer-status" role="status">
        <p>{t(importNotice.status === "ready" ? "Files prepared. Review them before sending."
          : importNotice.status === "cancelled" ? "File import cancelled."
            : importNotice.status === "stopped" ? "Stopped preparing files. Check the prepared files." : importNotice.status === "unknown"
            ? "File import could not be confirmed. Check the prepared files before importing again." : "Could not import the file.")}</p>
        {importNotice.status !== "ready" && importNotice.completed > 0 && <p>{t("Previously prepared files are still available for review.")}</p>}
      </div>}
      {page && page.remainingRequestKeys === 0 && <p className="composer-status">{t("The selection limit for this app session was reached.")}</p>}
      {starts.map(intent => <div key={intent.requestKey} className="composer-warning" role="status">
        {intent.pending ? t("Waiting for the selection request…") : t("Selection could not be confirmed. Reload to find the original request; choosing again may open another dialog.")}
        {page && intent.sessionId !== page.sessionId && !intent.pending && <button type="button" onClick={() => { reviewOldFileIntent(client, intent, page.sessionId); changed(n => n + 1); }}>{t("Review complete; allow a new selection")}</button>}
      </div>)}
      {albumAvailable && albumIds.length > 0 && <div className="composer-file-review">
        <p className="composer-file-meta">{t("Photos and videos will be sent in the order you select them.")}</p>
        <label>{t("Album caption")}<textarea rows={2} value={albumDraft?.caption ?? ""} disabled={reads.busy}
          onChange={event => editAlbum({ caption: event.target.value })} /></label>
        {(access.silentAlbum || albumDraft?.silent) && <label><input type="checkbox" checked={albumDraft?.silent === true}
          disabled={reads.busy} onChange={event => editAlbum({ silent: event.target.checked })} /> {t("Send without sound")}</label>}
        {(access.albumReply && reply || albumReply) && <label><input type="checkbox" checked={!!albumReply}
          disabled={reads.busy} onChange={event => editAlbum({ replyTo: event.target.checked && reply
            ? exactReplySelection(reply) : null })} />
          {t("Use selected reply")}</label>}
        {staleAlbumReply && <span role="status">{t("Review the reply target again.")}</span>}
        {!validCaption(albumDraft?.caption ?? "") && <span role="status">{t("Caption is too long (up to 1,024 characters).")}</span>}
        <button type="button" disabled={!canSendAlbum} onClick={() => sendAlbum()}>{t("Send album")}</button>
        {access.scheduleAlbum && <button type="button" ref={albumScheduleButton} disabled={!canScheduleAlbum} onClick={event => {
          if (event.nativeEvent.isTrusted && canScheduleAlbum && albumDraft && observedSchedule === scheduleEpoch.current) {
            setAlbumReview({ client, epoch: scheduleEpoch.current, draft: albumDraft, stages: albumStages, reply: albumReply && reply ? reply : null });
          }
        }}>{t("Schedule album")}</button>}
      </div>}
      {albumReview && currentAlbumReview && <ScheduleSendDialog label={t("Schedule album")} title={chat.title ?? ""}
        enabled={canScheduleAlbum} close={closeAlbumReview} confirm={sendAlbum}>
        {albumReview.reply && <ScheduledReplyPreview reply={albumReview.reply} />}
        <div className="scheduled-confirmation">
          <ol>{albumReview.stages.map(stage => <li key={stage.stageId} dir="auto">{stage.name ?? t("Selected file")}</li>)}</ol>
          {albumReview.draft.caption && <p dir="auto">{albumReview.draft.caption}</p>}
        </div>
      </ScheduleSendDialog>}
      {albumSchedule && <p className={albumSchedule.confirmed ? "composer-status" : "composer-warning"} role="status">
        {t(albumSchedule.confirmed ? "Album scheduled" : albumScheduleUnknown)}{" · "}<PlannedSendTime scheduleAt={albumSchedule.scheduleAt} />
      </p>}
      <ul className="composer-file-list">{page?.items.map(stage => <StageRow key={JSON.stringify([stage.sessionId, stage.stageId])}
        client={client} stage={stage} access={access} restricted={chat.canPost === false} busy={blocked || reads.busy || !reads.subscribed} mutate={mutate}
        schedule={{ available: scheduleAvailable, epoch: scheduleEpoch.current, title: chat.title ?? "", reply: scheduleReply,
          replyNotice: scheduleReplyNotice, readReply: readScheduleReply }}
        albumSchedule={albumSchedule?.sessionId === stage.sessionId && albumSchedule.stageIds.includes(stage.stageId) ? albumSchedule : undefined}
        album={albumAvailable && isAlbumStage(stage, access.albumPlugin, access.albumVideo) ? {
          checked: albumIds.includes(stage.stageId), full: albumIds.length >= (access.albumMax ?? 0), toggle: () => toggleAlbum(stage.stageId),
        } : undefined} />)}</ul>
      {page?.items.length === 0 && !starts.length && !progress && <p className="composer-status">{t("No prepared files for this conversation.")}</p>}
      <div className="composer-file-toolbar">
        <button type="button" disabled={reads.busy} onClick={reads.reload}>{t("Reload file status")}</button>
        {cursor.current !== null && <button type="button" disabled={reads.busy} onClick={() => move(null)}>{t("Newest files")}</button>}
        {page?.nextCursor && <button type="button" disabled={reads.busy} onClick={() => move(page.nextCursor)}>{t("Older files")}</button>}
      </div>
      {visibleNotice && <p className="composer-status" role="status">{renderNotice(visibleNotice)}</p>}
    </div>}
  </div>;
}
