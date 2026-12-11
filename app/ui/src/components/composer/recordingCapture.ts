import { maxVoiceDuration, type RecordingKind } from "../../core/fileImport";
import { videoNoteCaptureDuration, videoNoteMime, videoNoteSide } from "../../core/videoNoteRecording";

const webmOpus = "audio/webm;codecs=opus";
const cameraRate = 24;

export function recordingCaptureAvailable(kind: RecordingKind) {
  return typeof MediaRecorder !== "undefined" && !!navigator.mediaDevices?.getUserMedia
    && (kind === "voice" || typeof HTMLCanvasElement.prototype.captureStream === "function")
    && MediaRecorder.isTypeSupported(kind === "voice" ? webmOpus : videoNoteMime);
}

export type RecordingCaptureFailure = "unavailable" | "limit" | "empty";

interface RecordingCaptureEvents {
  maxBytes: number;
  cameraPreview: () => HTMLVideoElement | null;
  recording: (startedAt: number) => void;
  stopping: () => void;
  finished: (media: Blob) => void;
  failed: (reason: RecordingCaptureFailure) => void;
}

export function captureRecording(kind: RecordingKind, events: RecordingCaptureEvents) {
  const camera = kind === "video_note";
  let stream: MediaStream | null = null;
  let cropped: MediaStream | null = null;
  let sourcePlayer: HTMLVideoElement | null = null;
  let drawTimer: ReturnType<typeof setInterval> | undefined;
  let recorder: MediaRecorder | null = null;
  let deadline: ReturnType<typeof setTimeout> | undefined;
  let stopping = false;
  let closed = false;
  const chunks: Blob[] = [];
  let size = 0;

  function closeDevices() {
    clearInterval(drawTimer);
    if (sourcePlayer) {
      sourcePlayer.pause();
      sourcePlayer.srcObject = null;
      sourcePlayer = null;
    }
    for (const track of cropped?.getTracks() ?? []) {
      track.removeEventListener("ended", interrupted);
      track.stop();
    }
    cropped = null;
    for (const track of stream?.getTracks() ?? []) {
      track.removeEventListener("ended", interrupted);
      track.stop();
    }
    stream = null;
  }

  function discard() {
    if (closed) return;
    closed = true;
    clearTimeout(deadline);
    chunks.length = 0;
    try {
      if (recorder) {
        recorder.ondataavailable = recorder.onstop = recorder.onerror = null;
        if (recorder.state !== "inactive") recorder.stop();
      }
    } finally {
      recorder = null;
      closeDevices();
    }
  }

  function fail(reason: RecordingCaptureFailure) {
    if (closed) return;
    discard();
    events.failed(reason);
  }

  function interrupted() { fail("unavailable"); }

  async function squareInput(original: MediaStream) {
    const player = events.cameraPreview();
    if (!player?.isConnected) throw new Error("Missing camera preview");
    sourcePlayer = player;
    player.defaultMuted = true;
    player.muted = true;
    player.playsInline = true;
    player.autoplay = true;
    player.setAttribute("aria-hidden", "true");
    player.srcObject = original;
    await player.play();
    if (closed) return null;
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = videoNoteSide;
    const context = canvas.getContext("2d", { alpha: false });
    if (!context || !player.videoWidth || !player.videoHeight) throw new Error("Missing camera frames");
    const draw = () => {
      const { videoWidth: width, videoHeight: height } = player;
      const side = Math.min(width, height);
      if (side) context.drawImage(player, (width - side) / 2, (height - side) / 2, side, side, 0, 0, videoNoteSide, videoNoteSide);
    };
    draw();
    cropped = canvas.captureStream(cameraRate);
    const track = cropped.getVideoTracks()[0];
    if (!track || track.readyState !== "live") throw new Error("Missing square camera track");
    track.addEventListener("ended", interrupted);
    drawTimer = setInterval(() => {
      try { draw(); }
      catch { interrupted(); }
    }, 1000 / cameraRate);
    return new MediaStream([track, ...original.getAudioTracks()]);
  }

  function stop() {
    if (closed || stopping || !recorder || recorder.state !== "recording") return;
    stopping = true;
    clearTimeout(deadline);
    events.stopping();
    try { recorder.stop(); }
    catch { fail("unavailable"); }
    finally { closeDevices(); }
    if (!closed) deadline = setTimeout(() => fail("unavailable"), 5000);
  }

  void (async () => {
    try {
      const original = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: { ideal: 1 } },
        video: camera ? { width: { ideal: 640 }, height: { ideal: 480 }, frameRate: { ideal: cameraRate } } : false });
      stream = original;
      if (closed) {
        closeDevices();
        return;
      }
      const audio = original.getAudioTracks();
      const video = original.getVideoTracks();
      if (audio.length !== 1 || video.length !== (camera ? 1 : 0) || original.getTracks().some(track => track.readyState !== "live")) {
        fail("unavailable");
        return;
      }
      for (const track of original.getTracks()) track.addEventListener("ended", interrupted);
      if (camera) deadline = setTimeout(interrupted, 5000);
      const input = camera ? await squareInput(original) : original;
      if (closed || input === null) return;
      clearTimeout(deadline);
      recorder = new MediaRecorder(input, camera ? { mimeType: videoNoteMime, videoBitsPerSecond: 450000, audioBitsPerSecond: 48000 }
        : { mimeType: webmOpus, audioBitsPerSecond: 32000 });
      recorder.onerror = interrupted;
      recorder.ondataavailable = event => {
        if (closed || !event.data.size) return;
        size += event.data.size;
        if (size > events.maxBytes) { fail("limit"); return; }
        chunks.push(event.data);
      };
      recorder.onstop = () => {
        if (closed) return;
        if (!stopping) { fail("unavailable"); return; }
        if (!size) { fail("empty"); return; }
        const recording = new Blob(chunks, { type: camera ? "video/mp4" : "audio/webm" });
        discard();
        events.finished(recording);
      };
      recorder.start(500);
      deadline = camera ? setTimeout(stop, videoNoteCaptureDuration) : setTimeout(() => fail("limit"), maxVoiceDuration);
      events.recording(performance.now());
    } catch { fail("unavailable"); }
  })();

  return { discard, finish: stop };
}
