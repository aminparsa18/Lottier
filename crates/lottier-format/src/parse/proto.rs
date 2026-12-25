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

/// Error offsets (planning-parser.md, B2): an error found while reading a value points at
/// where that value starts, the value its JSON path names. Errors stored in the context have no
/// offset yet; the innermost value being read gives them its start, here, as the error leaves
/// it. (Syntax errors point at the byte where reading failed, wrong-type errors at the value.)
#[cold]
fn place(cx: &mut Ctx, e: &ReadError, start: usize) {
    if let ReadError::Stored = e
        && let Some(err) = cx.error.as_mut()
        && err.offset().is_none()
    {
        err.set_offset(start);
    }
}

/// Runs `f` on the value starting at `start`, placing a stored error at `start` (see `place`).
#[inline]
pub(crate) fn at<T>(
    cx: &mut Ctx,
    start: usize,
    f: impl FnOnce(&mut Ctx) -> Result<T>,
) -> Result<T> {
    f(cx).inspect_err(|e| place(cx, e, start))
}

/// `at` without a closure: `at!(cx, start, expr)` evaluates `expr` (a `Result`), places a
/// stored error at `start` and returns it, or gives the value. A plain `match`, so hot paths
/// (keyframes, number arrays) pay nothing for it.
macro_rules! at {
    ($cx:expr, $start:expr, $e:expr) => {
        match $e {
            Ok(v) => v,
            Err(e) => {
                place($cx, &e, $start);
                return Err(e);
            }
        }
    };
}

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
    while let Some(k) = r.next_key_only(&mut first)? {
        let key: &str = if k.len() > Key::CAP { "\u{1}" } else { &k };
        cx.path.push(Seg::Key(Key::new(&k)));
        let start = r.colon()?;
        // Not through `at`: this is on every level of recursion, so no extra stack frame.
        if let Err(e) = f(cx, r, key) {
            place(cx, &e, start);
            return Err(e);
        }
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
        let next = r.peek();
        let start = r.offset();
        if n.len < 4 && matches!(next, Some(b'-' | b'0'..=b'9')) {
            let num = match r.number() {
                Ok(num) => num,
                Err(e) => {
                    // Off the fast path: the error names the element.
                    cx.push_index(i);
                    return Err(e);
                }
            };
            let v = match num {
                Num::Int(v) => v as f32,
                Num::UInt(v) => v as f32,
                Num::Float(v) if (v as f32).is_finite() => v as f32,
                Num::Float(v) => {
                    cx.push_index(i);
                    at!(cx, start, finite(cx, v))
                }
            };
            n.push(v);
            i += 1;
            continue;
        }
        cx.push_index(i);
        if n.len < 4 {
            let v = at!(cx, start, f32_value(cx, r));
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
        if !r.next_element(&mut first)? {
            return Ok(());
        }
        cx.push_index(i);
        let start = r.value_start();
        // Fast path: a plain `[x, y]` of two numbers.
        if let Some((x, y)) = r.plain_pair()? {
            let fits = |n: Num| match n {
                Num::Float(v) => (v as f32).is_finite(),
                _ => true,
            };
            if fits(x) && fits(y) {
                cx.pop();
                if out.len() >= cx.points_left() {
                    return Err(cx.limit(Limit::PathPoints));
                }
                out.push(Vec2::new(num_f32(cx, x)?, num_f32(cx, y)?));
                i += 1;
                continue;
            }
            // Too large for an `f32`: read it again the slow way, so the error names the number.
            r.rewind(start);
        }
        let p = at!(cx, start, opt_numbers(cx, r));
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
            if !r.next_element(&mut first)? {
                cx.warn(WarningKind::EmptyValue);
                return Ok(None);
            }
            cx.push_index(0);
            let start = r.value_start();
            let v = match r.kind()? {
                Kind::Number => {
                    let n = r.number()?;
                    let n = at!(cx, start, num_f32(cx, n));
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
            if !r.next_element(&mut first)? {
                cx.warn(WarningKind::EmptyValue);
                return Ok(Property::Static(T::fallback()));
            }
            cx.push_index(0);
            let start = r.value_start();
            match r.kind()? {
                Kind::Number => {
                    let n = r.number()?;
                    let n = at!(cx, start, num_f32(cx, n));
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
        if !r.next_element(&mut first)? {
            return Ok(());
        }
        cx.push_index(i);
        let start = r.value_start();
        if let Err(e) = f(cx, r) {
            place(cx, &e, start);
            return Err(e);
        }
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
            if !r.next_element(&mut at_first)? {
                break;
            }
            cx.push_index(i);
            let start = r.value_start();
            // Fast path, as in `read_rest`: a plain number needs no path step.
            let v = if matches!(r.peek(), Some(b'-' | b'0'..=b'9')) {
                match r.number()? {
                    Num::Int(v) => v as f32,
                    Num::UInt(v) => v as f32,
                    Num::Float(v) => at!(cx, start, finite(cx, v)),
                }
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
    let root_start = r.value_start();
    let result =
        at(&mut cx, root_start, |cx| read::<super::RawRoot>(cx, &mut r)).and_then(|root| {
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
                let at = e.offset().unwrap_or(root_start).saturating_add(skipped);
                e.set_offset(at);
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
        Err(ReadError::Type {
            offset,
            message,
            found,
        }) => FileResult::Err(Error::Invalid {
            offset: Some(offset.saturating_add(skipped)),
            path: cx.path_string(),
            message: alloc::format!("{message}, found {}", found.name()),
        }),
    }
}

/// Every byte offset where the value at `path` (an error path such as `layers[0].ks.p.k[1]`)
/// starts in `input`: one per way of reaching it when keys repeat. Empty when the path cannot
/// be followed (a key containing `.` or `[`, a key cut short in the path, a slot id). For
/// tests: an error's offset must be one of these (planning-parser.md, B2).
pub fn value_offsets(input: &[u8], path: &str) -> Vec<usize> {
    let (body, skipped) = match input.strip_prefix(b"\xEF\xBB\xBF") {
        Some(rest) => (rest, 3),
        None => (input, 0),
    };
    let fixed;
    let text = match core::str::from_utf8(body) {
        Ok(t) => t,
        Err(_) => {
            fixed = super::repair_utf8(body).0;
            match core::str::from_utf8(&fixed) {
                Ok(t) => t,
                Err(_) => return Vec::new(),
            }
        }
    };
    let mut segs = Vec::new();
    for part in path.split('.').filter(|p| !p.is_empty()) {
        let (key, mut rest) = match part.find('[') {
            Some(i) => part.split_at(i),
            None => (part, ""),
        };
        if !key.is_empty() {
            segs.push(Err(key));
        }
        while let Some(r) = rest.strip_prefix('[') {
            let Some(end) = r.find(']') else {
                return Vec::new();
            };
            let Ok(i) = r[..end].parse::<usize>() else {
                return Vec::new();
            };
            segs.push(Ok(i));
            rest = &r[end + 1..];
        }
    }
    let mut out = Vec::new();
    let mut r = Reader::new(text);
    let _ = walk(&mut r, &segs, &mut out);
    out.iter().map(|o| o + skipped).collect()
}

/// Finds `segs` (keys as `Err`, indices as `Ok`) in the value the reader is at.
fn walk(
    r: &mut Reader<'_>,
    segs: &[core::result::Result<usize, &str>],
    out: &mut Vec<usize>,
) -> Result<()> {
    let start = r.value_start();
    let Some((seg, rest)) = segs.split_first() else {
        out.push(start);
        return r.skip();
    };
    match (seg, r.kind()?) {
        (Err(want), Kind::Object) => {
            r.begin_object()?;
            let mut first = true;
            while let Some(k) = r.next_key(&mut first)? {
                if k == *want {
                    walk(r, rest, out)?;
                } else {
                    r.skip()?;
                }
            }
            Ok(())
        }
        (Ok(want), Kind::Array) => {
            r.begin_array()?;
            let mut first = true;
            let mut i = 0;
            while r.next_element(&mut first)? {
                if i == *want {
                    walk(r, rest, out)?;
                } else {
                    r.skip()?;
                }
                i += 1;
            }
            Ok(())
        }
        _ => r.skip(),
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

/// Parses `input` with both paths and checks they agree (planning-parser.md, B2): identical
/// `Composition` when both accept; when both reject, the same kind of error, the same limit
/// and the same JSON path. The reader's offsets are checked against its own rules, not
/// serde_json's: a syntax error points at the first byte where the input stops being valid
/// JSON (checked by the independent `json_check`), any other error at where the value its
/// path names starts. Returns the reader's result, or what disagreed.
pub fn compare(input: &[u8], opts: &LoadOptions) -> core::result::Result<FileResult, String> {
    let serde = parse_file(input, opts, false);
    let reader = parse_file(input, opts, true);
    check_syntax_offsets(input, &reader)?;
    let kind = |e: &Error| match e {
        Error::Syntax { .. } => String::from("syntax"),
        Error::Invalid { .. } => String::from("invalid"),
        Error::LimitExceeded { limit, .. } => alloc::format!("limit {limit:?}"),
    };
    match (&serde, &reader) {
        (FileResult::Ok(a), FileResult::Ok(b)) if a == b => {}
        (FileResult::Ok(_), FileResult::Ok(_)) => return Err("models differ".into()),
        (FileResult::Err(a), FileResult::Err(b)) => {
            // At an array separator (`expected , or ]`, a trailing comma, the end of input)
            // serde_json's path already names the next element; the reader's names the array.
            let next_index = |longer: &str, shorter: &str| {
                longer
                    .strip_prefix(shorter)
                    .and_then(|rest| rest.strip_prefix('['))
                    .and_then(|rest| rest.strip_suffix(']'))
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
            };
            let same_path = a.path() == b.path()
                || (matches!(b, Error::Syntax { .. }) && next_index(a.path(), b.path()));
            if kind(a) != kind(b) || !same_path {
                return Err(alloc::format!(
                    "errors differ:\n  serde  {a:?}\n  reader {b:?}"
                ));
            }
            // The input size is checked before reading; its offset is where the input goes
            // over the limit.
            let input_limit = matches!(
                b,
                Error::LimitExceeded {
                    limit: Limit::InputBytes,
                    ..
                }
            );
            if let (Error::Invalid { .. } | Error::LimitExceeded { .. }, Some(at), false) =
                (b, b.offset(), input_limit)
            {
                let starts = value_offsets(input, b.path());
                if !starts.is_empty() && !starts.contains(&at) {
                    return Err(alloc::format!(
                        "offset {at} is not where `{}` starts ({starts:?}): {b:?}",
                        b.path()
                    ));
                }
            }
        }
        _ => return Err(alloc::format!("serde {serde:?}\nreader {reader:?}")),
    }
    Ok(reader)
}

/// The JSON text the reader reads (BOM removed, invalid UTF-8 repaired) and the number of bytes
/// removed in front.
fn reader_text(input: &[u8]) -> (Vec<u8>, usize) {
    let (body, skipped) = match input.strip_prefix(b"\xEF\xBB\xBF") {
        Some(rest) => (rest, 3),
        None => (input, 0),
    };
    match core::str::from_utf8(body) {
        Ok(_) => (body.to_vec(), skipped),
        Err(_) => (super::repair_utf8(body).0, skipped),
    }
}

/// The syntax side of `compare`, against `json_check` alone (serde_json takes no part).
fn check_syntax_offsets(input: &[u8], reader: &FileResult) -> core::result::Result<(), String> {
    let (text, skipped) = reader_text(input);
    let first_bad = super::json_check::first_invalid_byte(&text).map(|at| at + skipped);
    let fail = |what: String| Err(alloc::format!("{what}; first invalid byte {first_bad:?}"));
    match reader {
        FileResult::Ok(_) if first_bad.is_some() => fail("accepted invalid JSON".into()),
        FileResult::Ok(_) => Ok(()),
        // Grammatically valid, rejected for its value: the offset must lie in valid input.
        FileResult::Err(
            e @ Error::Syntax {
                offset, message, ..
            },
        ) if matches!(
            message.as_str(),
            "recursion limit exceeded"
                | "number out of range"
                | "lone leading surrogate in hex escape"
                | "invalid unicode code point"
        ) =>
        {
            if first_bad.is_some_and(|bad| *offset > bad) {
                return fail(alloc::format!("{e:?} lies past invalid JSON"));
            }
            Ok(())
        }
        FileResult::Err(e @ Error::Syntax { offset, .. }) => {
            if first_bad != Some(*offset) {
                return fail(alloc::format!("syntax error at the wrong byte: {e:?}"));
            }
            Ok(())
        }
        // Not a syntax error: nothing before its offset may be malformed.
        FileResult::Err(
            e @ (Error::Invalid {
                offset: Some(offset),
                ..
            }
            | Error::LimitExceeded {
                offset: Some(offset),
                ..
            }),
        ) => {
            let input_limit = matches!(
                e,
                Error::LimitExceeded {
                    limit: Limit::InputBytes,
                    ..
                }
            );
            if !input_limit && first_bad.is_some_and(|bad| bad < *offset) {
                return fail(alloc::format!("{e:?} reported past invalid JSON"));
            }
            Ok(())
        }
        FileResult::Err(_) => Ok(()),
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
