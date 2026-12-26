//! A hand-written pull reader for JSON (ADR 0008).
//!
//! It reads the already UTF-8-checked input as bytes: every position is a byte offset, keys and
//! strings without escapes are slices of the input, and numbers are read straight to their
//! value without going through a visitor. Nothing panics: every failure is a [`ReadError`].
//!
//! Syntax errors keep serde_json's wording (planning-parser.md, PD3), so the switch from it
//! changed nothing users see. The messages: "EOF while parsing a value", "EOF while parsing a
//! string", "EOF while parsing a list", "EOF while parsing an object", "expected value",
//! "expected ident", "expected `,` or `]`", "expected `,` or `}`", "expected `:`", "key must be
//! a string", "trailing comma", "trailing characters", "invalid number", "number out of range",
//! "invalid escape", "invalid unicode code point", "lone leading surrogate in hex escape", the
//! control-character message ([`CONTROL`]) and "recursion limit exceeded" (see [`MAX_DEPTH`]);
//! also "invalid UTF-8" from the parser. Any other syntax message ("bad string", "unbalanced
//! containers"…) would mean a bug in the parser. `tests/reader.rs` checks this list on about
//! 10,000 malformed inputs.

use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use super::prim::Numbers;
use crate::model::Vec2;

/// Arrays and objects the parser descends into may nest 127 deep; the 128th is an error, as
/// serde_json's recursion limit. It keeps the parser's recursion off the end of the stack.
/// Skipped values are walked without recursion and have no depth limit (as serde_json's
/// `ignore_value`).
const MAX_DEPTH: u32 = 128;

/// Plain bytes read one at a time before a string counts as long (see `plain_run`).
const LONG_STRING: usize = 16;

/// How far [`Reader::next_key_only`] looks for the end of a key before leaving it to
/// [`Reader::string`].
const SHORT_KEY: usize = 16;

/// serde_json's wording for a control character in a string (the reader keeps its syntax
/// messages, PD3).
const CONTROL: &str = "control character (\\u0000-\\u001F) found while parsing a string";

/// Whether a byte ends a plain run inside a string: `"`, `\` and control characters.
#[inline]
fn string_stop(b: u8) -> bool {
    (b == b'"') | (b == b'\\') | (b < 0x20)
}

/// Where the plain run of string bytes starting at `i` ends: the index of the first `"`, `\`
/// or control character, or the end of the input. Checks 32 bytes per step without an early exit
/// inside the step, which the compiler turns into SIMD compares. (Checking a chunk at a time comes
/// from gjson.rs, MIT, see THIRD_PARTY.md.) Called only for long strings (base64 images,
/// expressions): short keys and names stay in the callers' byte loops.
fn plain_run(b: &[u8], i: usize) -> usize {
    let rest = b.get(i..).unwrap_or_default();
    let mut at = i;
    for chunk in rest.as_chunks::<32>().0 {
        if chunk.iter().fold(false, |stop, &c| stop | string_stop(c)) {
            break;
        }
        at += 32;
    }
    let tail = b.get(at..).unwrap_or_default();
    at + tail
        .iter()
        .position(|&c| string_stop(c))
        .unwrap_or(tail.len())
}

/// Why reading failed.
#[derive(Debug)]
pub(crate) enum ReadError {
    /// Malformed JSON at a byte offset.
    Syntax {
        offset: usize,
        message: &'static str,
    },
    /// A value of the wrong type, at the byte offset where it starts.
    Type {
        offset: usize,
        message: &'static str,
        /// What was found instead. (A `Kind`, not a string, keeps `ReadError` at 32 bytes:
        /// every `Result` in the reader carries it.)
        found: Kind,
    },
    /// The error is stored in the parse context (`Ctx::fail`).
    Stored,
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax { offset, message } => write!(f, "{message} at byte {offset}"),
            Self::Type {
                offset,
                message,
                found,
            } => write!(f, "{message}, found {} at byte {offset}", found.name()),
            Self::Stored => f.write_str("lottier error"),
        }
    }
}

impl core::error::Error for ReadError {}

pub(crate) type Result<T> = core::result::Result<T, ReadError>;

/// A JSON number as written: integers that fit are kept exact, as serde_json does.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Num {
    Int(i64),
    UInt(u64),
    Float(f64),
}

impl Num {
    /// Rounded to an `f32`; infinite if it does not fit.
    pub fn to_f32(self) -> f32 {
        match self {
            Self::Int(v) => v as f32,
            Self::UInt(v) => v as f32,
            Self::Float(v) => v as f32,
        }
    }
}

/// The kind of the next value, from its first byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Object,
    Array,
    String,
    Number,
    Bool,
    Null,
}

impl Kind {
    /// For messages: "expected X, found a string".
    pub fn name(self) -> &'static str {
        match self {
            Self::Object => "an object",
            Self::Array => "an array",
            Self::String => "a string",
            Self::Number => "a number",
            Self::Bool => "a boolean",
            Self::Null => "null",
        }
    }
}

pub(crate) struct Reader<'a> {
    text: &'a str,
    pos: usize,
    /// Arrays and objects entered with `begin_array` / `begin_object` and not yet closed.
    depth: u32,
}

