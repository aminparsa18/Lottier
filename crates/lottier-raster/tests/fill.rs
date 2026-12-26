//! Solid fills into surfaces (planning.md M3 step R2): rasterized shapes painted over a
//! background, against the `f64` source-over formula applied to the exact coverage (D17).

// Test helpers may panic and index: a panic is how a test fails.
#![allow(clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use common::{Exact, p, polygon};
use lottier_geom::{Affine, Direction, Path};
use lottier_raster::{Color, FillRule, Paint, PixelFormat, Rasterizer, Span, Spans, Surface};
use proptest::prelude::*;

const W: usize = 40;
const H: usize = 32;

/// A premultiplied background that varies per pixel, so blending is tested on many values.
fn background(x: usize, y: usize) -> [u8; 4] {
    let a = ((x * 37 + y * 11) % 256) as u8;
    let r = ((x * 7 + y * 3) % 256) as u8;
    [r.min(a), (a / 2), a.saturating_sub(10), a]
}

fn surface_buf() -> Vec<u8> {
    let mut buf = vec![0_u8; W * H * 4];
    for y in 0..H {
        for x in 0..W {
            buf[(y * W + x) * 4..][..4].copy_from_slice(&background(x, y));
        }
    }
    buf
}

/// The paint colour as the surface stores it: premultiplied, rounded to 8 bits once.
fn premul(c: Color, opacity: f32) -> [f64; 4] {
    let a = c.a * opacity;
    let q = |v: f32| ((v * 255.0 + 0.5) as u8) as f64;
    [q(c.r * a), q(c.g * a), q(c.b * a), q(a)]
}

/// Largest channel difference between our render and the f64 composite of the exact coverage,
/// over every pixel.
fn max_error(path: &Path, transform: &Affine, color: Color, opacity: f32) -> u32 {
    let mut spans = Spans::new();
    Rasterizer::new().fill(
        path,
        transform,
        FillRule::NonZero,
        W as u32,
        H as u32,
        &mut spans,
    );
    let mut buf = surface_buf();
    let mut s = Surface::new(
        &mut buf,
        W as u32,
        H as u32,
        W * 4,
        PixelFormat::Rgba8Premul,
    )
    .unwrap();
    s.fill(&spans, &Paint::Solid(color), opacity);
    let exact = Exact::new(path, transform, 0.25, FillRule::NonZero, W, H);
    assert!(
        exact.overlap.iter().all(|o| !o),
        "test shapes must not overlap themselves"
    );
    let src = premul(color, opacity);
    let mut worst = 0;
    for y in 0..H {
        for x in 0..W {
            let c = exact.coverage[y * W + x];
            let bg = background(x, y);
            let got = s.pixel(x as u32, y as u32).unwrap();
            for ch in 0..4 {
                let want = src[ch] * c + bg[ch] as f64 * (1.0 - src[3] / 255.0 * c);
                worst = worst.max((got[ch] as i32 - want.round() as i32).unsigned_abs());
            }
        }
    }
    worst
}

#[test]
fn shapes_over_a_background_match_exact_compositing() {
    let triangle = polygon(&[(3.2, 2.9), (37.7, 9.1), (11.4, 29.3)]);
    let mut ellipse = Path::new();
    ellipse.push_ellipse(p(0.0, 0.0), p(30.0, 22.0), Direction::Clockwise);
    let mut rounded = Path::new();
    rounded.push_rect(p(0.0, 0.0), p(26.0, 18.0), 5.0, Direction::Clockwise);
    let colors = [
        (Color::new(1.0, 0.2, 0.6, 1.0), 1.0),
        (Color::new(0.1, 0.9, 0.3, 0.6), 1.0),
        (Color::new(0.8, 0.8, 0.1, 1.0), 0.35),
        (Color::new(0.0, 0.0, 1.0, 0.02), 1.0),
    ];
    let mut worst = 0;
    for (name, path, t) in [
        ("triangle", &triangle, Affine::IDENTITY),
        (
            "ellipse",
            &ellipse,
            Affine::rotate_degrees(20.0).then(Affine::translate(20.3, 15.8)),
        ),
        (
            "rounded",
            &rounded,
            Affine::skew(0.3, 0.0).then(Affine::translate(18.0, 16.4)),
        ),
    ] {
        for (color, opacity) in colors {
            let e = max_error(path, &t, color, opacity);
            assert!(e <= 1, "{name} {color:?} x {opacity}: {e}");
            worst = worst.max(e);
        }
    }
    println!("worst channel error: {worst}/255");
}

#[test]
fn bgra_is_rgba_with_red_and_blue_swapped() {
    let mut spans = Spans::new();
    let path = polygon(&[(3.2, 2.9), (37.7, 9.1), (11.4, 29.3)]);
    Rasterizer::new().fill(
        &path,
        &Affine::IDENTITY,
        FillRule::NonZero,
        W as u32,
        H as u32,
        &mut spans,
    );
    let paint = Paint::Solid(Color::new(0.9, 0.4, 0.1, 0.8));
    let mut rgba = surface_buf();
    Surface::new(
        &mut rgba,
        W as u32,
        H as u32,
        W * 4,
        PixelFormat::Rgba8Premul,
    )
    .unwrap()
    .fill(&spans, &paint, 0.7);
    let mut bgra = surface_buf();
    for px in bgra.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    Surface::new(
        &mut bgra,
        W as u32,
        H as u32,
        W * 4,
        PixelFormat::Bgra8Premul,
    )
    .unwrap()
    .fill(&spans, &paint, 0.7);
    for (a, b) in rgba.as_chunks::<4>().0.iter().zip(bgra.as_chunks::<4>().0) {
        assert_eq!([a[2], a[1], a[0], a[3]], *b);
    }
}

