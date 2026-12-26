//! The rasterizer against the exact coverage reference (planning.md D17).
//!
//! Where the winding inside a pixel stays within 0 and one sign of 1, every pixel must be within
//! 1/255 of exact (both rounded to 8 bits). Pixels holding an overlap (stroke outlines overlap
//! themselves) are allowed to differ: their error and the total area error are bounded here by
//! what was measured, so a change that makes them worse fails.

// Test helpers may panic and index: a panic is how a test fails.
#![allow(clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use common::{compare, p, polygon};
use lottier_geom::{
    Affine, Direction, LineCap, LineJoin, Path, PathMeasure, Polystar, PolystarKind, StrokeStyle,
    Stroker,
};
use lottier_raster::FillRule;

const TOL: f32 = 0.25;

/// Asserts every plain pixel is within 1/255 and no pixel has overlap.
fn exact_within_one(
    name: &str,
    path: &Path,
    transform: &Affine,
    rule: FillRule,
    w: usize,
    h: usize,
) {
    let c = compare(path, transform, TOL, rule, w, h);
    assert_eq!(c.overlap_pixels, 0, "{name}: unexpected overlap ({c:?})");
    assert!(c.max_plain <= 1, "{name}: {c:?}");
}

#[test]
fn polygons() {
    let cases: &[(&str, &[(f32, f32)])] = &[
        (
            "aligned square",
            &[(4.0, 4.0), (20.0, 4.0), (20.0, 20.0), (4.0, 20.0)],
        ),
        (
            "subpixel square",
            &[(4.3, 4.7), (20.1, 4.7), (20.1, 19.2), (4.3, 19.2)],
        ),
        ("triangle", &[(3.2, 2.9), (28.7, 9.1), (11.4, 29.3)]),
        (
            "near horizontal",
            &[(0.5, 10.0), (31.5, 10.4), (31.5, 11.9), (0.5, 11.2)],
        ),
        (
            "near vertical",
            &[(10.0, 0.5), (10.3, 31.5), (11.1, 31.5), (10.9, 0.5)],
        ),
        ("sliver", &[(1.0, 1.0), (30.0, 30.0), (30.2, 30.0)]),
        ("tiny", &[(5.1, 5.1), (5.6, 5.2), (5.3, 5.8)]),
        (
            "concave",
            &[
                (2.0, 2.0),
                (30.0, 2.0),
                (16.0, 14.0),
                (30.0, 30.0),
                (2.0, 30.0),
            ],
        ),
        // Crossing every edge of the surface.
        (
            "past every edge",
            &[(-6.3, 3.1), (16.0, -7.2), (40.7, 15.5), (12.0, 38.9)],
        ),
        ("left of surface", &[(-20.0, 5.0), (8.5, 2.0), (6.2, 25.0)]),
        (
            "right of surface",
            &[(20.0, 5.0), (50.5, 12.0), (24.2, 25.0)],
        ),
        (
            "steep across x=0",
            &[(-3.0, 1.0), (2.0, 30.0), (12.0, 30.0)],
        ),
    ];
    for (name, pts) in cases {
        for rule in [FillRule::NonZero, FillRule::EvenOdd] {
            exact_within_one(name, &polygon(pts), &Affine::IDENTITY, rule, 32, 32);
        }
    }
}

#[test]
fn sub_paths_side_by_side() {
    // Disjoint shapes in one path, in both directions: no pixel holds two of them.
    let mut path = polygon(&[(1.5, 1.5), (9.5, 1.2), (5.0, 9.7)]);
    path.move_to(p(12.2, 3.0));
    path.line_to(p(12.2, 12.8));
    path.line_to(p(22.0, 12.8));
    path.close();
    path.move_to(p(3.0, 20.0));
    path.line_to(p(29.0, 21.0));
    path.line_to(p(29.0, 29.0));
    for rule in [FillRule::NonZero, FillRule::EvenOdd] {
        exact_within_one("sub-paths", &path, &Affine::IDENTITY, rule, 32, 32);
    }
}

