//! Gradients (planning.md M3 step R3, D18) against an independent per-pixel `f64` evaluation:
//! stops interpolated directly (no table), the transform inverted in `f64`, the radial position
//! found by solving the ray-circle quadratic, then composited with the exact coverage (D17).
//!
//! Two references:
//! - **as stored**: the paint the surface is given, as for solid fills (R2): the table entry
//!   nearest the pixel's position, premultiplied with the opacity and rounded to 8 bits once.
//!   Every pixel is within 1/255 of it (the coverage's own rounding).
//! - **continuous**: the gradient at the pixel's exact position, unrounded. The 256-entry table
//!   (planning.md §3.5) moves a position by up to half an entry, up to one 8-bit step on these
//!   gradients (their steepest stop changes by 1.75 steps per entry), and its 8-bit colours are rounded once more by the blend, so a gradient
//!   whose alpha varies, drawn over a background, is within 2/255; within 1/255 otherwise.

// Test helpers may panic and index: a panic is how a test fails.
#![allow(clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use common::{Exact, p, polygon};
use lottier_geom::{Affine, Direction, Path, Point};
use lottier_raster::{
    ColorStop, ColorTable, FillRule, LinearGradient, OpacityStop, Paint, PixelFormat,
    RadialGradient, Rasterizer, Spans, Surface,
};
use proptest::prelude::*;

const W: usize = 48;
const H: usize = 40;

#[derive(Clone, Copy, Debug)]
enum Kind {
    Linear {
        start: Point,
        end: Point,
    },
    Radial {
        center: Point,
        radius: f32,
        focal: Point,
    },
}

#[derive(Clone, Debug)]
struct Case {
    kind: Kind,
    transform: Affine,
    colors: Vec<ColorStop>,
    opacities: Vec<OpacityStop>,
    opacity: f32,
}

fn cs(offset: f32, r: f32, g: f32, b: f32) -> ColorStop {
    ColorStop {
        offset,
        color: [r, g, b],
    }
}

fn os(offset: f32, opacity: f32) -> OpacityStop {
    OpacityStop { offset, opacity }
}

/// A stop list's value at `t`, in f64 (stops in order, values in [0, 1]).
fn stops_at(stops: &[(f64, Vec<f64>)], t: f64) -> Vec<f64> {
    if t <= stops[0].0 {
        return stops[0].1.clone();
    }
    for w in stops.windows(2) {
        let ((o0, v0), (o1, v1)) = (&w[0], &w[1]);
        if t < *o1 {
            let u = (t - o0) / (o1 - o0);
            return v0.iter().zip(v1).map(|(a, b)| a + (b - a) * u).collect();
        }
    }
    stops.last().unwrap().1.clone()
}

/// Inverse of an affine transform, in f64.
fn invert(m: &Affine) -> [f64; 6] {
    let (a, b, c, d, e, f) = (
        m.a as f64, m.b as f64, m.c as f64, m.d as f64, m.e as f64, m.f as f64,
    );
    let det = a * d - b * c;
    [
        d / det,
        -b / det,
        -c / det,
        a / det,
        (c * f - d * e) / det,
        (b * e - a * f) / det,
    ]
}

/// The gradient position at the centre of pixel (x, y), clamped to [0, 1].
fn position(case: &Case, x: usize, y: usize) -> f64 {
    let i = invert(&case.transform);
    let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
    let (gx, gy) = (i[0] * px + i[2] * py + i[4], i[1] * px + i[3] * py + i[5]);
    let t = match case.kind {
        Kind::Linear { start, end } => {
            let (sx, sy, dx, dy) = (
                start.x as f64,
                start.y as f64,
                (end.x - start.x) as f64,
                (end.y - start.y) as f64,
            );
            ((gx - sx) * dx + (gy - sy) * dy) / (dx * dx + dy * dy)
        }
        Kind::Radial {
            center,
            radius,
            focal,
        } => {
            // Solve |focal + s·d − center| = r for s > 0; the position is 1/s.
            let (fx, fy) = (focal.x as f64, focal.y as f64);
            let (dx, dy) = (gx - fx, gy - fy);
            let (ox, oy) = (fx - center.x as f64, fy - center.y as f64);
            let qa = dx * dx + dy * dy;
            if qa == 0.0 {
                return 0.0;
            }
            let qb = 2.0 * (dx * ox + dy * oy);
            let qc = ox * ox + oy * oy - (radius as f64).powi(2);
            let s = (-qb + (qb * qb - 4.0 * qa * qc).sqrt()) / (2.0 * qa);
            1.0 / s
        }
    };
    t.clamp(0.0, 1.0)
}

