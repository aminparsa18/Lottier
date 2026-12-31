//! `Player::render`'s dirty rectangle (planning.md D50): every pixel outside it is the same as in
//! the frame the player rendered before.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use std::path::Path;

use lottier::{Composition, PixelFormat, PixelRect, Player, Surface};

const W: u32 = 96;
const H: u32 = 80;

fn fixtures() -> Vec<(String, Composition)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "json") {
            let bytes = std::fs::read(&path).unwrap();
            // Some fixtures are malformed on purpose.
            if let Ok(c) = Composition::from_slice(&bytes) {
                out.push((path.file_name().unwrap().to_string_lossy().into_owned(), c));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn render(player: &mut Player, frame: f32, pixels: &mut [u8], w: u32, h: u32) -> PixelRect {
    let mut s = Surface::new(pixels, w, h, w as usize * 4, PixelFormat::Rgba8Premul).unwrap();
    player.render(frame, &mut s).unwrap()
}

/// The first pixel that differs outside `dirty`, if any.
fn changed_outside(a: &[u8], b: &[u8], dirty: PixelRect) -> Option<(u32, u32)> {
    for y in 0..H {
        for x in 0..W {
            let inside = x >= dirty.x
                && x < dirty.x + dirty.width
                && y >= dirty.y
                && y < dirty.y + dirty.height;
            let i = (y * W + x) as usize * 4;
            if !inside && a[i..i + 4] != b[i..i + 4] {
                return Some((x, y));
            }
        }
    }
    None
}

/// Over every fixture, at frames played in order, backwards and jumping: nothing changes
/// outside the dirty rectangle, which stays on the surface.
#[test]
fn nothing_changes_outside() {
    let mut smaller = 0;
    let mut checked = 0;
    for (name, comp) in fixtures() {
        let (ip, op) = (comp.in_point(), comp.out_point());
        let len = (op - ip).max(1.0);
        let mut frames: Vec<f32> = (0..12).map(|k| ip + len * k as f32 / 12.0).collect();
        frames.extend([op - 1.0, ip, ip + len * 0.5, ip + 0.25, op + 5.0, ip - 5.0]);
        let mut player = Player::new(comp);
        let mut before = vec![0u8; (W * H * 4) as usize];
        let first = render(&mut player, frames[0], &mut before, W, H);
        assert_eq!(first, PixelRect::new(0, 0, W, H), "{name}: first frame");
        for &f in &frames[1..] {
            let mut now = vec![0u8; (W * H * 4) as usize];
            let dirty = render(&mut player, f, &mut now, W, H);
            assert!(
                dirty.x + dirty.width <= W && dirty.y + dirty.height <= H,
                "{name}"
            );
            if let Some((x, y)) = changed_outside(&before, &now, dirty) {
                panic!("{name}: frame {f}: pixel ({x}, {y}) changed outside {dirty:?}");
            }
            if dirty.width * dirty.height < W * H {
                smaller += 1;
            }
            checked += 1;
            before = now;
        }
    }
    assert!(checked > 500, "{checked} frames");
    // The rectangle is not always the whole surface (the fixtures leave margins).
    assert!(
        smaller * 4 > checked,
        "{smaller} of {checked} smaller than the surface"
    );
}

/// The whole surface after its size or format changes; an empty rectangle when neither frame
/// drew anything.
#[test]
fn whole_surface_after_a_change() {
    let json = br#"{"v":"5.7.4","fr":30,"ip":0,"op":60,"w":64,"h":64,"layers":[
        {"ty":4,"ind":1,"ip":0,"op":60,"st":0,"ks":{"p":{"k":[8,8]}},"shapes":[
            {"ty":"rc","p":{"k":[0,0]},"s":{"k":[8,8]},"r":{"k":0}},
            {"ty":"fl","c":{"k":[1,0,0,1]},"o":{"k":100}}]}]}"#;
    let mut player = Player::new(Composition::from_slice(json).unwrap());
    let mut px = vec![0u8; 64 * 64 * 4];
    assert_eq!(
        render(&mut player, 0.0, &mut px, 64, 64),
        PixelRect::new(0, 0, 64, 64)
    );
    // A square from 4 to 12, one pixel wider for anti-aliasing.
    assert_eq!(
        render(&mut player, 1.0, &mut px, 64, 64),
        PixelRect::new(3, 3, 10, 10)
    );
    assert_eq!(
        render(&mut player, 1.0, &mut px, 32, 32),
        PixelRect::new(0, 0, 32, 32)
    );
    let mut s = Surface::new(&mut px, 32, 32, 32 * 4, PixelFormat::Bgra8Premul).unwrap();
    assert_eq!(
        player.render(1.0, &mut s).unwrap(),
        PixelRect::new(0, 0, 32, 32)
    );

    let empty = br#"{"v":"5.7.4","fr":30,"ip":0,"op":60,"w":64,"h":64,"layers":[]}"#;
    let mut player = Player::new(Composition::from_slice(empty).unwrap());
    render(&mut player, 0.0, &mut px, 64, 64);
    assert!(render(&mut player, 1.0, &mut px, 64, 64).is_empty());
}
