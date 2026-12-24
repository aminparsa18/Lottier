//! Properties: static values and keyframe tracks, in every layout real files use.
//!
//! A property is `{"a": 0|1, "k": ...}`. Like lottie-web, the parser decides between static
//! and animated from the shape of `k`, not from `a`: a number, a string, an object or an array
//! of numbers is a static value; an array of objects is a keyframe list. Keyframes may use the
//! old layout (`s` and `e` on each keyframe, the last keyframe holding only `t`) or the new one
//! (`s` on every keyframe); a keyframe without `s` inherits the previous `e`, or else the
//! previous value. Bezier keyframe values are stored once in the shared point buffer and
//! inheriting one copies only its range.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use core::marker::PhantomData;

use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

use super::prim::{Numbers, color_from, finite, hex_color};
use super::{Ctx, FromMap, Parse, Seed, fields, skip, value};
use crate::model::{
    Bezier, Color, CubicEase, DataRange, Easing, GradientStops, Position, Property,
    SpatialTangents, Track, Vec2, Vector,
};
use crate::options::Limit;
use crate::report::{Feature, WarningKind};

/// A type a property can hold.
pub(crate) trait PropValue: Sized + Clone {
    /// Whether values are bezier objects (`{"v": [...], "i": [...], "o": [...], "c": bool}`).
    const IS_BEZIER: bool = false;
    /// The value of a missing or empty property.
    fn fallback() -> Self;
    /// From a number (`"k": 5`).
    fn from_number(cx: &mut Ctx, v: f32) -> Option<Self>;
    /// From an array whose first element `first` has been read.
    fn from_number_seq<'de, A: SeqAccess<'de>>(
        cx: &mut Ctx,
        first: f32,
        seq: &mut A,
    ) -> Result<Self, A::Error>;
    /// From an object.
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, map: A) -> Result<Self, A::Error> {
        drop(map);
        Err(cx.invalid("expected a number or an array of numbers, found an object"))
    }
    /// From a string.
    fn from_str(_cx: &mut Ctx, _s: &str) -> Option<Self> {
        None
    }
    /// From a bezier stored while reading a keyframe list (only for `Bezier`).
    fn from_bezier(_b: Bezier) -> Option<Self> {
        None
    }
}

/// Values made of a few numbers.
pub(crate) trait NumericValue: Sized + Clone {
    fn fallback() -> Self;
    fn from_numbers(cx: &mut Ctx, n: &[f32]) -> Self;
}

impl NumericValue for f32 {
    fn fallback() -> Self {
        0.0
    }
    fn from_numbers(cx: &mut Ctx, n: &[f32]) -> Self {
        n.first().copied().unwrap_or_else(|| {
            cx.warn(WarningKind::EmptyValue);
            0.0
        })
    }
}

impl NumericValue for Vec2 {
    fn fallback() -> Self {
        Vec2::default()
    }
    fn from_numbers(cx: &mut Ctx, n: &[f32]) -> Self {
        match *n {
            [] => {
                cx.warn(WarningKind::EmptyValue);
                Vec2::default()
            }
            [x] => {
                cx.warn(WarningKind::ShortValue);
                Vec2::new(x, x)
            }
            [x, y, ..] => Vec2::new(x, y),
        }
    }
}

impl NumericValue for Color {
    fn fallback() -> Self {
        Color::BLACK
    }
    fn from_numbers(cx: &mut Ctx, n: &[f32]) -> Self {
        color_from(cx, n)
    }
}

impl NumericValue for Vector {
    fn fallback() -> Self {
        Vector::default()
    }
    fn from_numbers(_cx: &mut Ctx, n: &[f32]) -> Self {
        Vector::from_slice(n)
    }
}

macro_rules! numeric_prop_value {
    ($($t:ty),*) => {$(
        impl PropValue for $t {
            fn fallback() -> Self {
                <$t as NumericValue>::fallback()
            }
            fn from_number(cx: &mut Ctx, v: f32) -> Option<Self> {
                Some(<$t as NumericValue>::from_numbers(cx, &[v]))
            }
            fn from_number_seq<'de, A: SeqAccess<'de>>(
                cx: &mut Ctx,
                first: f32,
                seq: &mut A,
            ) -> Result<Self, A::Error> {
                let mut n = Numbers::one(first);
                n.read_rest(cx, seq)?;
                Ok(<$t as NumericValue>::from_numbers(cx, n.as_slice()))
            }
        }
    )*};
}
numeric_prop_value!(f32, Vec2);

