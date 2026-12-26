//! M2 exit criterion (planning.md §9): our stroke outlines compared with tiny-skia's on test
//! shapes.
//!
//! Each case strokes one `lottier_geom::Path` twice: with our `Stroker` (then filled by
//! tiny-skia with the non-zero rule) and with tiny-skia's own stroker. Both are rasterized by
//! tiny-skia with anti-aliasing, so the only difference left is the stroke geometry, and the two
//! coverage masks are compared pixel by pixel.

// Test helpers may panic and index: a panic is how a test fails.
#![allow(
    clippy::panic,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::expect_used
)]

use lottier_geom::{
    Dashing, Direction, LineCap, LineJoin, Path, PathEl, PathMeasure, Point, Polystar,
    PolystarKind, StrokeStyle, Stroker,
};

const SIZE: u32 = 128;
/// Our flattening tolerance in these tests, in pixels: fine, so that flattening does not hide
/// differences in the stroke geometry itself.
const TOLERANCE: f32 = 0.05;

fn p(x: f32, y: f32) -> Point {
    Point::new(x, y)
}

fn to_skia(path: &Path) -> Option<tiny_skia::Path> {
    let mut b = tiny_skia::PathBuilder::new();
    for el in path.elements() {
        match el {
            PathEl::MoveTo(q) => b.move_to(q.x, q.y),
            PathEl::LineTo(q) => b.line_to(q.x, q.y),
            PathEl::CubicTo(c1, c2, q) => b.cubic_to(c1.x, c1.y, c2.x, c2.y, q.x, q.y),
            PathEl::Close => b.close(),
        }
    }
    b.finish()
}

fn skia_cap(cap: LineCap) -> tiny_skia::LineCap {
    match cap {
        LineCap::Butt => tiny_skia::LineCap::Butt,
        LineCap::Round => tiny_skia::LineCap::Round,
        LineCap::Square => tiny_skia::LineCap::Square,
    }
}

fn skia_join(join: LineJoin) -> tiny_skia::LineJoin {
    match join {
        LineJoin::Miter => tiny_skia::LineJoin::Miter,
        LineJoin::Round => tiny_skia::LineJoin::Round,
        LineJoin::Bevel => tiny_skia::LineJoin::Bevel,
    }
}

fn paint() -> tiny_skia::Paint<'static> {
    let mut paint = tiny_skia::Paint::default();
    paint.set_color_rgba8(0, 0, 0, 255);
    paint.anti_alias = true;
    paint
}

fn alpha(pixmap: &tiny_skia::Pixmap) -> Vec<u8> {
    pixmap.pixels().iter().map(|px| px.alpha()).collect()
}

/// Our outline, filled by tiny-skia.
fn ours(path: &Path, style: &StrokeStyle, dash: Option<(&[f32], f32)>) -> Vec<u8> {
    let mut source = path.clone();
    if let Some((pattern, offset)) = dash {
        let mut m = PathMeasure::new();
        m.set_path(path);
        let mut dashed = Path::new();
        assert_eq!(
            m.dash(pattern, offset, 100_000, &mut dashed),
            Dashing::Dashed
        );
        source = dashed;
    }
    let mut outline = Path::new();
    Stroker::new().stroke(&source, style, TOLERANCE, &mut outline);
    let mut pixmap = tiny_skia::Pixmap::new(SIZE, SIZE).unwrap();
    if let Some(sk) = to_skia(&outline) {
        pixmap.fill_path(
            &sk,
            &paint(),
            tiny_skia::FillRule::Winding,
            tiny_skia::Transform::identity(),
            None,
        );
    }
    alpha(&pixmap)
}

/// tiny-skia's stroke of the same path.
fn theirs(path: &Path, style: &StrokeStyle, dash: Option<(&[f32], f32)>) -> Vec<u8> {
    let stroke = tiny_skia::Stroke {
        width: style.width,
        miter_limit: style.miter_limit,
        line_cap: skia_cap(style.cap),
        line_join: skia_join(style.join),
        dash: dash.map(|(pattern, offset)| {
            tiny_skia::StrokeDash::new(pattern.to_vec(), offset).expect("valid dash")
        }),
    };
    let mut pixmap = tiny_skia::Pixmap::new(SIZE, SIZE).unwrap();
    if let Some(sk) = to_skia(path) {
        pixmap.stroke_path(
            &sk,
            &paint(),
            &stroke,
            tiny_skia::Transform::identity(),
            None,
        );
    }
    alpha(&pixmap)
}

/// How two coverage masks differ.
#[derive(Debug)]
struct Diff {
    /// Largest per-pixel difference, 0-255.
    max: u8,
    /// Pixels differing by more than a quarter of full coverage.
    big: usize,
    /// Sum of all differences, in whole pixels of coverage.
    total: f32,
    /// Covered area of tiny-skia's mask, in pixels.
    area: f32,
}

