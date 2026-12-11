import { readWebmOpus } from "./voiceEbml";
import { packOggOpus, unsupportedVoice } from "./voiceOgg";

const MAX_BYTES = 32 * 1024 * 1024;
const SAMPLES_PER_SECOND = 48_000;
const MAX_SAMPLES = 900 * SAMPLES_PER_SECOND;

/** Convert a bounded browser microphone WebM recording to Ogg without changing Opus bytes. */
export function remuxWebmOpus(bytes: Uint8Array): { bytes: Uint8Array<ArrayBuffer>; durationMs: number } {
  if (!bytes.length || bytes.length > MAX_BYTES) unsupportedVoice();
  const { track, packets, granule } = readWebmOpus(bytes, MAX_SAMPLES);
  return {
    bytes: packOggOpus(bytes, track.head, packets, granule, MAX_BYTES),
    durationMs: Math.ceil((granule - track.preSkip) * 1000 / SAMPLES_PER_SECOND),
  };
}
