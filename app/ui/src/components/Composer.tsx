import { BellOff, CalendarClock, ChevronDown, Film, LoaderCircle, Paperclip, Reply, Send, X } from "lucide-react";
import { useLocale } from "../i18n";
import { useCallback, useEffect, useId, useImperativeHandle, useLayoutEffect, useRef, useState, useSyncExternalStore, type Ref, type RefObject } from "react";
import { createPortal } from "react-dom";
import type { AccountSummary,ChatSummary, ComposerProps, CoreChange, CoreClient, OutboxItem,PluginSummary } from "../core";
import { maxVideoNoteBytes, maxVoiceBytes } from "../core/fileImport";
import { isScheduledFileOutboxItem, scheduledOutboxStatus, scheduledTime } from "../core/textSchedule";
import { captureScheduledDraft, changeOutbox, checkAcceptance, currentScheduledDraft, draftFor, editDraftEntities, sendDraft, sendScheduledDraft,
  supportedDraftFormatting, supportsOutboxRetry, toggleDraftFormatting, type DraftFormatting, type ScheduledDraft } from "./composer/drafts";
import { PlannedSendTime, ScheduleTextDialog } from "./composer/ScheduleTextDialog";
import { ScheduledMessagesPanel } from "./thread/ScheduledMessagesPanel";
import { RichText } from "./thread/RichText";
import { useSendWithCtrlEnter } from "../preferences/PreferencesProvider";
import { MessagePreview } from "../preferences/MessagePreview";
import { threadId } from "./thread/shared";
import { notifyLocalHistory } from "./thread/historySignal";
import { useAccountReads } from "./thread/useAccountReads";
import { fileSendMaxBytes, uploadNotice } from "./composer/fileIngress";
import { maxFilesPerImport, type FileImportInput } from "./composer/fileImport";
import { FileComposer } from "./composer/FileComposer";
import { RecordingComposer } from "./composer/RecordingComposer";
import { SavedGifsPanel, savedGifsAvailable } from "./accounts/SavedGifsPanel";
import { StickerComposer } from "./composer/StickerComposer";
import { PollComposer } from "./composer/PollComposer";
import { useComposerSuggestions } from "./composer/ComposerSuggestions";
import { supportsLinkedMentions, supportsMentionSuggestions } from "./composer/suggestions";
import "./composer.css";

const stateLabel: Record<OutboxItem["state"], string> = {
  queued: "Queued", sending: "Sending", sent: "Sent", failed: "Failed", cancelled: "Cancelled",
};
function offeredFiles(data: DataTransfer): ArrayLike<File> {
  if (data.files.length) return data.files;
  const files: File[] = [];
  for (const item of data.items) {
    if (item.kind !== "file") continue;
    const file = item.getAsFile();
    if (file) files.push(file);
    if (files.length > maxFilesPerImport) break;
  }
  return files;
}

