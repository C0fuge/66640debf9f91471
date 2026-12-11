//! Bounded validation of a single, zero-origin Ogg Opus recording.
//! Framing and sample counts follow RFC 7845 and RFC 6716 section 3.
use super::{Error, Result};
use std::io::Read;

pub const MAX_VOICE_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_VOICE_SECONDS: u64 = 900;
const RATE: u64 = 48_000;
const INVALID: Error = Error::InvalidVoice;

const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = (i as u32) << 24;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc << 1) ^ if crc >> 31 == 1 { 0x04c11db7 } else { 0 };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}
const CRC: [u32; 256] = crc_table();
fn checksum(parts: &[&[u8]]) -> u32 {
    parts
        .iter()
        .flat_map(|bytes| bytes.iter())
        .fold(0, |crc, byte| {
            (crc << 8) ^ CRC[((crc >> 24) as u8 ^ byte) as usize]
        })
}

fn frame_length(data: &mut &[u8]) -> Option<usize> {
    let (a, rest) = data.split_first()?;
    *data = rest;
    if *a < 252 {
        return Some(*a as usize);
    }
    let (b, rest) = data.split_first()?;
    *data = rest;
    Some(*a as usize + 4 * *b as usize)
}

fn packet_samples(packet: &[u8]) -> Option<u64> {
    let (&toc, mut data) = packet.split_first()?;
    let config = toc >> 3;
    let per_frame = match config {
        0..=11 => [480, 960, 1920, 2880][config as usize % 4],
        12..=15 => [480, 960][config as usize % 2],
        _ => [120, 240, 480, 960][config as usize % 4],
    };
    let (count, variable) = match toc & 3 {
        0 => (1, false),
        1 => (2, false),
        2 => (2, true),
        _ => {
            let (&control, rest) = data.split_first()?;
            data = rest;
            if control & 64 != 0 {
                let mut padding = 0usize;
                loop {
                    let (&byte, rest) = data.split_first()?;
                    data = rest;
                    padding += usize::from(byte.min(254));
                    if byte != 255 {
                        break;
                    }
                }
                data = data.get(..data.len().checked_sub(padding)?)?;
            }
            (usize::from(control & 63), control & 128 != 0)
        }
    };
    let samples = per_frame * count as u64;
    if samples == 0 || samples > 5760 {
        return None;
    }
    if variable {
        let mut known = 0;
        for _ in 1..count {
            known += frame_length(&mut data)?;
        }
        if data.len().checked_sub(known)? > 1275 {
            return None;
        }
    } else if !data.len().is_multiple_of(count) || data.len() / count > 1275 {
        return None;
    }
    Some(samples)
}

fn tags(packet: &[u8]) -> Option<()> {
    fn number(data: &mut &[u8]) -> Option<usize> {
        let (head, rest) = data.split_first_chunk::<4>()?;
        *data = rest;
        Some(u32::from_le_bytes(*head) as usize)
    }
    let mut data = packet.strip_prefix(b"OpusTags")?;
    let vendor = number(&mut data)?;
    data = data.get(vendor..)?;
    let count = number(&mut data)?;
    if count > data.len() / 4 {
        return None;
    }
    for _ in 0..count {
        let size = number(&mut data)?;
        data = data.get(size..)?;
    }
    Some(())
}

