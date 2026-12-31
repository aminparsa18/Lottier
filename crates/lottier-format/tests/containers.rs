//! Containers (planning.md M7.1, D38): Telegram `.tgs` (gzip) and format detection. Errors in
//! the container carry offsets into the container; errors in the JSON inside carry offsets into
//! the JSON, checked by the same rules as plain JSON (tests/common).

#![cfg(feature = "gzip")]
#![allow(
    clippy::panic,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::expect_used
)]

use lottier_format::__test_support::check_offsets;
use lottier_format::model::Container;
use lottier_format::{Composition, Error, Limit, LoadOptions, WarningKind};

const STICKER: &str =
    r#"{"tgs":1,"v":"5.5.2","fr":60,"ip":0,"op":180,"w":512,"h":512,"layers":[]}"#;

fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in data {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
    }
    !c
}

/// A gzip member around `data`, with the given header flags and optional fields filled in.
fn gzip_with(data: &[u8], flags: u8) -> Vec<u8> {
    let mut out = vec![0x1F, 0x8B, 8, flags, 0, 0, 0, 0, 0, 3];
    if flags & 4 != 0 {
        out.extend_from_slice(&[3, 0, b'a', b'b', b'c']);
    }
    if flags & 8 != 0 {
        out.extend_from_slice(b"sticker.json\0");
    }
    if flags & 16 != 0 {
        out.extend_from_slice(b"a comment\0");
    }
    if flags & 2 != 0 {
        out.extend_from_slice(&[0x12, 0x34]);
    }
    out.extend(miniz_oxide::deflate::compress_to_vec(data, 9));
    out.extend_from_slice(&crc32(data).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

fn gzip(data: &[u8]) -> Vec<u8> {
    gzip_with(data, 0)
}

fn parse(input: &[u8]) -> Result<Composition, Error> {
    lottier_format::parse(input, &LoadOptions::default())
}

/// Expects a container error at `offset`.
fn expect_damaged(input: &[u8], offset: usize, message: &str) {
    match parse(input) {
        Err(Error::Container {
            offset: o,
            message: m,
        }) => {
            assert_eq!(o, offset, "{m}");
            assert!(m.contains(message), "{m:?} lacks {message:?}");
        }
        other => panic!("expected a container error, got {other:?}"),
    }
}

#[test]
fn plain_json_still_parses() {
    let comp = parse(STICKER.as_bytes()).unwrap();
    assert_eq!(comp.container, Container::Json);
    assert!(comp.tgs);
}

#[test]
fn reads_a_tgs_sticker() {
    let comp = parse(&gzip(STICKER.as_bytes())).unwrap();
    assert_eq!(comp.container, Container::Gzip);
    assert_eq!(comp.container.name(), "tgs");
    assert!(comp.tgs);
    assert_eq!(
        (comp.width, comp.frame_rate, comp.out_point),
        (512, 60.0, 180.0)
    );
    assert!(
        comp.report.warnings.is_empty(),
        "{:?}",
        comp.report.warnings
    );
}

#[test]
fn reads_every_optional_header_field() {
    for flags in [2, 4, 8, 16, 2 | 4 | 8 | 16] {
        let comp = parse(&gzip_with(STICKER.as_bytes(), flags)).unwrap();
        assert_eq!(comp.container, Container::Gzip, "flags {flags}");
    }
}

#[test]
fn warns_outside_the_sticker_profile() {
    let json = r#"{"fr":30,"ip":0,"op":200,"w":100,"h":512,"layers":[]}"#;
    let comp = parse(&gzip(json.as_bytes())).unwrap();
    let w = comp.report.warning(WarningKind::NotStickerProfile).unwrap();
    // The first broken rule names its field; the count covers all three (w, fr, op: 6.7 s).
    assert_eq!((w.path.as_str(), w.count), ("w", 3));
    assert!(!comp.tgs);
    // Plain JSON is never held to it.
    assert!(parse(json.as_bytes()).unwrap().report.warnings.is_empty());
}

#[test]
fn warns_over_64_kb_compressed() {
    // Stored (level 0) so it stays large.
    let pad = "x".repeat(70_000);
    let json = format!(r#"{{"nm":"{pad}","fr":60,"ip":0,"op":60,"w":512,"h":512,"layers":[]}}"#);
    let mut input = vec![0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 3];
    input.extend(miniz_oxide::deflate::compress_to_vec(json.as_bytes(), 0));
    input.extend_from_slice(&crc32(json.as_bytes()).to_le_bytes());
    input.extend_from_slice(&(json.len() as u32).to_le_bytes());
    assert!(input.len() > 64 * 1024);
    let comp = parse(&input).unwrap();
    let w = comp.report.warning(WarningKind::NotStickerProfile).unwrap();
    assert_eq!((w.path.as_str(), w.count), ("", 1));
}

#[test]
fn ignores_data_after_the_first_member() {
    let mut input = gzip(STICKER.as_bytes());
    input.extend(gzip(b"{not even json"));
    let comp = parse(&input).unwrap();
    assert!(comp.report.warning(WarningKind::TrailingData).is_some());
}

#[test]
fn header_errors() {
    expect_damaged(b"\x1f\x8b", 2, "header ends early");
    expect_damaged(b"\x1f\x8b\x07\x00", 2, "not deflate");
    expect_damaged(b"\x1f\x8b\x08\x20", 3, "reserved flags");
    expect_damaged(b"\x1f\x8b\x08\x00\x00\x00", 6, "header ends early");
    // FEXTRA claiming more bytes than there are.
    expect_damaged(
        b"\x1f\x8b\x08\x04\0\0\0\0\0\x03\xff\x00ab",
        14,
        "header ends early",
    );
    // FNAME without its terminating zero.
    expect_damaged(
        b"\x1f\x8b\x08\x08\0\0\0\0\0\x03name",
        14,
        "header ends early",
    );
    // FHCRC with one byte.
    expect_damaged(
        b"\x1f\x8b\x08\x02\0\0\0\0\0\x03\x01",
        11,
        "header ends early",
    );
}

#[test]
fn stream_and_trailer_errors() {
    let good = gzip(STICKER.as_bytes());
    let body = good.len() - 8;
    // Cut inside the deflate stream.
    match parse(&good[..14]) {
        Err(Error::Container { offset, message }) => {
            assert!(message.contains("ends early"), "{message}");
            assert!((10..=14).contains(&offset), "{offset}");
        }
        other => panic!("{other:?}"),
    }
    // Not deflate at all: block type 3 is invalid.
    let mut bad = good[..10].to_vec();
    bad.extend_from_slice(&[0xff; 16]);
    match parse(&bad) {
        Err(Error::Container { offset, message }) => {
            assert!(message.contains("invalid deflate"), "{message}");
            assert!((10..26).contains(&offset), "{offset}");
        }
        other => panic!("{other:?}"),
    }
    expect_damaged(&good[..body], body, "trailer missing");
    expect_damaged(&good[..body + 7], body + 7, "trailer missing");
    let mut crc = good.clone();
    crc[body] ^= 1;
    expect_damaged(&crc, body, "CRC-32");
    let mut size = good.clone();
    size[body + 4] ^= 1;
    expect_damaged(&size, body + 4, "size does not match");
}

#[test]
fn a_bomb_stops_at_the_limit() {
    let zeros = vec![b' '; 4 << 20];
    let input = gzip(&zeros);
    assert!(input.len() < 16 << 10);
    let mut o = LoadOptions::default();
    o.max_decompressed_bytes = 1 << 20;
    match lottier_format::parse(&input, &o) {
        Err(Error::LimitExceeded {
            limit: Limit::DecompressedBytes,
            max,
            offset: Some(offset),
            ..
        }) => {
            assert_eq!(max, 1 << 20);
            assert!((10..input.len()).contains(&offset), "{offset}");
        }
        other => panic!("{other:?}"),
    }
    // Exactly at the limit is fine.
    o.max_decompressed_bytes = STICKER.len();
    assert!(lottier_format::parse(&gzip(STICKER.as_bytes()), &o).is_ok());
    o.max_decompressed_bytes = STICKER.len() - 1;
    assert!(lottier_format::parse(&gzip(STICKER.as_bytes()), &o).is_err());
}

#[test]
fn the_input_limit_counts_compressed_bytes() {
    let json = format!(
        r#"{{"nm":"{}","fr":60,"ip":0,"op":60,"w":512,"h":512,"layers":[]}}"#,
        "ab".repeat(500)
    );
    let input = gzip(json.as_bytes());
    let mut o = LoadOptions::default();
    o.max_input_bytes = input.len() - 1;
    assert!(matches!(
        lottier_format::parse(&input, &o),
        Err(Error::LimitExceeded {
            limit: Limit::InputBytes,
            ..
        })
    ));
    // The JSON inside may be larger than max_input_bytes: max_decompressed_bytes bounds it.
    o.max_input_bytes = input.len();
    assert!(json.len() > input.len());
    assert!(lottier_format::parse(&input, &o).is_ok());
}

#[test]
fn errors_inside_carry_json_offsets() {
    for json in [
        r#"{"fr":60,"ip":0,"op":60,"w":512,"h":512,"layers":[}"#,
        r#"{"fr":60,"ip":0,"op":60,"w":-1,"h":512,"layers":[]}"#,
        r#"{"fr":60,"ip":0,"op":60,"w":512,"h":512}"#,
        "\u{feff}{\"fr\":0}",
    ] {
        let result = parse(&gzip(json.as_bytes()));
        assert!(result.is_err(), "{json}");
        check_offsets(json.as_bytes(), &result).unwrap();
    }
}

#[test]
fn zip_is_not_gzip() {
    expect_damaged(b"PK\x03\x04rest", 8, "end of central directory");
}

#[test]
fn gunzip_gives_the_json() {
    let input = gzip(STICKER.as_bytes());
    let json = lottier_format::gunzip(&input, &LoadOptions::default()).unwrap();
    assert_eq!(json, STICKER.as_bytes());
    assert!(lottier_format::gunzip(b"{}", &LoadOptions::default()).is_err());
}