impl<'a> Reader<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            pos: 0,
            depth: 0,
        }
    }

    fn bytes(&self) -> &'a [u8] {
        self.text.as_bytes()
    }

    pub fn offset(&self) -> usize {
        self.pos
    }

    #[cold]
    pub fn syntax(&self, message: &'static str) -> ReadError {
        ReadError::Syntax {
            offset: self.pos,
            message,
        }
    }

    /// A wrong-type error for the value the reader is at (callers have peeked it). A scalar
    /// that is not even valid JSON (`tru`, `1.`, an unterminated string) is a syntax error
    /// instead, as serde_json reads a scalar before judging its type. Containers are judged
    /// by their first byte, as serde_json does, without looking inside.
    #[cold]
    pub fn wrong_type(&self, message: &'static str) -> ReadError {
        if !matches!(self.byte(), Some(b'{' | b'[')) {
            let mut probe = Reader {
                text: self.text,
                pos: self.pos,
                depth: 0,
            };
            // Numbers through `number`, which also rejects values too large for an `f64`.
            let checked = if matches!(self.byte(), Some(b'-' | b'0'..=b'9')) {
                probe.number().map(|_| ())
            } else {
                probe.skip()
            };
            if let Err(e @ ReadError::Syntax { .. }) = checked {
                return e;
            }
        }
        let found = match self.byte() {
            Some(b'{') => Kind::Object,
            Some(b'[') => Kind::Array,
            Some(b'"') => Kind::String,
            Some(b'-' | b'0'..=b'9') => Kind::Number,
            Some(b't' | b'f') => Kind::Bool,
            _ => Kind::Null,
        };
        ReadError::Type {
            offset: self.pos,
            message,
            found,
        }
    }

    /// Where the next value starts (after whitespace).
    #[inline]
    pub fn value_start(&mut self) -> usize {
        self.skip_ws();
        self.pos
    }

    #[inline]
    fn byte(&self) -> Option<u8> {
        self.bytes().get(self.pos).copied()
    }

    #[inline]
    fn skip_ws(&mut self) {
        while let Some(b' ' | b'\n' | b'\r' | b'\t') = self.byte() {
            self.pos += 1;
        }
    }

    /// Skips whitespace and returns the next byte without consuming it.
    #[inline]
    pub fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.byte()
    }

    /// The kind of the next value.
    #[inline]
    pub fn kind(&mut self) -> Result<Kind> {
        match self.peek() {
            Some(b'{') => Ok(Kind::Object),
            Some(b'[') => Ok(Kind::Array),
            Some(b'"') => Ok(Kind::String),
            Some(b'-' | b'0'..=b'9') => Ok(Kind::Number),
            Some(b't' | b'f') => Ok(Kind::Bool),
            Some(b'n') => Ok(Kind::Null),
            Some(_) => Err(self.not_a_value()),
            None => Err(self.syntax("EOF while parsing a value")),
        }
    }

    /// No value starts here: "trailing comma" for `,]` and `,}` (which `next_element` lets
    /// through to here), otherwise "expected value".
    #[cold]
    fn not_a_value(&self) -> ReadError {
        let before = self.bytes().get(..self.pos).unwrap_or_default();
        let prev = before
            .iter()
            .rev()
            .find(|b| !matches!(b, b' ' | b'\n' | b'\r' | b'\t'));
        if matches!(self.byte(), Some(b']' | b'}')) && prev == Some(&b',') {
            self.syntax("trailing comma")
        } else {
            self.syntax("expected value")
        }
    }

    fn expect(&mut self, b: u8, message: &'static str) -> Result<()> {
        if self.peek() == Some(b) {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.syntax(message))
        }
    }

    fn literal(&mut self, word: &'static [u8]) -> Result<()> {
        let end = self.pos.saturating_add(word.len());
        if self.bytes().get(self.pos..end) == Some(word) {
            self.pos = end;
            return Ok(());
        }
        // Point at the first byte that differs, as serde_json does.
        for &want in word {
            match self.byte() {
                Some(b) if b == want => self.pos += 1,
                Some(_) => return Err(self.syntax("expected ident")),
                None => return Err(self.syntax("EOF while parsing a value")),
            }
        }
        Err(self.syntax("expected ident"))
    }

    pub fn null(&mut self) -> Result<()> {
        self.skip_ws();
        self.literal(b"null")
    }

    pub fn bool(&mut self) -> Result<bool> {
        match self.peek() {
            Some(b't') => self.literal(b"true").map(|()| true),
            Some(b'f') => self.literal(b"false").map(|()| false),
            _ => Err(self.wrong_type("expected a boolean")),
        }
    }

    /// Counts one more open container; fails at the depth limit, at its opening bracket.
    #[inline]
    fn descend(&mut self) -> Result<()> {
        if self.depth + 1 >= MAX_DEPTH {
            return Err(self.syntax("recursion limit exceeded"));
        }
        self.depth += 1;
        Ok(())
    }

    /// Starts an object; read its keys with [`Reader::next_key_only`].
    #[inline]
    pub fn begin_object(&mut self) -> Result<()> {
        if self.peek() != Some(b'{') {
            return Err(self.syntax("expected `{`"));
        }
        self.descend()?;
        self.pos += 1;
        Ok(())
    }

    /// The next key of an object and its `:`, or `None` at its end. `first` must start `true`.
    /// (The parser uses [`Reader::next_key_only`]; this is for the offset checks.)
    #[cfg(any(test, feature = "test-support"))]
    pub fn next_key(&mut self, first: &mut bool) -> Result<Option<Cow<'a, str>>> {
        let key = self.next_key_only(first)?;
        if key.is_some() {
            self.colon()?;
        }
        Ok(key)
    }

    /// As `Reader::next_key` (tests only) but leaves the `:` to [`Reader::colon`], so the
    /// caller can put the key on the JSON path first (a missing `:` then reports the key, as
    /// serde_json does).
    #[inline]
    pub fn next_key_only(&mut self, first: &mut bool) -> Result<Option<Cow<'a, str>>> {
        // Same checks and messages as serde_json's `MapAccess`.
        match self.peek() {
            Some(b'}') => {
                self.pos += 1;
                self.depth = self.depth.saturating_sub(1);
                return Ok(None);
            }
            Some(b',') if !*first => {
                self.pos += 1;
                match self.peek() {
                    Some(b'"') => {}
                    Some(b'}') => return Err(self.syntax("trailing comma")),
                    Some(_) => return Err(self.syntax("key must be a string")),
                    None => return Err(self.syntax("EOF while parsing a value")),
                }
            }
            Some(b'"') if *first => {}
            Some(_) if *first => return Err(self.syntax("key must be a string")),
            Some(_) => return Err(self.syntax("expected `,` or `}`")),
            None => return Err(self.syntax("EOF while parsing an object")),
        }
        *first = false;
        // Short plain keys, nearly all of them, are scanned here; `string` reads the rest and
        // reports errors.
        let start = self.pos + 1;
        let rest = self.bytes().get(start..).unwrap_or_default();
        if let Some(n) = rest.iter().take(SHORT_KEY).position(|&c| string_stop(c))
            && rest.get(n) == Some(&b'"')
            && let Some(key) = self.text.get(start..start + n)
        {
            self.pos = start + n + 1;
            return Ok(Some(Cow::Borrowed(key)));
        }
        self.string().map(Some)
    }

    /// The `:` after a key read with [`Reader::next_key_only`]; returns where the value starts.
    #[inline]
    pub fn colon(&mut self) -> Result<usize> {
        match self.peek() {
            Some(b':') => {
                self.pos += 1;
                self.skip_ws();
                Ok(self.pos)
            }
            Some(_) => Err(self.syntax("expected `:`")),
            None => Err(self.syntax("EOF while parsing an object")),
        }
    }

    /// Starts an array; read its elements with [`Reader::next_element`].
    #[inline]
    pub fn begin_array(&mut self) -> Result<()> {
        if self.peek() != Some(b'[') {
            return Err(self.syntax("expected `[`"));
        }
        self.descend()?;
        self.pos += 1;
        Ok(())
    }

    /// Whether another element follows (the reader is then at it). `first` must start `true`.
    #[inline]
    pub fn next_element(&mut self, first: &mut bool) -> Result<bool> {
        match self.peek() {
            Some(b']') => {
                self.pos += 1;
                self.depth = self.depth.saturating_sub(1);
                Ok(false)
            }
            // A `]` right after the `,` is reported by `kind` (as "trailing comma"), so the
            // common path does not peek twice.
            Some(b',') if !*first => {
                self.pos += 1;
                Ok(true)
            }
            Some(_) if *first => {
                *first = false;
                Ok(true)
            }
            Some(_) => Err(self.syntax("expected `,` or `]`")),
            None => Err(self.syntax("EOF while parsing a list")),
        }
    }

    /// A string; borrowed from the input when it has no escapes.
    pub fn string(&mut self) -> Result<Cow<'a, str>> {
        self.expect(b'"', "expected a string")?;
        let start = self.pos;
        loop {
            match self.byte() {
                Some(b'"') => {
                    let s = self
                        .text
                        .get(start..self.pos)
                        .ok_or_else(|| self.syntax("bad string"))?;
                    self.pos += 1;
                    return Ok(Cow::Borrowed(s));
                }
                Some(b'\\') => return self.escaped_string(start).map(Cow::Owned),
                Some(0..0x20) => return Err(self.syntax(CONTROL)),
                Some(_) => {
                    self.pos += 1;
                    if self.pos - start == LONG_STRING {
                        self.pos = plain_run(self.bytes(), self.pos);
                    }
                }
                None => return Err(self.syntax("EOF while parsing a string")),
            }
        }
    }

    /// The rest of a string that has escapes, from `start` (just after the opening quote).
    fn escaped_string(&mut self, start: usize) -> Result<String> {
        let mut out = String::from(self.text.get(start..self.pos).unwrap_or_default());
        loop {
            let run = self.pos;
            self.pos = plain_run(self.bytes(), self.pos);
            out.push_str(
                self.text
                    .get(run..self.pos)
                    .ok_or_else(|| self.syntax("bad string"))?,
            );
            match self.byte() {
                Some(b'"') => {
                    self.pos += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.pos += 1;
                    let c = self.escape()?;
                    out.push(c);
                }
                Some(_) => return Err(self.syntax(CONTROL)),
                None => return Err(self.syntax("EOF while parsing a string")),
            }
        }
    }

    /// Reads a string like [`Reader::string`] (same errors) but only says whether it is blank:
    /// empty or all whitespace. For expressions, which are long, full of escapes and not kept.
    pub fn blank_string(&mut self) -> Result<bool> {
        self.expect(b'"', "expected a string")?;
        let mut blank = true;
        loop {
            let run = self.pos;
            self.pos = plain_run(self.bytes(), self.pos);
            if blank {
                blank = self
                    .text
                    .get(run..self.pos)
                    .ok_or_else(|| self.syntax("bad string"))?
                    .trim_start()
                    .is_empty();
            }
            match self.byte() {
                Some(b'"') => {
                    self.pos += 1;
                    return Ok(blank);
                }
                Some(b'\\') => {
                    self.pos += 1;
                    blank &= self.escape()?.is_whitespace();
                }
                Some(_) => return Err(self.syntax(CONTROL)),
                None => return Err(self.syntax("EOF while parsing a string")),
            }
        }
    }

    /// The character an escape stands for; the reader is just after the `\\`.
    #[inline]
    fn escape(&mut self) -> Result<char> {
        let c = match self.byte() {
            Some(b'"') => '"',
            Some(b'\\') => '\\',
            Some(b'/') => '/',
            Some(b'b') => '\u{8}',
            Some(b'f') => '\u{c}',
            Some(b'n') => '\n',
            Some(b'r') => '\r',
            Some(b't') => '\t',
            Some(b'u') => {
                self.pos += 1;
                return self.unicode_escape();
            }
            _ => return Err(self.syntax("invalid escape")),
        };
        self.pos += 1;
        Ok(c)
    }

    fn hex4(&mut self) -> Result<u32> {
        let mut v = 0u32;
        for _ in 0..4 {
            let d = self
                .byte()
                .and_then(|b| char::from(b).to_digit(16))
                .ok_or_else(|| self.syntax("invalid escape"))?;
            v = v * 16 + d;
            self.pos += 1;
        }
        Ok(v)
    }

    /// `XXXX` after `\u`, with a following `\uXXXX` for a surrogate pair.
    fn unicode_escape(&mut self) -> Result<char> {
        let hi = self.hex4()?;
        let code = if (0xD800..0xDC00).contains(&hi) {
            let end = self.pos.saturating_add(2);
            if self.bytes().get(self.pos..end) != Some(b"\\u") {
                return Err(self.syntax("lone leading surrogate in hex escape"));
            }
            self.pos = end;
            let lo = self.hex4()?;
            if !(0xDC00..0xE000).contains(&lo) {
                return Err(self.syntax("lone leading surrogate in hex escape"));
            }
            0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
        } else {
            hi
        };
        char::from_u32(code).ok_or_else(|| self.syntax("invalid unicode code point"))
    }

    /// Scans a number and returns its text and whether it is an integer.
    fn number_text(&mut self) -> Result<(&'a str, bool)> {
        self.skip_ws();
        let start = self.pos;
        let b = self.bytes();
        let digits = |mut i: usize| {
            while let Some(b'0'..=b'9') = b.get(i) {
                i += 1;
            }
            i
        };
        let mut i = start;
        if b.get(i) == Some(&b'-') {
            i += 1;
        }
        match b.get(i) {
            Some(b'0') => {
                i += 1;
                // `01`: a leading zero followed by a digit (serde_json's "invalid number").
                if let Some(b'0'..=b'9') = b.get(i) {
                    self.pos = i;
                    return Err(self.syntax("invalid number"));
                }
            }
            Some(b'1'..=b'9') => i = digits(i + 1),
            _ => {
                self.pos = i;
                return Err(self.syntax("invalid number"));
            }
        }
        let mut integer = true;
        if b.get(i) == Some(&b'.') {
            integer = false;
            let j = digits(i + 1);
            if j == i + 1 {
                self.pos = j;
                return Err(self.no_digits());
            }
            i = j;
        }
        if let Some(b'e' | b'E') = b.get(i) {
            integer = false;
            i += 1;
            if let Some(b'+' | b'-') = b.get(i) {
                i += 1;
            }
            let j = digits(i);
            if j == i {
                self.pos = j;
                return Err(self.no_digits());
            }
            i = j;
        }
        self.pos = i;
        let text = self
            .text
            .get(start..i)
            .ok_or_else(|| self.syntax("invalid number"))?;
        Ok((text, integer))
    }

    /// No digit after `.` or the exponent: serde_json's message, which differs at the end.
    fn no_digits(&self) -> ReadError {
        if self.byte().is_none() {
            self.syntax("EOF while parsing a value")
        } else {
            self.syntax("invalid number")
        }
    }

    /// A number, read straight to its value in one pass over its digits.
    pub fn number(&mut self) -> Result<Num> {
        self.skip_ws();
        let start = self.pos;
        let b = self.bytes();
        let mut i = start;
        let neg = b.get(i) == Some(&b'-');
        if neg {
            i += 1;
        }
        // Up to 19 digits always fit in a u64; past that the value comes from the text.
        let mut mant = 0u64;
        let mut ndigits = 0u32;
        let mut scale = 0i32;
        match b.get(i) {
            Some(b'0') => {
                i += 1;
                // `01`: a leading zero followed by a digit (serde_json's "invalid number").
                if let Some(b'0'..=b'9') = b.get(i) {
                    self.pos = i;
                    return Err(self.syntax("invalid number"));
                }
            }
            Some(b'1'..=b'9') => {
                while let Some(&c @ b'0'..=b'9') = b.get(i) {
                    if ndigits < 19 {
                        mant = mant * 10 + u64::from(c - b'0');
                    }
                    ndigits += 1;
                    i += 1;
                }
            }
            _ => {
                self.pos = i;
                return Err(self.syntax("invalid number"));
            }
        }
        let mut integer = true;
        if b.get(i) == Some(&b'.') {
            integer = false;
            i += 1;
            let first = i;
            while let Some(&c @ b'0'..=b'9') = b.get(i) {
                if ndigits < 19 {
                    mant = mant * 10 + u64::from(c - b'0');
                    scale -= 1;
                }
                ndigits += 1;
                i += 1;
            }
            if i == first {
                self.pos = i;
                return Err(self.no_digits());
            }
        }
        let mut exp = 0i32;
        if let Some(b'e' | b'E') = b.get(i) {
            integer = false;
            i += 1;
            let eneg = match b.get(i) {
                Some(b'-') => {
                    i += 1;
                    true
                }
                Some(b'+') => {
                    i += 1;
                    false
                }
                _ => false,
            };
            let first = i;
            while let Some(&c @ b'0'..=b'9') = b.get(i) {
                exp = exp.saturating_mul(10).saturating_add(i32::from(c - b'0'));
                i += 1;
            }
            if i == first {
                self.pos = i;
                return Err(self.no_digits());
            }
            if eneg {
                exp = -exp;
            }
        }
        self.pos = i;
        let exact = ndigits <= 19;
        let text = self.text.get(start..i).unwrap_or("0");
        if integer {
            // serde_json reads `-0` as the float -0.0.
            if exact && neg && mant == 0 {
                return Ok(Num::Float(-0.0));
            }
            if exact && !neg {
                return Ok(Num::UInt(mant));
            }
            if exact && let Ok(v) = i64::try_from(mant) {
                return Ok(Num::Int(-v));
            }
            if let Ok(v) = text.parse::<i64>() {
                return Ok(Num::Int(v));
            }
            if let Ok(v) = text.parse::<u64>() {
                return Ok(Num::UInt(v));
            }
        }
        // A significand below 2^53 is exact in an `f64`; with an exact power of ten, one
        // operation gives the correctly rounded value. Otherwise use the full algorithm.
        let e = scale.saturating_add(exp);
        if exact
            && mant < 1 << 53
            && let Some(&p) = POW10.get(e.unsigned_abs() as usize)
        {
            let v = if e >= 0 {
                mant as f64 * p
            } else {
                mant as f64 / p
            };
            return Ok(Num::Float(if neg { -v } else { v }));
        }
        // The text has its sign. serde_json rejects numbers too large for an `f64`.
        let v: f64 = text.parse().unwrap_or(f64::NAN);
        if v.is_infinite() {
            self.pos = start;
            return Err(self.syntax("number out of range"));
        }
        Ok(Num::Float(v))
    }

    /// Reads a short plain number (the reader is at it) straight to an `f32`: no exponent, at most
    /// 9 digits, a significand below 2^24. That is nearly every number in a Lottie file. Otherwise
    /// reads nothing and returns `None`: use [`Reader::number`], which also reports errors.
    ///
    /// The value is the one `number` gives, converted to `f32`. Multiplying by an inexact power
    /// of ten instead of dividing can change the last bit of the `f64`, but not the `f32` it
    /// rounds to: a quotient with a significand below 2^24 is never halfway between two `f32`s,
    /// and never within that error of halfway. (Test: `short_numbers_match_number`.)
    #[inline]
    pub fn short_f32(&mut self) -> Option<f32> {
        let (v, end) = short_f32_at(self.bytes(), self.pos)?;
        self.pos = end;
        Some(v)
    }

    /// Reads points written as plain `[number, number]` pairs, with the commas between them, for as
    /// long as they come and `out` holds fewer than `max`. The reader is inside an array of
    /// points, with `first` as for [`Reader::next_element`]; it stops where `next_element` takes
    /// over: at the end of the array, or before a point (and its comma) that is anything else,
    /// malformed or too large for an `f32`.
    ///
    /// One loop over a local position, because paths are long runs of such pairs.
    pub fn plain_points(&mut self, first: &mut bool, max: usize, out: &mut Vec<Vec2>) {
        if self.depth + 1 >= MAX_DEPTH {
            return;
        }
        let b = self.bytes();
        while out.len() < max {
            let mut i = after_ws(b, self.pos);
            if !*first {
                if b.get(i) != Some(&b',') {
                    return;
                }
                i = after_ws(b, i + 1);
            }
            let Some((point, end)) = self.plain_point(i) else {
                return;
            };
            out.push(point);
            self.pos = end;
            *first = false;
        }
    }

    /// The point `[number, number]` at `i`, and where it ends.
    #[inline]
    fn plain_point(&self, i: usize) -> Option<(Vec2, usize)> {
        let b = self.bytes();
        if b.get(i) != Some(&b'[') {
            return None;
        }
        let (x, i) = self.finite_f32(after_ws(b, i + 1))?;
        let i = after_ws(b, i);
        if b.get(i) != Some(&b',') {
            return None;
        }
        let (y, i) = self.finite_f32(after_ws(b, i + 1))?;
        let i = after_ws(b, i);
        (b.get(i) == Some(&b']')).then_some((Vec2::new(x, y), i + 1))
    }

    /// The number at `i` as an `f32`, and where it ends; `None` if there is none, it is malformed
    /// or it does not fit.
    #[inline]
    fn finite_f32(&self, i: usize) -> Option<(f32, usize)> {
        if let Some(short) = short_f32_at(self.bytes(), i) {
            return Some(short);
        }
        let mut r = Reader {
            text: self.text,
            pos: i,
            depth: 0,
        };
        let v = r.number().ok()?.to_f32();
        v.is_finite().then_some((v, r.pos))
    }

    /// Reads a static property made of plain numbers in one step: an object with only `k` (a short
    /// number, or an array of one to four), `a`, `ix` and `l` (short numbers). Nearly every static
    /// property is written like this. Otherwise reads nothing and returns `None`.
    ///
    /// No key is put on the JSON path, which nothing needs because nothing can fail here.
    #[inline]
    pub fn plain_property(&mut self) -> Option<Numbers> {
        let mut k = None;
        let mut i = self.plain_object()?;
        loop {
            let (key, value) = self.plain_key(i)?;
            i = match key {
                b"k" if k.is_none() => {
                    let (n, end) = self.plain_numbers(value)?;
                    k = Some(n);
                    end
                }
                b"a" | b"ix" | b"l" => short_f32_at(self.bytes(), value)?.1,
                _ => return None,
            };
            let (more, end) = self.plain_next(i)?;
            i = end;
            if !more {
                let k = k?;
                self.pos = i;
                return Some(k);
            }
        }
    }

    /// Reads an easing handle made of plain numbers, as [`Reader::plain_property`] does: `x` and
    /// `y`, each a short number or an array of one to four.
    #[inline]
    pub fn plain_handle(&mut self) -> Option<(Numbers, Numbers)> {
        let i = self.plain_object()?;
        let (b"x", i) = self.plain_key(i)? else {
            return None;
        };
        let (x, i) = self.plain_numbers(i)?;
        let (true, i) = self.plain_next(i)? else {
            return None;
        };
        let (b"y", i) = self.plain_key(i)? else {
            return None;
        };
        let (y, i) = self.plain_numbers(i)?;
        let (false, i) = self.plain_next(i)? else {
            return None;
        };
        self.pos = i;
        Some((x, y))
    }

    /// The position after the `{` the reader is at, if an object with an array in it is within the
    /// depth limit (`descend` reports it otherwise).
    #[inline]
    fn plain_object(&self) -> Option<usize> {
        (self.byte() == Some(b'{') && self.depth + 2 < MAX_DEPTH).then_some(self.pos + 1)
    }

    /// A key of one or two bytes at `i`, and where its value starts.
    #[inline]
    fn plain_key(&self, i: usize) -> Option<(&'a [u8], usize)> {
        let b = self.bytes();
        let i = after_ws(b, i);
        if b.get(i) != Some(&b'"') {
            return None;
        }
        let start = i + 1;
        let end = if b.get(start + 1) == Some(&b'"') {
            start + 1
        } else if b.get(start + 2) == Some(&b'"') {
            start + 2
        } else {
            return None;
        };
        let i = after_ws(b, end + 1);
        if b.get(i) != Some(&b':') {
            return None;
        }
        Some((b.get(start..end)?, after_ws(b, i + 1)))
    }

    /// Whether another key follows the value that ends at `i`, and the position after the `,` or
    /// the `}`.
    #[inline]
    fn plain_next(&self, i: usize) -> Option<(bool, usize)> {
        let b = self.bytes();
        let i = after_ws(b, i);
        match b.get(i) {
            Some(b',') => Some((true, i + 1)),
            Some(b'}') => Some((false, i + 1)),
            _ => None,
        }
    }

    /// A short number, or an array of one to four, at `i`; and where it ends.
    #[inline]
    fn plain_numbers(&self, i: usize) -> Option<(Numbers, usize)> {
        let b = self.bytes();
        if b.get(i) != Some(&b'[') {
            let (v, end) = short_f32_at(b, i)?;
            return Some((Numbers::one(v), end));
        }
        let mut n = Numbers::default();
        let mut i = i + 1;
        while n.len < 4 {
            let (v, end) = short_f32_at(b, after_ws(b, i))?;
            n.push(v);
            let end = after_ws(b, end);
            match b.get(end) {
                Some(b',') => i = end + 1,
                Some(b']') => return Some((n, end + 1)),
                _ => return None,
            }
        }
        None
    }

    /// Skips one value of any kind, checking its syntax, without recursion.
    pub fn skip(&mut self) -> Result<()> {
        // Most skipped values are small integers (`a`, `ix`, `cix`, `np`…).
        self.skip_ws();
        if let Some((_, end)) = short_f32_at(self.bytes(), self.pos) {
            self.pos = end;
            return Ok(());
        }
        let mut depth = 0usize;
        // Per open container, whether it is an object (expecting keys).
        let mut in_object = Frames::default();
        let mut first = true;
        loop {
            // Before a value (or a key inside an object).
            if depth > 0 {
                let obj = in_object.get(depth);
                let close = if obj { b'}' } else { b']' };
                match self.peek() {
                    Some(c) if c == close => {
                        self.pos += 1;
                        depth -= 1;
                        first = false;
                        if depth == 0 {
                            return Ok(());
                        }
                        continue;
                    }
                    Some(b',') if !first => {
                        self.pos += 1;
                        match self.peek() {
                            Some(c) if c == close => return Err(self.syntax("trailing comma")),
                            Some(b'"') => {}
                            Some(_) if obj => return Err(self.syntax("key must be a string")),
                            Some(_) => {}
                            None => return Err(self.syntax("EOF while parsing a value")),
                        }
                    }
                    Some(_) if first => {
                        if obj && self.byte() != Some(b'"') {
                            return Err(self.syntax("key must be a string"));
                        }
                    }
                    Some(_) if obj => return Err(self.syntax("expected `,` or `}`")),
                    Some(_) => return Err(self.syntax("expected `,` or `]`")),
                    None if obj => return Err(self.syntax("EOF while parsing an object")),
                    None => return Err(self.syntax("EOF while parsing a list")),
                }
                first = false;
                if obj {
                    self.skip_string()?;
                    self.colon()?;
                }
            }
            match self.kind()? {
                Kind::Object | Kind::Array => {
                    let obj = self.byte() == Some(b'{');
                    self.pos += 1;
                    depth += 1;
                    in_object.set(depth, obj);
                    first = true;
                    continue;
                }
                Kind::String => self.skip_string()?,
                Kind::Number => {
                    self.number_text()?;
                }
                Kind::Bool => {
                    self.bool()?;
                }
                Kind::Null => self.null()?,
            }
            if depth == 0 {
                return Ok(());
            }
        }
    }

    /// Skips one value and returns its text as written (as serde_json's `RawValue`).
    pub fn raw(&mut self) -> Result<&'a str> {
        self.skip_ws();
        let start = self.pos;
        self.skip()?;
        self.text
            .get(start..self.pos)
            .ok_or_else(|| self.syntax("bad value"))
    }

    fn skip_string(&mut self) -> Result<()> {
        self.expect(b'"', "expected a string")?;
        let start = self.pos;
        loop {
            match self.byte() {
                Some(b'"') => {
                    self.pos += 1;
                    return Ok(());
                }
                Some(b'\\') => {
                    self.pos += 1;
                    match self.byte() {
                        Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => {
                            self.pos += 1
                        }
                        Some(b'u') => {
                            self.pos += 1;
                            self.hex4()?;
                        }
                        _ => return Err(self.syntax("invalid escape")),
                    }
                }
                Some(0..0x20) => return Err(self.syntax(CONTROL)),
                Some(_) => {
                    self.pos += 1;
                    if self.pos - start == LONG_STRING {
                        self.pos = plain_run(self.bytes(), self.pos);
                    }
                }
                None => return Err(self.syntax("EOF while parsing a string")),
            }
        }
    }

    /// Fails unless only whitespace is left.
    pub fn end(&mut self) -> Result<()> {
        match self.peek() {
            // A container the parser opened and never closed would be a bug in the parser; it
            // surfaces as an error (and a test or fuzz failure), not a wrong depth count.
            None if self.depth != 0 => Err(self.syntax("unbalanced containers")),
            None => Ok(()),
            Some(_) => Err(self.syntax("trailing characters")),
        }
    }
}

