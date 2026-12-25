//! Numbers, integers, booleans, strings and short number arrays, with the lenient forms real
//! files use (a number given as a one-element array, a boolean given as 0 or 1…).

use alloc::borrow::Cow;
use alloc::string::{String, ToString};

use super::reader::{Kind, Num, Reader, Result};
use super::{Ctx, Key, Read};
use crate::model::Color;
use crate::report::WarningKind;

/// Converts a JSON number to `f32`, rejecting values that do not fit (infinity).
pub(crate) fn finite(cx: &mut Ctx, v: f64) -> Result<f32> {
    let f = v as f32;
    if f.is_finite() {
        Ok(f)
    } else {
        Err(cx.invalid("number out of range"))
    }
}

/// A JSON number as an `f32`.
pub(crate) fn num_f32(cx: &mut Ctx, n: Num) -> Result<f32> {
    match n {
        Num::Int(v) => Ok(v as f32),
        Num::UInt(v) => Ok(v as f32),
        Num::Float(v) => finite(cx, v),
    }
}

/// A number written out, where a string is expected.
fn num_string(n: Num) -> String {
    match n {
        Num::Int(v) => v.to_string(),
        Num::UInt(v) => v.to_string(),
        Num::Float(v) => v.to_string(),
    }
}

/// A number. Also accepts a boolean (0 or 1) and an array (its first element), which some
/// exporters write for scalar values.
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
            n.read_rest(cx, r, true)?;
            if n.len == 0 {
                cx.warn(WarningKind::EmptyValue);
            }
            Ok(n.get(0))
        }
        _ => Err(r.wrong_type("expected a number")),
    }
}

/// [`f32_value`], or `None` for `null`.
pub(crate) fn opt_f32(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Option<f32>> {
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

impl Read for f32 {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        f32_value(cx, r)
    }
}

/// An integer. Floats are rounded toward zero (and saturate); booleans are 0 or 1.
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

/// A string. Numbers are accepted and written out (some files use numeric ids).
impl Read for String {
    fn read(_cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        match r.kind()? {
            Kind::String => Ok(r.string()?.into_owned()),
            Kind::Number => Ok(num_string(r.number()?)),
            _ => Err(r.wrong_type("expected a string")),
        }
    }
}

/// As `Option<String>`, but borrowed from the input when the string has no escapes: for `data:`
/// URLs, which can be megabytes long and are decoded, not kept.
pub(crate) fn borrowed_string<'a>(r: &mut Reader<'a>) -> Result<Option<Cow<'a, str>>> {
    match r.kind()? {
        Kind::String => r.string().map(Some),
        Kind::Number => Ok(Some(Cow::Owned(num_string(r.number()?)))),
        Kind::Null => r.null().map(|()| None),
        _ => Err(r.wrong_type("expected a string")),
    }
}

/// A string that is only compared (a type code, an enum letter): kept inline when short, so
/// reading it does not allocate. Numbers are written out, as for [`String`].
pub(crate) enum Word {
    Inline(Key),
    Heap(String),
}

impl Word {
    pub(crate) fn new(s: &str) -> Self {
        if s.len() <= Key::CAP {
            Self::Inline(Key::new(s))
        } else {
            Self::Heap(s.into())
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Inline(k) => k.as_str(),
            Self::Heap(s) => s,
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

/// Up to four numbers, from a number or an array of numbers. Extra elements are read and
/// ignored, so a long array costs time linear in its length and no memory.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Numbers {
    pub buf: [f32; 4],
    pub len: usize,
}

impl Numbers {
    pub fn one(v: f32) -> Self {
        Self {
            buf: [v, 0.0, 0.0, 0.0],
            len: 1,
        }
    }

    pub fn as_slice(&self) -> &[f32] {
        self.buf.get(..self.len.min(4)).unwrap_or(&[])
    }

    pub fn get(&self, i: usize) -> f32 {
        self.as_slice().get(i).copied().unwrap_or(0.0)
    }

    pub fn push(&mut self, v: f32) {
        if let Some(slot) = self.buf.get_mut(self.len) {
            *slot = v;
            self.len += 1;
        }
    }

    /// Reads the remaining elements of an array of numbers (the reader is inside the array;
    /// `first` says whether no element has been read yet).
    pub fn read_rest(&mut self, cx: &mut Ctx, r: &mut Reader<'_>, mut first: bool) -> Result<()> {
        let mut i = self.len;
        loop {
            if !r.next_element(&mut first)? {
                return Ok(());
            }
            // Fast path: a plain number needs no path step unless it is out of range.
            let next = r.peek();
            let start = r.offset();
            if self.len < 4 && matches!(next, Some(b'-' | b'0'..=b'9')) {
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
                self.push(v);
                i += 1;
                continue;
            }
            cx.push_index(i);
            if self.len < 4 {
                let v = at!(cx, start, f32_value(cx, r));
                self.push(v);
            } else {
                r.skip()?;
            }
            cx.pop();
            i += 1;
        }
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
            n.read_rest(cx, r, true)?;
            Ok(n)
        }
        _ => Err(r.wrong_type("expected a number or an array of numbers")),
    }
}

/// [`numbers`], or `None` for `null`.
pub(crate) fn opt_numbers(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Option<Numbers>> {
    if r.kind()? == Kind::Null {
        r.null()?;
        return Ok(None);
    }
    numbers(cx, r).map(Some)
}

/// Parses `#rgb`, `#rrggbb` or `#rrggbbaa`.
pub(crate) fn hex_color(s: &str) -> Option<Color> {
    let hex = s.trim().strip_prefix('#')?;
    let digit = |c: u8| -> Option<u8> { (c as char).to_digit(16).map(|d| d as u8) };
    let b = hex.as_bytes();
    let channel = |i: usize| -> Option<f32> {
        let hi = digit(*b.get(i)?)?;
        let lo = digit(*b.get(i + 1)?)?;
        Some(f32::from(hi * 16 + lo) / 255.0)
    };
    match b.len() {
        3 => {
            let c = |i: usize| -> Option<f32> {
                b.get(i)
                    .and_then(|&x| digit(x))
                    .map(|d| f32::from(d * 17) / 255.0)
            };
            Some(Color::new(c(0)?, c(1)?, c(2)?, 1.0))
        }
        6 => Some(Color::new(channel(0)?, channel(2)?, channel(4)?, 1.0)),
        8 => Some(Color::new(
            channel(0)?,
            channel(2)?,
            channel(4)?,
            channel(6)?,
        )),
        _ => None,
    }
}

/// A colour from numbers: 3 or 4 channels, either 0–1 or 0–255 (see [`Ctx::legacy_colors`]).
pub(crate) fn color_from(cx: &mut Ctx, n: &[f32]) -> Color {
    let get = |i: usize, default: f32| n.get(i).copied().unwrap_or(default);
    if n.len() < 3 {
        cx.warn(WarningKind::ShortValue);
    }
    let (mut r, mut g, mut b, mut a) = (get(0, 0.0), get(1, 0.0), get(2, 0.0), get(3, 1.0));
    if cx.legacy_colors {
        r /= 255.0;
        g /= 255.0;
        b /= 255.0;
        if n.len() > 3 {
            a /= 255.0;
        }
    } else {
        if r > 1.0 || g > 1.0 || b > 1.0 {
            r /= 255.0;
            g /= 255.0;
            b /= 255.0;
        }
        if a > 1.0 {
            a /= 255.0;
        }
    }
    Color::new(r, g, b, a)
}

/// An integer where files sometimes write something else: a numeric string is read, any other
/// value gives `None`.
pub(crate) struct LooseInt(pub Option<i64>);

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
