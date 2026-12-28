//! Linear and radial gradients (planning.md §3.5, M3 step R3, D18).
//!
//! Colour and opacity stops are two separate gradients, interpolated each on its own in straight
//! (unpremultiplied) values and multiplied, as lottie-web's SVG renderer draws them: opacity stops
//! at the colour stops' positions become `stop-opacity`, others a separate opacity mask, which
//! both come to `colour(t) × opacity(t)` (D18). The result is sampled into a [`ColorTable`] of
//! 256 premultiplied entries, rebuilt only when the stops change; painting looks each pixel's
//! position up in it. Outside [0, 1] the end colours extend (pad).

use lottier_geom::{Affine, Point};

use crate::math;

/// A colour stop: straight RGB in [0, 1] at `offset` in [0, 1].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ColorStop {
    /// Position along the gradient.
    pub offset: f32,
    /// Red, green, blue.
    pub color: [f32; 3],
}

/// An opacity stop: `opacity` in [0, 1] at `offset` in [0, 1].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OpacityStop {
    /// Position along the gradient.
    pub offset: f32,
    /// Opacity.
    pub opacity: f32,
}

/// Entries in a [`ColorTable`].
pub const TABLE_SIZE: usize = 256;

/// A gradient's colours sampled at 256 evenly spaced positions from 0 to 1, premultiplied.
/// Build it when the stops change and keep it: painting with it allocates nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorTable {
    entries: [[f32; 4]; TABLE_SIZE],
}

impl Default for ColorTable {
    fn default() -> Self {
        Self {
            entries: [[0.0; 4]; TABLE_SIZE],
        }
    }
}

impl ColorTable {
    /// The table for these stops; see [`ColorTable::set`].
    pub fn new(colors: &[ColorStop], opacities: &[OpacityStop]) -> Self {
        let mut t = Self::default();
        t.set(colors, opacities);
        t
    }

    /// Rebuilds the table from `colors` and `opacities`, each in order of offset.
    ///
    /// Offsets and values are clamped to [0, 1] (NaN counts as 0), and an offset below the one
    /// before it is raised to it, as SVG does, so two stops at the same offset make a hard step.
    /// Before the first stop and after the last, the end values extend. No colour stops makes
    /// the gradient transparent; no opacity stops makes it opaque.
    pub fn set(&mut self, colors: &[ColorStop], opacities: &[OpacityStop]) {
        for (i, entry) in self.entries.iter_mut().enumerate() {
            let t = i as f32 / (TABLE_SIZE - 1) as f32;
            *entry = match eval(colors, t, |s| s.offset, |s| s.color) {
                None => [0.0; 4],
                Some([r, g, b]) => {
                    let a = eval(opacities, t, |s| s.offset, |s| [s.opacity]).map_or(1.0, |[a]| a);
                    [r * a, g * a, b * a, a]
                }
            };
        }
    }

    /// The colour at position `t` (clamped), premultiplied, as stored.
    pub fn get(&self, t: f32) -> [f32; 4] {
        self.entries
            .get(table_index(t))
            .copied()
            .unwrap_or_default()
    }

    /// The table as 8-bit premultiplied entries with `opacity` multiplied in, each rounded
    /// once, red and blue swapped when `swap_rb`.
    pub(crate) fn quantize(&self, opacity: f32, swap_rb: bool) -> [[u8; 4]; TABLE_SIZE] {
        let o = unit(opacity);
        let q = |v: f32| (v * o * 255.0 + 0.5) as u8;
        let mut out = [[0_u8; 4]; TABLE_SIZE];
        for (dst, &[r, g, b, a]) in out.iter_mut().zip(&self.entries) {
            *dst = if swap_rb {
                [q(b), q(g), q(r), q(a)]
            } else {
                [q(r), q(g), q(b), q(a)]
            };
        }
        out
    }
}