/// The position of the first byte from `i` on that is not whitespace.
#[inline]
fn after_ws(b: &[u8], mut i: usize) -> usize {
    while let Some(b' ' | b'\n' | b'\r' | b'\t') = b.get(i) {
        i += 1;
    }
    i
}

/// [`Reader::short_f32`] at `i`: the value and where the number ends.
#[inline]
fn short_f32_at(b: &[u8], mut i: usize) -> Option<(f32, usize)> {
    let neg = b.get(i) == Some(&b'-');
    if neg {
        i += 1;
    }
    // May wrap on a long number, which the digit count below then rejects.
    let mut mant = 0u32;
    let first = i;
    while let Some(&c @ b'0'..=b'9') = b.get(i) {
        mant = mant.wrapping_mul(10).wrapping_add(u32::from(c - b'0'));
        i += 1;
    }
    let whole = i - first;
    if whole == 0 || (whole > 1 && b.get(first) == Some(&b'0')) {
        return None;
    }
    let mut decimals = 0;
    if b.get(i) == Some(&b'.') {
        i += 1;
        let first = i;
        while let Some(&c @ b'0'..=b'9') = b.get(i) {
            mant = mant.wrapping_mul(10).wrapping_add(u32::from(c - b'0'));
            i += 1;
        }
        decimals = i - first;
        if decimals == 0 {
            return None;
        }
    }
    if whole + decimals > 9 || mant >= 1 << 24 || matches!(b.get(i), Some(b'e' | b'E')) {
        return None;
    }
    let v = (f64::from(mant) * NEG_POW10.get(decimals)?) as f32;
    Some((if neg { -v } else { v }, i))
}

