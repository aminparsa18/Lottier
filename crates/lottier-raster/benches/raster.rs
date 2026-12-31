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
use lottier_raster::{
    BlendMode, Canvas, Color, ColorStop, ColorTable, FillRule, Image, ImagePaint, Layers,
    LinearGradient, MaskMode, MaskOp, MatteKind, OpacityStop, Paint, PixelFormat, RadialGradient,
    Rasterizer, Spans, Surface,
};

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
    bench_paint_with(bencher, size, &Paint::Solid(color));
}

fn bench_paint_with(bencher: Bencher, size: u32, paint: &Paint<'_>) {
    bench_paint_path(bencher, size, &scaled(&shape("ellipse"), size), paint);
}

fn bench_paint_path(bencher: Bencher, size: u32, path: &Path, paint: &Paint<'_>) {
    let mut spans = Spans::new();
    Rasterizer::new().fill(
        path,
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
            surface.fill(divan::black_box(&spans), paint, 1.0);
        });
}

/// Clearing a whole surface to transparent, as every frame starts (planning-render.md D1).
#[divan::bench(args = SIZES)]
fn clear_surface(bencher: Bencher, size: u32) {
    let stride = size as usize * 4;
    let mut buf = vec![7_u8; stride * size as usize];
    bencher
        .counter(ItemsCount::new(size as usize * size as usize))
        .bench_local(|| {
            let mut surface =
                Surface::new(&mut buf, size, size, stride, PixelFormat::Rgba8Premul).unwrap();
            surface.clear(divan::black_box(Color::TRANSPARENT));
        });
}

#[divan::bench(args = SIZES)]
fn paint_opaque(bencher: Bencher, size: u32) {
    bench_paint(bencher, size, Color::new(0.9, 0.3, 0.2, 1.0));
}

/// Painting a thin opaque stroke's outline (a 1.5 px stroke around the ellipse): mostly edge
/// pixels, spans of one pixel with partial coverage, as most of a typical frame's spans are.
#[divan::bench(args = SIZES)]
fn paint_stroked_ellipse(bencher: Bencher, size: u32) {
    let style = StrokeStyle {
        width: 1.5,
        cap: LineCap::Butt,
        join: LineJoin::Round,
        miter_limit: 4.0,
    };
    let mut outline = Path::new();
    Stroker::new().stroke(&scaled(&shape("ellipse"), size), &style, 0.25, &mut outline);
    let paint = Paint::Solid(Color::new(0.9, 0.3, 0.2, 1.0));
    bench_paint_path(bencher, size, &outline, &paint);
}

#[divan::bench(args = SIZES)]
fn paint_translucent(bencher: Bencher, size: u32) {
    bench_paint(bencher, size, Color::new(0.9, 0.3, 0.2, 0.5));
}

/// A 256 x 256 opaque image of smooth colours (M7.3).
fn image_pixels() -> Vec<u8> {
    let mut px = Vec::with_capacity(256 * 256 * 4);
    for y in 0..256_u32 {
        for x in 0..256_u32 {
            px.extend_from_slice(&[x as u8, y as u8, ((x + y) / 2) as u8, 255]);
        }
    }
    px
}

/// An image stretched over the ellipse's square (M7.3): bilinear sampling per pixel. Scaled up
/// at 512 and 1024 px, down at 64.
#[divan::bench(args = SIZES)]
fn paint_image(bencher: Bencher, size: u32) {
    let px = image_pixels();
    let image = Image::new(&px, 256, 256).unwrap();
    let k = size as f32 / 256.0;
    let paint = Paint::Image(ImagePaint {
        image,
        transform: Affine::scale(k, k),
        source: None,
    });
    bench_paint_with(bencher, size, &paint);
}

/// The same image rotated by 30 degrees about the surface's centre.
#[divan::bench(args = SIZES)]
fn paint_image_rotated(bencher: Bencher, size: u32) {
    let px = image_pixels();
    let image = Image::new(&px, 256, 256).unwrap();
    let k = size as f32 / 256.0;
    let c = size as f32 / 2.0;
    let transform = Affine::scale(k, k)
        .then(Affine::translate(-c, -c))
        .then(Affine::rotate_degrees(30.0))
        .then(Affine::translate(c, c));
    bench_paint_with(
        bencher,
        size,
        &Paint::Image(ImagePaint {
            image,
            transform,
            source: None,
        }),
    );
}