/// The table entry for position `t`: rounded to the nearest, clamped, NaN as 0.
#[inline]
pub(crate) fn table_index(t: f32) -> usize {
    if t > 0.0 {
        // `as` saturates; t > 0 here, so NaN is excluded.
        ((t * (TABLE_SIZE - 1) as f32 + 0.5) as usize).min(TABLE_SIZE - 1)
    } else {
        0
    }
}

/// [`table_index`] without a branch: clamped as a float, then truncated (NaN, which `clamp`
/// keeps, `as` turns into 0), so a loop computing it for many pixels vectorizes. The same index
/// for every `t`; slower where the branch is well predicted (most pixels on one side of the
/// gradient), so only used where the vectorized work is heavy (radial: a square root a pixel).
#[inline]
pub(crate) fn table_index_branchless(t: f32) -> usize {
    let max = (TABLE_SIZE - 1) as f32;
    // Through `i32`, which SSE converts four at a time (a float to `usize` it converts one at
    // a time, which kept the position loop from vectorizing); the clamped value fits either
    // way and truncates the same, and NaN gives 0 both ways.
    (t * max + 0.5).clamp(0.0, max) as i32 as usize
}

/// `v` clamped to [0, 1], NaN as 0.
fn unit(v: f32) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) }
}

/// The value of a stop list at `t`, interpolated linearly between the stops around it; `None`
/// when there are no stops.
fn eval<S, const N: usize>(
    stops: &[S],
    t: f32,
    offset: impl Fn(&S) -> f32,
    value: impl Fn(&S) -> [f32; N],
) -> Option<[f32; N]> {
    let clean = |s: &S| value(s).map(unit);
    let (first, rest) = stops.split_first()?;
    let mut prev_offset = unit(offset(first));
    let mut prev = clean(first);
    if t < prev_offset {
        return Some(prev);
    }
    for s in rest {
        let o = unit(offset(s)).max(prev_offset);
        let v = clean(s);
        if t < o {
            // prev_offset <= t < o, so o > prev_offset.
            let u = (t - prev_offset) / (o - prev_offset);
            let mut out = prev;
            for (x, (a, b)) in out.iter_mut().zip(prev.iter().zip(v)) {
                *x = a + (b - a) * u;
            }
            return Some(out);
        }
        prev_offset = o;
        prev = v;
    }
    Some(prev)
}

/// A linear gradient: position 0 at `start`, 1 at `end`, constant across, both points mapped
/// by `transform` to the surface.
#[derive(Clone, Copy, Debug)]
pub struct LinearGradient<'a> {
    /// The colours.
    pub table: &'a ColorTable,
    /// Where position 0 is.
    pub start: Point,
    /// Where position 1 is.
    pub end: Point,
    /// From the gradient's space to the surface.
    pub transform: Affine,
}

/// A radial gradient: position 0 at `focal`, 1 on the circle of `radius` around `center`,
/// mapped by `transform` to the surface. A focal point on or outside the circle is moved
/// inside, to 99% of the radius (lottie-web never puts it further).
#[derive(Clone, Copy, Debug)]
pub struct RadialGradient<'a> {
    /// The colours.
    pub table: &'a ColorTable,
    /// The centre of the circle where position 1 is.
    pub center: Point,
    /// The circle's radius.
    pub radius: f32,
    /// Where position 0 is (the highlight); `center` for an ordinary radial gradient.
    pub focal: Point,
    /// From the gradient's space to the surface.
    pub transform: Affine,
}

impl RadialGradient<'_> {
    /// The focal point of a Lottie radial gradient from start `s` and end `e` (the circle is
    /// centred on `s` and passes through `e`), highlight length `h` in percent and highlight
    /// angle `a` in degrees, as lottie-web computes it: `h` clamped to ±99%, the angle added to
    /// the direction from `s` to `e`.
    pub fn lottie_focal(
        start: Point,
        end: Point,
        highlight_length: f32,
        highlight_angle: f32,
    ) -> Point {
        let d = end - start;
        let radius = d.length();
        let percent = if highlight_length.is_nan() {
            0.0
        } else {
            (highlight_length / 100.0).clamp(-0.99, 0.99)
        };
        let angle = math::atan2(d.y, d.x) + highlight_angle.to_radians();
        let (sin, cos) = math::sin_cos(angle);
        let dist = radius * percent;
        Point::new(start.x + cos * dist, start.y + sin * dist)
    }
}

