// Recorder-specific WebM subset. No general Matroska import, lacing or track selection.
import { opusPacketSamples, unsupportedVoice, type TimedVoicePacket } from "./voiceOgg";

const EBML = 0x1a45dfa3;
const SEGMENT = 0x18538067;
const INFO = 0x1549a966;
const TRACKS = 0x1654ae6b;
const CLUSTER = 0x1f43b675;
const CUES = 0x1c53bb6b;
const TAGS = 0x1254c367;
const SEEK_HEAD = 0x114d9b74;
const SEGMENT_ELEMENTS = new Set([INFO, TRACKS, CLUSTER, CUES, TAGS, SEEK_HEAD]);
const TICK_NS = 1_000_000;
const SAMPLES_PER_TICK = 48;
const MAX_ELEMENTS = 2_000_000;
const MAX_METADATA = 1024 * 1024;
const MAX_TIMESTAMP = 0xffff_ffff; // Container clock origin is not part of the recording.
const MAX_PACKET_SAMPLES = 5760;
const MAX_OPUS_PACKET_BYTES = 65_024;

type Element = { id: number; start: number; end: number | null };
type Known = Element & { end: number };
type Track = { number: number; head: Known; preSkip: number };
type Block = { packet: TimedVoicePacket; timestamp: number; duration?: number; discard: number };

function unsignedMarker(byte: number): [number, number] {
  if (!byte) unsupportedVoice();
  const width = Math.clz32(byte) - 23;
  return [width, 0x80 >> (width - 1)];
}

function sized(element: Element): Known {
  if (element.end === null) unsupportedVoice();
  return element as Known;
}

function once(seen: Set<number>, id: number) {
  if (seen.has(id)) unsupportedVoice();
  seen.add(id);
}

function nsToSamples(ns: number): number {
  return Math.round(ns * SAMPLES_PER_TICK / TICK_NS);
}

class Webm {
  readonly view: DataView;
  private remaining = MAX_ELEMENTS;

  constructor(readonly bytes: Uint8Array) {
    this.view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  }

  private id(offset: number, end: number): [number, number] {
    if (offset >= end) unsupportedVoice();
    const [width] = unsignedMarker(this.bytes[offset]);
    if (width > 4 || offset + width > end) unsupportedVoice();
    let id = 0;
    for (let i = 0; i < width; i++) id = id * 256 + this.bytes[offset + i];
    return [id, width];
  }

  private vint(offset: number, end: number): [number | null, number] {
    if (offset >= end) unsupportedVoice();
    const first = this.bytes[offset];
    const [width, marker] = unsignedMarker(first);
    if (offset + width > end) unsupportedVoice();
    let value = first & (marker - 1);
    let unknown = value === marker - 1;
    for (let i = 1; i < width; i++) {
      const byte = this.bytes[offset + i];
      unknown &&= byte === 255;
      value = value * 256 + byte;
    }
    if (unknown) return [null, width];
    if (!Number.isSafeInteger(value)) unsupportedVoice();
    return [value, width];
  }

  element(offset: number, end: number): Element {
    if (--this.remaining < 0) unsupportedVoice();
    const [id, idWidth] = this.id(offset, end);
    const [size, sizeWidth] = this.vint(offset + idWidth, end);
    const start = offset + idWidth + sizeWidth;
    if (size !== null && size > end - start) unsupportedVoice();
    return { id, start, end: size === null ? null : start + size };
  }

  *children(parent: Known) {
    for (let offset = parent.start; offset < parent.end;) {
      const value = sized(this.element(offset, parent.end));
      yield value;
      offset = value.end;
    }
  }

  private integer(element: Known, maximum: number, signed = false): number {
    const width = element.end - element.start;
    if (width < 1 || width > 8) unsupportedVoice();
    let value = signed && this.bytes[element.start] >= 128 ? -1 : 0;
    for (let offset = element.start; offset < element.end; offset++) value = value * 256 + this.bytes[offset];
    if (!Number.isSafeInteger(value) || Math.abs(value) > maximum) unsupportedVoice();
    return value;
  }

  private text(element: Known, expected: string): boolean {
    const length = element.end - element.start;
    if (length !== expected.length && !(length === expected.length + 1 && this.bytes[element.end - 1] === 0)) return false;
    return [...expected].every((letter, index) => this.bytes[element.start + index] === letter.charCodeAt(0));
  }

  private skip(element: Known) {
    if (element.end - element.start > MAX_METADATA) unsupportedVoice();
  }