/// One bit per open container of a skipped value: kept inline for the first 128 levels, so
/// skipping real files never allocates; deeper levels spill into a vector (one bit per byte of
/// input at most, so bounded by the input size).
#[derive(Default)]
struct Frames {
    inline: [u64; 2],
    spill: Vec<u64>,
}

impl Frames {
    fn get(&self, depth: usize) -> bool {
        let (word, bit) = (depth / 64, depth % 64);
        let w = match self.inline.get(word) {
            Some(w) => *w,
            None => self.spill.get(word - 2).copied().unwrap_or(0),
        };
        w & (1 << bit) != 0
    }

    fn set(&mut self, depth: usize, on: bool) {
        let (word, bit) = (depth / 64, depth % 64);
        let w = match word {
            0 | 1 => self.inline.get_mut(word),
            _ => {
                let i = word - 2;
                if self.spill.len() <= i {
                    self.spill.resize(i + 1, 0);
                }
                self.spill.get_mut(i)
            }
        };
        if let Some(w) = w {
            if on {
                *w |= 1 << bit;
            } else {
                *w &= !(1 << bit);
            }
        }
    }
}

/// Exact powers of ten up to 10^22 (all representable in `f64`).
const POW10: [f64; 23] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16,
    1e17, 1e18, 1e19, 1e20, 1e21, 1e22,
];

