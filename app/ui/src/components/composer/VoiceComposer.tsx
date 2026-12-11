import { Mic } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type RefObject } from "react";
import type { CoreClient, FileStage, ReplySelection, ThreadKey } from "../../core";
import { fileImportAvailable, maxVoiceDuration, validVoiceOutcome, type FileImportSession } from "../../core/fileImport";
import { remuxWebmOpus } from "../../core/voiceRecording";
import { useLocale } from "../../i18n";
import { outcomeUnknown } from "../thread/actions";
import { failureCode } from "../thread/shared";
import type { DraftEntry } from "./drafts";
import { isFileStage, isFileStagePage } from "./fileIngress";
import { fileImportQueue } from "./fileImport";
import { nativeDropBusy } from "./nativeDropTransfer";
import { voiceAdmissions } from "./voiceAdmission";
import { captureVoice, voiceCaptureAvailable, type VoiceCaptureFailure } from "./voiceCapture";

type Screen = "opening" | "recording" | "processing" | "review" | "uploading" | "committing";
type Notice = "unavailable" | "limit" | "empty" | "accepted" | "refused" | "prepareUnknown" | "unknown";
type Reply = ReplySelection | null | undefined;
interface Recording {
  scope: FileImportSession;
  reply: ReplySelection | null;
  limit: number;
  capture?: ReturnType<typeof captureVoice>;
  clip?: File;
  url?: string;
  stage?: FileStage;
  stopImport?: () => void;
  releaseBytes?: () => void;
  committing?: true;
}

function replyOf(entry: DraftEntry): Reply {
  const { reply, replyMessageId } = entry.snapshot();
  if (!reply) return replyMessageId === null ? null : undefined;
  return { messageId: reply.messageId, rowKey: reply.rowKey, ownerContext: { ...reply.ownerContext } };
}
function sameReply(a: Reply, b: Reply) {
  return a === b || !!a && !!b && a.messageId === b.messageId && a.rowKey === b.rowKey
    && a.ownerContext.accountId === b.ownerContext.accountId && a.ownerContext.sessionId === b.ownerContext.sessionId
    && a.ownerContext.contextToken === b.ownerContext.contextToken;
}

const notices = {
  unavailable: "Could not record from the microphone.",
  limit: "The recording reached the time or size limit and was discarded.",
  empty: "No usable voice recording was captured.",
  accepted: "Voice message accepted for processing.",
  refused: "Could not send the voice message.",
  prepareUnknown: "Voice preparation could not be confirmed. Check the prepared files.",
  unknown: "The voice send could not be confirmed. Check the conversation and outbox before recording again.",
} as const;

