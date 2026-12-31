//! The JSON parser: a hand-written pull reader ([`reader`]) and one reader per object that
//! builds the model in one pass (ADR 0008).
//!
//! Every object implements [`Read`], which takes a `&mut Ctx`: the arenas being filled (layers,
//! shapes, points…), the limit counters, the feature report and the JSON path of the value being
//! read. Values never go through a generic JSON tree. Errors found while building the model are
//! stored in the context with their JSON path ([`ReadError::Stored`]) and get their byte offset
//! from the innermost value being read as they leave it, so every error offset follows one rule
//! (planning-parser.md, PD3): a syntax error points at the first byte where the input stops
//! being valid JSON, any other error at where the value its path names starts.

/// `at!(cx, start, expr)` evaluates `expr` (a `Result`), gives a stored error the offset `start`
/// (see [`place`]) and returns it, or gives the value. A plain `match` rather than a closure, so
/// hot paths (keyframes, number arrays) pay nothing for it.
macro_rules! at {
    ($cx:expr, $start:expr, $e:expr) => {
        match $e {
            Ok(v) => v,
            Err(e) => {
                $crate::parse::place($cx, &e, $start);
                return Err(e);
            }
        }
    };
}

mod asset;
mod base64;
#[cfg(feature = "test-support")]
pub(crate) mod check;
mod composition;
#[cfg(any(test, feature = "test-support"))]
mod json_check;
mod layer;
#[cfg(feature = "dotlottie")]
pub(crate) mod manifest;
mod prim;
mod property;
mod reader;
mod shape;
mod text;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::{self, Write as _};

use crate::error::Error;
use crate::model::{Asset, Composition, Layer, Shape, SlotRef, Vec2};
use crate::options::{Limit, LoadOptions};
use crate::report::{Feature, FeatureReport, WarningKind};
use reader::{Kind, ReadError, Reader, Result};

pub(crate) use composition::RawRoot;

/// Parses and validates a JSON Lottie file.
pub fn parse(input: &[u8], options: &LoadOptions) -> core::result::Result<Composition, Error> {
    if input.len() > options.max_input_bytes {
        return Err(Error::LimitExceeded {
            limit: Limit::InputBytes,
            max: options.max_input_bytes as u64,
            offset: Some(options.max_input_bytes),
            path: String::new(),
        });
    }
    parse_unbounded(input, options)
}

/// [`parse`] without the input size check: for JSON taken out of a container, whose size was
/// bounded by [`LoadOptions::max_decompressed_bytes`] while it was decompressed.
pub(crate) fn parse_unbounded(
    input: &[u8],
    options: &LoadOptions,
) -> core::result::Result<Composition, Error> {
    read_document::<RawRoot, _>(input, options, crate::validate::finish)
}

/// Reads a whole JSON document as a `T`, then hands it with the context to `finish`. Errors
/// get the same offsets and paths whatever `T` is (PD3).
pub(crate) fn read_document<T: Read, U>(
    input: &[u8],
    options: &LoadOptions,
    finish: impl FnOnce(Ctx, T) -> core::result::Result<U, Error>,
) -> core::result::Result<U, Error> {
    let (body, skipped) = strip_bom(input);
    let mut cx = Ctx::new(*options);
    // The whole input is checked for UTF-8 once, so the reader can hand out string slices
    // without checking each again. Invalid bytes are replaced with `?` (one byte for one, so
    // offsets in errors stay exact) and reported, as browsers decode such files with
    // replacement characters and lottie-web plays them.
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
    let mut r = Reader::new(text);
    let root_start = r.value_start();
    let result = at(&mut cx, root_start, |cx| read::<T>(cx, &mut r)).and_then(|root| {
        r.end()?;
        Ok(root)
    });
    match result {
        Ok(root) => finish(cx, root),
        Err(e) => Err(error(&mut cx, e, root_start, r.offset(), skipped)),
    }
}