/// Generic values (effect parameters, keys whose meaning depends on the shape type) are read
/// leniently: a `#rrggbb` string becomes a colour, and an object is skipped with a warning.
impl PropValue for Vector {
    fn fallback() -> Self {
        Vector::default()
    }
    fn from_number(_cx: &mut Ctx, v: f32) -> Option<Self> {
        Some(Vector::from_slice(&[v]))
    }
    fn from_number_seq<'de, A: SeqAccess<'de>>(
        cx: &mut Ctx,
        first: f32,
        seq: &mut A,
    ) -> Result<Self, A::Error> {
        let mut n = Numbers::one(first);
        n.read_rest(cx, seq)?;
        Ok(Vector::from_slice(n.as_slice()))
    }
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        cx.warn(WarningKind::IgnoredValue);
        Ok(Vector::default())
    }
    fn from_str(cx: &mut Ctx, s: &str) -> Option<Self> {
        let c = hex_color(s).unwrap_or_else(|| {
            cx.warn(WarningKind::BadColor);
            Color::BLACK
        });
        Some(Vector::from_slice(&[c.r, c.g, c.b, c.a]))
    }
}

impl PropValue for Color {
    fn fallback() -> Self {
        Color::BLACK
    }
    fn from_number(cx: &mut Ctx, v: f32) -> Option<Self> {
        Some(color_from(cx, &[v]))
    }
    fn from_number_seq<'de, A: SeqAccess<'de>>(
        cx: &mut Ctx,
        first: f32,
        seq: &mut A,
    ) -> Result<Self, A::Error> {
        let mut n = Numbers::one(first);
        n.read_rest(cx, seq)?;
        Ok(color_from(cx, n.as_slice()))
    }
    /// The spec allows colours as `#rrggbb` strings.
    fn from_str(cx: &mut Ctx, s: &str) -> Option<Self> {
        Some(hex_color(s).unwrap_or_else(|| {
            cx.warn(WarningKind::BadColor);
            Color::BLACK
        }))
    }
}

/// Raw gradient numbers, split into colour and opacity stops once `g.p` is known.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct GradientRaw(pub DataRange);

impl PropValue for GradientRaw {
    fn fallback() -> Self {
        Self::default()
    }
    fn from_number(cx: &mut Ctx, v: f32) -> Option<Self> {
        let start = cx.gradient_data.len();
        cx.gradient_data.push(v);
        Some(Self(range(start, 1)))
    }
    fn from_number_seq<'de, A: SeqAccess<'de>>(
        cx: &mut Ctx,
        first: f32,
        seq: &mut A,
    ) -> Result<Self, A::Error> {
        let start = cx.gradient_data.len();
        let max = cx.opts.max_gradient_stops.saturating_mul(4);
        cx.gradient_data.push(first);
        let mut i = 1;
        loop {
            cx.push_index(i);
            let next = seq.next_element_seed(Seed::<f32>::new(cx))?;
            cx.pop();
            let Some(v) = next else { break };
            if i >= max {
                return Err(cx.limit(Limit::GradientStops));
            }
            cx.gradient_data.push(v);
            i += 1;
        }
        Ok(Self(range(start, i)))
    }
}

fn range(start: usize, len: usize) -> DataRange {
    DataRange {
        start: u32::try_from(start).unwrap_or(u32::MAX),
        len: u32::try_from(len).unwrap_or(u32::MAX),
    }
}

impl PropValue for Bezier {
    const IS_BEZIER: bool = true;
    fn fallback() -> Self {
        Bezier::default()
    }
    fn from_number(_cx: &mut Ctx, _v: f32) -> Option<Self> {
        None
    }
    fn from_number_seq<'de, A: SeqAccess<'de>>(
        cx: &mut Ctx,
        _first: f32,
        _seq: &mut A,
    ) -> Result<Self, A::Error> {
        Err(cx.invalid("expected a bezier path object, found numbers"))
    }
    fn from_bezier(b: Bezier) -> Option<Self> {
        Some(b)
    }
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut parts = core::mem::take(&mut cx.scratch);
        let [pv, pi, po] = &mut parts;
        for p in [&mut *pv, &mut *pi, &mut *po] {
            p.clear();
        }
        let mut closed = false;
        fields(cx, &mut map, |cx, map, key| match key {
            "v" => map.next_value_seed(PointsSeed(cx, pv)),
            "i" => map.next_value_seed(PointsSeed(cx, pi)),
            "o" => map.next_value_seed(PointsSeed(cx, po)),
            "c" => {
                closed = value(cx, map)?;
                Ok(())
            }
            _ => skip(map),
        })?;
        let [v, i, o] = &parts;
        let b = store_bezier(cx, closed, v, i, o);
        cx.scratch = parts;
        b
    }
}

