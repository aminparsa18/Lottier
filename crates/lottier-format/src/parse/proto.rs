//! Prototype: properties and keyframes read with the hand-written [`Reader`], mirroring
//! `property.rs` case by case so both paths build the same model, warnings and features.
//! Only used by the `reader_proto` benchmark (feature `bench-internals`).
//!
//! The whole-file prototype ([`parse_reader`]) also reads the root, assets, layers, masks,
//! effects and shapes; their readers are child modules of the serde visitors' files
//! (`proto_root.rs`, `proto_asset.rs`, `proto_layer.rs`, `proto_shape.rs`) so they build the
//! same raw records and share the same `build` functions; text, fonts and glyphs likewise
//! (`proto_text.rs`).

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use super::prim::{LooseInt, Numbers, Word, finite};
use super::property::{
    EaseHandle, GradientData, GradientRaw, NumericValue, PropValue, RawKeyframe, TrackBuilder,
    number_value, store_bezier, str_value,
};
use super::reader::{Kind, Num, ReadError, Reader, Result};
use super::{Ctx, Key, ObjectOrSkip, OneOrMany, Parse, Seg};
use crate::error::Error;
use crate::model::{
    Bezier, Color, Composition, DataRange, Position, Property, SlotRef, Vec2, Vector,
};
use crate::options::{Limit, LoadOptions};
use crate::report::{Feature, Warning, WarningKind};

pub(crate) fn num_f32(cx: &mut Ctx, n: Num) -> Result<f32> {
    match n {
        Num::Int(v) => Ok(v as f32),
        Num::UInt(v) => Ok(v as f32),
        Num::Float(v) => finite(cx, v),
    }
}

/// Calls `f` for each key of an object, with the key on the JSON path.
pub(crate) fn fields<'a>(
    cx: &mut Ctx,
    r: &mut Reader<'a>,
    mut f: impl FnMut(&mut Ctx, &mut Reader<'a>, &str) -> Result<()>,
) -> Result<()> {
    r.begin_object()?;
    let mut first = true;
    while let Some(k) = r.next_key(&mut first)? {
        let key: &str = if k.len() > Key::CAP { "\u{1}" } else { &k };
        cx.path.push(Seg::Key(Key::new(&k)));
        f(cx, r, key)?;
        cx.path.pop();
    }
    Ok(())
}

pub(crate) fn skip_rest(r: &mut Reader<'_>, mut first: bool) -> Result<()> {
    while r.next_element(&mut first)? {
        r.skip()?;
    }
    Ok(())
}

