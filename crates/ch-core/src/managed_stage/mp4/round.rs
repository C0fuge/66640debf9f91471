//! Recorded video notes use AVC/AAC fragmented MP4. Inspect the literal sample
//! tables and media ranges before the protected stage is written.
use super::{Atom, Reader};
use crate::managed_stage::{Error, RecordingKind, Result};
use std::fs::File;

const INVALID: Error = Error::InvalidVideoNote;
const MAX_ATOMS: usize = 4096;
const MAX_SAMPLES: usize = 12_000;
const AVC: [u8; 4] = *b"avc1";

fn only(atoms: &[Atom], kind: &[u8; 4]) -> Option<Atom> {
    let mut matching = atoms.iter().filter(|atom| &atom.kind == kind);
    let first = *matching.next()?;
    matching.next().is_none().then_some(first)
}

impl Reader<'_> {
    fn u16(&self, atom: Atom, at: u64) -> Option<u16> {
        self.read(atom.body.checked_add(at)?, atom.end)
            .map(u16::from_be_bytes)
    }
    fn u32(&self, atom: Atom, at: u64) -> Option<u32> {
        self.read(atom.body.checked_add(at)?, atom.end)
            .map(u32::from_be_bytes)
    }
    fn u64(&self, atom: Atom, at: u64) -> Option<u64> {
        self.read(atom.body.checked_add(at)?, atom.end)
            .map(u64::from_be_bytes)
    }
    fn exact(&mut self, atom: Atom, from: u64, kind: &[u8; 4]) -> Option<Atom> {
        let children = self.children(Atom {
            body: atom.body.checked_add(from)?,
            ..atom
        })?;
        only(&children, kind)
    }
}

#[derive(Clone, Copy)]
enum Media {
    Video { length: u8, edge: u16 },
    Audio,
}

#[derive(Default)]
struct Timing {
    next_decode: Option<u64>,
    presented: Vec<(u64, u64)>,
}

impl Timing {
    fn extent(&mut self) -> Option<(u64, u64)> {
        // Decode order can differ from presentation order, but the presented
        // samples must describe one continuous interval.
        self.presented.sort_unstable();
        let (&(first, mut end), remaining) = self.presented.split_first()?;
        for &(start, finish) in remaining {
            if start != end {
                return None;
            }
            end = finish;
        }
        Some((first, end))
    }
}

struct Track {
    id: u32,
    scale: u32,
    media: Media,
    defaults: Defaults,
    time: Timing,
}

#[derive(Clone, Copy, Default)]
struct Defaults {
    duration: u32,
    size: u32,
}

