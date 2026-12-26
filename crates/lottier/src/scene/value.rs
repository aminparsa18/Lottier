//! Property values at a frame: keyframe interpolation (planning.md D29).
//!
//! Read from lottie-web 5.13.0 (`PropertyFactory.js` `interpolateValue`, `ShapeProperty.js`
//! `interpolateShape`, `BezierEaser.js`, `bez.js` `buildBezierData`):
//! - Keyframe times are in the time of the composition that holds the layer, as the frame
//!   passed in is (lottie-web subtracts the layer's `st` from both sides of every comparison).
//! - Before the first keyframe a property has the first keyframe's value, from the last one on
//!   the last keyframe's value. Otherwise the segment is the one whose next keyframe is the
//!   first later than the frame, so a frame on a keyframe starts that keyframe's segment.
//! - A hold keyframe (`h`) keeps its value until the next keyframe.
//! - Easing is a CSS-style cubic bezier from the keyframe's `o` to its `i`; one curve per
//!   component when the handles are arrays, the first curve for components past their length.
//! - Values are mixed component by component: numbers, points, colours (straight values),
//!   gradient numbers, path vertices and tangents.
//! - Spatial tangents (`to`, `ti`) move a point along a cubic from the keyframe's value to the
//!   next, by arc length: the eased progress picks the distance along a 150-point polyline of
//!   the curve. Tangents lying on the straight line between the values (within lottie-web's
//!   ±0.001 determinant) are dropped and the point moves straight, as lottie-web does at load.

use lottier_format::Composition;
use lottier_format::model::{
    Bezier, Color, CubicEase, Easing, GradientStops, Property, Track, Vec2,
};
use lottier_geom::{BezierVertex, Path, Point};

use super::display::{self, DisplayList};
use crate::math;

/// A value that keyframes mix component by component.
pub(crate) trait Lerp: Copy + Default {
    /// Number of components (at most 4).
    const DIMS: usize;

    /// `a` moved towards `b` by `t[i]` in component `i`.
    fn lerp(a: Self, b: Self, t: &[f32; 4]) -> Self;

    /// The value along a spatial curve from keyframe `k` to `k + 1` at eased progress `t`, for
    /// the kinds that have one (points); `None` mixes straight.
    fn spatial(track: &Track<Self>, k: usize, t: f32) -> Option<Self> {
        let _ = (track, k, t);
        None
    }
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

impl Lerp for f32 {
    const DIMS: usize = 1;

    fn lerp(a: Self, b: Self, t: &[f32; 4]) -> Self {
        mix(a, b, t[0])
    }
}

impl Lerp for Vec2 {
    const DIMS: usize = 2;

    fn lerp(a: Self, b: Self, t: &[f32; 4]) -> Self {
        Vec2::new(mix(a.x, b.x, t[0]), mix(a.y, b.y, t[1]))
    }

    fn spatial(track: &Track<Self>, k: usize, t: f32) -> Option<Self> {
        let tangents = track.spatial.get(k)?;
        let (s, e) = (*track.values.get(k)?, *track.values.get(k + 1)?);
        let curve = SpatialCurve::new(s, e, tangents.out_tangent, tangents.in_tangent)?;
        Some(curve.at(t))
    }
}

impl Lerp for Color {
    const DIMS: usize = 4;

    fn lerp(a: Self, b: Self, t: &[f32; 4]) -> Self {
        Color::new(
            mix(a.r, b.r, t[0]),
            mix(a.g, b.g, t[1]),
            mix(a.b, b.b, t[2]),
            mix(a.a, b.a, t[3]),
        )
    }
}

/// Where a frame falls in a track.
#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    /// On one keyframe's value: before the first, from the last on, or in a hold segment.
    Key(usize),
    /// Between keyframes `k` and `k + 1`, `x` of the way in time (in `[0, 1)`), with `easing`.
    Between { k: usize, x: f32, easing: Easing },
}

