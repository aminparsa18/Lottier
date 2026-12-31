//! A `.tgs` sticker renders exactly as the JSON inside it (planning.md M7.1).

#![cfg(feature = "gzip")]
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use lottier::{Composition, PixelFormat, Player, Surface};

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

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 3];
    out.extend(miniz_oxide::deflate::compress_to_vec(data, 9));
    out.extend_from_slice(&crc32(data).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

fn frame(comp: &Composition, frame: f32) -> Vec<u8> {
    let mut px = vec![0; 128 * 128 * 4];
    let mut s = Surface::new(&mut px, 128, 128, 128 * 4, PixelFormat::Rgba8Premul).unwrap();
    Player::new(comp.clone()).render(frame, &mut s).unwrap();
    px
}

#[test]
fn tgs_renders_as_its_json() {
    let json = include_bytes!("../../../tests/fixtures/scene-anim-transform.json");
    let plain = Composition::from_slice(json).unwrap();
    let tgs = Composition::from_slice(&gzip(json)).unwrap();
    assert_eq!(
        tgs.model().container,
        lottier_format::model::Container::Gzip
    );
    for f in [0.0, 7.5, 20.0] {
        let a = frame(&plain, f);
        assert!(a.iter().any(|&b| b != 0));
        assert_eq!(a, frame(&tgs, f), "frame {f}");
    }
}