// Parse the two in-band sample description types used by the recorder.
fn track(r: &mut Reader<'_>, root: Atom) -> Option<Track> {
    let boxes = r.children(root)?;
    if boxes.iter().any(|atom| &atom.kind == b"edts") {
        return None;
    }
    let tkhd = only(&boxes, b"tkhd")?;
    let (id, dimension) = match r.u32(tkhd, 0)? >> 24 {
        0 => (r.u32(tkhd, 12)?, 76),
        1 => (r.u32(tkhd, 20)?, 88),
        _ => return None,
    };
    let media = r.children(only(&boxes, b"mdia")?)?;
    let mdhd = only(&media, b"mdhd")?;
    let scale = match r.u32(mdhd, 0)? >> 24 {
        0 => r.u32(mdhd, 12)?,
        1 => r.u32(mdhd, 20)?,
        _ => return None,
    };
    if id == 0 || !(1_000..=192_000).contains(&scale) {
        return None;
    }
    let handler = only(&media, b"hdlr")?;
    let kind = r.read::<4>(handler.body + 8, handler.end)?;
    let minf = r.children(only(&media, b"minf")?)?;
    let dref = r.exact(only(&minf, b"dinf")?, 0, b"dref")?;
    let reference = r.exact(dref, 8, b"url ")?;
    if r.u32(dref, 0)? != 0
        || r.u32(dref, 4)? != 1
        || r.u32(reference, 0)? != 1
        || reference.end != reference.body + 4
    {
        return None;
    }
    let tables = r.children(only(&minf, b"stbl")?)?;
    for (name, body_len) in [(b"stts", 8), (b"stsc", 8), (b"stsz", 12), (b"stco", 8)] {
        let table = only(&tables, name)?;
        if table.end != table.body + body_len
            || r.u32(table, 0)? != 0
            || r.u32(table, 4)? != 0
            || body_len == 12 && r.u32(table, 8)? != 0
        {
            return None;
        }
    }
    if tables
        .iter()
        .any(|atom| matches!(&atom.kind, b"co64" | b"ctts" | b"stss"))
    {
        return None;
    }
    let stsd = only(&tables, b"stsd")?;
    let [entry] = r
        .children(Atom {
            body: stsd.body + 8,
            ..stsd
        })?
        .try_into()
        .ok()?;
    if r.u32(stsd, 0)? != 0 || r.u32(stsd, 4)? != 1 || r.u16(entry, 6)? != 1 {
        return None;
    }
    let media = match (&kind, &entry.kind) {
        (b"vide", &AVC) => {
            let width = r.u16(entry, 24)?;
            let height = r.u16(entry, 26)?;
            if !(16..=640).contains(&width)
                || !width.is_multiple_of(2)
                || width != height
                || r.u32(tkhd, dimension)? != u32::from(width) << 16
                || r.u32(tkhd, dimension + 4)? != u32::from(height) << 16
                || !identity_matrix(r, tkhd, dimension - 36)
            {
                return None;
            }
            let children = r.children(Atom {
                body: entry.body + 78,
                ..entry
            })?;
            if children.iter().any(|a| &a.kind == b"pasp") {
                let ratio = only(&children, b"pasp")?;
                let x = r.u32(ratio, 0)?;
                if x == 0 || x != r.u32(ratio, 4)? {
                    return None;
                }
            }
            let config = only(&children, b"avcC")?;
            let config = config_bytes(r, config)?;
            Media::Video {
                length: super::avc::configuration(&config, width, height)?,
                edge: width,
            }
        }
        (b"soun", b"mp4a") => {
            if r.u16(entry, 8)? != 0
                || !matches!(r.u16(entry, 16)?, 1 | 2)
                || r.u32(entry, 24)? != scale << 16
            {
                return None;
            }
            let config = r.exact(entry, 28, b"esds")?;
            if !aac_lc(&config_bytes(r, config)?, scale) {
                return None;
            }
            Media::Audio
        }
        _ => return None,
    };
    Some(Track {
        id,
        scale,
        media,
        defaults: Defaults::default(),
        time: Timing::default(),
    })
}

fn config_bytes(r: &Reader<'_>, atom: Atom) -> Option<Vec<u8>> {
    let length = usize::try_from(atom.end - atom.body).ok()?;
    if length > 1024 {
        return None;
    }
    let mut data = vec![0; length];
    use std::os::unix::fs::FileExt;
    r.file.read_exact_at(&mut data, atom.body).ok()?;
    Some(data)
}

fn identity_matrix(r: &Reader<'_>, tkhd: Atom, at: u64) -> bool {
    [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x40000000]
        .into_iter()
        .enumerate()
        .all(|(index, value)| r.u32(tkhd, at + index as u64 * 4) == Some(value))
}

fn descriptor<'a>(data: &mut &'a [u8], tag: u8) -> Option<&'a [u8]> {
    let (&actual, mut remaining) = data.split_first()?;
    if actual != tag {
        return None;
    }
    let mut size = 0usize;
    for _ in 0..4 {
        let (&part, rest) = remaining.split_first()?;
        remaining = rest;
        size = (size << 7) | usize::from(part & 127);
        if part < 128 {
            let (body, tail) = remaining.split_at_checked(size)?;
            *data = tail;
            return Some(body);
        }
    }
    None
}

fn aac_lc(data: &[u8], track_scale: u32) -> bool {
    let parse = || -> Option<()> {
        let mut data = data.strip_prefix(&[0; 4])?;
        let root = descriptor(&mut data, 3)?;
        if !data.is_empty() || *root.get(2)? != 0 {
            return None;
        }
        let mut stream = root.get(3..)?;
        let codec = descriptor(&mut stream, 4)?;
        if codec.get(..2)? != [0x40, 0x15] {
            return None;
        }
        let mut config = codec.get(13..)?;
        let asc = descriptor(&mut config, 5)?;
        if !config.is_empty()
            || asc.len() < 2
            || descriptor(&mut stream, 6)? != [2]
            || !stream.is_empty()
        {
            return None;
        }
        let object = asc[0] >> 3;
        let rate = usize::from((asc[0] & 7) << 1 | asc[1] >> 7);
        let channels = (asc[1] >> 3) & 15;
        let rates = [
            96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025,
            8_000, 7_350,
        ];
        (object == 2 && matches!(channels, 1 | 2) && rates.get(rate) == Some(&track_scale))
            .then_some(())
    };
    parse().is_some()
}

