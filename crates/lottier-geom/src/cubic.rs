//! Cubic bezier segments.

use crate::Point;

/// A cubic bezier from `p0` to `p3`, with control points `p1` and `p2`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CubicBez {
    /// Start point.
    pub p0: Point,
    /// First control point.
    pub p1: Point,
    /// Second control point.
    pub p2: Point,
    /// End point.
    pub p3: Point,
}

impl CubicBez {
    /// Makes a cubic from its four points.
    #[inline]
    pub const fn new(p0: Point, p1: Point, p2: Point, p3: Point) -> Self {
        Self { p0, p1, p2, p3 }
    }

    /// The point at parameter `t` (0 gives `p0`, 1 gives `p3`).
    #[inline]
    pub fn eval(&self, t: f32) -> Point {
        // Polynomial form, evaluated with Horner's rule: a·t³ + b·t² + c·t + p0.
        let (a, b, c) = self.coefficients();
        ((a * t + b) * t + c) * t + self.p0
    }

    /// The polynomial coefficients `(a, b, c)` of `a·t³ + b·t² + c·t + p0`.
    #[inline]
    fn coefficients(&self) -> (Point, Point, Point) {
        let c = (self.p1 - self.p0) * 3.0;
        let b = (self.p2 - self.p1 * 2.0 + self.p0) * 3.0;
        let a = self.p3 - self.p0 + (self.p1 - self.p2) * 3.0;
        (a, b, c)
    }

    /// The first derivative (the tangent, not normalized) at parameter `t`.
    #[inline]
    pub fn deriv(&self, t: f32) -> Point {
        // 3·[(1-t)²·(p1-p0) + 2(1-t)t·(p2-p1) + t²·(p3-p2)]
        let d0 = self.p1 - self.p0;
        let d1 = self.p2 - self.p1;
        let d2 = self.p3 - self.p2;
        let mt = 1.0 - t;
        (d0 * (mt * mt) + d1 * (2.0 * mt * t) + d2 * (t * t)) * 3.0
    }

    /// The second derivative at parameter `t`.
    #[inline]
    pub fn deriv2(&self, t: f32) -> Point {
        // 6·[(1-t)·(p2 - 2p1 + p0) + t·(p3 - 2p2 + p1)]
        let (dd0, dd1) = self.second_differences();
        (dd0 * (1.0 - t) + dd1 * t) * 6.0
    }

    /// `p0 - 2p1 + p2` and `p1 - 2p2 + p3`.
    #[inline]
    fn second_differences(&self) -> (Point, Point) {
        (
            self.p0 - self.p1 * 2.0 + self.p2,
            self.p1 - self.p2 * 2.0 + self.p3,
        )
    }

    /// Splits the curve at parameter `t` into the parts before and after (de Casteljau).
    pub fn split(&self, t: f32) -> (Self, Self) {
        let p01 = self.p0.lerp(self.p1, t);
        let p12 = self.p1.lerp(self.p2, t);
        let p23 = self.p2.lerp(self.p3, t);
        let p012 = p01.lerp(p12, t);
        let p123 = p12.lerp(p23, t);
        let mid = p012.lerp(p123, t);
        (
            Self::new(self.p0, p01, p012, mid),
            Self::new(mid, p123, p23, self.p3),
        )
    }

    /// The part of the curve between parameters `t0` and `t1`, as a cubic of its own.
    ///
    /// Its end points are exactly `eval(t0)` and `eval(t1)` (the 0 and 1 ends are `p0` and `p3`
    /// exactly).
    pub fn subsegment(&self, t0: f32, t1: f32) -> Self {
        let p0 = self.eval_exact_ends(t0);
        let p3 = self.eval_exact_ends(t1);
        // The control points follow from the derivative, scaled to the new parameter range.
        let scale = (t1 - t0) / 3.0;
        let p1 = p0 + self.deriv(t0) * scale;
        let p2 = p3 - self.deriv(t1) * scale;
        Self::new(p0, p1, p2, p3)
    }

    #[inline]
    fn eval_exact_ends(&self, t: f32) -> Point {
        if t == 0.0 {
            self.p0
        } else if t == 1.0 {
            self.p3
        } else {
            self.eval(t)
        }
    }

