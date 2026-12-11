use super::Reader;

struct Bits {
    data: Vec<u8>,
    bit: usize,
}

impl Bits {
    fn new(nal: &[u8]) -> Self {
        let mut zeros = 0;
        let mut data = Vec::with_capacity(nal.len());
        for &byte in nal {
            if zeros == 2 && byte == 3 {
                zeros = 0;
                continue;
            }
            zeros = if byte == 0 { zeros + 1 } else { 0 };
            data.push(byte);
        }
        Self { data, bit: 0 }
    }

    fn take(&mut self, count: u8) -> Option<u32> {
        let mut value = 0;
        for _ in 0..count {
            let byte = *self.data.get(self.bit / 8)?;
            value = (value << 1) | u32::from((byte >> (7 - self.bit % 8)) & 1);
            self.bit += 1;
        }
        Some(value)
    }

    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.take(1)? == 0 {
            zeros += 1;
            if zeros > 24 {
                return None;
            }
        }
        Some((1 << zeros) - 1 + self.take(zeros)?)
    }

    fn se(&mut self) -> Option<i32> {
        let raw = self.ue()?;
        let magnitude = raw.div_ceil(2) as i32;
        Some(if raw & 1 != 0 { magnitude } else { -magnitude })
    }

    fn scaling_list(&mut self, size: usize) -> Option<()> {
        let mut prior = 8;
        let mut next = 8;
        for _ in 0..size {
            if next != 0 {
                next = (prior + self.se()?).rem_euclid(256);
            }
            if next != 0 {
                prior = next;
            }
        }
        Some(())
    }
}

fn dimensions(sps: &[u8]) -> Option<(u32, u32)> {
    let (&header, payload) = sps.split_first()?;
    if header & 0x9f != 7 {
        return None;
    }
    let mut bits = Bits::new(payload);
    let profile = bits.take(8)?;
    bits.take(16)?;
    bits.ue()?; // seq_parameter_set_id
    let mut chroma = 1;
    if matches!(profile, 100 | 110 | 122 | 244) {
        chroma = bits.ue()?;
        if chroma > 3 || chroma == 3 && bits.take(1)? != 0 {
            return None;
        }
        if bits.ue()? > 2 || bits.ue()? > 2 {
            return None;
        }
        bits.take(1)?;
        if bits.take(1)? != 0 {
            for index in 0..if chroma == 3 { 12 } else { 8 } {
                if bits.take(1)? != 0 {
                    bits.scaling_list(if index < 6 { 16 } else { 64 })?;
                }
            }
        }
    } else if !matches!(profile, 66 | 77 | 88) {
        return None;
    }
    bits.ue()?; // log2_max_frame_num_minus4
    match bits.ue()? {
        0 => {
            bits.ue()?;
        }
        1 => {
            bits.take(1)?;
            bits.se()?;
            bits.se()?;
            let count = bits.ue()?;
            if count > 256 {
                return None;
            }
            for _ in 0..count {
                bits.se()?;
            }
        }
        2 => (),
        _ => return None,
    }
    bits.ue()?;
    bits.take(1)?;
    let width = bits.ue()?.checked_add(1)?.checked_mul(16)?;
    let height = bits.ue()?.checked_add(1)?.checked_mul(16)?;
    // Bound the decoder's coded allocation independently of the visible crop.
    if width > 640 || height > 640 {
        return None;
    }
    if bits.take(1)? != 1 {
        return None;
    } // progressive frame coding
    bits.take(1)?;
    if bits.take(1)? == 0 {
        return Some((width, height));
    }
    let x = if chroma == 1 || chroma == 2 { 2 } else { 1 };
    let y = if chroma == 1 { 2 } else { 1 };
    let crop_x = bits.ue()?.checked_add(bits.ue()?)?.checked_mul(x)?;
    let crop_y = bits.ue()?.checked_add(bits.ue()?)?.checked_mul(y)?;
    Some((width.checked_sub(crop_x)?, height.checked_sub(crop_y)?))
}

