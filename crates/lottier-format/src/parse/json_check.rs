//! An independent check for syntax-error offsets (planning-parser.md, B2), used only by tests
//! and the differential fuzz target (feature `bench-internals`). It shares no code with the
//! reader: a small, iterative recogniser for the JSON grammar (RFC 8259), written to be easy
//! to check by eye rather than fast.
//!
//! The rule it checks: a syntax error points at the first byte where the input stops being the
//! beginning of some valid JSON document, or at the end of the input when the input is a valid
//! beginning that stops too early.

use alloc::vec::Vec;

/// The first byte at which `b` can no longer be the start of a valid JSON document; `b.len()`
/// when it is a valid start that ends too early; `None` when it is one complete document
/// (surrounded by whitespace only). Grammar only: no depth limit, any number size, and lone
/// surrogates in `\u` escapes are allowed (the reader rejects those for other reasons).
pub fn first_invalid_byte(b: &[u8]) -> Option<usize> {
    #[derive(Clone, Copy, PartialEq)]
    enum Want {
        /// A value (top level, after `:` or after `,` in an array).
        Value,
        /// A value or `]` (just after `[`).
        ValueOrClose,
        /// A key or `}` (just after `{`).
        KeyOrClose,
        /// A key (after `,` in an object).
        Key,
        /// `:` after a key.
        Colon,
        /// `,` or the closing bracket of the innermost container; or, at top level, nothing.
        After,
    }
    let ws = |c: u8| matches!(c, b' ' | b'\n' | b'\r' | b'\t');
    let mut stack: Vec<u8> = Vec::new();
    let mut want = Want::Value;
    let mut i = 0;
    loop {
        while b.get(i).copied().is_some_and(ws) {
            i += 1;
        }
        let Some(&c) = b.get(i) else {
            return if want == Want::After && stack.is_empty() {
                None
            } else {
                Some(b.len())
            };
        };
        match want {
            Want::Value | Want::ValueOrClose => {
                if want == Want::ValueOrClose && c == b']' {
                    stack.pop();
                    i += 1;
                    want = Want::After;
                    continue;
                }
                match c {
                    b'{' => {
                        stack.push(b'{');
                        i += 1;
                        want = Want::KeyOrClose;
                    }
                    b'[' => {
                        stack.push(b'[');
                        i += 1;
                        want = Want::ValueOrClose;
                    }
                    b'"' => {
                        i = match string(b, i) {
                            Ok(end) => end,
                            Err(bad) => return Some(bad),
                        };
                        want = Want::After;
                    }
                    b'-' | b'0'..=b'9' => {
                        i = match number(b, i) {
                            Ok(end) => end,
                            Err(bad) => return Some(bad),
                        };
                        want = Want::After;
                    }
                    b't' | b'f' | b'n' => {
                        let word: &[u8] = match c {
                            b't' => b"true",
                            b'f' => b"false",
                            _ => b"null",
                        };
                        for &w in word {
                            match b.get(i) {
                                Some(&x) if x == w => i += 1,
                                Some(_) => return Some(i),
                                None => return Some(b.len()),
                            }
                        }
                        want = Want::After;
                    }
                    _ => return Some(i),
                }
            }
            Want::KeyOrClose | Want::Key => {
                if want == Want::KeyOrClose && c == b'}' {
                    stack.pop();
                    i += 1;
                    want = Want::After;
                    continue;
                }
                if c != b'"' {
                    return Some(i);
                }
                i = match string(b, i) {
                    Ok(end) => end,
                    Err(bad) => return Some(bad),
                };
                want = Want::Colon;
            }
            Want::Colon => {
                if c != b':' {
                    return Some(i);
                }
                i += 1;
                want = Want::Value;
            }
            Want::After => match (stack.last(), c) {
                (Some(b'{'), b',') => {
                    i += 1;
                    want = Want::Key;
                }
                (Some(b'['), b',') => {
                    i += 1;
                    want = Want::Value;
                }
                (Some(b'{'), b'}') | (Some(b'['), b']') => {
                    stack.pop();
                    i += 1;
                }
                _ => return Some(i),
            },
        }
    }
}