fn diff(a: &[u8], b: &[u8]) -> Diff {
    let mut d = Diff {
        max: 0,
        big: 0,
        total: 0.0,
        area: 0.0,
    };
    for (&x, &y) in a.iter().zip(b) {
        let delta = x.abs_diff(y);
        d.max = d.max.max(delta);
        if delta > 64 {
            d.big += 1;
        }
        d.total += f32::from(delta) / 255.0;
        d.area += f32::from(y) / 255.0;
    }
    d
}

struct Case {
    name: String,
    path: Path,
    style: StrokeStyle,
    dash: Option<(Vec<f32>, f32)>,
    check: Check,
}

/// How strictly a case is compared.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Check {
    /// No pixel differs by more than a quarter of full coverage (tiny-skia's anti-aliasing
    /// works in steps of 1/16, and its curve offsets stray a little: see the exact-coverage test
    /// below), and the total difference stays within 2.5% of the stroke's area.
    Strict,
    /// The covered areas agree within 3%.
    AreaOnly,
}

fn case(name: impl Into<String>, path: Path, width: f32, cap: LineCap, join: LineJoin) -> Case {
    Case {
        name: name.into(),
        path,
        style: StrokeStyle {
            width,
            cap,
            join,
            miter_limit: 4.0,
        },
        dash: None,
        check: Check::Strict,
    }
}

const CAPS: [LineCap; 3] = [LineCap::Butt, LineCap::Round, LineCap::Square];
const JOINS: [LineJoin; 3] = [LineJoin::Miter, LineJoin::Round, LineJoin::Bevel];

/// An open polyline through the centre turning by `turn` degrees.
fn corner(turn: f32) -> Path {
    let a = turn.to_radians();
    let mid = p(64.0, 64.0);
    let mut path = Path::new();
    path.move_to(p(14.0, 64.0));
    path.line_to(mid);
    path.line_to(mid + p(a.cos(), a.sin()) * 45.0);
    path
}