/// Appends a bezier to the shared point buffer: vertices, then in-tangents, then out-tangents,
/// with missing tangents filled with zeros.
pub(crate) fn store_bezier<E: de::Error>(
    cx: &mut Ctx,
    closed: bool,
    v: &[Vec2],
    i: &[Vec2],
    o: &[Vec2],
) -> Result<Bezier, E> {
    let n = v.len();
    cx.count(Limit::PathPoints, n)?;
    if i.len() < n || o.len() < n {
        cx.warn(WarningKind::ShortTangents);
    }
    let start = cx.points.len();
    cx.points.reserve(n.saturating_mul(3));
    cx.points.extend_from_slice(v);
    for tangents in [i, o] {
        let have = tangents.len().min(n);
        cx.points
            .extend_from_slice(tangents.get(..have).unwrap_or(&[]));
        cx.points
            .extend(core::iter::repeat_n(Vec2::default(), n - have));
    }
    Ok(Bezier {
        closed,
        start: u32::try_from(start).unwrap_or(u32::MAX),
        len: u32::try_from(n).unwrap_or(u32::MAX),
    })
}

/// Reads `[[x, y], ...]` into a buffer, bounded by the remaining path point budget.
struct PointsSeed<'a, 'b>(&'a mut Ctx, &'b mut Vec<Vec2>);

impl<'de> DeserializeSeed<'de> for PointsSeed<'_, '_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for PointsSeed<'_, '_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an array of points")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let PointsSeed(cx, out) = self;
        out.clear();
        let mut i = 0;
        loop {
            cx.push_index(i);
            let next = seq.next_element_seed(Seed::<Option<Numbers>>::new(cx))?;
            cx.pop();
            let Some(p) = next else { return Ok(()) };
            if out.len() >= cx.points_left() {
                return Err(cx.limit(Limit::PathPoints));
            }
            let p = p.unwrap_or_default();
            if p.len < 2 {
                cx.warn(WarningKind::ShortValue);
            }
            out.push(Vec2::new(p.get(0), p.get(1)));
            i += 1;
        }
    }
    fn visit_unit<E: de::Error>(self) -> Result<(), E> {
        self.1.clear();
        Ok(())
    }
}

/// An easing handle: `{"x": n | [n...], "y": n | [n...]}`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct EaseHandle {
    pub x: Numbers,
    pub y: Numbers,
}

impl FromMap for EaseHandle {
    const EXPECTING: &'static str = "an easing handle";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut h = Self::default();
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "x" => h.x = value(cx, map)?,
                "y" => h.y = value(cx, map)?,
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(h)
    }
}
super::parse_map!(EaseHandle);

impl EaseHandle {
    fn dims(&self) -> usize {
        self.x.len.max(self.y.len)
    }

    /// Component `k`, or the first one if this handle has fewer components.
    fn point(&self, k: usize) -> Vec2 {
        let pick = |n: &Numbers| if k < n.len { n.get(k) } else { n.get(0) };
        Vec2::new(pick(&self.x), pick(&self.y))
    }
}

fn easing(out: &EaseHandle, inn: &EaseHandle, axis: &mut Vec<CubicEase>) -> Easing {
    let dims = out.dims().max(inn.dims());
    let curve = |k| CubicEase {
        out_tangent: out.point(k),
        in_tangent: inn.point(k),
    };
    let first = curve(0);
    if dims <= 1 || (1..dims).all(|k| curve(k) == first) {
        return Easing::Bezier(first);
    }
    let start = u32::try_from(axis.len()).unwrap_or(u32::MAX);
    axis.extend((0..dims).map(curve));
    Easing::PerAxis {
        start,
        len: dims as u32,
    }
}

/// One keyframe as written in the file.
pub(crate) struct RawKeyframe<T> {
    pub t: Option<f32>,
    pub s: Option<T>,
    pub e: Option<T>,
    pub hold: bool,
    pub o: Option<EaseHandle>,
    pub i: Option<EaseHandle>,
    pub to: Option<Vec2>,
    pub ti: Option<Vec2>,
}

impl<T> Default for RawKeyframe<T> {
    fn default() -> Self {
        Self {
            t: None,
            s: None,
            e: None,
            hold: false,
            o: None,
            i: None,
            to: None,
            ti: None,
        }
    }
}

/// A keyframe, or (for bezier properties) a static bezier wrapped in an array.
enum KeyframeOrValue<T> {
    Keyframe(RawKeyframe<T>),
    Value(T),
}

