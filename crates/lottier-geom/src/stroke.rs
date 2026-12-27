//! Stroking: turning a path into the outline of its stroke, to be filled.
//!
//! The path is flattened first, then each sub-path's polyline is offset by half the width on
//! both sides, with joins at corners and caps at the ends (tlottie strokes flattened polylines
//! the same way; the code here is our own). The outline is filled with the non-zero rule:
//! - an open sub-path becomes one closed contour: the right side forwards, the end cap, the left
//!   side backwards, the start cap;
//! - a closed sub-path becomes two rings that run in opposite directions, so the inside stays
//!   empty.
//!
//! Corners of the original path get the requested join. The vertices that flattening adds inside
//! a curve get a round join, which adds no points at the small angles of a smooth curve and
//! rounds off a cusp. On the inner side of a turn the outline goes through the vertex itself, as
//! in Skia, so it is the union of the segments' rectangles and the join wedges, all wound the
//! same way: correct for short segments, sharp turns and strokes wider than the shape.

use alloc::vec::Vec;

use crate::{CubicBez, Path, PathEl, Point, math};

/// How the ends of open sub-paths are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineCap {
    /// Flat, at the end point.
    #[default]
    Butt,
    /// A half circle around the end point.
    Round,
    /// Flat, half the width beyond the end point.
    Square,
}

/// How corners are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineJoin {
    /// Sharp, extended to a point; a bevel when that would exceed the miter limit.
    #[default]
    Miter,
    /// A circular arc around the corner.
    Round,
    /// The outer corner cut off straight.
    Bevel,
}

/// How to stroke a path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrokeStyle {
    /// Line width, in the path's units. Zero, negative or non-finite widths draw nothing.
    pub width: f32,
    /// End caps.
    pub cap: LineCap,
    /// Corner joins.
    pub join: LineJoin,
    /// Longest miter allowed, as the ratio of the miter's length to the line width, as in
    /// Canvas and SVG (and Lottie's `ml`). Longer miters become bevels.
    pub miter_limit: f32,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        Self {
            width: 1.0,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter_limit: 4.0,
        }
    }
}

/// Most points one join or cap arc gets, however wide the line.
const MAX_ARC_STEPS: u32 = 1024;

/// The smallest tolerance [`Stroker::stroke`] uses, relative to the outline's magnitude:
/// 2⁻²⁰, eight times the spacing of f32 values (2⁻²³ relative).
const MIN_RELATIVE_TOLERANCE: f32 = 1.0 / 1_048_576.0;

/// Strokes paths, keeping a scratch buffer between calls so that stroking every frame does not
/// allocate once the buffer has grown to size.
#[derive(Clone, Debug, Default)]
pub struct Stroker {
    /// The current sub-path, flattened: each point and whether it is a corner of the original
    /// path (which gets the requested join) rather than a point inside a curve.
    points: Vec<(Point, bool)>,
}

/// The settings of one stroke call, derived from the style.
struct Pen {
    /// Half the width.
    hw: f32,
    cap: LineCap,
    join: LineJoin,
    miter_limit: f32,
    tolerance: f32,
    /// Points closer than this to the previous one are merged.
    epsilon: f32,
}

impl Stroker {
    /// A stroker with an empty scratch buffer.
    pub const fn new() -> Self {
        Self { points: Vec::new() }
    }