    /// How many straight segments, at equal steps of `t`, keep every point of the curve within
    /// `tolerance` of the polyline through them (Wang's formula).
    ///
    /// The result is at least 1 and at most [`CubicBez::MAX_FLATTEN_SEGMENTS`]; non-finite input
    /// or a tolerance that is not positive gives 1, so untrusted coordinates cannot make it
    /// unbounded.
    pub fn flatten_segments(&self, tolerance: f32) -> u32 {
        // For a degree-n bezier split into N equal parameter steps, the distance between the
        // curve and the chord polyline is at most n(n-1)/8 · max|second difference| / N².
        // With n = 3 that is 0.75 · M / N² ≤ tolerance.
        if tolerance.is_nan() || tolerance <= 0.0 {
            return 1;
        }
        let (dd0, dd1) = self.second_differences();
        let m = dd0.length_squared().max(dd1.length_squared());
        let n_squared = 0.75 * crate::math::sqrt(m) / tolerance;
        if n_squared.is_nan() || n_squared <= 1.0 {
            return 1;
        }
        let n = crate::math::sqrt(n_squared);
        if n >= Self::MAX_FLATTEN_SEGMENTS as f32 {
            // Includes infinity.
            return Self::MAX_FLATTEN_SEGMENTS;
        }
        // 1 < n < MAX here, so the cast is exact in range; round up.
        let whole = n as u32;
        if (whole as f32) < n { whole + 1 } else { whole }
    }

    /// Most segments [`CubicBez::flatten_segments`] returns for one curve. A curve that would need
    /// more (thousands of pixels long at high curvature) is flattened more coarsely than asked.
    pub const MAX_FLATTEN_SEGMENTS: u32 = 1024;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }

    fn close(a: Point, b: Point, tol: f32) -> bool {
        a.distance(b) <= tol
    }

    fn sample() -> CubicBez {
        CubicBez::new(p(0.0, 0.0), p(10.0, 30.0), p(40.0, -20.0), p(50.0, 10.0))
    }

    /// The textbook Bernstein form, to check the faster forms against.
    fn bernstein(c: &CubicBez, t: f32) -> Point {
        let mt = 1.0 - t;
        c.p0 * (mt * mt * mt)
            + c.p1 * (3.0 * mt * mt * t)
            + c.p2 * (3.0 * mt * t * t)
            + c.p3 * (t * t * t)
    }

    #[test]
    fn eval_matches_bernstein_and_hits_ends() {
        let c = sample();
        assert_eq!(c.eval(0.0), c.p0);
        assert!(close(c.eval(1.0), c.p3, 1e-4));
        for i in 0..=20 {
            let t = i as f32 / 20.0;
            assert!(close(c.eval(t), bernstein(&c, t), 1e-4));
        }
    }

    #[test]
    fn derivatives_match_finite_differences() {
        let c = sample();
        let h = 1e-3;
        for t in [0.1_f32, 0.5, 0.9] {
            let fd = (bernstein(&c, t + h) - bernstein(&c, t - h)) / (2.0 * h);
            assert!(close(c.deriv(t), fd, 0.05), "{t}");
            let fd2 = (c.deriv(t + h) - c.deriv(t - h)) / (2.0 * h);
            assert!(close(c.deriv2(t), fd2, 0.05), "{t}");
        }
        assert_eq!(c.deriv(0.0), (c.p1 - c.p0) * 3.0);
        assert_eq!(c.deriv(1.0), (c.p3 - c.p2) * 3.0);
    }

    #[test]
    fn split_and_subsegment_trace_the_same_curve() {
        let c = sample();
        let (left, right) = c.split(0.3);
        assert_eq!(left.p0, c.p0);
        assert_eq!(right.p3, c.p3);
        assert_eq!(left.p3, right.p0);
        let sub = c.subsegment(0.3, 0.8);
        for i in 0..=10 {
            let u = i as f32 / 10.0;
            assert!(close(left.eval(u), c.eval(0.3 * u), 1e-3));
            assert!(close(right.eval(u), c.eval(0.3 + 0.7 * u), 1e-3));
            assert!(close(sub.eval(u), c.eval(0.3 + 0.5 * u), 1e-3));
        }
        let whole = c.subsegment(0.0, 1.0);
        assert_eq!((whole.p0, whole.p3), (c.p0, c.p3));
    }

    #[test]
    fn segment_counts() {
        // A straight cubic with evenly spaced control points needs one segment.
        let line = CubicBez::new(p(0.0, 0.0), p(1.0, 0.0), p(2.0, 0.0), p(3.0, 0.0));
        assert_eq!(line.flatten_segments(0.25), 1);
        // Finer tolerance, more segments; never fewer than 1.
        let c = sample();
        let coarse = c.flatten_segments(1.0);
        let fine = c.flatten_segments(0.01);
        assert!(coarse >= 1 && fine > coarse, "{coarse} {fine}");
        // Hostile input stays bounded.
        let huge = CubicBez::new(p(0.0, 0.0), p(1e30, 0.0), p(-1e30, 1e30), p(0.0, 0.0));
        assert_eq!(huge.flatten_segments(0.25), CubicBez::MAX_FLATTEN_SEGMENTS);
        let nan = CubicBez::new(p(f32::NAN, 0.0), p(1.0, 0.0), p(2.0, 0.0), p(3.0, 0.0));
        assert_eq!(nan.flatten_segments(0.25), 1);
        assert_eq!(c.flatten_segments(0.0), 1);
        assert_eq!(c.flatten_segments(-1.0), 1);
        assert_eq!(c.flatten_segments(f32::NAN), 1);
    }
}