/// The paint's premultiplied colour at pixel (x, y), in [0, 255]: at the exact position and not
/// rounded, or (`stored`) at the nearest table entry and rounded to 8 bits. Near the midpoint of
/// two entries the renderer's `f32` position may round either way, so both are given.
fn paint_at(case: &Case, x: usize, y: usize, stored: bool) -> Vec<[f64; 4]> {
    let t = position(case, x, y);
    if !stored {
        return vec![color_at(case, t, false)];
    }
    let i = t * 255.0;
    if (i.fract() - 0.5).abs() < 0.01 {
        vec![
            color_at(case, i.floor() / 255.0, true),
            color_at(case, i.ceil() / 255.0, true),
        ]
    } else {
        vec![color_at(case, i.round() / 255.0, true)]
    }
}

fn color_at(case: &Case, t: f64, stored: bool) -> [f64; 4] {
    let colors: Vec<_> = case
        .colors
        .iter()
        .map(|s| (s.offset as f64, s.color.iter().map(|&v| v as f64).collect()))
        .collect();
    let rgb = stops_at(&colors, t);
    let a = if case.opacities.is_empty() {
        1.0
    } else {
        let ops: Vec<_> = case
            .opacities
            .iter()
            .map(|s| (s.offset as f64, vec![s.opacity as f64]))
            .collect();
        stops_at(&ops, t)[0]
    } * case.opacity as f64;
    let out = [
        rgb[0] * a * 255.0,
        rgb[1] * a * 255.0,
        rgb[2] * a * 255.0,
        a * 255.0,
    ];
    if stored { out.map(f64::round) } else { out }
}

fn background(x: usize, y: usize) -> [u8; 4] {
    let a = ((x * 29 + y * 13) % 256) as u8;
    [((x * 5) % 256) as u8 & a, a / 3, a, a]
}

/// Largest channel error over pixels with full exact coverage, and over the rest, against the
/// paint as stored or the continuous gradient.
fn errors(case: &Case, path: &Path, path_transform: &Affine, stored: bool) -> (u32, u32) {
    let mut spans = Spans::new();
    Rasterizer::new().fill(
        path,
        path_transform,
        FillRule::NonZero,
        W as u32,
        H as u32,
        &mut spans,
    );
    let mut buf = vec![0_u8; W * H * 4];
    for y in 0..H {
        for x in 0..W {
            buf[(y * W + x) * 4..][..4].copy_from_slice(&background(x, y));
        }
    }
    let table = ColorTable::new(&case.colors, &case.opacities);
    let paint = match case.kind {
        Kind::Linear { start, end } => Paint::LinearGradient(LinearGradient {
            table: &table,
            start,
            end,
            transform: case.transform,
        }),
        Kind::Radial {
            center,
            radius,
            focal,
        } => Paint::RadialGradient(RadialGradient {
            table: &table,
            center,
            radius,
            focal,
            transform: case.transform,
        }),
    };
    let mut s = Surface::new(
        &mut buf,
        W as u32,
        H as u32,
        W * 4,
        PixelFormat::Rgba8Premul,
    )
    .unwrap();
    s.fill(&spans, &paint, case.opacity);
    let exact = Exact::new(path, path_transform, 0.25, FillRule::NonZero, W, H);
    let (mut full, mut partial) = (0, 0);
    for y in 0..H {
        for x in 0..W {
            let c = exact.coverage[y * W + x];
            let bg = background(x, y);
            let got = s.pixel(x as u32, y as u32).unwrap();
            let e = paint_at(case, x, y, stored)
                .iter()
                .map(|src| {
                    (0..4)
                        .map(|ch| {
                            let want = src[ch] * c + bg[ch] as f64 * (1.0 - src[3] / 255.0 * c);
                            (got[ch] as i32 - want.round() as i32).unsigned_abs()
                        })
                        .max()
                        .unwrap()
                })
                .min()
                .unwrap();
            if c >= 1.0 - 1e-9 {
                full = full.max(e);
            } else {
                partial = partial.max(e);
            }
        }
    }
    (full, partial)
}

/// A rectangle past every edge of the surface: full coverage everywhere.
fn everything() -> Path {
    polygon(&[
        (-1.0, -1.0),
        (W as f32 + 1.0, -1.0),
        (W as f32 + 1.0, H as f32 + 1.0),
        (-1.0, H as f32 + 1.0),
    ])
}

fn gentle() -> Vec<ColorStop> {
    vec![
        cs(0.0, 0.9, 0.1, 0.3),
        cs(0.4, 0.2, 0.6, 0.5),
        cs(1.0, 0.4, 0.95, 0.0),
    ]
}