fn table() -> ColorTable {
    let stop = |offset, color| ColorStop { offset, color };
    ColorTable::new(
        &[
            stop(0.0, [0.9, 0.1, 0.3]),
            stop(0.5, [0.2, 0.6, 0.5]),
            stop(1.0, [0.4, 0.95, 0.0]),
        ],
        &[],
    )
}

/// A linear gradient across the ellipse (R3): a table lookup per pixel.
#[divan::bench(args = SIZES)]
fn paint_linear_gradient(bencher: Bencher, size: u32) {
    let table = table();
    let s = size as f32;
    let paint = Paint::LinearGradient(LinearGradient {
        table: &table,
        start: Point::new(0.1 * s, 0.2 * s),
        end: Point::new(0.9 * s, 0.7 * s),
        transform: Affine::IDENTITY,
    });
    bench_paint_with(bencher, size, &paint);
}

/// A nearly vertical linear gradient: long runs of one table entry along each row.
#[divan::bench(args = SIZES)]
fn paint_linear_gradient_vertical(bencher: Bencher, size: u32) {
    let table = table();
    let s = size as f32;
    let paint = Paint::LinearGradient(LinearGradient {
        table: &table,
        start: Point::new(0.45 * s, 0.1 * s),
        end: Point::new(0.55 * s, 0.9 * s),
        transform: Affine::IDENTITY,
    });
    bench_paint_with(bencher, size, &paint);
}

/// A linear gradient whose opacity runs from 100% to 30%: every pixel is blended.
#[divan::bench(args = SIZES)]
fn paint_linear_gradient_translucent(bencher: Bencher, size: u32) {
    let stop = |offset, color| ColorStop { offset, color };
    let table = ColorTable::new(
        &[stop(0.0, [0.9, 0.1, 0.3]), stop(1.0, [0.4, 0.95, 0.0])],
        &[
            OpacityStop {
                offset: 0.0,
                opacity: 1.0,
            },
            OpacityStop {
                offset: 1.0,
                opacity: 0.3,
            },
        ],
    );
    let s = size as f32;
    let paint = Paint::LinearGradient(LinearGradient {
        table: &table,
        start: Point::new(0.1 * s, 0.2 * s),
        end: Point::new(0.9 * s, 0.7 * s),
        transform: Affine::IDENTITY,
    });
    bench_paint_with(bencher, size, &paint);
}

/// A radial gradient with a highlight (R3): a square root per pixel.
#[divan::bench(args = SIZES)]
fn paint_radial_gradient(bencher: Bencher, size: u32) {
    let table = table();
    let s = size as f32;
    let center = Point::new(0.5 * s, 0.5 * s);
    let end = Point::new(0.95 * s, 0.5 * s);
    let paint = Paint::RadialGradient(RadialGradient {
        table: &table,
        center,
        radius: 0.45 * s,
        focal: RadialGradient::lottie_focal(center, end, 40.0, 30.0),
        transform: Affine::IDENTITY,
    });
    bench_paint_with(bencher, size, &paint);
}

/// A mask operation (R4): an ellipse's spans combined with a star's, both made once.
fn bench_mask(bencher: Bencher, size: u32, op: MaskOp) {
    let mut raster = Rasterizer::new();
    let (mut a, mut m, mut out) = (Spans::new(), Spans::new(), Spans::new());
    let id = Affine::IDENTITY;
    raster.fill(
        &scaled(&shape("ellipse"), size),
        &id,
        FillRule::NonZero,
        size,
        size,
        &mut a,
    );
    raster.fill(
        &scaled(&shape("star"), size),
        &id,
        FillRule::NonZero,
        size,
        size,
        &mut m,
    );
    bencher
        .counter(ItemsCount::new(size as usize * size as usize))
        .bench_local(|| {
            divan::black_box(&a).combine(divan::black_box(&m), op, size, size, &mut out);
            divan::black_box(out.span_count());
        });
}