    /// Appends the outline of `path`'s stroke to `out`, to be filled with the non-zero rule.
    ///
    /// `tolerance` bounds how far the outline may stray from the exact stroke, in the path's
    /// units (curves are flattened, and arcs drawn, to within it). Stroke in the coordinate
    /// space the width belongs to, and transform the outline afterwards. Non-finite points are
    /// skipped; nothing is drawn for a width or tolerance that is not positive and finite.
    ///
    /// The tolerance used is at least 2⁻²⁰ times the outline's magnitude
    /// (the path's largest coordinate plus half the width): f32 coordinates of that size are
    /// not finer than that, so a smaller tolerance would only add points. This bounds the
    /// outline: under a transform that stretches a path a trillion times, the caller's
    /// tolerance in path units is far below what the coordinates can hold, and every point
    /// flattening adds inside a curve would otherwise get a round join of up to 1024
    /// points.
    pub fn stroke(&mut self, path: &Path, style: &StrokeStyle, tolerance: f32, out: &mut Path) {
        let hw = style.width * 0.5;
        if !hw.is_finite() || hw <= 0.0 || !tolerance.is_finite() || tolerance <= 0.0 {
            return;
        }
        let tolerance = match path.bounds() {
            Some(b) => {
                let extent = b.x0.abs().max(b.x1.abs()).max(b.y0.abs()).max(b.y1.abs());
                tolerance.max((extent + hw) * MIN_RELATIVE_TOLERANCE)
            }
            None => tolerance,
        };
        if !tolerance.is_finite() {
            return;
        }
        let pen = Pen {
            hw,
            cap: style.cap,
            join: style.join,
            miter_limit: if style.miter_limit.is_nan() {
                1.0
            } else {
                style.miter_limit
            },
            tolerance,
            epsilon: tolerance * 1e-2,
        };
        self.points.clear();
        let mut current = Point::ZERO;
        for el in path.elements() {
            match el {
                PathEl::MoveTo(p) => {
                    self.finish(&pen, false, out);
                    self.push(&pen, p, true);
                    current = p;
                }
                PathEl::LineTo(p) => {
                    self.push(&pen, p, true);
                    current = p;
                }
                PathEl::CubicTo(p1, p2, p3) => {
                    let cubic = CubicBez::new(current, p1, p2, p3);
                    let n = cubic.flatten_segments(tolerance);
                    for i in 1..n {
                        self.push(&pen, cubic.eval(i as f32 / n as f32), false);
                    }
                    self.push(&pen, p3, true);
                    current = p3;
                }
                PathEl::Close => self.finish(&pen, true, out),
            }
        }
        self.finish(&pen, false, out);
    }

    fn push(&mut self, pen: &Pen, p: Point, corner: bool) {
        if !p.is_finite() {
            return;
        }
        if let Some(last) = self.points.last_mut()
            && last.0.distance(p) <= pen.epsilon
        {
            last.1 |= corner;
            return;
        }
        self.points.push((p, corner));
    }

    /// Strokes the collected sub-path and clears it.
    fn finish(&mut self, pen: &Pen, closed: bool, out: &mut Path) {
        let mut pts = core::mem::take(&mut self.points);
        if closed
            && pts.len() >= 2
            && let (Some(first), Some(last)) = (pts.first(), pts.last())
            && first.0.distance(last.0) <= pen.epsilon
        {
            pts.pop();
            if let Some(first) = pts.first_mut() {
                first.1 = true;
            }
        }
        match (pts.len(), closed) {
            (0, _) => {}
            (1, true) => {}
            (1, false) => {
                if let Some(&(p, _)) = pts.first() {
                    dot(pen, p, out);
                }
            }
            (_, false) => stroke_open(pen, &pts, out),
            (_, true) => stroke_closed(pen, &pts, out),
        }
        pts.clear();
        self.points = pts;
    }
}

/// The unit direction from `a` to `b` (merged points are farther apart than epsilon).
fn direction(a: Point, b: Point) -> Point {
    (b - a).normalize().unwrap_or(Point::new(1.0, 0.0))
}

/// The offset to the right of travel (on screen, y down) for direction `d`.
fn normal(pen: &Pen, d: Point) -> Point {
    d.perp() * pen.hw
}

/// One sub-path's points in some order, possibly reversed.
trait Seq {
    fn len(&self) -> usize;
    fn at(&self, i: usize) -> (Point, bool);
}

