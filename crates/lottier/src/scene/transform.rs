//! Lottie transforms (`ks` on layers, `tr` in shape groups) as matrices and opacities.
//!
//! Read from lottie-web's `TransformProperty.js` (`applyToMatrix`/`processKeys`) and
//! `transformation-matrix.js`. lottie-web multiplies row vectors (`p' = p·M`), so each call
//! appends a step applied after the previous ones; the order, written as [`Affine::then`]:
//!
//! 1. translate by minus the anchor (`a`);
//! 2. scale by `s / 100`;
//! 3. skew: `skewFromAxis(-sk, sa)` ([`Affine::skew_axis`]);
//! 4. rotate by `r` degrees, clockwise on screen (`rotate(-r)` in lottie-web's convention);
//! 5. translate by the position (`p`, or `px`/`py` when split).
//!
//! On 3D layers only the 2D part is used: the rotation is `rz` (the model stores it as
//! `rotation`), and `rx`, `ry` and `or` are ignored (planning.md §1, non-goals). Opacity is
//! `o / 100`, clamped to [0, 1] as SVG clamps the `opacity` attribute.
//!
//! Auto-orient (`ao`) turns a layer along its position's motion path; with M4's single value
//! the position does not move, and lottie-web does not turn a layer whose position has no
//! keyframes, so it waits for M5.

use lottier_format::model::{Position, Transform, Vec2};
use lottier_geom::Affine;

use super::value::sample;

/// The matrix of `t` at `frame`: points in the transformed item's space to its parent's.
pub(crate) fn matrix(t: &Transform, frame: f32) -> Affine {
    let anchor = sample(&t.anchor, frame);
    let scale = sample(&t.scale, frame);
    let skew = sample(&t.skew, frame);
    let skew_axis = sample(&t.skew_axis, frame);
    let rotation = sample(&t.rotation, frame);
    let position = position(&t.position, frame);
    Affine::translate(-anchor.x, -anchor.y)
        .then(Affine::scale(scale.x / 100.0, scale.y / 100.0))
        .then(Affine::skew_axis(skew, skew_axis))
        .then(Affine::rotate_degrees(rotation))
        .then(Affine::translate(position.x, position.y))
}

/// The opacity of `t` at `frame`, in [0, 1]. Not a number counts as 0.
pub(crate) fn opacity(t: &Transform, frame: f32) -> f32 {
    let o = sample(&t.opacity, frame) / 100.0;
    // `f32::clamp` keeps NaN; a NaN opacity draws nothing.
    if o.is_nan() { 0.0 } else { o.clamp(0.0, 1.0) }
}

fn position(p: &Position, frame: f32) -> Vec2 {
    match p {
        Position::Combined(v) => sample(v, frame),
        Position::Split { x, y } => Vec2::new(sample(x, frame), sample(y, frame)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lottier_format::model::Property;
    use lottier_geom::Point;

    fn close(a: Point, b: Point) -> bool {
        (a.x - b.x).abs() <= 1e-4 && (a.y - b.y).abs() <= 1e-4
    }

    fn xy(x: f32, y: f32) -> Property<Vec2> {
        Property::Static(Vec2::new(x, y))
    }

    const POINTS: [Point; 4] = [
        Point::new(0.0, 0.0),
        Point::new(1.0, 0.0),
        Point::new(0.0, 1.0),
        Point::new(13.0, -7.5),
    ];

    /// Checks `matrix(t)` against a formula written out per point.
    fn check(t: &Transform, expected: impl Fn(Point) -> Point) {
        let m = matrix(t, 0.0);
        for p in POINTS {
            let (got, want) = (m.apply(p), expected(p));
            assert!(close(got, want), "{p:?}: got {got:?}, want {want:?}");
        }
    }

    #[test]
    fn default_is_identity() {
        assert_eq!(matrix(&Transform::default(), 0.0), Affine::IDENTITY);
        assert_eq!(opacity(&Transform::default(), 0.0), 1.0);
    }

    #[test]
    fn each_property_alone() {
        let mut t = Transform::default();
        t.anchor = xy(10.0, 20.0);
        check(&t, |p| Point::new(p.x - 10.0, p.y - 20.0));

        let mut t = Transform::default();
        t.position = Position::Combined(xy(100.0, 50.0));
        check(&t, |p| Point::new(p.x + 100.0, p.y + 50.0));

        let mut t = Transform::default();
        t.position = Position::Split {
            x: Property::Static(-4.0),
            y: Property::Static(9.0),
        };
        check(&t, |p| Point::new(p.x - 4.0, p.y + 9.0));

        let mut t = Transform::default();
        t.scale = xy(200.0, -50.0);
        check(&t, |p| Point::new(p.x * 2.0, p.y * -0.5));

        // Clockwise on screen: +x turns towards +y.
        let mut t = Transform::default();
        t.rotation = Property::Static(90.0);
        check(&t, |p| Point::new(-p.y, p.x));
        t.rotation = Property::Static(30.0);
        let (s, c) = 30f32.to_radians().sin_cos();
        check(&t, |p| Point::new(c * p.x - s * p.y, s * p.x + c * p.y));

        // Skew along the x axis: x' = x - y·tan(sk).
        let mut t = Transform::default();
        t.skew = Property::Static(30.0);
        let k = 30f32.to_radians().tan();
        check(&t, |p| Point::new(p.x - k * p.y, p.y));
        // Along a 90° axis the shear runs vertically: y' = y + x·tan(sk).
        t.skew_axis = Property::Static(90.0);
        check(&t, |p| Point::new(p.x, p.y + k * p.x));
    }

    #[test]
    fn combined_in_lottie_web_order() {
        let mut t = Transform::default();
        t.anchor = xy(10.0, 20.0);
        t.scale = xy(200.0, 50.0);
        t.skew = Property::Static(20.0);
        t.skew_axis = Property::Static(0.0);
        t.rotation = Property::Static(90.0);
        t.position = Position::Combined(xy(100.0, 50.0));
        let k = 20f32.to_radians().tan();
        check(&t, |p| {
            // Anchor, scale, skew, rotate 90° clockwise, then position.
            let (x, y) = ((p.x - 10.0) * 2.0, (p.y - 20.0) * 0.5);
            let (x, y) = (x - k * y, y);
            let (x, y) = (-y, x);
            Point::new(x + 100.0, y + 50.0)
        });
    }

    #[test]
    fn opacity_is_clamped() {
        let mut t = Transform::default();
        for (o, want) in [
            (50.0, 0.5),
            (150.0, 1.0),
            (-10.0, 0.0),
            (f32::NAN, 0.0),
            (f32::INFINITY, 1.0),
        ] {
            t.opacity = Property::Static(o);
            assert_eq!(opacity(&t, 0.0), want, "{o}");
        }
    }
}