/// Finds `frame` in `times` (sorted, at least one entry; the parser guarantees two).
fn locate(times: &[f32], easing: &[Easing], frame: f32) -> At {
    let Some(&first) = times.first() else {
        return At::Key(0);
    };
    // Not a number counts as before the first keyframe.
    if frame.is_nan() || frame < first {
        return At::Key(0);
    }
    // The first keyframe later than the frame; there is one before it, since `first <= frame`.
    let next = times.partition_point(|&t| t <= frame);
    if next >= times.len() {
        return At::Key(times.len() - 1);
    }
    let k = next - 1;
    let easing = easing.get(k).copied().unwrap_or(Easing::Linear);
    if easing == Easing::Hold {
        return At::Key(k);
    }
    let (Some(&t0), Some(&t1)) = (times.get(k), times.get(next)) else {
        return At::Key(k);
    };
    // `t0 <= frame < t1`, so the duration is positive.
    At::Between {
        k,
        x: (frame - t0) / (t1 - t0),
        easing,
    }
}

/// The eased progress of each of the first `dims` components at time fraction `x`.
fn progress(easing: Easing, axis: &[CubicEase], x: f32, dims: usize) -> [f32; 4] {
    match easing {
        Easing::Linear | Easing::Hold => [x; 4],
        Easing::Bezier(c) => [ease(&c, x); 4],
        Easing::PerAxis { start, len } => {
            let mut t = [x; 4];
            for (i, slot) in t.iter_mut().enumerate().take(dims) {
                *slot = axis_curve(axis, start, len, i).map_or(x, |c| ease(&c, x));
            }
            t
        }
    }
}

/// Component `i`'s curve of a per-axis easing; the first curve past the handles' length.
fn axis_curve(axis: &[CubicEase], start: u32, len: u32, i: usize) -> Option<CubicEase> {
    let i = if i < len as usize { i } else { 0 };
    axis.get((start as usize).checked_add(i)?).copied()
}

/// The single progress of a value mixed as a whole (paths): the first curve of a per-axis
/// easing.
fn progress1(easing: Easing, axis: &[CubicEase], x: f32) -> f32 {
    progress(easing, axis, x, 1)[0]
}

/// The value of `property` at `frame`.
pub(crate) fn sample<T: Lerp>(property: &Property<T>, frame: f32) -> T {
    match property {
        Property::Static(v) => *v,
        Property::Animated(track) => sample_track(track, frame),
    }
}

fn sample_track<T: Lerp>(track: &Track<T>, frame: f32) -> T {
    let value = |i: usize| track.values.get(i).copied().unwrap_or_default();
    match locate(&track.times, &track.easing, frame) {
        At::Key(i) => value(i),
        At::Between { k, x, easing } => {
            let t = progress(easing, &track.axis_easing, x, T::DIMS);
            if let Some(v) = T::spatial(track, k, t[0]) {
                return v;
            }
            T::lerp(value(k), value(k + 1), &t)
        }
    }
}

/// The times of a track's first and last keyframes; `None` for a static property.
pub(crate) fn key_times<T>(property: &Property<T>) -> Option<(f32, f32)> {
    let track = property.track()?;
    Some((*track.times.first()?, *track.times.last()?))
}

/// Appends the bezier path `property` has at `frame` to `out`.
///
/// lottie-web keeps the first keyframe's vertex count and closed flag for every frame
/// (`interpolateShape` writes into a path cloned from it). A vertex that one of the two
/// keyframes lacks is taken from the other, and the path ends at the first vertex neither has;
/// lottie-web would read past the array there.
pub(crate) fn sample_bezier(
    comp: &Composition,
    property: &Property<Bezier>,
    frame: f32,
    out: &mut Path,
) {
    with_bezier(comp, property, frame, |closed, vertices| {
        out.push_bezier(closed, vertices);
    });
}

/// [`sample_bezier`] as lottie-web writes a mask's path (`MaskElement.drawPath`): a closed path
/// ends with its closing segment back to the first vertex but is left open (no `Z`), which
/// only shows where the path is stroked (a mask's expansion: butt caps at the first vertex).
pub(crate) fn sample_mask_path(
    comp: &Composition,
    property: &Property<Bezier>,
    frame: f32,
    out: &mut Path,
) {
    with_bezier(comp, property, frame, |closed, vertices| {
        let first = vertices.next();
        let back = if closed { first } else { None };
        out.push_bezier(false, first.into_iter().chain(vertices).chain(back));
    });
}

