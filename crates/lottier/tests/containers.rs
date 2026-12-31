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

/// A zip of stored (uncompressed) entries.
#[cfg(feature = "dotlottie")]
fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut out, mut central) = (Vec::new(), Vec::new());
    for (name, data) in entries {
        let local = out.len() as u32;
        let head = |sig: u32, out: &mut Vec<u8>, central: bool| {
            out.extend_from_slice(&sig.to_le_bytes());
            if central {
                out.extend_from_slice(&20u16.to_le_bytes());
            }
            out.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            out.extend_from_slice(&crc32(data).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
        };
        head(0x0403_4B50, &mut out, false);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        head(0x0201_4B50, &mut central, true);
        central.extend_from_slice(&[0; 10]);
        central.extend_from_slice(&local.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let cd = out.len() as u32;
    let n = entries.len() as u16;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&n.to_le_bytes());
    out.extend_from_slice(&n.to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&cd.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[cfg(feature = "dotlottie")]
#[test]
fn dotlottie_renders_as_its_json() {
    let one = include_bytes!("../../../tests/fixtures/scene-anim-transform.json");
    let two = include_bytes!("../../../tests/fixtures/scene-matte-modes.json");
    let archive = zip(&[
        (
            "manifest.json",
            br#"{"version":"1","animations":[{"id":"one"},{"id":"two"}],"activeAnimationId":"two"}"#,
        ),
        ("animations/one.json", one),
        ("animations/two.json", two),
    ]);
    let initial = Composition::from_slice(&archive).unwrap();
    let dl = lottier::DotLottie::read(&archive, &Default::default()).unwrap();
    let first = Composition::from_dotlottie(&dl, "one").unwrap();
    for (comp, json) in [(&initial, &two[..]), (&first, &one[..])] {
        let plain = Composition::from_slice(json).unwrap();
        for f in [0.0, 10.0] {
            assert_eq!(frame(&plain, f), frame(comp, f), "frame {f}");
        }
    }
}
