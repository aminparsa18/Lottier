//! A zip reader for dotLottie archives (planning.md D38, M7.2): what the dotLottie writers
//! produce and no more. The central directory is found from its end record, every entry is
//! checked against its local header when it is read, and only stored and deflate entries are
//! read, with their CRC-32 and size checked. Zip64, encryption and multi-disk archives are
//! refused. Sizes come from the central directory, so data descriptors need no reading.
//!
//! Nothing is ever written to disk, so entry names are only compared with the names the
//! animation asks for; no name can reach outside the archive.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::crc32::crc32;
use super::inflate::{InflateError, inflate};
use crate::error::Error;
use crate::options::{Limit, LoadOptions};

const LOCAL_SIG: u32 = 0x0403_4B50;
const CENTRAL_SIG: u32 = 0x0201_4B50;
const END_SIG: u32 = 0x0605_4B50;
/// Fixed sizes of the records.
const LOCAL_LEN: usize = 30;
const CENTRAL_LEN: usize = 46;
const END_LEN: usize = 22;
/// An end record's comment is at most this long, so the record is in the last 64 KB + 22 bytes.
const MAX_COMMENT: usize = 0xFFFF;

/// Methods.
const STORED: u16 = 0;
const DEFLATE: u16 = 8;
/// General purpose flag: the entry is encrypted.
const ENCRYPTED: u16 = 1;

/// One entry of the central directory.
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    /// Where its name is in the archive.
    name_at: usize,
    name_len: usize,
    method: u16,
    flags: u16,
    crc: u32,
    compressed: usize,
    size: usize,
    /// Offset of its local header.
    local: usize,
    /// Offset of its central directory entry.
    central: usize,
}

/// An archive's directory, borrowing the archive's bytes.
#[derive(Clone, Debug)]
pub(crate) struct Archive<'a> {
    data: &'a [u8],
    entries: Vec<Entry>,
    /// How far the directory was from where the end record said (it is read from right before
    /// the end record): 0 for a sound archive. Local headers are looked for where their entry
    /// says first, then moved by this much (planning.md D48).
    shift: i64,
}

fn damaged(offset: usize, message: impl Into<String>) -> Error {
    Error::Container {
        offset,
        message: message.into(),
    }
}

/// Little-endian integers at an offset; `None` past the end.
fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    let b = data.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([*b.first()?, *b.get(1)?]))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    let b = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([
        *b.first()?,
        *b.get(1)?,
        *b.get(2)?,
        *b.get(3)?,
    ]))
}

/// Where the end of central directory record starts: the last signature whose comment ends
/// within the file.
fn find_end(data: &[u8]) -> Option<usize> {
    let last = data.len().checked_sub(END_LEN)?;
    let first = last.saturating_sub(MAX_COMMENT);
    (first..=last).rev().find(|&at| {
        u32_at(data, at) == Some(END_SIG)
            && u16_at(data, at + 20).is_some_and(|c| at + END_LEN + usize::from(c) <= data.len())
    })
}

impl<'a> Archive<'a> {
    /// Reads the central directory of the zip file `data`.
    pub(crate) fn open(data: &'a [u8], options: &LoadOptions) -> Result<Self, Error> {
        let end = find_end(data)
            .ok_or_else(|| damaged(data.len(), "zip end of central directory not found"))?;
        let field16 = |k: usize| u16_at(data, end + k).unwrap_or(0);
        let field32 = |k: usize| u32_at(data, end + k).unwrap_or(0);
        if field16(4) != 0 || field16(6) != 0 {
            return Err(damaged(end + 4, "multi-disk zip archives are not read"));
        }
        let count = field16(10);
        let cd_size = field32(12);
        let cd_at = field32(16);
        if count == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_at == 0xFFFF_FFFF {
            return Err(damaged(end, "zip64 archives are not read"));
        }
        let count = usize::from(count);
        if count > options.max_archive_entries {
            return Err(Error::LimitExceeded {
                limit: Limit::ArchiveEntries,
                max: options.max_archive_entries as u64,
                offset: Some(end + 10),
                path: String::new(),
            });
        }
        // The directory ends where the end record starts. When the stated offset disagrees but
        // a directory entry starts right before the end record, the directory is read from
        // there (planning.md D48): writers that add data in front move every offset by the same
        // amount (what Info-ZIP's `unzip` assumes), others only misstate the directory's.
        let cd_size = cd_size as usize;
        let mut cd_at = cd_at as usize;
        let mut shift: i64 = 0;
        if cd_at.checked_add(cd_size) != Some(end) {
            match end.checked_sub(cd_size) {
                Some(a) if count == 0 || u32_at(data, a) == Some(CENTRAL_SIG) => {
                    shift = a as i64 - cd_at as i64;
                    cd_at = a;
                }
                _ => {
                    return Err(damaged(
                        end + 12,
                        "zip central directory does not end at its end record",
                    ));
                }
            }
        }
        let cd_end = end;
        let mut entries = Vec::with_capacity(count);
        let mut at = cd_at;
        for _ in 0..count {
            let short = || damaged(at, "zip central directory ends early");
            if at.saturating_add(CENTRAL_LEN) > cd_end {
                return Err(short());
            }
            if u32_at(data, at) != Some(CENTRAL_SIG) {
                return Err(damaged(at, "zip central directory entry expected"));
            }
            let f16 = |k: usize| u16_at(data, at + k).map(usize::from).unwrap_or(0);
            let f32 = |k: usize| u32_at(data, at + k).unwrap_or(0);
            let name_len = f16(28);
            let next = at + CENTRAL_LEN + name_len + f16(30) + f16(32);
            if next > cd_end {
                return Err(short());
            }
            entries.push(Entry {
                name_at: at + CENTRAL_LEN,
                name_len,
                flags: f16(8) as u16,
                method: f16(10) as u16,
                crc: f32(16),
                compressed: f32(20) as usize,
                size: f32(24) as usize,
                local: f32(42) as usize,
                central: at,
            });
            at = next;
        }
        Ok(Self {
            data,
            entries,
            shift,
        })
    }