/// Calls `push` with the closed flag and the vertices `property` has at `frame`.
fn with_bezier(
    comp: &Composition,
    property: &Property<Bezier>,
    frame: f32,
    push: impl FnOnce(bool, &mut dyn Iterator<Item = BezierVertex>),
) {
    let track = match property {
        Property::Static(b) => {
            let p = comp.bezier(b);
            push(p.closed, &mut vertices(p, p, 0.0));
            return;
        }
        Property::Animated(track) => track,
    };
    let Some(shape) = track.values.first() else {
        return;
    };
    let (closed, len) = (shape.closed, shape.len as usize);
    let (a, b, t) = match locate(&track.times, &track.easing, frame) {
        At::Key(i) => (i, i, 0.0),
        At::Between { k, x, easing } => (k, k + 1, progress1(easing, &track.axis_easing, x)),
    };
    let key = |i: usize| comp.bezier(&track.values.get(i).copied().unwrap_or_default());
    let (pa, pb) = (key(a), key(b));
    push(closed, &mut vertices(pa, pb, t).take(len));
}

/// The vertices of `a` mixed towards `b` by `t`, as long as either has one.
fn vertices<'a>(
    a: lottier_format::model::BezierPoints<'a>,
    b: lottier_format::model::BezierPoints<'a>,
    t: f32,
) -> impl Iterator<Item = BezierVertex> + 'a {
    let n = a.vertices.len().max(b.vertices.len());
    let at = move |list: &'a [Vec2], other: &'a [Vec2], j: usize| -> Option<(Vec2, Vec2)> {
        match (list.get(j), other.get(j)) {
            (Some(&x), Some(&y)) => Some((x, y)),
            (Some(&x), None) => Some((x, x)),
            (None, Some(&y)) => Some((y, y)),
            (None, None) => None,
        }
    };
    let lerp = move |(x, y): (Vec2, Vec2)| Point::new(mix(x.x, y.x, t), mix(x.y, y.y, t));
    (0..n).map_while(move |j| {
        Some(BezierVertex {
            point: lerp(at(a.vertices, b.vertices, j)?),
            in_tangent: lerp(at(a.in_tangents, b.in_tangents, j)?),
            out_tangent: lerp(at(a.out_tangents, b.out_tangents, j)?),
        })
    })
}

/// Copies the gradient stops `property` has at `frame` into `list`.
///
/// lottie-web mixes a gradient as one array of numbers (colour stops, then opacity stops),
/// component `i` eased by curve `i` of a per-axis easing. A number one keyframe lacks is taken
/// from the other.
pub(crate) fn sample_stops(
    comp: &Composition,
    property: &Property<GradientStops>,
    frame: f32,
    list: &mut DisplayList,
) -> display::GradientStops {
    let track = match property {
        Property::Static(g) => return copy_stops(comp, g, list),
        Property::Animated(track) => track,
    };
    let (k, x, easing) = match locate(&track.times, &track.easing, frame) {
        At::Key(i) => {
            let g = track.values.get(i).copied().unwrap_or_default();
            return copy_stops(comp, &g, list);
        }
        At::Between { k, x, easing } => (k, x, easing),
    };
    let key = |i: usize| {
        let g = track.values.get(i).copied().unwrap_or_default();
        comp.gradient_stops(&g)
    };
    let ((ca, oa), (cb, ob)) = (key(k), key(k + 1));
    // One solve for a single curve; a per-axis easing is solved per number.
    let single = match easing {
        Easing::PerAxis { .. } => None,
        _ => Some(progress1(easing, &track.axis_easing, x)),
    };
    let t = |i: usize| match (single, easing) {
        (Some(t), _) => t,
        (None, Easing::PerAxis { start, len }) => {
            axis_curve(&track.axis_easing, start, len, i).map_or(x, |c| ease(&c, x))
        }
        (None, _) => x,
    };
    let colors = push_mixed(list, ca, cb, 0, &t);
    let opacities = push_mixed(list, oa, ob, ca.len().max(cb.len()), &t);
    display::GradientStops { colors, opacities }
}