#[test]
fn hole_in_opposite_direction() {
    let mut path = Path::new();
    path.push_rect(p(16.0, 16.0), p(24.3, 22.1), 0.0, Direction::Clockwise);
    path.push_rect(
        p(16.2, 15.7),
        p(10.4, 8.9),
        0.0,
        Direction::CounterClockwise,
    );
    for rule in [FillRule::NonZero, FillRule::EvenOdd] {
        exact_within_one("hole", &path, &Affine::IDENTITY, rule, 32, 32);
    }
}

#[test]
fn curves_under_transforms() {
    let mut ellipse = Path::new();
    ellipse.push_ellipse(p(0.0, 0.0), p(40.0, 26.0), Direction::Clockwise);
    let mut rounded = Path::new();
    rounded.push_rect(p(0.0, 0.0), p(38.0, 24.0), 7.0, Direction::CounterClockwise);
    let mut star = Path::new();
    star.push_polystar(&Polystar {
        kind: PolystarKind::Star,
        center: p(0.0, 0.0),
        points: 5,
        outer_radius: 22.0,
        outer_roundness: 30.0,
        inner_radius: 9.0,
        inner_roundness: 0.0,
        rotation: 0.0,
        direction: Direction::Clockwise,
    });
    let transforms = [
        ("translate", Affine::translate(24.3, 23.8)),
        (
            "rotate",
            Affine::rotate_degrees(33.0).then(Affine::translate(24.0, 24.0)),
        ),
        (
            "scale",
            Affine::scale(0.4, 1.3).then(Affine::translate(24.6, 24.1)),
        ),
        (
            "skew",
            Affine::skew(0.4, -0.2).then(Affine::translate(23.5, 24.5)),
        ),
        ("half off", Affine::translate(-3.0, 40.0)),
    ];
    for (shape, path) in [
        ("ellipse", &ellipse),
        ("rounded rect", &rounded),
        ("star", &star),
    ] {
        for (t_name, t) in &transforms {
            for rule in [FillRule::NonZero, FillRule::EvenOdd] {
                exact_within_one(&format!("{shape} {t_name}"), path, t, rule, 48, 48);
            }
        }
    }
}

#[test]
fn self_intersecting_pentagram() {
    // The centre has winding 2 (non-zero fills it, even-odd leaves a hole): only pixels holding
    // the inner pentagon's edges overlap, and they must differ from exact.
    let pts: Vec<(f32, f32)> = (0..5)
        .map(|i| {
            let a = (i as f32 * 144.0 - 90.0).to_radians();
            (24.3 + 20.0 * a.cos(), 24.6 + 20.0 * a.sin())
        })
        .collect();
    for rule in [FillRule::NonZero, FillRule::EvenOdd] {
        let c = compare(&polygon(&pts), &Affine::IDENTITY, TOL, rule, 48, 48);
        assert!(c.max_plain <= 1, "{rule:?}: {c:?}");
        assert!(c.overlap_pixels > 0, "{rule:?}: {c:?}");
        println!(
            "pentagram {rule:?}: {c:?} area error {:+.4}%",
            100.0 * c.area_error()
        );
    }
}

fn stroke(path: &Path, width: f32, cap: LineCap, join: LineJoin) -> Path {
    let mut out = Path::new();
    let style = StrokeStyle {
        width,
        cap,
        join,
        miter_limit: 4.0,
    };
    Stroker::new().stroke(path, &style, TOL, &mut out);
    out
}