export function VoiceComposer({ client, thread, entry, enabled, canStart, sessionId, limit, cancelRef, onActivity, onAccepted }: {
  client: CoreClient; thread: ThreadKey; entry: DraftEntry; enabled: boolean; canStart: boolean;
  sessionId: string | null; limit: number; cancelRef: RefObject<(() => void) | null>;
  onActivity: (active: boolean) => void; onAccepted: () => void;
}) {
  const { t, formatNumber } = useLocale();
  const [screen, setScreen] = useState<Screen | null>(null);
  const [notice, setNotice] = useState<Notice | null>(null);
  const [startedAt, setStartedAt] = useState(0);
  const [duration, setDuration] = useState(0);
  const work = useRef<Recording | null>(null);
  const startButton = useRef<HTMLButtonElement>(null);
  const actionButton = useRef<HTMLButtonElement>(null);
  const current = useRef({ enabled, sessionId, limit });
  const available = enabled && fileImportAvailable(client) && typeof client.enqueueVoice === "function" && voiceCaptureAvailable();
  const ledger = voiceAdmissions(client);
  const scope = sessionId ? { thread, sessionId } : null;
  const admission = useSyncExternalStore(ledger.subscribe, () => ledger.get(scope));
  const room = !!scope && ledger.room(scope);

  function owns(original: Recording) {
    const scope = current.current;
    return work.current === original && scope.enabled && scope.sessionId === original.scope.sessionId
      && scope.limit === original.limit && sameReply(original.reply, replyOf(entry));
  }
  function wipe(original: Recording) {
    original.capture?.discard();
    original.capture = undefined;
    if (original.url) URL.revokeObjectURL(original.url);
    original.url = undefined;
    original.clip = undefined;
  }
  async function removeStage(original: Recording) {
    const stage = original.stage;
    original.stage = undefined;
    if (!stage || !fileImportAvailable(client)) return true;
    try { return await client.cancelFileImport({ ...original.scope, importId: stage.stageId }) === null; }
    catch { return false; }
  }
  function discard(update: boolean) {
    const original = work.current;
    if (!original) return;
    work.current = null;
    wipe(original);
    original.releaseBytes?.();
    original.stopImport?.();
    if (!original.committing) void removeStage(original);
    if (update) {
      setScreen(null);
      setNotice(null);
      onActivity(false);
    }
  }

  useLayoutEffect(() => {
    current.current = { enabled: available, sessionId, limit };
    if (work.current && !owns(work.current)) discard(true);
  });
  useLayoutEffect(() => {
    const stop = () => discard(true);
    cancelRef.current = stop;
    const unsubscribe = entry.subscribe(() => {
      if (work.current && !owns(work.current)) stop();
    });
    const hidden = () => { if (document.visibilityState !== "visible") stop(); };
    const escape = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || !work.current || work.current.committing) return;
      event.preventDefault();
      event.stopPropagation();
      cancel();
    };
    window.addEventListener("blur", stop);
    document.addEventListener("visibilitychange", hidden);
    document.addEventListener("keydown", escape, true);
    return () => {
      cancelRef.current = null;
      unsubscribe();
      window.removeEventListener("blur", stop);
      document.removeEventListener("visibilitychange", hidden);
      document.removeEventListener("keydown", escape, true);
      discard(false);
    };
  }, [client, entry, cancelRef]);
  useEffect(() => {
    if (screen !== "recording") return;
    const clock = setInterval(() => setDuration(Math.min(maxVoiceDuration, performance.now() - startedAt)), 200);
    return () => clearInterval(clock);
  }, [screen, startedAt]);
  useLayoutEffect(() => {
    if (screen === "recording" || screen === "review") actionButton.current?.focus();
  }, [screen]);

  function finish(original: Recording, result: Notice) {
    if (!owns(original)) return;
    work.current = null;
    wipe(original);
    original.releaseBytes?.();
    setNotice(result === "unknown" ? null : result);
    setScreen(null);
    onActivity(false);
  }

  async function prepare(original: Recording, source: Blob) {
    if (!owns(original)) return;
    try {
      const input = new Uint8Array(await source.arrayBuffer());
      if (!owns(original)) return;
      const audio = remuxWebmOpus(input);
      if (!Number.isFinite(audio.durationMs) || audio.durationMs <= 0 || !audio.bytes.byteLength) { finish(original, "empty"); return; }
      if (audio.durationMs > maxVoiceDuration || audio.bytes.byteLength > original.limit) { finish(original, "limit"); return; }
      original.clip = new File([audio.bytes], "voice.ogg", { type: "audio/ogg" });
      original.url = URL.createObjectURL(source);
      setDuration(audio.durationMs);
      setScreen("review");
    } catch { finish(original, "empty"); }
  }

  function start() {
    if (!available || !canStart || !scope || !ledger.room(scope) || !document.hasFocus() || document.visibilityState !== "visible"
      || work.current || nativeDropBusy(client) || fileImportQueue(client).snapshot()) return;
    const reply = replyOf(entry);
    if (reply === undefined) return;
    const original: Recording = { scope: { ...scope, thread: { ...thread } }, reply, limit };
    work.current = original;
    setNotice(null);
    setDuration(0);
    setScreen("opening");
    onActivity(true);
    const fail = (why: VoiceCaptureFailure) => finish(original, why);
    original.capture = captureVoice({ maxBytes: limit, failed: fail,
      recording: time => {
        if (!owns(original)) return;
        setStartedAt(time);
        setScreen("recording");
      },
      finished: source => { void prepare(original, source); },
    });
  }

  async function send() {
    const original = work.current;
    const enqueue = client.enqueueVoice;
    if (!original || !owns(original) || !original.clip || !enqueue || screen !== "review") return;
    let bytes: File | undefined = original.clip;
    const file = { name: bytes.name, size: bytes.size, slice: (start: number, end: number) => bytes?.slice(start, end) ?? new Blob() };
    original.releaseBytes = () => { bytes = undefined; };
    const transfer = fileImportQueue(client).start([file], "voice", original.scope,
      () => owns(original), undefined, stage => { original.stage = stage; });
    if (!transfer) { finish(original, "refused"); return; }
    original.stopImport = transfer.cancel;
    wipe(original);
    setScreen("uploading");
    const saved = await transfer.done;
    original.releaseBytes();
    original.stopImport = undefined;
    if (!owns(original)) { await removeStage(original); return; }
    const stage = original.stage;
    if (saved.status !== "ready" || !stage || !stage.requestKey) {
      finish(original, saved.status === "failed" ? "refused" : "prepareUnknown");
      return;
    }

    const admitted = ledger.admit(original.scope, stage.requestKey, stage.stageId);
    if (!admitted) {
      finish(original, await removeStage(original) ? "refused" : "prepareUnknown");
      return;
    }
    original.committing = true;
    setScreen("committing");
    const input = { ...original.scope, stageId: stage.stageId, replyTo: original.reply };
    let result: Notice;
    try {
      const receipt = await enqueue(input);
      if (!isFileStage(receipt) || !validVoiceOutcome(receipt, stage) || receipt.requestKey !== stage.requestKey) result = "unknown";
      else if (receipt.state === "admissionUnknown" || receipt.error?.outcomeUnknown === true) result = "unknown";
      else result = receipt.state === "ready" || receipt.state === "failed" ? "refused" : "accepted";
    } catch (cause) {
      result = outcomeUnknown(cause) || failureCode(cause) === undefined ? "unknown" : "refused";
    }
    if (result === "refused" && !await removeStage(original)) result = "unknown";
    ledger.settle(original.scope, admitted, result === "unknown");
    if (owns(original)) {
      if (result !== "refused") onAccepted();
      finish(original, result);
    }
  }

  function cancel() {
    discard(true);
    requestAnimationFrame(() => startButton.current?.focus());
  }

  async function checkAdmission() {
    if (!scope || !admission) return;
    onAccepted();
    try {
      const { requestKey, stageId } = admission;
      const page = await client.listFileStages({ thread, requestKey, cursor: null });
      if (!isFileStagePage(page, thread, requestKey) || page.sessionId !== scope.sessionId) return;
      const stage = page.items[0];
      if (stage?.stageId !== stageId || stage.voice !== true || stage.error?.outcomeUnknown === true) return;
      if (stage.state === "enqueued" || stage.state === "cancelled"
        || (stage.state === "ready" || stage.state === "failed") && stage.error?.outcomeUnknown === false) {
        ledger.settle(scope, admission, false);
      }
    } catch { /* The original admission stays unresolved without an exact observation. */ }
  }

  if (!available && !screen) return null;
  const seconds = Math.max(screen === "review" ? 1 : 0, Math.floor(duration / 1000));
  const clock = `${formatNumber(Math.floor(seconds / 60))}:${String(seconds % 60).padStart(2, "0")}`;
  return <div className="composer-voice" data-expanded={!!screen || !!notice || !!admission}>
    {!screen && <button type="button" className="composer-voice-start" ref={startButton} aria-label={t("Record a voice message")} title={t("Record a voice message")}
      disabled={!available || !canStart || !room} onClick={event => { if (event.nativeEvent.isTrusted) start(); }}><Mic size={17} aria-hidden="true" /></button>}
    {screen === "opening" && <span role="status">{t("Opening microphone…")}</span>}
    {screen === "recording" && <>
      <span role="status">{t("Recording voice message…")}</span><time>{clock}</time>
      <button ref={actionButton} type="button" onClick={() => { setScreen("processing"); work.current?.capture?.finish(); }}>{t("Stop recording")}</button>
    </>}
    {screen === "processing" && <span role="status">{t("Preparing recording…")}</span>}
    {screen === "review" && <>
      <span>{t("Review voice message")}</span><time>{clock}</time>
      <audio controls preload="metadata" src={work.current?.url} aria-label={t("Play recorded voice message")} />
      <button ref={actionButton} type="button" onClick={() => { void send(); }}>{t("Send voice message")}</button>
    </>}
    {(screen === "uploading" || screen === "committing") && <span role="status">{t("Preparing voice message for sending…")}</span>}
    {screen && screen !== "committing" && <button type="button" onClick={cancel}>{t("Cancel voice recording")}</button>}
    {!screen && admission ? <>
      <span role="status">{t(admission.status === "pending" ? "The original voice send is still pending." : notices.unknown)}</span>
      <button type="button" onClick={() => { void checkAdmission(); }}>{t("Check voice send status")}</button>
    </> : notice && <span role="status">{t(notices[notice])}</span>}
  </div>;
}