/// The [`Error`] for a failed read. `skipped` is the length of a byte order mark taken off the
/// front of the input, which every offset counts.
#[cold]
fn error(cx: &mut Ctx, e: ReadError, root_start: usize, at: usize, skipped: usize) -> Error {
    match e {
        ReadError::Stored => match cx.error.take() {
            Some(mut e) => {
                let at = e.offset().unwrap_or(root_start).saturating_add(skipped);
                e.set_offset(at);
                e
            }
            // Every `Stored` comes from `Ctx::fail`; this would be a parser bug.
            None => Error::Syntax {
                offset: at.saturating_add(skipped),
                path: cx.path_string(),
                message: "lottier error".into(),
            },
        },
        ReadError::Syntax { offset, message } => Error::Syntax {
            offset: offset.saturating_add(skipped),
            path: cx.path_string(),
            message: message.into(),
        },
        ReadError::Type {
            offset,
            message,
            found,
        } => Error::Invalid {
            offset: Some(offset.saturating_add(skipped)),
            path: cx.path_string(),
            message: alloc::format!("{message}, found {}", found.name()),
        },
    }
}

/// The input without a UTF-8 byte order mark, and the number of bytes taken off. A BOM is not
/// JSON, but some exporters write one.
pub(crate) fn strip_bom(input: &[u8]) -> (&[u8], usize) {
    match input.strip_prefix(b"\xEF\xBB\xBF") {
        Some(rest) => (rest, 3),
        None => (input, 0),
    }
}