#[test]
fn transparent_paint_changes_nothing() {
    let mut spans = Spans::new();
    let path = polygon(&[(0.0, 0.0), (40.0, 0.0), (40.0, 32.0)]);
    Rasterizer::new().fill(
        &path,
        &Affine::IDENTITY,
        FillRule::NonZero,
        W as u32,
        H as u32,
        &mut spans,
    );
    for (color, opacity) in [
        (Color::WHITE, 0.0),
        (Color::WHITE, f32::NAN),
        (Color::WHITE, -1.0),
        (Color::new(1.0, 1.0, 1.0, 0.0), 1.0),
        (Color::new(1.0, 1.0, 1.0, 0.001), 1.0), // rounds to alpha 0
    ] {
        let mut buf = surface_buf();
        Surface::new(
            &mut buf,
            W as u32,
            H as u32,
            W * 4,
            PixelFormat::Rgba8Premul,
        )
        .unwrap()
        .fill(&spans, &Paint::Solid(color), opacity);
        assert_eq!(buf, surface_buf(), "{color:?} x {opacity}");
    }
}

#[test]
fn spans_from_a_larger_surface_are_cut() {
    // Spans made for 100 x 100 painted into 10 x 10, with padding between rows.
    let mut spans = Spans::new();
    let path = polygon(&[(-5.0, -5.0), (100.0, -5.0), (100.0, 100.0), (-5.0, 100.0)]);
    Rasterizer::new().fill(
        &path,
        &Affine::IDENTITY,
        FillRule::NonZero,
        100,
        100,
        &mut spans,
    );
    let stride = 10 * 4 + 8;
    let mut buf = vec![7_u8; stride * 10];
    let mut s = Surface::new(&mut buf, 10, 10, stride, PixelFormat::Rgba8Premul).unwrap();
    s.fill(&spans, &Paint::Solid(Color::BLACK), 1.0);
    for y in 0..10 {
        let row = &buf[y * stride..][..stride];
        assert!(
            row[..40]
                .as_chunks::<4>()
                .0
                .iter()
                .all(|px| *px == [0, 0, 0, 255])
        );
        assert_eq!(&row[40..], &[7; 8], "padding of row {y} touched");
    }
}

/// One pixel's expected value: the f64 formula, rounded.
fn reference(src: [u8; 4], c: u8, dst: [u8; 4]) -> [u8; 4] {
    let c = c as f64 / 255.0;
    let sa = src[3] as f64 / 255.0;
    let mut out = [0; 4];
    for ch in 0..4 {
        out[ch] = (src[ch] as f64 * c + dst[ch] as f64 * (1.0 - sa * c)).round() as u8;
    }
    out
}

fn premul_pixel() -> impl Strategy<Value = [u8; 4]> {
    (any::<u8>(), any::<u8>(), any::<u8>(), any::<u8>())
        .prop_map(|(r, g, b, a)| [r.min(a), g.min(a), b.min(a), a])
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2048))]

    /// Any premultiplied destination, any colour and opacity, any coverage: the surface holds
    /// the f64 source-over formula rounded, of the paint as stored (rounded to 8 bits once).
    #[test]
    fn fill_equals_rounded_formula(
        dst in prop::collection::vec(premul_pixel(), 8),
        rgba in (0.0_f32..=1.0, 0.0_f32..=1.0, 0.0_f32..=1.0, 0.0_f32..=1.0),
        opacity in 0.0_f32..=1.0,
        coverage in prop::collection::vec(1_u8..=255, 8),
    ) {
        let color = Color::new(rgba.0, rgba.1, rgba.2, rgba.3);
        let mut buf: Vec<u8> = dst.iter().flatten().copied().collect();
        // One pixel per coverage value, drawn as strips as wide as the coverage.
        let mut s = Surface::new(&mut buf, 8, 1, 32, PixelFormat::Rgba8Premul).unwrap();
        let spans = one_row(&coverage);
        s.fill(&spans, &Paint::Solid(color), opacity);
        let a = color.a * opacity;
        let q = |v: f32| (v * 255.0 + 0.5) as u8;
        let src = [q(color.r * a), q(color.g * a), q(color.b * a), q(a)];
        for (x, &c) in coverage.iter().enumerate() {
            let got = s.pixel(x as u32, 0).unwrap();
            prop_assert_eq!(got, reference(src, c, dst[x]), "pixel {} coverage {}", x, c);
        }
    }
}

/// Spans with the given coverage per pixel on row 0, made by rasterizing one vertical strip
/// per pixel whose width is the coverage.
fn one_row(coverage: &[u8]) -> Spans {
    let mut path = Path::new();
    for (x, &c) in coverage.iter().enumerate() {
        let x0 = x as f32;
        let w = c as f32 / 255.0;
        path.push_rect(p(x0 + w / 2.0, 0.5), p(w, 1.0), 0.0, Direction::Clockwise);
    }
    let mut spans = Spans::new();
    Rasterizer::new().fill(
        &path,
        &Affine::IDENTITY,
        FillRule::NonZero,
        coverage.len() as u32,
        1,
        &mut spans,
    );
    // Check the strips came out with exactly the coverage asked for.
    let mut got = vec![0_u8; coverage.len()];
    for &Span {
        x,
        len,
        coverage: c,
    } in spans.row(0)
    {
        for i in x..x + len {
            got[i as usize] = c;
        }
    }
    assert_eq!(got, coverage);
    spans
}
