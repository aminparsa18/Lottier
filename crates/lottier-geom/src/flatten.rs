//! Flattening paths into straight lines.

use crate::{CubicBez, Path, PathEl, Point};

impl Path {
    /// Turns the path into straight lines, so no point of any curve is farther than `tolerance`
    /// from them, and passes each element to `out` in order.
    ///
    /// `out` receives only [`PathEl::MoveTo`], [`PathEl::LineTo`] and [`PathEl::Close`]; moves
    /// and closes are passed through as they are. `tolerance` is in the path's units: transform
    /// the path to device pixels first to get a tolerance in pixels (0.25 px is the renderer's
    /// default, planning.md §3.5).
    ///
    /// Each cubic is cut at equal steps of its parameter, as many as
    /// [`CubicBez::flatten_segments`] gives: a proven bound, never more than
    /// [`CubicBez::MAX_FLATTEN_SEGMENTS`] per curve. Nothing is allocated.
    pub fn flatten(&self, tolerance: f32, mut out: impl FnMut(PathEl)) {
        let mut current = Point::ZERO;
        let mut start = Point::ZERO;
        for el in self.elements() {
            match el {
                PathEl::MoveTo(p) => {
                    current = p;
                    start = p;
                    out(el);
                }
                PathEl::LineTo(p) => {
                    current = p;
                    out(el);
                }
                PathEl::CubicTo(p1, p2, p3) => {
                    let cubic = CubicBez::new(current, p1, p2, p3);
                    let n = cubic.flatten_segments(tolerance);
                    let step = 1.0 / n as f32;
                    for i in 1..n {
                        out(PathEl::LineTo(cubic.eval(i as f32 * step)));
                    }
                    // The last point is the end point exactly, so curves join without gaps.
                    out(PathEl::LineTo(p3));
                    current = p3;
                }
                PathEl::Close => {
                    current = start;
                    out(el);
                }
            }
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

    fn flat(path: &Path, tolerance: f32) -> Vec<PathEl> {
        let mut out = Vec::new();
        path.flatten(tolerance, |el| out.push(el));
        out
    }

    #[test]
    fn lines_moves_and_closes_pass_through() {
        let mut path = Path::new();
        path.move_to(p(1.0, 1.0));
        path.line_to(p(5.0, 1.0));
        path.close();
        path.move_to(p(9.0, 9.0));
        path.line_to(p(9.0, 3.0));
        assert_eq!(flat(&path, 0.25), path.elements().collect::<Vec<_>>());
    }

    #[test]
    fn curves_become_lines_ending_exactly_at_their_end_point() {
        let mut path = Path::new();
        path.move_to(p(0.0, 0.0));
        path.cubic_to(p(0.0, 50.0), p(100.0, 50.0), p(100.0, 0.0));
        path.close();
        let out = flat(&path, 0.25);
        let n = CubicBez::new(p(0.0, 0.0), p(0.0, 50.0), p(100.0, 50.0), p(100.0, 0.0))
            .flatten_segments(0.25) as usize;
        assert!(n > 4, "{n}");
        // Move, n lines, close.
        assert_eq!(out.len(), n + 2);
        assert_eq!(out.first(), Some(&PathEl::MoveTo(p(0.0, 0.0))));
        assert_eq!(out.get(n), Some(&PathEl::LineTo(p(100.0, 0.0))));
        assert_eq!(out.last(), Some(&PathEl::Close));
        assert!(out.iter().all(|el| !matches!(el, PathEl::CubicTo(..))));
    }

    #[test]
    fn a_curve_after_a_close_starts_at_the_closed_sub_path() {
        let mut path = Path::new();
        path.move_to(p(0.0, 0.0));
        path.line_to(p(10.0, 0.0));
        path.close();
        // Implicitly moves back to (0, 0); the curve starts there.
        path.cubic_to(p(0.0, 10.0), p(0.0, 10.0), p(0.0, 20.0));
        let out = flat(&path, 0.25);
        assert_eq!(out.get(3), Some(&PathEl::MoveTo(p(0.0, 0.0))));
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
        -500.0f32..500.0
    }

    fn point() -> impl Strategy<Value = Point> {
        (coord(), coord()).prop_map(|(x, y)| p(x, y))
    }

    proptest! {
        /// planning.md §5: flattening stays within tolerance. Every point of the curve lies
        /// within `tolerance` of the polyline (with a little room for f32 rounding).
        #[test]
        fn flattening_stays_within_tolerance(
            p0 in point(), p1 in point(), p2 in point(), p3 in point(),
            tolerance in prop_oneof![Just(0.25f32), 0.05f32..2.0],
        ) {
            let cubic = CubicBez::new(p0, p1, p2, p3);
            prop_assume!(cubic.flatten_segments(tolerance) < CubicBez::MAX_FLATTEN_SEGMENTS);
            let mut path = Path::new();
            path.move_to(p0);
            path.cubic_to(p1, p2, p3);
            let mut poly = Vec::new();
            path.flatten(tolerance, |el| match el {
                PathEl::MoveTo(q) | PathEl::LineTo(q) => poly.push(q),
                _ => {}
            });
            prop_assert_eq!(poly.last().copied(), Some(p3));
            // f32 rounding of coordinates up to 500 is about 3e-5 each; allow a few ulps.
            let slack = 1e-3;
            for i in 0..=400 {
                let q = cubic.eval(i as f32 / 400.0);
                let d = poly
                    .windows(2)
                    .map(|w| segment_distance(q, w[0], w[1]))
                    .fold(f32::INFINITY, f32::min);
                prop_assert!(d <= tolerance + slack, "t = {}: {} > {}", i, d, tolerance);
            }
        }
    }
}
