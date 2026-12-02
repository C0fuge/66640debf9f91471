//! Complete, bounded validation of ADR0068's deliberately narrow PNG subset.
//!
//! This is an in-memory content check, not a filesystem ownership or upload permit.
//! Every call checks the full supplied snapshot; no descriptor is cached as authority.

use std::io::Cursor;

use ch_protocol::group_photo::{GroupPhotoSource, MAX_GROUP_PHOTO_BYTES};
use flate2::{Decompress, FlushDecompress, Status};
use sha2::{Digest, Sha256};

const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const MAX_IDAT_CHUNKS: usize = 16;
const MAX_PIXELS: usize = 1024 * 1024;
const MAX_RGB_BYTES: usize = 3 * MAX_PIXELS;
const DECODER_INTERNAL_BYTES: usize = 8 * 1024 * 1024;

/// Closed safe errors: never retain decoder text, source bytes, digests or paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Error {
    #[error("group_photo_image_size")]
    Size,
    #[error("group_photo_image_container")]
    Container,
    #[error("group_photo_image_checksum")]
    Checksum,
    #[error("group_photo_image_unsupported")]
    Unsupported,
    #[error("group_photo_image_dimensions")]
    Dimensions,
    #[error("group_photo_image_compressed")]
    Compressed,
    #[error("group_photo_image_decode")]
    Decode,
    #[error("group_photo_image_allocation")]
    Allocation,
}

/// Validate the exact immutable bytes and describe only that snapshot.
pub(crate) fn validate(bytes: &[u8]) -> Result<GroupPhotoSource, Error> {
    let (layout, _pixels) = validate_image(bytes)?;
    Ok(GroupPhotoSource {
        size: bytes.len() as i64,
        sha256: format!("{:x}", Sha256::digest(bytes)),
        format: "png_rgb8_square_v1".to_owned(),
        width: i64::from(layout.width),
        height: i64::from(layout.height),
    })
}

#[derive(Clone, Copy)]
struct Layout {
    width: u32,
    height: u32,
    row_bytes: usize,
    rgb_bytes: usize,
    scanline_bytes: usize,
}

impl Layout {
    // Must run before concatenating IDAT, creating an inflater or allocating output.
    fn new(width: u32, height: u32) -> Result<Self, Error> {
        if width != height || !(160..=1024).contains(&width) {
            return Err(Error::Dimensions);
        }
        let w = usize::try_from(width).map_err(|_| Error::Dimensions)?;
        let h = usize::try_from(height).map_err(|_| Error::Dimensions)?;
        let pixels = w.checked_mul(h).ok_or(Error::Dimensions)?;
        let row_bytes = w.checked_mul(3).ok_or(Error::Dimensions)?;
        let rgb_bytes = row_bytes.checked_mul(h).ok_or(Error::Dimensions)?;
        let scanline_bytes = row_bytes
            .checked_add(1)
            .and_then(|row| row.checked_mul(h))
            .ok_or(Error::Dimensions)?;
        if pixels > MAX_PIXELS || rgb_bytes > MAX_RGB_BYTES {
            return Err(Error::Dimensions);
        }
        Ok(Self {
            width,
            height,
            row_bytes,
            rgb_bytes,
            scanline_bytes,
        })
    }
}

struct Container<'a> {
    layout: Layout,
    // Borrowed fixed-capacity slices: parsing cannot allocate for attacker lengths.
    idat: [&'a [u8]; MAX_IDAT_CHUNKS],
    idat_count: usize,
    compressed_bytes: usize,
}

fn be_u32(bytes: &[u8]) -> Result<u32, Error> {
    Ok(u32::from_be_bytes(
        bytes.try_into().map_err(|_| Error::Container)?,
    ))
}

fn container(bytes: &[u8]) -> Result<Container<'_>, Error> {
    if bytes.is_empty() || bytes.len() > MAX_GROUP_PHOTO_BYTES {
        return Err(Error::Size);
    }
    if !bytes.starts_with(SIGNATURE) {
        return Err(Error::Container);
    }
    let mut pos = SIGNATURE.len();
    let mut layout = None;
    let mut idat: [&[u8]; MAX_IDAT_CHUNKS] = [&[]; MAX_IDAT_CHUNKS];
    let mut idat_count = 0;
    let mut compressed_bytes = 0usize;
    loop {
        let header_end = pos.checked_add(8).ok_or(Error::Container)?;
        let header = bytes.get(pos..header_end).ok_or(Error::Container)?;
        let len = usize::try_from(be_u32(&header[..4])?).map_err(|_| Error::Container)?;
        let data_end = header_end.checked_add(len).ok_or(Error::Container)?;
        let chunk_end = data_end.checked_add(4).ok_or(Error::Container)?;
        let data = bytes.get(header_end..data_end).ok_or(Error::Container)?;
        let crc = bytes.get(data_end..chunk_end).ok_or(Error::Container)?;
        let kind = &header[4..];
        let mut hasher = crc32fast::Hasher::new();
        hasher.update(kind);
        hasher.update(data);
        if hasher.finalize() != be_u32(crc)? {
            return Err(Error::Checksum);
        }
        match kind {
            b"IHDR" if pos == SIGNATURE.len() && layout.is_none() && len == 13 => {
                // RGB8, compression 0, filter 0, noninterlaced. Reject all variants.
                if data[8..] != [8, 2, 0, 0, 0] {
                    return Err(Error::Unsupported);
                }
                layout = Some(Layout::new(be_u32(&data[..4])?, be_u32(&data[4..8])?)?);
            }
            b"IDAT" if layout.is_some() && idat_count < MAX_IDAT_CHUNKS => {
                compressed_bytes = compressed_bytes.checked_add(len).ok_or(Error::Size)?;
                if compressed_bytes > MAX_GROUP_PHOTO_BYTES {
                    return Err(Error::Size);
                }
                idat[idat_count] = data;
                idat_count += 1;
            }
            b"IEND" if layout.is_some() && idat_count > 0 && len == 0 => {
                if chunk_end != bytes.len() {
                    return Err(Error::Container);
                }
                return Ok(Container {
                    layout: layout.ok_or(Error::Container)?,
                    idat,
                    idat_count,
                    compressed_bytes,
                });
            }
            // Only IHDR, consecutive IDAT and the terminal IEND exist in this subset.
            // This also rejects all ancillary/unknown chunks, APNG and IDAT gaps.
            _ => return Err(Error::Container),
        }
        pos = chunk_end;
    }
}