/// Real stroke outlines (planning.md M2 notes: they overlap themselves at inner corners, and
/// closed strokes are two opposite rings). Plain pixels must be exact; the overlap pixels'
/// error and the total area error are bounded by what was measured on 2026-12-26 (D17).
#[test]
fn stroke_outlines() {
    let mut zigzag = Path::new();
    zigzag.move_to(p(4.2, 40.0));
    zigzag.line_to(p(14.0, 8.3));
    zigzag.line_to(p(24.1, 40.2));
    zigzag.line_to(p(34.0, 6.7));
    zigzag.line_to(p(43.8, 39.6));
    let mut curve = Path::new();
    curve.move_to(p(5.0, 30.0));
    curve.cubic_to(p(10.0, -5.0), p(38.0, 55.0), p(44.0, 12.0));
    let mut circle = Path::new();
    circle.push_ellipse(p(24.2, 23.9), p(30.0, 30.0), Direction::Clockwise);
    let mut rect = Path::new();
    rect.push_rect(p(24.0, 24.0), p(28.4, 20.6), 0.0, Direction::Clockwise);
    let mut rounded = Path::new();
    rounded.push_rect(
        p(24.0, 24.0),
        p(30.0, 22.0),
        6.0,
        Direction::CounterClockwise,
    );
    let triangle = polygon(&[(18.0, 18.0), (30.0, 20.0), (22.0, 30.0)]);
    let mut dashed = Path::new();
    let mut m = PathMeasure::new();
    m.set_path(&circle);
    m.dash(&[7.0, 3.0], 1.5, 10_000, &mut dashed);

    let cases: &[(&str, &Path, f32, LineCap, LineJoin)] = &[
        ("zigzag miter", &zigzag, 3.0, LineCap::Butt, LineJoin::Miter),
        (
            "zigzag round",
            &zigzag,
            3.0,
            LineCap::Round,
            LineJoin::Round,
        ),
        (
            "zigzag bevel",
            &zigzag,
            5.0,
            LineCap::Square,
            LineJoin::Bevel,
        ),
        (
            "zigzag hairline",
            &zigzag,
            0.6,
            LineCap::Butt,
            LineJoin::Miter,
        ),
        ("curve", &curve, 4.0, LineCap::Round, LineJoin::Round),
        ("circle", &circle, 2.5, LineCap::Butt, LineJoin::Miter),
        ("rect", &rect, 3.3, LineCap::Butt, LineJoin::Miter),
        (
            "rounded rect",
            &rounded,
            1.7,
            LineCap::Butt,
            LineJoin::Round,
        ),
        (
            "wider than shape",
            &triangle,
            14.0,
            LineCap::Butt,
            LineJoin::Miter,
        ),
        (
            "dashed circle",
            &dashed,
            2.0,
            LineCap::Round,
            LineJoin::Round,
        ),
    ];
    let mut worst_overlap = 0;
    let mut worst_area = 0.0_f64;
    for &(name, path, width, cap, join) in cases {
        let outline = stroke(path, width, cap, join);
        let c = compare(&outline, &Affine::IDENTITY, TOL, FillRule::NonZero, 48, 48);
        println!(
            "{name:<18} overlap px {:>3}, max error plain {} overlap {:>3}/255, area {:+.3}%",
            c.overlap_pixels,
            c.max_plain,
            c.max_overlap,
            100.0 * c.area_error()
        );
        assert!(c.max_plain <= 1, "{name}: {c:?}");
        worst_overlap = worst_overlap.max(c.max_overlap);
        worst_area = worst_area.max(c.area_error().abs());
    }
    println!(
        "worst overlap error {worst_overlap}/255, worst area error {:.3}%",
        100.0 * worst_area
    );
    assert!(worst_overlap <= MAX_STROKE_OVERLAP_ERROR, "{worst_overlap}");
    assert!(worst_area <= MAX_STROKE_AREA_ERROR, "{worst_area}");
}

/// Bounds for `stroke_outlines`: measured on 2026-12-26 as 83/255 (a curve, round joins) and
/// +1.45% (a 1.7 px rounded rectangle), plus a margin (planning.md D17, R1). The total
/// comes out above exact: an overlap is counted twice before the clamp.
const MAX_STROKE_OVERLAP_ERROR: u32 = 96;
const MAX_STROKE_AREA_ERROR: f64 = 0.02;