fn cases() -> Vec<(&'static str, Case)> {
    let lin = |start, end, transform, opacities: Vec<OpacityStop>, opacity| Case {
        kind: Kind::Linear { start, end },
        transform,
        colors: gentle(),
        opacities,
        opacity,
    };
    let rad = |center, radius, focal, transform, opacity| Case {
        kind: Kind::Radial {
            center,
            radius,
            focal,
        },
        transform,
        colors: gentle(),
        opacities: vec![],
        opacity,
    };
    let c = p(24.0, 20.0);
    vec![
        (
            "horizontal",
            lin(p(4.0, 0.0), p(44.0, 0.0), Affine::IDENTITY, vec![], 1.0),
        ),
        (
            "diagonal",
            lin(p(3.0, 37.0), p(45.0, 2.0), Affine::IDENTITY, vec![], 1.0),
        ),
        (
            "rotated and scaled",
            lin(
                p(-10.0, 0.0),
                p(10.0, 0.0),
                Affine::scale(1.8, 0.7)
                    .then(Affine::rotate_degrees(28.0))
                    .then(Affine::translate(24.0, 20.0)),
                vec![],
                1.0,
            ),
        ),
        (
            "opacity stops apart from colour stops",
            lin(
                p(0.0, 5.0),
                p(48.0, 35.0),
                Affine::IDENTITY,
                vec![os(0.0, 1.0), os(0.7, 0.3), os(1.0, 0.8)],
                1.0,
            ),
        ),
        (
            "layer opacity",
            lin(p(4.0, 0.0), p(44.0, 0.0), Affine::IDENTITY, vec![], 0.55),
        ),
        ("radial", rad(c, 22.0, c, Affine::IDENTITY, 1.0)),
        (
            "radial with highlight",
            rad(
                c,
                22.0,
                RadialGradient::lottie_focal(c, p(46.0, 20.0), 60.0, 35.0),
                Affine::IDENTITY,
                1.0,
            ),
        ),
        (
            "radial, negative highlight, skewed",
            rad(
                p(0.0, 0.0),
                16.0,
                RadialGradient::lottie_focal(p(0.0, 0.0), p(16.0, 0.0), -80.0, 200.0),
                Affine::skew(0.3, 0.1).then(Affine::translate(23.0, 21.0)),
                1.0,
            ),
        ),
        (
            "radial translucent",
            rad(c, 30.0, p(30.0, 14.0), Affine::IDENTITY, 0.4),
        ),
    ]
}

/// True when the paint's alpha changes along the gradient.
fn varying_alpha(case: &Case) -> bool {
    case.opacities
        .windows(2)
        .any(|w| w[0].opacity != w[1].opacity)
}

#[test]
fn full_coverage() {
    for (name, case) in cases() {
        let (stored, _) = errors(&case, &everything(), &Affine::IDENTITY, true);
        let (continuous, _) = errors(&case, &everything(), &Affine::IDENTITY, false);
        println!("{name:<40} as stored {stored}, continuous {continuous}");
        assert!(stored <= 1, "{name}: {stored}");
        let bound = if varying_alpha(&case) { 2 } else { 1 };
        assert!(continuous <= bound, "{name}: {continuous}");
    }
}

#[test]
fn shapes_over_a_background() {
    let mut ellipse = Path::new();
    ellipse.push_ellipse(p(0.0, 0.0), p(40.0, 30.0), Direction::Clockwise);
    let t = Affine::rotate_degrees(15.0).then(Affine::translate(24.2, 19.7));
    for (name, case) in cases() {
        let (full, partial) = errors(&case, &ellipse, &t, true);
        let (c_full, c_partial) = errors(&case, &ellipse, &t, false);
        println!(
            "{name:<40} as stored {full}/{partial}, continuous {c_full}/{c_partial} (full/partial)"
        );
        assert!(full <= 1 && partial <= 1, "{name}: {full} {partial}");
        let bound = if varying_alpha(&case) { 2 } else { 1 };
        assert!(
            c_full <= bound && c_partial <= bound,
            "{name}: {c_full} {c_partial}"
        );
    }
}

#[test]
fn degenerate_gradients() {
    let table = ColorTable::new(&[cs(0.0, 1.0, 0.0, 0.0), cs(1.0, 0.0, 0.0, 1.0)], &[]);
    let mut spans = Spans::new();
    Rasterizer::new().fill(
        &everything(),
        &Affine::IDENTITY,
        FillRule::NonZero,
        4,
        4,
        &mut spans,
    );
    let render = |paint: Paint<'_>| {
        let mut buf = vec![7_u8; 4 * 4 * 4];
        Surface::new(&mut buf, 4, 4, 16, PixelFormat::Rgba8Premul)
            .unwrap()
            .fill(&spans, &paint, 1.0);
        buf
    };
    let last = [0_u8, 0, 255, 255].repeat(16);
    let untouched = vec![7_u8; 64];
    let q = p(2.0, 2.0);
    let lin = |start, end, transform| {
        Paint::LinearGradient(LinearGradient {
            table: &table,
            start,
            end,
            transform,
        })
    };
    let rad = |radius, transform| {
        Paint::RadialGradient(RadialGradient {
            table: &table,
            center: q,
            radius,
            focal: q,
            transform,
        })
    };
    // Zero length or radius: the last colour, as SVG does.
    assert_eq!(render(lin(q, q, Affine::IDENTITY)), last);
    assert_eq!(render(rad(0.0, Affine::IDENTITY)), last);
    // Singular transform or non-finite points: nothing.
    assert_eq!(
        render(lin(q, p(3.0, 2.0), Affine::scale(1.0, 0.0))),
        untouched
    );
    assert_eq!(render(rad(2.0, Affine::scale(0.0, 0.0))), untouched);
    assert_eq!(
        render(lin(p(f32::NAN, 0.0), q, Affine::IDENTITY)),
        untouched
    );
    // Transparent stops paint nothing.
    let clear = ColorTable::new(&[cs(0.0, 1.0, 1.0, 1.0)], &[os(0.0, 0.0)]);
    let paint = Paint::LinearGradient(LinearGradient {
        table: &clear,
        start: q,
        end: p(3.0, 2.0),
        transform: Affine::IDENTITY,
    });
    assert_eq!(render(paint), untouched);
}

