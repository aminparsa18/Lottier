//! Image paint (planning.md M7.3) against an independent `f64` evaluation: the transform
//! inverted in `f64`, the four texels around each pixel centre mixed by distance with positions
//! clamped to the image, times the opacity, then rounded to 8 bits as the paint is stored (as
//! for gradients, R3), composited with the exact coverage (D17) over a background. Every pixel
//! is within 1/255 of it (the coverage's rounding, or an `f32` colour that rounds the other way
//! at a tie); where texel centres fall on pixel centres and coverage is full, it is exact.

#![allow(clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use common::{Exact, polygon};
use lottier_geom::{Affine, Path, Point, Rect};
use lottier_raster::{FillRule, Image, ImagePaint, Paint, PixelFormat, Rasterizer, Spans, Surface};

const W: usize = 48;
const H: usize = 40;

/// A premultiplied image with varied colours and alpha (some texels transparent, some opaque).
fn pixels(w: usize, h: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let a = match (x * 7 + y * 3) % 5 {
                0 => 0,
                1 | 2 => 255,
                k => (k * 61) as u32,
            };
            let ch = |s: usize| ((((x * 37 + y * 91 + s * 53) % 256) as u32 * a) / 255) as u8;
            out.extend_from_slice(&[ch(0), ch(1), ch(2), a as u8]);
        }
    }
    out
}

fn background(x: usize, y: usize) -> [u8; 4] {
    let a = ((x * 29 + y * 13) % 256) as u8;
    [((x * 5) % 256) as u8 & a, a / 3, a, a]
}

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

/// The paint's premultiplied colour at surface pixel (x, y), rounded as stored, in [0, 255].
#[allow(clippy::too_many_arguments)]
fn reference(
    px: &[u8],
    w: usize,
    h: usize,
    t: &Affine,
    opacity: f64,
    source: [f64; 4],
    x: usize,
    y: usize,
) -> [f64; 4] {
    let i = invert(t);
    let (sx, sy) = (x as f64 + 0.5, y as f64 + 0.5);
    // Clamped half a pixel inside the source rectangle (Skia's strict source rectangle), cut
    // to the image first; one under a pixel wide is its middle.
    let range = |a: f64, b: f64, size: f64| {
        let (a, b) = (a.clamp(0.0, size), b.clamp(0.0, size));
        let (lo, hi) = (a.min(b) + 0.5, a.max(b) - 0.5);
        if lo <= hi {
            (lo, hi)
        } else {
            ((a + b) / 2.0, (a + b) / 2.0)
        }
    };
    let (x0, x1) = range(source[0], source[2], w as f64);
    let (y0, y1) = range(source[1], source[3], h as f64);
    let (u, v) = (
        (i[0] * sx + i[2] * sy + i[4]).clamp(x0, x1) - 0.5,
        (i[1] * sx + i[3] * sy + i[5]).clamp(y0, y1) - 0.5,
    );
    let (fu, fv) = (u.floor(), v.floor());
    let (tx, ty) = (u - fu, v - fv);
    let texel = |cx: f64, cy: f64| {
        let cx = cx.clamp(0.0, (w - 1) as f64) as usize;
        let cy = cy.clamp(0.0, (h - 1) as f64) as usize;
        let k = (cy * w + cx) * 4;
        [px[k], px[k + 1], px[k + 2], px[k + 3]].map(f64::from)
    };
    let (a, b, c, d) = (
        texel(fu, fv),
        texel(fu + 1.0, fv),
        texel(fu, fv + 1.0),
        texel(fu + 1.0, fv + 1.0),
    );
    let mut out = [0.0; 4];
    for k in 0..4 {
        let top = a[k] * (1.0 - tx) + b[k] * tx;
        let bottom = c[k] * (1.0 - tx) + d[k] * tx;
        out[k] = ((top * (1.0 - ty) + bottom * ty) * opacity).round();
    }
    for k in 0..3 {
        out[k] = out[k].min(out[3]);
    }
    out
}

struct Case {
    w: usize,
    h: usize,
    transform: Affine,
    opacity: f32,
    /// Fill the image's own rectangle (else a rectangle past every surface edge, so the edge
    /// clamp shows).
    own_rect: bool,
    format: PixelFormat,
    /// The part of the image that may be sampled, `[x0, y0, x1, y1]`; `None` for all of it.
    source: Option<[f32; 4]>,
}

