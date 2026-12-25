//! Numbers, integers, booleans, strings and short number arrays, with the lenient forms real
//! files use (a number given as a one-element array, a boolean given as 0 or 1…).

use alloc::string::{String, ToString};
use core::fmt;

use serde::de::{self, Deserializer, IgnoredAny, SeqAccess, Visitor};

use super::{Ctx, Key, Parse};
use crate::model::Color;
use crate::report::WarningKind;

/// Converts a JSON number to `f32`, rejecting values that do not fit (infinity).
pub(crate) fn finite<E: de::Error>(cx: &mut Ctx, v: f64) -> Result<f32, E> {
    let f = v as f32;
    if f.is_finite() {
        Ok(f)
    } else {
        Err(cx.invalid("number out of range"))
    }
}

/// A number. Also accepts a boolean (0 or 1) and an array (its first element), which some
/// exporters write for scalar values.
impl Parse for f32 {
    fn parse<'de, D: Deserializer<'de>>(cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        struct V<'a>(&'a mut Ctx);
        impl<'de> Visitor<'de> for V<'_> {
            type Value = f32;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a number")
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<f32, E> {
                finite(self.0, v)
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<f32, E> {
                Ok(v as f32)
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<f32, E> {
                Ok(v as f32)
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<f32, E> {
                Ok(if v { 1.0 } else { 0.0 })
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<f32, A::Error> {
                let mut numbers = Numbers::default();
                numbers.read_rest(self.0, &mut seq)?;
                if numbers.len == 0 {
                    self.0.warn(WarningKind::EmptyValue);
                }
                Ok(numbers.get(0))
            }
        }
        d.deserialize_any(V(cx))
    }
}

/// An integer. Floats are rounded toward zero (and saturate); booleans are 0 or 1.
impl Parse for i64 {
    fn parse<'de, D: Deserializer<'de>>(cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        struct V<'a>(&'a mut Ctx);
        impl<'de> Visitor<'de> for V<'_> {
            type Value = i64;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an integer")
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<i64, E> {
                if v.is_finite() {
                    Ok(v as i64)
                } else {
                    Err(self.0.invalid("number out of range"))
                }
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<i64, E> {
                Ok(v)
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<i64, E> {
                Ok(i64::try_from(v).unwrap_or(i64::MAX))
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<i64, E> {
                Ok(i64::from(v))
            }
        }
        d.deserialize_any(V(cx))
    }
}

/// A boolean, or a number (non-zero is true).
impl Parse for bool {
    fn parse<'de, D: Deserializer<'de>>(_cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = bool;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a boolean or 0/1")
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<bool, E> {
                Ok(v)
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<bool, E> {
                Ok(v != 0.0)
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<bool, E> {
                Ok(v != 0)
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<bool, E> {
                Ok(v != 0)
            }
            fn visit_unit<E: de::Error>(self) -> Result<bool, E> {
                Ok(false)
            }
        }
        d.deserialize_any(V)
    }
}

/// A string. Numbers are accepted and written out (some files use numeric ids).
impl Parse for String {
    fn parse<'de, D: Deserializer<'de>>(_cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = String;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a string")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<String, E> {
                Ok(v.into())
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<String, E> {
                Ok(v)
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<String, E> {
                Ok(v.to_string())
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<String, E> {
                Ok(v.to_string())
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<String, E> {
                Ok(v.to_string())
            }
        }
        d.deserialize_any(V)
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

impl Parse for Word {
    fn parse<'de, D: Deserializer<'de>>(_cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = Word;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a string")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Word, E> {
                Ok(Word::new(v))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Word, E> {
                Ok(Word::new(&v.to_string()))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Word, E> {
                Ok(Word::new(&v.to_string()))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Word, E> {
                Ok(Word::new(&v.to_string()))
            }
        }
        d.deserialize_any(V)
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

    /// Reads the remaining elements of an array of numbers.
    pub fn read_rest<'de, A: SeqAccess<'de>>(
        &mut self,
        cx: &mut Ctx,
        seq: &mut A,
    ) -> Result<(), A::Error> {
        let mut i = self.len;
        loop {
            cx.push_index(i);
            let next = if self.len < 4 {
                seq.next_element_seed(super::Seed::<f32>::new(cx))?
                    .map(|v| self.push(v))
            } else {
                seq.next_element::<IgnoredAny>()?.map(|_| ())
            };
            cx.pop();
            if next.is_none() {
                return Ok(());
            }
            i += 1;
        }
    }
}

impl Parse for Numbers {
    fn parse<'de, D: Deserializer<'de>>(cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        struct V<'a>(&'a mut Ctx);
        impl<'de> Visitor<'de> for V<'_> {
            type Value = Numbers;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a number or an array of numbers")
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Numbers, E> {
                Ok(Numbers::one(finite(self.0, v)?))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Numbers, E> {
                Ok(Numbers::one(v as f32))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Numbers, E> {
                Ok(Numbers::one(v as f32))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Numbers, A::Error> {
                let mut n = Numbers::default();
                n.read_rest(self.0, &mut seq)?;
                Ok(n)
            }
        }
        d.deserialize_any(V(cx))
    }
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

impl Parse for LooseInt {
    fn parse<'de, D: Deserializer<'de>>(_cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = LooseInt;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an integer")
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<LooseInt, E> {
                Ok(LooseInt(v.is_finite().then_some(v as i64)))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<LooseInt, E> {
                Ok(LooseInt(Some(v)))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<LooseInt, E> {
                Ok(LooseInt(i64::try_from(v).ok()))
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<LooseInt, E> {
                Ok(LooseInt(Some(i64::from(v))))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<LooseInt, E> {
                Ok(LooseInt(v.trim().parse().ok()))
            }
            fn visit_unit<E: de::Error>(self) -> Result<LooseInt, E> {
                Ok(LooseInt(None))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<LooseInt, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(LooseInt(None))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<LooseInt, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(LooseInt(None))
            }
        }
        d.deserialize_any(V)
    }
}