/// 10^0 to 10^-9, for [`Reader::short_f32`].
const NEG_POW10: [f64; 10] = [1e0, 1e-1, 1e-2, 1e-3, 1e-4, 1e-5, 1e-6, 1e-7, 1e-8, 1e-9];

#[cfg(test)]
mod tests {
    use super::*;

    /// `short_f32` on `text`: the same value and end as `number`, or nothing read. Returns
    /// whether it took the number.
    fn check_short(text: &str) -> bool {
        let mut r = Reader::new(text);
        let Some(v) = r.short_f32() else {
            assert_eq!(r.pos, 0, "{text}");
            return false;
        };
        let mut full = Reader::new(text);
        let want = full.number().unwrap().to_f32();
        assert_eq!(v.to_bits(), want.to_bits(), "{text}: {v} != {want}");
        assert_eq!(r.pos, full.pos, "{text}");
        true
    }

    #[test]
    fn short_numbers_match_number() {
        for t in [
            "0",
            "-0",
            "0.0",
            "-0.0",
            "7",
            "-12.5",
            "0.833",
            "16777215",
            "1.6777215",
            "0.00000001",
            "100,",
            "0.5]",
            "1 ",
        ] {
            assert!(check_short(t), "{t} should be read");
        }
        for t in [
            "",
            "-",
            "x",
            "01",
            "-01",
            "00.5",
            "1.",
            "1.]",
            ".5",
            "1e2",
            "1.5E3",
            "16777216",
            "1.6777216",
            "0.0000000001",
            "1234567890",
            "4294967297",
            "42949672960000000001",
        ] {
            assert!(!check_short(t), "{t} should be left");
        }
        // The rounding argument, on a spread of significands at every scale (every one below
        // 2^24 was checked once, planning-parser.md C8).
        for m in (0..1u32 << 24)
            .step_by(997)
            .chain((1 << 24) - 2000..1 << 24)
        {
            for (k, p) in NEG_POW10.iter().enumerate() {
                let want = (f64::from(m) / POW10[k]) as f32;
                assert_eq!(
                    ((f64::from(m) * p) as f32).to_bits(),
                    want.to_bits(),
                    "{m}e-{k}"
                );
            }
        }
        // Random shapes: sign, digits before and after the point, sometimes an exponent.
        let mut seed = 0x9E37_79B9u32;
        let mut next = |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % n
        };
        let mut taken = 0;
        for _ in 0..50_000 {
            let mut t = String::new();
            if next(2) == 0 {
                t.push('-');
            }
            let limit = 10u32.pow(next(8));
            t.push_str(&alloc::format!("{}", next(limit)));
            let decimals = next(10);
            if decimals > 0 {
                t.push('.');
                for _ in 0..decimals {
                    t.push(char::from(b'0' + next(10) as u8));
                }
            }
            if next(16) == 0 {
                t.push_str("e-1");
            }
            taken += u32::from(check_short(&t));
        }
        assert!(taken > 10_000, "{taken}");
    }

    /// `plain_points` followed by element-wise reading gives what element-wise reading alone gives,
    /// and it stops where `next_element` can take over.
    #[test]
    fn plain_points_match_single_elements() {
        // The points up to the first that is not a plain pair, and the positions after each.
        let slow = |text: &str| {
            let mut r = Reader::new(text);
            r.begin_array().unwrap();
            let (mut first, mut out) = (true, Vec::new());
            let mut end = (r.pos, true);
            while let Ok(true) = r.next_element(&mut first) {
                let mut pair = || -> Result<Vec2> {
                    let mut inner = true;
                    let mut n = [0.0; 2];
                    r.begin_array()?;
                    for v in &mut n {
                        if !r.next_element(&mut inner)? {
                            return Err(r.syntax("short"));
                        }
                        *v = r.number()?.to_f32();
                        if !v.is_finite() {
                            return Err(r.syntax("infinite"));
                        }
                    }
                    if r.next_element(&mut inner)? {
                        return Err(r.syntax("long"));
                    }
                    Ok(Vec2::new(n[0], n[1]))
                };
                let Ok(p) = pair() else { break };
                out.push(p);
                end = (r.pos, false);
            }
            (out, end)
        };
        let check = |text: &str| {
            let (want, end) = slow(text);
            for max in [0, 1, want.len(), usize::MAX] {
                let mut r = Reader::new(text);
                r.begin_array().unwrap();
                let (mut first, mut out) = (true, Vec::new());
                r.plain_points(&mut first, max, &mut out);
                assert_eq!(out, want[..want.len().min(max)], "{text} max {max}");
                if max >= want.len() {
                    assert_eq!((r.pos, first), end, "{text}");
                }
            }
            want.len()
        };
        for (text, n) in [
            ("[]", 0),
            ("[[1,2]]", 1),
            (" [ [ 1 , -2.5 ] ,\n\t[3,4]\r] ", 2),
            ("[[125.51641791044776,1e2],[0,0]]", 2),
            ("[[1,2],[3]]", 1),
            ("[[1,2],[3,4,5],[6,7]]", 1),
            ("[[1,2],null]", 1),
            ("[[1,2],[null,1]]", 1),
            ("[[1,2],[1,1e39]]", 1),
            ("[[1,2],[1,01]]", 1),
            ("[[1,2],[1,2.]]", 1),
            ("[[1,2],]", 1),
            ("[[1,2][3,4]]", 1),
            ("[,[1,2]]", 0),
            ("[[1,2],,[3,4]]", 1),
            ("[[1,2],[3,4", 1),
            ("[[1,2],", 1),
            ("[[1,2]", 1),
            ("[[1 2]]", 0),
            ("[[[1,2]]]", 0),
        ] {
            assert_eq!(check(text), n, "{text}");
        }
        // One byte of a list changed, removed or cut off, at every position.
        let list = "[[1,2.5],[-0.25,3e1] , [ 4,123456789.125]]";
        for i in 1..list.len() {
            check(&list[..i]);
            check(&alloc::format!("{}{}", &list[..i], &list[i + 1..]));
            for c in "[],.-e0 {\"".chars() {
                check(&alloc::format!("{}{c}{}", &list[..i], &list[i + 1..]));
                check(&alloc::format!("{}{c}{}", &list[..i], &list[i..]));
            }
        }
        // At the depth limit nothing is read, so that the element's `[` reports it.
        let mut r = Reader::new("[1,2]");
        r.depth = MAX_DEPTH - 1;
        let mut out = Vec::new();
        r.plain_points(&mut true, 9, &mut out);
        assert!(out.is_empty() && r.pos == 0);
    }

    #[test]
    fn numbers_match_the_full_algorithm() {
        for t in [
            "0.5",
            "123.456",
            "-0.0001",
            "1e5",
            "1.5E-3",
            "100.0",
            "0.1",
            "0.2",
            "0.3",
            "33.333333333333",
            "-512.75",
            "1e22",
            "1e-22",
            "999999999999999.5",
            "0.000000000000001",
            "125.51641791044776",
            "1e23",
            "1e-400",
            "-0.0",
            "123456789012345678901234567890",
            "0.1e1",
            "0e0",
            "-105.00000762939453",
            "-1.366037849948043e-05",
            "-123456789012345678901234567890",
            // Found by the differential target (B3): serde_json without `float_roundtrip`
            // reads this one ulp off; the reader must be correctly rounded.
            "0.00000000000000000000000000002100850124173776",
        ] {
            let Ok(Num::Float(v)) = Reader::new(t).number() else {
                panic!("{t}: not a float");
            };
            let full: f64 = t.parse().unwrap();
            assert!(
                v == full || (v.is_nan() && full.is_nan()),
                "{t}: {v} != {full}"
            );
        }
        assert!(Reader::new("1e400").number().is_err());
        assert!(Reader::new("-1e400").number().is_err());
        assert!(
            matches!(Reader::new("-0").number(), Ok(Num::Float(v)) if v == 0.0 && v.is_sign_negative())
        );
        assert!(matches!(Reader::new("0").number(), Ok(Num::UInt(0))));
        assert!(matches!(Reader::new("-1").number(), Ok(Num::Int(-1))));
        assert!(matches!(
            Reader::new("-9223372036854775808").number(),
            Ok(Num::Int(i64::MIN))
        ));
        assert!(matches!(
            Reader::new("18446744073709551615").number(),
            Ok(Num::UInt(u64::MAX))
        ));
        assert!(matches!(
            Reader::new("18446744073709551616").number(),
            Ok(Num::Float(_))
        ));
    }

    /// `blank_string` agrees with `string`: the answer, where it stops, and every error.
    #[test]
    fn blank_string_matches_string() {
        let long = alloc::format!(r#""{}\n x""#, " ".repeat(100));
        for text in [
            r#""""#,
            r#""  ""#,
            r#"" \n\t\r\f\u0020\u00a0\u2003 " 1"#,
            r#"" \b""#,
            r#""\u200b""#,
            "\"\u{a0}\u{3000}\"",
            r#""var $bm_rt;\n$bm_rt = 1;" ,"#,
            r#"" \"""#,
            r#""\ud83d\ude00""#,
            r#""\ud83d""#,
            r#""\ud83d\u0041""#,
            r#""\udc00""#,
            r#""\u12""#,
            r#""\q""#,
            r#""\"#,
            r#"""#,
            "\"a\u{1}\"",
            "\" \n\"",
            "1",
            "",
            &long,
        ] {
            let (mut a, mut b) = (Reader::new(text), Reader::new(text));
            let want = a.string().map(|s| s.trim().is_empty());
            let got = b.blank_string();
            assert_eq!(
                alloc::format!("{want:?}"),
                alloc::format!("{got:?}"),
                "{text}"
            );
            assert_eq!(a.offset(), b.offset(), "{text}");
        }
    }

    #[test]
    fn plain_run_matches_bytewise_scan() {
        let slow = |b: &[u8], i: usize| {
            (i..b.len())
                .find(|&j| matches!(b[j], b'"' | b'\\' | 0..0x20))
                .unwrap_or(b.len())
        };
        let mut seed = 0x1234_5678_u32;
        for len in 0..100 {
            for _ in 0..60 {
                let b: Vec<u8> = (0..len)
                    .map(|_| {
                        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                        // Few stops, so that whole chunks are often plain.
                        match (seed >> 16) % 64 {
                            0 => b'"',
                            1 => b'\\',
                            2 => (seed >> 8) as u8 % 0x20,
                            3 => 0x80 | (seed >> 8) as u8,
                            _ => b'a',
                        }
                    })
                    .collect();
                for i in 0..=len {
                    assert_eq!(plain_run(&b, i), slow(&b, i), "{b:?} from {i}");
                }
            }
        }
    }

    #[test]
    fn deep_values_are_skipped_but_descent_is_limited() {
        let deep = |n: usize| alloc::format!("{}1{}", "[{\"a\":".repeat(n), "}]".repeat(n));
        let text = deep(50_000);
        let mut r = Reader::new(&text);
        r.skip().unwrap();
        r.end().unwrap();
        let bad = alloc::format!("{}1{}", "[{\"a\":".repeat(5), "]}".repeat(5));
        assert!(Reader::new(&bad).skip().is_err());

        // 127 nested arrays read with `begin_array` are fine, the 128th is not.
        for (n, ok) in [(127, true), (128, false)] {
            let text = alloc::format!("{}{}", "[".repeat(n), "]".repeat(n));
            let mut r = Reader::new(&text);
            let mut res = Ok(());
            for _ in 0..n {
                res = r.begin_array();
                if res.is_err() {
                    break;
                }
            }
            assert_eq!(res.is_ok(), ok, "{n}");
            if !ok {
                assert!(matches!(res, Err(ReadError::Syntax { offset: 127, .. })));
            }
        }
    }

    #[test]
    fn plain_objects_are_read_whole_or_not_at_all() {
        let property = |text: &str| {
            let mut r = Reader::new(text);
            let n = r.plain_property();
            assert_eq!(
                r.offset(),
                if n.is_some() { text.len() } else { 0 },
                "{text}"
            );
            n.map(|n| n.as_slice().to_vec())
        };
        for (text, want) in [
            (r#"{"a":0,"k":5}"#, &[5.0][..]),
            (r#"{"k":[1,-2.5]}"#, &[1.0, -2.5]),
            (
                r#"{"a":1,"k":[1,2,3,4],"ix":2,"l":2}"#,
                &[1.0, 2.0, 3.0, 4.0],
            ),
            (
                "{ \"ix\" : 1 ,\n\t\"k\" : [ 1 , 2 ] , \"a\":0 }",
                &[1.0, 2.0],
            ),
        ] {
            assert_eq!(property(text).as_deref(), Some(want), "{text}");
        }
        for text in [
            "{}",
            r#"{"a":0}"#,
            r#"{"k":[]}"#,
            r#"{"k":[1,2,3,4,5]}"#,
            r#"{"k":[1,2,]}"#,
            r#"{"k":[1 2]}"#,
            r#"{"k":[[1]]}"#,
            r#"{"k":1,}"#,
            r#"{"k":1"#,
            r#"{"k":1 "a":0}"#,
            r#"{"k" 1}"#,
            r#"{"k":1,"k":2}"#,
            r#"{"k":1e2}"#,
            r#"{"k":01}"#,
            r#"{"k":1,"a":true}"#,
            r#"{"k":1,"x":"wiggle()"}"#,
            r#"{"k":1,"sid":"s"}"#,
            r#"{"\u006b":1}"#,
        ] {
            assert_eq!(property(text), None, "{text}");
        }

        let handle = |text: &str| {
            let mut r = Reader::new(text);
            let h = r.plain_handle();
            assert_eq!(
                r.offset(),
                if h.is_some() { text.len() } else { 0 },
                "{text}"
            );
            h.map(|(x, y)| (x.as_slice().to_vec(), y.as_slice().to_vec()))
        };
        let want = Some((alloc::vec![0.5], alloc::vec![1.0, 2.0]));
        assert_eq!(handle(r#"{"x":0.5,"y":[1,2]}"#), want);
        assert_eq!(handle("{ \"x\": [0.5], \"y\": [1, 2] }"), want);
        for text in [
            r#"{"x":1}"#,
            r#"{"x":1,"x":1}"#,
            r#"{"x":1,"y":1,"z":1}"#,
            r#"{"x":1,"y":null}"#,
        ] {
            assert_eq!(handle(text), None, "{text}");
        }

        // An object with an array in it must fit under the depth limit.
        for (depth, ok) in [(MAX_DEPTH - 3, true), (MAX_DEPTH - 2, false)] {
            let mut r = Reader::new(r#"{"k":[1]}"#);
            r.depth = depth;
            assert_eq!(r.plain_property().is_some(), ok);
            let mut r = Reader::new(r#"{"k":[1]}"#);
            r.depth = depth;
            let slow = r.begin_object().and_then(|()| {
                r.next_key(&mut true)?;
                r.begin_array()
            });
            assert_eq!(slow.is_ok(), ok);
        }
    }

    #[test]
    fn read_error_stays_small() {
        assert_eq!(core::mem::size_of::<ReadError>(), 32);
    }

    #[test]
    fn reads_and_skips() {
        let mut r = Reader::new(
            r#" {"a":[1,2.5,-3e2],"b\n":"x\"\u00e9\ud83d\ude00","c":null,"d":{"e":[[]]}} "#,
        );
        r.begin_object().unwrap();
        let mut first = true;
        let mut keys = Vec::new();
        while let Some(k) = r.next_key(&mut first).unwrap() {
            keys.push(k.into_owned());
            if keys.len() == 2 {
                assert_eq!(r.string().unwrap(), "x\"é😀");
            } else {
                r.skip().unwrap();
            }
        }
        r.end().unwrap();
        assert_eq!(keys, ["a", "b\n", "c", "d"]);
        for bad in [
            "[1,]",
            "{\"a\" 1}",
            "[1 2]",
            "\"abc",
            "{,}",
            "01",
            "1.",
            "-",
            "tru",
            "[1]]",
        ] {
            let mut r = Reader::new(bad);
            assert!(r.skip().and_then(|()| r.end()).is_err(), "{bad}");
        }
    }
}