/// An `i` / `o` value: an easing handle in a keyframe, a tangent array in a bezier.
enum HandleOrPoints {
    Handle(EaseHandle),
    Points(Vec<Vec2>),
}

struct HandleOrPointsSeed<'a>(&'a mut Ctx);

impl<'de> DeserializeSeed<'de> for HandleOrPointsSeed<'_> {
    type Value = HandleOrPoints;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<HandleOrPoints, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for HandleOrPointsSeed<'_> {
    type Value = HandleOrPoints;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an easing handle or an array of points")
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<HandleOrPoints, A::Error> {
        EaseHandle::from_map(self.0, map).map(HandleOrPoints::Handle)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<HandleOrPoints, A::Error> {
        let mut points = Vec::new();
        PointsSeed(self.0, &mut points).visit_seq(seq)?;
        Ok(HandleOrPoints::Points(points))
    }
}

/// Closed flag, vertices, in-tangents and out-tangents of a bezier being read.
type BezierParts = (bool, Vec<Vec2>, Vec<Vec2>, Vec<Vec2>);

struct KeyframeVisitor<'a, T>(&'a mut Ctx, PhantomData<fn() -> T>);

impl<'de, T: PropValue> DeserializeSeed<'de> for KeyframeVisitor<'_, T> {
    type Value = KeyframeOrValue<T>;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_map(self)
    }
}

impl<'de, T: PropValue> Visitor<'de> for KeyframeVisitor<'_, T> {
    type Value = KeyframeOrValue<T>;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a keyframe")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let cx = self.0;
        let mut kf = RawKeyframe::<T>::default();
        // Bezier parts, for a static bezier written as `[{"v": ..., "i": ..., "o": ...}]`.
        let mut bez: Option<BezierParts> = None;
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "t" => kf.t = value::<Option<f32>, _>(cx, map)?,
                "s" => kf.s = map.next_value_seed(ValueSeed::<T>::new(cx))?,
                "e" => kf.e = map.next_value_seed(ValueSeed::<T>::new(cx))?,
                "h" => kf.hold = value(cx, map)?,
                "to" => kf.to = value::<Option<Numbers>, _>(cx, map)?.map(|n| vec2(&n)),
                "ti" => kf.ti = value::<Option<Numbers>, _>(cx, map)?.map(|n| vec2(&n)),
                "i" | "o" if T::IS_BEZIER => match map.next_value_seed(HandleOrPointsSeed(cx))? {
                    HandleOrPoints::Handle(h) => {
                        if key == "i" {
                            kf.i = Some(h);
                        } else {
                            kf.o = Some(h);
                        }
                    }
                    HandleOrPoints::Points(p) => {
                        let b = bez.get_or_insert_with(Default::default);
                        if key == "i" {
                            b.2 = p;
                        } else {
                            b.3 = p;
                        }
                    }
                },
                "i" => kf.i = value(cx, map)?,
                "o" => kf.o = value(cx, map)?,
                "v" if T::IS_BEZIER => {
                    let b = bez.get_or_insert_with(Default::default);
                    map.next_value_seed(PointsSeed(cx, &mut b.1))?;
                }
                "c" if T::IS_BEZIER => {
                    let closed: bool = value(cx, map)?;
                    bez.get_or_insert_with(Default::default).0 = closed;
                }
                _ => skip(map)?,
            }
            Ok(())
        })?;
        if let Some((closed, v, i, o)) = bez
            && (!v.is_empty() || kf.s.is_none())
        {
            let b = store_bezier(cx, closed, &v, &i, &o)?;
            if let Some(value) = T::from_bezier(b) {
                return Ok(KeyframeOrValue::Value(value));
            }
        }
        Ok(KeyframeOrValue::Keyframe(kf))
    }
}

fn vec2(n: &Numbers) -> Vec2 {
    Vec2::new(n.get(0), n.get(1))
}

/// A value inside a keyframe (`s`, `e`): number, string, array or object, by `T`.
struct ValueSeed<'a, T>(&'a mut Ctx, PhantomData<fn() -> T>);

impl<'a, T> ValueSeed<'a, T> {
    fn new(cx: &'a mut Ctx) -> Self {
        Self(cx, PhantomData)
    }
}

