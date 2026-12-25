//! A hand-written pull reader for JSON (prototype, see docs/benchmarks.md).
//!
//! It reads the already UTF-8-checked input as bytes: every position is a byte offset, keys and
//! strings without escapes are slices of the input, and numbers are read straight to their
//! value without going through a visitor. Nothing panics: every failure is a [`ReadError`].

use alloc::borrow::Cow;
use alloc::string::String;
use core::fmt;

use serde::de;

/// Most nested arrays and objects a skipped value may have (as serde_json's limit).
const MAX_SKIP_DEPTH: usize = 128;

/// Plain bytes read one at a time before a string counts as long (see `plain_run`).
const LONG_STRING: usize = 16;

/// Bytes that end a plain run inside a string: `"`, `\` and control characters. (Indexing
/// here runs at compile time, where a bad index is a build error, not a panic.)
#[allow(clippy::indexing_slicing)]
static STRING_STOP: [bool; 256] = {
    let mut t = [false; 256];
    let mut i = 0;
    while i < 0x20 {
        t[i] = true;
        i += 1;
    }
    t[b'"' as usize] = true;
    t[b'\\' as usize] = true;
    t
};

fn string_stop(b: u8) -> bool {
    STRING_STOP.get(usize::from(b)).copied().unwrap_or(true)
}

/// Where the plain run of string bytes starting at `i` ends: the index of the first `"`, `\`
/// or control character, or the end of the input. Checks 8 bytes per step with a table, as
/// gjson.rs does (MIT, see THIRD_PARTY.md), but on safe chunks. Called only for long strings
/// (base64 images, expressions): short keys and names stay in the callers' byte loops.
fn plain_run(b: &[u8], i: usize) -> usize {
    let rest = b.get(i..).unwrap_or_default();
    let mut at = i;
    for chunk in rest.as_chunks::<8>().0 {
        if chunk.iter().any(|&c| string_stop(c)) {
            break;
        }
        at += 8;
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
    /// A value of the wrong type, at a byte offset.
    Type {
        offset: usize,
        message: &'static str,
    },
    /// The error is stored in the parse context (`Ctx::fail`).
    Stored,
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax { offset, message } | Self::Type { offset, message } => {
                write!(f, "{message} at byte {offset}")
            }
            Self::Stored => f.write_str("lottier error"),
        }
    }
}

impl core::error::Error for ReadError {}

/// So the context's error helpers (`Ctx::fail`, `Ctx::count`…) work with the reader too.
impl de::Error for ReadError {
    fn custom<T: fmt::Display>(_msg: T) -> Self {
        Self::Stored
    }
}

pub(crate) type Result<T> = core::result::Result<T, ReadError>;

/// A JSON number as written: integers that fit are kept exact, as serde_json does.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Num {
    Int(i64),
    UInt(u64),
    Float(f64),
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