    /// Whether the directory was not where the end record said.
    pub(crate) fn shifted(&self) -> bool {
        self.shift != 0
    }

    /// Where an entry's local header is: where the entry says, or moved by the directory's
    /// shift when only that holds one.
    fn local_header(&self, e: &Entry) -> usize {
        let at_sig = |at: usize| u32_at(self.data, at) == Some(LOCAL_SIG);
        if self.shift != 0 && !at_sig(e.local) {
            let moved = i64::try_from(e.local)
                .ok()
                .and_then(|l| l.checked_add(self.shift))
                .and_then(|l| usize::try_from(l).ok());
            if let Some(m) = moved.filter(|&m| at_sig(m)) {
                return m;
            }
        }
        e.local
    }

    /// An entry's name, as stored.
    pub(crate) fn name(&self, e: &Entry) -> &'a [u8] {
        self.data
            .get(e.name_at..e.name_at.saturating_add(e.name_len))
            .unwrap_or(&[])
    }

    /// Every entry, in directory order.
    pub(crate) fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The first entry named `name` (compared as bytes).
    pub(crate) fn find(&self, name: &str) -> Option<&Entry> {
        self.entries
            .iter()
            .find(|e| self.name(e) == name.as_bytes())
    }

    /// Decompresses an entry. `budget` is what may still be decompressed
    /// ([`LoadOptions::max_decompressed_bytes`] for everything taken out of the archive);
    /// the entry's size is taken from it.
    pub(crate) fn read(
        &self,
        e: &Entry,
        budget: &mut usize,
        options: &LoadOptions,
    ) -> Result<Vec<u8>, Error> {
        let data = self.data;
        let at = self.local_header(e);
        if e.flags & ENCRYPTED != 0 {
            return Err(damaged(e.central + 8, "encrypted zip entries are not read"));
        }
        if at >= data.len() {
            return Err(damaged(
                e.central + 42,
                "zip entry's local header is outside the archive",
            ));
        }
        if u32_at(data, at) != Some(LOCAL_SIG) {
            return Err(damaged(at, "zip local header expected"));
        }
        let f16 = |k: usize| u16_at(data, at + k).map(usize::from).unwrap_or(0);
        let name_len = f16(26);
        let start = at
            .saturating_add(LOCAL_LEN)
            .saturating_add(name_len)
            .saturating_add(f16(28));
        let local_name = data.get(at + LOCAL_LEN..at + LOCAL_LEN + name_len);
        if local_name != Some(self.name(e)) {
            return Err(damaged(
                (at + LOCAL_LEN).min(data.len()),
                "zip local header does not match the central directory",
            ));
        }
        let body = data
            .get(start..start.saturating_add(e.compressed))
            .ok_or_else(|| damaged(start.min(data.len()), "zip entry data ends early"))?;
        if e.size > *budget {
            return Err(Error::LimitExceeded {
                limit: Limit::DecompressedBytes,
                max: options.max_decompressed_bytes as u64,
                offset: Some(start),
                path: String::new(),
            });
        }
        let out = match e.method {
            STORED => {
                if e.compressed != e.size {
                    return Err(damaged(start, "stored zip entry sizes differ"));
                }
                body.to_vec()
            }
            DEFLATE => match inflate(body, e.size) {
                Ok((out, _)) => out,
                Err(InflateError::Limit(n)) => {
                    return Err(damaged(start + n, "zip entry is larger than its size"));
                }
                Err(InflateError::Truncated(n)) => {
                    return Err(damaged(start + n, "zip entry data ends early"));
                }
                Err(InflateError::Corrupt(n)) => {
                    return Err(damaged(start + n, "invalid deflate data"));
                }
            },
            m => {
                return Err(damaged(
                    e.central + 10,
                    format!("zip compression method {m} is not read (only stored and deflate)"),
                ));
            }
        };
        if out.len() != e.size {
            return Err(damaged(start, "zip entry is smaller than its size"));
        }
        if crc32(&out) != e.crc {
            return Err(damaged(start, "zip entry CRC-32 does not match its data"));
        }
        *budget -= out.len();
        Ok(out)
    }
}
