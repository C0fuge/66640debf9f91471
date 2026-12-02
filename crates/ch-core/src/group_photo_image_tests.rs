//! Cloud-only synthetic regression sources; no disk fixtures or real image data.

use super::*;
use std::io::Write;

#[derive(Clone)]
struct Chunk {
    kind: [u8; 4],
    data: Vec<u8>,
}

fn unpack(bytes: &[u8]) -> Vec<Chunk> {
    let mut result = Vec::new();
    let mut pos = 8;
    while pos < bytes.len() {
        let len = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
        result.push(Chunk {
            kind: bytes[pos + 4..pos + 8].try_into().unwrap(),
            data: bytes[pos + 8..pos + 8 + len].to_vec(),
        });
        pos += 12 + len;
    }
    result
}

fn pack(chunks: &[Chunk]) -> Vec<u8> {
    let mut result = SIGNATURE.to_vec();
    for chunk in chunks {
        result.extend_from_slice(&(chunk.data.len() as u32).to_be_bytes());
        result.extend_from_slice(&chunk.kind);
        result.extend_from_slice(&chunk.data);
        let mut crc = crc32fast::Hasher::new();
        crc.update(&chunk.kind);
        crc.update(&chunk.data);
        result.extend_from_slice(&crc.finalize().to_be_bytes());
    }
    result
}

fn pixels(side: u32) -> Vec<u8> {
    let mut result = Vec::new();
    for y in 0..side {
        for x in 0..side {
            // Distinct corners, quadrants, stripes and full outer edges. This
            // detects a partial frame, hidden crop or incorrect row reconstruction.
            let rgb = if x == 0 || y == 0 || x + 1 == side || y + 1 == side {
                [255, (x % 251) as u8, (y % 251) as u8]
            } else {
                [
                    if x < side / 2 { 17 } else { 213 },
                    if y < side / 2 { 43 } else { 197 },
                    ((x + 3 * y) % 251) as u8,
                ]
            };
            result.extend_from_slice(&rgb);
        }
    }
    result
}

fn encode(
    width: u32,
    height: u32,
    color: png::ColorType,
    filter: png::Filter,
    rgb: &[u8],
) -> Vec<u8> {
    let mut result = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut result, width, height);
        encoder.set_color(color);
        encoder.set_depth(png::BitDepth::Eight);
        // Balanced uses zlib Level, avoiding the encoder's stored-block fallback
        // which would override a chosen filter. Set filter AFTER compression.
        encoder.set_compression(png::Compression::Balanced);
        encoder.set_filter(filter);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(rgb).unwrap();
        writer.finish().unwrap();
    }
    result
}

fn fixture() -> Vec<u8> {
    encode(
        160,
        160,
        png::ColorType::Rgb,
        png::Filter::NoFilter,
        &pixels(160),
    )
}

fn compressed(chunks: &[Chunk]) -> Vec<u8> {
    chunks
        .iter()
        .filter(|chunk| chunk.kind == *b"IDAT")
        .flat_map(|chunk| chunk.data.iter().copied())
        .collect()
}

fn with_idat(chunks: &[Chunk], zlib: &[u8], count: usize) -> Vec<u8> {
    let mut result = vec![chunks[0].clone()];
    for index in 0..count {
        let start = zlib.len() * index / count;
        let end = zlib.len() * (index + 1) / count;
        result.push(Chunk {
            kind: *b"IDAT",
            data: zlib[start..end].to_vec(),
        });
    }
    result.push(Chunk {
        kind: *b"IEND",
        data: vec![],
    });
    pack(&result)
}

fn deflate(raw: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(raw).unwrap();
    encoder.finish().unwrap()
}

fn raw_scanlines(chunks: &[Chunk], expected: usize) -> Vec<u8> {
    let input = compressed(chunks);
    let mut output = vec![0; expected + 1];
    let mut decoder = Decompress::new(true);
    assert_eq!(
        decoder
            .decompress(&input, &mut output, FlushDecompress::Finish)
            .unwrap(),
        Status::StreamEnd
    );
    assert_eq!(decoder.total_in(), input.len() as u64);
    assert_eq!(decoder.total_out(), expected as u64);
    output.truncate(expected);
    output
}

