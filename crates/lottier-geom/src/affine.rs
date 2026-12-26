//! 2D affine transforms.

use core::ops::Mul;

use crate::{Point, math};

/// A 2D affine transform, in the same layout as the Canvas and SVG `matrix(a, b, c, d, e, f)`:
///
/// ```text
/// x' = a·x + c·y + e
/// y' = b·x + d·y + f
/// ```
///
/// Compose with [`Affine::then`] (apply `self`, then the argument) or with `*` in the usual
/// mathematical order: `m * n` applies `n` first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    /// x scale (with rotation).
    pub a: f32,
    /// y shear (with rotation).
    pub b: f32,
    /// x shear (with rotation).
    pub c: f32,
    /// y scale (with rotation).
    pub d: f32,
    /// x translation.
    pub e: f32,
    /// y translation.
    pub f: f32,
}

impl Default for Affine {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Affine {
    /// The transform that changes nothing.
    pub const IDENTITY: Self = Self::new(1.0, 0.0, 0.0, 1.0, 0.0, 0.0);

    /// Makes a transform from its six coefficients (see the type's documentation).
    #[inline]
    pub const fn new(a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) -> Self {
        Self { a, b, c, d, e, f }
    }

    /// Moves by `(tx, ty)`.
    #[inline]
    pub const fn translate(tx: f32, ty: f32) -> Self {
        Self::new(1.0, 0.0, 0.0, 1.0, tx, ty)
    }

    /// Scales by `sx` horizontally and `sy` vertically, about the origin.
    #[inline]
    pub const fn scale(sx: f32, sy: f32) -> Self {
        Self::new(sx, 0.0, 0.0, sy, 0.0, 0.0)
    }

    /// Rotates by `radians` about the origin; positive turns clockwise on screen (y down).
    #[inline]
    pub fn rotate(radians: f32) -> Self {
        let (sin, cos) = math::sin_cos(radians);
        Self::from_sin_cos(sin, cos)
    }

    /// Rotates by `degrees` about the origin, clockwise on screen, as Lottie rotations do.
    ///
    /// Multiples of 90° give exact results (no `-4e-8` where 0 is meant), so axis-aligned shapes
    /// stay on whole pixels.
    pub fn rotate_degrees(degrees: f32) -> Self {
        let turn = degrees % 360.0;
        let (sin, cos) = if turn == 0.0 {
            (0.0, 1.0)
        } else if turn == 90.0 || turn == -270.0 {
            (1.0, 0.0)
        } else if turn == 180.0 || turn == -180.0 {
            (0.0, -1.0)
        } else if turn == 270.0 || turn == -90.0 {
            (-1.0, 0.0)
        } else {
            math::sin_cos(turn.to_radians())
        };
        Self::from_sin_cos(sin, cos)
    }

    #[inline]
    const fn from_sin_cos(sin: f32, cos: f32) -> Self {
        Self::new(cos, sin, -sin, cos, 0.0, 0.0)
    }

    /// Shears: `x' = x + kx·y`, `y' = ky·x + y`. `kx` and `ky` are tangents of the shear angles.
    #[inline]
    pub const fn skew(kx: f32, ky: f32) -> Self {
        Self::new(1.0, ky, kx, 1.0, 0.0, 0.0)
    }

    /// Lottie's skew (`sk`) along a skew axis (`sa`), both in degrees, as lottie-web builds it
    /// (`Matrix.skewFromAxis(-sk, sa)`): rotate by the axis, shear x by `-tan(skew)`, rotate
    /// back. Written in closed form, so it is rounded once:
    ///
    /// ```text
    /// k = -tan(skew), c = cos(axis), s = sin(axis)
    /// a = 1 + k·c·s   c = k·c²
    /// b = -k·s²       d = 1 - k·c·s
    /// ```
    ///
    /// A skew of 0 is exactly the identity, whatever the axis. A skew of ±90° is not finite.
    pub fn skew_axis(skew_degrees: f32, axis_degrees: f32) -> Self {
        if skew_degrees == 0.0 {
            return Self::IDENTITY;
        }
        let k = -math::tan(skew_degrees.to_radians());
        let (s, c) = math::sin_cos(axis_degrees.to_radians());
        let kcs = k * c * s;
        Self::new(1.0 + kcs, -k * s * s, k * c * c, 1.0 - kcs, 0.0, 0.0)
    }

