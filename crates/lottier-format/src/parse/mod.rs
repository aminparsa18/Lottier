//! The JSON parser: hand-written serde visitors that build the model in one pass.
//!
//! Every visitor takes a `&mut Ctx`, which holds the arenas being filled (layers, shapes,
//! points…), the limit counters, the feature report and the JSON path of the value being read.
//! Values never go through `serde_json::Value`. Errors found by the visitors are stored in the
//! context with their JSON path and surface as one opaque serde error; [`parse`] then adds the
//! byte offset from serde_json's line and column.

mod asset;
mod base64;
mod composition;
#[cfg(feature = "bench-internals")]
mod json_check;
mod layer;
mod prim;
mod property;
#[cfg(feature = "bench-internals")]
pub(crate) mod proto;
#[cfg(feature = "bench-internals")]
mod reader;
mod shape;
mod text;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::{self, Write as _};
use core::marker::PhantomData;

use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

use crate::error::Error;
use crate::model::{Asset, Composition, Layer, Shape, SlotRef, Vec2};
use crate::options::{Limit, LoadOptions};
use crate::report::{Feature, FeatureReport, WarningKind};

pub(crate) use composition::RawRoot;

/// Parses and validates a JSON Lottie file.
pub fn parse(input: &[u8], options: &LoadOptions) -> Result<Composition, Error> {
    if input.len() > options.max_input_bytes {
        return Err(Error::LimitExceeded {
            limit: Limit::InputBytes,
            max: options.max_input_bytes as u64,
            offset: Some(options.max_input_bytes),
            path: String::new(),
        });
    }
    // A UTF-8 byte order mark is not JSON, but some exporters write one.
    let (body, skipped) = match input.strip_prefix(b"\xEF\xBB\xBF") {
        Some(rest) => (rest, 3),
        None => (input, 0),
    };
    let mut cx = Ctx::new(*options);
    // The whole input is checked for UTF-8 once, so serde_json's `&str` reader does not check
    // every string again. Invalid bytes are replaced with `?` (one byte for one, so offsets in
    // errors stay exact) and reported, as browsers decode such files with replacement
    // characters and lottie-web plays them.
    let repaired;
    let text = match core::str::from_utf8(body) {
        Ok(text) => text,
        Err(_) => {
            let (fixed, bad) = repair_utf8(body);
            for _ in 0..bad {
                cx.warn(WarningKind::InvalidUtf8);
            }
            repaired = fixed;
            core::str::from_utf8(&repaired).map_err(|e| Error::Syntax {
                offset: e.valid_up_to().saturating_add(skipped),
                path: String::new(),
                message: "invalid UTF-8".into(),
            })?
        }
    };
    let mut de = serde_json::Deserializer::from_str(text);
    let result = Seed::<RawRoot>::new(&mut cx)
        .deserialize(&mut de)
        .and_then(|root| {
            de.end()?;
            Ok(root)
        });
    match result {
        Ok(root) => crate::validate::finish(cx, root),
        Err(e) => Err(cx.into_error(&e, body, skipped)),
    }
}

/// Copies `bytes` with every byte that is not part of valid UTF-8 replaced by `?`; also returns
/// the number of invalid sequences.
fn repair_utf8(bytes: &[u8]) -> (Vec<u8>, usize) {
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    let mut bad = 0;
    loop {
        let e = match core::str::from_utf8(rest) {
            Ok(valid) => {
                out.extend_from_slice(valid.as_bytes());
                return (out, bad);
            }
            Err(e) => e,
        };
        let Some((valid, after)) = rest.split_at_checked(e.valid_up_to()) else {
            return (out, bad);
        };
        out.extend_from_slice(valid);
        // `None`: the input ends inside a sequence, so the rest is invalid.
        let n = e.error_len().unwrap_or(after.len()).max(1);
        out.extend(core::iter::repeat_n(b'?', n.min(after.len())));
        bad += 1;
        rest = after.get(n..).unwrap_or(&[]);
    }
}