/// How a gradient gives each surface pixel its table position.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Shader {
    /// The same position everywhere (a degenerate gradient: the last stop's colour).
    Constant(f32),
    /// `t = ax·x + ay·y + c` at pixel centre (x, y).
    Linear { ax: f32, ay: f32, c: f32 },
    /// Pixel centre mapped to gradient space by `inv`, then `t` from the focal point.
    Radial {
        inv: Affine,
        focal: Point,
        /// Focal point minus centre.
        f: Point,
        /// `|f|² − r²` (negative).
        c: f32,
        /// `1 / (r² − |f|²)`.
        k: f32,
    },
}

impl Shader {
    /// The shader for a linear gradient; `None` paints nothing (a singular or non-finite
    /// transform or points).
    pub(crate) fn linear(g: &LinearGradient<'_>) -> Option<Self> {
        if !(finite(g.start) && finite(g.end)) {
            return None;
        }
        let inv = g.transform.invert()?;
        let d = g.end - g.start;
        let len2 = d.length_squared();
        if !(len2 > 0.0 && len2.is_finite()) {
            return Some(Self::Constant(1.0));
        }
        let k = 1.0 / len2;
        let (dx, dy) = (d.x * k, d.y * k);
        let s = Self::Linear {
            ax: inv.a * dx + inv.b * dy,
            ay: inv.c * dx + inv.d * dy,
            c: (inv.e - g.start.x) * dx + (inv.f - g.start.y) * dy,
        };
        s.is_finite().then_some(s)
    }

    /// The shader for a radial gradient; `None` paints nothing.
    pub(crate) fn radial(g: &RadialGradient<'_>) -> Option<Self> {
        if !(finite(g.center) && finite(g.focal)) {
            return None;
        }
        let inv = g.transform.invert()?;
        let r = g.radius;
        if !(r > 0.0 && r.is_finite()) {
            return Some(Self::Constant(1.0));
        }
        let mut f = g.focal - g.center;
        let max = 0.99 * r;
        let len2 = f.length_squared();
        // NaN or infinity here (focal and centre finite but far apart) ends in a non-finite
        // shader, which paints nothing.
        if len2.is_nan() || len2 > max * max {
            let s = max / math::sqrt(len2);
            f = Point::new(f.x * s, f.y * s);
        }
        let r2 = r * r;
        let c = f.length_squared() - r2;
        let s = Self::Radial {
            inv,
            focal: g.center + f,
            f,
            c,
            k: -1.0 / c,
        };
        s.is_finite().then_some(s)
    }

    fn is_finite(&self) -> bool {
        match *self {
            Self::Constant(t) => t.is_finite(),
            Self::Linear { ax, ay, c } => ax.is_finite() && ay.is_finite() && c.is_finite(),
            Self::Radial {
                inv,
                focal,
                f,
                c,
                k,
            } => inv.is_finite() && finite(focal) && finite(f) && c.is_finite() && k.is_finite(),
        }
    }

    /// The table position at the centre of pixel (`x`, `y`). The painting loop
    /// (`composite::fill_table_row`) computes the same, with the shader's kind chosen per row.
    #[cfg(test)]
    pub(crate) fn t(&self, x: u32, y: u32) -> f32 {
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        match *self {
            Self::Constant(t) => t,
            Self::Linear { ax, ay, c } => ax * px + ay * py + c,
            Self::Radial {
                inv,
                focal,
                f,
                c,
                k,
            } => radial_t(inv, focal, f, c, k, px, py),
        }
    }
}

