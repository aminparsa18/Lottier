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