  header(header: Known) {
    const seen = new Set<number>();
    for (const element of this.children(header)) {
      once(seen, element.id);
      switch (element.id) {
        case 0x4282: if (!this.text(element, "webm")) unsupportedVoice(); break;
        case 0x4286:
        case 0x42f7: if (this.integer(element, 1) !== 1) unsupportedVoice(); break;
        case 0x42f2: if (this.integer(element, 4) !== 4) unsupportedVoice(); break;
        case 0x42f3: if (this.integer(element, 8) !== 8) unsupportedVoice(); break;
        case 0x4287:
        case 0x4285: if (this.integer(element, 4) < 1) unsupportedVoice(); break;
        default: unsupportedVoice();
      }
    }
    if (!seen.has(0x4282)) unsupportedVoice();
  }

  private info(info: Known) {
    const seen = new Set<number>();
    for (const element of this.children(info)) {
      once(seen, element.id);
      switch (element.id) {
        case 0x2ad7b1: if (this.integer(element, TICK_NS) !== TICK_NS) unsupportedVoice(); break;
        case 0x4489: // The recorder's duration is descriptive; audio packets prove the duration.
        case 0x4d80:
        case 0x5741:
        case 0x4461: this.skip(element); break;
        default: unsupportedVoice();
      }
    }
  }

  private audio(audio: Known): number {
    const seen = new Set<number>();
    let channels = 1;
    for (const element of this.children(audio)) {
      once(seen, element.id);
      switch (element.id) {
        case 0xb5: {
          const width = element.end - element.start;
          const rate = width === 4 ? this.view.getFloat32(element.start)
            : width === 8 ? this.view.getFloat64(element.start) : 0;
          if (rate !== 48000) unsupportedVoice();
          break;
        }
        case 0x9f: channels = this.integer(element, 2); break;
        case 0x6264: if (this.integer(element, 64) < 1) unsupportedVoice(); break;
        default: unsupportedVoice();
      }
    }
    if (!seen.has(0xb5) || channels < 1) unsupportedVoice();
    return channels;
  }

  private track(tracks: Known): Track {
    const entries = this.children(tracks);
    const first = entries.next().value;
    if (!first || first.id !== 0xae || !entries.next().done) unsupportedVoice();
    const seen = new Set<number>();
    let number = 0, codecDelay = 0, channels = 0;
    let head: Known | undefined;
    for (const element of this.children(first)) {
      once(seen, element.id);
      switch (element.id) {
        case 0xd7: number = this.integer(element, 126); break;
        case 0x83: if (this.integer(element, 2) !== 2) unsupportedVoice(); break;
        case 0x86: if (!this.text(element, "A_OPUS")) unsupportedVoice(); break;
        case 0xe1: channels = this.audio(element); break;
        case 0x63a2: head = element; break;
        case 0x56aa: codecDelay = this.integer(element, 120 * TICK_NS); break;
        case 0x56bb: this.integer(element, 120 * TICK_NS); break;
        case 0x23e383: this.integer(element, 120 * TICK_NS); break;
        case 0x73c5: if (element.end - element.start < 1 || element.end - element.start > 8) unsupportedVoice(); break;
        case 0xb9: if (this.integer(element, 1) !== 1) unsupportedVoice(); break;
        case 0x88:
        case 0x55aa:
        case 0x9c: this.integer(element, 1); break;
        case 0x536e:
        case 0x22b59c: this.skip(element); break;
        default: unsupportedVoice();
      }
    }
    if (!number || !head || !seen.has(0x83) || !seen.has(0x86) || head.end - head.start !== 19
      || !this.text({ ...head, end: head.start + 8 }, "OpusHead") || this.bytes[head.start + 8] !== 1
      || this.bytes[head.start + 9] !== channels || !channels || this.bytes[head.start + 18] !== 0) unsupportedVoice();
    const preSkip = this.view.getUint16(head.start + 10, true);
    if (nsToSamples(codecDelay) !== preSkip) unsupportedVoice();
    return { number, head, preSkip };
  }

  private block(element: Known, track: Track, clusterTime: number, duration?: number, discard = 0): Block {
    const [trackNumber, width] = this.vint(element.start, element.end);
    const payload = element.start + width + 3;
    if (trackNumber !== track.number || payload >= element.end || element.end - payload > MAX_OPUS_PACKET_BYTES) unsupportedVoice();
    const flags = this.bytes[payload - 1];
    if (element.id === 0xa3 ? (flags & ~0x80) !== 0 : flags !== 0) unsupportedVoice();
    const timestamp = clusterTime + this.view.getInt16(payload - 3);
    if (timestamp < 0 || timestamp > MAX_TIMESTAMP) unsupportedVoice();
    const samples = opusPacketSamples(this.bytes, payload, element.end);
    if (discard >= samples) unsupportedVoice();
    return { packet: { start: payload, end: element.end, samples }, timestamp, duration, discard };
  }