/// A small drawing cut by a clip the size of the surface with fractional edges: what a
/// precomposition's clip does to each drawing inside it.
#[divan::bench(args = SIZES)]
fn clip_small_drawing(bencher: Bencher, size: u32) {
    let mut raster = Rasterizer::new();
    let (mut a, mut m, mut out) = (Spans::new(), Spans::new(), Spans::new());
    let s = size as f32;
    let small = Affine::translate(0.4 * s, 0.3 * s).then(Affine::scale(0.125, 0.125));
    raster.fill(
        &scaled(&shape("ellipse"), size),
        &small,
        FillRule::NonZero,
        size,
        size,
        &mut a,
    );
    let mut clip = Path::new();
    clip.move_to(Point::new(0.5, 0.25));
    clip.line_to(Point::new(s - 0.5, 0.25));
    clip.line_to(Point::new(s - 0.5, s - 0.75));
    clip.line_to(Point::new(0.5, s - 0.75));
    clip.close();
    raster.fill(
        &clip,
        &Affine::IDENTITY,
        FillRule::NonZero,
        size,
        size,
        &mut m,
    );
    let op = MaskOp::new(MaskMode::Intersect);
    bencher.bench_local(|| {
        divan::black_box(&a).combine(divan::black_box(&m), op, size, size, &mut out);
        divan::black_box(out.span_count());
    });
}

#[divan::bench(args = SIZES)]
fn mask_intersect(bencher: Bencher, size: u32) {
    bench_mask(bencher, size, MaskOp::new(MaskMode::Intersect));
}

/// Inverted: every row is visited across the whole width.
#[divan::bench(args = SIZES)]
fn mask_subtract_inverted(bencher: Bencher, size: u32) {
    let op = MaskOp {
        mode: MaskMode::Subtract,
        opacity: 0.8,
        inverted: true,
    };
    bench_mask(bencher, size, op);
}

/// A whole-surface layer (R5): cleared, an ellipse painted into it, composited at half
/// opacity. With `matte`, a star in a second layer is used as a luma matte first.
fn bench_layer(bencher: Bencher, size: u32, blend: BlendMode, matte: bool) {
    bench_layer_with(bencher, size, blend, matte, 0.5);
}

fn bench_layer_with(bencher: Bencher, size: u32, blend: BlendMode, matte: bool, opacity: f32) {
    let mut raster = Rasterizer::new();
    let (mut ellipse, mut star) = (Spans::new(), Spans::new());
    let id = Affine::IDENTITY;
    raster.fill(
        &scaled(&shape("ellipse"), size),
        &id,
        FillRule::NonZero,
        size,
        size,
        &mut ellipse,
    );
    raster.fill(
        &scaled(&shape("star"), size),
        &id,
        FillRule::NonZero,
        size,
        size,
        &mut star,
    );
    let stride = size as usize * 4;
    let mut buf = vec![128_u8; stride * size as usize];
    let mut layers = Layers::new();
    let paint = Paint::Solid(Color::new(0.9, 0.3, 0.2, 1.0));
    let white = Paint::Solid(Color::WHITE);
    bencher
        .counter(ItemsCount::new(size as usize * size as usize))
        .bench_local(|| {
            let surface =
                Surface::new(&mut buf, size, size, stride, PixelFormat::Rgba8Premul).unwrap();
            let mut canvas = Canvas::new(surface, &mut layers);
            canvas.push_layer(None).unwrap();
            canvas.fill(&ellipse, &paint, 1.0);
            if matte {
                canvas.push_layer(None).unwrap();
                canvas.fill(&star, &white, 1.0);
                canvas.pop_matte(MatteKind::Luma).unwrap();
            }
            canvas.pop_layer(opacity, blend, None).unwrap();
            canvas.finish();
        });
}

#[divan::bench(args = SIZES)]
fn layer_normal(bencher: Bencher, size: u32) {
    bench_layer(bencher, size, BlendMode::Normal, false);
}

#[divan::bench(args = SIZES)]
fn layer_multiply(bencher: Bencher, size: u32) {
    bench_layer(bencher, size, BlendMode::Multiply, false);
}

#[divan::bench(args = SIZES)]
fn layer_luma_matte(bencher: Bencher, size: u32) {
    bench_layer(bencher, size, BlendMode::Normal, true);
}

/// Opacity 1: the layer composite at full factor (the R6 SIMD path).
#[divan::bench(args = SIZES)]
fn layer_normal_opaque(bencher: Bencher, size: u32) {
    bench_layer_with(bencher, size, BlendMode::Normal, false, 1.0);
}