fn track_defaults(r: &mut Reader<'_>, movie: Atom) -> Option<Vec<Track>> {
    let children = r.children(movie)?;
    let mut tracks = children
        .iter()
        .filter(|atom| &atom.kind == b"trak")
        .take(3)
        .map(|&atom| track(r, atom))
        .collect::<Option<Vec<_>>>()?;
    let [first, second] = tracks.as_slice() else {
        return None;
    };
    if first.id == second.id
        || matches!(
            (first.media, second.media),
            (Media::Video { .. }, Media::Video { .. }) | (Media::Audio, Media::Audio)
        )
    {
        return None;
    }
    let extends = r.children(only(&children, b"mvex")?)?;
    let mut seen = Vec::new();
    for extension in extends.into_iter().filter(|atom| &atom.kind == b"trex") {
        let id = r.u32(extension, 4)?;
        if seen.contains(&id)
            || r.u32(extension, 0)? != 0
            || r.u32(extension, 8)? != 1
            || extension.end != extension.body + 24
        {
            return None;
        }
        let track = tracks.iter_mut().find(|t| t.id == id)?;
        track.defaults = Defaults {
            duration: r.u32(extension, 12)?,
            size: r.u32(extension, 16)?,
        };
        seen.push(id);
    }
    (seen.len() == tracks.len()).then_some(tracks)
}

struct Run<'a> {
    track: &'a mut Track,
    defaults: Defaults,
    base: u64,
    bytes: u64,
    ticks: u64,
}

impl Run<'_> {
    fn samples(
        &mut self,
        r: &Reader<'_>,
        trun: Atom,
        mdat: Atom,
        budget: &mut usize,
    ) -> Option<(u64, u64)> {
        let flags = r.u32(trun, 0)?;
        if flags & !0x0100_0f05 != 0 {
            return None;
        }
        let count = usize::try_from(r.u32(trun, 4)?).ok()?;
        if count == 0 {
            return None;
        }
        *budget = budget.checked_sub(count)?;
        let mut offset = 8;
        let start = if flags & 1 != 0 {
            let relative = r.u32(trun, offset)? as i32;
            offset += 4;
            self.base.checked_add_signed(i64::from(relative))?
        } else {
            (self.bytes != 0).then_some(self.bytes)?
        };
        if flags & 4 != 0 {
            offset += 4;
        }
        if start < mdat.body || start >= mdat.end {
            return None;
        }
        self.bytes = start;
        for _ in 0..count {
            let duration =
                read_flag(r, trun, flags & 0x100, &mut offset)?.unwrap_or(self.defaults.duration);
            let size =
                read_flag(r, trun, flags & 0x200, &mut offset)?.unwrap_or(self.defaults.size);
            let _ = read_flag(r, trun, flags & 0x400, &mut offset)?;
            let composition = read_flag(r, trun, flags & 0x800, &mut offset)?.unwrap_or(0);
            let composition = if flags & 0x0100_0000 != 0 {
                i64::from(composition as i32)
            } else {
                i64::from(composition)
            };
            let next = self.bytes.checked_add(u64::from(size))?;
            if !(1..=self.track.scale).contains(&duration)
                || composition.unsigned_abs() > u64::from(self.track.scale)
                || size == 0
                || next > mdat.end
            {
                return None;
            }
            match self.track.media {
                Media::Video { length, edge } => {
                    let first = self.track.time.presented.is_empty();
                    super::avc::sample(r, self.bytes, next, length, edge, first)?
                }
                Media::Audio if duration > 1024 => return None,
                Media::Audio => (),
            }
            let timestamp = self.ticks.checked_add_signed(composition)?;
            let end = timestamp.checked_add(u64::from(duration))?;
            self.track.time.presented.push((timestamp, end));
            self.ticks += u64::from(duration);
            self.bytes = next;
        }
        (trun.body + offset == trun.end).then_some((start, self.bytes))
    }
}

fn read_flag(r: &Reader<'_>, atom: Atom, flag: u32, at: &mut u64) -> Option<Option<u32>> {
    if flag == 0 {
        return Some(None);
    }
    let value = r.u32(atom, *at)?;
    *at += 4;
    Some(Some(value))
}

