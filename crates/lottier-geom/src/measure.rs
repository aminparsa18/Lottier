//! Measuring paths and cutting out parts of them by length.

use alloc::vec::Vec;
use core::ops::Range;

use crate::{CubicBez, Path, PathEl, Point, TrimRange};

/// Lengths along a [`Path`], for cutting out a part between two distances (trim paths).
///
/// [`PathMeasure::set_path`] reuses the memory of the previous path, so one `PathMeasure` can
/// measure a path every frame without allocating once it has grown to size.
///
/// Curves are measured as polylines through points at equal steps of `t`. How many points a
/// curve gets depends on its shape, not its size (at most about 120), so lengths are equally
/// accurate in any units. Cutting at a distance uses the same points, so a cut at the full
/// length ends exactly at the end. Lengths are summed in `f64` (planning.md §6). Sub-paths made
/// of a single move have no length and are dropped.
#[derive(Clone, Debug, Default)]
pub struct PathMeasure {
    pub(crate) segments: Vec<Segment>,
    pub(crate) subpaths: Vec<Subpath>,
    total: f64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Kind {
    Line(Point, Point),
    Cubic(CubicBez),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Segment {
    pub(crate) kind: Kind,
    /// Distance from the start of the path to the start of this segment.
    pub(crate) start: f64,
    pub(crate) length: f64,
    /// Whether this is the line a close draws back to the sub-path's start.
    closing: bool,
}

impl Segment {
    pub(crate) fn end(&self) -> f64 {
        self.start + self.length
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Subpath {
    pub(crate) segments: Range<usize>,
    pub(crate) closed: bool,
}

/// How finely a curve is sampled for measuring: a tolerance this fraction of the length of its
/// control polygon, so the number of samples does not depend on the curve's size.
const RELATIVE_TOLERANCE: f32 = 1e-4;

fn sample_count(c: &CubicBez) -> u32 {
    let hull = c.p0.distance(c.p1) + c.p1.distance(c.p2) + c.p2.distance(c.p3);
    c.flatten_segments(hull * RELATIVE_TOLERANCE)
}

fn cubic_length(c: &CubicBez) -> f64 {
    let n = sample_count(c);
    let mut prev = c.p0;
    let mut sum = 0.0f64;
    for i in 1..=n {
        let p = if i == n {
            c.p3
        } else {
            c.eval(i as f32 / n as f32)
        };
        sum += f64::from(prev.distance(p));
        prev = p;
    }
    sum
}

/// The parameter at distance `d` along `c`, measured on the same polyline as [`cubic_length`].
fn cubic_t_at(c: &CubicBez, d: f64) -> f32 {
    if d <= 0.0 {
        return 0.0;
    }
    let n = sample_count(c);
    let mut prev = c.p0;
    let mut walked = 0.0f64;
    for i in 1..=n {
        let p = if i == n {
            c.p3
        } else {
            c.eval(i as f32 / n as f32)
        };
        let step = f64::from(prev.distance(p));
        if walked + step >= d {
            let frac = if step > 0.0 { (d - walked) / step } else { 0.0 };
            return ((i - 1) as f32 + frac as f32) / n as f32;
        }
        walked += step;
        prev = p;
    }
    1.0
}

impl PathMeasure {
    /// A measure of an empty path.
    pub const fn new() -> Self {
        Self {
            segments: Vec::new(),
            subpaths: Vec::new(),
            total: 0.0,
        }
    }

    /// Measures `path`, replacing what was measured before (keeping the memory).
    pub fn set_path(&mut self, path: &Path) {
        self.segments.clear();
        self.subpaths.clear();
        self.total = 0.0;
        let mut current = Point::ZERO;
        let mut start = Point::ZERO;
        let mut first = 0;
        for el in path.elements() {
            match el {
                PathEl::MoveTo(p) => {
                    self.finish_subpath(first, false);
                    first = self.segments.len();
                    current = p;
                    start = p;
                }
                PathEl::LineTo(p) => {
                    self.push(Kind::Line(current, p), false);
                    current = p;
                }
                PathEl::CubicTo(p1, p2, p3) => {
                    self.push(Kind::Cubic(CubicBez::new(current, p1, p2, p3)), false);
                    current = p3;
                }
                PathEl::Close => {
                    self.push(Kind::Line(current, start), true);
                    self.finish_subpath(first, true);
                    first = self.segments.len();
                    current = start;
                }
            }
        }
        self.finish_subpath(first, false);
    }

    fn push(&mut self, kind: Kind, closing: bool) {
        let length = match &kind {
            Kind::Line(a, b) => f64::from(a.distance(*b)),
            Kind::Cubic(c) => cubic_length(c),
        };
        // Non-finite coordinates would poison every distance after them.
        let length = if length.is_finite() { length } else { 0.0 };
        self.segments.push(Segment {
            kind,
            start: self.total,
            length,
            closing,
        });
        self.total += length;
    }

    fn finish_subpath(&mut self, first: usize, closed: bool) {
        let end = self.segments.len();
        if end > first {
            self.subpaths.push(Subpath {
                segments: first..end,
                closed,
            });
        }
    }

    /// The total length of the path.
    #[inline]
    pub fn length(&self) -> f64 {
        self.total
    }

    /// Appends to `out` the part of the path between distances `from` and `to` (clamped to the
    /// path's length). Nothing is appended unless `from < to`.
    ///
    /// Segments wholly inside keep their exact points; segments cut at either end are split. A
    /// sub-path kept whole stays closed if it was; every other piece starts with a move and is
    /// open.
    pub fn extract(&self, from: f64, to: f64, out: &mut Path) {
        self.extract_joined(from, to, false, out);
    }

    /// Like [`PathMeasure::extract`]; with `join`, a first piece that starts where `out` ends
    /// continues `out`'s sub-path instead of starting a new one.
    fn extract_joined(&self, from: f64, to: f64, join: bool, out: &mut Path) {
        if from.is_nan() || to.is_nan() {
            return;
        }
        let from = from.max(0.0);
        let to = to.min(self.total);
        if !matches!(from.partial_cmp(&to), Some(core::cmp::Ordering::Less)) {
            return;
        }
        let mut join = join;
        for sub in &self.subpaths {
            let Some(segments) = self.segments.get(sub.segments.clone()) else {
                continue;
            };
            let (Some(first), Some(last)) = (segments.first(), segments.last()) else {
                continue;
            };
            if last.end() <= from {
                continue;
            }
            if first.start >= to {
                break;
            }
            let whole = from <= first.start && to >= last.end();
            let mut started = false;
            for seg in segments {
                // Skip segments that end before `from` or start after `to`. A zero-length
                // segment exactly at a boundary is kept: it adds nothing.
                if seg.end() < from || (seg.end() == from && seg.length > 0.0) {
                    continue;
                }
                if seg.start > to || (seg.start == to && seg.length > 0.0) {
                    break;
                }
                if whole && sub.closed && seg.closing {
                    // Drawn by the close below.
                    continue;
                }
                let full = from <= seg.start && to >= seg.end();
                let piece = if full {
                    seg.kind
                } else {
                    cut(seg, from - seg.start, to - seg.start)
                };
                if !started {
                    let p = match piece {
                        Kind::Line(a, _) => a,
                        Kind::Cubic(c) => c.p0,
                    };
                    if !(join && out.last_point() == Some(p)) {
                        out.move_to(p);
                    }
                    started = true;
                }
                match piece {
                    Kind::Line(_, b) => out.line_to(b),
                    Kind::Cubic(c) => out.cubic_to(c.p1, c.p2, c.p3),
                }
            }
            if whole && sub.closed {
                out.close();
            }
            join = false;
        }
    }

    /// Appends to `out` the part of the path a Lottie trim keeps (see [`TrimRange`]).
    ///
    /// [`TrimRange::Full`] appends the whole path; callers that can use the original path as it
    /// is should do so instead. For [`TrimRange::Wrapped`], the piece from the beginning
    /// continues the piece that ends the path when the last sub-path is closed and the two meet,
    /// as lottie-web joins them, so a closed shape shows no seam.
    pub fn trim(&self, range: TrimRange, out: &mut Path) {
        let total = self.total;
        match range {
            TrimRange::Empty => {}
            TrimRange::Full => self.extract(0.0, total, out),
            TrimRange::Span { start, end } => self.extract(start * total, end * total, out),
            TrimRange::Wrapped { start, end } => {
                self.extract(start * total, total, out);
                let closed = self.subpaths.last().is_some_and(|s| s.closed);
                self.extract_joined(0.0, end * total, closed, out);
            }
        }
    }
}

/// The part of `seg` between distances `a` and `b` from its start.
pub(crate) fn cut(seg: &Segment, a: f64, b: f64) -> Kind {
    let a = a.max(0.0);
    let b = b.min(seg.length);
    match seg.kind {
        Kind::Line(p, q) => {
            let (t0, t1) = if seg.length > 0.0 {
                ((a / seg.length) as f32, (b / seg.length) as f32)
            } else {
                (0.0, 1.0)
            };
            let start = if t0 <= 0.0 { p } else { p.lerp(q, t0) };
            let end = if t1 >= 1.0 { q } else { p.lerp(q, t1) };
            Kind::Line(start, end)
        }
        Kind::Cubic(c) => {
            let t0 = if a <= 0.0 { 0.0 } else { cubic_t_at(&c, a) };
            let t1 = if b >= seg.length {
                1.0
            } else {
                cubic_t_at(&c, b)
            };
            Kind::Cubic(c.subsegment(t0, t1))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;
    use proptest::prelude::*;

    fn p(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }

    fn els(path: &Path) -> Vec<PathEl> {
        path.elements().collect()
    }

    fn measure(path: &Path) -> PathMeasure {
        let mut m = PathMeasure::new();
        m.set_path(path);
        m
    }

    fn square() -> Path {
        let mut path = Path::new();
        path.move_to(p(0.0, 0.0));
        path.line_to(p(10.0, 0.0));
        path.line_to(p(10.0, 10.0));
        path.line_to(p(0.0, 10.0));
        path.close();
        path
    }

    #[test]
    fn lengths() {
        assert_eq!(measure(&square()).length(), 40.0);
        assert_eq!(measure(&Path::new()).length(), 0.0);
        // A quarter circle of radius 100 drawn with the usual kappa. The cubic bulges slightly
        // outside the circle: its length is 157.1017 (sampled 200 000 times), not 50π.
        let k = 0.552_284_8 * 100.0;
        let mut arc = Path::new();
        arc.move_to(p(100.0, 0.0));
        arc.cubic_to(p(100.0, k), p(k, 100.0), p(0.0, 100.0));
        let len = measure(&arc).length();
        let expected = 157.1017;
        assert!((len - expected).abs() < 0.01, "{len} vs {expected}");
    }

    #[test]
    fn extract_lines() {
        let m = measure(&square());
        let mut out = Path::new();
        m.extract(5.0, 25.0, &mut out);
        assert_eq!(
            els(&out),
            [
                PathEl::MoveTo(p(5.0, 0.0)),
                PathEl::LineTo(p(10.0, 0.0)),
                PathEl::LineTo(p(10.0, 10.0)),
                PathEl::LineTo(p(5.0, 10.0)),
            ]
        );
        // Through the closing side.
        let mut out = Path::new();
        m.extract(35.0, 40.0, &mut out);
        assert_eq!(
            els(&out),
            [PathEl::MoveTo(p(0.0, 5.0)), PathEl::LineTo(p(0.0, 0.0))]
        );
        // Empty and reversed ranges add nothing; out-of-range values are clamped.
        let mut out = Path::new();
        m.extract(7.0, 7.0, &mut out);
        m.extract(9.0, 3.0, &mut out);
        m.extract(f64::NAN, 3.0, &mut out);
        assert!(out.is_empty());
        m.extract(-10.0, 1e9, &mut out);
        assert_eq!(els(&out), els(&square()));
    }

    #[test]
    fn trim_whole_closed_path_keeps_the_close() {
        let m = measure(&square());
        let mut out = Path::new();
        m.trim(TrimRange::Full, &mut out);
        assert_eq!(els(&out), els(&square()));
    }

    #[test]
    fn wrapped_trim_joins_on_a_closed_path() {
        let m = measure(&square());
        let mut out = Path::new();
        // 30..40 then 0..10: one piece through the corner at (0, 0).
        m.trim(
            TrimRange::Wrapped {
                start: 0.75,
                end: 0.25,
            },
            &mut out,
        );
        assert_eq!(
            els(&out),
            [
                PathEl::MoveTo(p(0.0, 10.0)),
                PathEl::LineTo(p(0.0, 0.0)),
                PathEl::LineTo(p(10.0, 0.0)),
            ]
        );
    }

    #[test]
    fn wrapped_trim_on_an_open_path_gives_two_pieces() {
        let mut path = Path::new();
        path.move_to(p(0.0, 0.0));
        path.line_to(p(10.0, 0.0));
        let m = measure(&path);
        let mut out = Path::new();
        m.trim(
            TrimRange::Wrapped {
                start: 0.8,
                end: 0.2,
            },
            &mut out,
        );
        assert_eq!(
            els(&out),
            [
                PathEl::MoveTo(p(8.0, 0.0)),
                PathEl::LineTo(p(10.0, 0.0)),
                PathEl::MoveTo(p(0.0, 0.0)),
                PathEl::LineTo(p(2.0, 0.0)),
            ]
        );
    }

    #[test]
    fn several_sub_paths_are_measured_as_one() {
        let mut path = Path::new();
        path.move_to(p(0.0, 0.0));
        path.line_to(p(10.0, 0.0));
        path.move_to(p(0.0, 5.0)); // a lone move between them adds nothing
        path.move_to(p(0.0, 10.0));
        path.line_to(p(10.0, 10.0));
        let m = measure(&path);
        assert_eq!(m.length(), 20.0);
        let mut out = Path::new();
        m.trim(
            TrimRange::Span {
                start: 0.25,
                end: 0.75,
            },
            &mut out,
        );
        assert_eq!(
            els(&out),
            [
                PathEl::MoveTo(p(5.0, 0.0)),
                PathEl::LineTo(p(10.0, 0.0)),
                PathEl::MoveTo(p(0.0, 10.0)),
                PathEl::LineTo(p(5.0, 10.0)),
            ]
        );
    }

    #[test]
    fn cut_curves_trace_the_original() {
        let c = CubicBez::new(p(0.0, 0.0), p(0.0, 80.0), p(100.0, 80.0), p(100.0, 0.0));
        let mut path = Path::new();
        path.move_to(c.p0);
        path.cubic_to(c.p1, c.p2, c.p3);
        let m = measure(&path);
        let mut out = Path::new();
        m.extract(m.length() * 0.25, m.length() * 0.5, &mut out);
        let Some(PathEl::CubicTo(_, _, end)) = out.elements().nth(1) else {
            panic!("{:?}", els(&out));
        };
        // By symmetry, half the length is the middle of the curve.
        assert!(end.distance(c.eval(0.5)) < 0.05, "{end:?}");
        assert!((measure(&out).length() - m.length() * 0.25).abs() < 0.05);
    }

    #[test]
    fn set_path_keeps_capacity_and_resets() {
        let mut m = measure(&square());
        let caps = (m.segments.capacity(), m.subpaths.capacity());
        m.set_path(&Path::new());
        assert_eq!(m.length(), 0.0);
        assert_eq!((m.segments.capacity(), m.subpaths.capacity()), caps);
    }

    #[test]
    fn non_finite_coordinates_do_not_poison_lengths() {
        let mut path = Path::new();
        path.move_to(p(0.0, 0.0));
        path.line_to(p(f32::INFINITY, 0.0));
        path.line_to(p(0.0, 10.0));
        let m = measure(&path);
        assert!(m.length().is_finite());
        let mut out = Path::new();
        m.trim(
            TrimRange::Span {
                start: 0.1,
                end: 0.9,
            },
            &mut out,
        );
    }

    #[derive(Clone, Debug)]
    enum Op {
        Line(Point),
        Cubic(Point, Point, Point),
        Close,
    }

    fn point() -> impl Strategy<Value = Point> {
        (-200.0f32..200.0, -200.0f32..200.0).prop_map(|(x, y)| p(x, y))
    }

    fn op() -> impl Strategy<Value = Op> {
        prop_oneof![
            3 => point().prop_map(Op::Line),
            3 => (point(), point(), point()).prop_map(|(a, b, c)| Op::Cubic(a, b, c)),
            1 => Just(Op::Close),
        ]
    }

    /// Random paths: sub-paths of lines and cubics, some closed, none a lone move.
    fn path() -> impl Strategy<Value = Path> {
        prop::collection::vec((point(), prop::collection::vec(op(), 1..6)), 1..4).prop_map(|subs| {
            let mut path = Path::new();
            for (start, ops) in subs {
                path.move_to(start);
                let mut drew = false;
                for op in ops {
                    match op {
                        Op::Line(q) => path.line_to(q),
                        Op::Cubic(a, b, c) => path.cubic_to(a, b, c),
                        Op::Close if drew => {
                            path.close();
                            break;
                        }
                        Op::Close => continue,
                    }
                    drew = true;
                }
                if !drew {
                    path.line_to(start + p(1.0, 1.0));
                }
            }
            path
        })
    }

    proptest! {
        /// planning.md §5: trim of [0, 1] equals the input.
        #[test]
        fn trimming_everything_gives_the_input(path in path()) {
            let m = measure(&path);
            let mut out = Path::new();
            m.trim(TrimRange::Full, &mut out);
            prop_assert_eq!(els(&out), els(&path));
            let mut out = Path::new();
            m.extract(0.0, m.length(), &mut out);
            prop_assert_eq!(els(&out), els(&path));
        }

        /// A cut-out piece is as long as asked.
        #[test]
        fn extracted_length_matches(path in path(), a in 0.0f64..1.0, b in 0.0f64..1.0) {
            let m = measure(&path);
            let (from, to) = (a.min(b) * m.length(), a.max(b) * m.length());
            let mut out = Path::new();
            m.extract(from, to, &mut out);
            let got = measure(&out).length();
            // Cut curves are re-sampled, so allow a small relative error.
            let tol = 1e-3 * m.length() + 1e-3;
            prop_assert!((got - (to - from)).abs() <= tol, "{} vs {}", got, to - from);
        }
    }
}
