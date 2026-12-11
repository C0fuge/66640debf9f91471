"""Inspect a bounded recorder MP4 without reopening its original file.

The accepted capture layout is one self-contained AVC/AAC-LC fragmented MP4
with untransformed square video, complete sample runs, and no external tracks.
"""
from dataclasses import dataclass, field
from fractions import Fraction
from math import ceil
from struct import unpack

MAX_ROUND_VIDEO_BYTES = 32 * 1024 * 1024
MAX_ROUND_VIDEO_SECONDS = 60
MAX_EDGE = 640
MAX_BOXES = 4096
MAX_SAMPLES = 12_000
MAX_NALS_PER_SAMPLE = 64
_BRANDS = {b"isom", b"iso2", b"iso5", b"iso6", b"mp41", b"mp42"}


class RoundVideoError(ValueError):
    """The provided audio/video is outside the original recorder profile."""


def _invalid():
    raise RoundVideoError("Unsupported or incomplete square AVC/AAC recording.")


@dataclass(frozen=True)
class RoundVideoMetadata:
    duration_ms: int
    duration_seconds: int
    width: int
    height: int


@dataclass(frozen=True)
class _Box:
    kind: bytes
    start: int
    body: int
    end: int


@dataclass
class _Track:
    id: int
    codec: bytes
    scale: int
    width: int = 0
    height: int = 0
    defaults: tuple = (0, 0)
    presented: list = field(default_factory=list)
    next_decode: int | None = None

    def extent(self):
        points = sorted(self.presented)
        if not points or points[0][0] < 0:
            _invalid()
        begin, end = points[0]
        for start, finish in points[1:]:
            if start != end:
                _invalid()
            end = finish
        return Fraction(begin, self.scale), Fraction(end, self.scale)


class _Bits:
    def __init__(self, source):
        self.value = int.from_bytes(source, "big")
        self.remaining = 8 * len(source)

    def get(self, width):
        self.remaining -= width
        if self.remaining < 0:
            _invalid()
        return (self.value >> self.remaining) & ((1 << width) - 1)

    def ue(self):
        zeros = 0
        while not self.get(1):
            zeros += 1
            if zeros > 20:
                _invalid()
        return (1 << zeros) - 1 + self.get(zeros)

    def se(self):
        value = self.ue()
        return (value + 1) // 2 if value & 1 else -(value // 2)


def _sps_shape(nal):
    if not 4 <= len(nal) <= 1024 or nal[0] & 0x9f != 7:
        _invalid()
    bits = _Bits(nal[1:].replace(b"\x00\x00\x03", b"\x00\x00"))
    profile = bits.get(8)
    bits.get(16)  # Constraints and level.
    bits.ue()  # Parameter-set ID.
    if profile in (100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135):
        # The recorder profile is progressive 8-bit 4:2:0.
        if bits.ue() != 1 or bits.ue() != 0 or bits.ue() != 0:
            _invalid()
        bits.get(1)
        if bits.get(1):
            for index in range(8):
                if bits.get(1):
                    last = next_value = 8
                    for _ in range(16 if index < 6 else 64):
                        if next_value:
                            next_value = (last + bits.se()) % 256
                        last = next_value or last
    elif profile not in (66, 77, 88):
        _invalid()
    if bits.ue() > 12:
        _invalid()
    order = bits.ue()
    if order == 0:
        if bits.ue() > 12:
            _invalid()
    elif order == 1:
        bits.get(1)
        bits.se()
        bits.se()
        cycle = bits.ue()
        if cycle > 255:
            _invalid()
        for _ in range(cycle):
            bits.se()
    elif order != 2:
        _invalid()
    bits.ue()  # Reference frames.
    bits.get(1)
    width = 16 * (bits.ue() + 1)
    height = 16 * (bits.ue() + 1)
    if max(width, height) > MAX_EDGE or bits.get(1) != 1:
        _invalid()
    bits.get(1)
    if bits.get(1):
        left, right, top, bottom = (bits.ue() for _ in range(4))
        width -= 2 * (left + right)
        height -= 2 * (top + bottom)
    return width, height