#[test]
fn complete_reconstruction_for_every_real_encoder_filter_and_dimension_boundary() {
    for side in [160, 1024] {
        let expected = pixels(side);
        for (filter, number) in [
            (png::Filter::NoFilter, 0),
            (png::Filter::Sub, 1),
            (png::Filter::Up, 2),
            (png::Filter::Avg, 3),
            (png::Filter::Paeth, 4),
        ] {
            let bytes = encode(side, side, png::ColorType::Rgb, filter, &expected);
            assert!(bytes.len() <= MAX_GROUP_PHOTO_BYTES);
            let raw = raw_scanlines(&unpack(&bytes), side as usize * (side as usize * 3 + 1));
            assert!(raw
                .chunks_exact(side as usize * 3 + 1)
                .all(|row| row[0] == number));
            let (layout, actual) = validate_image(&bytes).expect("valid complete image");
            assert_eq!(layout.width, side);
            // Never print bytes or digests on failure.
            assert!(actual == expected, "full RGB reconstruction differs");
            let source = validate(&bytes).expect("valid source descriptor");
            assert_eq!(source.size, bytes.len() as i64);
            assert_eq!(source.width, i64::from(side));
            assert_eq!(source.height, i64::from(side));
            assert!(source.sha256 == format!("{:x}", Sha256::digest(&bytes)));
            assert!(source.format == "png_rgb8_square_v1");
            assert!(source.validate().is_ok());
        }
    }
}

#[test]
fn accepts_one_through_sixteen_contiguous_idat_including_split_zlib_header_and_trailer() {
    let chunks = unpack(&fixture());
    let zlib = compressed(&chunks);
    let expected = pixels(160);
    for count in 1..=16 {
        let bytes = with_idat(&chunks, &zlib, count);
        let (_, actual) = validate_image(&bytes).expect("valid split IDAT");
        assert!(actual == expected, "split IDAT reconstruction differs");
    }
    // Every one-byte boundary across the wrapper and trailer is legal too.
    for cut in [1, 2, zlib.len() - 4, zlib.len() - 3, zlib.len() - 1] {
        let split = vec![
            chunks[0].clone(),
            Chunk {
                kind: *b"IDAT",
                data: zlib[..cut].to_vec(),
            },
            Chunk {
                kind: *b"IDAT",
                data: zlib[cut..].to_vec(),
            },
            chunks.last().unwrap().clone(),
        ];
        assert!(validate(&pack(&split)).is_ok());
    }
    let mut empty_chunks = vec![chunks[0].clone()];
    empty_chunks.push(Chunk {
        kind: *b"IDAT",
        data: zlib,
    });
    for _ in 1..16 {
        empty_chunks.push(Chunk {
            kind: *b"IDAT",
            data: vec![],
        });
    }
    empty_chunks.push(chunks.last().unwrap().clone());
    assert!(validate(&pack(&empty_chunks)).is_ok());
}

#[test]
fn enforces_input_byte_cap_even_for_otherwise_valid_container() {
    assert!(matches!(validate(&[]), Err(Error::Size)));
    let chunks = unpack(&fixture());
    let zlib = compressed(&chunks);
    // Pad inside a single IDAT: the exact cap must reach stream validation,
    // whereas one extra input byte must fail the earlier source byte cap.
    let mut padded = zlib;
    padded.resize(MAX_GROUP_PHOTO_BYTES - 57, 0);
    let exact = with_idat(&chunks, &padded, 1);
    assert_eq!(exact.len(), MAX_GROUP_PHOTO_BYTES);
    assert!(matches!(validate(&exact), Err(Error::Compressed)));
    padded.push(0);
    let over = with_idat(&chunks, &padded, 1);
    assert_eq!(over.len(), MAX_GROUP_PHOTO_BYTES + 1);
    assert!(matches!(validate(&over), Err(Error::Size)));
    assert!(matches!(validate(&[0]), Err(Error::Container)));
}

#[test]
fn rejects_invalid_signature_and_crc_of_every_chunk() {
    let bytes = fixture();
    for index in 0..8 {
        let mut bad = bytes.clone();
        bad[index] ^= 1;
        assert!(matches!(validate(&bad), Err(Error::Container)));
    }
    let mut pos = 8;
    while pos < bytes.len() {
        let len = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
        let end = pos + 12 + len;
        let mut bad = bytes.clone();
        bad[end - 1] ^= 1;
        assert!(matches!(validate(&bad), Err(Error::Checksum)));
        pos = end;
    }
}

