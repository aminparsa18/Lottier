//! Offscreen layers, blend modes and track mattes (planning.md M3 step R5, D20).
//!
//! The layer's content and the background are each rendered on their own; the canvas result
//! must then equal the `f64` formulas applied to those pixels, rounded once, exactly (luma
//! mattes within 1/255: the luma weights are 16-bit).

// Test helpers may panic and index: a panic is how a test fails.
#![allow(clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use common::{p, polygon};
use lottier_geom::{Affine, Direction, Path, Rect};
use lottier_raster::{
    BlendMode, Canvas, Color, FillRule, LayerError, Layers, MAX_LAYER_DEPTH, MatteKind, Paint,
    PixelFormat, Rasterizer, Spans, Surface,
};
use proptest::prelude::*;

const W: usize = 36;
const H: usize = 30;
const FMT: PixelFormat = PixelFormat::Rgba8Premul;

fn spans_of(path: &Path) -> Spans {
    let mut s = Spans::new();
    Rasterizer::new().fill(
        path,
        &Affine::IDENTITY,
        FillRule::NonZero,
        W as u32,
        H as u32,
        &mut s,
    );
    s
}

/// One shape painted onto a transparent surface: what a layer holds after the same fill.
fn render(path: &Path, color: Color, opacity: f32) -> Vec<u8> {
    let mut buf = vec![0_u8; W * H * 4];
    Surface::new(&mut buf, W as u32, H as u32, W * 4, FMT)
        .unwrap()
        .fill(&spans_of(path), &Paint::Solid(color), opacity);
    buf
}

/// A background: a translucent gradient-like fill of varying pixels plus a shape.
fn background() -> Vec<u8> {
    let mut buf = vec![0_u8; W * H * 4];
    for (i, px) in buf.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (i % W, i / W);
        let a = ((x * 7 + y * 5) % 200 + 40) as u8;
        *px = [(x * 6 % 256) as u8 & a, a / 2, (y * 8 % 256) as u8 & a, a];
    }
    let tri = spans_of(&polygon(&[(2.0, 25.0), (30.0, 3.0), (34.0, 28.0)]));
    Surface::new(&mut buf, W as u32, H as u32, W * 4, FMT)
        .unwrap()
        .fill(&tri, &Paint::Solid(Color::new(0.1, 0.5, 0.9, 0.8)), 1.0);
    buf
}

fn blend_f64(mode: BlendMode, s: [u8; 4], d: [u8; 4], f: u8) -> [u8; 4] {
    let k = f as f64 / 255.0;
    let (sa, da) = (s[3] as f64 * k / 255.0, d[3] as f64 / 255.0);
    let mut out = [0; 4];
    for ch in 0..4 {
        let (sv, dv) = (s[ch] as f64 * k, d[ch] as f64);
        let v = match mode {
            BlendMode::Normal => sv + dv * (1.0 - sa),
            BlendMode::Screen => sv + dv - sv * dv / 255.0,
            BlendMode::Multiply => sv * dv / 255.0 + sv * (1.0 - da) + dv * (1.0 - sa),
            // `BlendMode` is non-exhaustive: a new mode needs its formula here.
            other => panic!("no reference for {other:?}"),
        };
        out[ch] = v.round() as u8;
    }
    out
}

fn px(buf: &[u8], i: usize) -> [u8; 4] {
    buf[i * 4..i * 4 + 4].try_into().unwrap()
}

/// Pixels inside `bounds` (rounded out) kept, the rest transparent.
fn cut(buf: &[u8], bounds: Option<Rect>) -> Vec<u8> {
    let Some(r) = bounds else { return buf.to_vec() };
    let (x0, y0) = (
        r.x0.floor().max(0.0) as usize,
        r.y0.floor().max(0.0) as usize,
    );
    let (x1, y1) = (r.x1.ceil().max(0.0) as usize, r.y1.ceil().max(0.0) as usize);
    let mut out = vec![0; buf.len()];
    for y in y0..y1.min(H) {
        for x in x0..x1.min(W) {
            out[(y * W + x) * 4..][..4].copy_from_slice(&px(buf, y * W + x));
        }
    }
    out
}

fn factor(opacity: f32, coverage: u8) -> u8 {
    (opacity.clamp(0.0, 1.0) * coverage as f32 + 0.5) as u8
}

fn dense_coverage(spans: &Spans) -> Vec<u8> {
    common::dense(spans, W, H)
}

fn star() -> Path {
    let mut s = Path::new();
    s.push_polystar(&lottier_geom::Polystar {
        kind: lottier_geom::PolystarKind::Star,
        center: p(18.3, 14.6),
        points: 5,
        outer_radius: 13.0,
        outer_roundness: 0.0,
        inner_radius: 6.0,
        inner_roundness: 0.0,
        rotation: 10.0,
        direction: Direction::Clockwise,
    });
    s
}

