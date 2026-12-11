import { maxVideoNoteBytes, maxVideoNoteDuration } from "./fileImport";

export const videoNoteSide = 360;
export const videoNoteMime = "video/mp4;codecs=avc1.42001f,mp4a.40.2";
export const videoNoteCaptureDuration = 59_000;
const initLimit = 64 * 1024;
interface Box { name: string; data: number; end: number }

function box(bytes: DataView, start: number, end: number): Box {
  if (start + 8 > end) throw new Error("Missing MP4 box header");
  const size = bytes.getUint32(start);
  if (size < 8 || start + size > end) throw new Error("Invalid MP4 box length");
  return { name: String.fromCharCode(...new Uint8Array(bytes.buffer, bytes.byteOffset + start + 4, 4)), data: start + 8, end: start + size };
}

function children(bytes: DataView, start: number, end: number) {
  const found: Box[] = [];
  for (let cursor = start; cursor < end;) {
    if (found.length === 64) throw new Error("Too many MP4 boxes");
    const item = box(bytes, cursor, end);
    found.push(item);
    cursor = item.end;
  }
  return found;
}

function only(items: Box[], name: string): Box {
  const selected = items.filter(item => item.name === name);
  if (selected.length !== 1) throw new Error("Missing or repeated MP4 box");
  return selected[0];
}

function nested(bytes: DataView, parent: Box, name: string, offset = 0) {
  if (parent.data + offset > parent.end) throw new Error("Short MP4 parent");
  return only(children(bytes, parent.data + offset, parent.end), name);
}

function audioDescriptor(bytes: DataView, cursor: number, end: number, tag: number) {
  if (cursor >= end || bytes.getUint8(cursor++) !== tag) throw new Error("Unexpected audio descriptor");
  let length = 0;
  for (let index = 0; index < 4 && cursor < end; index++) {
    const part = bytes.getUint8(cursor++);
    length = length * 128 + (part & 127);
    if (!(part & 128)) {
      if (length > end - cursor) break;
      return { data: cursor, end: cursor + length };
    }
  }
  throw new Error("Invalid audio descriptor length");
}

/** Check the bounded initialization segment before exposing the local preview. The
 * protected Core/connector validators still independently check the whole file. */
export function validVideoNoteInit(init: Uint8Array) {
  const bytes = new DataView(init.buffer, init.byteOffset, init.byteLength);
  try {
    const file = box(bytes, 0, bytes.byteLength);
    const movie = box(bytes, file.end, bytes.byteLength);
    if (file.name !== "ftyp" || movie.name !== "moov" || movie.end + 8 > bytes.byteLength
      || bytes.getUint32(movie.end + 4) !== 0x6d6f6f66) return false; // moof
    const tracks = children(bytes, movie.data, movie.end).filter(item => item.name === "trak");
    if (tracks.length !== 2) return false;
    const handlers = new Set<number>();
    for (const track of tracks) {
      const media = nested(bytes, track, "mdia");
      const handler = nested(bytes, media, "hdlr");
      if (handler.data + 12 > handler.end) return false;
      const kind = bytes.getUint32(handler.data + 8);
      if (handlers.has(kind)) return false;
      handlers.add(kind);
      const description = nested(bytes, nested(bytes, nested(bytes, media, "minf"), "stbl"), "stsd");
      if (description.data + 8 > description.end || bytes.getUint32(description.data + 4) !== 1) return false;
      const sample = box(bytes, description.data + 8, description.end);
      if (sample.end !== description.end) return false;
      if (kind === 0x76696465) { // vide
        if (sample.name !== "avc1" || sample.data + 78 > sample.end
          || bytes.getUint16(sample.data + 24) !== videoNoteSide || bytes.getUint16(sample.data + 26) !== videoNoteSide) return false;
        const codec = nested(bytes, sample, "avcC", 78);
        if (codec.data + 7 > codec.end || bytes.getUint8(codec.data) !== 1 || bytes.getUint8(codec.data + 1) !== 66) return false;
      } else if (kind === 0x736f756e) { // soun
        if (sample.name !== "mp4a" || sample.data + 28 > sample.end) return false;
        const esds = nested(bytes, sample, "esds", 28);
        const es = audioDescriptor(bytes, esds.data + 4, esds.end, 3);
        if (es.data + 3 > es.end || bytes.getUint8(es.data + 2) !== 0) return false;
        const decoder = audioDescriptor(bytes, es.data + 3, es.end, 4);
        if (decoder.data + 13 > decoder.end || bytes.getUint8(decoder.data) !== 0x40) return false;
        const config = audioDescriptor(bytes, decoder.data + 13, decoder.end, 5);
        if (config.end - config.data < 2 || bytes.getUint8(config.data) >> 3 !== 2) return false; // AAC-LC
      } else return false;
    }
    return true;
  } catch { return false; }
}

export async function inspectVideoNote(blob: Blob, url: string, player: HTMLVideoElement, signal: AbortSignal): Promise<number> {
  if (blob.size > maxVideoNoteBytes || signal.aborted
    || !validVideoNoteInit(new Uint8Array(await blob.slice(0, initLimit).arrayBuffer())) || signal.aborted || !player.isConnected) {
    throw new Error("Unsupported MP4 recording");
  }
  return new Promise((resolve, reject) => {
    player.autoplay = false;
    player.muted = true;
    player.preload = "metadata";
    player.playsInline = true;
    const timer = setTimeout(fail, 5000);
    function detach() {
      clearTimeout(timer);
      signal.removeEventListener("abort", fail);
      player.onloadedmetadata = player.onerror = null;
    }
    function fail() {
      detach();
      player.removeAttribute("src");
      player.load();
      reject(new Error("Unsupported MP4 metadata"));
    }
    signal.addEventListener("abort", fail, { once: true });
    player.onerror = fail;
    player.onloadedmetadata = () => {
      const duration = Math.ceil(player.duration * 1000);
      if (player.videoWidth !== videoNoteSide || player.videoHeight !== videoNoteSide
        || !Number.isFinite(duration) || duration <= 0 || duration > maxVideoNoteDuration) { fail(); return; }
      detach();
      resolve(duration);
    };
    player.src = url;
    player.load();
  });
}
