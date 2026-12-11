import { strict as assert } from "node:assert";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { remuxWebmOpus } from "../src/core/voiceRecording";

const recordings = [
  // Real GTK mock capture device, WebKitGTK 2.54.4 / GStreamer 1.28.9.
  { name: "webkitgtk", file: "webkitgtk-synthetic-mic.webm", channels: 1, preSkip: 312, samples: 29_187 },
  // Chromium 156 fake media device, one and two channels respectively. All
  // captures use MediaRecorder(audio/webm;codecs=opus), 32 kbps, 250 ms timeslice.
  { name: "chromium", file: "chromium-synthetic-mic.webm", channels: 1, preSkip: 0, samples: 28_800 },
  { name: "chromium stereo", file: "chromium-stereo-synthetic-mic.webm", channels: 2, preSkip: 0, samples: 28_800 },
];
const fixture = (file: string) => readFileSync(new URL("./fixtures/voice-recordings/" + file, import.meta.url));

function readPages(bytes: Uint8Array) {
  const ogg = Buffer.from(bytes);
  const pages: { flags: number; granule: number; packets: Buffer[] }[] = [];
  let serial: number | undefined;
  for (let offset = 0; offset < ogg.length;) {
    assert.equal(ogg.toString("ascii", offset, offset + 4), "OggS");
    assert.equal(ogg[offset + 4], 0);
    const pageSerial = ogg.readUInt32LE(offset + 14);
    if (serial === undefined) serial = pageSerial;
    assert.equal(pageSerial, serial);
    assert.equal(ogg.readUInt32LE(offset + 18), pages.length);
    const laces = ogg[offset + 26];
    let cursor = offset + 27 + laces, packetStart = cursor;
    const packets = [];
    for (let index = 0; index < laces; index++) {
      const length = ogg[offset + 27 + index];
      cursor += length;
      if (length < 255) {
        packets.push(ogg.subarray(packetStart, cursor));
        packetStart = cursor;
      }
    }
    assert.equal(packetStart, cursor);
    assert.ok(cursor <= ogg.length);
    // Bitwise reference CRC, independent of production's lookup table.
    let crc = 0;
    for (let index = offset; index < cursor; index++) {
      const byte = index >= offset + 22 && index < offset + 26 ? 0 : ogg[index];
      crc ^= byte << 24;
      for (let bit = 0; bit < 8; bit++) crc = (crc << 1) ^ (crc & 0x80000000 ? 0x04c11db7 : 0);
    }
    assert.equal(crc >>> 0, ogg.readUInt32LE(offset + 22));
    pages.push({ flags: ogg[offset + 5], granule: Number(ogg.readBigUInt64LE(offset + 6)), packets });
    offset = cursor;
  }
  assert.equal(pages[0].flags, 2);
  assert.equal(pages[0].granule, 0);
  assert.equal(pages[0].packets.length, 1);
  assert.equal(pages[1].flags, 0);
  assert.equal(pages[1].granule, 0);
  assert.equal(pages[1].packets[0].subarray(0, 8).toString("ascii"), "OpusTags");
  assert.ok(pages.slice(1, -1).every(page => page.flags === 0));
  assert.equal(pages.at(-1)?.flags, 4);
  return pages;
}

for (const recording of recordings) {
  test(`repackages exact ${recording.name} synthetic microphone timing and headers`, () => {
    const source = fixture(recording.file);
    // A view starting at a nonzero offset is also a complete input.
    const input = Buffer.concat([Buffer.of(1, 2), source, Buffer.of(3)]).subarray(2, 2 + source.length);
    const { bytes, durationMs } = remuxWebmOpus(input);
    const pages = readPages(bytes);
    const expectedHead = source.indexOf("OpusHead");
    assert.ok(expectedHead >= 0);
    assert.deepEqual(pages[0].packets[0], source.subarray(expectedHead, expectedHead + 19));
    assert.equal(pages[0].packets[0][9], recording.channels);
    assert.equal(pages[0].packets[0].readUInt16LE(10), recording.preSkip);
    assert.equal(pages.at(-1)?.granule, recording.samples + recording.preSkip);
    assert.equal(durationMs, Math.ceil(recording.samples / 48));
    assert.ok(!Buffer.from(bytes).includes("Mock"));
  });
}