function SelectedComposer({ client, chat, account, plugin, silentText, importFile, voiceUpload, videoNoteUpload, scheduleText, historyDropSurface, focusFromNotification, dismissEscape }: {
  client: CoreClient; chat: ChatSummary; account?: AccountSummary | null; plugin?: PluginSummary | null;
  silentText?: boolean; importFile?: boolean; voiceUpload?: boolean; videoNoteUpload?: boolean; scheduleText?: boolean;
  historyDropSurface?: RefObject<HTMLDivElement | null>;
  focusFromNotification?: () => void;
  dismissEscape?: Ref<() => boolean>;
}) {
  const { t, renderNotice, locale, formatNumber } = useLocale();
  const { thread } = chat;
  const sendWithCtrlEnter = useSendWithCtrlEnter();
  const entry = draftFor(client, thread);
  const draft = useSyncExternalStore(entry.subscribe, entry.snapshot);
  const [actions, setActions] = useState<"attach" | "send" | null>(null);
  const [attachmentActions, setAttachmentActions] = useState<HTMLDivElement | null>(null);
  const sendActions = useRef<HTMLDivElement>(null);
  const attachButton = useRef<HTMLButtonElement>(null);
  const sendOptions = useRef<HTMLButtonElement>(null);
  const attachmentId = useId();
  const sendActionsId = useId();
  const dismissActions = useCallback(() => {
    setActions(null);
    (actions === "attach" ? attachButton : sendOptions).current?.focus({ preventScroll: true });
  }, [actions]);
  const closeAttachmentActions = useCallback(() => {
    setActions(null);
    attachButton.current?.focus({ preventScroll: true });
  }, []);
  useLayoutEffect(() => {
    if (!actions) return;
    const popup = actions === "attach" ? attachmentActions : sendActions.current;
    if (!popup?.parentElement) return;
    const control = popup.parentElement;
    (popup.querySelector<HTMLButtonElement>("button:enabled") ?? popup).focus({ preventScroll: true });
    function outside(event: PointerEvent) {
      if (event.target instanceof Node && !control.contains(event.target)) setActions(null);
    }
    window.addEventListener("pointerdown", outside);
    return () => window.removeEventListener("pointerdown", outside);
  }, [actions, attachmentActions]);
  useImperativeHandle(dismissEscape, () => () => {
    const current = entry.snapshot();
    if (current.replyMessageId === null && !current.reply) return false;
    if (!current.reply || !current.pending && current.uncertain === null) entry.update({ reply: null });
    return true;
  }, [entry]);

  const [items, setItems] = useState<OutboxItem[]>([]);
  const [open, setOpen] = useState(false);
  const [gifsOpen, setGifsOpen] = useState(false);
  const [fileActive, setFileActive] = useState(false);
  const [stickerActive, setStickerActive] = useState(false);
  const [pollActive, setPollActive] = useState(false);
  const [recordingBusy, setRecordingBusy] = useState(false);
  const [recordingSession, setRecordingSession] = useState<string | null>(null);
  const [scheduleReview, setScheduleReview] = useState<{ draft: ScheduledDraft; epoch: number } | null>(null);
  const [scheduleQueueOpen, setScheduleQueueOpen] = useState(false);
  const scheduleEpoch = useRef(0);
  const outboxGeneration = useRef(0);
  const [observedOutbox, setObservedOutbox] = useState(-1);
  const [confirmItem, setConfirmItem] = useState<string | null>(null);
  const textarea = useRef<HTMLTextAreaElement>(null);
  const composer = useRef<HTMLElement>(null);
  const fileImportInput = useRef<FileImportInput | null>(null);
  const cancelRecording = useRef<(() => void) | null>(null);
  const connectedFiles = account?.accountId === thread.accountId && account.enabled
    && account.phase === "running" && account.state === "connected" && !account.reconnecting
    && plugin?.pluginId === account.pluginId && plugin.phase === "running";
  const importEnabled = importFile === true && connectedFiles;
  const canSyncDraft = !!(account?.enabled && account.phase === "running" && account.state === "connected"
    && plugin?.pluginId === "telegram" && plugin.capabilities?.["drafts.sync"] === true);
  useEffect(() => {
    if (!client.getComposerDraft || !client.saveComposerDraft) return;
    let active = true;
    let unsubscribe: (() => void) | null = null;
    void client.subscribe(change => {
      if (active && (change.kind === "reset" || change.kind === "composerDraft" && threadId(change) === threadId(thread))) {
        void entry.refresh();
      }
    }).then(stop => { if (active) { unsubscribe = stop; void entry.refresh(); } else stop(); },
      () => { if (active) void entry.refresh(); });
    return () => { active = false; unsubscribe?.(); };
  }, [client, entry, thread.accountId, thread.chatId, thread.topicId]);
  // The pending per-thread debounce remains valid after navigation away. A
  // recreated Core or account run is still checked by the native admission.
  useEffect(() => { entry.configureSync(canSyncDraft); }, [entry, canSyncDraft]);
  const supportsSilent = silentText === true && account?.accountId === thread.accountId
    && plugin?.pluginId === account.pluginId && plugin.capabilities?.["send.silent"] === true;
  function observeOutbox(change: CoreChange) {
    if (change.kind === "reset" || change.kind === "storageUnavailable" || change.kind === "inventory"
      || (change.kind === "account" || change.kind === "accountActivityReset") && change.accountId === thread.accountId
      || (change.kind === "topics" || change.kind === "historyClear")
        && change.accountId === thread.accountId && change.chatId === thread.chatId) {
      ++outboxGeneration.current;
      setObservedOutbox(-1);
    }
    const sameAccount = "accountId" in change && change.accountId === thread.accountId;
    const sameChat = sameAccount && "chatId" in change && change.chatId === thread.chatId;
    if (change.kind === "reset" || change.kind === "storageUnavailable" || change.kind === "inventory"
      || change.kind === "accountActivityReset" && sameAccount || change.kind === "historyClear" && sameChat) {
      suggestions.reset();
    } else if (change.kind === "account" && sameAccount || (change.kind === "topics" || change.kind === "chatInvalidated") && sameChat) {
      suggestions.resetMembers();
    }
    if (change.kind === "reset" || change.kind === "storageUnavailable" || change.kind === "inventory"
      || change.kind === "appLockChanged" || change.kind === "accountVoiceCaptureReset" && sameAccount
      || (change.kind === "historyClear" || change.kind === "topics" && thread.topicId !== null) && sameChat) {
      cancelRecording.current?.();
      ++scheduleEpoch.current;
      setScheduleReview(null);
      setScheduleQueueOpen(false);
    }
  }
  const outbox = useAccountReads(client, thread.accountId, async active => {
    const generation = outboxGeneration.current;
    const phase = entry.snapshot().outboxPhase;
    const next = await client.listOutbox({ thread });
    if (phase === "reconcile") {
      await client.history({ thread, window: { kind: "latest" }, limit: 50 });
      notifyLocalHistory(client, thread);
    }
    if (active()) {
      setItems(next);
      if (generation === outboxGeneration.current) setObservedOutbox(generation);
      if ((phase === "reconcile" || phase === "reload") && entry.snapshot().outboxPhase === phase) {
        entry.update({ outboxPhase: null });
      }
    }
  }, observeOutbox);

  useLayoutEffect(() => {
    const el = textarea.current;
    if (el) { el.style.height = "auto"; el.style.height = el.scrollHeight + "px"; }
  }, [draft.text]);

  // Also reconcile the visible composer if the user returned to this thread
  // while a previous mount was waiting for an ambiguous send reply.
  useEffect(() => {
    if (draft.uncertain === "review") { setOpen(true); outbox.reload(); }
  }, [draft.uncertain, outbox.reload]);
  useEffect(() => {
    if (draft.outboxPhase === "reload" || draft.outboxPhase === "reconcile") outbox.reload();
  }, [draft.outboxPhase, outbox.reload]);
  const recover = () => checkAcceptance(entry, client, thread);

  const restricted = chat.canPost === false;
  const hasGifSend = account && plugin && plugin.capabilities?.["gifs.send"] === true
    && typeof client.listThreadGifs === "function" && typeof client.sendGif === "function";
  const canSendGif = !!(hasGifSend && !restricted && !recordingBusy && savedGifsAvailable(account, plugin));
  const outboxLocked = outbox.busy || !!outbox.error || draft.outboxPhase !== null;
  const scheduleUnknown = draft.scheduleStatus?.phase === "unknown";
  const canSend = !restricted && !recordingBusy && !scheduleUnknown && draft.outboxPhase !== "reconcile" && outbox.subscribed && !draft.pending && !!draft.text.trim()
    && (draft.replyMessageId === null || draft.reply !== null);
  const supportedStyles = supportedDraftFormatting(plugin?.capabilities?.["send.entities"]);
  const canEdit = !restricted && !recordingBusy && !draft.pending && !scheduleUnknown && draft.uncertain === null && draft.storage !== "loading";
  useLayoutEffect(() => {
    const editor = textarea.current;
    if (!focusFromNotification || !canEdit || !editor || !editor.getClientRects().length
      || editor.ownerDocument.querySelector("dialog[open]")) return;
    editor.focus({ preventScroll: true });
    if (editor.ownerDocument.activeElement === editor) focusFromNotification();
  }, [canEdit, focusFromNotification]);
  const dragOverFiles = useCallback((event: DragEvent) => {
    const data = event.dataTransfer;
    if (!event.isTrusted || !data || event.defaultPrevented) return;
    if (!data.types.includes("Files") && !(client.nativeFileDrop && data.types.includes("text/uri-list"))) return;
    event.preventDefault();
    data.dropEffect = canEdit && (client.nativeFileDrop ? connectedFiles : fileImportInput.current?.available())
      ? "copy" : "none";
  }, [canEdit, client.nativeFileDrop, connectedFiles]);
  const dropFiles = useCallback((event: DragEvent) => {
    const data = event.dataTransfer;
    if (!event.isTrusted || !data || event.defaultPrevented) return;
    if (client.nativeFileDrop) {
      // Desktop attachment bytes enter through the original native drop notice.
      if (data.types.some(type => type === "Files" || type === "text/uri-list")) event.preventDefault();
      return;
    }
    const files = offeredFiles(data);
    if (!files.length && !data.types.includes("Files")) return;
    event.preventDefault();
    if (canEdit && files.length && fileImportInput.current?.receive(files, "drop")) textarea.current?.focus({ preventScroll: true });
  }, [canEdit, client.nativeFileDrop]);
  useLayoutEffect(() => {
    const history = historyDropSurface?.current;
    if (!history) return;
    history.addEventListener("dragover", dragOverFiles);
    history.addEventListener("drop", dropFiles);
    return () => {
      history.removeEventListener("dragover", dragOverFiles);
      history.removeEventListener("drop", dropFiles);
    };
  }, [historyDropSurface, dragOverFiles, dropFiles]);
  const recordingLimit = fileSendMaxBytes(plugin?.capabilities?.["send.file"]);
  const canLoadRecording = !restricted && connectedFiles && recordingLimit !== null && plugin.negotiatedApi?.major === 1;
  const voiceEnabled = voiceUpload === true && canLoadRecording && plugin.capabilities?.["send.voice"] === true;
  const videoNoteEnabled = videoNoteUpload === true && canLoadRecording && plugin.capabilities?.["send.video_note"] === true;
  const recordingEnabled = voiceEnabled || videoNoteEnabled;
  const hasSchedule = scheduleText === true && plugin?.pluginId === account?.pluginId && plugin?.capabilities?.["send.schedule"] === true;
  const scheduleScope = plugin?.pluginId !== "max" || thread.topicId === null && draft.entities.length === 0;
  const scheduleAvailable = hasSchedule && connectedFiles && !restricted && scheduleScope;
  const canReadScheduled = connectedFiles && (plugin.capabilities?.scheduled === true || typeof plugin.capabilities?.scheduled === "object"
    && plugin.capabilities.scheduled !== null && !Array.isArray(plugin.capabilities.scheduled));
  const watchAttachmentActivity = supportsSilent || recordingEnabled || hasSchedule;
  const canRecord = canEdit && !outboxLocked && outbox.subscribed && observedOutbox >= 0
    && (draft.replyMessageId === null || draft.reply !== null) && !fileActive && !stickerActive && !pollActive && !gifsOpen;
  const otherMediaChat = recordingBusy ? { ...chat, canPost: false } : chat;
  const suggestions = useComposerSuggestions({
    client, thread, draft, latestDraft: entry.snapshot, textarea, editable: canEdit,
    allowMentions: outbox.subscribed && supportsMentionSuggestions(client, chat, account, plugin),
    allowLinkedMentions: supportsLinkedMentions(plugin),
    edit: value => entry.update({ ...value, error: null }),
  });
  const canSendSilently = supportsSilent && account.enabled && account.phase === "running" && account.state === "connected"
    && !account.reconnecting && plugin.phase === "running" && canSend && canEdit && !outboxLocked && observedOutbox >= 0
    && !fileActive && !stickerActive && !pollActive && !gifsOpen;
  const canSchedule = scheduleAvailable && canSend && canEdit && !outboxLocked && observedOutbox >= 0
    && !fileActive && !stickerActive && !pollActive && !gifsOpen;
  useLayoutEffect(() => {
    if (scheduleReview && (!scheduleAvailable || !currentScheduledDraft(entry, scheduleReview.draft))) setScheduleReview(null);
  }, [scheduleAvailable, scheduleReview, entry, draft]);
  useLayoutEffect(() => { if (!canReadScheduled) setScheduleQueueOpen(false); }, [canReadScheduled]);
  function closeSchedule() {
    setScheduleReview(null);
    requestAnimationFrame(() => { if (sendOptions.current?.isConnected) sendOptions.current.focus({ preventScroll: true }); });
  }
  function confirmSchedule(time: string) {
    if (!canSchedule || !scheduleReview || scheduleReview.epoch !== scheduleEpoch.current
      || observedOutbox !== outboxGeneration.current) return;
    setScheduleReview(null);
    void sendScheduledDraft(entry, client, thread, scheduleReview.draft, time);
  }
  function format(type: DraftFormatting) {
    const el = textarea.current;
    if (!el || !canEdit) return;
    const entities = toggleDraftFormatting(draft.text, draft.entities, type, el.selectionStart, el.selectionEnd);
    if (!entities) return;
    if (entities !== draft.entities) entry.update({ entities, error: null });
    el.focus();
  }
  function send(duplicateConfirmed = false) {
    if (canSend) void sendDraft(entry, client, thread, recover, duplicateConfirmed);
  }
  function sendSilently() {
    if (canSendSilently && observedOutbox === outboxGeneration.current) void sendDraft(entry, client, thread, recover, false, "silent");
  }

  function updateOutbox(item: OutboxItem, action: "cancel" | "retry", confirmed = false) {
    if (action === "retry" && (restricted || !supportsOutboxRetry(item))) return;
    if (action === "retry" && item.outcomeUnknown && !confirmed) {
      setConfirmItem(item.id);
      return;
    }
    outbox.run(async () => {
      setConfirmItem(null);
      await changeOutbox(entry, client, item, action, confirmed);
    });
  }

  const hasSendOptions = supportsSilent || hasSchedule;
  // Keep attachment controls in the toolbar while their reviews and receipts stay mounted above it.
  const attachmentSlot = (name: "file" | "sticker" | "gif" | "poll") => attachmentActions?.querySelector<HTMLDivElement>(`[data-attachment-action="${name}"]`) ?? null;
  const gifSlot = attachmentSlot("gif");
  function dismissActionsOnEscape(event: React.KeyboardEvent) {
    if (actions && event.key === "Escape" && !event.defaultPrevented) {
      event.preventDefault();
      dismissActions();
    }
  }

  const attention = items.filter(item => item.state === "failed" || item.state === "queued" || item.state === "sending").length;
  return <section ref={composer} className="thread-composer" aria-label={t("Message composer")}
    onKeyDown={dismissActionsOnEscape}
    onBlur={event => {
      const control = actions === "attach" ? attachButton.current : sendOptions.current;
      if (actions && event.relatedTarget && !control?.parentElement?.contains(event.relatedTarget)) setActions(null);
    }}
    onDragOver={event => dragOverFiles(event.nativeEvent)} onDrop={event => dropFiles(event.nativeEvent)}>
    <div className="composer-auxiliary" role="region" tabIndex={0} aria-label={t("Composer details")}>
    <StickerComposer client={client} chat={otherMediaChat} account={account} plugin={plugin} reply={draft.reply}
      actions={attachmentSlot("sticker")} closeActions={closeAttachmentActions} onActivity={watchAttachmentActivity ? setStickerActive : undefined}/>
    <PollComposer client={client} chat={otherMediaChat} account={account} plugin={plugin}
      actions={attachmentSlot("poll")} closeActions={closeAttachmentActions} onActivity={watchAttachmentActivity ? setPollActive : undefined}/>
    {gifSlot && hasGifSend && createPortal(
      <button type="button" disabled={!canSendGif} onClick={() => { closeAttachmentActions(); setGifsOpen(true); }}><Film size={17} aria-hidden="true" />{t("GIFs")}</button>,
      gifSlot)}
    {gifsOpen && account && plugin && <SavedGifsPanel client={client} account={account} available={canSendGif}
      close={() => setGifsOpen(false)} searchEnabled={plugin.capabilities?.["gifs.search"] === true}
      target={{thread, title:chat.title || t("Conversation")}}/>}
    {(items.length > 0 || outbox.error || open) && <div className="composer-outbox">
      <button type="button" className="composer-disclosure" aria-expanded={open} onClick={() => setOpen(!open)}>
        {t("Outbox")}{attention ? " · " + t("{count} pending or failed", { count: formatNumber(attention) }) : " · " + formatNumber(items.length)} {open ? "▴" : "▾"}
      </button>
      {open && <ul className="composer-outbox-list" aria-label={t("Message outbox")}>
        {items.map(item => {
          const schedule = scheduledOutboxStatus(item, thread);
          return <li key={JSON.stringify([threadId(item.thread), item.id])}>
            <div className="composer-outbox-row">
              <span className="composer-item-label">{item.kind === "sendFile" ? t("File · ") : ""}
                {schedule === "unconfirmed" ? t("Admission unconfirmed")
                  : schedule === "confirmed" ? t("Scheduled for delivery")
                  : item.retryAllowed === false && item.outcomeUnknown ? t("Outcome unknown")
                  : renderNotice(stateLabel[item.state])} <small title={item.id}>{item.id}</small>
                {thread.topicId === null && item.thread.topicId !== null && <small>{t("Topic {id}", { id: item.thread.topicId })}</small>}
              </span>
              {(item.state === "queued" || item.state === "sending") && !isScheduledFileOutboxItem(item) &&
                <button type="button" disabled={outboxLocked} onClick={() => updateOutbox(item, "cancel")}>{t("Cancel")}</button>}
              {supportsOutboxRetry(item) && item.state === "failed" && confirmItem !== item.id &&
                <button type="button" disabled={outboxLocked || restricted} onClick={() => updateOutbox(item, "retry")}>{t("Retry")}</button>}
            </div>
            {scheduledTime(item.scheduleAt) && <div className="composer-file-meta">{t("Scheduled for")} <PlannedSendTime scheduleAt={item.scheduleAt} /></div>}
            {schedule === "unconfirmed" && <div className="composer-warning">{t("Scheduling could not be confirmed for this outbox item.")}</div>}
            {uploadNotice(item, locale) && <div className="composer-file-meta">{uploadNotice(item, locale)}</div>}
            {item.kind === "sendFile" && item.outcomeUnknown && <div className="composer-warning">{t("Delivery could not be confirmed. Sending this file again could duplicate it.")}</div>}
            {supportsOutboxRetry(item) && item.state === "failed" && confirmItem === item.id && <div className="composer-warning">{t("This message may already have been delivered. Retrying could send a duplicate.")}<div><button type="button" disabled={outboxLocked || restricted} onClick={() => updateOutbox(item, "retry", true)}>{t("Retry anyway")}</button>
                <button type="button" onClick={() => setConfirmItem(null)}>{t("Keep failed")}</button></div>
            </div>}
          </li>;
        })}
        {!items.length && <li>{t("No messages in the outbox.")}</li>}
      </ul>}
    </div>}
    {(outbox.error || draft.outboxNotice) && <div className="composer-status" role="status">
      {renderNotice(outbox.error || draft.outboxNotice || "")} <button type="button" disabled={outbox.busy} onClick={outbox.reload}>{t("Reload outbox")}</button>
    </div>}
    {draft.scheduleStatus && <div className={scheduleUnknown ? "composer-warning" : "composer-status"} role="status">
      <span>{t(draft.scheduleStatus.phase === "pending" ? "Submitting scheduled message…"
        : draft.scheduleStatus.phase === "accepted" ? "Message accepted for scheduling."
        : "The schedule request could not be confirmed. Your draft was kept.")}</span>
      {" "}<PlannedSendTime scheduleAt={draft.scheduleStatus.scheduleAt} />
      {draft.scheduleStatus.phase !== "pending" && <div className="composer-file-toolbar">
        <button type="button" onClick={() => { setOpen(true); outbox.reload(); }}>{t("Check outbox")}</button>
        {canReadScheduled && <button type="button" onClick={() => setScheduleQueueOpen(true)}>{t("Open scheduled messages")}</button>}
        {scheduleUnknown && <button type="button" onClick={() => entry.update({ scheduleStatus: null, text: "", entities: [], reply: null })}>
          {t("Discard draft")}
        </button>}
      </div>}
    </div>}
    {draft.uncertain && <div className="composer-warning" role="status">
      <span>{draft.uncertainSilent ? t("The silent send may have been accepted. Check the conversation and outbox.")
        : t("Your send may have been accepted. Sending again could deliver a duplicate.")}</span>
      {draft.uncertain === "checking" && <span> {t("Checking history and outbox…")}</span>}
      {draft.uncertain === "unverified" && <button type="button" onClick={() => void recover()}>{t("Check history and outbox")}</button>}
      {draft.uncertain === "review" && <div>
        {!draft.uncertainSilent && <button type="button" disabled={!canSend || outbox.busy || !!outbox.error} onClick={() => send(true)}>{t("Send again anyway")}</button>}
        <button type="button" onClick={() => entry.update({ uncertain: null, error: null, text: "", entities: [], reply: null })}>{t("Discard draft")}</button>
      </div>}
    </div>}
    {draft.error && <div className="composer-status" role="alert">{renderNotice(draft.error)}</div>}
    {draft.storage === "loading" && <div className="composer-status" role="status">{t("Loading saved draft…")}</div>}
    {(draft.storage === "failed" || draft.storage === "conflict") && <div className="composer-warning" role="status">
      {draft.storage === "conflict" ? t("The saved draft changed while you were editing.") : t("The draft could not be saved or loaded.")}
      <button type="button" onClick={() => entry.retryStorage()}>
        {draft.storage === "conflict" ? t("Keep my draft") : t("Retry")}
      </button>
    </div>}
    {draft.syncError && draft.storage === null && <div className="composer-status" role="status">
      {t("Draft saved on this device. Telegram sync could not be confirmed.")}
      {canSyncDraft && <button type="button" onClick={() => entry.retrySync()}>{t("Sync draft")}</button>}
    </div>}
    {restricted && <div className="composer-status">{t("This conversation is read-only.")}</div>}
    <FileComposer client={client} chat={chat} readReplySource={entry.fileScheduleReplySource} importEnabled={importEnabled} importInput={fileImportInput}
      nativeDropEnabled={connectedFiles && canEdit} composer={composer} pasteTarget={textarea} historyDropSurface={historyDropSurface}
      onActivity={watchAttachmentActivity ? setFileActive : undefined}
      blocked={recordingBusy} actions={attachmentSlot("file")} closeActions={closeAttachmentActions}
      onRecordingSession={recordingEnabled ? setRecordingSession : undefined} />
    {draft.reply && <div className="composer-reply" aria-label={t("Selected reply")} aria-busy={draft.pending}>
      <Reply size={32} strokeWidth={1.5} aria-hidden="true" />
      <div><strong>{t("Reply to message")}</strong><div dir="auto"><MessagePreview>
        {draft.reply.previewLabel ? renderNotice(draft.reply.previewLabel) : draft.reply.preview}
      </MessagePreview></div></div>
      <button type="button" aria-label={t("Remove reply")} title={t("Remove reply")}
        disabled={draft.pending || draft.uncertain !== null} onClick={() => entry.update({ reply: null })}><X size={16} aria-hidden="true" /></button>
    </div>}
    {draft.replyMessageId !== null && !draft.reply && <div className="composer-warning" role="status">
      {t("The reply target is missing from this conversation.")}
      <button type="button" onClick={() => entry.update({ reply: null })}>{t("Remove reply")}</button>
    </div>}
    {supportedStyles.length > 0 && <details className="composer-formatting">
      <summary>{t("Formatting")}</summary>
      <div className="composer-file-toolbar" aria-label={t("Formatting")}>
        {supportedStyles.map(([style, label]) => <button key={style} type="button" disabled={!canEdit}
          onMouseDown={event => event.preventDefault()} onClick={() => format(style)}>{t(label)}</button>)}
      </div>
      {draft.entities.length > 0 && <div className="composer-format-preview" dir="auto">
        <RichText text={draft.text} entities={draft.entities} />
      </div>}
    </details>}
    </div>
    {suggestions.popup}
    <div className="composer-inputs">
    <RecordingComposer client={client} thread={thread} entry={entry} canStart={canRecord} sessionId={recordingSession}
      limits={{ voice: voiceEnabled ? Math.min(recordingLimit, maxVoiceBytes) : null,
        video_note: videoNoteEnabled ? Math.min(recordingLimit, maxVideoNoteBytes) : null }}
      cancelRef={cancelRecording} onActivity={setRecordingBusy} onAccepted={() => { setOpen(true); outbox.reload(); }} />
    <form className="composer-form" onSubmit={event => { event.preventDefault(); setActions(null); send(); }}>
      <div className="composer-control">
        <button type="button" ref={attachButton} className="composer-control-button" aria-label={t("Attach")}
          aria-controls={attachmentId} aria-expanded={actions === "attach"} title={t("Attach")}
          onClick={() => setActions(actions === "attach" ? null : "attach")}><Paperclip size={21} aria-hidden="true" /></button>
        <div id={attachmentId} ref={setAttachmentActions} className="composer-actions" role="group"
          aria-label={t("Attach")} tabIndex={-1} hidden={actions !== "attach"}>
          <div data-attachment-action="file" />
          <div data-attachment-action="sticker" />
          <div data-attachment-action="gif" />
          <div data-attachment-action="poll" />
        </div>
      </div>
      <textarea ref={textarea} rows={1} aria-label={t("Message")} placeholder={restricted ? t("Read-only conversation") : t("Write a message…")}
        disabled={restricted} readOnly={!canEdit}
        value={draft.text} {...suggestions.accessibility} onChange={event => {
          const text = event.currentTarget.value;
          if ([...text].length <= 4096) {
            entry.update({ text, entities: editDraftEntities(draft.text, text, draft.entities), error: null });
            suggestions.input(event.currentTarget);
          }
        }}
        onPaste={event => {
          if (!event.nativeEvent.isTrusted || !canEdit || !fileImportInput.current?.available()) return;
          const files = offeredFiles(event.clipboardData);
          if (files.length && fileImportInput.current.receive(files, "paste")) event.preventDefault();
        }}
        onSelect={event => suggestions.selection(event.currentTarget)} onBlur={suggestions.blur}
        onCompositionStart={event => suggestions.compositionStart(event.currentTarget)}
        onCompositionEnd={event => suggestions.compositionEnd(event.currentTarget)}
        onKeyDown={event => {
          if (suggestions.isComposing(event) || suggestions.keydown(event)) return;
          if ((event.ctrlKey || event.metaKey) && !event.altKey) {
            const style = supportedStyles.find(([, , key, shift]) => key === event.key.toLowerCase() && shift === event.shiftKey);
            if (style) { event.preventDefault(); if (!event.repeat) format(style[0]); return; }
          }
          if (event.key !== "Enter" || event.shiftKey) return;
          if (sendWithCtrlEnter && !event.ctrlKey) return;
          event.preventDefault();
          if (!event.repeat) send();
        }} />
      <div className="composer-control composer-send-control"
        onContextMenu={event => {
          if (!hasSendOptions || !(event.target instanceof Node) || sendActions.current?.contains(event.target)) return;
          event.preventDefault();
          setActions("send");
        }}>
        <button type="submit" className="composer-send" title={draft.pending ? t("Sending…") : t("Send")}
          disabled={!canSend || draft.uncertain !== null}>
          {draft.pending ? <LoaderCircle size={17} className="composer-send-progress" aria-hidden="true" /> : <Send size={20} aria-hidden="true" />}
          <span className="composer-send-label">{draft.pending ? t("Sending…") : t("Send")}</span>
        </button>
        {hasSendOptions && <>
          <button type="button" ref={sendOptions} className="composer-control-button composer-send-options"
            aria-label={t("Send options")} aria-controls={sendActionsId} aria-expanded={actions === "send"} title={t("Send options")}
            onClick={() => setActions(actions === "send" ? null : "send")}><ChevronDown size={16} aria-hidden="true" /></button>
          <div id={sendActionsId} className="composer-actions composer-send-actions" ref={sendActions} role="group"
            aria-label={t("Send options")} tabIndex={-1} hidden={actions !== "send"}>
            {supportsSilent && <button type="button" className="composer-send-silent" disabled={!canSendSilently}
              onClick={() => { dismissActions(); sendSilently(); }}><BellOff size={17} aria-hidden="true" />{t("Send without sound")}</button>}
            {hasSchedule && <button type="button" className="composer-send-schedule"
              title={t(scheduleScope ? "Schedule message" : "Scheduling here supports plain text and plain replies.")}
              disabled={!canSchedule} onClick={event => {
                if (event.nativeEvent.isTrusted && canSchedule && observedOutbox === outboxGeneration.current) {
                  dismissActions();
                  setScheduleReview({ draft: captureScheduledDraft(entry), epoch: scheduleEpoch.current });
                }
              }}><CalendarClock size={17} aria-hidden="true" />{t("Schedule message")}</button>}
          </div>
        </>}
      </div>
    </form>
    </div>
    {scheduleReview && <ScheduleTextDialog draft={scheduleReview.draft} title={chat.title ?? ""}
      enabled={canSchedule && currentScheduledDraft(entry, scheduleReview.draft)} close={closeSchedule} confirm={confirmSchedule} />}
    {scheduleQueueOpen && canReadScheduled && <ScheduledMessagesPanel client={client} thread={thread} available={canReadScheduled}
      canEdit={plugin.capabilities?.["scheduled.edit"] === true} canDelete canSendNow close={() => setScheduleQueueOpen(false)} />}
  </section>;
}

export function Composer({ client, chat, account, plugin, silentText, importFile, voiceUpload, videoNoteUpload, scheduleText, historyDropSurface, focusFromNotification, dismissEscape }:
  ComposerProps & { historyDropSurface?: RefObject<HTMLDivElement | null>; focusFromNotification?: () => void; dismissEscape?: Ref<() => boolean> }) {

  if (!chat) return null;
  return <SelectedComposer key={threadId(chat.thread)} client={client} chat={chat} account={account} plugin={plugin}
    silentText={silentText} importFile={importFile} voiceUpload={voiceUpload} videoNoteUpload={videoNoteUpload}
    scheduleText={scheduleText} historyDropSurface={historyDropSurface} focusFromNotification={focusFromNotification} dismissEscape={dismissEscape} />;
}