    /// The transform that applies `self` first, then `next`.
    #[inline]
    pub fn then(self, next: Self) -> Self {
        let (s, o) = (self, next);
        Self::new(
            o.a * s.a + o.c * s.b,
            o.b * s.a + o.d * s.b,
            o.a * s.c + o.c * s.d,
            o.b * s.c + o.d * s.d,
            o.a * s.e + o.c * s.f + o.e,
            o.b * s.e + o.d * s.f + o.f,
        )
    }

    /// Transforms a point.
    #[inline]
    pub fn apply(&self, p: Point) -> Point {
        Point::new(
            self.a * p.x + self.c * p.y + self.e,
            self.b * p.x + self.d * p.y + self.f,
        )
    }

    /// Transforms a vector: like [`Affine::apply`] without the translation.
    #[inline]
    pub fn apply_vector(&self, v: Point) -> Point {
        Point::new(self.a * v.x + self.c * v.y, self.b * v.x + self.d * v.y)
    }

    /// The determinant of the linear part: the factor by which areas scale, negative when the
    /// transform mirrors.
    #[inline]
    pub fn determinant(&self) -> f32 {
        self.a * self.d - self.b * self.c
    }

    /// The inverse transform, or `None` if this one is singular (it collapses the plane onto a
    /// line or a point) or the inverse would not be finite.
    pub fn invert(&self) -> Option<Self> {
        let det = self.determinant();
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        let inv = 1.0 / det;
        let m = Self::new(
            self.d * inv,
            -self.b * inv,
            -self.c * inv,
            self.a * inv,
            (self.c * self.f - self.d * self.e) * inv,
            (self.b * self.e - self.a * self.f) * inv,
        );
        m.is_finite().then_some(m)
    }

    /// Whether every coefficient is finite.
    #[inline]
    pub fn is_finite(&self) -> bool {
        self.a.is_finite()
            && self.b.is_finite()
            && self.c.is_finite()
            && self.d.is_finite()
            && self.e.is_finite()
            && self.f.is_finite()
    }
}

impl Mul for Affine {
    type Output = Self;