impl<'de, T: PropValue> DeserializeSeed<'de> for ValueSeed<'_, T> {
    type Value = Option<T>;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Option<T>, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de, T: PropValue> Visitor<'de> for ValueSeed<'_, T> {
    type Value = Option<T>;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a property value")
    }
    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Option<T>, E> {
        let v = finite(self.0, v)?;
        number_value(self.0, v).map(Some)
    }
    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Option<T>, E> {
        number_value(self.0, v as f32).map(Some)
    }
    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Option<T>, E> {
        number_value(self.0, v as f32).map(Some)
    }
    fn visit_str<E: de::Error>(self, v: &str) -> Result<Option<T>, E> {
        str_value(self.0, v).map(Some)
    }
    fn visit_unit<E: de::Error>(self) -> Result<Option<T>, E> {
        Ok(None)
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Option<T>, A::Error> {
        T::from_map(self.0, map).map(Some)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Option<T>, A::Error> {
        let cx = self.0;
        cx.push_index(0);
        let first = seq.next_element_seed(FirstSeed::<T>::new(cx, false))?;
        cx.pop();
        let value = match first {
            None => {
                cx.warn(WarningKind::EmptyValue);
                return Ok(None);
            }
            Some(First::Number(n)) => return T::from_number_seq(cx, n, &mut seq).map(Some),
            Some(First::Value(v)) => v,
            Some(First::Keyframe(_)) => return Err(cx.invalid("unexpected keyframe")),
        };
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(Some(value))
    }
}

pub(crate) fn number_value<T: PropValue, E: de::Error>(cx: &mut Ctx, v: f32) -> Result<T, E> {
    T::from_number(cx, v).ok_or_else(|| cx.invalid("unexpected number"))
}

pub(crate) fn str_value<T: PropValue, E: de::Error>(cx: &mut Ctx, v: &str) -> Result<T, E> {
    T::from_str(cx, v).ok_or_else(|| cx.invalid("unexpected string"))
}

/// The first element of an array: decides between a static value and a keyframe list.
enum First<T> {
    Number(f32),
    Value(T),
    Keyframe(RawKeyframe<T>),
}

struct FirstSeed<'a, T> {
    cx: &'a mut Ctx,
    /// Objects are keyframes (inside `k`) rather than values (inside `s`).
    keyframes: bool,
    _t: PhantomData<fn() -> T>,
}

impl<'a, T> FirstSeed<'a, T> {
    fn new(cx: &'a mut Ctx, keyframes: bool) -> Self {
        Self {
            cx,
            keyframes,
            _t: PhantomData,
        }
    }
}

impl<'de, T: PropValue> DeserializeSeed<'de> for FirstSeed<'_, T> {
    type Value = First<T>;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<First<T>, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de, T: PropValue> Visitor<'de> for FirstSeed<'_, T> {
    type Value = First<T>;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a number or an object")
    }
    fn visit_f64<E: de::Error>(self, v: f64) -> Result<First<T>, E> {
        finite(self.cx, v).map(First::Number)
    }
    fn visit_i64<E: de::Error>(self, v: i64) -> Result<First<T>, E> {
        Ok(First::Number(v as f32))
    }
    fn visit_u64<E: de::Error>(self, v: u64) -> Result<First<T>, E> {
        Ok(First::Number(v as f32))
    }
    fn visit_str<E: de::Error>(self, v: &str) -> Result<First<T>, E> {
        str_value(self.cx, v).map(First::Value)
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<First<T>, A::Error> {
        if self.keyframes {
            Ok(
                match KeyframeVisitor::<T>(self.cx, PhantomData).visit_map(map)? {
                    KeyframeOrValue::Keyframe(k) => First::Keyframe(k),
                    KeyframeOrValue::Value(v) => First::Value(v),
                },
            )
        } else {
            T::from_map(self.cx, map).map(First::Value)
        }
    }
}

/// Builds a [`Track`] from keyframes as they are read.
pub(crate) struct TrackBuilder<T> {
    track: Track<T>,
    prev_end: Option<T>,
    /// Keyframes at the start that had no value yet.
    leading_missing: usize,
    has_spatial: bool,
}

impl<T: PropValue> TrackBuilder<T> {
    pub fn new() -> Self {
        Self {
            track: Track {
                times: Vec::new(),
                values: Vec::new(),
                easing: Vec::new(),
                axis_easing: Vec::new(),
                spatial: Vec::new(),
            },
            prev_end: None,
            leading_missing: 0,
            has_spatial: false,
        }
    }