fn copy_stops(
    comp: &Composition,
    g: &GradientStops,
    list: &mut DisplayList,
) -> display::GradientStops {
    let (colors, opacities) = comp.gradient_stops(g);
    display::GradientStops {
        colors: list.push_stops(colors),
        opacities: list.push_stops(opacities),
    }
}

/// Pushes `a` mixed towards `b`, number `i` by `t(first + i)`.
fn push_mixed(
    list: &mut DisplayList,
    a: &[f32],
    b: &[f32],
    first: usize,
    t: &impl Fn(usize) -> f32,
) -> display::StopRange {
    let n = a.len().max(b.len());
    list.push_stops_with((0..n).map(|i| {
        let (x, y) = match (a.get(i), b.get(i)) {
            (Some(&x), Some(&y)) => (x, y),
            (Some(&x), None) => (x, x),
            (None, Some(&y)) => (y, y),
            (None, None) => (0.0, 0.0),
        };
        mix(x, y, t(first + i))
    }))
}

/// A CSS-style cubic-bezier easing at time fraction `x`.
///
/// As lottie-web's `BezierEaser` (gre/bezier-easing): a curve whose handles lie on the diagonal
/// is linear, and 0 and 1 map to themselves. Otherwise the curve's `t` for `x` is found and its
/// `y` returned. lottie-web finds `t` with four Newton steps from an 11-sample table, falling
/// back to ten bisections; this solves to 1e-9 instead (Newton steps kept inside a bisection
/// bracket), which agrees within lottie-web's own error. The handles' `x` are clamped to
/// `[0, 1]`, as CSS requires, so that `x(t)` is monotonic; After Effects writes them so.
pub(crate) fn ease(c: &CubicEase, x: f32) -> f32 {
    let (x1, y1, x2, y2) = (
        c.out_tangent.x,
        c.out_tangent.y,
        c.in_tangent.x,
        c.in_tangent.y,
    );
    if x1 == y1 && x2 == y2 {
        return x;
    }
    if x == 0.0 || x == 1.0 {
        return x;
    }
    let unit = |v: f32| {
        if v.is_nan() {
            0.0
        } else {
            f64::from(v.clamp(0.0, 1.0))
        }
    };
    let (x1, x2) = (unit(x1), unit(x2));
    let target = f64::from(x);
    let t = solve_t(x1, x2, target);
    let y = bezier1(t, f64::from(y1), f64::from(y2)) as f32;
    // A handle that is not finite gives up on easing rather than produce NaN.
    if y.is_finite() { y } else { x }
}

/// `B(t)` of a 1D cubic from 0 to 1 with inner control values `p1` and `p2`.
fn bezier1(t: f64, p1: f64, p2: f64) -> f64 {
    let a = 1.0 - 3.0 * p2 + 3.0 * p1;
    let b = 3.0 * p2 - 6.0 * p1;
    let c = 3.0 * p1;
    ((a * t + b) * t + c) * t
}

/// `B'(t)` of the same cubic.
fn slope1(t: f64, p1: f64, p2: f64) -> f64 {
    let a = 1.0 - 3.0 * p2 + 3.0 * p1;
    let b = 3.0 * p2 - 6.0 * p1;
    let c = 3.0 * p1;
    (3.0 * a * t + 2.0 * b) * t + c
}

/// The `t` in `[0, 1]` where the monotonic cubic `x(t)` (control values `x1`, `x2` in
/// `[0, 1]`) equals `target`.
fn solve_t(x1: f64, x2: f64, target: f64) -> f64 {
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    let mut t = target;
    for _ in 0..64 {
        let err = bezier1(t, x1, x2) - target;
        if math::abs64(err) < 1e-9 {
            break;
        }
        if err > 0.0 {
            hi = t;
        } else {
            lo = t;
        }
        let d = slope1(t, x1, x2);
        let newton = t - err / d;
        // Newton while it stays inside the bracket, bisection otherwise.
        t = if d != 0.0 && newton > lo && newton < hi {
            newton
        } else {
            0.5 * (lo + hi)
        };
    }
    t
}