fn cases() -> Vec<Case> {
    let mut v = Vec::new();

    // Caps on lines at several angles.
    for (i, angle) in [0.0f32, 17.0, 45.0, 90.0, 133.0].into_iter().enumerate() {
        let a = angle.to_radians();
        let d = p(a.cos(), a.sin()) * 40.0;
        let mut path = Path::new();
        path.move_to(p(64.0, 64.0) - d);
        path.line_to(p(64.0, 64.0) + d);
        for cap in CAPS {
            v.push(case(
                format!("line {i} {cap:?}"),
                path.clone(),
                9.0,
                cap,
                LineJoin::Miter,
            ));
        }
    }

    // Every join at sharp to shallow corners.
    for turn in [20.0f32, 60.0, 90.0, 135.0, 160.0, 175.0, -100.0] {
        for join in JOINS {
            v.push(case(
                format!("corner {turn} {join:?}"),
                corner(turn),
                12.0,
                LineCap::Butt,
                join,
            ));
        }
    }

    // Miter limit on both sides of the cut-off: a 90° turn's miter is √2 ≈ 1.414 widths.
    for limit in [1.0f32, 1.4, 1.43, 10.0] {
        let mut c = case(
            format!("miter limit {limit}"),
            corner(90.0),
            14.0,
            LineCap::Butt,
            LineJoin::Miter,
        );
        c.style.miter_limit = limit;
        v.push(c);
    }

    // Short segments under a wide stroke: the inner joins must still cover everything.
    let mut zigzag = Path::new();
    zigzag.move_to(p(20.0, 70.0));
    for i in 1..12 {
        zigzag.line_to(p(
            20.0 + i as f32 * 8.0,
            if i % 2 == 0 { 70.0 } else { 58.0 },
        ));
    }
    for join in JOINS {
        v.push(case(
            format!("zigzag {join:?}"),
            zigzag.clone(),
            14.0,
            LineCap::Round,
            join,
        ));
    }

    // A wide stroke on a small closed triangle (wider than its inradius).
    let mut tri = Path::new();
    tri.move_to(p(50.0, 50.0));
    tri.line_to(p(80.0, 60.0));
    tri.line_to(p(58.0, 82.0));
    tri.close();
    for join in JOINS {
        v.push(case(
            format!("thick triangle {join:?}"),
            tri.clone(),
            30.0,
            LineCap::Butt,
            join,
        ));
    }

    // Curves.
    let mut s = Path::new();
    s.move_to(p(15.0, 100.0));
    s.cubic_to(p(40.0, 0.0), p(90.0, 130.0), p(113.0, 25.0));
    for cap in CAPS {
        v.push(case(
            format!("s-curve {cap:?}"),
            s.clone(),
            10.0,
            cap,
            LineJoin::Miter,
        ));
    }
    let mut arch = Path::new();
    arch.move_to(p(20.0, 100.0));
    arch.cubic_to(p(20.0, 30.0), p(108.0, 30.0), p(108.0, 100.0));
    arch.line_to(p(64.0, 110.0));
    for join in JOINS {
        v.push(case(
            format!("arch {join:?}"),
            arch.clone(),
            8.0,
            LineCap::Butt,
            join,
        ));
    }

    // Lottie shapes, both directions.
    for (dir_name, dir) in [
        ("cw", Direction::Clockwise),
        ("ccw", Direction::CounterClockwise),
    ] {
        let mut e = Path::new();
        e.push_ellipse(p(64.0, 64.0), p(90.0, 60.0), dir);
        v.push(case(
            format!("ellipse {dir_name}"),
            e,
            7.0,
            LineCap::Butt,
            LineJoin::Miter,
        ));

        let mut r = Path::new();
        r.push_rect(p(64.0, 64.0), p(80.0, 50.0), 0.0, dir);
        for join in JOINS {
            v.push(case(
                format!("rect {dir_name} {join:?}"),
                r.clone(),
                9.0,
                LineCap::Butt,
                join,
            ));
        }
        let mut rr = Path::new();
        rr.push_rect(p(64.0, 64.0), p(90.0, 60.0), 14.0, dir);
        v.push(case(
            format!("rounded rect {dir_name}"),
            rr,
            6.0,
            LineCap::Butt,
            LineJoin::Miter,
        ));

        let mut star = Path::new();
        star.push_polystar(&Polystar {
            kind: PolystarKind::Star,
            center: p(64.0, 64.0),
            points: 5,
            outer_radius: 50.0,
            inner_radius: 20.0,
            direction: dir,
            ..Polystar::default()
        });
        for join in JOINS {
            let mut c = case(
                format!("star {dir_name} {join:?}"),
                star.clone(),
                5.0,
                LineCap::Butt,
                join,
            );
            c.style.miter_limit = 10.0;
            v.push(c);
        }
    }

    // Zero-length sub-paths: dots for round and square caps.
    let mut dot = Path::new();
    dot.move_to(p(64.0, 64.0));
    dot.line_to(p(64.0, 64.0));
    for cap in [LineCap::Round, LineCap::Square] {
        v.push(case(
            format!("dot {cap:?}"),
            dot.clone(),
            20.0,
            cap,
            LineJoin::Miter,
        ));
    }

    // Dashes, against tiny-skia's dasher (which wants an even pattern).
    for (pattern, offset) in [
        (vec![12.0, 6.0], 0.0),
        (vec![10.0, 4.0, 2.0, 4.0], 7.0),
        (vec![8.0, 8.0], -3.0),
    ] {
        let mut e = Path::new();
        e.push_ellipse(p(64.0, 64.0), p(90.0, 70.0), Direction::Clockwise);
        let mut c = case(
            format!("dashed ellipse {pattern:?} {offset}"),
            e,
            6.0,
            LineCap::Butt,
            LineJoin::Miter,
        );
        c.dash = Some((pattern.clone(), offset));
        // tiny-skia measures curves with a 0.5 px tolerance, so its dashes drift along a curve
        // while ours stay where the exact length puts them: compare the dashed area only.
        c.check = Check::AreaOnly;
        v.push(c);
        let mut c = case(
            format!("dashed corner {pattern:?} {offset}"),
            corner(120.0),
            6.0,
            LineCap::Round,
            LineJoin::Round,
        );
        c.dash = Some((pattern.clone(), offset));
        v.push(c);
        // Closed and straight-sided: the dash through the start point joins the first one.
        let mut r = Path::new();
        r.push_rect(p(64.0, 64.0), p(80.0, 50.0), 0.0, Direction::Clockwise);
        let mut c = case(
            format!("dashed rect {pattern:?} {offset}"),
            r,
            6.0,
            LineCap::Butt,
            LineJoin::Miter,
        );
        c.dash = Some((pattern.clone(), offset));
        v.push(c);
        let mut star = Path::new();
        star.push_polystar(&Polystar {
            kind: PolystarKind::Star,
            center: p(64.0, 64.0),
            points: 6,
            outer_radius: 50.0,
            inner_radius: 25.0,
            ..Polystar::default()
        });
        let mut c = case(
            format!("dashed star {pattern:?} {offset}"),
            star,
            4.0,
            LineCap::Square,
            LineJoin::Miter,
        );
        c.style.miter_limit = 10.0;
        c.dash = Some((pattern, offset));
        v.push(c);
    }

    v
}