/// A string starting at `b[i] == '"'`: the index after its closing quote, or the first bad byte.
fn string(b: &[u8], i: usize) -> Result<usize, usize> {
    let mut j = i + 1;
    loop {
        match b.get(j) {
            None => return Err(b.len()),
            Some(b'"') => return Ok(j + 1),
            Some(b'\\') => match b.get(j + 1) {
                None => return Err(b.len()),
                Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => j += 2,
                Some(b'u') => {
                    for k in j + 2..j + 6 {
                        match b.get(k) {
                            None => return Err(b.len()),
                            Some(h) if h.is_ascii_hexdigit() => {}
                            Some(_) => return Err(k),
                        }
                    }
                    j += 6;
                }
                Some(_) => return Err(j + 1),
            },
            Some(0..0x20) => return Err(j),
            Some(_) => j += 1,
        }
    }
}

/// A number starting at `b[i]`: the index after it, or the first bad byte. A number ends at the
/// first byte that cannot continue it; whether that byte may follow is the caller's question
/// (so `01` ends after `0`, and the `1` is then the bad byte).
fn number(b: &[u8], i: usize) -> Result<usize, usize> {
    let digit = |j: usize| b.get(j).is_some_and(u8::is_ascii_digit);
    let need_digit = |j: usize| match b.get(j) {
        None => Err(b.len()),
        Some(c) if c.is_ascii_digit() => Ok(()),
        Some(_) => Err(j),
    };
    let mut j = i;
    if b.get(j) == Some(&b'-') {
        j += 1;
    }
    need_digit(j)?;
    if b.get(j) == Some(&b'0') {
        j += 1;
    } else {
        while digit(j) {
            j += 1;
        }
    }
    if b.get(j) == Some(&b'.') {
        j += 1;
        need_digit(j)?;
        while digit(j) {
            j += 1;
        }
    }
    if let Some(b'e' | b'E') = b.get(j) {
        j += 1;
        if let Some(b'+' | b'-') = b.get(j) {
            j += 1;
        }
        need_digit(j)?;
        while digit(j) {
            j += 1;
        }
    }
    Ok(j)
}

#[cfg(test)]
mod tests {
    use super::first_invalid_byte as f;

    #[test]
    fn complete_documents() {
        for ok in [
            "0",
            " -0.5e+3 ",
            "\"a\\u00e9\\n\"",
            "[]",
            "{}",
            "[1,[2,{\"a\":null}],true,false]",
            "{\"a\":{\"b\":[]},\"c\":\"\\ud800\"}",
        ] {
            assert_eq!(f(ok.as_bytes()), None, "{ok}");
        }
    }

    #[test]
    fn first_bad_byte() {
        for (bad, at) in [
            ("", 0),
            (" ", 1),
            ("[1,]", 3),
            ("{\"a\":1,}", 7),
            ("{,}", 1),
            ("[1 2]", 3),
            ("{\"a\" 1}", 5),
            ("{1:2}", 1),
            ("01", 1),
            ("1.", 2),
            ("1.x", 2),
            ("-", 1),
            ("-x", 1),
            ("1e", 2),
            ("1e+", 3),
            ("tru", 3),
            ("trux", 3),
            ("nul ", 3),
            ("\"abc", 4),
            ("\"a\nb\"", 2),
            ("\"\\x\"", 2),
            ("\"\\u12g4\"", 5),
            ("\"\\u12", 5),
            ("[1]]", 3),
            ("{}x", 2),
            ("[1}", 2),
            ("{\"a\":1]", 6),
            ("x", 0),
            ("[", 1),
            ("{\"a\"", 4),
        ] {
            assert_eq!(f(bad.as_bytes()), Some(at), "{bad:?}");
        }
    }
}