fn run<'a>(
    r: &Reader<'_>,
    header: Atom,
    time: Atom,
    tracks: &'a mut [Track],
    sequence_base: u64,
    one: bool,
) -> Option<Run<'a>> {
    let flags = r.u32(header, 0)?;
    if flags & !0x0002_003a != 0 || !one && flags & 0x0002_0000 == 0 {
        return None;
    }
    let id = r.u32(header, 4)?;
    let track = tracks.iter_mut().find(|t| t.id == id)?;
    let tick = match r.u32(time, 0)? {
        0 if time.end == time.body + 8 => u64::from(r.u32(time, 4)?),
        0x0100_0000 if time.end == time.body + 12 => r.u64(time, 4)?,
        _ => return None,
    };
    let scale = u64::from(track.scale);
    let decode_limit = scale * (RecordingKind::VideoNote.max_seconds() + 1);
    if tick > decode_limit
        || track
            .time
            .next_decode
            .map_or(tick > scale, |next| next != tick)
    {
        return None;
    }
    let mut offset = 8;
    if read_flag(r, header, flags & 2, &mut offset)?.is_some_and(|index| index != 1) {
        return None;
    }
    let duration = read_flag(r, header, flags & 8, &mut offset)?.unwrap_or(track.defaults.duration);
    let size = read_flag(r, header, flags & 16, &mut offset)?.unwrap_or(track.defaults.size);
    let _ = read_flag(r, header, flags & 32, &mut offset)?;
    if header.body + offset != header.end {
        return None;
    }
    Some(Run {
        track,
        defaults: Defaults { duration, size },
        base: sequence_base,
        bytes: 0,
        ticks: tick,
    })
}

fn fragment(
    r: &mut Reader<'_>,
    moof: Atom,
    mdat: Atom,
    start: u64,
    tracks: &mut [Track],
    sequence: u32,
    samples: &mut usize,
) -> Option<()> {
    let main = r.children(moof)?;
    let mfhd = only(&main, b"mfhd")?;
    if r.u32(mfhd, 0)? != 0 || r.u32(mfhd, 4)? != sequence || mfhd.end != mfhd.body + 8 {
        return None;
    }
    let children: Vec<_> = main
        .into_iter()
        .filter(|atom| &atom.kind == b"traf")
        .collect();
    if !(1..=2).contains(&children.len()) {
        return None;
    }
    let one_track = children.len() == 1;
    let mut covered = Vec::new();
    let mut seen = Vec::new();
    for traf in children {
        let boxes = r.children(traf)?;
        let mut run = run(
            r,
            only(&boxes, b"tfhd")?,
            only(&boxes, b"tfdt")?,
            tracks,
            start,
            one_track,
        )?;
        if seen.contains(&run.track.id) {
            return None;
        }
        seen.push(run.track.id);
        for trun in boxes.into_iter().filter(|atom| &atom.kind == b"trun") {
            covered.push(run.samples(r, trun, mdat, samples)?);
        }
        if run.bytes == 0 {
            return None;
        }
        run.track.time.next_decode = Some(run.ticks);
    }
    covered.sort_unstable();
    let mut position = mdat.body;
    for (begin, end) in covered {
        if begin != position {
            return None;
        }
        position = end;
    }
    (position == mdat.end).then_some(())
}

pub(in crate::managed_stage) fn video_note_duration(
    file: &File,
    size: u64,
    mut live: impl FnMut() -> Result<()>,
) -> Result<u64> {
    if size == 0 || size > RecordingKind::VideoNote.max_bytes() {
        return Err(INVALID);
    }
    let mut r = Reader {
        file,
        remaining: MAX_ATOMS,
    };
    let mut at = 0;
    let brand = r.next(&mut at, size).ok_or(INVALID)?;
    if &brand.kind != b"ftyp"
        || !matches!(
            &r.read::<4>(brand.body, brand.end).ok_or(INVALID)?,
            b"mp42" | b"isom" | b"iso5" | b"iso6"
        )
    {
        return Err(INVALID);
    }
    let movie = r.next(&mut at, size).ok_or(INVALID)?;
    if &movie.kind != b"moov" {
        return Err(INVALID);
    }
    let mut tracks = track_defaults(&mut r, movie).ok_or(INVALID)?;
    let mut sequence = 1u32;
    let mut samples = MAX_SAMPLES;
    while at < size {
        live()?;
        let start = at;
        let moof = r.next(&mut at, size).ok_or(INVALID)?;
        let mdat = r.next(&mut at, size).ok_or(INVALID)?;
        if &moof.kind != b"moof" || &mdat.kind != b"mdat" {
            return Err(INVALID);
        }
        fragment(
            &mut r,
            moof,
            mdat,
            start,
            &mut tracks,
            sequence,
            &mut samples,
        )
        .ok_or(INVALID)?;
        sequence += 1;
    }
    recording_duration(&mut tracks).ok_or(INVALID)
}