    pub fn push<E: de::Error>(&mut self, cx: &mut Ctx, kf: RawKeyframe<T>) -> Result<(), E> {
        cx.count(Limit::Keyframes, 1)?;
        let t = &mut self.track;
        let time = match kf.t {
            Some(time) => time,
            None => {
                cx.warn(WarningKind::MissingKeyframeValue);
                t.times.last().copied().unwrap_or(0.0)
            }
        };
        let value =
            kf.s.or_else(|| self.prev_end.take())
                .or_else(|| t.values.last().cloned());
        let value = match value {
            Some(v) => {
                if self.leading_missing > 0 && self.leading_missing == t.values.len() {
                    // The first value found also stands for the keyframes before it.
                    for slot in &mut t.values {
                        *slot = v.clone();
                    }
                }
                v
            }
            None => {
                cx.warn(WarningKind::MissingKeyframeValue);
                self.leading_missing += 1;
                T::fallback()
            }
        };
        self.prev_end = kf.e;
        let ease = if kf.hold {
            Easing::Hold
        } else if let (Some(o), Some(i)) = (&kf.o, &kf.i) {
            easing(o, i, &mut t.axis_easing)
        } else {
            Easing::Linear
        };
        if kf.to.is_some() || kf.ti.is_some() {
            if !self.has_spatial {
                self.has_spatial = true;
                t.spatial.resize(t.times.len(), SpatialTangents::default());
            }
            t.spatial.push(SpatialTangents {
                out_tangent: kf.to.unwrap_or_default(),
                in_tangent: kf.ti.unwrap_or_default(),
            });
        } else if self.has_spatial {
            t.spatial.push(SpatialTangents::default());
        }
        t.times.push(time);
        t.values.push(value);
        t.easing.push(ease);
        Ok(())
    }

    pub fn finish(self, cx: &mut Ctx) -> Property<T> {
        let mut t = self.track;
        match t.times.len() {
            0 => {
                cx.warn(WarningKind::EmptyValue);
                return Property::Static(T::fallback());
            }
            1 => {
                if let Some(v) = t.values.pop() {
                    return Property::Static(v);
                }
            }
            _ => {}
        }
        if t.times.windows(2).any(|w| matches!(w, [a, b] if b < a)) {
            cx.warn(WarningKind::UnsortedKeyframes);
            sort_track(&mut t);
        }
        Property::Animated(Box::new(t))
    }
}

/// Sorts keyframes by time, keeping the file order of equal times.
fn sort_track<T: Clone>(t: &mut Track<T>) {
    let mut order: Vec<usize> = (0..t.times.len()).collect();
    order.sort_by(|&a, &b| {
        let ta = t.times.get(a).copied().unwrap_or(0.0);
        let tb = t.times.get(b).copied().unwrap_or(0.0);
        ta.total_cmp(&tb)
    });
    fn permute<U: Clone>(v: &mut Vec<U>, order: &[usize]) {
        if v.len() == order.len() {
            let sorted: Vec<U> = order.iter().filter_map(|&i| v.get(i).cloned()).collect();
            *v = sorted;
        }
    }
    permute(&mut t.times, &order);
    permute(&mut t.values, &order);
    permute(&mut t.easing, &order);
    permute(&mut t.spatial, &order);
}

/// Reads `k`: a static value or a keyframe list.
struct KSeed<'a, T>(&'a mut Ctx, PhantomData<fn() -> T>);

impl<'de, T: PropValue> DeserializeSeed<'de> for KSeed<'_, T> {
    type Value = Property<T>;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Property<T>, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de, T: PropValue> Visitor<'de> for KSeed<'_, T> {
    type Value = Property<T>;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a property value or a list of keyframes")
    }
    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Property<T>, E> {
        let v = finite(self.0, v)?;
        number_value(self.0, v).map(Property::Static)
    }
    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Property<T>, E> {
        number_value(self.0, v as f32).map(Property::Static)
    }
    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Property<T>, E> {
        number_value(self.0, v as f32).map(Property::Static)
    }
    fn visit_str<E: de::Error>(self, v: &str) -> Result<Property<T>, E> {
        str_value(self.0, v).map(Property::Static)
    }
    fn visit_unit<E: de::Error>(self) -> Result<Property<T>, E> {
        self.0.warn(WarningKind::EmptyValue);
        Ok(Property::Static(T::fallback()))
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Property<T>, A::Error> {
        T::from_map(self.0, map).map(Property::Static)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Property<T>, A::Error> {
        let cx = self.0;
        cx.push_index(0);
        let first = seq.next_element_seed(FirstSeed::<T>::new(cx, true))?;
        cx.pop();
        match first {
            None => {
                cx.warn(WarningKind::EmptyValue);
                Ok(Property::Static(T::fallback()))
            }
            Some(First::Number(n)) => T::from_number_seq(cx, n, &mut seq).map(Property::Static),
            Some(First::Value(v)) => {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Property::Static(v))
            }
            Some(First::Keyframe(kf)) => {
                let mut b = TrackBuilder::new();
                b.push(cx, kf)?;
                let mut i = 1;
                loop {
                    cx.push_index(i);
                    let next = seq.next_element_seed(KeyframeElem::<T>(cx, PhantomData))?;
                    cx.pop();
                    match next {
                        None => break,
                        Some(Some(kf)) => b.push(cx, kf)?,
                        Some(None) => {}
                    }
                    i += 1;
                }
                Ok(b.finish(cx))
            }
        }
    }
}