/// A radial gradient's position at surface point (`px`, `py`); the arguments are
/// [`Shader::Radial`]'s fields.
///
/// The ray from the focal point through the point meets the circle at focal + s·d, and
/// t = 1/s = (b + √(b² − a·c)) / (r² − |f|²), with d the point (in gradient space) minus the
/// focal point, a = d·d, b = f·d; c < 0, so the root is real.
#[inline(always)]
pub(crate) fn radial_t(
    inv: Affine,
    focal: Point,
    f: Point,
    c: f32,
    k: f32,
    px: f32,
    py: f32,
) -> f32 {
    let g = inv.apply(Point::new(px, py));
    let d = g - focal;
    let a = d.length_squared();
    let b = f.dot(d);
    (b + math::sqrt(b * b - a * c)) * k
}

fn finite(p: Point) -> bool {
    p.x.is_finite() && p.y.is_finite()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_index_branchless_equals_table_index() {
        let old = table_index;
        let table_index = table_index_branchless;
        let special = [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            0.0,
            -0.0,
            f32::MIN_POSITIVE,
            -f32::MIN_POSITIVE,
            1.0,
            f32::MAX,
            f32::MIN,
        ];
        for t in special {
            assert_eq!(table_index(t), old(t), "{t}");
        }
        // Every float from -2 to 2 in steps finer than an entry, and around each boundary.
        for i in -2_000_000..=2_000_000 {
            let t = i as f32 / 1_000_000.0;
            assert_eq!(table_index(t), old(t), "{t}");
        }
        for k in 0..TABLE_SIZE {
            let edge = (k as f32 + 0.5) / (TABLE_SIZE - 1) as f32;
            for t in [
                edge,
                f32::from_bits(edge.to_bits() - 1),
                f32::from_bits(edge.to_bits() + 1),
            ] {
                assert_eq!(table_index(t), old(t), "{t}");
            }
        }
    }

    fn cs(offset: f32, r: f32, g: f32, b: f32) -> ColorStop {
        ColorStop {
            offset,
            color: [r, g, b],
        }
    }

    fn os(offset: f32, opacity: f32) -> OpacityStop {
        OpacityStop { offset, opacity }
    }

    fn close(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
    }

    #[test]
    fn two_stops_interpolate_and_pad() {
        let t = ColorTable::new(&[cs(0.2, 1.0, 0.0, 0.0), cs(0.6, 0.0, 0.0, 1.0)], &[]);
        assert!(close(t.get(0.0), [1.0, 0.0, 0.0, 1.0]));
        assert!(close(t.get(-5.0), [1.0, 0.0, 0.0, 1.0]));
        assert!(close(t.get(1.0), [0.0, 0.0, 1.0, 1.0]));
        assert!(close(t.get(f32::NAN), [1.0, 0.0, 0.0, 1.0]));
        let mid = t.get(0.4); // entry 102 = t 0.4
        assert!(close(mid, [0.5, 0.0, 0.5, 1.0]), "{mid:?}");
    }

    #[test]
    fn opacity_stops_are_their_own_gradient() {
        // Colour from red to blue; opacity 1 -> 0 -> 1 at other positions.
        let t = ColorTable::new(
            &[cs(0.0, 1.0, 0.0, 0.0), cs(1.0, 0.0, 0.0, 1.0)],
            &[os(0.0, 1.0), os(0.5, 0.0), os(1.0, 1.0)],
        );
        let e = t.get(0.25); // index 64: t = 64/255
        let tt = 64.0 / 255.0;
        let a = 1.0 - tt / 0.5;
        assert!(close(e, [(1.0 - tt) * a, 0.0, tt * a, a]), "{e:?}");
        assert!(close(t.get(0.5), [0.0; 4]) || t.get(0.5)[3] < 0.005);
    }

    #[test]
    fn same_offsets_make_a_hard_step_and_unsorted_offsets_are_raised() {
        let t = ColorTable::new(
            &[
                cs(0.0, 0.0, 0.0, 0.0),
                cs(0.5, 0.0, 0.0, 0.0),
                cs(0.5, 1.0, 1.0, 1.0),
                cs(0.3, 0.0, 1.0, 0.0), // raised to 0.5: a second step at 0.5
            ],
            &[],
        );
        assert!(close(t.get(0.49), [0.0, 0.0, 0.0, 1.0]));
        assert!(close(t.get(0.51), [0.0, 1.0, 0.0, 1.0]));
    }

    #[test]
    fn no_stops_and_bad_values() {
        assert!(close(
            ColorTable::new(&[], &[os(0.0, 1.0)]).get(0.5),
            [0.0; 4]
        ));
        let t = ColorTable::new(&[cs(f32::NAN, 2.0, -1.0, f32::NAN)], &[os(0.5, 7.0)]);
        assert!(close(t.get(0.7), [1.0, 0.0, 0.0, 1.0]));
    }

    #[test]
    fn lottie_focal_follows_lottie_web() {
        let s = Point::new(10.0, 10.0);
        let e = Point::new(30.0, 10.0);
        let f = RadialGradient::lottie_focal(s, e, 50.0, 90.0);
        assert!(
            (f.x - 10.0).abs() < 1e-4 && (f.y - 20.0).abs() < 1e-4,
            "{f:?}"
        );
        let f = RadialGradient::lottie_focal(s, e, 250.0, 0.0);
        assert!(
            (f.x - 29.8).abs() < 1e-4 && (f.y - 10.0).abs() < 1e-4,
            "{f:?}"
        );
        let f = RadialGradient::lottie_focal(s, e, -100.0, 0.0);
        assert!((f.x - (10.0 - 19.8)).abs() < 1e-4, "{f:?}");
        assert_eq!(RadialGradient::lottie_focal(s, e, f32::NAN, 0.0), s);
    }

    #[test]
    fn radial_t_is_distance_ratio_from_a_centred_focal_point() {
        let table = ColorTable::default();
        let g = RadialGradient {
            table: &table,
            center: Point::new(10.5, 10.5),
            radius: 8.0,
            focal: Point::new(10.5, 10.5),
            transform: Affine::IDENTITY,
        };
        let s = Shader::radial(&g).unwrap();
        assert!((s.t(10, 10) - 0.0).abs() < 1e-6);
        assert!((s.t(14, 10) - 0.5).abs() < 1e-6);
        assert!((s.t(10, 2) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn degenerate_gradients() {
        let table = ColorTable::default();
        let p = Point::new(3.0, 3.0);
        let lin = |start, end, transform| LinearGradient {
            table: &table,
            start,
            end,
            transform,
        };
        assert!(matches!(
            Shader::linear(&lin(p, p, Affine::IDENTITY)),
            Some(Shader::Constant(_))
        ));
        assert!(Shader::linear(&lin(p, Point::new(5.0, 3.0), Affine::scale(0.0, 1.0))).is_none());
        assert!(Shader::linear(&lin(Point::new(f32::NAN, 0.0), p, Affine::IDENTITY)).is_none());
        let rad = |radius, focal| RadialGradient {
            table: &table,
            center: p,
            radius,
            focal,
            transform: Affine::IDENTITY,
        };
        assert!(matches!(
            Shader::radial(&rad(0.0, p)),
            Some(Shader::Constant(_))
        ));
        assert!(matches!(
            Shader::radial(&rad(f32::NAN, p)),
            Some(Shader::Constant(_))
        ));
        assert!(Shader::radial(&rad(4.0, Point::new(f32::INFINITY, 0.0))).is_none());
        // Finite points whose difference overflows: no shader, no panic.
        let far = RadialGradient {
            table: &table,
            center: Point::new(-3e38, 0.0),
            radius: 4.0,
            focal: Point::new(3e38, 0.0),
            transform: Affine::IDENTITY,
        };
        assert!(Shader::radial(&far).is_none());
        // A focal point outside the circle is pulled inside: t stays finite everywhere.
        let s = Shader::radial(&rad(4.0, Point::new(30.0, 3.0))).unwrap();
        for x in 0..10 {
            assert!(s.t(x, 3).is_finite());
        }
    }
}