fn buffer(len: usize) -> Result<Vec<u8>, Error> {
    let mut output = Vec::new();
    output
        .try_reserve_exact(len)
        .map_err(|_| Error::Allocation)?;
    output.resize(len, 0);
    Ok(output)
}

fn strict_scanlines(parsed: &Container<'_>) -> Result<(), Error> {
    let mut compressed = buffer(parsed.compressed_bytes)?;
    let mut offset = 0;
    for data in &parsed.idat[..parsed.idat_count] {
        compressed[offset..offset + data.len()].copy_from_slice(data);
        offset += data.len();
    }
    // One sentinel byte detects even a single excess decoded byte. This is the
    // entire raw validation buffer ceiling, independent of png's internal limit.
    let mut raw = buffer(
        parsed
            .layout
            .scanline_bytes
            .checked_add(1)
            .ok_or(Error::Dimensions)?,
    )?;
    let mut inflater = Decompress::new(true); // zlib wrapper and Adler32 required.
    loop {
        let before_in = usize::try_from(inflater.total_in()).map_err(|_| Error::Compressed)?;
        let before_out = usize::try_from(inflater.total_out()).map_err(|_| Error::Compressed)?;
        let status = inflater
            .decompress(
                compressed.get(before_in..).ok_or(Error::Compressed)?,
                raw.get_mut(before_out..).ok_or(Error::Compressed)?,
                FlushDecompress::Finish,
            )
            .map_err(|_| Error::Compressed)?;
        let input = usize::try_from(inflater.total_in()).map_err(|_| Error::Compressed)?;
        let output = usize::try_from(inflater.total_out()).map_err(|_| Error::Compressed)?;
        if output > parsed.layout.scanline_bytes || input > compressed.len() {
            return Err(Error::Compressed);
        }
        if status == Status::StreamEnd {
            // No ignored suffix, concatenated zlib stream, partial stream or short rows.
            if input != compressed.len() || output != parsed.layout.scanline_bytes {
                return Err(Error::Compressed);
            }
            break;
        }
        if (input, output) == (before_in, before_out) {
            return Err(Error::Compressed);
        }
    }
    if raw[..parsed.layout.scanline_bytes]
        .chunks_exact(parsed.layout.row_bytes + 1)
        .any(|row| row[0] > 4)
    {
        return Err(Error::Compressed);
    }
    Ok(())
}

fn validate_image(bytes: &[u8]) -> Result<(Layout, Vec<u8>), Error> {
    let parsed = container(bytes)?;
    strict_scanlines(&parsed)?;
    let layout = parsed.layout;
    // Pixel reconstruction is exclusively the maintained PNG decoder's job.
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(bytes),
        png::Limits {
            bytes: DECODER_INTERNAL_BYTES,
        },
    );
    decoder.set_transformations(png::Transformations::IDENTITY);
    decoder.ignore_checksums(false);
    let mut reader = decoder.read_info().map_err(|_| Error::Decode)?;
    let info = reader.info();
    if info.width != layout.width
        || info.height != layout.height
        || info.color_type != png::ColorType::Rgb
        || info.bit_depth != png::BitDepth::Eight
        || info.interlaced
    {
        return Err(Error::Decode);
    }
    // The library limit does NOT cover this caller allocation. Check it first.
    let output_size = reader.output_buffer_size().ok_or(Error::Dimensions)?;
    if output_size != layout.rgb_bytes || output_size > MAX_RGB_BYTES {
        return Err(Error::Dimensions);
    }
    let mut pixels = buffer(output_size)?;
    let frame = reader.next_frame(&mut pixels).map_err(|_| Error::Decode)?;
    if frame.width != layout.width
        || frame.height != layout.height
        || frame.color_type != png::ColorType::Rgb
        || frame.bit_depth != png::BitDepth::Eight
        || frame.line_size != layout.row_bytes
        || frame.buffer_size() != layout.rgb_bytes
    {
        return Err(Error::Decode);
    }
    reader.finish().map_err(|_| Error::Decode)?;
    Ok((layout, pixels))
}

#[cfg(test)]
#[path = "group_photo_image_tests.rs"]
mod tests;