#[test]
fn rejects_every_truncation_and_untrusted_chunk_length() {
    let bytes = fixture();
    for end in 0..bytes.len() {
        assert!(validate(&bytes[..end]).is_err(), "truncated image accepted");
    }
    for length in [0u32, 12, 14, u32::MAX] {
        let mut bad = bytes.clone();
        bad[8..12].copy_from_slice(&length.to_be_bytes());
        assert!(validate(&bad).is_err());
    }
    let mut bad = bytes;
    bad[33..37].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(validate(&bad).is_err());
}

#[test]
fn rejects_dimensions_before_any_decompression_or_output_allocation() {
    let original = unpack(&fixture());
    for (width, height) in [
        (0, 0),
        (159, 159),
        (1025, 1025),
        (160, 161),
        (u32::MAX, u32::MAX),
    ] {
        let mut chunks = original.clone();
        chunks[0].data[..4].copy_from_slice(&u32::to_be_bytes(width));
        chunks[0].data[4..8].copy_from_slice(&u32::to_be_bytes(height));
        // Deliberately invalid compressed bytes: dimension failure takes priority.
        let bad = with_idat(&chunks, b"invalid compressed source", 1);
        assert!(matches!(validate(&bad), Err(Error::Dimensions)));
    }
    let layout = Layout::new(1024, 1024).unwrap();
    assert_eq!(layout.rgb_bytes, 3 * 1024 * 1024);
    assert_eq!(layout.scanline_bytes + 1, 1024 * (1 + 3 * 1024) + 1);
    assert_eq!(DECODER_INTERNAL_BYTES, 8 * 1024 * 1024);
}

#[test]
fn rejects_alpha_other_color_depth_compression_filter_and_interlace_forms() {
    let rgba_pixels = vec![255; 160 * 160 * 4];
    let rgba = encode(
        160,
        160,
        png::ColorType::Rgba,
        png::Filter::Paeth,
        &rgba_pixels,
    );
    assert!(matches!(validate(&rgba), Err(Error::Unsupported)));
    let original = unpack(&fixture());
    for (field, values) in [
        (8, vec![1, 2, 4, 16]),
        (9, vec![0, 3, 4, 6]),
        (10, vec![1, 255]),
        (11, vec![1, 255]),
        (12, vec![1, 255]),
    ] {
        for value in values {
            let mut chunks = original.clone();
            chunks[0].data[field] = value;
            assert!(matches!(validate(&pack(&chunks)), Err(Error::Unsupported)));
        }
    }
}

#[test]
fn rejects_ancillary_unknown_profile_transparency_orientation_and_apng_chunks() {
    let original = unpack(&fixture());
    for kind in [
        *b"tEXt", *b"iTXt", *b"zTXt", *b"iCCP", *b"sRGB", *b"gAMA", *b"eXIf", *b"tRNS", *b"PLTE",
        *b"acTL", *b"fcTL", *b"fdAT", *b"ABCD", *b"abCD",
    ] {
        for index in [1, original.len() - 1] {
            let mut chunks = original.clone();
            chunks.insert(index, Chunk { kind, data: vec![] });
            assert!(matches!(validate(&pack(&chunks)), Err(Error::Container)));
        }
    }
}

#[test]
fn rejects_missing_duplicate_misordered_chunks_nonterminal_iend_and_idat_gaps() {
    let original = unpack(&fixture());
    let zlib = compressed(&original);
    let canonical = unpack(&with_idat(&original, &zlib, 1));
    let mut cases = vec![
        vec![canonical[0].clone(), canonical[2].clone()], // no IDAT
        vec![
            canonical[1].clone(),
            canonical[0].clone(),
            canonical[2].clone(),
        ],
        vec![
            canonical[0].clone(),
            canonical[0].clone(),
            canonical[1].clone(),
            canonical[2].clone(),
        ],
        vec![canonical[0].clone(), canonical[1].clone()], // missing IEND
        vec![
            canonical[0].clone(),
            canonical[1].clone(),
            canonical[2].clone(),
            canonical[2].clone(),
        ],
        vec![
            canonical[0].clone(),
            canonical[1].clone(),
            canonical[2].clone(),
            canonical[1].clone(),
        ],
    ];
    let mut nonempty_iend = canonical.clone();
    nonempty_iend[2].data.push(0);
    cases.push(nonempty_iend);
    let mut gap = unpack(&with_idat(&original, &zlib, 2));
    gap.insert(
        2,
        Chunk {
            kind: *b"tEXt",
            data: vec![],
        },
    );
    cases.push(gap);
    for chunks in cases {
        assert!(matches!(validate(&pack(&chunks)), Err(Error::Container)));
    }
    assert!(matches!(
        validate(&with_idat(&original, &zlib, 17)),
        Err(Error::Container)
    ));
    let mut trailing = fixture();
    trailing.extend_from_slice(b"synthetic trailing suffix");
    assert!(matches!(validate(&trailing), Err(Error::Container)));
}

