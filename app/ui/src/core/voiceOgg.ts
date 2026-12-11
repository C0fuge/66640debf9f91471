// Ogg Opus mapping and packet framing per RFC 7845 and RFC 6716 section 3.
const MAX_FRAME_BYTES = 1275;
const MAX_PACKET_SAMPLES = 5760;
const MAX_PAGE_SEGMENTS = 255;
const PAGE_SAMPLE_TARGET = 48_000;

export function unsupportedVoice(): never {
  throw new Error("Unsupported or incomplete Opus recording.");
}

function packetFrameLength(bytes: Uint8Array, start: number, end: number): [number, number] {
  if (start >= end) unsupportedVoice();
  const first = bytes[start++];
  if (first < 252) return [first, start];
  if (start >= end) unsupportedVoice();
  return [first + 4 * bytes[start], start + 1];
}

/** Validate Opus framing and count the original decoded samples at 48 kHz. */
export function opusPacketSamples(bytes: Uint8Array, start: number, end: number): number {
  if (start >= end) unsupportedVoice();
  const toc = bytes[start++];
  const config = toc >> 3;
  const frameSamples = config < 12 ? [480, 960, 1920, 2880][config & 3]
    : config < 16 ? [480, 960][config & 1] : [120, 240, 480, 960][config & 3];
  const code = toc & 3;
  let frames = 1;
  let variable = false;
  if (code === 1 || code === 2) {
    frames = 2;
    variable = code === 2;
  } else if (code === 3) {
    if (start >= end) unsupportedVoice();
    const flags = bytes[start++];
    frames = flags & 0x3f;
    if (frames === 0 || frames * frameSamples > MAX_PACKET_SAMPLES) unsupportedVoice();
    variable = !!(flags & 0x80);
    if (flags & 0x40) {
      // A 255 byte contributes 254 bytes, followed by another length byte.
      let length: number;
      do {
        if (start >= end) unsupportedVoice();
        length = bytes[start++];
        end -= length === 255 ? 254 : length;
      } while (length === 255);
      if (start > end) unsupportedVoice();
    }
  }
  if (variable) {
    let used = 0;
    for (let index = 1; index < frames; index++) {
      const [length, next] = packetFrameLength(bytes, start, end);
      used += length;
      start = next;
    }
    const last = end - start - used;
    if (last < 0 || last > MAX_FRAME_BYTES) unsupportedVoice();
  } else {
    const payload = end - start;
    if (payload % frames !== 0 || payload / frames > MAX_FRAME_BYTES) unsupportedVoice();
  }
  return frameSamples * frames;
}

type Packet = { start: number; end: number };
export type TimedVoicePacket = Packet & { samples: number };

const crcTable = Uint32Array.from({ length: 256 }, (_, value) => {
  let crc = value << 24;
  for (let bit = 0; bit < 8; bit++) crc = (crc << 1) ^ (crc & 0x80000000 ? 0x04c11db7 : 0);
  return crc >>> 0;
});

type AudioPage = { first: number; last: number; laces: number; size: number; granule: number };
const pageHeaderSize = 27;
const serial = 0x43484f50;
const vendor = new TextEncoder().encode("Contact Hub");

function packetTags(): Uint8Array {
  const bytes = new Uint8Array(16 + vendor.length);
  bytes.set([79, 112, 117, 115, 84, 97, 103, 115]);
  new DataView(bytes.buffer).setUint32(8, vendor.length, true);
  bytes.set(vendor, 12);
  return bytes; // No user comments or input metadata.
}

function writePage(output: Uint8Array, offset: number, sequence: number, flags: number, granule: number,
  laces: number, source: Uint8Array, packets: readonly Packet[], first: number, last: number): number {
  const view = new DataView(output.buffer, output.byteOffset + offset);
  output.set([79, 103, 103, 83, 0, flags], offset);
  view.setUint32(6, granule, true); // Bounded 48 kHz position, high word stays zero.
  view.setUint32(14, serial, true);
  view.setUint32(18, sequence, true);
  output[offset + 26] = laces;
  let table = offset + pageHeaderSize;
  let end = table + laces;
  for (let index = first; index < last; index++) {
    const packet = packets[index];
    let length = packet.end - packet.start;
    while (length >= 255) {
      output[table++] = 255;
      length -= 255;
    }
    output[table++] = length; // Includes the zero terminator for an exact multiple of 255.
    output.set(source.subarray(packet.start, packet.end), end);
    end += packet.end - packet.start;
  }
  let crc = 0;
  for (let index = offset; index < end; index++) {
    crc = (crc << 8) ^ crcTable[((crc >>> 24) ^ output[index]) & 255];
  }
  view.setUint32(22, crc >>> 0, true);
  return end;
}

export function packOggOpus(source: Uint8Array, head: Packet, packets: readonly TimedVoicePacket[],
  endGranule: number, maxBytes: number): Uint8Array<ArrayBuffer> {
  const tags = packetTags();
  let total = 2 * (pageHeaderSize + 1) + head.end - head.start + tags.length;
  const pages: AudioPage[] = [];
  let page: AudioPage = { first: 0, last: 0, laces: 0, size: pageHeaderSize, granule: 0 };
  let samples = 0, pageStart = 0;
  function finish() {
    pages.push(page);
    total += page.size;
    if (total > maxBytes) unsupportedVoice();
  }
  for (const [index, packet] of packets.entries()) {
    const length = packet.end - packet.start;
    const laces = Math.floor(length / 255) + 1;
    if (laces > MAX_PAGE_SEGMENTS) unsupportedVoice();
    if (page.laces + laces > MAX_PAGE_SEGMENTS ||
      page.last > page.first && samples - pageStart + packet.samples > PAGE_SAMPLE_TARGET) {
      finish();
      pageStart = samples;
      page = { first: index, last: index, laces: 0, size: pageHeaderSize, granule: 0 };
    }
    samples += packet.samples;
    page.last = index + 1;
    page.laces += laces;
    page.size += laces + length;
    page.granule = samples;
  }
  page.granule = endGranule;
  finish();

  const output = new Uint8Array(total);
  let offset = writePage(output, 0, 0, 2, 0, 1, source, [head], 0, 1);
  offset = writePage(output, offset, 1, 0, 0, 1, tags, [{ start: 0, end: tags.length }], 0, 1);
  for (const [index, page] of pages.entries()) {
    offset = writePage(output, offset, index + 2, index === pages.length - 1 ? 4 : 0,
      page.granule, page.laces, source, packets, page.first, page.last);
  }
  return output;
}