def _avcc(data, shape):
    if not 10 <= len(data) <= 4096 or data[0] != 1 or data[4] != 255 or data[5] != 225:
        _invalid()
    offset = 6

    def nal(expected):
        nonlocal offset
        if offset + 2 > len(data):
            _invalid()
        length = int.from_bytes(data[offset:offset + 2], "big")
        offset += 2
        if not 1 <= length <= 1024 or offset + length > len(data) or data[offset] & 0x9f != expected:
            _invalid()
        value = data[offset:offset + length]
        offset += length
        return value

    sps = nal(7)
    if sps[1:4] != data[1:4] or _sps_shape(sps) != shape or offset >= len(data) or data[offset] != 1:
        _invalid()
    offset += 1
    nal(8)
    if data[offset:] not in (b"", b"\xfd\xf8\xf8\x00"):
        _invalid()


def _descriptor(data, start, end):
    if start >= end:
        _invalid()
    tag = data[start]
    start += 1
    length = 0
    for _ in range(4):
        if start >= end:
            _invalid()
        value = data[start]
        start += 1
        length = length * 128 + (value & 127)
        if not value & 128:
            if length > end - start:
                _invalid()
            return tag, start, start + length
    _invalid()


def _aac(data, rate):
    if not 4 < len(data) <= 256 or data[:4] != bytes(4):
        _invalid()
    tag, start, end = _descriptor(data, 4, len(data))
    if tag != 3 or end != len(data) or end - start < 3 or data[start + 2] & 0xe0:
        _invalid()
    tag, decoder, decoder_end = _descriptor(data, start + 3, end)
    if tag != 4 or decoder_end - decoder < 13 or data[decoder] != 0x40 or data[decoder + 1] >> 2 != 5:
        _invalid()
    tag, config, config_end = _descriptor(data, decoder + 13, decoder_end)
    if tag != 5 or config_end != decoder_end or not 2 <= config_end - config <= 5:
        _invalid()
    tag, sl, sl_end = _descriptor(data, decoder_end, end)
    if tag != 6 or sl_end != end or data[sl:sl_end] != b"\x02":
        _invalid()
    bits = _Bits(data[config:config_end])
    rates = (96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350)
    object_type, sample_rate, channels = bits.get(5), bits.get(4), bits.get(4)
    if (object_type != 2 or sample_rate >= len(rates) or rates[sample_rate] != rate
            or channels not in (1, 2) or bits.get(3) != 0):
        _invalid()
    if bits.remaining and (bits.get(11) != 0x2b7 or bits.get(5) != 5 or bits.get(1) != 0 or bits.get(bits.remaining)):
        _invalid()