/// A later element of a keyframe list. Non-object elements are an error.
struct KeyframeElem<'a, T>(&'a mut Ctx, PhantomData<fn() -> T>);

impl<'de, T: PropValue> DeserializeSeed<'de> for KeyframeElem<'_, T> {
    type Value = Option<RawKeyframe<T>>;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        match KeyframeVisitor::<T>(self.0, PhantomData).deserialize(d)? {
            KeyframeOrValue::Keyframe(k) => Ok(Some(k)),
            KeyframeOrValue::Value(_) => Ok(None),
        }
    }
}

/// Reads the keys every property shares: `x` (expression) and `sid` (slot).
fn common_key<'de, A: MapAccess<'de>>(
    cx: &mut Ctx,
    map: &mut A,
    key: &str,
) -> Result<(), A::Error> {
    match key {
        "x" => {
            if let Some(ExprText(true)) = value::<Option<ExprText>, _>(cx, map)? {
                cx.feature(Feature::Expressions);
                cx.report.expression_count = cx.report.expression_count.saturating_add(1);
            }
            Ok(())
        }
        "sid" => {
            if let Some(sid) = value::<Option<String>, _>(cx, map)? {
                cx.feature(Feature::Slots);
                let mut path = cx.path_string();
                if let Some(cut) = path.rfind('.') {
                    path.truncate(cut);
                }
                cx.slot_refs.push(crate::model::SlotRef { sid, path });
            }
            Ok(())
        }
        _ => skip(map),
    }
}

/// An expression string (`x`). `true` when non-empty.
struct ExprText(bool);

impl Parse for ExprText {
    fn parse<'de, D: Deserializer<'de>>(_cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ExprText;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an expression")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<ExprText, E> {
                Ok(ExprText(!v.trim().is_empty()))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<ExprText, E> {
                Ok(ExprText(false))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<ExprText, E> {
                Ok(ExprText(false))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<ExprText, E> {
                Ok(ExprText(false))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<ExprText, E> {
                Ok(ExprText(false))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<ExprText, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(ExprText(false))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<ExprText, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(ExprText(false))
            }
        }
        d.deserialize_any(V)
    }
}

/// A property object, or a bare value standing for a static property.
impl<T: PropValue> Parse for Property<T> {
    fn parse<'de, D: Deserializer<'de>>(cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        d.deserialize_any(PropertyVisitor::<T>(cx, PhantomData))
    }
}

struct PropertyVisitor<'a, T>(&'a mut Ctx, PhantomData<fn() -> T>);

impl<'de, T: PropValue> Visitor<'de> for PropertyVisitor<'_, T> {
    type Value = Property<T>;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a property")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Property<T>, A::Error> {
        let cx = self.0;
        let mut k = None;
        let mut slotted = false;
        fields(cx, &mut map, |cx, map, key| match key {
            "k" => {
                k = Some(map.next_value_seed(KSeed::<T>(cx, PhantomData))?);
                Ok(())
            }
            "sid" => {
                slotted = true;
                common_key(cx, map, key)
            }
            _ => common_key(cx, map, key),
        })?;
        Ok(k.unwrap_or_else(|| {
            if !slotted {
                cx.warn(WarningKind::EmptyValue);
            }
            Property::Static(T::fallback())
        }))
    }
    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Property<T>, E> {
        KSeed::<T>(self.0, PhantomData).visit_f64(v)
    }
    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Property<T>, E> {
        KSeed::<T>(self.0, PhantomData).visit_i64(v)
    }
    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Property<T>, E> {
        KSeed::<T>(self.0, PhantomData).visit_u64(v)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Property<T>, A::Error> {
        KSeed::<T>(self.0, PhantomData).visit_seq(seq)
    }
    fn visit_str<E: de::Error>(self, v: &str) -> Result<Property<T>, E> {
        KSeed::<T>(self.0, PhantomData).visit_str(v)
    }
    fn visit_unit<E: de::Error>(self) -> Result<Property<T>, E> {
        KSeed::<T>(self.0, PhantomData).visit_unit()
    }
}

/// Converts a generic numeric property to a specific value type.
pub(crate) fn convert<T: NumericValue>(cx: &mut Ctx, p: Property<Vector>) -> Property<T> {
    p.map(|v| T::from_numbers(cx, v.as_slice()))
}