/// Per-layer references, resolved after parsing (`crate::validate`). Parallel to `Ctx::layers`.
#[derive(Clone, Debug, Default)]
pub(crate) struct LayerLinks {
    pub ind: Option<i64>,
    pub parent: Option<i64>,
    pub ref_id: Option<String>,
    pub matte_mode: i64,
    pub matte_parent: Option<i64>,
    pub path: String,
}

/// State shared by every visitor during one parse.
pub(crate) struct Ctx {
    pub opts: LoadOptions,
    pub layers: Vec<Layer>,
    pub links: Vec<LayerLinks>,
    pub shapes: Vec<Shape>,
    pub assets: Vec<Asset>,
    pub points: Vec<Vec2>,
    pub gradient_data: Vec<f32>,
    pub slot_refs: Vec<SlotRef>,
    pub report: FeatureReport,
    /// Colours are stored as 0–255 (exporter versions before 4.1.9, as lottie-web assumes).
    pub legacy_colors: bool,
    /// Current shape group / effect group nesting.
    pub depth: usize,
    path: Vec<Seg>,
    error: Option<Error>,
    n_layers: usize,
    n_shapes: usize,
    n_keyframes: usize,
    n_points: usize,
    n_masks: usize,
    n_effects: usize,
    /// Reused buffers for the vertex, in-tangent and out-tangent arrays of one bezier.
    pub scratch: [Vec<Vec2>; 3],
    /// Emptied buffers for shape lists being read (one is in use per nesting level), reused so
    /// a list does not allocate.
    pub shape_lists: Vec<Vec<Shape>>,
}

impl Ctx {
    fn new(opts: LoadOptions) -> Self {
        Self {
            opts,
            layers: Vec::new(),
            links: Vec::new(),
            shapes: Vec::new(),
            assets: Vec::new(),
            points: Vec::new(),
            gradient_data: Vec::new(),
            slot_refs: Vec::new(),
            report: FeatureReport::default(),
            legacy_colors: false,
            depth: 0,
            path: Vec::new(),
            error: None,
            n_layers: 0,
            n_shapes: 0,
            n_keyframes: 0,
            n_points: 0,
            n_masks: 0,
            n_effects: 0,
            scratch: [Vec::new(), Vec::new(), Vec::new()],
            shape_lists: Vec::new(),
        }
    }

    /// Records a structured error and returns the serde error that carries it out.
    pub fn fail<E: de::Error>(&mut self, error: Error) -> E {
        self.error = Some(error);
        E::custom("lottier error")
    }

    pub fn invalid<E: de::Error>(&mut self, message: impl Into<String>) -> E {
        let path = self.path_string();
        self.fail(Error::Invalid {
            offset: None,
            path,
            message: message.into(),
        })
    }

    pub fn limit<E: de::Error>(&mut self, limit: Limit) -> E {
        let path = self.path_string();
        let max = limit.max(&self.opts);
        self.fail(Error::LimitExceeded {
            limit,
            max,
            offset: None,
            path,
        })
    }

    /// Adds `n` to the counter of `limit` and fails if it goes over.
    pub fn count<E: de::Error>(&mut self, limit: Limit, n: usize) -> Result<(), E> {
        let (counter, max) = match limit {
            Limit::Layers => (&mut self.n_layers, self.opts.max_layers),
            Limit::Shapes => (&mut self.n_shapes, self.opts.max_shapes),
            Limit::Keyframes => (&mut self.n_keyframes, self.opts.max_keyframes),
            Limit::PathPoints => (&mut self.n_points, self.opts.max_path_points),
            Limit::Masks => (&mut self.n_masks, self.opts.max_masks),
            Limit::Effects => (&mut self.n_effects, self.opts.max_effects),
            _ => return Ok(()),
        };
        *counter = counter.saturating_add(n);
        if *counter > max {
            Err(self.limit(limit))
        } else {
            Ok(())
        }
    }

    /// Path points still allowed before [`Limit::PathPoints`] is reached.
    pub fn points_left(&self) -> usize {
        self.opts.max_path_points.saturating_sub(self.n_points)
    }

