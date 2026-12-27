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
//! Auto-orient (`ao`, layers only: `TransformElement.initTransform`) adds the direction the
//! position moves in to the rotation, after `r` and before the position (`processKeys`). The
//! direction is from the position 0.01 frames earlier to the position now; at or before the
//! first keyframe from the first keyframe to 0.01 frames later, at or after the last from 0.05
//! frames before it (0.01 for a split position) to the last. A position without keyframes (or
//! a split one with a static axis) does not turn the layer.

use lottier_format::model::{Position, Transform, Vec2};
use lottier_geom::Affine;

use super::value::{key_times, sample};
use crate::math;

/// The matrix of `t` at `frame`: points in the transformed item's space to its parent's.
pub(crate) fn matrix(t: &Transform, frame: f32) -> Affine {
    oriented_matrix(t, false, frame)
}

/// The matrix of a layer's transform `t` at `frame`, turned along its motion path when
/// `auto_orient` is set.
pub(crate) fn oriented_matrix(t: &Transform, auto_orient: bool, frame: f32) -> Affine {
    let anchor = sample(&t.anchor, frame);
    let scale = sample(&t.scale, frame);
    let skew = sample(&t.skew, frame);
    let skew_axis = sample(&t.skew_axis, frame);
    let mut rotation = sample(&t.rotation, frame);
    if auto_orient {
        rotation += orientation(&t.position, frame);
    }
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

/// The direction the position moves in at `frame`, in degrees clockwise from the x axis; 0
/// when it has no keyframes.
fn orientation(p: &Position, frame: f32) -> f32 {
    let (now, before) = match p {
        Position::Combined(v) => {
            let Some((first, last)) = key_times(v) else {
                return 0.0;
            };
            let (a, b) = if frame <= first {
                (first + 0.01, first)
            } else if frame >= last {
                (last, last - 0.05)
            } else {
                (frame, frame - 0.01)
            };
            (sample(v, a), sample(v, b))
        }
        Position::Split { x, y } => {
            let (Some((x0, xl)), Some((y0, yl))) = (key_times(x), key_times(y)) else {
                return 0.0;
            };
            // lottie-web picks the case from x's keyframes and takes each axis's own times.
            if frame <= x0 {
                (
                    Vec2::new(sample(x, x0 + 0.01), sample(y, y0 + 0.01)),
                    Vec2::new(sample(x, x0), sample(y, y0)),
                )
            } else if frame >= xl {
                (
                    Vec2::new(sample(x, xl), sample(y, yl)),
                    Vec2::new(sample(x, xl - 0.01), sample(y, yl - 0.01)),
                )
            } else {
                (
                    Vec2::new(sample(x, frame), sample(y, frame)),
                    Vec2::new(sample(x, frame - 0.01), sample(y, frame - 0.01)),
                )
            }
        }
    };
    let angle = math::atan2(now.y - before.y, now.x - before.x);
    angle.to_degrees()
}

pub(crate) fn position(p: &Position, frame: f32) -> Vec2 {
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

    fn moving(values: &[(f32, f32)], times: &[f32]) -> Property<Vec2> {
        use lottier_format::model::{Easing, Track};
        Property::Animated(alloc::boxed::Box::new(Track {
            times: times.to_vec(),
            values: values.iter().map(|&(x, y)| Vec2::new(x, y)).collect(),
            easing: alloc::vec![Easing::Linear; times.len()],
            axis_easing: alloc::vec![],
            spatial: alloc::vec![],
        }))
    }

    /// The angle, in degrees, that the linear part of `oriented_matrix` turns +x to.
    fn turned(t: &Transform, frame: f32) -> f32 {
        let m = oriented_matrix(t, true, frame);
        let (o, x) = (m.apply(Point::new(0.0, 0.0)), m.apply(Point::new(1.0, 0.0)));
        (x.y - o.y).atan2(x.x - o.x).to_degrees()
    }

    #[test]
    fn auto_orient_follows_the_motion() {
        // Down (+y), then left: 90°, then 180°.
        let mut t = Transform::default();
        t.position = Position::Combined(moving(
            &[(0.0, 0.0), (0.0, 100.0), (-50.0, 100.0)],
            &[0.0, 10.0, 20.0],
        ));
        for (f, want) in [(-3.0, 90.0), (0.0, 90.0), (5.0, 90.0), (15.0, 180.0)] {
            let got = turned(&t, f);
            assert!((got - want).abs() < 1e-3, "frame {f}: {got}");
        }
        // At and after the last keyframe: from 0.05 before it, still moving left.
        assert!((turned(&t, 20.0).abs() - 180.0).abs() < 1e-3);
        assert!((turned(&t, 40.0).abs() - 180.0).abs() < 1e-3);
        // On top of `r`: 30° more.
        t.rotation = Property::Static(30.0);
        assert!((turned(&t, 5.0) - 120.0).abs() < 1e-3);
        // Without auto-orient, or with a static position, nothing turns.
        assert!(close(
            matrix(&t, 5.0).apply(Point::new(1.0, 0.0)) - matrix(&t, 5.0).apply(Point::ZERO),
            {
                let (s, c) = 30f32.to_radians().sin_cos();
                Point::new(c, s)
            }
        ));
        let mut still = Transform::default();
        still.position = Position::Combined(xy(5.0, 5.0));
        assert!(turned(&still, 5.0).abs() < 1e-6);
        // Split: x moves right, y down at the same speed: 45°.
        let mut split = Transform::default();
        split.position = Position::Split {
            x: animated(&[0.0, 10.0], &[0.0, 10.0]),
            y: animated(&[0.0, 10.0], &[0.0, 10.0]),
        };
        assert!((turned(&split, 5.0) - 45.0).abs() < 1e-3);
        // A split position with one static axis does not turn the layer.
        split.position = Position::Split {
            x: animated(&[0.0, 10.0], &[0.0, 10.0]),
            y: Property::Static(3.0),
        };
        assert!(turned(&split, 5.0).abs() < 1e-6);
    }

    fn animated(values: &[f32], times: &[f32]) -> Property<f32> {
        use lottier_format::model::{Easing, Track};
        Property::Animated(alloc::boxed::Box::new(Track {
            times: times.to_vec(),
            values: values.to_vec(),
            easing: alloc::vec![Easing::Linear; times.len()],
            axis_easing: alloc::vec![],
            spatial: alloc::vec![],
        }))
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