#[test]
fn bgra_is_rgba_with_red_and_blue_swapped() {
    let (_, case) = cases().swap_remove(6);
    let table = ColorTable::new(&case.colors, &case.opacities);
    let Kind::Radial {
        center,
        radius,
        focal,
    } = case.kind
    else {
        unreachable!()
    };
    let paint = Paint::RadialGradient(RadialGradient {
        table: &table,
        center,
        radius,
        focal,
        transform: case.transform,
    });
    let mut spans = Spans::new();
    let mut ellipse = Path::new();
    ellipse.push_ellipse(p(24.0, 20.0), p(40.0, 30.0), Direction::Clockwise);
    Rasterizer::new().fill(
        &ellipse,
        &Affine::IDENTITY,
        FillRule::NonZero,
        W as u32,
        H as u32,
        &mut spans,
    );
    let mut rgba = vec![0_u8; W * H * 4];
    let mut bgra = vec![0_u8; W * H * 4];
    Surface::new(
        &mut rgba,
        W as u32,
        H as u32,
        W * 4,
        PixelFormat::Rgba8Premul,
    )
    .unwrap()
    .fill(&spans, &paint, 0.8);
    Surface::new(
        &mut bgra,
        W as u32,
        H as u32,
        W * 4,
        PixelFormat::Bgra8Premul,
    )
    .unwrap()
    .fill(&spans, &paint, 0.8);
    for (a, b) in rgba.as_chunks::<4>().0.iter().zip(bgra.as_chunks::<4>().0) {
        assert_eq!([a[2], a[1], a[0], a[3]], *b);
    }
}

fn point(lo: f32, hi: f32) -> impl Strategy<Value = Point> {
    (lo..hi, lo..hi).prop_map(|(x, y)| p(x, y))
}

fn gradient_case() -> impl Strategy<Value = Case> {
    let linear = (point(-20.0, 68.0), point(-20.0, 68.0))
        .prop_filter("long enough", |(s, e)| (*e - *s).length() > 8.0)
        .prop_map(|(start, end)| Kind::Linear { start, end });
    let radial = (
        point(0.0, 48.0),
        8.0_f32..60.0,
        -99.0_f32..99.0,
        -180.0_f32..180.0,
    )
        .prop_map(|(center, radius, h, a)| Kind::Radial {
            center,
            radius,
            focal: RadialGradient::lottie_focal(center, center + p(radius, 0.0), h, a),
        });
    (
        prop_oneof![linear, radial],
        -60.0_f32..60.0,
        0.6_f32..1.6,
        0.0_f32..1.0,
        0.5_f32..=1.0,
    )
        .prop_map(|(kind, deg, scale, op_mid, opacity)| Case {
            kind,
            // Rotate and scale about the surface centre; the gradient stays gentle.
            transform: Affine::translate(-24.0, -20.0)
                .then(Affine::rotate_degrees(deg))
                .then(Affine::scale(scale, scale))
                .then(Affine::translate(24.0, 20.0)),
            colors: gentle(),
            opacities: vec![os(0.0, 1.0), os(0.5, op_mid), os(1.0, 1.0)],
            opacity,
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    /// Random linear and radial gradients (with highlights), transforms, opacity stops and
    /// opacities, on full coverage over a background: within 1/255 of the paint as stored, and
    /// 2/255 of the continuous gradient (its alpha varies).
    #[test]
    fn random_gradients_within_one_step(case in gradient_case()) {
        let (stored, _) = errors(&case, &everything(), &Affine::IDENTITY, true);
        prop_assert!(stored <= 1, "as stored {}", stored);
        let (continuous, _) = errors(&case, &everything(), &Affine::IDENTITY, false);
        prop_assert!(continuous <= 2, "continuous {}", continuous);
    }
}
