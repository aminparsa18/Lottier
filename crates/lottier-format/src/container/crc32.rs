//! CRC-32 (ISO-HDLC, the one gzip and zip use: polynomial 0xEDB88320 reflected, initial and
//! final value all ones), eight bytes at a time through eight tables ("slicing-by-8").

/// The tables: `TABLES[0]` is the byte-at-a-time table, `TABLES[k][b]` the CRC of byte `b`
/// followed by `k` zero bytes.
// Built at compile time: an index out of range would fail the build, not panic at run time.
#[allow(clippy::indexing_slicing)]
static TABLES: [[u32; 256]; 8] = {
    let mut t = [[0u32; 256]; 8];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        t[0][i] = c;
        i += 1;
    }
    let mut k = 1;
    while k < 8 {
        let mut i = 0;
        while i < 256 {
            let prev = t[k - 1][i];
            t[k][i] = (prev >> 8) ^ t[0][(prev & 0xFF) as usize];
            i += 1;
        }
        k += 1;
    }
    t
};

/// The table entry for `b` in table `k`. Every `u8` is in range; the check compiles away.
#[inline]
fn at(k: usize, b: u32) -> u32 {
    TABLES
        .get(k)
        .and_then(|t| t.get((b & 0xFF) as usize))
        .copied()
        .unwrap_or(0)
}

/// The CRC-32 of `data`.
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    let (chunks, rest) = data.as_chunks::<8>();
    for &[b0, b1, b2, b3, b4, b5, b6, b7] in chunks {
        let lo = c ^ u32::from_le_bytes([b0, b1, b2, b3]);
        let hi = u32::from_le_bytes([b4, b5, b6, b7]);
        c = at(7, lo)
            ^ at(6, lo >> 8)
            ^ at(5, lo >> 16)
            ^ at(4, lo >> 24)
            ^ at(3, hi)
            ^ at(2, hi >> 8)
            ^ at(1, hi >> 16)
            ^ at(0, hi >> 24);
    }
    for &b in rest {
        c = (c >> 8) ^ at(0, c ^ u32::from(b));
    }
    !c
}

#[cfg(test)]
mod tests {
    use super::crc32;

    /// One bit at a time, straight from the definition.
    fn reference(data: &[u8]) -> u32 {
        let mut c = !0u32;
        for &b in data {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
        }
        !c
    }

    #[test]
    fn known_values() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(
            crc32(b"The quick brown fox jumps over the lazy dog"),
            0x414F_A339
        );
    }

    #[test]
    fn matches_bitwise_at_every_length_and_alignment() {
        let data: alloc::vec::Vec<u8> = (0..300u32).map(|i| (i * 7 + i / 3) as u8).collect();
        for start in 0..9 {
            for end in start..data.len() {
                assert_eq!(crc32(&data[start..end]), reference(&data[start..end]));
            }
        }
    }
}