fn parameter_set<'a>(sets: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (length, rest) = sets.split_first_chunk::<2>()?;
    let (nal, remaining) = rest.split_at_checked(usize::from(u16::from_be_bytes(*length)))?;
    *sets = remaining;
    Some(nal)
}

pub(super) fn configuration(data: &[u8], width: u16, height: u16) -> Option<u8> {
    let (head, mut sets) = data.split_first_chunk::<6>()?;
    let size = (head[4] & 3) + 1;
    let sps_count = head[5] & 31;
    if head[0] != 1
        || head[4] & 0xfc != 0xfc
        || head[5] & 0xe0 != 0xe0
        || !matches!(size, 1 | 2 | 4)
        || sps_count == 0
    {
        return None;
    }
    for _ in 0..sps_count {
        let sps = parameter_set(&mut sets)?;
        if dimensions(sps)? != (u32::from(width), u32::from(height)) || sps.get(1)? != &head[1] {
            return None;
        }
    }
    let (&pps_count, tail) = sets.split_first()?;
    if pps_count == 0 {
        return None;
    }
    sets = tail;
    for _ in 0..pps_count {
        let pps = parameter_set(&mut sets)?;
        if pps.len() < 2 || pps[0] & 0x9f != 8 {
            return None;
        }
    }
    if !sets.is_empty() && !matches!(head[1], 100 | 110 | 122 | 244) {
        return None;
    }
    Some(size)
}

pub(super) fn sample(
    reader: &Reader<'_>,
    mut start: u64,
    end: u64,
    length: u8,
    edge: u16,
    first: bool,
) -> Option<()> {
    let mut visual = false;
    let mut idr = false;
    for _ in 0..128 {
        if start == end {
            return (visual && (!first || idr)).then_some(());
        }
        let size = match length {
            1 => u32::from(reader.read::<1>(start, end)?[0]),
            2 => u32::from(u16::from_be_bytes(reader.read(start, end)?)),
            4 => u32::from_be_bytes(reader.read(start, end)?),
            _ => return None,
        };
        start += u64::from(length);
        let boundary = start.checked_add(u64::from(size))?;
        let header = reader.read::<1>(start, boundary.min(end))?[0];
        let kind = header & 31;
        if boundary > end || header & 128 != 0 || !(1..=12).contains(&kind) {
            return None;
        }
        visual |= matches!(kind, 1 | 5);
        idr |= kind == 5;
        if kind == 7 {
            use std::os::unix::fs::FileExt;
            if size > 1024 {
                return None;
            }
            let mut sps = vec![0; size as usize];
            reader.file.read_exact_at(&mut sps, start).ok()?;
            if dimensions(&sps)? != (u32::from(edge), u32::from(edge)) {
                return None;
            }
        }
        start = boundary;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ue(bits: &mut Vec<u8>, value: u32) {
        let n = value + 1;
        let width = n.ilog2();
        bits.extend(std::iter::repeat_n(0, width as usize));
        bits.extend((0..=width).rev().map(|pos| ((n >> pos) & 1) as u8));
    }

    fn square(coded: u32) -> Vec<u8> {
        let mut bits = Vec::new();
        for n in [0, 0, 0, 0, 1] {
            ue(&mut bits, n);
        }
        bits.push(0); // gaps_in_frame_num_value_allowed_flag
        ue(&mut bits, coded / 16 - 1);
        ue(&mut bits, coded / 16 - 1);
        bits.extend([1, 0, 1]); // progressive, direct_8x8, cropping
        for n in [0, (coded - 360) / 2, 0, (coded - 360) / 2] {
            ue(&mut bits, n);
        }
        bits.push(1);
        bits.resize(bits.len().next_multiple_of(8), 0);
        let mut record = vec![0x67, 66, 0, 30];
        let (octets, _) = bits.as_chunks::<8>();
        record.extend(
            octets
                .iter()
                .map(|byte| byte.iter().fold(0, |sum, bit| sum * 2 + bit)),
        );
        record
    }

    #[test]
    fn supported_crop_does_not_hide_an_oversized_coded_raster() {
        assert_eq!(dimensions(&square(368)), Some((360, 360)));
        assert_eq!(dimensions(&square(800)), None);
    }
}