struct Forward<'a>(&'a [(Point, bool)]);
struct Backward<'a>(&'a [(Point, bool)]);
/// A closed sub-path walked backwards from its first point: 0, n-1, n-2, ... 1.
struct BackwardRing<'a>(&'a [(Point, bool)]);

impl Seq for Forward<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn at(&self, i: usize) -> (Point, bool) {
        self.0.get(i).copied().unwrap_or_default()
    }
}

impl Seq for Backward<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn at(&self, i: usize) -> (Point, bool) {
        let n = self.0.len();
        self.0
            .get(n.wrapping_sub(1).wrapping_sub(i))
            .copied()
            .unwrap_or_default()
    }
}

impl Seq for BackwardRing<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn at(&self, i: usize) -> (Point, bool) {
        let n = self.0.len();
        let j = if i == 0 { 0 } else { n.wrapping_sub(i) };
        self.0.get(j).copied().unwrap_or_default()
    }
}

/// Emits the offset side of an open polyline (from its first point's offset, already moved or
/// drawn to, up to its last point's offset), with joins at the inner vertices.
fn side_open(pen: &Pen, seq: &impl Seq, out: &mut Path) {
    let n = seq.len();
    for i in 1..n - 1 {
        let (prev, _) = seq.at(i - 1);
        let (p, corner) = seq.at(i);
        let (next, _) = seq.at(i + 1);
        join(pen, prev, p, next, corner, out);
    }
    let (a, _) = seq.at(n - 2);
    let (b, _) = seq.at(n - 1);
    out.line_to(b + normal(pen, direction(a, b)));
}

fn stroke_open(pen: &Pen, pts: &[(Point, bool)], out: &mut Path) {
    let n = pts.len();
    let fwd = Forward(pts);
    let bwd = Backward(pts);
    let (p0, _) = fwd.at(0);
    let (p1, _) = fwd.at(1);
    out.move_to(p0 + normal(pen, direction(p0, p1)));
    side_open(pen, &fwd, out);
    let (a, _) = fwd.at(n - 2);
    let (b, _) = fwd.at(n - 1);
    cap(pen, b, direction(a, b), out);
    let (q0, _) = bwd.at(0);
    let (q1, _) = bwd.at(1);
    out.line_to(q0 + normal(pen, direction(q0, q1)));
    side_open(pen, &bwd, out);
    cap(pen, p0, direction(p1, p0), out);
    out.close();
}

/// Emits one ring of a closed polyline.
fn ring(pen: &Pen, seq: &impl Seq, out: &mut Path) {
    let n = seq.len();
    let (p0, _) = seq.at(0);
    let (p1, _) = seq.at(1);
    out.move_to(p0 + normal(pen, direction(p0, p1)));
    for i in 1..=n {
        let (prev, _) = seq.at(i - 1);
        let (p, corner) = seq.at(i % n);
        let (next, _) = seq.at((i + 1) % n);
        join(pen, prev, p, next, corner, out);
    }
    out.close();
}

fn stroke_closed(pen: &Pen, pts: &[(Point, bool)], out: &mut Path) {
    ring(pen, &Forward(pts), out);
    ring(pen, &BackwardRing(pts), out);
}