/// A number; also a boolean (0 or 1) or an array (its first element).
pub(crate) fn f32_value(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<f32> {
    match r.kind()? {
        Kind::Number => {
            let n = r.number()?;
            num_f32(cx, n)
        }
        Kind::Bool => Ok(if r.bool()? { 1.0 } else { 0.0 }),
        Kind::Array => {
            r.begin_array()?;
            let mut n = Numbers::default();
            read_rest(cx, r, &mut n, true)?;
            if n.len == 0 {
                cx.warn(WarningKind::EmptyValue);
            }
            Ok(n.get(0))
        }
        _ => Err(r.wrong_type("expected a number")),
    }
}

fn opt_f32(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Option<f32>> {
    if r.kind()? == Kind::Null {
        r.null()?;
        return Ok(None);
    }
    f32_value(cx, r).map(Some)
}

/// A boolean, or a number (non-zero is true), or null (false).
pub(crate) fn bool_value(r: &mut Reader<'_>) -> Result<bool> {
    match r.kind()? {
        Kind::Bool => r.bool(),
        Kind::Number => Ok(match r.number()? {
            Num::Int(v) => v != 0,
            Num::UInt(v) => v != 0,
            Num::Float(v) => v != 0.0,
        }),
        Kind::Null => r.null().map(|()| false),
        _ => Err(r.wrong_type("expected a boolean or 0/1")),
    }
}

/// The remaining elements of an array of numbers (the reader is inside the array).
fn read_rest(cx: &mut Ctx, r: &mut Reader<'_>, n: &mut Numbers, mut first: bool) -> Result<()> {
    let mut i = n.len;
    loop {
        if !r.next_element(&mut first)? {
            return Ok(());
        }
        // Fast path: a plain number needs no path step unless it is out of range.
        if n.len < 4 && matches!(r.peek(), Some(b'-' | b'0'..=b'9')) {
            let v = match r.number()? {
                Num::Int(v) => v as f32,
                Num::UInt(v) => v as f32,
                Num::Float(v) if (v as f32).is_finite() => v as f32,
                Num::Float(v) => {
                    cx.push_index(i);
                    finite(cx, v)?
                }
            };
            n.push(v);
            i += 1;
            continue;
        }
        cx.push_index(i);
        if n.len < 4 {
            let v = f32_value(cx, r)?;
            n.push(v);
        } else {
            r.skip()?;
        }
        cx.pop();
        i += 1;
    }
}

/// A number or an array of numbers.
pub(crate) fn numbers(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Numbers> {
    match r.kind()? {
        Kind::Number => {
            let n = r.number()?;
            Ok(Numbers::one(num_f32(cx, n)?))
        }
        Kind::Array => {
            r.begin_array()?;
            let mut n = Numbers::default();
            read_rest(cx, r, &mut n, true)?;
            Ok(n)
        }
        _ => Err(r.wrong_type("expected a number or an array of numbers")),
    }
}

fn opt_numbers(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Option<Numbers>> {
    if r.kind()? == Kind::Null {
        r.null()?;
        return Ok(None);
    }
    numbers(cx, r).map(Some)
}

fn vec2(n: &Numbers) -> Vec2 {
    Vec2::new(n.get(0), n.get(1))
}

/// `[[x, y], ...]` into `out`, bounded by the path point budget; `null` empties it.
fn points(cx: &mut Ctx, r: &mut Reader<'_>, out: &mut Vec<Vec2>) -> Result<()> {
    out.clear();
    match r.kind()? {
        Kind::Null => return r.null(),
        Kind::Array => {}
        _ => return Err(r.wrong_type("expected an array of points")),
    }
    r.begin_array()?;
    let mut first = true;
    let mut i = 0;
    loop {
        cx.push_index(i);
        if !r.next_element(&mut first)? {
            cx.pop();
            return Ok(());
        }
        // Fast path: a plain `[x, y]` of two numbers.
        if let Some((x, y)) = r.plain_pair()? {
            cx.pop();
            if out.len() >= cx.points_left() {
                return Err(cx.limit(Limit::PathPoints));
            }
            out.push(Vec2::new(num_f32(cx, x)?, num_f32(cx, y)?));
            i += 1;
            continue;
        }
        let p = opt_numbers(cx, r)?;
        cx.pop();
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

fn ease_handle(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<EaseHandle> {
    if r.kind()? != Kind::Object {
        return Err(r.wrong_type("expected an easing handle"));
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

/// What the prototype needs from a property value type, on top of [`PropValue`].
pub(crate) trait ReadValue: PropValue {
    /// From an array whose first element `first` has been read (the reader is inside it).
    fn read_seq(cx: &mut Ctx, r: &mut Reader<'_>, first: f32) -> Result<Self>;
    /// From an object (the reader is at it).
    fn read_map(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        let _ = r;
        Err(cx.invalid("expected a number or an array of numbers, found an object"))
    }
}

fn numeric_seq<T: NumericValue>(cx: &mut Ctx, r: &mut Reader<'_>, first: f32) -> Result<T> {
    let mut n = Numbers::one(first);
    read_rest(cx, r, &mut n, false)?;
    Ok(T::from_numbers(cx, n.as_slice()))
}

impl ReadValue for f32 {
    fn read_seq(cx: &mut Ctx, r: &mut Reader<'_>, first: f32) -> Result<Self> {
        numeric_seq(cx, r, first)
    }
}

impl ReadValue for Vec2 {
    fn read_seq(cx: &mut Ctx, r: &mut Reader<'_>, first: f32) -> Result<Self> {
        numeric_seq(cx, r, first)
    }
}

impl ReadValue for Color {
    fn read_seq(cx: &mut Ctx, r: &mut Reader<'_>, first: f32) -> Result<Self> {
        numeric_seq(cx, r, first)
    }
}

impl ReadValue for Vector {
    fn read_seq(cx: &mut Ctx, r: &mut Reader<'_>, first: f32) -> Result<Self> {
        let mut n = Numbers::one(first);
        read_rest(cx, r, &mut n, false)?;
        Ok(Vector::from_slice(n.as_slice()))
    }
    fn read_map(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        r.skip()?;
        cx.warn(WarningKind::IgnoredValue);
        Ok(Vector::default())
    }
}

impl ReadValue for Bezier {
    fn read_seq(cx: &mut Ctx, _r: &mut Reader<'_>, _first: f32) -> Result<Self> {
        Err(cx.invalid("expected a bezier path object, found numbers"))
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

/// A value inside a keyframe (`s`, `e`).
fn value_seed<T: ReadValue>(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Option<T>> {
    match r.kind()? {
        Kind::Number => {
            let n = r.number()?;
            let v = num_f32(cx, n)?;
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
            cx.push_index(0);
            if !r.next_element(&mut first)? {
                cx.pop();
                cx.warn(WarningKind::EmptyValue);
                return Ok(None);
            }
            let v = match r.kind()? {
                Kind::Number => {
                    let n = r.number()?;
                    let n = num_f32(cx, n)?;
                    cx.pop();
                    return T::read_seq(cx, r, n).map(Some);
                }
                Kind::String => {
                    let s = r.string()?;
                    str_value(cx, &s)?
                }
                Kind::Object => T::read_map(cx, r)?,
                _ => return Err(r.wrong_type("expected a number or an object")),
            };
            cx.pop();
            skip_rest(r, false)?;
            Ok(Some(v))
        }
        Kind::Bool => Err(r.wrong_type("expected a property value")),
    }
}

enum KeyframeOrValue<T> {
    Keyframe(RawKeyframe<T>),
    Value(T),
}

/// Closed flag, vertices, in-tangents and out-tangents of a bezier being read.
type BezierParts = (bool, Vec<Vec2>, Vec<Vec2>, Vec<Vec2>);

/// One keyframe object (the reader is at it).
fn keyframe<T: ReadValue>(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<KeyframeOrValue<T>> {
    if r.kind()? != Kind::Object {
        return Err(r.wrong_type("expected a keyframe"));
    }
    let mut kf = RawKeyframe::<T>::default();
    let mut bez: Option<BezierParts> = None;
    fields(cx, r, |cx, r, key| {
        match key {
            "t" => kf.t = opt_f32(cx, r)?,
            "s" => kf.s = value_seed::<T>(cx, r)?,
            "e" => kf.e = value_seed::<T>(cx, r)?,
            "h" => kf.hold = bool_value(r)?,
            "to" => kf.to = opt_numbers(cx, r)?.map(|n| vec2(&n)),
            "ti" => kf.ti = opt_numbers(cx, r)?.map(|n| vec2(&n)),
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

/// `k`: a static value or a keyframe list.
pub(crate) fn k_value<T: ReadValue>(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Property<T>> {
    match r.kind()? {
        Kind::Number => {
            let n = r.number()?;
            let v = num_f32(cx, n)?;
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
            cx.push_index(0);
            if !r.next_element(&mut first)? {
                cx.pop();
                cx.warn(WarningKind::EmptyValue);
                return Ok(Property::Static(T::fallback()));
            }
            match r.kind()? {
                Kind::Number => {
                    let n = r.number()?;
                    let n = num_f32(cx, n)?;
                    cx.pop();
                    T::read_seq(cx, r, n).map(Property::Static)
                }
                Kind::String => {
                    let s = r.string()?;
                    let v = str_value(cx, &s)?;
                    cx.pop();
                    skip_rest(r, false)?;
                    Ok(Property::Static(v))
                }
                Kind::Object => {
                    let kf = keyframe::<T>(cx, r)?;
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
                        cx.push_index(i);
                        if !r.next_element(&mut first)? {
                            cx.pop();
                            break;
                        }
                        let kf = keyframe::<T>(cx, r)?;
                        // As the serde path: the keyframe is added with its index off the path.
                        cx.pop();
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

/// `x` (expression) and `sid` (slot), shared by every property.
pub(crate) fn common_key(cx: &mut Ctx, r: &mut Reader<'_>, key: &str) -> Result<()> {
    match key {
        "x" => {
            match r.kind()? {
                Kind::String => {
                    if !r.string()?.trim().is_empty() {
                        cx.feature(Feature::Expressions);
                        cx.report.expression_count = cx.report.expression_count.saturating_add(1);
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

/// A property object, or a bare value standing for a static property.
pub(crate) fn property<T: ReadValue>(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Property<T>> {
    if r.kind()? != Kind::Object {
        return k_value(cx, r);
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

// ---------------------------------------------------------------------------------------------
// Whole-file prototype: the reader's counterpart of `Parse`.

/// Mirrors [`Parse`] for the reader: something read from a JSON value with the context.
pub(crate) trait Read: Sized {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self>;
}

/// Reads a `T` (the reader's `value`).
pub(crate) fn read<T: Read>(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<T> {
    T::read(cx, r)
}

/// Calls `f` for each element of an array, with its index on the JSON path.
pub(crate) fn elements<'a>(
    cx: &mut Ctx,
    r: &mut Reader<'a>,
    mut f: impl FnMut(&mut Ctx, &mut Reader<'a>) -> Result<()>,
) -> Result<()> {
    r.begin_array()?;
    let mut first = true;
    let mut i = 0;
    loop {
        cx.push_index(i);
        if !r.next_element(&mut first)? {
            cx.pop();
            return Ok(());
        }
        f(cx, r)?;
        cx.pop();
        i += 1;
    }
}

/// Fails unless the next value is an object (as serde_json's `deserialize_map`).
pub(crate) fn expect_object(r: &mut Reader<'_>, what: &'static str) -> Result<()> {
    if r.kind()? == Kind::Object {
        Ok(())
    } else {
        Err(r.wrong_type(what))
    }
}

fn num_string(n: Num) -> String {
    match n {
        Num::Int(v) => v.to_string(),
        Num::UInt(v) => v.to_string(),
        Num::Float(v) => v.to_string(),
    }
}

impl Read for f32 {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        f32_value(cx, r)
    }
}

impl Read for i64 {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        match r.kind()? {
            Kind::Number => match r.number()? {
                Num::Int(v) => Ok(v),
                Num::UInt(v) => Ok(i64::try_from(v).unwrap_or(i64::MAX)),
                Num::Float(v) if v.is_finite() => Ok(v as i64),
                Num::Float(_) => Err(cx.invalid("number out of range")),
            },
            Kind::Bool => Ok(i64::from(r.bool()?)),
            _ => Err(r.wrong_type("expected an integer")),
        }
    }
}

impl Read for bool {
    fn read(_cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        bool_value(r)
    }
}

impl Read for String {
    fn read(_cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        match r.kind()? {
            Kind::String => Ok(r.string()?.into_owned()),
            Kind::Number => Ok(num_string(r.number()?)),
            _ => Err(r.wrong_type("expected a string")),
        }
    }
}

impl Read for Word {
    fn read(_cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        match r.kind()? {
            Kind::String => Ok(Word::new(&r.string()?)),
            Kind::Number => Ok(Word::new(&num_string(r.number()?))),
            _ => Err(r.wrong_type("expected a string")),
        }
    }
}

impl Read for LooseInt {
    fn read(_cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        Ok(LooseInt(match r.kind()? {
            Kind::Number => match r.number()? {
                Num::Int(v) => Some(v),
                Num::UInt(v) => i64::try_from(v).ok(),
                Num::Float(v) => v.is_finite().then_some(v as i64),
            },
            Kind::Bool => Some(i64::from(r.bool()?)),
            Kind::String => r.string()?.trim().parse().ok(),
            Kind::Null => {
                r.null()?;
                None
            }
            Kind::Array | Kind::Object => {
                r.skip()?;
                None
            }
        }))
    }
}

/// `null` reads as `None`.
impl<T: Read> Read for Option<T> {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        if r.kind()? == Kind::Null {
            r.null()?;
            return Ok(None);
        }
        T::read(cx, r).map(Some)
    }
}

/// Arrays of `T`, skipping `null` elements; `null` is an empty array.
impl<T: Read> Read for Vec<T> {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        match r.kind()? {
            Kind::Null => {
                r.null()?;
                return Ok(Vec::new());
            }
            Kind::Array => {}
            _ => return Err(r.wrong_type("expected an array")),
        }
        let mut out = Vec::new();
        elements(cx, r, |cx, r| {
            if let Some(item) = read::<Option<T>>(cx, r)? {
                out.push(item);
            }
            Ok(())
        })?;
        Ok(out)
    }
}

impl<T: Read> Read for ObjectOrSkip<T> {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        if r.kind()? == Kind::Object {
            return T::read(cx, r).map(|t| ObjectOrSkip(Some(t)));
        }
        r.skip()?;
        Ok(ObjectOrSkip(None))
    }
}

/// One object or an array of them; `null` is an empty list.
impl<T: Read> Read for OneOrMany<T> {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        match r.kind()? {
            Kind::Object => T::read(cx, r).map(|t| OneOrMany(alloc::vec![t])),
            Kind::Array => {
                let mut out = Vec::new();
                elements(cx, r, |cx, r| {
                    if let Some(item) = read::<Option<T>>(cx, r)? {
                        out.push(item);
                    }
                    Ok(())
                })?;
                Ok(OneOrMany(out))
            }
            Kind::Null => r.null().map(|()| OneOrMany(Vec::new())),
            _ => Err(r.wrong_type("expected an object or an array of objects")),
        }
    }
}

impl<T: ReadValue> Read for Property<T> {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        property(cx, r)
    }
}

fn data_range(start: usize, len: usize) -> DataRange {
    DataRange {
        start: u32::try_from(start).unwrap_or(u32::MAX),
        len: u32::try_from(len).unwrap_or(u32::MAX),
    }
}

impl ReadValue for GradientRaw {
    fn read_seq(cx: &mut Ctx, r: &mut Reader<'_>, first: f32) -> Result<Self> {
        let start = cx.gradient_data.len();
        let max = cx.opts.max_gradient_stops.saturating_mul(4);
        cx.gradient_data.push(first);
        let mut i = 1;
        let mut at_first = false;
        loop {
            cx.push_index(i);
            if !r.next_element(&mut at_first)? {
                cx.pop();
                break;
            }
            // Fast path, as in `read_rest`: a plain number needs no path step.
            let v = if matches!(r.peek(), Some(b'-' | b'0'..=b'9')) {
                match r.number()? {
                    Num::Int(v) => v as f32,
                    Num::UInt(v) => v as f32,
                    Num::Float(v) => finite(cx, v)?,
                }
            } else {
                f32_value(cx, r)?
            };
            cx.pop();
            if i >= max {
                return Err(cx.limit(Limit::GradientStops));
            }
            cx.gradient_data.push(v);
            i += 1;
        }
        Ok(GradientRaw(data_range(start, i)))
    }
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
        Ok(GradientData {
            count,
            stops: stops.unwrap_or_default(),
        })
    }
}

impl Read for Position {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        match r.kind()? {
            Kind::Array => return k_value::<Vec2>(cx, r).map(Position::Combined),
            Kind::Object => {}
            _ => return Err(r.wrong_type("expected a position property")),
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
                    if !r.string()?.trim().is_empty() {
                        cx.feature(Feature::Expressions);
                        cx.report.expression_count = cx.report.expression_count.saturating_add(1);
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

/// Parses a whole file with the reader, as [`super::parse`] does with serde_json: same input
/// checks, same UTF-8 repair, same validation afterwards.
fn parse_reader(input: &[u8], options: &LoadOptions) -> FileResult {
    if input.len() > options.max_input_bytes {
        return FileResult::Err(Error::LimitExceeded {
            limit: Limit::InputBytes,
            max: options.max_input_bytes as u64,
            offset: Some(options.max_input_bytes),
            path: String::new(),
        });
    }
    let (body, skipped) = match input.strip_prefix(b"\xEF\xBB\xBF") {
        Some(rest) => (rest, 3),
        None => (input, 0),
    };
    let mut cx = Ctx::new(*options);
    let repaired;
    let text = match core::str::from_utf8(body) {
        Ok(text) => text,
        Err(_) => {
            let (fixed, bad) = super::repair_utf8(body);
            for _ in 0..bad {
                cx.warn(WarningKind::InvalidUtf8);
            }
            repaired = fixed;
            match core::str::from_utf8(&repaired) {
                Ok(t) => t,
                Err(e) => {
                    return FileResult::Err(Error::Syntax {
                        offset: e.valid_up_to().saturating_add(skipped),
                        path: String::new(),
                        message: "invalid UTF-8".into(),
                    });
                }
            }
        }
    };
    let mut r = Reader::new(text);
    let result = read::<super::RawRoot>(&mut cx, &mut r).and_then(|root| {
        r.end()?;
        Ok(root)
    });
    let offset = r.offset().saturating_add(skipped);
    match result {
        Ok(root) => match crate::validate::finish(cx, root) {
            Ok(c) => FileResult::Ok(c),
            Err(e) => FileResult::Err(e),
        },
        Err(ReadError::Stored) => match cx.error.take() {
            Some(mut e) => {
                e.set_offset(offset);
                FileResult::Err(e)
            }
            None => FileResult::Err(Error::Syntax {
                offset,
                path: cx.path_string(),
                message: "lottier error".into(),
            }),
        },
        Err(ReadError::Syntax { offset, message }) => FileResult::Err(Error::Syntax {
            offset: offset.saturating_add(skipped),
            path: cx.path_string(),
            message: message.into(),
        }),
        Err(ReadError::Type { offset, message }) => FileResult::Err(Error::Invalid {
            offset: Some(offset.saturating_add(skipped)),
            path: cx.path_string(),
            message: message.into(),
        }),
    }
}

/// What parsing a whole file gave. (Not boxed: an allocation would land in the timed region.)
#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub enum FileResult {
    /// Parsed and validated.
    Ok(Composition),
    /// Rejected.
    Err(Error),
}

/// Parses a whole file with serde_json (`reader == false`, the real parser) or the prototype
/// reader.
pub fn parse_file(input: &[u8], opts: &LoadOptions, reader: bool) -> FileResult {
    if reader {
        parse_reader(input, opts)
    } else {
        match super::parse(input, opts) {
            Ok(c) => FileResult::Ok(c),
            Err(e) => FileResult::Err(e),
        }
    }
}

/// Which value type a benchmark snippet holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    /// `Property<f32>`.
    F32,
    /// `Property<Vec2>`.
    Vec2,
    /// `Property<Vector>`.
    Vector,
    /// `Property<Bezier>`.
    Bezier,
}

/// A parsed property of any prototype type.
#[derive(Clone, Debug, PartialEq)]
pub enum AnyProp {
    /// `Property<f32>`.
    F32(Property<f32>),
    /// `Property<Vec2>`.
    Vec2(Property<Vec2>),
    /// `Property<Vector>`.
    Vector(Property<Vector>),
    /// `Property<Bezier>`.
    Bezier(Property<Bezier>),
}

/// Everything a parse produced, to compare the two paths.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    /// The property.
    pub prop: AnyProp,
    /// The shared point buffer.
    pub points: Vec<Vec2>,
    /// Warnings.
    pub warnings: Vec<Warning>,
    /// Feature report's features as bits, and slot references.
    pub features: crate::report::FeatureSet,
    /// Slot references found.
    pub slot_refs: Vec<SlotRef>,
}

fn with_serde<T: ReadValue>(cx: &mut Ctx, text: &str) -> Option<Property<T>>
where
    Property<T>: Parse,
{
    let mut de = serde_json::Deserializer::from_str(text);
    let p = Property::<T>::parse(cx, &mut de).ok()?;
    de.end().ok()?;
    Some(p)
}

fn with_reader<T: ReadValue>(cx: &mut Ctx, text: &str) -> Option<Property<T>> {
    let mut r = Reader::new(text);
    let p = property::<T>(cx, &mut r).ok()?;
    r.end().ok()?;
    Some(p)
}

fn parse_any(cx: &mut Ctx, which: Which, text: &str, reader: bool) -> Option<AnyProp> {
    Some(match (which, reader) {
        (Which::F32, false) => AnyProp::F32(with_serde(cx, text)?),
        (Which::F32, true) => AnyProp::F32(with_reader(cx, text)?),
        (Which::Vec2, false) => AnyProp::Vec2(with_serde(cx, text)?),
        (Which::Vec2, true) => AnyProp::Vec2(with_reader(cx, text)?),
        (Which::Vector, false) => AnyProp::Vector(with_serde(cx, text)?),
        (Which::Vector, true) => AnyProp::Vector(with_reader(cx, text)?),
        (Which::Bezier, false) => AnyProp::Bezier(with_serde(cx, text)?),
        (Which::Bezier, true) => AnyProp::Bezier(with_reader(cx, text)?),
    })
}

/// Parses one property snippet with serde_json (`reader == false`) or the prototype reader.
/// `None` if it was rejected.
pub fn run(which: Which, text: &str, reader: bool) -> Option<Outcome> {
    let mut cx = Ctx::new(LoadOptions::default());
    let prop = parse_any(&mut cx, which, text, reader)?;
    Some(Outcome {
        prop,
        points: cx.points,
        warnings: cx.report.warnings,
        features: cx.report.used,
        slot_refs: cx.slot_refs,
    })
}

/// Parses every snippet and drops the results, for timing. Returns how many were accepted.
pub fn parse_all(which: Which, texts: &[&str], reader: bool) -> usize {
    let mut ok = 0;
    for text in texts {
        let mut cx = Ctx::new(LoadOptions::default());
        if core::hint::black_box(parse_any(&mut cx, which, text, reader)).is_some() {
            ok += 1;
        }
    }
    ok
}
