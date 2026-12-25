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
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use super::prim::{
    Numbers, bool_value, color_from, f32_value, hex_color, number_f32, numbers, opt_f32,
    opt_numbers,
};
use super::reader::{Kind, Num, Reader, Result};
use super::{Ctx, Read, expect_object, fields, read, skip_rest};
use crate::model::{
    Bezier, Color, CubicEase, DataRange, Easing, GradientStops, Position, Property, SlotRef,
    SpatialTangents, Track, Vec2, Vector,
};
use crate::options::Limit;
use crate::report::{Feature, WarningKind};

/// A type a property can hold.
pub(crate) trait PropValue: Sized + Clone {
    /// Whether values are bezier objects (`{"v": [...], "i": [...], "o": [...], "c": bool}`).
    const IS_BEZIER: bool = false;
    /// Whether [`PropValue::from_plain`] gives a value.
    const IS_PLAIN: bool = false;
    /// The value of a missing or empty property.
    fn fallback() -> Self;
    /// From a number (`"k": 5`).
    fn from_number(cx: &mut Ctx, v: f32) -> Option<Self>;
    /// From the one to four numbers of a [`Reader::plain_property`]; `None` if this type is not
    /// made of a few numbers. Must do what `from_number` and `read_seq` do.
    fn from_plain(_cx: &mut Ctx, _n: &[f32]) -> Option<Self> {
        None
    }
    /// From an array whose first element `first` has been read (the reader is inside it).
    fn read_seq(cx: &mut Ctx, r: &mut Reader<'_>, first: f32) -> Result<Self>;
    /// From an object (the reader is at it).
    fn read_map(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        let _ = r;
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

/// The rest of an array of numbers, as a [`NumericValue`].
fn numeric_seq<T: NumericValue>(cx: &mut Ctx, r: &mut Reader<'_>, first: f32) -> Result<T> {
    let mut n = Numbers::one(first);
    n.read_rest(cx, r, false)?;
    Ok(T::from_numbers(cx, n.as_slice()))
}

macro_rules! numeric_prop_value {
    ($($t:ty),*) => {$(
        impl PropValue for $t {
            const IS_PLAIN: bool = true;
            fn from_plain(cx: &mut Ctx, n: &[f32]) -> Option<Self> {
                Some(<$t as NumericValue>::from_numbers(cx, n))
            }
            fn fallback() -> Self {
                <$t as NumericValue>::fallback()
            }
            fn from_number(cx: &mut Ctx, v: f32) -> Option<Self> {
                Some(<$t as NumericValue>::from_numbers(cx, &[v]))
            }
            fn read_seq(cx: &mut Ctx, r: &mut Reader<'_>, first: f32) -> Result<Self> {
                numeric_seq(cx, r, first)
            }
        }
    )*};
}
numeric_prop_value!(f32, Vec2);

/// Generic values (effect parameters, keys whose meaning depends on the shape type) are read
/// leniently: a `#rrggbb` string becomes a colour, and an object is skipped with a warning.
impl PropValue for Vector {
    const IS_PLAIN: bool = true;
    fn from_plain(cx: &mut Ctx, n: &[f32]) -> Option<Self> {
        Some(<Vector as NumericValue>::from_numbers(cx, n))
    }
    fn fallback() -> Self {
        Vector::default()
    }
    fn from_number(_cx: &mut Ctx, v: f32) -> Option<Self> {
        Some(Vector::from_slice(&[v]))
    }
    fn read_seq(cx: &mut Ctx, r: &mut Reader<'_>, first: f32) -> Result<Self> {
        let mut n = Numbers::one(first);
        n.read_rest(cx, r, false)?;
        Ok(Vector::from_slice(n.as_slice()))
    }
    fn read_map(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        r.skip()?;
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
    const IS_PLAIN: bool = true;
    fn from_plain(cx: &mut Ctx, n: &[f32]) -> Option<Self> {
        Some(<Color as NumericValue>::from_numbers(cx, n))
    }
    fn fallback() -> Self {
        Color::BLACK
    }
    fn from_number(cx: &mut Ctx, v: f32) -> Option<Self> {
        Some(color_from(cx, &[v]))
    }
    fn read_seq(cx: &mut Ctx, r: &mut Reader<'_>, first: f32) -> Result<Self> {
        numeric_seq(cx, r, first)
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
    fn read_seq(cx: &mut Ctx, r: &mut Reader<'_>, first: f32) -> Result<Self> {
        let start = cx.gradient_data.len();
        let max = cx.opts.max_gradient_stops.saturating_mul(4);
        cx.gradient_data.push(first);
        let mut i = 1;
        let mut at_first = false;
        loop {
            if !r.next_element(&mut at_first)? {
                break;
            }
            cx.push_index(i);
            let start = r.value_start();
            // Fast path, as in `Numbers::read_rest`: a plain number needs no path step.
            let v = if matches!(r.peek(), Some(b'-' | b'0'..=b'9')) {
                at!(cx, start, number_f32(cx, r))
            } else {
                at!(cx, start, f32_value(cx, r))
            };
            cx.pop();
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
    fn read_seq(cx: &mut Ctx, _r: &mut Reader<'_>, _first: f32) -> Result<Self> {
        Err(cx.invalid("expected a bezier path object, found numbers"))
    }
    fn from_bezier(b: Bezier) -> Option<Self> {
        Some(b)
    }
    fn read_map(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        let mut parts = core::mem::take(&mut cx.scratch);
        let [pv, pi, po] = &mut parts;
        for p in [&mut *pv, &mut *pi, &mut *po] {
            p.clear();
        }
        let mut closed = false;
        fields(cx, r, |cx, r, key| match key {
            "v" => points(cx, r, pv),
            "i" => points(cx, r, pi),
            "o" => points(cx, r, po),
            "c" => {
                closed = bool_value(r)?;
                Ok(())
            }
            _ => r.skip(),
        })?;
        let [v, i, o] = &parts;
        let b = store_bezier(cx, closed, v, i, o);
        cx.scratch = parts;
        b
    }
}

/// Appends a bezier to the shared point buffer: vertices, then in-tangents, then out-tangents,
/// with missing tangents filled with zeros.
pub(crate) fn store_bezier(
    cx: &mut Ctx,
    closed: bool,
    v: &[Vec2],
    i: &[Vec2],
    o: &[Vec2],
) -> Result<Bezier> {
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

/// `[[x, y], ...]` into `out`, bounded by the remaining path point budget; `null` empties it.
fn points(cx: &mut Ctx, r: &mut Reader<'_>, out: &mut Vec<Vec2>) -> Result<()> {
    out.clear();
    match r.kind()? {
        Kind::Null => return r.null(),
        Kind::Array => {}
        _ => return Err(r.wrong_type("expected an array of points")),
    }
    r.begin_array()?;
    let max = cx.points_left();
    let mut first = true;
    loop {
        // Fast path: a run of plain `[x, y]`. What it leaves is read one element at a time: the
        // end, an unusual or malformed point, or one too many or too large (so the error names it).
        r.plain_points(&mut first, max, out);
        if !r.next_element(&mut first)? {
            return Ok(());
        }
        cx.push_index(out.len());
        let start = r.value_start();
        let p = at!(cx, start, opt_numbers(cx, r));
        cx.pop();
        if out.len() >= max {
            return Err(cx.limit(Limit::PathPoints));
        }
        let p = p.unwrap_or_default();
        if p.len < 2 {
            cx.warn(WarningKind::ShortValue);
        }
        out.push(Vec2::new(p.get(0), p.get(1)));
    }
}

/// An easing handle: `{"x": n | [n...], "y": n | [n...]}`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct EaseHandle {
    pub x: Numbers,
    pub y: Numbers,
}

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

fn ease_handle(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<EaseHandle> {
    if r.kind()? != Kind::Object {
        return Err(r.wrong_type("expected an easing handle"));
    }
    if let Some((x, y)) = r.plain_handle() {
        return Ok(EaseHandle { x, y });
    }
    let mut h = EaseHandle::default();
    fields(cx, r, |cx, r, key| {
        match key {
            "x" => h.x = numbers(cx, r)?,
            "y" => h.y = numbers(cx, r)?,
            _ => r.skip()?,
        }
        Ok(())
    })?;
    Ok(h)
}

fn opt_ease_handle(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Option<EaseHandle>> {
    if r.kind()? == Kind::Null {
        r.null()?;
        return Ok(None);
    }
    ease_handle(cx, r).map(Some)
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

/// Closed flag, vertices, in-tangents and out-tangents of a bezier being read.
type BezierParts = (bool, Vec<Vec2>, Vec<Vec2>, Vec<Vec2>);

fn vec2(n: &Numbers) -> Vec2 {
    Vec2::new(n.get(0), n.get(1))
}

/// A value inside a keyframe (`s`, `e`): number, string, array or object, by `T`.
fn keyframe_value<T: PropValue>(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Option<T>> {
    match r.kind()? {
        Kind::Number => {
            let v = number_f32(cx, r)?;
            number_value(cx, v).map(Some)
        }
        Kind::String => {
            let s = r.string()?;
            str_value(cx, &s).map(Some)
        }
        Kind::Null => r.null().map(|()| None),
        Kind::Object => T::read_map(cx, r).map(Some),
        Kind::Array => {
            r.begin_array()?;
            let mut first = true;
            if !r.next_element(&mut first)? {
                cx.warn(WarningKind::EmptyValue);
                return Ok(None);
            }
            cx.push_index(0);
            let start = r.value_start();
            let v = match r.kind()? {
                Kind::Number => {
                    let n = at!(cx, start, number_f32(cx, r));
                    cx.pop();
                    return T::read_seq(cx, r, n).map(Some);
                }
                Kind::String => {
                    let s = r.string()?;
                    at!(cx, start, str_value(cx, &s))
                }
                Kind::Object => at!(cx, start, T::read_map(cx, r)),
                _ => return Err(r.wrong_type("expected a number or an object")),
            };
            cx.pop();
            skip_rest(r, false)?;
            Ok(Some(v))
        }
        Kind::Bool => Err(r.wrong_type("expected a property value")),
    }
}

/// One keyframe object (the reader is at it).
fn keyframe<T: PropValue>(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<KeyframeOrValue<T>> {
    if r.kind()? != Kind::Object {
        return Err(r.wrong_type("expected a keyframe"));
    }
    let mut kf = RawKeyframe::<T>::default();
    // Bezier parts, for a static bezier written as `[{"v": ..., "i": ..., "o": ...}]`.
    let mut bez: Option<BezierParts> = None;
    fields(cx, r, |cx, r, key| {
        match key {
            "t" => kf.t = opt_f32(cx, r)?,
            "s" => kf.s = keyframe_value::<T>(cx, r)?,
            "e" => kf.e = keyframe_value::<T>(cx, r)?,
            "h" => kf.hold = bool_value(r)?,
            "to" => kf.to = opt_numbers(cx, r)?.map(|n| vec2(&n)),
            "ti" => kf.ti = opt_numbers(cx, r)?.map(|n| vec2(&n)),
            // An easing handle in a keyframe, a tangent array in a bezier.
            "i" | "o" if T::IS_BEZIER => match r.kind()? {
                Kind::Object => {
                    let h = ease_handle(cx, r)?;
                    if key == "i" {
                        kf.i = Some(h);
                    } else {
                        kf.o = Some(h);
                    }
                }
                Kind::Array => {
                    let mut p = Vec::new();
                    points(cx, r, &mut p)?;
                    let b = bez.get_or_insert_with(Default::default);
                    if key == "i" {
                        b.2 = p;
                    } else {
                        b.3 = p;
                    }
                }
                _ => return Err(r.wrong_type("an easing handle or an array of points")),
            },
            "i" => kf.i = opt_ease_handle(cx, r)?,
            "o" => kf.o = opt_ease_handle(cx, r)?,
            "v" if T::IS_BEZIER => {
                let b = bez.get_or_insert_with(Default::default);
                points(cx, r, &mut b.1)?;
            }
            "c" if T::IS_BEZIER => {
                let closed = bool_value(r)?;
                bez.get_or_insert_with(Default::default).0 = closed;
            }
            _ => r.skip()?,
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

pub(crate) fn number_value<T: PropValue>(cx: &mut Ctx, v: f32) -> Result<T> {
    T::from_number(cx, v).ok_or_else(|| cx.invalid("unexpected number"))
}

pub(crate) fn str_value<T: PropValue>(cx: &mut Ctx, v: &str) -> Result<T> {
    T::from_str(cx, v).ok_or_else(|| cx.invalid("unexpected string"))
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

    pub fn push(&mut self, cx: &mut Ctx, kf: RawKeyframe<T>) -> Result<()> {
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

/// `k`: a static value or a keyframe list.
pub(crate) fn k_value<T: PropValue>(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Property<T>> {
    match r.kind()? {
        Kind::Number => {
            let v = number_f32(cx, r)?;
            number_value(cx, v).map(Property::Static)
        }
        Kind::String => {
            let s = r.string()?;
            str_value(cx, &s).map(Property::Static)
        }
        Kind::Null => {
            r.null()?;
            cx.warn(WarningKind::EmptyValue);
            Ok(Property::Static(T::fallback()))
        }
        Kind::Object => T::read_map(cx, r).map(Property::Static),
        Kind::Bool => Err(r.wrong_type("expected a property value or a list of keyframes")),
        Kind::Array => {
            r.begin_array()?;
            let mut first = true;
            if !r.next_element(&mut first)? {
                cx.warn(WarningKind::EmptyValue);
                return Ok(Property::Static(T::fallback()));
            }
            // The first element decides between a static value and a keyframe list.
            cx.push_index(0);
            let start = r.value_start();
            match r.kind()? {
                Kind::Number => {
                    let n = at!(cx, start, number_f32(cx, r));
                    cx.pop();
                    T::read_seq(cx, r, n).map(Property::Static)
                }
                Kind::String => {
                    let s = r.string()?;
                    let v = at!(cx, start, str_value(cx, &s));
                    cx.pop();
                    skip_rest(r, false)?;
                    Ok(Property::Static(v))
                }
                Kind::Object => {
                    let kf = at!(cx, start, keyframe::<T>(cx, r));
                    cx.pop();
                    let kf = match kf {
                        KeyframeOrValue::Value(v) => {
                            skip_rest(r, false)?;
                            return Ok(Property::Static(v));
                        }
                        KeyframeOrValue::Keyframe(kf) => kf,
                    };
                    let mut b = TrackBuilder::new();
                    b.push(cx, kf)?;
                    let mut i = 1;
                    loop {
                        if !r.next_element(&mut first)? {
                            break;
                        }
                        cx.push_index(i);
                        let start = r.value_start();
                        let kf = at!(cx, start, keyframe::<T>(cx, r));
                        // The keyframe is added with its index off the path.
                        cx.pop();
                        // A later static bezier in a keyframe list is ignored.
                        if let KeyframeOrValue::Keyframe(kf) = kf {
                            b.push(cx, kf)?;
                        }
                        i += 1;
                    }
                    Ok(b.finish(cx))
                }
                _ => Err(r.wrong_type("expected a number or an object")),
            }
        }
    }
}

/// `x` (expression) and `sid` (slot), shared by every property; other keys are skipped.
pub(crate) fn common_key(cx: &mut Ctx, r: &mut Reader<'_>, key: &str) -> Result<()> {
    match key {
        "x" => {
            match r.kind()? {
                Kind::String => {
                    if !r.blank_string()? {
                        cx.expression();
                    }
                }
                _ => r.skip()?,
            }
            Ok(())
        }
        "sid" => {
            let sid: Option<String> = match r.kind()? {
                Kind::Null => {
                    r.null()?;
                    None
                }
                Kind::String => Some(r.string()?.into_owned()),
                Kind::Number => Some(match r.number()? {
                    Num::Int(v) => v.to_string(),
                    Num::UInt(v) => v.to_string(),
                    Num::Float(v) => v.to_string(),
                }),
                _ => return Err(r.wrong_type("expected a string")),
            };
            if let Some(sid) = sid {
                cx.feature(Feature::Slots);
                let mut path = cx.path_string();
                if let Some(cut) = path.rfind('.') {
                    path.truncate(cut);
                }
                cx.slot_refs.push(SlotRef { sid, path });
            }
            Ok(())
        }
        _ => r.skip(),
    }
}

/// A static property of plain numbers, read in one step ([`Reader::plain_property`]); otherwise
/// reads nothing.
#[inline]
fn plain_property<T: PropValue>(cx: &mut Ctx, r: &mut Reader<'_>) -> Option<T> {
    if !T::IS_PLAIN {
        return None;
    }
    let n = r.plain_property()?;
    // On the path for the warning about a value with too few numbers.
    cx.push_key("k");
    let v = T::from_plain(cx, n.as_slice());
    cx.pop();
    v
}

/// A property object, or a bare value standing for a static property.
pub(crate) fn property<T: PropValue>(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Property<T>> {
    if r.kind()? != Kind::Object {
        return k_value(cx, r);
    }
    if let Some(v) = plain_property(cx, r) {
        return Ok(Property::Static(v));
    }
    let mut k = None;
    let mut slotted = false;
    fields(cx, r, |cx, r, key| match key {
        "k" => {
            k = Some(k_value::<T>(cx, r)?);
            Ok(())
        }
        "sid" => {
            slotted = true;
            common_key(cx, r, key)
        }
        _ => common_key(cx, r, key),
    })?;
    Ok(k.unwrap_or_else(|| {
        if !slotted {
            cx.warn(WarningKind::EmptyValue);
        }
        Property::Static(T::fallback())
    }))
}

impl<T: PropValue> Read for Property<T> {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        property(cx, r)
    }
}

/// Converts a generic numeric property to a specific value type.
pub(crate) fn convert<T: NumericValue>(cx: &mut Ctx, p: Property<Vector>) -> Property<T> {
    p.map(|v| T::from_numbers(cx, v.as_slice()))
}

/// A position: `{"k": ...}` or split into `{"s": true, "x": {...}, "y": {...}}`.
impl Read for Position {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        match r.kind()? {
            Kind::Array => return k_value::<Vec2>(cx, r).map(Position::Combined),
            Kind::Object => {}
            _ => return Err(r.wrong_type("expected a position property")),
        }
        if let Some(v) = plain_property(cx, r) {
            return Ok(Position::Combined(Property::Static(v)));
        }
        let mut k: Option<Property<Vec2>> = None;
        let mut split = false;
        let (mut x, mut y) = (None, None);
        fields(cx, r, |cx, r, key| match key {
            "k" => {
                k = Some(k_value::<Vec2>(cx, r)?);
                Ok(())
            }
            "s" => {
                split = bool_value(r)?;
                Ok(())
            }
            // `x` is the X property of a split position, or an expression string.
            "x" => match r.kind()? {
                Kind::String => {
                    if !r.blank_string()? {
                        cx.expression();
                    }
                    Ok(())
                }
                Kind::Object => {
                    x = Some(property::<f32>(cx, r)?);
                    Ok(())
                }
                Kind::Null => r.null(),
                _ => Err(r.wrong_type("expected a property or an expression")),
            },
            "y" => {
                y = Some(property::<f32>(cx, r)?);
                Ok(())
            }
            "z" => {
                cx.feature(Feature::ThreeD);
                r.skip()
            }
            _ => common_key(cx, r, key),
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
}

/// `g` of a gradient: the colour stop count and the stop numbers.
pub(crate) struct GradientData {
    pub count: i64,
    pub stops: Property<GradientRaw>,
}

impl Read for GradientData {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected gradient data")?;
        let mut count = -1;
        let mut stops = None;
        fields(cx, r, |cx, r, key| {
            match key {
                "p" => count = read(cx, r)?,
                "k" => stops = Some(read(cx, r)?),
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(Self {
            count,
            stops: stops.unwrap_or_default(),
        })
    }
}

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

#[cfg(test)]
mod tests {
    use alloc::format;

    use crate::{LoadOptions, parse_json};

    /// Static properties and easing handles read in one step give the same model and warnings as
    /// key by key, which an unknown key (`zz`) forces.
    #[test]
    fn plain_objects_match_key_by_key() {
        let parse = |value: &str, extra: &str| {
            let p = format!(r#"{{"a":0,"k":{value}{extra}}}"#);
            let ease = format!(r#"{{"x":{value},"y":{value}{extra}}}"#);
            let text = format!(
                r#"{{"v":"5.5.0","w":9,"h":9,"fr":30,"ip":0,"op":9,"layers":[{{"ty":4,
                "ks":{{"a":{p},"p":{p},"s":{p},"o":{p},"or":{p},
                    "r":{{"a":1,"k":[{{"t":0,"s":[0],"o":{ease},"i":{ease}}},{{"t":1,"s":[1]}}]}}}},
                "shapes":[{{"ty":"fl","c":{p},"o":{p},"r":1}},{{"ty":"rc","p":{p},"s":{p},"r":{p}}},
                    {{"ty":"st","c":{p},"o":{p},"w":{p}}}]}}]}}"#
            );
            parse_json(text.as_bytes(), &LoadOptions::default())
        };
        for value in [
            "5",
            "-0",
            "0.5",
            "[]",
            "[7]",
            "[1,2]",
            "[0.1, 0.2, 0.3]",
            "[1,2,3,4]",
            "[300,2,3,4]",
            "[1,2,3,4,5]",
            "1e2",
            "[1.23456789012]",
            "null",
            "[null]",
            "true",
            "1e39",
        ] {
            let plain = parse(value, "");
            let slow = parse(value, r#","zz":0"#);
            match (&plain, &slow) {
                (Ok(_), Ok(_)) => assert_eq!(format!("{plain:?}"), format!("{slow:?}"), "{value}"),
                _ => assert_eq!(plain.is_err(), slow.is_err(), "{value}"),
            }
        }
    }
}