fn ellipse(cx: f32, cy: f32, w: f32, h: f32) -> Path {
    let mut e = Path::new();
    e.push_ellipse(p(cx, cy), p(w, h), Direction::Clockwise);
    e
}

/// Draws `content` in a layer over the background and pops it; returns the surface.
fn draw_layer(
    content: &Path,
    color: Color,
    bounds: Option<Rect>,
    opacity: f32,
    blend: BlendMode,
    mask: Option<&Spans>,
) -> Vec<u8> {
    let mut buf = background();
    let mut layers = Layers::new();
    let surface = Surface::new(&mut buf, W as u32, H as u32, W * 4, FMT).unwrap();
    let mut canvas = Canvas::new(surface, &mut layers);
    canvas.push_layer(bounds).unwrap();
    canvas.fill(&spans_of(content), &Paint::Solid(color), 1.0);
    canvas.pop_layer(opacity, blend, mask).unwrap();
    assert_eq!(canvas.depth(), 0);
    canvas.finish();
    buf
}

fn expected_layer(
    content: &Path,
    color: Color,
    bounds: Option<Rect>,
    opacity: f32,
    blend: BlendMode,
    mask: Option<&Spans>,
) -> Vec<u8> {
    let layer = cut(&render(content, color, 1.0), bounds);
    let bg = background();
    let cov = mask.map(dense_coverage);
    let mut out = bg.clone();
    for i in 0..W * H {
        let f = factor(opacity, cov.as_ref().map_or(255, |c| c[i]));
        out[i * 4..i * 4 + 4].copy_from_slice(&blend_f64(blend, px(&layer, i), px(&bg, i), f));
    }
    out
}

#[test]
fn every_blend_mode_opacity_mask_and_bounds() {
    let content = star();
    let color = Color::new(0.9, 0.3, 0.2, 0.85);
    let mask = spans_of(&ellipse(14.0, 16.0, 22.0, 18.0));
    for blend in [BlendMode::Normal, BlendMode::Multiply, BlendMode::Screen] {
        for opacity in [1.0, 0.45] {
            for bounds in [None, Some(Rect::new(5.5, 2.2, 27.9, 25.0))] {
                for m in [None, Some(&mask)] {
                    let got = draw_layer(&content, color, bounds, opacity, blend, m);
                    let want = expected_layer(&content, color, bounds, opacity, blend, m);
                    assert!(
                        got == want,
                        "{blend:?} opacity {opacity} bounds {bounds:?} mask {}",
                        m.is_some()
                    );
                }
            }
        }
    }
}

#[test]
fn nested_layers() {
    // Outer layer (bounds, opacity 0.7) holding a fill and an inner multiply layer (opacity 0.5).
    let a = ellipse(12.0, 12.0, 18.0, 14.0);
    let b = star();
    let (ca, cb) = (
        Color::new(0.2, 0.8, 0.3, 1.0),
        Color::new(0.9, 0.9, 0.1, 0.9),
    );
    let outer = Some(Rect::new(1.0, 1.0, 33.0, 27.0));
    let mut buf = background();
    let mut layers = Layers::new();
    let mut canvas = Canvas::new(
        Surface::new(&mut buf, W as u32, H as u32, W * 4, FMT).unwrap(),
        &mut layers,
    );
    canvas.push_layer(outer).unwrap();
    canvas.fill(&spans_of(&a), &Paint::Solid(ca), 1.0);
    canvas.push_layer(None).unwrap(); // inherits the outer bounds
    canvas.fill(&spans_of(&b), &Paint::Solid(cb), 1.0);
    canvas.pop_layer(0.5, BlendMode::Multiply, None).unwrap();
    canvas.pop_layer(0.7, BlendMode::Normal, None).unwrap();
    canvas.finish();

    let la = cut(&render(&a, ca, 1.0), outer);
    let lb = cut(&render(&b, cb, 1.0), outer);
    let bg = background();
    let mut want = vec![0; W * H * 4];
    for i in 0..W * H {
        let inner = blend_f64(
            BlendMode::Multiply,
            px(&lb, i),
            px(&la, i),
            factor(0.5, 255),
        );
        let o = blend_f64(BlendMode::Normal, inner, px(&bg, i), factor(0.7, 255));
        want[i * 4..i * 4 + 4].copy_from_slice(&o);
    }
    assert!(buf == want);
}

fn luma(p: [u8; 4]) -> f64 {
    0.2125 * p[0] as f64 + 0.7154 * p[1] as f64 + 0.0721 * p[2] as f64
}