#[test]
fn strokes_match_tiny_skia() {
    let mut failures = Vec::new();
    for c in cases() {
        let dash = c.dash.as_ref().map(|(pat, off)| (pat.as_slice(), *off));
        let a = ours(&c.path, &c.style, dash);
        let b = theirs(&c.path, &c.style, dash);
        let d = diff(&a, &b);
        println!(
            "{:<40} max {:>3}  >25%: {:>3}  total {:>6.2} px of {:>7.1}",
            c.name, d.max, d.big, d.total, d.area
        );
        if d.area < 1.0 {
            failures.push(format!("{}: tiny-skia drew nothing", c.name));
            continue;
        }
        let ok = match c.check {
            Check::Strict => d.max <= 64 && d.total <= 0.025 * d.area,
            Check::AreaOnly => {
                let mine: f32 = a.iter().map(|&x| f32::from(x) / 255.0).sum();
                (mine - d.area).abs() <= 0.03 * d.area
            }
        };
        if !ok {
            failures.push(format!("{}: {d:?}", c.name));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// Distance from `q` to the segment `a`-`b`.
fn segment_distance(q: Point, a: Point, b: Point) -> f32 {
    let ab = b - a;
    let len2 = ab.length_squared();
    let t = if len2 > 0.0 {
        ((q - a).dot(ab) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    q.distance(a.lerp(b, t))
}

/// Exact coverage of a stroke with round caps and joins: the points within half the width of
/// the path, sampled 4x4 per pixel against the path flattened to 0.005 px.
fn exact_round_stroke(path: &Path, width: f32) -> Vec<u8> {
    let mut lines: Vec<(Point, Point)> = Vec::new();
    let mut start = Point::ZERO;
    let mut last = Point::ZERO;
    path.flatten(0.005, |el| match el {
        PathEl::MoveTo(q) => {
            start = q;
            last = q;
        }
        PathEl::LineTo(q) => {
            lines.push((last, q));
            last = q;
        }
        PathEl::Close => {
            lines.push((last, start));
            last = start;
        }
        PathEl::CubicTo(..) => unreachable!(),
    });
    let hw = width / 2.0;
    let bounds = path.bounds().unwrap();
    let mut out = vec![0u8; (SIZE * SIZE) as usize];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (fx, fy) = (x as f32, y as f32);
            if fx + 1.0 < bounds.x0 - hw - 1.0
                || fx > bounds.x1 + hw + 1.0
                || fy + 1.0 < bounds.y0 - hw - 1.0
                || fy > bounds.y1 + hw + 1.0
            {
                continue;
            }
            let mut hits = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let q = p(fx + (sx as f32 + 0.5) / 4.0, fy + (sy as f32 + 0.5) / 4.0);
                    let near = lines.iter().any(|&(a, b)| segment_distance(q, a, b) <= hw);
                    hits += u32::from(near);
                }
            }
            out[(y * SIZE + x) as usize] = (hits * 255 / 16) as u8;
        }
    }
    out
}

/// Where the two disagree on curves, our outline is the closer one to the exact stroke, so the
/// remaining differences above come from tiny-skia's curve approximation (its offset curves and
/// coarse curve subdivision), not from ours.
#[test]
fn on_curves_ours_is_at_least_as_close_to_exact_as_tiny_skia() {
    let style = |width| StrokeStyle {
        width,
        cap: LineCap::Round,
        join: LineJoin::Round,
        miter_limit: 4.0,
    };
    let mut e = Path::new();
    e.push_ellipse(p(64.0, 64.0), p(90.0, 60.0), Direction::Clockwise);
    let mut s = Path::new();
    s.move_to(p(15.0, 100.0));
    s.cubic_to(p(40.0, 0.0), p(90.0, 130.0), p(113.0, 25.0));
    let mut arch = Path::new();
    arch.move_to(p(20.0, 100.0));
    arch.cubic_to(p(20.0, 30.0), p(108.0, 30.0), p(108.0, 100.0));
    arch.line_to(p(64.0, 110.0));
    let mut rr = Path::new();
    rr.push_rect(p(64.0, 64.0), p(90.0, 60.0), 14.0, Direction::Clockwise);
    for (name, path, width) in [
        ("ellipse", e, 7.0),
        ("s-curve", s, 10.0),
        ("arch", arch, 8.0),
        ("rounded rect", rr, 6.0),
    ] {
        let st = style(width);
        let exact = exact_round_stroke(&path, width);
        let a = diff(&ours(&path, &st, None), &exact);
        let b = diff(&theirs(&path, &st, None), &exact);
        println!(
            "{name:<14} vs exact: ours total {:>6.2} px (max {:>3}), tiny-skia {:>6.2} px (max {:>3})",
            a.total, a.max, b.total, b.max
        );
        assert!(
            a.total <= b.total + 1.0,
            "{name}: ours {:?}, tiny-skia {:?}",
            a,
            b
        );
    }
}
