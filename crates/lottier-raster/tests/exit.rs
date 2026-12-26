//! M3 exit (planning.md R7): the rasterizer on every primitive shape against the exact coverage
//! reference (D17).
//!
//! - Fills (rectangles, rounded rectangles, ellipses, stars and polygons from `lottier-geom`'s
//!   builders, at several sizes and transforms, inside the surface and across each edge, in both
//!   fill rules): every pixel within 1/255.
//! - Strokes (open and closed paths, every cap and join, hairline to wide, dashed): every pixel
//!   without an overlap within 1/255; pixels holding an overlap edge, and the total coverage,
//!   within the bounds measured here and recorded in planning.md (R7).
//!
//! Paint, gradients, masks and layers are checked against the formulas on stored values in
//! `fill.rs`, `gradient.rs`, `mask.rs` and `layers.rs`.

// Test helpers may panic and index: a panic is how a test fails.
#![allow(clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use common::{Comparison, compare, p, polygon};
use lottier_geom::{
    Affine, Direction, LineCap, LineJoin, Path, PathMeasure, Polystar, PolystarKind, StrokeStyle,
    Stroker,
};
use lottier_raster::FillRule;

const SIZE: usize = 48;
const TOL: f32 = 0.25;

/// Primitive fills, built around the origin.
fn primitives() -> Vec<(String, Path)> {
    let mut out = Vec::new();
    for (w, h) in [(30.0, 20.0), (7.3, 3.1), (1.4, 0.8)] {
        for dir in [Direction::Clockwise, Direction::CounterClockwise] {
            let mut r = Path::new();
            r.push_rect(p(0.0, 0.0), p(w, h), 0.0, dir);
            out.push((format!("rect {w}x{h} {dir:?}"), r));
            let mut rr = Path::new();
            rr.push_rect(p(0.0, 0.0), p(w, h), h * 0.3, dir);
            out.push((format!("rounded rect {w}x{h} {dir:?}"), rr));
            let mut e = Path::new();
            e.push_ellipse(p(0.0, 0.0), p(w, h), dir);
            out.push((format!("ellipse {w}x{h} {dir:?}"), e));
        }
    }
    for (kind, points, outer, inner, roundness) in [
        (PolystarKind::Star, 5, 18.0, 7.0, 0.0),
        (PolystarKind::Star, 12, 16.0, 12.0, 40.0),
        (PolystarKind::Polygon, 3, 17.0, 0.0, 0.0),
        (PolystarKind::Polygon, 7, 15.0, 0.0, 60.0),
        (PolystarKind::Star, 4, 3.0, 1.0, 0.0),
    ] {
        let mut s = Path::new();
        s.push_polystar(&Polystar {
            kind,
            center: p(0.0, 0.0),
            points,
            outer_radius: outer,
            outer_roundness: roundness,
            inner_radius: inner,
            inner_roundness: roundness / 2.0,
            rotation: 13.0,
            direction: Direction::Clockwise,
        });
        out.push((format!("{kind:?} {points} r{outer}"), s));
    }
    out
}

fn placements() -> Vec<(&'static str, Affine)> {
    let c = SIZE as f32 / 2.0;
    vec![
        ("centred", Affine::translate(c + 0.3, c - 0.2)),
        (
            "rotated",
            Affine::rotate_degrees(37.0).then(Affine::translate(c, c)),
        ),
        (
            "scaled, skewed",
            Affine::scale(1.3, 0.6)
                .then(Affine::skew(0.25, 0.0))
                .then(Affine::translate(c, c)),
        ),
        ("across left", Affine::translate(2.0, c)),
        (
            "across right",
            Affine::translate(SIZE as f32 - 2.5, c + 0.4),
        ),
        ("across top", Affine::translate(c - 0.6, 1.7)),
        ("across bottom", Affine::translate(c, SIZE as f32 - 1.2)),
        (
            "across a corner",
            Affine::rotate_degrees(-20.0).then(Affine::translate(-1.0, -2.0)),
        ),
    ]
}

#[test]
fn fills_are_within_one_step() {
    let mut cases = 0;
    for (name, path) in primitives() {
        for (place, t) in placements() {
            for rule in [FillRule::NonZero, FillRule::EvenOdd] {
                let c = compare(&path, &t, TOL, rule, SIZE, SIZE);
                assert_eq!(c.overlap_pixels, 0, "{name} {place} {rule:?}: {c:?}");
                assert!(c.max_plain <= 1, "{name} {place} {rule:?}: {c:?}");
                cases += 1;
            }
        }
    }
    println!("{cases} fill cases, every pixel within 1/255");
}