#[test]
fn rejects_empty_partial_corrupt_and_dictionary_zlib_streams_with_valid_chunk_crcs() {
    let chunks = unpack(&fixture());
    let zlib = compressed(&chunks);
    for end in 0..zlib.len() {
        assert!(matches!(
            validate(&with_idat(&chunks, &zlib[..end], 1)),
            Err(Error::Compressed)
        ));
    }
    for index in [0, 1, 2, zlib.len() / 2, zlib.len() - 4, zlib.len() - 1] {
        let mut bad = zlib.clone();
        bad[index] ^= 0x80;
        assert!(matches!(
            validate(&with_idat(&chunks, &bad, 1)),
            Err(Error::Compressed)
        ));
    }
    let mut dictionary = zlib;
    dictionary[..2].copy_from_slice(&[0x78, 0x20]); // valid FCHECK with FDICT, unsupported dictionary
    assert!(matches!(
        validate(&with_idat(&chunks, &dictionary, 1)),
        Err(Error::Compressed)
    ));
}

#[test]
fn rejects_second_stream_and_any_trailing_compressed_suffix_across_idat_boundaries() {
    let chunks = unpack(&fixture());
    let zlib = compressed(&chunks);
    for suffix in [vec![0], vec![0x78, 0x9c], deflate(&[]), zlib.clone()] {
        let mut bad = zlib.clone();
        bad.extend_from_slice(&suffix);
        for count in [1, 2, 16] {
            assert!(matches!(
                validate(&with_idat(&chunks, &bad, count)),
                Err(Error::Compressed)
            ));
        }
        // A whole trailing stream in a separate IDAT must also be rejected.
        let joined = vec![
            chunks[0].clone(),
            Chunk {
                kind: *b"IDAT",
                data: zlib.clone(),
            },
            Chunk {
                kind: *b"IDAT",
                data: suffix,
            },
            chunks.last().unwrap().clone(),
        ];
        assert!(matches!(validate(&pack(&joined)), Err(Error::Compressed)));
    }
}

#[test]
fn rejects_short_extra_and_bomb_scanlines_and_every_invalid_row_filter() {
    let chunks = unpack(&fixture());
    let expected_len = 160 * (160 * 3 + 1);
    let raw = raw_scanlines(&chunks, expected_len);
    for len in [0, expected_len - 1, expected_len + 1, 8 * 1024 * 1024] {
        let mut bad = raw.clone();
        bad.resize(len, 0);
        let zlib = deflate(&bad);
        assert!(
            zlib.len() < MAX_GROUP_PHOTO_BYTES,
            "bomb must exercise output cap"
        );
        assert!(matches!(
            validate(&with_idat(&chunks, &zlib, 1)),
            Err(Error::Compressed)
        ));
    }
    for filter in 5..=255 {
        let mut bad = raw.clone();
        // The last row matters: recognizing just the first row is insufficient.
        bad[159 * (160 * 3 + 1)] = filter;
        assert!(matches!(
            validate(&with_idat(&chunks, &deflate(&bad), 1)),
            Err(Error::Compressed)
        ));
    }
}

#[test]
fn immutable_descriptor_changes_for_distinct_valid_snapshots() {
    let first = fixture();
    let mut changed_pixels = pixels(160);
    changed_pixels[3] ^= 1;
    let second = encode(
        160,
        160,
        png::ColorType::Rgb,
        png::Filter::NoFilter,
        &changed_pixels,
    );
    let a = validate(&first).unwrap();
    let b = validate(&second).unwrap();
    assert!(
        a.sha256 != b.sha256,
        "descriptor did not bind exact snapshot"
    );
    assert!(
        validate(&first).unwrap() == a,
        "validation must be per-snapshot and stateless"
    );
}
