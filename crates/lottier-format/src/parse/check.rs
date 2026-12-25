//! Checks that an error's byte offset follows the parser's rules (planning-parser.md, PD3),
//! for the integration tests and the fuzz targets (feature `test-support`; not part of the API).
//!
//! A syntax error must point at the first byte where the input stops being valid JSON, which
//! the independent grammar checker `json_check` finds; any other error at where the value its
//! JSON path names starts, which [`value_offsets`] finds by walking the path.

use alloc::string::String;
use alloc::vec::Vec;

use super::reader::{Kind, Reader, Result};
use super::{json_check, repair_utf8, strip_bom};
use crate::error::Error;
use crate::model::Composition;
use crate::options::Limit;

/// Checks the offset of the error in `result`, the outcome of parsing `input`, against PD3; an
/// accepted input must be valid JSON. Returns what is wrong.
pub fn check_offsets(
    input: &[u8],
    result: &core::result::Result<Composition, Error>,
) -> core::result::Result<(), String> {
    let (body, skipped) = strip_bom(input);
    let text = match core::str::from_utf8(body) {
        Ok(_) => body.to_vec(),
        Err(_) => repair_utf8(body).0,
    };
    let first_bad = json_check::first_invalid_byte(&text).map(|at| at + skipped);
    let fail = |what: String| Err(alloc::format!("{what}; first invalid byte {first_bad:?}"));
    let e = match result {
        Ok(_) if first_bad.is_some() => return fail("accepted invalid JSON".into()),
        Ok(_) => return Ok(()),
        Err(e) => e,
    };
    // The input size is checked before reading; its offset is where the input goes over the
    // limit, which no rule here describes.
    if let Error::LimitExceeded {
        limit: Limit::InputBytes,
        ..
    } = e
    {
        return Ok(());
    }
    match e {
        // Grammatically valid, rejected for its value: the offset must lie in valid input.
        Error::Syntax {
            offset, message, ..
        } if matches!(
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
        }
        Error::Syntax { offset, .. } => {
            if first_bad != Some(*offset) {
                return fail(alloc::format!("syntax error at the wrong byte: {e:?}"));
            }
        }
        // Not a syntax error: nothing before its offset may be malformed, and the offset is
        // where the value its path names starts.
        Error::Invalid {
            offset: Some(at), ..
        }
        | Error::LimitExceeded {
            offset: Some(at), ..
        } => {
            if first_bad.is_some_and(|bad| bad < *at) {
                return fail(alloc::format!("{e:?} reported past invalid JSON"));
            }
            let starts = value_offsets(input, e.path());
            if !starts.is_empty() && !starts.contains(at) {
                return Err(alloc::format!(
                    "offset {at} is not where `{}` starts ({starts:?}): {e:?}",
                    e.path()
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

/// Every byte offset where the value at `path` (an error path such as `layers[0].ks.p.k[1]`)
/// starts in `input`: one per way of reaching it when keys repeat. Empty when the path cannot
/// be followed (a key containing `.` or `[`, a key cut short in the path, a slot id).
pub fn value_offsets(input: &[u8], path: &str) -> Vec<usize> {
    let (body, skipped) = strip_bom(input);
    let fixed;
    let text = match core::str::from_utf8(body) {
        Ok(t) => t,
        Err(_) => {
            fixed = repair_utf8(body).0;
            match core::str::from_utf8(&fixed) {
                Ok(t) => t,
                Err(_) => return Vec::new(),
            }
        }
    };
    let mut segs = Vec::new();
    // A path writes `.` only before a key, so every part after the first starts with a key,
    // which may be empty (a slot id `""` gives `slots.`). The first part starts with a key
    // unless the path starts with an index; an empty key there cannot be told apart, but the
    // root reads only known keys, so it is never on an error path.
    let parts = path.split('.').enumerate().filter(|_| !path.is_empty());
    for (n, part) in parts {
        let (key, mut rest) = match part.find('[') {
            Some(i) => part.split_at(i),
            None => (part, ""),
        };
        if n > 0 || !key.is_empty() {
            segs.push(Err(key));
        }
        while let Some(r) = rest.strip_prefix('[') {
            let Some((index, after)) = r.split_once(']') else {
                return Vec::new();
            };
            let Ok(i) = index.parse::<usize>() else {
                return Vec::new();
            };
            segs.push(Ok(i));
            rest = after;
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