    pub fn warn(&mut self, kind: WarningKind) {
        let path = &self.path;
        self.report.warn(kind, || format_path(path));
    }

    pub fn feature(&mut self, f: Feature) {
        self.report.used.insert(f);
    }

    pub fn path_string(&self) -> String {
        format_path(&self.path)
    }

    pub fn push_index(&mut self, i: usize) {
        self.path
            .push(Seg::Index(u32::try_from(i).unwrap_or(u32::MAX)));
    }

    pub fn pop(&mut self) {
        self.path.pop();
    }

    /// Enters a nested shape group or effect group.
    pub fn enter<E: de::Error>(&mut self) -> Result<(), E> {
        self.depth += 1;
        if self.depth > self.opts.max_nesting_depth {
            return Err(self.limit(Limit::NestingDepth));
        }
        Ok(())
    }

    pub fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn into_error(mut self, e: &serde_json::Error, body: &[u8], skipped: usize) -> Error {
        let offset = byte_offset(body, e.line(), e.column()).saturating_add(skipped);
        if let Some(mut error) = self.error.take() {
            error.set_offset(offset);
            return error;
        }
        let mut message = format!("{e}");
        if let Some(at) = message.find(" at line ") {
            message.truncate(at);
        }
        let path = self.path_string();
        match e.classify() {
            serde_json::error::Category::Data => Error::Invalid {
                offset: Some(offset),
                path,
                message,
            },
            _ => Error::Syntax {
                offset,
                path,
                message,
            },
        }
    }
}

/// Converts serde_json's 1-based line and byte column into a byte offset.
fn byte_offset(body: &[u8], line: usize, column: usize) -> usize {
    let mut start = 0;
    let mut remaining = line.saturating_sub(1);
    if remaining > 0 {
        for (i, &b) in body.iter().enumerate() {
            if b == b'\n' {
                remaining -= 1;
                if remaining == 0 {
                    start = i + 1;
                    break;
                }
            }
        }
    }
    start
        .saturating_add(column.saturating_sub(1))
        .min(body.len())
}

/// One step of a JSON path.
#[derive(Clone, Copy)]
enum Seg {
    Key(Key),
    Index(u32),
}

fn format_path(path: &[Seg]) -> String {
    let mut s = String::new();
    for seg in path {
        match seg {
            Seg::Key(k) => {
                if !s.is_empty() {
                    s.push('.');
                }
                let _ = write!(s, "{k}");
            }
            Seg::Index(i) => {
                let _ = write!(s, "[{i}]");
            }
        }
    }
    s
}

/// An object key, copied into a small inline buffer so reading keys never allocates.
#[derive(Clone, Copy)]
pub(crate) struct Key {
    buf: [u8; 23],
    len: u8,
}

impl Key {
    const CAP: usize = 23;

    fn new(s: &str) -> Self {
        let mut buf = [0; Self::CAP];
        let n = s.len().min(Self::CAP);
        if let (Some(dst), Some(src)) = (buf.get_mut(..n), s.as_bytes().get(..n)) {
            dst.copy_from_slice(src);
        }
        // A longer key is marked with len = CAP + 1 so it never matches a known key.
        let len = if s.len() > Self::CAP {
            Self::CAP + 1
        } else {
            n
        };
        Self {
            buf,
            len: len as u8,
        }
    }

    /// The key, or `"\u{1}"` (which matches nothing) if it was too long to keep.
    pub fn as_str(&self) -> &str {
        let n = usize::from(self.len);
        if n > Self::CAP {
            return "\u{1}";
        }
        self.buf
            .get(..n)
            .and_then(|b| core::str::from_utf8(b).ok())
            .unwrap_or("\u{1}")
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let n = usize::from(self.len).min(Self::CAP);
        let bytes = self.buf.get(..n).unwrap_or(&[]);
        f.write_str(&String::from_utf8_lossy(bytes))?;
        if usize::from(self.len) > Self::CAP {
            f.write_str("…")?;
        }
        Ok(())
    }
}