#[test]
fn track_mattes() {
    let content = star();
    let color = Color::new(0.9, 0.4, 0.2, 1.0);
    // A matte with varying colour and alpha: an opaque grey ellipse and a translucent red one.
    let m1 = ellipse(12.0, 13.0, 20.0, 16.0);
    let m2 = ellipse(24.0, 17.0, 16.0, 14.0);
    let (c1, c2) = (
        Color::new(0.5, 0.5, 0.5, 1.0),
        Color::new(1.0, 0.1, 0.1, 0.6),
    );
    let matte_bounds = Some(Rect::new(2.0, 3.0, 33.0, 26.0));
    for kind in [
        MatteKind::Alpha,
        MatteKind::InvertedAlpha,
        MatteKind::Luma,
        MatteKind::InvertedLuma,
    ] {
        let mut buf = background();
        let mut layers = Layers::new();
        let mut canvas = Canvas::new(
            Surface::new(&mut buf, W as u32, H as u32, W * 4, FMT).unwrap(),
            &mut layers,
        );
        canvas.push_layer(None).unwrap();
        canvas.fill(&spans_of(&content), &Paint::Solid(color), 1.0);
        canvas.push_layer(matte_bounds).unwrap();
        canvas.fill(&spans_of(&m1), &Paint::Solid(c1), 1.0);
        canvas.fill(&spans_of(&m2), &Paint::Solid(c2), 1.0);
        canvas.pop_matte(kind).unwrap();
        assert_eq!(canvas.depth(), 1);
        canvas.pop_layer(1.0, BlendMode::Normal, None).unwrap();
        canvas.finish();

        let layer = render(&content, color, 1.0);
        let mut matte = render(&m1, c1, 1.0);
        Surface::new(&mut matte, W as u32, H as u32, W * 4, FMT)
            .unwrap()
            .fill(&spans_of(&m2), &Paint::Solid(c2), 1.0);
        let matte = cut(&matte, matte_bounds);
        let bg = background();
        let luma_kind = matches!(kind, MatteKind::Luma | MatteKind::InvertedLuma);
        for i in 0..W * H {
            let m = px(&matte, i);
            let g = match kind {
                MatteKind::Alpha => m[3] as f64,
                MatteKind::InvertedAlpha => 255.0 - m[3] as f64,
                MatteKind::Luma => luma(m),
                MatteKind::InvertedLuma => 255.0 - luma(m),
            };
            let mut scaled = [0_u8; 4];
            let mut alts = [0_u8; 4];
            for ch in 0..4 {
                let l = px(&layer, i)[ch] as f64;
                scaled[ch] = (l * g.round() / 255.0).round() as u8;
                // With 16-bit luma weights, g may round the other way near a boundary.
                alts[ch] = (l * (g.round() + if g.fract() >= 0.5 { -1.0 } else { 1.0 }) / 255.0)
                    .round() as u8;
            }
            let want = blend_f64(BlendMode::Normal, scaled, px(&bg, i), 255);
            let alt = blend_f64(BlendMode::Normal, alts, px(&bg, i), 255);
            let got = px(&buf, i);
            assert!(
                got == want || (luma_kind && got == alt),
                "{kind:?} pixel {i}: {got:?} want {want:?}"
            );
        }
    }
}

#[test]
fn bgra_luma_matte_is_rgba_swapped() {
    let run = |format: PixelFormat| {
        let mut buf = vec![0_u8; W * H * 4];
        let mut layers = Layers::new();
        let mut canvas = Canvas::new(
            Surface::new(&mut buf, W as u32, H as u32, W * 4, format).unwrap(),
            &mut layers,
        );
        canvas.push_layer(None).unwrap();
        canvas.fill(
            &spans_of(&star()),
            &Paint::Solid(Color::new(0.3, 0.6, 0.9, 1.0)),
            1.0,
        );
        canvas.push_layer(None).unwrap();
        canvas.fill(
            &spans_of(&ellipse(14.0, 14.0, 24.0, 20.0)),
            &Paint::Solid(Color::new(1.0, 0.2, 0.0, 1.0)),
            1.0,
        );
        canvas.pop_matte(MatteKind::Luma).unwrap();
        canvas.pop_layer(0.9, BlendMode::Screen, None).unwrap();
        canvas.finish();
        buf
    };
    let (rgba, bgra) = (run(PixelFormat::Rgba8Premul), run(PixelFormat::Bgra8Premul));
    for (a, b) in rgba.as_chunks::<4>().0.iter().zip(bgra.as_chunks::<4>().0) {
        assert_eq!([a[2], a[1], a[0], a[3]], *b);
    }
}

