//! Coverage-rate benchmarks for the rasterizer (planning.md §5, M3 R1): the baseline that later
//! speed changes (band height, SIMD in R6) must beat.
//!
//! `cargo bench -p lottier-raster --bench raster`. Each shape is scaled to fill most of a
//! square surface of 64, 256, 512 or 1024 px; the time is one `Rasterizer::fill` into reused
//! buffers (the steady state), and the counter is the surface's pixels.

#![allow(missing_docs, clippy::unwrap_used)]

use divan::Bencher;
use divan::counter::ItemsCount;
use lottier_geom::{
    Affine, Direction, LineCap, LineJoin, Path, Point, Polystar, PolystarKind, StrokeStyle, Stroker,
};
use lottier_raster::{Color, FillRule, Paint, PixelFormat, Rasterizer, Spans, Surface};

const SIZES: &[u32] = &[64, 256, 512, 1024];

fn main() {
    divan::main();
}

/// Shapes drawn in a unit square (0..1), scaled to the surface by the benchmark.
fn shape(name: &str) -> Path {
    let mut path = Path::new();
    let c = Point::new(0.5, 0.5);
    match name {
        "ellipse" => path.push_ellipse(c, Point::new(0.9, 0.7), Direction::Clockwise),
        "star" => path.push_polystar(&Polystar {
            kind: PolystarKind::Star,
            center: c,
            points: 7,
            outer_radius: 0.45,
            outer_roundness: 0.0,
            inner_radius: 0.2,
            inner_roundness: 0.0,
            rotation: 0.0,
            direction: Direction::Clockwise,
        }),
        _ => unreachable!(),
    }
    path
}

fn scaled(path: &Path, size: u32) -> Path {
    let mut out = Path::new();
    out.extend_transformed(path, &Affine::scale(size as f32, size as f32));
    out
}

fn bench_fill(bencher: Bencher, path: Path, size: u32) {
    let mut raster = Rasterizer::new();
    let mut spans = Spans::new();
    bencher
        .counter(ItemsCount::new(size as usize * size as usize))
        .bench_local(|| {
            raster.fill(
                divan::black_box(&path),
                &Affine::IDENTITY,
                FillRule::NonZero,
                size,
                size,
                &mut spans,
            );
            divan::black_box(spans.span_count());
        });
}

#[divan::bench(args = SIZES)]
fn fill_ellipse(bencher: Bencher, size: u32) {
    bench_fill(bencher, scaled(&shape("ellipse"), size), size);
}

#[divan::bench(args = SIZES)]
fn fill_star(bencher: Bencher, size: u32) {
    bench_fill(bencher, scaled(&shape("star"), size), size);
}

/// A 1/64-of-the-size stroke around the ellipse, outline made once: mostly edges, an empty
/// middle (the case a dense accumulation buffer pays most for).
#[divan::bench(args = SIZES)]
fn fill_stroked_ellipse(bencher: Bencher, size: u32) {
    let device = scaled(&shape("ellipse"), size);
    let style = StrokeStyle {
        width: (size as f32 / 64.0).max(1.0),
        cap: LineCap::Butt,
        join: LineJoin::Round,
        miter_limit: 4.0,
    };
    let mut outline = Path::new();
    Stroker::new().stroke(&device, &style, 0.25, &mut outline);
    bench_fill(bencher, outline, size);
}

/// Painting only (R2): an ellipse's spans, made once, painted into a surface, opaque (mostly a
/// copy) and translucent (every pixel blended). The counter is the surface's pixels.
fn bench_paint(bencher: Bencher, size: u32, color: Color) {
    let mut spans = Spans::new();
    Rasterizer::new().fill(
        &scaled(&shape("ellipse"), size),
        &Affine::IDENTITY,
        FillRule::NonZero,
        size,
        size,
        &mut spans,
    );
    let stride = size as usize * 4;
    let mut buf = vec![0_u8; stride * size as usize];
    bencher
        .counter(ItemsCount::new(size as usize * size as usize))
        .bench_local(|| {
            let mut surface =
                Surface::new(&mut buf, size, size, stride, PixelFormat::Rgba8Premul).unwrap();
            surface.fill(divan::black_box(&spans), &Paint::Solid(color), 1.0);
        });
}

#[divan::bench(args = SIZES)]
fn paint_opaque(bencher: Bencher, size: u32) {
    bench_paint(bencher, size, Color::new(0.9, 0.3, 0.2, 1.0));
}

#[divan::bench(args = SIZES)]
fn paint_translucent(bencher: Bencher, size: u32) {
    bench_paint(bencher, size, Color::new(0.9, 0.3, 0.2, 0.5));
}