/// Copies `bytes` with every byte that is not part of valid UTF-8 replaced by `?`; also returns
/// the number of invalid sequences.
pub(crate) fn repair_utf8(bytes: &[u8]) -> (Vec<u8>, usize) {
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

/// Per-layer references, resolved after parsing (`crate::validate`).
#[derive(Debug, Default)]
pub(crate) struct LayerLinks {
    pub ind: Option<i64>,
    pub parent: Option<i64>,
    pub ref_id: Option<String>,
    pub matte_mode: i64,
    pub matte_parent: Option<i64>,
    /// The layer list, as an index into `Links::lists`.
    pub list: usize,
    /// The layer's index in the file's array.
    pub index: usize,
}

/// The references of every layer, parallel to `Ctx::layers`.
#[derive(Debug, Default)]
pub(crate) struct Links {
    pub layers: Vec<LayerLinks>,
    /// The JSON path of each layer list. A layer's own path is only written out when a warning
    /// or an error needs it.
    pub lists: Vec<String>,
}

impl Links {
    /// The JSON path of layer `i`.
    pub fn path(&self, i: usize) -> String {
        let Some(l) = self.layers.get(i) else {
            return String::new();
        };
        let list = self.lists.get(l.list).map_or("", String::as_str);
        alloc::format!("{list}[{}]", l.index)
    }
}

/// State shared by every reader during one parse.
pub(crate) struct Ctx {
    pub opts: LoadOptions,
    pub layers: Vec<Layer>,
    pub links: Links,
    pub shapes: Vec<Shape>,
    pub assets: Vec<Asset>,
    pub points: Vec<Vec2>,
    pub gradient_data: Vec<f32>,
    /// The text of every [`Name`](crate::model::Name).
    pub names: String,
    pub slot_refs: Vec<SlotRef>,
    pub report: FeatureReport,
    /// Colours are stored as 0–255 (exporter versions before 4.1.9, as lottie-web assumes).
    pub legacy_colors: bool,
    /// Current shape group / effect group nesting.
    pub depth: usize,
    path: Vec<Seg>,
    /// The error behind a [`ReadError::Stored`].
    error: Option<Error>,
    n_layers: usize,
    n_shapes: usize,
    n_keyframes: usize,
    n_points: usize,
    n_masks: usize,
    n_effects: usize,
    /// Reused buffers for the vertex, in-tangent and out-tangent arrays of one bezier.
    pub scratch: [Vec<Vec2>; 3],
    /// The items read so far of every shape list being read, innermost list last. One buffer for
    /// all nesting levels, so a list does not allocate.
    pub shape_stack: Vec<Shape>,
}

impl Ctx {
    fn new(opts: LoadOptions) -> Self {
        Self {
            opts,
            layers: Vec::new(),
            links: Links::default(),
            shapes: Vec::new(),
            assets: Vec::new(),
            points: Vec::new(),
            gradient_data: Vec::new(),
            names: String::new(),
            slot_refs: Vec::new(),
            report: FeatureReport::default(),
            legacy_colors: false,
            depth: 0,
            // Deeper than nearly every file goes.
            path: Vec::with_capacity(16),
            error: None,
            n_layers: 0,
            n_shapes: 0,
            n_keyframes: 0,
            n_points: 0,
            n_masks: 0,
            n_effects: 0,
            scratch: [Vec::new(), Vec::new(), Vec::new()],
            shape_stack: Vec::new(),
        }
    }

    /// Records a structured error (without an offset: the value being read gives it one as
    /// the error leaves it, see [`place`]) and returns the [`ReadError`] that carries it out.
    pub fn fail(&mut self, error: Error) -> ReadError {
        self.error = Some(error);
        ReadError::Stored
    }

    pub fn invalid(&mut self, message: impl Into<String>) -> ReadError {
        let path = self.path_string();
        self.fail(Error::Invalid {
            offset: None,
            path,
            message: message.into(),
        })
    }

    pub fn limit(&mut self, limit: Limit) -> ReadError {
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
    pub fn count(&mut self, limit: Limit, n: usize) -> Result<()> {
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

    /// Counts a non-empty expression (`x`).
    pub fn expression(&mut self) {
        self.feature(Feature::Expressions);
        self.report.expression_count = self.report.expression_count.saturating_add(1);
    }

    pub fn path_string(&self) -> String {
        format_path(&self.path)
    }

    pub fn push_key(&mut self, key: &str) {
        self.path.push(Seg::Key(Key::new(key)));
    }

    pub fn push_index(&mut self, i: usize) {
        self.path
            .push(Seg::Index(u32::try_from(i).unwrap_or(u32::MAX)));
    }

    pub fn pop(&mut self) {
        self.path.pop();
    }

    /// Enters a nested shape group or effect group.
    pub fn enter(&mut self) -> Result<()> {
        self.depth += 1;
        if self.depth > self.opts.max_nesting_depth {
            return Err(self.limit(Limit::NestingDepth));
        }
        Ok(())
    }

    pub fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }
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

/// An object key, copied into a small inline buffer so the JSON path never allocates.
#[derive(Clone, Copy)]
pub(crate) struct Key {
    buf: [u8; 23],
    len: u8,
}

impl Key {
    pub const CAP: usize = 23;

    #[inline]
    fn new(s: &str) -> Self {
        let mut buf = [0; Self::CAP];
        let n = s.len().min(Self::CAP);
        // Most keys are one or two bytes: put together in a register, without a `memcpy` call.
        if n <= 8 {
            let word = s.bytes().rev().fold(0, |w, b| w << 8 | u64::from(b));
            if let Some(dst) = buf.first_chunk_mut() {
                *dst = word.to_le_bytes();
            }
            return Self { buf, len: n as u8 };
        }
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

/// Something the parser reads from a JSON value, with access to the context.
pub(crate) trait Read: Sized {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self>;
}

/// Reads a `T`.
pub(crate) fn read<T: Read>(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<T> {
    T::read(cx, r)
}

/// Gives a stored error the offset `start`, where the value being read starts, unless a value
/// inside it already did (PD3). Syntax and wrong-type errors carry their own offsets.
#[cold]
pub(crate) fn place(cx: &mut Ctx, e: &ReadError, start: usize) {
    if let ReadError::Stored = e
        && let Some(err) = cx.error.as_mut()
        && err.offset().is_none()
    {
        err.set_offset(start);
    }
}

/// Runs `f` on the value starting at `start`, placing a stored error at `start` (see [`place`];
/// [`at!`] does the same without a closure).
#[inline]
pub(crate) fn at<T>(
    cx: &mut Ctx,
    start: usize,
    f: impl FnOnce(&mut Ctx) -> Result<T>,
) -> Result<T> {
    f(cx).inspect_err(|e| place(cx, e, start))
}

/// Calls `f` for each key of an object (the reader is at it), with the key on the JSON path.
/// `f` must read or skip the value. A key longer than [`Key::CAP`] is handed to `f` as `"\u{1}"`,
/// which matches no known key.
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

/// Calls `f` for each element of an array (the reader is at it), with its index on the JSON
/// path.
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

/// Skips the remaining elements of an array the reader is inside.
pub(crate) fn skip_rest(r: &mut Reader<'_>, mut first: bool) -> Result<()> {
    while r.next_element(&mut first)? {
        r.skip()?;
    }
    Ok(())
}

/// Fails with "`what`, found …" unless the next value is an object.
pub(crate) fn expect_object(r: &mut Reader<'_>, what: &'static str) -> Result<()> {
    if r.kind()? == Kind::Object {
        Ok(())
    } else {
        Err(r.wrong_type(what))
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

/// An object read as `T`; any other value is skipped (`None`).
pub(crate) struct ObjectOrSkip<T>(pub Option<T>);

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
pub(crate) struct OneOrMany<T>(pub Vec<T>);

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