/// Paths to stroke, in surface coordinates.
fn stroke_paths() -> Vec<(&'static str, Path)> {
    let mut zigzag = Path::new();
    zigzag.move_to(p(5.3, 38.0));
    for (i, x) in [12.0, 19.5, 27.0, 34.5, 42.0].iter().enumerate() {
        zigzag.line_to(p(*x, if i % 2 == 0 { 9.2 } else { 38.6 }));
    }
    let mut turns = Path::new(); // sharp, right and shallow corners
    turns.move_to(p(4.0, 10.0));
    turns.line_to(p(40.0, 12.0));
    turns.line_to(p(10.0, 18.5)); // sharp
    turns.line_to(p(12.0, 40.0)); // about a right angle
    turns.line_to(p(42.0, 44.0)); // shallow
    let mut curve = Path::new();
    curve.move_to(p(5.0, 30.0));
    curve.cubic_to(p(12.0, -6.0), p(36.0, 56.0), p(43.0, 12.0));
    let mut circle = Path::new();
    circle.push_ellipse(p(24.2, 23.8), p(32.0, 32.0), Direction::Clockwise);
    let mut rounded = Path::new();
    rounded.push_rect(
        p(24.0, 24.0),
        p(34.0, 22.0),
        6.0,
        Direction::CounterClockwise,
    );
    let mut star = Path::new();
    star.push_polystar(&Polystar {
        kind: PolystarKind::Star,
        center: p(24.0, 24.5),
        points: 5,
        outer_radius: 19.0,
        outer_roundness: 0.0,
        inner_radius: 8.0,
        inner_roundness: 0.0,
        rotation: 0.0,
        direction: Direction::Clockwise,
    });
    let triangle = polygon(&[(18.0, 18.0), (31.0, 20.0), (22.0, 31.0)]);
    let mut dashed_line = Path::new();
    dashed_line.move_to(p(3.0, 6.0));
    dashed_line.line_to(p(45.0, 41.0));
    let dash = |path: &Path, pattern: &[f32], offset: f32| {
        let mut m = PathMeasure::new();
        m.set_path(path);
        let mut out = Path::new();
        m.dash(pattern, offset, 10_000, &mut out);
        out
    };
    let dashed_circle = dash(&circle, &[6.0, 3.0], 1.0);
    let dotted_line = dash(&dashed_line, &[0.0, 4.0], 0.0);
    let dashed_line = dash(&dashed_line, &[5.0, 2.5, 1.0, 2.5], 2.0);
    let past_edges = {
        let mut l = Path::new();
        l.move_to(p(-10.0, 20.0));
        l.line_to(p(24.0, -6.0));
        l.line_to(p(58.0, 30.0));
        l.line_to(p(20.0, 60.0));
        l
    };
    vec![
        ("zigzag", zigzag),
        ("turns", turns),
        ("curve", curve),
        ("circle", circle),
        ("rounded rect", rounded),
        ("star", star),
        ("triangle", triangle),
        ("dashed circle", dashed_circle),
        ("dashed line", dashed_line),
        ("dotted line", dotted_line),
        ("past the edges", past_edges),
    ]
}

/// Bounds measured on 2026-12-26 over `strokes_within_measured_bounds`, with a margin
/// (planning.md R7, D17): worst pixel holding an overlap edge (in 1/255 steps) and worst total
/// coverage above exact. Ordinary strokes measured 107/255 and +1.84%.
const MAX_OVERLAP_ERROR: u32 = 120;
const MAX_AREA_ERROR: f64 = 0.025;
/// Dashes that overlap each other (gaps narrower than the stroke, square caps): each dash's ends
/// cross the next dash inside boundary pixels. Measured 162/255 and +4.93%.
const MAX_OVERLAP_ERROR_DASHES: u32 = 176;
const MAX_AREA_ERROR_DASHES: f64 = 0.06;

#[test]
fn strokes_within_measured_bounds() {
    let caps = [LineCap::Butt, LineCap::Round, LineCap::Square];
    let joins = [LineJoin::Miter, LineJoin::Round, LineJoin::Bevel];
    let widths = [0.5, 1.0, 2.5, 6.0, 14.0];
    let mut worst = Comparison::default();
    let mut worst_area = (0.0_f64, String::new());
    let mut worst_overlap = (0, String::new());
    let mut cases = 0;
    let mut per_path: Vec<(&str, u32, f64)> = Vec::new();
    for (name, path) in stroke_paths() {
        per_path.push((name, 0, 0.0));
        for width in widths {
            for cap in caps {
                for join in joins {
                    let style = StrokeStyle {
                        width,
                        cap,
                        join,
                        miter_limit: 4.0,
                    };
                    let mut outline = Path::new();
                    Stroker::new().stroke(&path, &style, TOL, &mut outline);
                    let c = compare(
                        &outline,
                        &Affine::IDENTITY,
                        TOL,
                        FillRule::NonZero,
                        SIZE,
                        SIZE,
                    );
                    let label = format!("{name} w{width} {cap:?} {join:?}");
                    assert!(c.max_plain <= 1, "{label}: {c:?}");
                    if let Some(last) = per_path.last_mut() {
                        last.1 = last.1.max(c.max_overlap);
                        last.2 = last.2.max(c.area_error().abs());
                    }
                    if c.max_overlap > worst_overlap.0 {
                        worst_overlap = (c.max_overlap, label.clone());
                    }
                    if c.area_error().abs() > worst_area.0 {
                        worst_area = (c.area_error().abs(), label);
                    }
                    worst.overlap_pixels = worst.overlap_pixels.max(c.overlap_pixels);
                    cases += 1;
                }
            }
        }
    }
    for (name, o, a) in &per_path {
        println!(
            "{name:<16} worst overlap pixel {o:>3}/255, worst total coverage {:+.2}%",
            100.0 * a
        );
    }
    println!(
        "{cases} stroke cases: plain pixels within 1/255; worst overlap pixel {}/255 ({}), \
         worst total coverage {:+.2}% ({})",
        worst_overlap.0,
        worst_overlap.1,
        100.0 * worst_area.0,
        worst_area.1
    );
    for (name, o, a) in &per_path {
        let (max_o, max_a) = if *name == "dashed line" {
            (MAX_OVERLAP_ERROR_DASHES, MAX_AREA_ERROR_DASHES)
        } else {
            (MAX_OVERLAP_ERROR, MAX_AREA_ERROR)
        };
        assert!(
            *o <= max_o && *a <= max_a,
            "{name}: {o}/255, {:+.2}%",
            100.0 * a
        );
    }
}
