//! gzip (RFC 1952): the container of Telegram's `.tgs` stickers (planning.md D38, M7.1).
//!
//! One member is read: its header (optional fields skipped, within bounds), the deflate stream,
//! then the trailer's CRC-32 and size, both checked. Bytes after the first member are ignored
//! with a warning, as Telegram's clients read a sticker with one zlib inflate that stops at the
//! end of the first member.

use alloc::string::String;
use alloc::vec::Vec;

use super::crc32::crc32;
use super::inflate::{InflateError, inflate};
use crate::error::Error;
use crate::options::{Limit, LoadOptions};

/// The first two bytes of every gzip file.
pub(crate) const MAGIC: [u8; 2] = [0x1F, 0x8B];

/// Header flags (`FLG`).
const FHCRC: u8 = 1 << 1;
const FEXTRA: u8 = 1 << 2;
const FNAME: u8 = 1 << 3;
const FCOMMENT: u8 = 1 << 4;
/// Bits RFC 1952 reserves; a reader must reject a file that sets them.
const RESERVED: u8 = 0xE0;

/// A decompressed member.
pub(crate) struct Gunzipped {
    /// The decompressed bytes.
    pub data: Vec<u8>,
    /// Bytes follow the first member.
    pub trailing: bool,
}

fn damaged(offset: usize, message: &str) -> Error {
    Error::Container {
        offset,
        message: String::from(message),
    }
}

/// Decompresses the first member of the gzip file `input`.
pub(crate) fn gunzip(input: &[u8], options: &LoadOptions) -> Result<Gunzipped, Error> {
    let end = |at: usize| damaged(at, "gzip header ends early");
    let byte = |at: usize| input.get(at).copied().ok_or_else(|| end(at));
    if input.get(..2) != Some(&MAGIC[..]) {
        return Err(damaged(0, "not a gzip file"));
    }
    if byte(2)? != 8 {
        return Err(damaged(2, "gzip compression method is not deflate"));
    }
    let flags = byte(3)?;
    if flags & RESERVED != 0 {
        return Err(damaged(3, "gzip header sets reserved flags"));
    }
    // MTIME (4 bytes), XFL, OS.
    let mut at = 10;
    if input.len() < at {
        return Err(end(input.len()));
    }
    if flags & FEXTRA != 0 {
        let len = usize::from(u16::from_le_bytes([byte(at)?, byte(at + 1)?]));
        at = at.saturating_add(2).saturating_add(len);
        if input.len() < at {
            return Err(end(input.len()));
        }
    }
    for flag in [FNAME, FCOMMENT] {
        if flags & flag != 0 {
            // A zero-terminated string.
            let rest = input.get(at..).unwrap_or(&[]);
            let zero = rest
                .iter()
                .position(|&b| b == 0)
                .ok_or_else(|| end(input.len()))?;
            at = at.saturating_add(zero).saturating_add(1);
        }
    }
    if flags & FHCRC != 0 {
        // The header's CRC-16 is not checked: the trailer's CRC-32 covers what matters.
        at = at.saturating_add(2);
        if input.len() < at {
            return Err(end(input.len()));
        }
    }

    let body = input.get(at..).unwrap_or(&[]);
    let (data, used) = inflate(body, options.max_decompressed_bytes).map_err(|e| match e {
        InflateError::Limit(n) => Error::LimitExceeded {
            limit: Limit::DecompressedBytes,
            max: options.max_decompressed_bytes as u64,
            offset: Some(at.saturating_add(n)),
            path: String::new(),
        },
        InflateError::Truncated(n) => damaged(at.saturating_add(n), "gzip data ends early"),
        InflateError::Corrupt(n) => damaged(at.saturating_add(n), "invalid deflate data"),
    })?;

    let trailer_at = at.saturating_add(used);
    let trailer = input
        .get(trailer_at..trailer_at.saturating_add(8))
        .ok_or_else(|| damaged(input.len(), "gzip trailer missing"))?;
    let word = |i: usize| -> u32 {
        let b = |k: usize| trailer.get(i + k).copied().unwrap_or(0);
        u32::from_le_bytes([b(0), b(1), b(2), b(3)])
    };
    if word(0) != crc32(&data) {
        return Err(damaged(trailer_at, "gzip CRC-32 does not match the data"));
    }
    // ISIZE is the size modulo 2^32.
    if word(4) != data.len() as u32 {
        return Err(damaged(
            trailer_at.saturating_add(4),
            "gzip size does not match the data",
        ));
    }
    Ok(Gunzipped {
        data,
        trailing: input.len() > trailer_at.saturating_add(8),
    })
}