/// The largest channel error over the surface.
fn error(case: &Case) -> u32 {
    let px = pixels(case.w, case.h);
    let image = Image::new(&px, case.w as u32, case.h as u32).unwrap();
    let paint = Paint::Image(ImagePaint {
        image,
        transform: case.transform,
        source: case.source.map(|[a, b, c, d]| Rect::new(a, b, c, d)),
    });
    let source = case
        .source
        .unwrap_or([0.0, 0.0, case.w as f32, case.h as f32])
        .map(f64::from);
    let (path, path_transform): (Path, Affine) = if case.own_rect {
        let (w, h) = (case.w as f32, case.h as f32);
        (
            polygon(&[(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)]),
            case.transform,
        )
    } else {
        (
            polygon(&[
                (-5.0, -5.0),
                (W as f32 + 5.0, -5.0),
                (W as f32 + 5.0, H as f32 + 5.0),
                (-5.0, H as f32 + 5.0),
            ]),
            Affine::IDENTITY,
        )
    };
    let mut spans = Spans::new();
    Rasterizer::new().fill(
        &path,
        &path_transform,
        FillRule::NonZero,
        W as u32,
        H as u32,
        &mut spans,
    );
    let bgra = case.format == PixelFormat::Bgra8Premul;
    let order = |c: [u8; 4]| if bgra { [c[2], c[1], c[0], c[3]] } else { c };
    let mut buf = vec![0_u8; W * H * 4];
    for y in 0..H {
        for x in 0..W {
            buf[(y * W + x) * 4..][..4].copy_from_slice(&order(background(x, y)));
        }
    }
    let mut s = Surface::new(&mut buf, W as u32, H as u32, W * 4, case.format).unwrap();
    s.fill(&spans, &paint, case.opacity);
    let exact = Exact::new(&path, &path_transform, 0.25, FillRule::NonZero, W, H);
    let mut worst = 0;
    for y in 0..H {
        for x in 0..W {
            let c = exact.coverage[y * W + x];
            let bg = background(x, y);
            let src = reference(
                &px,
                case.w,
                case.h,
                &case.transform,
                case.opacity as f64,
                source,
                x,
                y,
            );
            let got = order(s.pixel(x as u32, y as u32).unwrap());
            for ch in 0..4 {
                let want = src[ch] * c + bg[ch] as f64 * (1.0 - src[3] / 255.0 * c);
                let e = (got[ch] as i32 - want.round() as i32).unsigned_abs();
                worst = worst.max(e);
                assert!(
                    e <= 1,
                    "pixel ({x}, {y}) channel {ch}: {} vs {want:.3}",
                    got[ch]
                );
            }
        }
    }
    worst
}

fn case(w: usize, h: usize, transform: Affine) -> Case {
    Case {
        w,
        h,
        transform,
        opacity: 1.0,
        own_rect: true,
        format: PixelFormat::Rgba8Premul,
        source: None,
    }
}

#[test]
fn identity_and_whole_pixel_offsets_copy_texels() {
    // Texel centres on pixel centres: every pixel is a texel, exactly.
    assert_eq!(error(&case(9, 7, Affine::IDENTITY)), 0);
    assert_eq!(error(&case(9, 7, Affine::translate(13.0, 4.0))), 0);
}

#[test]
fn subpixel_offsets() {
    for (dx, dy) in [(0.5, 0.0), (0.25, 0.75), (3.3, 7.9)] {
        error(&case(9, 7, Affine::translate(dx, dy)));
    }
}

#[test]
fn scaled_up_and_down() {
    error(&case(
        7,
        5,
        Affine::scale(4.7, 3.3).then(Affine::translate(6.2, 3.1)),
    ));
    error(&case(
        40,
        30,
        Affine::scale(0.37, 0.61).then(Affine::translate(9.5, 4.25)),
    ));
    // Mirrored.
    error(&case(
        7,
        5,
        Affine::scale(-3.0, 2.0).then(Affine::translate(30.0, 8.0)),
    ));
}

#[test]
fn rotated_and_skewed() {
    let t = Affine::rotate_degrees(30.0)
        .then(Affine::scale(3.0, 3.0))
        .then(Affine::translate(24.0, 4.0));
    error(&case(8, 6, t));
    error(&case(8, 6, Affine::new(2.0, 0.7, -1.1, 3.0, 20.0, 3.0)));
}

#[test]
fn opacity_formats_and_edges() {
    let t = Affine::scale(4.0, 4.0).then(Affine::translate(5.5, 3.25));
    error(&Case {
        opacity: 0.6,
        ..case(7, 5, t)
    });
    error(&Case {
        format: PixelFormat::Bgra8Premul,
        ..case(7, 5, t)
    });
    // Past the image's rectangle: its edge texels, stretched.
    error(&Case {
        own_rect: false,
        ..case(7, 5, t)
    });
    // One pixel, everywhere.
    error(&Case {
        own_rect: false,
        ..case(1, 1, Affine::scale(10.0, 10.0))
    });
}

#[test]
fn source_rectangles() {
    // Part of the image, scaled up, over the whole surface: samples stay inside the part,
    // whole or fractional, and a part under a pixel wide samples its middle.
    let t = Affine::scale(4.0, 4.0).then(Affine::translate(3.0, 2.5));
    for source in [
        [2.0, 1.0, 6.0, 4.0],
        [1.25, 0.5, 5.75, 3.4],
        [3.2, 2.0, 3.6, 2.9],
        [-4.0, -2.0, 30.0, 30.0],
        [6.0, 4.0, 2.0, 1.0],
    ] {
        error(&Case {
            own_rect: false,
            source: Some(source),
            ..case(8, 6, t)
        });
    }
}

#[test]
fn degenerate_paints_draw_nothing() {
    let px = pixels(2, 2);
    let image = Image::new(&px, 2, 2).unwrap();
    let path = polygon(&[(0.0, 0.0), (8.0, 0.0), (8.0, 8.0), (0.0, 8.0)]);
    let mut spans = Spans::new();
    Rasterizer::new().fill(
        &path,
        &Affine::IDENTITY,
        FillRule::NonZero,
        8,
        8,
        &mut spans,
    );
    for t in [
        Affine::scale(0.0, 1.0),
        Affine::new(f32::INFINITY, 0.0, 0.0, 1.0, 0.0, 0.0),
    ] {
        let mut buf = vec![7_u8; 8 * 8 * 4];
        let mut s = Surface::new(&mut buf, 8, 8, 32, PixelFormat::Rgba8Premul).unwrap();
        s.fill(
            &spans,
            &Paint::Image(ImagePaint {
                image,
                transform: t,
                source: None,
            }),
            1.0,
        );
        assert!(buf.iter().all(|&b| b == 7));
    }
    let _ = Point::new(0.0, 0.0);
}