class _Movie:
    def __init__(self, stream, size):
        self.stream, self.size = stream, size
        self.box_count = self.sample_count = 0

    def read(self, offset, length, end):
        if offset < 0 or length < 0 or offset + length > end:
            _invalid()
        self.stream.seek(offset)
        data = self.stream.read(length)
        if len(data) != length:
            _invalid()
        return data

    def u32(self, offset, end):
        return unpack(">I", self.read(offset, 4, end))[0]

    def boxes(self, start, end):
        while start < end:
            self.box_count += 1
            if self.box_count > MAX_BOXES:
                _invalid()
            length, kind = unpack(">I4s", self.read(start, 8, end))
            header = 8
            if length == 1:
                length, = unpack(">Q", self.read(start + 8, 8, end))
                header = 16
            if length < header or length > end - start:
                _invalid()
            yield _Box(kind, start, start + header, start + length)
            start += length

    def children(self, box, required, optional=()):
        result = {}
        for child in self.boxes(box.body, box.end):
            if child.kind in result or (child.kind not in required and child.kind not in optional):
                _invalid()
            result[child.kind] = child
        if not all(name in result for name in required):
            _invalid()
        return result

    def payload(self, box, maximum):
        size = box.end - box.body
        if size > maximum:
            _invalid()
        return self.read(box.body, size, box.end)

    def setup_track(self, track):
        parts = self.children(track, (b"tkhd", b"mdia"), (b"udta",))
        header = self.payload(parts[b"tkhd"], 96)
        if not header or header[0] not in (0, 1) or not header[3] & 1:
            _invalid()
        version = header[0]
        extra = 12 * version
        if len(header) != 84 + extra:
            _invalid()
        number, = unpack(">I", header[12 + 8 * version:16 + 8 * version])
        matrix = unpack(">9I", header[40 + extra:76 + extra])
        if not number or matrix != (65536, 0, 0, 0, 65536, 0, 0, 0, 1 << 30):
            _invalid()
        width, height = unpack(">II", header[-8:])
        media = self.children(parts[b"mdia"], (b"mdhd", b"hdlr", b"minf"))
        times = self.payload(media[b"mdhd"], 36)
        if len(times) not in (24, 36) or times[0] not in (0, 1) or len(times) != 24 + 12 * times[0]:
            _invalid()
        start = 12 + 8 * times[0]
        scale = int.from_bytes(times[start:start + 4], "big")
        if not 1 <= scale <= 1_000_000:
            _invalid()
        handler = self.read(media[b"hdlr"].body + 8, 4, media[b"hdlr"].end)
        if handler == b"vide":
            if width != height or width & 65535 or not 1 <= width >> 16 <= MAX_EDGE:
                _invalid()
        elif handler != b"soun" or width or height:
            _invalid()

        info = self.children(media[b"minf"], (b"vmhd" if handler == b"vide" else b"smhd", b"dinf", b"stbl"))
        reference = self.children(info[b"dinf"], (b"dref",))[b"dref"]
        if self.read(reference.body, 8, reference.end) != b"\x00\x00\x00\x00\x00\x00\x00\x01":
            _invalid()
        links = list(self.boxes(reference.body + 8, reference.end))
        if len(links) != 1 or links[0].kind != b"url " or self.payload(links[0], 4) != b"\x00\x00\x00\x01":
            _invalid()
        table = self.children(info[b"stbl"], (b"stsd", b"stts", b"stsc", b"stsz"),
                              (b"stco", b"co64", b"ctts", b"stss", b"sdtp"))
        if (b"stco" in table) == (b"co64" in table):
            _invalid()
        for name, box in table.items():
            if name != b"stsd":
                width_hint = 12 if name == b"stsz" else 4 if name == b"sdtp" else 8
                if self.payload(box, width_hint) != bytes(width_hint):
                    _invalid()
        descriptions = table[b"stsd"]
        if self.read(descriptions.body, 8, descriptions.end) != b"\x00\x00\x00\x00\x00\x00\x00\x01":
            _invalid()
        entries = list(self.boxes(descriptions.body + 8, descriptions.end))
        if len(entries) != 1:
            _invalid()
        entry = entries[0]
        if self.read(entry.body, 8, entry.end) != b"\x00\x00\x00\x00\x00\x00\x00\x01":
            _invalid()
        if handler == b"vide" and entry.kind == b"avc1":
            shape = (width >> 16, height >> 16)
            if unpack(">HH", self.read(entry.body + 24, 4, entry.end)) != shape:
                _invalid()
            props = self.children(_Box(entry.kind, entry.start, entry.body + 78, entry.end),
                                  (b"avcC",), (b"pasp", b"colr", b"btrt"))
            if b"pasp" in props:
                aspect = self.payload(props[b"pasp"], 8)
                if len(aspect) != 8 or aspect[:4] != aspect[4:] or aspect[:4] == bytes(4):
                    _invalid()
            _avcc(self.payload(props[b"avcC"], 4096), shape)
            return _Track(number, entry.kind, scale, *shape)
        if handler == b"soun" and entry.kind == b"mp4a":
            version = self.read(entry.body + 8, 2, entry.end)
            rate = self.u32(entry.body + 24, entry.end)
            if version != bytes(2) or rate & 65535 or rate >> 16 != scale:
                _invalid()
            props = self.children(_Box(entry.kind, entry.start, entry.body + 28, entry.end), (b"esds",), (b"btrt",))
            _aac(self.payload(props[b"esds"], 256), scale)
            return _Track(number, entry.kind, scale)
        _invalid()

    def setup(self, movie):
        tracks = {}
        parts = {}
        for box in self.boxes(movie.body, movie.end):
            if box.kind == b"trak":
                if len(tracks) >= 2:
                    _invalid()
                track = self.setup_track(box)
                if track.id in tracks:
                    _invalid()
                tracks[track.id] = track
            elif box.kind in (b"mvhd", b"mvex", b"udta") and box.kind not in parts:
                parts[box.kind] = box
            else:
                _invalid()
        if {track.codec for track in tracks.values()} != {b"avc1", b"mp4a"} or not {b"mvhd", b"mvex"} <= parts.keys():
            _invalid()
        ext = parts[b"mvex"]
        seen = set()
        for box in self.boxes(ext.body, ext.end):
            if box.kind == b"mehd":
                continue
            fields = self.payload(box, 24)
            if box.kind != b"trex" or len(fields) != 24:
                _invalid()
            flags, track_id, description, duration, size, _ = unpack(">6I", fields)
            if flags or track_id not in tracks or track_id in seen or description != 1:
                _invalid()
            tracks[track_id].defaults = duration, size
            seen.add(track_id)
        if seen != tracks.keys():
            _invalid()
        return tracks

    def video_sample(self, start, end, track, first):
        at = start
        visual = keyframe = False
        for _ in range(MAX_NALS_PER_SAMPLE):
            if at == end:
                if visual and (keyframe or not first):
                    return
                break
            length = self.u32(at, end)
            at += 4
            if not length or length > end - at:
                break
            head = self.read(at, 1, end)[0]
            kind = head & 31
            if head >= 128 or kind not in (1, 5, 6, 7, 8, 9, 10, 11, 12):
                break
            if kind == 7 and (length > 1024 or _sps_shape(self.read(at, length, end)) != (track.width, track.height)):
                break
            visual |= kind in (1, 5)
            keyframe |= kind == 5
            at += length
        _invalid()

    def fragment_track(self, fragment, tracks, moof, payload, seen):
        parts = self.children(fragment, (b"tfhd", b"tfdt", b"trun"))
        header = parts[b"tfhd"]
        flags, number = unpack(">II", self.read(header.body, 8, header.end))
        if flags & ~0x02003b or number not in tracks or number in seen:
            _invalid()
        track = tracks[number]
        cursor = header.body + 8
        if flags & 1:
            if flags & 0x020000 or int.from_bytes(self.read(cursor, 8, header.end), "big") != moof.start:
                _invalid()
            cursor += 8
        elif seen and not flags & 0x020000:
            _invalid()
        if flags & 2:
            if self.u32(cursor, header.end) != 1:
                _invalid()
            cursor += 4
        duration, size = track.defaults
        if flags & 8:
            duration = self.u32(cursor, header.end)
            cursor += 4
        if flags & 16:
            size = self.u32(cursor, header.end)
            cursor += 4
        if flags & 32:
            cursor += 4
        if cursor != header.end:
            _invalid()

        decode = self.payload(parts[b"tfdt"], 12)
        if (len(decode) not in (8, 12) or decode[0:4] not in (b"\x00\x00\x00\x00", b"\x01\x00\x00\x00")
                or len(decode) != 8 + 4 * decode[0]):
            _invalid()
        time = int.from_bytes(decode[4:], "big")
        if time > track.scale * (MAX_ROUND_VIDEO_SECONDS + 1) or (
                time > track.scale if track.next_decode is None else time != track.next_decode):
            _invalid()

        run = parts[b"trun"]
        full, count, offset = unpack(">IIi", self.read(run.body, 12, run.end))
        version, flags = full >> 24, full & 0xffffff
        if version not in (0, 1) or flags & ~0xf05 or not flags & 1 or flags & 4 and flags & 0x400 or not count:
            _invalid()
        position = moof.start + offset
        if not payload.body <= position < payload.end:
            _invalid()
        self.sample_count += count
        if self.sample_count > MAX_SAMPLES:
            _invalid()
        cursor = run.body + 12 + (4 if flags & 4 else 0)
        stride = 4 * ((flags >> 8) & 15).bit_count()
        if cursor + count * stride != run.end:
            _invalid()
        data = iter(unpack(">" + "I" * (count * stride // 4), self.read(cursor, count * stride, run.end)))
        start = position
        for _ in range(count):
            span = next(data) if flags & 0x100 else duration
            length = next(data) if flags & 0x200 else size
            if flags & 0x400:
                next(data)
            composition = next(data) if flags & 0x800 else 0
            if version and composition & 0x80000000:
                composition -= 1 << 32
            if not 0 < span <= track.scale or not 0 < length <= payload.end - position or abs(composition) > track.scale:
                _invalid()
            if track.codec == b"avc1":
                self.video_sample(position, position + length, track, not track.presented)
            elif span > 1024:
                _invalid()
            track.presented.append((time + composition, time + composition + span))
            time += span
            position += length
        track.next_decode = time
        seen.add(number)
        return start, position

    def fragment(self, moof, payload, tracks, sequence):
        marker = None
        fragments = []
        for box in self.boxes(moof.body, moof.end):
            if box.kind == b"mfhd" and marker is None:
                marker = self.payload(box, 8)
            elif box.kind == b"traf" and len(fragments) < len(tracks):
                fragments.append(box)
            else:
                _invalid()
        if marker != sequence.to_bytes(8, "big") or not fragments:
            _invalid()
        seen = set()
        ranges = sorted(self.fragment_track(box, tracks, moof, payload, seen) for box in fragments)
        end = payload.body
        for start, finish in ranges:
            if start != end:
                _invalid()
            end = finish
        if end != payload.end:
            _invalid()

    def inspect(self):
        roots = self.boxes(0, self.size)
        file_type = next(roots, None)
        if file_type is None or file_type.kind != b"ftyp":
            _invalid()
        brands = self.payload(file_type, 128)
        if len(brands) < 12 or len(brands) % 4 or brands[:4] not in _BRANDS:
            _invalid()
        tracks = None
        sequence = 0
        for box in roots:
            if box.kind == b"moov" and tracks is None:
                tracks = self.setup(box)
            elif box.kind == b"moof" and tracks is not None:
                payload = next(roots, None)
                if payload is None or payload.kind != b"mdat":
                    _invalid()
                sequence += 1
                self.fragment(box, payload, tracks, sequence)
            elif box.kind not in (b"free", b"skip", b"mfra"):
                _invalid()
        if tracks is None or not sequence:
            _invalid()
        video = next(track for track in tracks.values() if track.codec == b"avc1")
        audio = next(track for track in tracks.values() if track.codec == b"mp4a")
        start, end = video.extent()
        audio_start, audio_end = audio.extent()
        duration = end - start
        if (not 0 < duration <= MAX_ROUND_VIDEO_SECONDS or abs(start - audio_start) > Fraction(1, 4)
                or abs(end - audio_end) > Fraction(1, 4)):
            _invalid()
        return RoundVideoMetadata(ceil(duration * 1000), ceil(duration), video.width, video.height)


def round_video_metadata(stream, size):
    """Return exact display and sample timing from an already-held seekable input."""
    if type(size) is not int or not 0 < size <= MAX_ROUND_VIDEO_BYTES:
        _invalid()
    try:
        return _Movie(stream, size).inspect()
    finally:
        stream.seek(0)
