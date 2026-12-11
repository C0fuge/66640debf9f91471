import { maxVoiceDuration } from "../../core/fileImport";

const webmOpus = "audio/webm;codecs=opus";

export function voiceCaptureAvailable() {
  return typeof MediaRecorder !== "undefined" && !!navigator.mediaDevices?.getUserMedia
    && MediaRecorder.isTypeSupported(webmOpus);
}

export type VoiceCaptureFailure = "unavailable" | "limit" | "empty";

interface VoiceCaptureEvents {
  maxBytes: number;
  recording: (startedAt: number) => void;
  finished: (audio: Blob) => void;
  failed: (reason: VoiceCaptureFailure) => void;
}

export function captureVoice(events: VoiceCaptureEvents) {
  let stream: MediaStream | null = null;
  let recorder: MediaRecorder | null = null;
  let deadline: ReturnType<typeof setTimeout> | undefined;
  let stopping = false;
  let closed = false;
  const chunks: Blob[] = [];
  let size = 0;

  function closeMicrophone() {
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
      closeMicrophone();
    }
  }

  function fail(reason: VoiceCaptureFailure) {
    if (closed) return;
    discard();
    events.failed(reason);
  }

  function interrupted() { fail("unavailable"); }

  void (async () => {
    try {
      const original = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: { ideal: 1 } }, video: false });
      stream = original;
      if (closed) {
        closeMicrophone();
        return;
      }
      if (!original.getAudioTracks().some(track => track.readyState === "live") || original.getVideoTracks().length) {
        fail("unavailable");
        return;
      }
      for (const track of original.getAudioTracks()) track.addEventListener("ended", interrupted);
      recorder = new MediaRecorder(original, { mimeType: webmOpus, audioBitsPerSecond: 32000 });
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
        const audio = new Blob(chunks, { type: "audio/webm" });
        discard();
        events.finished(audio);
      };
      recorder.start(500);
      deadline = setTimeout(() => fail("limit"), maxVoiceDuration);
      events.recording(performance.now());
    } catch { fail("unavailable"); }
  })();

  return {
    discard,
    finish() {
      if (closed || stopping || !recorder || recorder.state !== "recording") return;
      stopping = true;
      clearTimeout(deadline);
      try { recorder.stop(); }
      catch { fail("unavailable"); }
      finally { closeMicrophone(); }
      if (!closed) deadline = setTimeout(() => fail("unavailable"), 5000);
    },
  };
}
