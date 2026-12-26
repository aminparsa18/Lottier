//! Render time per fixture at 512 px (planning.md M4 S3): the starting point for M6.
//!
//! `cargo bench -p lottier --bench render`. Each run renders a frame with a warmed-up
//! `Player`: scene evaluation, rasterizing and painting, no allocation.

#![allow(clippy::unwrap_used, missing_docs)]

use lottier::{Composition, PixelFormat, Player, Surface};

fn main() {
    divan::main();
}

const SIZE: usize = 512;

const FIXTURES: &[&str] = &[
    "layer-solid",
    "shape-ellipse",
    "shape-polystar",
    "shape-nested-groups",
    "shape-stroke-dashes",
    "gradient-fill-linear",
    "gradient-stroke-radial",
];

#[divan::bench(args = FIXTURES)]
fn render(bencher: divan::Bencher, name: &str) {
    let path = format!(
        "{}/../../tests/fixtures/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let comp = Composition::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let mut player = Player::new(comp);
    let mut px = vec![0_u8; SIZE * SIZE * 4];
    let mut surface = Surface::new(
        &mut px,
        SIZE as u32,
        SIZE as u32,
        SIZE * 4,
        PixelFormat::Rgba8Premul,
    )
    .unwrap();
    player.render(0.0, &mut surface).unwrap();
    bencher.bench_local(|| player.render(divan::black_box(0.0), &mut surface).unwrap());
}

/// A frame of 40 small rectangles, each with 4 animated tracks (position, rotation, colour,
/// opacity), played forwards at 64 px: drawing costs little here, so keyframe lookup is as
/// large a share of the frame as it gets. Every value is linear in time, so the scene is the
/// same with 2 keyframes per track and with 1000: the difference between the two is the whole
/// cost of finding the segment by binary search (10 steps against 1), which bounds what a
/// keyframe cursor could save (planning.md M5.1).
#[divan::bench(args = [2, 1000])]
fn keyframes(bencher: divan::Bencher, n: usize) {
    const FRAMES: f32 = 1000.0;
    let track = |from: [f32; 4], to: [f32; 4], dims: usize| {
        let keys: Vec<String> = (0..n)
            .map(|i| {
                let t = FRAMES * i as f32 / (n - 1) as f32;
                let v: Vec<String> = from
                    .iter()
                    .zip(to)
                    .take(dims)
                    .map(|(a, b)| (a + (b - a) * t / FRAMES).to_string())
                    .collect();
                let ease = if i + 1 < n {
                    r#","o":{"x":[0],"y":[0]},"i":{"x":[1],"y":[1]}"#
                } else {
                    ""
                };
                format!(r#"{{"t":{t},"s":[{}]{ease}}}"#, v.join(","))
            })
            .collect();
        format!(r#"{{"a":1,"k":[{}]}}"#, keys.join(","))
    };
    let groups: Vec<String> = (0..40)
        .map(|i| {
            let x = (i % 8) as f32 * 8.0;
            let y = (i / 8) as f32 * 12.0;
            format!(
                r#"{{"ty":"gr","it":[{{"ty":"rc","p":{{"k":[0,0]}},"s":{{"k":[5,5]}},"r":{{"k":0}}}},
                {{"ty":"fl","c":{},"o":{},"r":1}},
                {{"ty":"tr","p":{},"r":{}}}]}}"#,
                track([1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0], 4),
                track([100.0; 4], [20.0; 4], 1),
                track([x, y, 0.0, 0.0], [x + 6.0, y + 4.0, 0.0, 0.0], 2),
                track([0.0; 4], [720.0; 4], 1),
            )
        })
        .collect();
    let json = format!(
        r#"{{"v":"5.7.4","fr":30,"ip":0,"op":1000,"w":64,"h":64,"layers":[
          {{"ty":4,"ip":0,"op":1000,"st":0,"ks":{{}},"shapes":[{}]}}]}}"#,
        groups.join(",")
    );
    let comp = Composition::from_slice(json.as_bytes()).unwrap();
    let mut player = Player::new(comp);
    let mut px = vec![0_u8; 64 * 64 * 4];
    let mut surface = Surface::new(&mut px, 64, 64, 64 * 4, PixelFormat::Rgba8Premul).unwrap();
    let mut frame = 0.0f32;
    for f in 0..1000 {
        player.render(f as f32, &mut surface).unwrap();
    }
    bencher.bench_local(|| {
        frame = (frame + 0.5) % FRAMES;
        player
            .render(divan::black_box(frame), &mut surface)
            .unwrap();
    });
}