/// Emits the join at `p` on the right side of travel: the end of the incoming segment's offset,
/// the join itself, and the start of the outgoing segment's offset.
fn join(pen: &Pen, prev: Point, p: Point, next: Point, corner: bool, out: &mut Path) {
    let d0 = direction(prev, p);
    let d1 = direction(p, next);
    let n0 = normal(pen, d0);
    let n1 = normal(pen, d1);
    let turn = d0.cross(d1);
    let along = d0.dot(d1);
    if turn.abs() <= 1e-6 && along > 0.0 {
        // Straight on: the offset line continues.
        return;
    }
    if turn > 1e-6 {
        // Turning right: the right side is the inside. Go through the vertex (as Skia does):
        // the outline is then the segments' rectangles and the join wedges, all wound the same
        // way, so the non-zero fill covers exactly their union. Shortcuts that join the offset
        // lines where they cross are only right locally: with a wide stroke on a closed shape
        // they fold the inner ring over and cancel the winding of points that should be filled.
        out.line_to(p + n0);
        out.line_to(p);
        out.line_to(p + n1);
        return;
    }
    // The outside of the turn (or a full reversal, where both sides are outside).
    out.line_to(p + n0);
    let style = if corner { pen.join } else { LineJoin::Round };
    match style {
        LineJoin::Bevel => {}
        LineJoin::Miter => {
            // The miter point is p + (n0 + n1)·hw² / k, at hw/cos(φ) from p, φ half the angle
            // between the normals; within the limit when 1/cos(φ) ≤ limit: 2·hw² ≤ limit²·k.
            let hw2 = pen.hw * pen.hw;
            let k = hw2 + n0.dot(n1);
            if k > 0.0 && 2.0 * hw2 <= pen.miter_limit * pen.miter_limit * k {
                out.line_to(p + (n0 + n1) * (hw2 / k));
            }
        }
        LineJoin::Round => {
            let sweep = if turn.abs() <= 1e-6 {
                // Reversal: around the front.
                -core::f32::consts::PI
            } else {
                math::atan2(n0.cross(n1), n0.dot(n1))
            };
            arc(pen, p, n0, sweep, out);
        }
    }
    out.line_to(p + n1);
}

/// Emits the points strictly between the start and end of an arc around `center` that starts at
/// offset `from` and turns by `sweep` radians (the end point is left to the caller).
fn arc(pen: &Pen, center: Point, from: Point, sweep: f32, out: &mut Path) {
    // A step of δ radians strays hw·(1 - cos(δ/2)) ≤ hw·δ²/8 from the circle.
    let step = math::sqrt(8.0 * pen.tolerance / pen.hw).min(core::f32::consts::FRAC_PI_4);
    let steps = (sweep.abs() / step) as u32 + 1;
    let steps = steps.clamp(1, MAX_ARC_STEPS);
    for i in 1..steps {
        let (sin, cos) = math::sin_cos(sweep * i as f32 / steps as f32);
        let v = Point::new(from.x * cos - from.y * sin, from.x * sin + from.y * cos);
        out.line_to(center + v);
    }
}

/// Emits the cap at end point `p` of a line arriving in direction `d`, from the right side's
/// offset (already drawn to) towards the left side's (left to the caller).
fn cap(pen: &Pen, p: Point, d: Point, out: &mut Path) {
    let n = normal(pen, d);
    match pen.cap {
        LineCap::Butt => {}
        LineCap::Square => {
            let ext = d * pen.hw;
            out.line_to(p + n + ext);
            out.line_to(p - n + ext);
        }
        LineCap::Round => arc(pen, p, n, -core::f32::consts::PI, out),
    }
}