/// Points on lottie-web's polyline of a spatial curve (`bez.buildBezierData`).
const CURVE_POINTS: usize = 150;

/// The cubic a point follows between two keyframes with spatial tangents.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SpatialCurve {
    p0: [f64; 2],
    p1: [f64; 2],
    p2: [f64; 2],
    p3: [f64; 2],
}

impl SpatialCurve {
    /// The curve from `s` to `e` leaving along `to` and arriving along `ti` (both relative to
    /// their end), or `None` when lottie-web moves the point straight: both tangents on the line
    /// through `s` and `e`, or no tangents and `s == e` (`KeyframedMultidimensionalProperty`).
    pub(crate) fn new(s: Vec2, e: Vec2, to: Vec2, ti: Vec2) -> Option<Self> {
        let d = |v: Vec2| [f64::from(v.x), f64::from(v.y)];
        let (s, e, to, ti) = (d(s), d(e), d(to), d(ti));
        let p1 = [s[0] + to[0], s[1] + to[1]];
        let p2 = [e[0] + ti[0], e[1] + ti[1]];
        let moves = s != e;
        if moves && on_line(s, e, p1) && on_line(s, e, p2) {
            return None;
        }
        if !moves && to == [0.0, 0.0] && ti == [0.0, 0.0] {
            return None;
        }
        Some(Self {
            p0: s,
            p1,
            p2,
            p3: e,
        })
    }

    fn point(&self, k: usize) -> [f64; 2] {
        let u = k as f64 / (CURVE_POINTS - 1) as f64;
        let v = 1.0 - u;
        let (a, b, c, d) = (v * v * v, 3.0 * v * v * u, 3.0 * v * u * u, u * u * u);
        let ([x0, y0], [x1, y1], [x2, y2], [x3, y3]) = (self.p0, self.p1, self.p2, self.p3);
        [
            a * x0 + b * x1 + c * x2 + d * x3,
            a * y0 + b * y1 + c * y2 + d * y3,
        ]
    }

    /// The point at eased progress `t`: `t` times the polyline's length along it.
    ///
    /// As lottie-web's walk, including its edges: progress 0 gives the start, and a distance
    /// the walk never reaches (past the end, before the start or not a number) gives the end.
    pub(crate) fn at(&self, t: f32) -> Vec2 {
        let dist = |a: [f64; 2], b: [f64; 2]| {
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            math::sqrt64(dx * dx + dy * dy)
        };
        let mut total = 0.0;
        let mut prev = self.point(0);
        for k in 1..CURVE_POINTS {
            let p = self.point(k);
            total += dist(prev, p);
            prev = p;
        }
        let t = f64::from(t);
        let target = total * t;
        let out = |p: [f64; 2]| Vec2::new(p[0] as f32, p[1] as f32);
        if target == 0.0 || t == 0.0 {
            return out(self.point(0));
        }
        let mut added = 0.0;
        let mut prev = self.point(0);
        for k in 1..CURVE_POINTS {
            let p = self.point(k);
            let part = dist(prev, p);
            if target >= added && target < added + part {
                let f = (target - added) / part;
                return out([
                    prev[0] + (p[0] - prev[0]) * f,
                    prev[1] + (p[1] - prev[1]) * f,
                ]);
            }
            added += part;
            prev = p;
        }
        out(self.point(CURVE_POINTS - 1))
    }
}

/// lottie-web's `pointOnLine2D`: whether `p` is on the line through `a` and `b`, by the
/// determinant (twice the triangle's signed area) within ±0.001.
fn on_line(a: [f64; 2], b: [f64; 2], p: [f64; 2]) -> bool {
    let det = a[0] * b[1] + a[1] * p[0] + b[0] * p[1] - p[0] * b[1] - p[1] * a[0] - b[0] * a[1];
    det > -0.001 && det < 0.001
}

#[cfg(test)]
mod tests;