pub(crate) struct Reader<'a> {
    text: &'a str,
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(text: &'a str) -> Self {
        Self { text, pos: 0 }
    }

    fn bytes(&self) -> &'a [u8] {
        self.text.as_bytes()
    }

    #[allow(dead_code)] // for error offsets once the whole parser uses the reader
    pub fn offset(&self) -> usize {
        self.pos
    }

    pub fn syntax(&self, message: &'static str) -> ReadError {
        ReadError::Syntax {
            offset: self.pos,
            message,
        }
    }

    pub fn wrong_type(&self, message: &'static str) -> ReadError {
        ReadError::Type {
            offset: self.pos,
            message,
        }
    }

    fn byte(&self) -> Option<u8> {
        self.bytes().get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(b' ' | b'\n' | b'\r' | b'\t') = self.byte() {
            self.pos += 1;
        }
    }

    /// Skips whitespace and returns the next byte without consuming it.
    pub fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.byte()
    }

    /// The kind of the next value.
    pub fn kind(&mut self) -> Result<Kind> {
        match self.peek() {
            Some(b'{') => Ok(Kind::Object),
            Some(b'[') => Ok(Kind::Array),
            Some(b'"') => Ok(Kind::String),
            Some(b'-' | b'0'..=b'9') => Ok(Kind::Number),
            Some(b't' | b'f') => Ok(Kind::Bool),
            Some(b'n') => Ok(Kind::Null),
            Some(_) => Err(self.syntax("expected value")),
            None => Err(self.syntax("EOF while parsing a value")),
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
            Ok(())
        } else {
            Err(self.syntax("expected ident"))
        }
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

    /// Starts an object; read its keys with [`Reader::next_key`].
    pub fn begin_object(&mut self) -> Result<()> {
        self.expect(b'{', "expected `{`")
    }

    /// The next key of an object, or `None` at its end. `first` must start `true`.
    pub fn next_key(&mut self, first: &mut bool) -> Result<Option<Cow<'a, str>>> {
        match self.peek() {
            Some(b'}') => {
                self.pos += 1;
                return Ok(None);
            }
            Some(b',') if !*first => {
                self.pos += 1;
                self.skip_ws();
            }
            _ if *first => {}
            _ => return Err(self.syntax("expected `,` or `}`")),
        }
        *first = false;
        if self.byte() != Some(b'"') {
            return Err(self.syntax("key must be a string"));
        }
        let key = self.string()?;
        self.expect(b':', "expected `:`")?;
        Ok(Some(key))
    }

    /// Starts an array; read its elements with [`Reader::next_element`].
    pub fn begin_array(&mut self) -> Result<()> {
        self.expect(b'[', "expected `[`")
    }

    /// Whether another element follows (the reader is then at it). `first` must start `true`.
    pub fn next_element(&mut self, first: &mut bool) -> Result<bool> {
        match self.peek() {
            Some(b']') => {
                self.pos += 1;
                Ok(false)
            }
            Some(b',') if !*first => {
                self.pos += 1;
                *first = false;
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
                Some(0..0x20) => return Err(self.syntax("control character in string")),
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
                            let c = self.unicode_escape()?;
                            out.push(c);
                            continue;
                        }
                        _ => return Err(self.syntax("invalid escape")),
                    };
                    self.pos += 1;
                    out.push(c);
                }
                Some(_) => return Err(self.syntax("control character in string")),
                None => return Err(self.syntax("EOF while parsing a string")),
            }
        }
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
            Some(b'0') => i += 1,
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
                return Err(self.syntax("invalid number"));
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
                return Err(self.syntax("invalid number"));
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
            Some(b'0') => i += 1,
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
                return Err(self.syntax("invalid number"));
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
                return Err(self.syntax("invalid number"));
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

    /// Reads `[number, number]` if that is exactly what comes next; otherwise reads nothing
    /// and returns `None`.
    pub fn plain_pair(&mut self) -> Result<Option<(Num, Num)>> {
        let save = self.pos;
        if self.peek() != Some(b'[') {
            return Ok(None);
        }
        self.pos += 1;
        let pair = (|| {
            if !matches!(self.peek(), Some(b'-' | b'0'..=b'9')) {
                return None;
            }
            let x = self.number().ok()?;
            if self.peek() != Some(b',') {
                return None;
            }
            self.pos += 1;
            if !matches!(self.peek(), Some(b'-' | b'0'..=b'9')) {
                return None;
            }
            let y = self.number().ok()?;
            if self.peek() != Some(b']') {
                return None;
            }
            self.pos += 1;
            Some((x, y))
        })();
        if pair.is_none() {
            self.pos = save;
        }
        Ok(pair)
    }

    /// Skips one value of any kind, checking its syntax, without recursion.
    pub fn skip(&mut self) -> Result<()> {
        let mut depth = 0usize;
        // `true` while inside an object (expecting keys), per open container: tracked as a bit
        // set so skipping needs no allocation.
        let mut in_object = [0u64; MAX_SKIP_DEPTH / 64 + 1];
        let mut first = true;
        loop {
            // Before a value (or a key inside an object).
            if depth > 0 {
                let obj = in_object
                    .get(depth / 64)
                    .is_some_and(|w| w & (1 << (depth % 64)) != 0);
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
                    }
                    _ if first => {}
                    _ => return Err(self.syntax("expected `,` or a closing bracket")),
                }
                first = false;
                if obj {
                    if self.peek() != Some(b'"') {
                        return Err(self.syntax("key must be a string"));
                    }
                    self.skip_string()?;
                    self.expect(b':', "expected `:`")?;
                }
            }
            match self.kind()? {
                Kind::Object | Kind::Array => {
                    let obj = self.byte() == Some(b'{');
                    self.pos += 1;
                    depth += 1;
                    if depth >= MAX_SKIP_DEPTH {
                        return Err(self.syntax("recursion limit exceeded"));
                    }
                    if let Some(w) = in_object.get_mut(depth / 64) {
                        if obj {
                            *w |= 1 << (depth % 64);
                        } else {
                            *w &= !(1 << (depth % 64));
                        }
                    }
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
                Some(0..0x20) => return Err(self.syntax("control character in string")),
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
            None => Ok(()),
            Some(_) => Err(self.syntax("trailing characters")),
        }
    }
}

/// Exact powers of ten up to 10^22 (all representable in `f64`).
const POW10: [f64; 23] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16,
    1e17, 1e18, 1e19, 1e20, 1e21, 1e22,
];

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn plain_run_matches_bytewise_scan() {
        let slow = |b: &[u8], i: usize| {
            (i..b.len())
                .find(|&j| matches!(b[j], b'"' | b'\\' | 0..0x20))
                .unwrap_or(b.len())
        };
        let mut seed = 0x1234_5678_u32;
        for len in 0..40 {
            for _ in 0..200 {
                let b: alloc::vec::Vec<u8> = (0..len)
                    .map(|_| {
                        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                        match (seed >> 16) % 16 {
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
    fn reads_and_skips() {
        let mut r = Reader::new(
            r#" {"a":[1,2.5,-3e2],"b\n":"x\"\u00e9\ud83d\ude00","c":null,"d":{"e":[[]]}} "#,
        );
        r.begin_object().unwrap();
        let mut first = true;
        let mut keys = alloc::vec::Vec::new();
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