fn recording_duration(tracks: &mut [Track]) -> Option<u64> {
    let [first, second] = tracks else {
        return None;
    };
    let (video, audio) = if matches!(first.media, Media::Video { .. }) {
        (first, second)
    } else {
        (second, first)
    };
    let (start, end) = video.time.extent()?;
    let (audio_start, audio_end) = audio.time.extent()?;
    let duration = end - start;
    let scale = u64::from(video.scale);
    if duration == 0 || duration > scale * RecordingKind::VideoNote.max_seconds() {
        return None;
    }
    // Compare each pair of endpoints with a quarter second in the shared
    // denominator. Never round the frame or AAC tail before checking sync.
    let near = |video_tick, audio_tick| {
        let v = u128::from(video_tick) * u128::from(audio.scale);
        let a = u128::from(audio_tick) * u128::from(video.scale);
        v.abs_diff(a) * 4 <= u128::from(audio.scale) * u128::from(video.scale)
    };
    if !near(start, audio_start) || !near(end, audio_end) {
        return None;
    }
    Some(duration.div_ceil(scale))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const CAPTURE: &[u8] =
        include_bytes!("../../../../../sdk/python/tests/fixtures/webkitgtk-round-video.mp4");

    fn parse(bytes: &[u8]) -> Result<u64> {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(bytes).unwrap();
        video_note_duration(&file, bytes.len() as u64, || Ok(()))
    }

    fn box_offset(tag: &[u8; 4], occurrence: usize) -> usize {
        CAPTURE
            .windows(4)
            .enumerate()
            .filter(|(_, bytes)| *bytes == tag)
            .nth(occurrence)
            .unwrap()
            .0
            - 4
    }

    fn word(bytes: &[u8], offset: usize) -> u32 {
        u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap())
    }

    fn set_word(bytes: &mut [u8], offset: usize, value: u32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    }

    fn first_video_offset(delta: i32) -> Vec<u8> {
        let trun = box_offset(b"trun", 1);
        let traf = box_offset(b"traf", 1);
        let moof = box_offset(b"moof", 1);
        assert_eq!(word(CAPTURE, trun + 8), 0x701);
        let sample_count = word(CAPTURE, trun + 12);
        let extra = sample_count * 4;
        let entries = trun + 20;
        let after = trun + word(CAPTURE, trun) as usize;
        assert_eq!(after - entries, sample_count as usize * 12);
        let mut bytes = CAPTURE[..entries].to_vec();
        let (samples, _) = CAPTURE[entries..after].as_chunks::<12>();
        for (index, entry) in samples.iter().enumerate() {
            bytes.extend(entry);
            bytes.extend(if index == 0 { delta } else { 0 }.to_be_bytes());
        }
        bytes.extend(&CAPTURE[after..]);
        for offset in [trun, traf, moof, trun + 16] {
            set_word(&mut bytes, offset, word(CAPTURE, offset) + extra);
        }
        set_word(&mut bytes, trun + 8, 0x0100_0f01);
        bytes
    }

    #[test]
    fn the_first_video_sample_requires_an_idr_slice() {
        let trun = box_offset(b"trun", 1);
        let moof = box_offset(b"moof", 1);
        assert_eq!(word(CAPTURE, trun + 8), 0x701);
        let mut start = moof + word(CAPTURE, trun + 16) as usize;
        let end = start + word(CAPTURE, trun + 24) as usize;
        let mut bytes = CAPTURE.to_vec();
        let mut changed = 0;
        while start < end {
            let length = word(CAPTURE, start) as usize;
            start += 4;
            if bytes[start] & 31 == 5 {
                // Preserve sample lengths, normal VCL and the complete audio.
                // Only the first sample's random-access proof is removed.
                bytes[start] = bytes[start] & 0xe0 | 1;
                changed += 1;
            }
            start += length;
        }
        assert_eq!(start, end);
        assert!(changed > 0);
        assert_eq!(parse(CAPTURE), Ok(1));
        assert_eq!(parse(&bytes), Err(INVALID));
    }

    #[test]
    fn actual_capture_rejects_gaps_overlaps_and_unsynchronized_audio() {
        assert_eq!(
            parse(&first_video_offset(0)),
            Ok(1),
            "explicit zero CTS offsets remain valid"
        );
        assert_eq!(
            parse(&first_video_offset(-1)),
            Err(INVALID),
            "one presentation tick gap"
        );
        assert_eq!(
            parse(&first_video_offset(1)),
            Err(INVALID),
            "one presentation tick overlap"
        );

        let mut bytes = CAPTURE.to_vec();
        let audio_tfdt = box_offset(b"tfdt", 0);
        assert_eq!(word(&bytes, audio_tfdt + 12), 1);
        set_word(&mut bytes, audio_tfdt + 12, 22_050);
        assert_eq!(
            parse(&bytes),
            Err(INVALID),
            "audio starts 500 ms after video"
        );

        let mut bytes = CAPTURE.to_vec();
        let audio_trun = box_offset(b"trun", 0);
        assert_eq!(word(&bytes, audio_trun + 8), 0x701);
        for sample in 0..20 {
            set_word(&mut bytes, audio_trun + 20 + 12 * sample, 1);
        }
        assert_eq!(
            parse(&bytes),
            Err(INVALID),
            "audio ends more than 250 ms before video"
        );
    }

    fn timed_track(media: Media, scale: u32, length: u64, step: u64) -> Track {
        let presented = (0..length)
            .step_by(step as usize)
            .map(|from| (from, (from + step).min(length)))
            .collect();
        Track {
            id: 1,
            scale,
            media,
            defaults: Defaults::default(),
            time: Timing {
                next_decode: Some(length),
                presented,
            },
        }
    }

    #[test]
    fn the_video_limit_allows_the_exact_synchronized_aac_tail() {
        const AUDIO: u32 = 44_100;
        const VIDEO: u32 = 2_400;
        let video = |length| {
            timed_track(
                Media::Video {
                    length: 4,
                    edge: 360,
                },
                VIDEO,
                length,
                100,
            )
        };
        let audio = |length| timed_track(Media::Audio, AUDIO, length, 1024);
        let video_limit = u64::from(VIDEO) * 60;
        let audio_at_limit = u64::from(AUDIO) * 60;
        let quarter_second = u64::from(AUDIO) / 4;
        let frame_tail = audio_at_limit.next_multiple_of(1024);
        assert!(frame_tail > audio_at_limit);
        assert_eq!(
            recording_duration(&mut [video(video_limit), audio(frame_tail)]),
            Some(60)
        );
        assert_eq!(
            recording_duration(&mut [video(video_limit), audio(audio_at_limit + quarter_second)]),
            Some(60)
        );
        assert_eq!(
            recording_duration(&mut [
                video(video_limit),
                audio(audio_at_limit + quarter_second + 1)
            ]),
            None
        );
        assert_eq!(
            recording_duration(&mut [video(video_limit + 1), audio(frame_tail)]),
            None
        );
    }

    #[test]
    fn actual_avc_aac_capture_requires_original_geometry_clock_and_payload() {
        assert_eq!(parse(CAPTURE), Ok(1));
        assert_eq!(parse(&CAPTURE[..CAPTURE.len() - 1]), Err(INVALID));
        assert_eq!(parse(&CAPTURE.repeat(2)), Err(INVALID));
        let offset =
            |tag: &'static [u8]| CAPTURE.windows(tag.len()).position(|b| b == tag).unwrap();
        let mut damaged = CAPTURE.to_vec();
        let trun = offset(b"trun");
        damaged[trun + 12..trun + 16].copy_from_slice(&0u32.to_be_bytes());
        assert_eq!(
            parse(&damaged),
            Err(INVALID),
            "sample address points outside the media"
        );
        let mut damaged = CAPTURE.to_vec();
        let asc = offset(&[5, 2, 0x12, 0x08]);
        damaged[asc + 2] ^= 0x08; // AudioSpecificConfig object type
        assert_eq!(parse(&damaged), Err(INVALID));
        let mut damaged = CAPTURE.to_vec();
        let tkhd = offset(b"tkhd");
        damaged[tkhd + 80..tkhd + 84].copy_from_slice(&(240u32 << 16).to_be_bytes());
        assert_eq!(
            parse(&damaged),
            Err(INVALID),
            "display width disagrees with coded width"
        );
    }
}