/// A position: `{"k": ...}` or split into `{"s": true, "x": {...}, "y": {...}}`.
impl Parse for Position {
    fn parse<'de, D: Deserializer<'de>>(cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        struct V<'a>(&'a mut Ctx);
        impl<'de> Visitor<'de> for V<'_> {
            type Value = Position;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a position property")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Position, A::Error> {
                let cx = self.0;
                let mut k: Option<Property<Vec2>> = None;
                let mut split = false;
                let (mut x, mut y) = (None, None);
                fields(cx, &mut map, |cx, map, key| match key {
                    "k" => {
                        k = Some(map.next_value_seed(KSeed::<Vec2>(cx, PhantomData))?);
                        Ok(())
                    }
                    "s" => {
                        split = value(cx, map)?;
                        Ok(())
                    }
                    // `x` is the X property of a split position, or an expression string.
                    "x" => match map.next_value_seed(SplitOrExpr(cx))? {
                        Some(p) => {
                            x = Some(p);
                            Ok(())
                        }
                        None => Ok(()),
                    },
                    "y" => {
                        y = Some(value::<Property<f32>, _>(cx, map)?);
                        Ok(())
                    }
                    "z" => {
                        cx.feature(Feature::ThreeD);
                        skip(map)
                    }
                    _ => common_key(cx, map, key),
                })?;
                if split || (k.is_none() && (x.is_some() || y.is_some())) {
                    cx.feature(Feature::SplitPosition);
                    return Ok(Position::Split {
                        x: x.unwrap_or_default(),
                        y: y.unwrap_or_default(),
                    });
                }
                let k = k.unwrap_or_default();
                if k.track().is_some_and(|t| !t.spatial.is_empty()) {
                    cx.feature(Feature::SpatialTangents);
                }
                Ok(Position::Combined(k))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Position, A::Error> {
                KSeed::<Vec2>(self.0, PhantomData)
                    .visit_seq(seq)
                    .map(Position::Combined)
            }
        }
        d.deserialize_any(V(cx))
    }
}

/// The `x` key of a position: a property (split X) or an expression string.
struct SplitOrExpr<'a>(&'a mut Ctx);

impl<'de> DeserializeSeed<'de> for SplitOrExpr<'_> {
    type Value = Option<Property<f32>>;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for SplitOrExpr<'_> {
    type Value = Option<Property<f32>>;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a property or an expression")
    }
    fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
        if !v.trim().is_empty() {
            self.0.feature(Feature::Expressions);
            self.0.report.expression_count = self.0.report.expression_count.saturating_add(1);
        }
        Ok(None)
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
        PropertyVisitor::<f32>(self.0, PhantomData)
            .visit_map(map)
            .map(Some)
    }
    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(None)
    }
}

/// `g` of a gradient: the colour stop count and the stop numbers.
pub(crate) struct GradientData {
    pub count: i64,
    pub stops: Property<GradientRaw>,
}

impl FromMap for GradientData {
    const EXPECTING: &'static str = "gradient data";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut count = -1;
        let mut stops = None;
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "p" => count = value(cx, map)?,
                "k" => stops = Some(value(cx, map)?),
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(Self {
            count,
            stops: stops.unwrap_or_default(),
        })
    }
}
super::parse_map!(GradientData);

impl GradientData {
    /// Splits the numbers into colour stops (the first `4 * count`) and opacity stops (the
    /// rest, in pairs). A count of -1 (old exporters) means all numbers are colour stops.
    pub fn split(self, cx: &mut Ctx) -> (u32, Property<GradientStops>) {
        let count = self.count;
        let mut bad = false;
        let stops = self.stops.map(|GradientRaw(r)| {
            let len = r.len as usize;
            let colors = if count < 0 {
                len / 4
            } else if (count as u64).saturating_mul(4) > len as u64 {
                bad = true;
                len / 4
            } else {
                count as usize
            };
            let color_len = colors * 4;
            let rest = len - color_len;
            let opacity_len = if rest.is_multiple_of(2) {
                rest
            } else {
                bad = true;
                0
            };
            GradientStops {
                colors: DataRange {
                    start: r.start,
                    len: color_len as u32,
                },
                opacities: DataRange {
                    start: r.start.saturating_add(color_len as u32),
                    len: opacity_len as u32,
                },
            }
        });
        if bad {
            cx.warn(WarningKind::BadGradient);
        }
        (u32::try_from(count.max(0)).unwrap_or(u32::MAX), stops)
    }
}