    /// `self * rhs` applies `rhs` first, then `self`.
    #[inline]
    fn mul(self, rhs: Self) -> Self {
        rhs.then(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn close(a: Point, b: Point, tol: f32) -> bool {
        (a.x - b.x).abs() <= tol && (a.y - b.y).abs() <= tol
    }

    #[test]
    fn basic_transforms() {
        let p = Point::new(2.0, 3.0);
        assert_eq!(Affine::IDENTITY.apply(p), p);
        assert_eq!(Affine::translate(1.0, -1.0).apply(p), Point::new(3.0, 2.0));
        assert_eq!(Affine::scale(2.0, -1.0).apply(p), Point::new(4.0, -3.0));
        assert_eq!(Affine::skew(1.0, 0.0).apply(p), Point::new(5.0, 3.0));
        assert_eq!(Affine::translate(5.0, 5.0).apply_vector(p), p);
    }

    #[test]
    fn rotation_is_clockwise_on_screen_and_exact_at_right_angles() {
        let right = Point::new(1.0, 0.0);
        assert_eq!(
            Affine::rotate_degrees(90.0).apply(right),
            Point::new(0.0, 1.0)
        );
        assert_eq!(
            Affine::rotate_degrees(-90.0).apply(right),
            Point::new(0.0, -1.0)
        );
        assert_eq!(
            Affine::rotate_degrees(180.0).apply(right),
            Point::new(-1.0, 0.0)
        );
        assert_eq!(
            Affine::rotate_degrees(450.0).apply(right),
            Point::new(0.0, 1.0)
        );
        assert_eq!(Affine::rotate_degrees(-720.0), Affine::IDENTITY);
        let r = Affine::rotate_degrees(45.0).apply(right);
        let h = core::f32::consts::FRAC_1_SQRT_2;
        assert!(close(r, Point::new(h, h), 1e-6));
        assert!(close(
            Affine::rotate(core::f32::consts::FRAC_PI_4).apply(right),
            r,
            1e-6
        ));
    }

    #[test]
    fn then_applies_in_order() {
        let p = Point::new(1.0, 0.0);
        let t = Affine::translate(10.0, 0.0);
        let s = Affine::scale(2.0, 2.0);
        // Translate then scale: (1 + 10) * 2.
        assert_eq!(t.then(s).apply(p), Point::new(22.0, 0.0));
        assert_eq!((s * t).apply(p), Point::new(22.0, 0.0));
        // Scale then translate: 1 * 2 + 10.
        assert_eq!(s.then(t).apply(p), Point::new(12.0, 0.0));
    }

    #[test]
    fn skew_axis_matches_lottie_web_composition() {
        // lottie-web: rotate(axis), then shear x by tan(-skew), then rotate(-axis), each a
        // separate matrix; the closed form must agree.
        for (sk, sa) in [
            (30.0f32, 0.0f32),
            (-20.0, 45.0),
            (45.0, 90.0),
            (10.0, -135.0),
            (60.0, 33.0),
        ] {
            let k = -sk.to_radians().tan();
            let composed = Affine::rotate(sa.to_radians())
                .then(Affine::skew(k, 0.0))
                .then(Affine::rotate(-sa.to_radians()));
            let closed = Affine::skew_axis(sk, sa);
            for p in [
                Point::new(1.0, 0.0),
                Point::new(0.0, 1.0),
                Point::new(3.0, -2.0),
            ] {
                assert!(
                    close(closed.apply(p), composed.apply(p), 1e-5),
                    "sk {sk} sa {sa}"
                );
            }
        }
        // Along the x axis, a positive skew moves points below the origin to the left.
        assert_eq!(
            Affine::skew_axis(45.0, 0.0).apply(Point::new(0.0, 1.0)).y,
            1.0
        );
        assert!(close(
            Affine::skew_axis(45.0, 0.0).apply(Point::new(0.0, 1.0)),
            Point::new(-1.0, 1.0),
            1e-6
        ));
        assert_eq!(Affine::skew_axis(0.0, 37.0), Affine::IDENTITY);
    }

    #[test]
    fn singular_transforms_have_no_inverse() {
        assert_eq!(Affine::scale(0.0, 1.0).invert(), None);
        assert_eq!(Affine::new(1.0, 2.0, 2.0, 4.0, 0.0, 0.0).invert(), None);
        assert_eq!(Affine::scale(f32::NAN, 1.0).invert(), None);
        assert_eq!(Affine::scale(1e-30, 1e-30).invert(), None);
    }

    fn coefficient() -> impl Strategy<Value = f32> {
        -100.0f32..100.0
    }

    proptest! {
        #[test]
        fn inverse_undoes_transform(
            a in coefficient(), b in coefficient(), c in coefficient(),
            d in coefficient(), e in coefficient(), f in coefficient(),
            x in -100.0f32..100.0, y in -100.0f32..100.0,
        ) {
            let m = Affine::new(a, b, c, d, e, f);
            // Keep away from ill-conditioned matrices, where f32 cannot round-trip: the
            // determinant must be large next to the size of the coefficients, not only above 1.
            let size = a.abs().max(b.abs()).max(c.abs()).max(d.abs());
            prop_assume!(m.determinant().abs() > 0.05 * size * size);
            let inv = m.invert().unwrap();
            let p = Point::new(x, y);
            let back = inv.apply(m.apply(p));
            prop_assert!(close(back, p, 1e-2), "{back:?} != {p:?}");
        }

        #[test]
        fn then_matches_applying_twice(
            a in coefficient(), b in coefficient(), c in coefficient(),
            d in coefficient(), e in coefficient(), f in coefficient(),
            deg in -360.0f32..360.0, tx in -50.0f32..50.0,
            x in -100.0f32..100.0, y in -100.0f32..100.0,
        ) {
            let m = Affine::new(a, b, c, d, e, f);
            let n = Affine::rotate_degrees(deg).then(Affine::translate(tx, 0.0));
            let p = Point::new(x, y);
            let once = m.then(n).apply(p);
            let twice = n.apply(m.apply(p));
            let tol = 1e-4 * (1.0 + once.x.abs().max(once.y.abs()));
            prop_assert!(close(once, twice, tol), "{once:?} != {twice:?}");
        }
    }
}