test("actual synthetic microphone captures decode to identical PCM after remux", { skip: !process.env.CH_TEST_FFMPEG }, () => {
  function pcm(bytes: Uint8Array) {
    return execFileSync(process.env.CH_TEST_FFMPEG!, ["-v", "error", "-i", "pipe:0",
      "-map", "0:a:0", "-c:a", "pcm_s16le", "-f", "s16le", "pipe:1"], { input: bytes });
  }
  for (const recording of recordings) {
    const source = fixture(recording.file);
    const original = pcm(source);
    assert.equal(original.length, recording.samples * recording.channels * 2);
    assert.ok(original.some(value => value !== 0), recording.name);
    assert.deepEqual(pcm(remuxWebmOpus(source).bytes), original, recording.name);
  }
});

test("rejects foreign containers, corrupt tracks, time gaps, lacing and nonfinal trimming", () => {
  const chrome = fixture(recordings[1].file);
  const webkit = fixture(recordings[0].file);
  function mutate(source: Buffer, sequence: Buffer, offset: number, byte: number) {
    const at = source.indexOf(sequence);
    assert.ok(at >= 0);
    const result = Buffer.from(source);
    result[at + offset] = byte;
    return result;
  }
  const bytes = (hex: string) => Buffer.from(hex, "hex");
  const invalid = [
    new Uint8Array(),
    new Uint8Array(32 * 1024 * 1024 + 1),
    bytes("00000018667479706d7034320000000069736f6d6d703432"), // MP4 mislabelled as Ogg/WebM.
    Buffer.concat([chrome, chrome]),
    chrome.subarray(0, -1),
    mutate(chrome, Buffer.from("webm"), 0, 0x6d),
    mutate(chrome, Buffer.from("A_OPUS"), 2, 0x56),
    mutate(chrome, Buffer.from("OpusHead"), 18, 1),
    mutate(chrome, bytes("a38c81003c80"), 4, 0x50),
    mutate(chrome, bytes("a38c81003c80"), 5, 0x84),
    mutate(chrome, bytes("a38c81003c80fb03"), 7, 0),
    mutate(webkit, bytes("56aa83632ea0"), 3, 0x60),
    mutate(webkit, bytes("75a28352f83c"), 3, 0xd2),
    // A second Cluster follows the final positive WebKit DiscardPadding.
    Buffer.concat([webkit, chrome.subarray(chrome.lastIndexOf(bytes("1f43b675")))]),
  ];
  for (const [index, value] of invalid.entries()) {
    assert.throws(() => remuxWebmOpus(value), /Unsupported or incomplete Opus recording/, `malformed case ${index}`);
  }
});

test("accepts exactly 900 seconds and rejects one additional Opus frame", () => {
  const chrome = fixture(recordings[1].file);
  const header = chrome.subarray(0, chrome.indexOf(Buffer.from("1f43b675", "hex")));
  function build(frames: number) {
    const clusters = [];
    const size = 250; // Five seconds per synthetic Cluster.
    for (let first = 0; first < frames; first += size) {
      const timestamp = first * 20;
      const cluster = Buffer.alloc(17 + 7 * Math.min(size, frames - first));
      cluster.set([0x1f, 0x43, 0xb6, 0x75, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xe7, 0x83]);
      cluster.writeUIntBE(timestamp, 14, 3);
      for (let offset = 17, time = 0; offset < cluster.length; offset += 7, time += 20) {
        cluster.set([0xa3, 0x85, 0x81, time >> 8, time & 255, 0x80, 0xf8], offset);
      }
      clusters.push(cluster);
    }
    return Buffer.concat([header, ...clusters]);
  }
  const exact = remuxWebmOpus(build(45_000));
  assert.equal(exact.durationMs, 900_000);
  const pages = readPages(exact.bytes);
  assert.equal(pages.at(-1)?.granule, 900 * 48_000);
  assert.throws(() => remuxWebmOpus(build(45_001)), /Unsupported or incomplete Opus recording/);
});