#[test]
fn errors_and_edge_cases() {
    let mut buf = background();
    let mut layers = Layers::new();
    let mut canvas = Canvas::new(
        Surface::new(&mut buf, W as u32, H as u32, W * 4, FMT).unwrap(),
        &mut layers,
    );
    assert_eq!(
        canvas.pop_layer(1.0, BlendMode::Normal, None),
        Err(LayerError::NoLayer)
    );
    assert_eq!(canvas.pop_matte(MatteKind::Alpha), Err(LayerError::NoLayer));
    canvas.push_layer(None).unwrap();
    assert_eq!(
        canvas.pop_matte(MatteKind::Alpha),
        Err(LayerError::NoMatteTarget)
    );
    assert_eq!(canvas.depth(), 1);
    for _ in 1..MAX_LAYER_DEPTH {
        canvas
            .push_layer(Some(Rect::new(0.0, 0.0, 2.0, 2.0)))
            .unwrap();
    }
    assert_eq!(canvas.push_layer(None), Err(LayerError::TooDeep));
    assert_eq!(canvas.depth(), MAX_LAYER_DEPTH);
    // Open layers are dropped by finish: the surface is unchanged.
    canvas.fill(&spans_of(&star()), &Paint::Solid(Color::BLACK), 1.0);
    canvas.finish();
    assert!(buf == background());

    // A layer outside the surface covers nothing: drawing and popping it change nothing.
    let mut canvas = Canvas::new(
        Surface::new(&mut buf, W as u32, H as u32, W * 4, FMT).unwrap(),
        &mut layers,
    );
    canvas
        .push_layer(Some(Rect::new(100.0, 100.0, 120.0, 130.0)))
        .unwrap();
    canvas.fill(&spans_of(&star()), &Paint::Solid(Color::BLACK), 1.0);
    canvas.pop_layer(1.0, BlendMode::Normal, None).unwrap();
    // Opacity 0 or NaN composites nothing.
    for o in [0.0, f32::NAN] {
        canvas.push_layer(None).unwrap();
        canvas.fill(&spans_of(&star()), &Paint::Solid(Color::BLACK), 1.0);
        canvas.pop_layer(o, BlendMode::Screen, None).unwrap();
    }
    canvas.finish();
    assert!(buf == background());
}

#[test]
fn layer_buffers_are_reused_across_frames() {
    let mut layers = Layers::new();
    let frame = |layers: &mut Layers| {
        let mut buf = background();
        let mut canvas = Canvas::new(
            Surface::new(&mut buf, W as u32, H as u32, W * 4, FMT).unwrap(),
            layers,
        );
        canvas.push_layer(None).unwrap();
        canvas.fill(&spans_of(&star()), &Paint::Solid(Color::WHITE), 1.0);
        canvas.pop_layer(0.5, BlendMode::Normal, None).unwrap();
        canvas.finish();
        buf
    };
    let first = frame(&mut layers);
    let second = frame(&mut layers);
    // A reused buffer starts transparent again: the second frame equals the first.
    assert!(first == second);
}

fn shape() -> impl Strategy<Value = Path> {
    prop::collection::vec((-4.0_f32..40.0, -4.0_f32..34.0), 3..7).prop_map(|pts| polygon(&pts))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    /// Random content, colour, bounds, opacity, blend mode and mask: the canvas equals the
    /// formulas on the separately rendered pixels, exactly.
    #[test]
    fn layer_equals_formula(
        content in shape(),
        mask_shape in prop::option::of(shape()),
        rgba in (0.0_f32..=1.0, 0.0_f32..=1.0, 0.0_f32..=1.0, 0.0_f32..=1.0),
        bounds in prop::option::of((-5.0_f32..30.0, -5.0_f32..25.0, 1.0_f32..40.0, 1.0_f32..35.0)),
        opacity in 0.0_f32..=1.0,
        blend in prop::sample::select(vec![BlendMode::Normal, BlendMode::Multiply, BlendMode::Screen]),
    ) {
        let color = Color::new(rgba.0, rgba.1, rgba.2, rgba.3);
        let bounds = bounds.map(|(x, y, w, h)| Rect::new(x, y, x + w, y + h));
        let mask = mask_shape.as_ref().map(spans_of);
        let got = draw_layer(&content, color, bounds, opacity, blend, mask.as_ref());
        let want = expected_layer(&content, color, bounds, opacity, blend, mask.as_ref());
        let bad = (0..W * H).find(|&i| px(&got, i) != px(&want, i));
        prop_assert!(bad.is_none(), "pixel {:?}: {:?} want {:?}", bad, bad.map(|i| px(&got, i)), bad.map(|i| px(&want, i)));
    }
}