  private group(group: Known, track: Track, clusterTime: number): Block {
    const seen = new Set<number>();
    let block: Known | undefined, duration: number | undefined, discard = 0;
    for (const element of this.children(group)) {
      once(seen, element.id);
      switch (element.id) {
        case 0xa1: block = element; break;
        case 0x9b: duration = this.integer(element, 120); break;
        case 0x75a2: {
          const padding = this.integer(element, 120 * TICK_NS, true);
          discard = nsToSamples(padding);
          if (padding < 0 || padding > 0 && !discard) unsupportedVoice();
          break;
        }
        default: unsupportedVoice();
      }
    }
    if (!block) unsupportedVoice();
    return this.block(block, track, clusterTime, duration, discard);
  }

  private cluster(cluster: Element, segmentEnd: number, track: Track, accept: (block: Block) => void): number {
    const end = cluster.end ?? segmentEnd;
    let offset = cluster.start, time: number | undefined;
    while (offset < end) {
      if (cluster.end === null && SEGMENT_ELEMENTS.has(this.id(offset, end)[0])) break;
      const element = sized(this.element(offset, end));
      offset = element.end;
      if (element.id === 0xe7) {
        if (time !== undefined) unsupportedVoice();
        time = this.integer(element, MAX_TIMESTAMP);
      } else if (element.id === 0xab || element.id === 0xa7) {
        this.integer(element, this.bytes.length);
      } else if (element.id === 0xec) {
        this.skip(element);
      } else {
        if (time === undefined) unsupportedVoice();
        if (element.id === 0xa3) accept(this.block(element, track, time));
        else if (element.id === 0xa0) accept(this.group(element, track, time));
        else unsupportedVoice();
      }
    }
    if (time === undefined) unsupportedVoice();
    return offset;
  }

  parse(maxSamples: number): { track: Track; packets: TimedVoicePacket[]; granule: number } {
    const header = sized(this.element(0, this.bytes.length));
    if (header.id !== EBML) unsupportedVoice();
    this.header(header);
    const segment = this.element(header.end, this.bytes.length);
    if (segment.id !== SEGMENT || segment.end !== null && segment.end !== this.bytes.length) unsupportedVoice();

    const packets: TimedVoicePacket[] = [];
    let track: Track | undefined, hasInfo = false;
    let samples = 0, discard = 0, firstTime = 0, previousTime = -1;
    let fullClock = true, trimmedClock = true;
    const accept = (block: Block) => {
      if (!track || discard) unsupportedVoice(); // Only the final packet may have end padding.
      const first = packets.length === 0;
      if (first) firstTime = block.timestamp;
      const elapsed = (block.timestamp - firstTime) * SAMPLES_PER_TICK;
      fullClock &&= Math.abs(elapsed - samples) <= SAMPLES_PER_TICK;
      // GStreamer may shorten the first block's declared/timestamp duration by CodecDelay.
      trimmedClock &&= Math.abs(elapsed - Math.max(0, samples - track.preSkip)) <= SAMPLES_PER_TICK;
      if ((!fullClock && !trimmedClock) || block.timestamp <= previousTime) unsupportedVoice();
      if (block.duration !== undefined) {
        const observed = block.duration * SAMPLES_PER_TICK;
        const full = block.packet.samples;
        const kept = full - block.discard - (first ? track.preSkip : 0);
        if (Math.abs(observed - full) > SAMPLES_PER_TICK && Math.abs(observed - kept) > SAMPLES_PER_TICK) unsupportedVoice();
      }
      previousTime = block.timestamp;
      samples += block.packet.samples;
      discard = block.discard;
      if (samples - track.preSkip > maxSamples + MAX_PACKET_SAMPLES) unsupportedVoice();
      packets.push(block.packet);
    };

    for (let offset = segment.start; offset < this.bytes.length;) {
      const element = this.element(offset, this.bytes.length);
      if (element.id === CLUSTER) {
        if (!track || !hasInfo) unsupportedVoice();
        offset = this.cluster(element, this.bytes.length, track, accept);
        continue;
      }
      const child = sized(element);
      offset = child.end;
      switch (child.id) {
        case INFO:
          if (hasInfo || packets.length) unsupportedVoice();
          this.info(child); hasInfo = true;
          break;
        case TRACKS:
          if (track) unsupportedVoice();
          track = this.track(child);
          break;
        case TAGS:
        case CUES:
        case SEEK_HEAD:
        case 0xec: this.skip(child); break;
        default: unsupportedVoice();
      }
    }
    const granule = samples - discard;
    if (!track || !packets.length || granule <= track.preSkip || granule - track.preSkip > maxSamples) unsupportedVoice();
    return { track, packets, granule };
  }
}

export function readWebmOpus(bytes: Uint8Array, maxSamples: number) {
  return new Webm(bytes).parse(maxSamples);
}