/// A sub-path of zero length: a dot shaped by the cap, as Canvas draws it (nothing for butt
/// caps; an axis-aligned square for square caps).
fn dot(pen: &Pen, p: Point, out: &mut Path) {
    let hw = pen.hw;
    match pen.cap {
        LineCap::Butt => {}
        LineCap::Square => {
            out.move_to(p + Point::new(hw, -hw));
            out.line_to(p + Point::new(hw, hw));
            out.line_to(p + Point::new(-hw, hw));
            out.line_to(p + Point::new(-hw, -hw));
            out.close();
        }
        LineCap::Round => {
            let from = Point::new(hw, 0.0);
            out.move_to(p + from);
            arc(pen, p, from, core::f32::consts::TAU, out);
            out.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use proptest::prelude::*;

    fn p(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }

    fn style(width: f32, cap: LineCap, join: LineJoin) -> StrokeStyle {
        StrokeStyle {
            width,
            cap,
            join,
            miter_limit: 4.0,
        }
    }

    fn stroke(path: &Path, style: &StrokeStyle) -> Path {
        let mut out = Path::new();
        Stroker::new().stroke(path, style, 0.25, &mut out);
        out
    }

    fn line(a: Point, b: Point) -> Path {
        let mut path = Path::new();
        path.move_to(a);
        path.line_to(b);
        path
    }

    /// Each contour's points (closes dropped).
    fn contours(path: &Path) -> Vec<Vec<Point>> {
        let mut all = Vec::new();
        for el in path.elements() {
            match el {
                PathEl::MoveTo(q) => all.push(vec![q]),
                PathEl::LineTo(q) => all.last_mut().unwrap().push(q),
                PathEl::CubicTo(..) => panic!("strokes are polylines"),
                PathEl::Close => {}
            }
        }
        all
    }

    /// Signed area (positive clockwise on screen).
    fn area(points: &[Point]) -> f32 {
        let n = points.len();
        0.5 * (0..n)
            .map(|i| points[i].cross(points[(i + 1) % n]))
            .sum::<f32>()
    }

    fn total_area(path: &Path) -> f32 {
        contours(path).iter().map(|c| area(c)).sum()
    }

    #[test]
    fn butt_line_is_a_rectangle() {
        let out = stroke(
            &line(p(0.0, 0.0), p(10.0, 0.0)),
            &style(4.0, LineCap::Butt, LineJoin::Miter),
        );
        assert_eq!(
            contours(&out),
            [vec![p(0.0, 2.0), p(10.0, 2.0), p(10.0, -2.0), p(0.0, -2.0)]]
        );
        assert!((total_area(&out).abs() - 40.0).abs() < 1e-4);
    }

    #[test]
    fn square_and_round_caps() {
        let sq = stroke(
            &line(p(0.0, 0.0), p(10.0, 0.0)),
            &style(4.0, LineCap::Square, LineJoin::Miter),
        );
        assert!((total_area(&sq).abs() - 14.0 * 4.0).abs() < 1e-4);
        let round = stroke(
            &line(p(0.0, 0.0), p(10.0, 0.0)),
            &style(4.0, LineCap::Round, LineJoin::Miter),
        );
        let expected = 40.0 + core::f32::consts::PI * 4.0;
        let got = total_area(&round).abs();
        // Chords cut inside the circle by at most the tolerance.
        assert!(
            got <= expected && got > expected - 0.25 * 2.0 * core::f32::consts::PI * 2.0,
            "{got}"
        );
        for q in round.points() {
            let d = if q.x < 0.0 {
                q.distance(p(0.0, 0.0))
            } else if q.x > 10.0 {
                q.distance(p(10.0, 0.0))
            } else {
                q.y.abs()
            };
            assert!((2.0 - 0.25 - 1e-4..=2.0 + 1e-4).contains(&d), "{q:?}");
        }
    }

    fn corner() -> Path {
        let mut path = Path::new();
        path.move_to(p(0.0, 0.0));
        path.line_to(p(10.0, 0.0));
        path.line_to(p(10.0, 10.0));
        path
    }

    #[test]
    fn miter_join_reaches_the_corner() {
        let out = stroke(&corner(), &style(2.0, LineCap::Butt, LineJoin::Miter));
        // Turning right (clockwise): the outer side is the left one, at (11, -1).
        assert!(
            out.points().contains(&p(11.0, -1.0)),
            "{:?}",
            contours(&out)
        );
        // Two 10x2 bands overlapping in a 1x1 square at the inner corner, plus the 1x1 miter
        // square at the outer corner: 20 + 20 - 1 + 1.
        let a = filled_area(&out);
        assert!((a - 40.0).abs() < 0.05, "{a}");
    }

    #[test]
    fn bevel_and_miter_limit() {
        let bevel = stroke(&corner(), &style(2.0, LineCap::Butt, LineJoin::Bevel));
        assert!(!bevel.points().contains(&p(11.0, -1.0)));
        let a = filled_area(&bevel);
        assert!((a - 39.5).abs() < 0.05, "{a}");
        // A 90° miter is √2 ≈ 1.41 times the width; a limit of 1.4 turns it into a bevel.
        let mut st = style(2.0, LineCap::Butt, LineJoin::Miter);
        st.miter_limit = 1.4;
        assert_eq!(stroke(&corner(), &st), bevel);
        st.miter_limit = 1.42;
        assert!(stroke(&corner(), &st).points().contains(&p(11.0, -1.0)));
    }

    #[test]
    fn round_join_area() {
        let out = stroke(&corner(), &style(2.0, LineCap::Butt, LineJoin::Round));
        // 39 plus a quarter disc of radius 1 at the outer corner, a little less with chords.
        let expected = 39.0 + core::f32::consts::FRAC_PI_4;
        let got = filled_area(&out);
        assert!((got - expected).abs() < 0.05, "{got}");
    }

    #[test]
    fn closed_square_is_two_opposite_rings() {
        let mut path = Path::new();
        path.push_rect(p(0.0, 0.0), p(20.0, 20.0), 0.0, crate::Direction::Clockwise);
        let out = stroke(&path, &style(2.0, LineCap::Round, LineJoin::Miter));
        let rings = contours(&out);
        assert_eq!(rings.len(), 2);
        let (a, b) = (area(&rings[0]), area(&rings[1]));
        assert!(a.signum() != b.signum(), "{a} {b}");
        // Outer 22x22 minus inner 18x18; caps do not apply to closed paths.
        let filled = filled_area(&out);
        assert!(
            (filled - (22.0 * 22.0 - 18.0 * 18.0)).abs() < 0.2,
            "{filled}"
        );
    }

    #[test]
    fn reversal_and_zero_length() {
        // Back and forth along one line, with round joins: a stadium of length 10.
        let mut path = line(p(0.0, 0.0), p(10.0, 0.0));
        path.line_to(p(0.0, 0.0));
        let out = stroke(&path, &style(2.0, LineCap::Butt, LineJoin::Round));
        assert!(out.points().iter().any(|q| q.x > 10.9));
        assert!(out.points().iter().all(|q| q.is_finite()));

        // A zero-length line is a dot for round and square caps, nothing for butt.
        let dot = line(p(5.0, 5.0), p(5.0, 5.0));
        assert!(stroke(&dot, &style(2.0, LineCap::Butt, LineJoin::Miter)).is_empty());
        let sq = stroke(&dot, &style(2.0, LineCap::Square, LineJoin::Miter));
        assert!((total_area(&sq).abs() - 4.0).abs() < 1e-4);
        let round = stroke(&dot, &style(2.0, LineCap::Round, LineJoin::Miter));
        // Chords stray at most the tolerance (0.25) inside the circle of radius 1.
        let a = total_area(&round).abs();
        let pi = core::f32::consts::PI;
        assert!((pi * 0.75 * 0.75..=pi).contains(&a), "{a}");
    }

    #[test]
    fn nothing_for_bad_widths_and_tolerances() {
        let path = line(p(0.0, 0.0), p(10.0, 0.0));
        for w in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(stroke(&path, &style(w, LineCap::Round, LineJoin::Round)).is_empty());
        }
        let mut out = Path::new();
        Stroker::new().stroke(&path, &StrokeStyle::default(), 0.0, &mut out);
        Stroker::new().stroke(&path, &StrokeStyle::default(), f32::NAN, &mut out);
        assert!(out.is_empty());
        // A huge width relative to the tolerance stays bounded.
        let out = stroke(&path, &style(1e9, LineCap::Round, LineJoin::Round));
        assert!(out.len() < 3 * MAX_ARC_STEPS as usize);
    }

    #[test]
    fn tolerance_is_floored_at_the_outline_precision() {
        // A circle of radius 50 at (60, 60), so its largest coordinate is 110, stroked 10 wide:
        // the outline's magnitude is 115 and the floor 115 · 2⁻²⁰ ≈ 1.1e-4.
        let mut path = Path::new();
        path.push_ellipse(p(60.0, 60.0), p(100.0, 100.0), crate::Direction::Clockwise);
        let s = style(10.0, LineCap::Round, LineJoin::Round);
        let floor = 115.0 * MIN_RELATIVE_TOLERANCE;
        let stroke_at = |tol: f32| {
            let mut out = Path::new();
            Stroker::new().stroke(&path, &s, tol, &mut out);
            out
        };
        // Any tolerance below the floor strokes exactly as the floor does (a trillion-times
        // stretch made 3.7 million points out of this kind of path, in fuzzing)...
        let at_floor = stroke_at(floor);
        for tol in [floor * 0.5, 1e-12, f32::MIN_POSITIVE] {
            let out = stroke_at(tol);
            assert_eq!(out.points(), at_floor.points(), "tolerance {tol}");
        }
        // ...which stays bounded: per curve, 1024 flattened points and, on the outside, round
        // inner joins stepping at least √(8 · 2⁻²⁰ · 115 / 5) ≈ 0.013 rad over a quarter turn.
        assert!(at_floor.len() < 4 * 2 * (1024 + 200), "{}", at_floor.len());
        // Above the floor the caller's tolerance is used.
        assert_ne!(stroke_at(floor * 4.0).points(), at_floor.points());
    }

    #[test]
    fn curves_are_stroked_with_round_inner_joins() {
        let mut path = Path::new();
        path.push_ellipse(p(0.0, 0.0), p(100.0, 100.0), crate::Direction::Clockwise);
        let out = stroke(&path, &style(10.0, LineCap::Butt, LineJoin::Miter));
        // Every point lies within the band 45..55 from the centre, give or take the tolerance.
        for q in out.points() {
            let r = q.length();
            assert!(r > 44.7 && r < 55.3, "{q:?} at {r}");
        }
        let band = core::f32::consts::PI * (55.0 * 55.0 - 45.0 * 45.0);
        let filled = filled_area_step(&out, 0.5);
        assert!((filled - band).abs() / band < 0.01, "{filled} vs {band}");
    }

    #[test]
    fn scratch_buffer_is_reused() {
        let mut stroker = Stroker::new();
        let mut out = Path::new();
        stroker.stroke(&corner(), &StrokeStyle::default(), 0.25, &mut out);
        let cap = stroker.points.capacity();
        assert!(cap > 0);
        out.clear();
        stroker.stroke(&corner(), &StrokeStyle::default(), 0.25, &mut out);
        assert_eq!(stroker.points.capacity(), cap);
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

    fn coord() -> impl Strategy<Value = f32> {
        -100.0f32..100.0
    }

    fn point() -> impl Strategy<Value = Point> {
        (coord(), coord()).prop_map(|(x, y)| p(x, y))
    }

    fn any_style() -> impl Strategy<Value = StrokeStyle> {
        (
            0.1f32..30.0,
            prop_oneof![
                Just(LineCap::Butt),
                Just(LineCap::Round),
                Just(LineCap::Square)
            ],
            prop_oneof![
                Just(LineJoin::Miter),
                Just(LineJoin::Round),
                Just(LineJoin::Bevel)
            ],
            1.0f32..10.0,
        )
            .prop_map(|(width, cap, join, miter_limit)| StrokeStyle {
                width,
                cap,
                join,
                miter_limit,
            })
    }

    /// Winding number of `path` (all contours, closed implicitly) around `q`.
    fn winding(path: &Path, q: Point) -> i32 {
        let mut w = 0;
        for c in contours(path) {
            for i in 0..c.len() {
                let (a, b) = (c[i], c[(i + 1) % c.len()]);
                let side = (b - a).cross(q - a);
                if a.y <= q.y && b.y > q.y && side > 0.0 {
                    w += 1;
                } else if b.y <= q.y && a.y > q.y && side < 0.0 {
                    w -= 1;
                }
            }
        }
        w
    }

    /// The area the non-zero fill of `path` covers, sampled on a 0.02-unit grid.
    fn filled_area(path: &Path) -> f32 {
        filled_area_step(path, 0.02)
    }

    /// The area the non-zero fill of `path` covers, sampled on a grid of the given step.
    fn filled_area_step(path: &Path, step: f32) -> f32 {
        let b = path.bounds().unwrap();
        let (nx, ny) = (
            (b.width() / step) as i32 + 1,
            (b.height() / step) as i32 + 1,
        );
        let mut hits = 0u32;
        for j in 0..ny {
            for i in 0..nx {
                let q = p(
                    b.x0 + (i as f32 + 0.5) * step,
                    b.y0 + (j as f32 + 0.5) * step,
                );
                if winding(path, q) != 0 {
                    hits += 1;
                }
            }
        }
        hits as f32 * step * step
    }

    proptest! {
        /// planning.md §5: stroking never produces NaN; and the outline never strays farther
        /// from the path than the widest join or cap allows.
        #[test]
        fn strokes_are_finite_and_near_the_path(
            pts in prop::collection::vec(point(), 1..8),
            curve in any::<bool>(),
            closed in any::<bool>(),
            st in any_style(),
        ) {
            let mut path = Path::new();
            path.move_to(pts[0]);
            for w in pts.windows(2) {
                if curve {
                    let mid = w[0].lerp(w[1], 0.5) + (w[1] - w[0]).perp() * 0.5;
                    path.cubic_to(mid, mid, w[1]);
                } else {
                    path.line_to(w[1]);
                }
            }
            if closed {
                path.close();
            }
            let out = stroke(&path, &st);
            prop_assert!(out.points().iter().all(|q| q.is_finite()));

            let mut poly = Vec::new();
            path.flatten(0.25, |el| if let PathEl::MoveTo(q) | PathEl::LineTo(q) = el { poly.push(q) });
            if closed {
                poly.push(pts[0]);
            }
            let hw = st.width / 2.0;
            let reach = hw * st.miter_limit.max(core::f32::consts::SQRT_2) + 0.5 + 1e-3 * hw;
            for &q in out.points() {
                let d = if poly.len() == 1 {
                    q.distance(poly[0])
                } else {
                    poly.windows(2).map(|w| segment_distance(q, w[0], w[1])).fold(f32::INFINITY, f32::min)
                };
                prop_assert!(d <= reach, "{:?} is {} from the path (reach {})", q, d, reach);
            }
        }

        /// With round caps and joins the stroke is exactly the points within half the width of
        /// the path, so the non-zero fill of the outline can be checked point by point (points
        /// within the tolerance of the edge are skipped).
        #[test]
        fn round_strokes_cover_exactly_the_points_within_half_the_width(
            pts in prop::collection::vec(point(), 2..7),
            closed in any::<bool>(),
            width in 1.0f32..40.0,
            samples in prop::collection::vec(point(), 300),
        ) {
            let mut path = Path::new();
            path.move_to(pts[0]);
            for &q in &pts[1..] {
                path.line_to(q);
            }
            if closed {
                path.close();
            }
            let st = style(width, LineCap::Round, LineJoin::Round);
            let out = stroke(&path, &st);
            let mut poly = pts.clone();
            if closed {
                poly.push(pts[0]);
            }
            let hw = width / 2.0;
            for &q in &samples {
                let d = poly.windows(2).map(|w| segment_distance(q, w[0], w[1])).fold(f32::INFINITY, f32::min);
                if (d - hw).abs() <= 0.25 + 1e-3 {
                    continue;
                }
                let inside = winding(&out, q) != 0;
                prop_assert_eq!(inside, d < hw, "{:?}: distance {} to the path, half width {}", q, d, hw);
            }
        }
    }
}