pub(super) fn duration(
    reader: impl Read,
    size: u64,
    mut checkpoint: impl FnMut() -> Result<()>,
) -> Result<u64> {
    if size == 0 || size > MAX_VOICE_BYTES {
        return Err(INVALID);
    }
    let mut input = reader.take(size);
    let mut serial = None;
    let mut page = 0u32;
    let mut packet = Vec::new();
    let mut headers = 0;
    let mut skip = 0;
    let mut samples = 0;
    let mut last_packet = 0;
    loop {
        checkpoint()?;
        let mut header = [0; 27];
        input.read_exact(&mut header).map_err(|_| INVALID)?;
        let flags = header[5];
        let source = u32::from_le_bytes(header[14..18].try_into().unwrap());
        if &header[..5] != b"OggS\0"
            || flags & !7 != 0
            || (flags & 2 != 0) != (page == 0)
            || (flags & 1 != 0) == packet.is_empty()
            || *serial.get_or_insert(source) != source
            || u32::from_le_bytes(header[18..22].try_into().unwrap()) != page
            || header[26] == 0
        {
            return Err(INVALID);
        }
        let granule = u64::from_le_bytes(header[6..14].try_into().unwrap());
        let crc = u32::from_le_bytes(header[22..26].try_into().unwrap());
        header[22..26].fill(0);
        let mut lacing = [0u8; 255];
        let lacing = &mut lacing[..header[26] as usize];
        input.read_exact(lacing).map_err(|_| INVALID)?;
        let mut body = vec![0; lacing.iter().map(|&n| n as usize).sum()];
        input.read_exact(&mut body).map_err(|_| INVALID)?;
        if checksum(&[&header, lacing, &body]) != crc {
            return Err(INVALID);
        }
        let (mut offset, mut completed) = (0, false);
        let headers_before = headers;
        for (segment, &length) in lacing.iter().enumerate() {
            let end = offset + length as usize;
            if packet.len() + length as usize > 65_536 {
                return Err(INVALID);
            }
            packet.extend_from_slice(&body[offset..end]);
            offset = end;
            if length == 255 {
                continue;
            }
            match headers {
                0 => {
                    if packet.len() != 19
                        || &packet[..9] != b"OpusHead\x01"
                        || !matches!(packet[9], 1 | 2)
                        || packet[18] != 0
                        || page != 0
                        || lacing.len() != 1
                    {
                        return Err(INVALID);
                    }
                    skip = u16::from_le_bytes([packet[10], packet[11]]) as u64;
                    headers += 1;
                }
                1 => {
                    tags(&packet).ok_or(INVALID)?;
                    if segment + 1 != lacing.len() {
                        return Err(INVALID);
                    }
                    headers += 1;
                }
                _ => {
                    last_packet = packet_samples(&packet).ok_or(INVALID)?;
                    samples += last_packet;
                    if samples > MAX_VOICE_SECONDS * RATE + skip + 5760 {
                        return Err(INVALID);
                    }
                }
            }
            packet.clear();
            completed = true;
        }
        if flags & 4 != 0 {
            if headers_before != 2
                || !completed
                || !packet.is_empty()
                || input.limit() != 0
                || granule <= skip
                || granule > samples
                || granule <= samples - last_packet
                || granule - skip > MAX_VOICE_SECONDS * RATE
            {
                return Err(INVALID);
            }
            return Ok((granule - skip).div_ceil(RATE));
        }
        let expected = if !completed { u64::MAX } else { samples };
        if granule != expected || page == 0 && headers != 1 {
            return Err(INVALID);
        }
        page = page.checked_add(1).ok_or(INVALID)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const TONE: &[u8] = include_bytes!("../../../ch-app/tests/fixtures/voice-tone.ogg");

    fn parse(data: &[u8]) -> Result<u64> {
        duration(data, data.len() as u64, || Ok(()))
    }

    #[test]
    fn exact_recording_only() {
        assert_eq!(parse(TONE), Ok(1));
        assert_eq!(parse(&TONE[..TONE.len() - 1]), Err(INVALID));
        assert_eq!(parse(&TONE.repeat(2)), Err(INVALID));
        let mut bad_crc = TONE.to_vec();
        *bad_crc.last_mut().unwrap() ^= 1;
        assert_eq!(parse(&bad_crc), Err(INVALID));

        let mut bad_granule = TONE.to_vec();
        let start = bad_granule.windows(4).rposition(|p| p == b"OggS").unwrap();
        let last = &mut bad_granule[start..];
        last[6..14].copy_from_slice(&48_000u64.to_le_bytes());
        last[22..26].fill(0);
        let crc = checksum(&[last]);
        last[22..26].copy_from_slice(&crc.to_le_bytes());
        assert_eq!(
            parse(&bad_granule),
            Err(INVALID),
            "valid CRC cannot prove invented samples"
        );
    }
}