/// Reads an object key: a copy for the JSON path, and the key itself when the input lends it
/// (serde_json does for keys without escapes), which saves checking the copy is UTF-8 again.
struct KeySeed;

impl<'de> DeserializeSeed<'de> for KeySeed {
    type Value = (Key, Option<&'de str>);
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_str(self)
    }
}

impl<'de> Visitor<'de> for KeySeed {
    type Value = (Key, Option<&'de str>);
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an object key")
    }
    fn visit_borrowed_str<E: de::Error>(self, v: &'de str) -> Result<Self::Value, E> {
        // A key longer than `Key::CAP` matches no known key, as `Key::as_str` would say.
        let s = if v.len() > Key::CAP { "\u{1}" } else { v };
        Ok((Key::new(v), Some(s)))
    }
    fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
        Ok((Key::new(v), None))
    }
}

/// Something the parser can read from a JSON value, with access to the context.
pub(crate) trait Parse: Sized {
    fn parse<'de, D: Deserializer<'de>>(cx: &mut Ctx, d: D) -> Result<Self, D::Error>;
}

/// Adapts a [`Parse`] type to serde's `DeserializeSeed`.
pub(crate) struct Seed<'a, T>(&'a mut Ctx, PhantomData<fn() -> T>);

impl<'a, T> Seed<'a, T> {
    pub fn new(cx: &'a mut Ctx) -> Self {
        Self(cx, PhantomData)
    }
}

impl<'de, T: Parse> DeserializeSeed<'de> for Seed<'_, T> {
    type Value = T;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<T, D::Error> {
        T::parse(self.0, d)
    }
}

/// Objects read key by key. `Parse` is implemented for them with [`parse_map!`].
pub(crate) trait FromMap: Sized {
    const EXPECTING: &'static str;
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, map: A) -> Result<Self, A::Error>;
}

pub(crate) struct MapVisitor<'a, T>(&'a mut Ctx, PhantomData<fn() -> T>);

impl<'a, T> MapVisitor<'a, T> {
    pub fn new(cx: &'a mut Ctx) -> Self {
        Self(cx, PhantomData)
    }
}

impl<'de, T: FromMap> Visitor<'de> for MapVisitor<'_, T> {
    type Value = T;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(T::EXPECTING)
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
        T::from_map(self.0, map)
    }
}

macro_rules! parse_map {
    ($($t:ty),* $(,)?) => {$(
        impl $crate::parse::Parse for $t {
            fn parse<'de, D: serde::Deserializer<'de>>(
                cx: &mut $crate::parse::Ctx,
                d: D,
            ) -> Result<Self, D::Error> {
                d.deserialize_map($crate::parse::MapVisitor::<$t>::new(cx))
            }
        }
    )*};
}
pub(crate) use parse_map;

/// Calls `f` for each key of an object, with the key pushed on the JSON path. `f` must consume
/// the value (with [`value`] or [`skip`]).
pub(crate) fn fields<'de, A: MapAccess<'de>>(
    cx: &mut Ctx,
    map: &mut A,
    mut f: impl FnMut(&mut Ctx, &mut A, &str) -> Result<(), A::Error>,
) -> Result<(), A::Error> {
    while let Some((k, borrowed)) = map.next_key_seed(KeySeed)? {
        cx.path.push(Seg::Key(k));
        f(cx, map, borrowed.unwrap_or_else(|| k.as_str()))?;
        cx.path.pop();
    }
    Ok(())
}

/// Reads the current value of an object.
pub(crate) fn value<'de, T: Parse, A: MapAccess<'de>>(
    cx: &mut Ctx,
    map: &mut A,
) -> Result<T, A::Error> {
    map.next_value_seed(Seed::<T>::new(cx))
}

/// Skips the current value of an object.
pub(crate) fn skip<'de, A: MapAccess<'de>>(map: &mut A) -> Result<(), A::Error> {
    map.next_value::<IgnoredAny>().map(|_| ())
}

