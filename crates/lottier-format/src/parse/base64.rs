//! Base64 decoding for `data:` URLs (standard and URL-safe alphabets, padding optional,
//! whitespace ignored). Written here to avoid a dependency for a few lines.
//!
//! Whole groups of four characters are decoded at once through a lookup table; whitespace,
//! padding and anything else fall back to one character at a time.

use alloc::vec::Vec;

const INVALID: u8 = 0xFF;
const SPACE: u8 = 0xFE;
const PAD: u8 = 0xFD;

/// Sextet value of each byte (0-63), or one of the markers above.
// Built at compile time: an index out of range would fail the build, not panic at run time.
#[allow(clippy::indexing_slicing)]
const TABLE: [u8; 256] = {
    let mut t = [INVALID; 256];
    let mut i = 0;
    while i < 26 {
        t[b'A' as usize + i] = i as u8;
        t[b'a' as usize + i] = 26 + i as u8;
        i += 1;
    }
    let mut d = 0;
    while d < 10 {
        t[b'0' as usize + d] = 52 + d as u8;
        d += 1;
    }
    t[b'+' as usize] = 62;
    t[b'-' as usize] = 62;
    t[b'/' as usize] = 63;
    t[b'_' as usize] = 63;
    t[b'=' as usize] = PAD;
    // `u8::is_ascii_whitespace`: space, tab, line feed, form feed, carriage return.
    t[b' ' as usize] = SPACE;
    t[b'\t' as usize] = SPACE;
    t[b'\n' as usize] = SPACE;
    t[0x0C] = SPACE;
    t[b'\r' as usize] = SPACE;
    t
};

fn sextet(c: u8) -> u8 {
    // A `u8` is always in range of the 256 entries; the check compiles away.
    TABLE.get(usize::from(c)).copied().unwrap_or(INVALID)
}

/// Decodes base64 text; `None` if it contains other characters. A trailing partial group that
/// cannot form a whole byte is dropped, as most decoders do. Decoding stops at the first `=`.
pub(crate) fn decode(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3 + 3);
    let mut acc = 0u32;
    let mut bits = 0u32;
    let mut rest = text;
    loop {
        if bits == 0 {
            // Fast path: groups of four plain sextets give three bytes.
            while let [a, b, c, d, tail @ ..] = rest {
                let (a, b, c, d) = (sextet(*a), sextet(*b), sextet(*c), sextet(*d));
                if (a | b | c | d) >= 64 {
                    break;
                }
                let n = u32::from(a) << 18 | u32::from(b) << 12 | u32::from(c) << 6 | u32::from(d);
                out.extend_from_slice(&[(n >> 16) as u8, (n >> 8) as u8, n as u8]);
                rest = tail;
            }
        }
        let [c, tail @ ..] = rest else { break };
        rest = tail;
        match sextet(*c) {
            PAD => break,
            SPACE => continue,
            INVALID => return None,
            s => {
                acc = (acc << 6) | u32::from(s);
                bits += 6;
                if bits >= 8 {
                    bits -= 8;
                    out.push((acc >> bits) as u8);
                    acc &= (1 << bits) - 1;
                }
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::decode;
    use alloc::vec::Vec;

    /// The previous one-character-at-a-time decoder, as the reference.
    fn reference(text: &[u8]) -> Option<Vec<u8>> {
        let sextet = |c: u8| -> Option<u32> {
            Some(u32::from(match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' | b'-' => 62,
                b'/' | b'_' => 63,
                _ => return None,
            }))
        };
        let mut out = Vec::new();
        let (mut acc, mut bits) = (0u32, 0u32);
        for &c in text {
            if c == b'=' {
                break;
            }
            if c.is_ascii_whitespace() {
                continue;
            }
            acc = (acc << 6) | sextet(c)?;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((acc >> bits) as u8);
                acc &= (1 << bits) - 1;
            }
        }
        Some(out)
    }

    #[test]
    fn decodes_with_and_without_padding() {
        assert_eq!(decode(b"aGVsbG8=").as_deref(), Some(&b"hello"[..]));
        assert_eq!(decode(b"aGVsbG8").as_deref(), Some(&b"hello"[..]));
        assert_eq!(decode(b"aGVs\nbG8h").as_deref(), Some(&b"hello!"[..]));
        assert_eq!(decode(b"").as_deref(), Some(&b""[..]));
    }

    #[test]
    fn rejects_garbage_and_drops_partial_groups() {
        assert_eq!(decode(b"a*b"), None);
        assert_eq!(decode(b"a").as_deref(), Some(&b""[..]));
    }

    #[test]
    fn matches_the_reference_on_every_small_input() {
        // Every string of up to 3 characters over an alphabet with each kind of byte, then
        // longer pseudo-random strings, so the fast path and the fallback both get exercised.
        let alphabet = b"Az09+/-_= \n\t\r*\x0c\x80";
        let mut inputs: Vec<Vec<u8>> = Vec::new();
        for a in alphabet {
            for b in alphabet {
                for c in alphabet {
                    inputs.push([*a, *b, *c].to_vec());
                }
            }
        }
        let mut seed = 0x2545_F491u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let plain = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        for _ in 0..2000 {
            let len = (next() % 64) as usize;
            let s: Vec<u8> = (0..len)
                .map(|_| {
                    let r = next();
                    if r % 23 == 0 {
                        alphabet[(r as usize / 23) % alphabet.len()]
                    } else {
                        plain[r as usize % plain.len()]
                    }
                })
                .collect();
            inputs.push(s);
        }
        for s in &inputs {
            assert_eq!(decode(s), reference(s), "input {s:?}");
        }
    }
}
