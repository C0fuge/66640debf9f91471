import { Mic, Video } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type RefObject } from "react";
import type { CoreClient, FileStage, ReplySelection, ThreadKey } from "../../core";
import { fileImportAvailable, maxVideoNoteDuration, maxVoiceDuration, recordingFileNames, recordingKinds, recordingStageKind,
  validRecordingOutcome, type FileImportSession, type RecordingKind } from "../../core/fileImport";
import { remuxWebmOpus } from "../../core/voiceRecording";
import { inspectVideoNote } from "../../core/videoNoteRecording";
import { useLocale } from "../../i18n";
import { outcomeUnknown } from "../thread/actions";
import { failureCode } from "../thread/shared";
import type { DraftEntry } from "./drafts";
import { isFileStage, isFileStagePage } from "./fileIngress";
import { fileImportQueue } from "./fileImport";
import { nativeDropBusy } from "./nativeDropTransfer";
import { recordingAdmissions } from "./recordingAdmission";
import { captureRecording, recordingCaptureAvailable, type RecordingCaptureFailure } from "./recordingCapture";

type Screen = "opening" | "recording" | "processing" | "review" | "uploading" | "committing";
type Notice = "unavailable" | "limit" | "empty" | "accepted" | "refused" | "prepareUnknown" | "unknown";
type Reply = ReplySelection | null | undefined;
interface Recording {
  kind: RecordingKind;
  scope: FileImportSession;
  reply: ReplySelection | null;
  limit: number;
  capture?: ReturnType<typeof captureRecording>;
  inspection?: AbortController;
  reviewPlayer?: HTMLMediaElement;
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

const labels = {
  voice: {
    start: "Record a voice message", opening: "Opening microphone…", recording: "Recording voice message…", review: "Review voice message",
    play: "Play recorded voice message", send: "Send voice message", cancel: "Cancel voice recording",
    upload: "Preparing voice message for sending…", pending: "The original voice send is still pending.", check: "Check voice send status",
    unavailable: "Could not record from the microphone.", empty: "No usable voice recording was captured.",
    accepted: "Voice message accepted for processing.", refused: "Could not send the voice message.",
    prepareUnknown: "Voice preparation could not be confirmed. Check the prepared files.",
    unknown: "The voice send could not be confirmed. Check the conversation and outbox before recording again.",
  },
  video_note: {
    start: "Record a round video message", opening: "Opening camera and microphone…", recording: "Recording round video message…",
    review: "Review round video message", play: "Play recorded round video message", send: "Send round video message",
    cancel: "Cancel video recording", upload: "Preparing round video message for sending…", pending: "The original video send is still pending.",
    check: "Check video send status", unavailable: "Could not record from the camera and microphone.",
    empty: "No usable round video was captured.", accepted: "Round video message accepted for processing.",
    refused: "Could not send the round video message.", prepareUnknown: "Video preparation could not be confirmed. Check the prepared files.",
    unknown: "The video send could not be confirmed. Check the conversation and outbox before recording again.",
  },
} as const;

export function RecordingComposer({ client, thread, entry, limits, canStart, sessionId, cancelRef, onActivity, onAccepted }: {
  client: CoreClient; thread: ThreadKey; entry: DraftEntry; limits: Record<RecordingKind, number | null>; canStart: boolean;
  sessionId: string | null; cancelRef: RefObject<(() => void) | null>;
  onActivity: (active: boolean) => void; onAccepted: () => void;
}) {
  const { t, formatNumber } = useLocale();
  const [screen, setScreen] = useState<Screen | null>(null);
  const [notice, setNotice] = useState<{ kind: RecordingKind; result: Exclude<Notice, "unknown"> } | null>(null);
  const [startedAt, setStartedAt] = useState(0);
  const [duration, setDuration] = useState(0);
  const work = useRef<Recording | null>(null);
  const startButtons = useRef<Partial<Record<RecordingKind, HTMLButtonElement | null>>>({});
  const actionButton = useRef<HTMLButtonElement>(null);
  const camera = useRef<HTMLVideoElement>(null);
  const current = useRef({ limits, sessionId });
  const canImport = fileImportAvailable(client);
  const offered = {
    voice: canImport && limits.voice !== null && typeof client.enqueueVoice === "function",
    video_note: canImport && limits.video_note !== null && typeof client.enqueueVideoNote === "function",
  };
  const available = {
    voice: offered.voice && recordingCaptureAvailable("voice"),
    video_note: offered.video_note && recordingCaptureAvailable("video_note"),
  };
  const ledger = recordingAdmissions(client);
  const scope = sessionId ? { thread, sessionId } : null;
  const admission = useSyncExternalStore(ledger.subscribe, () => ledger.get(scope));
  const room = !!scope && ledger.room(scope);

  function owns(original: Recording) {
    const scope = current.current;
    return work.current === original && scope.sessionId === original.scope.sessionId
      && scope.limits[original.kind] === original.limit && sameReply(original.reply, replyOf(entry));
  }
  function wipe(original: Recording) {
    original.capture?.discard();
    original.capture = undefined;
    original.inspection?.abort();
    original.inspection = undefined;
    if (original.reviewPlayer) {
      original.reviewPlayer.pause();
      original.reviewPlayer.removeAttribute("src");
      original.reviewPlayer.load();
      original.reviewPlayer = undefined;
    }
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
    current.current = { limits: {
      voice: available.voice ? limits.voice : null,
      video_note: available.video_note ? limits.video_note : null,
    }, sessionId };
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
    const maximum = work.current?.kind === "video_note" ? maxVideoNoteDuration : maxVoiceDuration;
    const clock = setInterval(() => setDuration(Math.min(maximum, performance.now() - startedAt)), 200);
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
    setNotice(result === "unknown" ? null : { kind: original.kind, result });
    setScreen(null);
    onActivity(false);
  }

  async function prepare(original: Recording, source: Blob) {
    if (!owns(original)) return;
    try {
      if (original.kind === "video_note") {
        const player = camera.current;
        if (!player) { finish(original, "empty"); return; }
        original.reviewPlayer = player;
        const inspection = original.inspection = new AbortController();
        const url = original.url = URL.createObjectURL(source);
        const duration = await inspectVideoNote(source, url, player, inspection.signal);
        if (!owns(original)) return;
        original.clip = new File([source], recordingFileNames.video_note, { type: "video/mp4" });
        original.inspection = undefined;
        setDuration(duration);
      } else {
        const input = new Uint8Array(await source.arrayBuffer());
        if (!owns(original)) return;
        const audio = remuxWebmOpus(input);
        if (!Number.isFinite(audio.durationMs) || audio.durationMs <= 0 || !audio.bytes.byteLength) { finish(original, "empty"); return; }
        if (audio.durationMs > maxVoiceDuration || audio.bytes.byteLength > original.limit) { finish(original, "limit"); return; }
        original.clip = new File([audio.bytes], recordingFileNames.voice, { type: "audio/ogg" });
        original.url = URL.createObjectURL(source);
        setDuration(audio.durationMs);
      }
      setScreen("review");
    } catch { finish(original, "empty"); }
  }

  function start(kind: RecordingKind) {
    const limit = limits[kind];
    if (!available[kind] || limit === null || !canStart || !scope || !ledger.room(scope) || !document.hasFocus() || document.visibilityState !== "visible"
      || work.current || nativeDropBusy(client) || fileImportQueue(client).snapshot()) return;
    const reply = replyOf(entry);
    if (reply === undefined) return;
    const original: Recording = { scope: { ...scope, thread: { ...thread } }, kind, reply, limit };
    work.current = original;
    setNotice(null);
    setDuration(0);
    setScreen("opening");
    onActivity(true);
    const fail = (why: RecordingCaptureFailure) => finish(original, why);
    original.capture = captureRecording(kind, { maxBytes: limit, cameraPreview: () => camera.current, failed: fail,
      recording: time => {
        if (!owns(original)) return;
        setStartedAt(time);
        setScreen("recording");
      },
      stopping: () => { if (owns(original)) setScreen("processing"); },
      finished: source => { void prepare(original, source); },
    });
  }

  async function send() {
    const original = work.current;
    const enqueue = original?.kind === "video_note" ? client.enqueueVideoNote : client.enqueueVoice;
    if (!original || !owns(original) || !original.clip || !enqueue || screen !== "review") return;
    let bytes: File | undefined = original.clip;
    const file = { name: bytes.name, size: bytes.size, slice: (start: number, end: number) => bytes?.slice(start, end) ?? new Blob() };
    original.releaseBytes = () => { bytes = undefined; };
    const transfer = fileImportQueue(client).start([file], original.kind, original.scope,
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

    const admitted = ledger.admit(original.scope, stage.requestKey, stage.stageId, original.kind);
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
      if (!isFileStage(receipt) || !validRecordingOutcome(receipt, stage, original.kind) || receipt.requestKey !== stage.requestKey) result = "unknown";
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
    const kind = work.current?.kind;
    discard(true);
    if (kind) requestAnimationFrame(() => startButtons.current[kind]?.focus());
  }

  async function checkAdmission() {
    if (!scope || !admission) return;
    onAccepted();
    try {
      const { requestKey, stageId } = admission;
      const page = await client.listFileStages({ thread, requestKey, cursor: null });
      if (!isFileStagePage(page, thread, requestKey) || page.sessionId !== scope.sessionId) return;
      const stage = page.items[0];
      if (stage?.stageId !== stageId || recordingStageKind(stage) !== admission.kind || stage.error?.outcomeUnknown === true) return;
      if (stage.state === "enqueued" || stage.state === "cancelled"
        || (stage.state === "ready" || stage.state === "failed") && stage.error?.outcomeUnknown === false) {
        ledger.settle(scope, admission, false);
      }
    } catch { /* The original admission stays unresolved without an exact observation. */ }
  }

  if (!available.voice && !offered.video_note && !screen) return null;
  const active = work.current;
  const wording = active ? labels[active.kind] : null;
  const cameraLive = active?.kind === "video_note" && (screen === "opening" || screen === "recording");
  const inspectingCamera = active?.kind === "video_note" && screen === "processing";
  const reviewingVideo = active?.kind === "video_note" && screen === "review";
  const seconds = Math.max(screen === "review" ? 1 : 0, Math.floor(duration / 1000));
  const clock = `${formatNumber(Math.floor(seconds / 60))}:${String(seconds % 60).padStart(2, "0")}`;
  return <div className="composer-voice" data-expanded={!!screen || !!notice || !!admission || offered.video_note && !available.video_note}>
    {offered.video_note && <video ref={camera} className={reviewingVideo ? "composer-video-review" : "composer-live-camera"}
      controls={reviewingVideo} muted={!reviewingVideo} playsInline aria-hidden={!reviewingVideo}
      aria-label={reviewingVideo ? t(labels.video_note.play) : undefined}
      hidden={!cameraLive && !inspectingCamera && !reviewingVideo} data-inspecting={inspectingCamera} />}
    {!screen && recordingKinds.filter(kind => kind === "voice" ? available.voice : offered.video_note).map(kind => {
      const Icon = kind === "voice" ? Mic : Video;
      const title = kind === "video_note" && !available.video_note ? "This browser cannot record round video in the required MP4 format." : labels[kind].start;
      return <button key={kind} type="button" className="composer-voice-start" data-recording={kind}
        ref={button => { startButtons.current[kind] = button; }} aria-label={t(labels[kind].start)} title={t(title)}
        disabled={!available[kind] || !canStart || !room}
        onClick={event => { if (event.nativeEvent.isTrusted) start(kind); }}><Icon size={17} aria-hidden="true" /></button>;
    })}
    {!screen && offered.video_note && !available.video_note && <span role="status">{t("This browser cannot record round video in the required MP4 format.")}</span>}
    {screen === "opening" && wording && <span role="status">{t(wording.opening)}</span>}
    {screen === "recording" && wording && <>
      <span role="status">{t(wording.recording)}</span><time>{clock}</time>
      <button ref={actionButton} type="button" onClick={() => active?.capture?.finish()}>{t("Stop recording")}</button>
    </>}
    {screen === "processing" && <span role="status">{t("Preparing recording…")}</span>}
    {screen === "review" && wording && <>
      <span>{t(wording.review)}</span><time>{clock}</time>
      {active?.kind === "voice" && <audio ref={element => { if (element) active.reviewPlayer = element; }}
        controls preload="metadata" src={active.url} aria-label={t(wording.play)} />}
      <button ref={actionButton} type="button" onKeyDown={event => {
        // Focus may move here while Enter is still held from stopping the recording.
        if (event.key === "Enter" && event.repeat) event.preventDefault();
      }} onClick={event => { if (event.nativeEvent.isTrusted) void send(); }}>{t(wording.send)}</button>
    </>}
    {(screen === "uploading" || screen === "committing") && wording && <span role="status">{t(wording.upload)}</span>}
    {screen && screen !== "committing" && wording && <button type="button" onClick={cancel}>{t(wording.cancel)}</button>}
    {!screen && admission ? <>
      <span role="status">{t(admission.status === "pending" ? labels[admission.kind].pending : labels[admission.kind].unknown)}</span>
      <button type="button" onClick={() => { void checkAdmission(); }}>{t(labels[admission.kind].check)}</button>
    </> : notice && <span role="status">{t(notice.result === "limit"
      ? "The recording reached the time or size limit and was discarded." : labels[notice.kind][notice.result])}</span>}
  </div>;
}