/// Reads every element of an array, with its index pushed on the JSON path.
pub(crate) fn elements<'de, T: Parse, A: SeqAccess<'de>>(
    cx: &mut Ctx,
    seq: &mut A,
    mut f: impl FnMut(&mut Ctx, T) -> Result<(), A::Error>,
) -> Result<(), A::Error> {
    let mut i = 0;
    loop {
        cx.push_index(i);
        let Some(item) = seq.next_element_seed(Seed::<T>::new(cx))? else {
            cx.pop();
            return Ok(());
        };
        f(cx, item)?;
        cx.pop();
        i += 1;
    }
}

/// Arrays of `T`, skipping `null` elements.
impl<T: Parse> Parse for Vec<T> {
    fn parse<'de, D: Deserializer<'de>>(cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        struct V<'a, T>(&'a mut Ctx, PhantomData<fn() -> T>);
        impl<'de, T: Parse> Visitor<'de> for V<'_, T> {
            type Value = Vec<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
                let mut out = Vec::new();
                elements::<Option<T>, A>(self.0, &mut seq, |_, item| {
                    if let Some(item) = item {
                        out.push(item);
                    }
                    Ok(())
                })?;
                Ok(out)
            }
            fn visit_unit<E: de::Error>(self) -> Result<Vec<T>, E> {
                Ok(Vec::new())
            }
        }
        d.deserialize_any(V(cx, PhantomData))
    }
}

/// `null` reads as `None`.
impl<T: Parse> Parse for Option<T> {
    fn parse<'de, D: Deserializer<'de>>(cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        struct V<'a, T>(&'a mut Ctx, PhantomData<fn() -> T>);
        impl<'de, T: Parse> Visitor<'de> for V<'_, T> {
            type Value = Option<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a value or null")
            }
            fn visit_none<E: de::Error>(self) -> Result<Option<T>, E> {
                Ok(None)
            }
            fn visit_unit<E: de::Error>(self) -> Result<Option<T>, E> {
                Ok(None)
            }
            fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Option<T>, D::Error> {
                T::parse(self.0, d).map(Some)
            }
        }
        d.deserialize_option(V(cx, PhantomData))
    }
}

/// An object read as `T`; any other value is skipped (`None`).
pub(crate) struct ObjectOrSkip<T>(pub Option<T>);

impl<T: Parse> Parse for ObjectOrSkip<T> {
    fn parse<'de, D: Deserializer<'de>>(cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        struct V<'a, T>(&'a mut Ctx, PhantomData<fn() -> T>);
        impl<'de, T: Parse> Visitor<'de> for V<'_, T> {
            type Value = ObjectOrSkip<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any value")
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                T::parse(self.0, de::value::MapAccessDeserializer::new(map))
                    .map(|t| ObjectOrSkip(Some(t)))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(ObjectOrSkip(None))
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(ObjectOrSkip(None))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(ObjectOrSkip(None))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(ObjectOrSkip(None))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(ObjectOrSkip(None))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(ObjectOrSkip(None))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(ObjectOrSkip(None))
            }
        }
        d.deserialize_any(V(cx, PhantomData))
    }
}

/// One object or an array of them.
pub(crate) struct OneOrMany<T>(pub Vec<T>);

impl<T: Parse> Parse for OneOrMany<T> {
    fn parse<'de, D: Deserializer<'de>>(cx: &mut Ctx, d: D) -> Result<Self, D::Error> {
        struct V<'a, T>(&'a mut Ctx, PhantomData<fn() -> T>);
        impl<'de, T: Parse> Visitor<'de> for V<'_, T> {
            type Value = OneOrMany<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object or an array of objects")
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                T::parse(self.0, de::value::MapAccessDeserializer::new(map))
                    .map(|t| OneOrMany(alloc::vec![t]))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                Vec::<T>::parse(self.0, de::value::SeqAccessDeserializer::new(seq)).map(OneOrMany)
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(OneOrMany(Vec::new()))
            }
        }
        d.deserialize_any(V(cx, PhantomData))
    }
}
