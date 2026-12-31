//! Raw deflate (RFC 1951) through `miniz_oxide` (planning.md D38), into a buffer that never
//! grows past a limit.

use alloc::boxed::Box;
use alloc::vec::Vec;

use miniz_oxide::inflate::TINFLStatus;
use miniz_oxide::inflate::core::{DecompressorOxide, decompress, inflate_flags};

/// Why a deflate stream could not be read. Each carries how many input bytes were read.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum InflateError {
    /// The output would pass the limit.
    Limit(usize),
    /// The input ends before the stream does.
    Truncated(usize),
    /// The stream is not valid deflate data.
    Corrupt(usize),
}

/// The smallest buffer tried first, so tiny streams do not regrow many times.
const FIRST_SIZE: usize = 4096;

/// Decompresses the raw deflate stream at the start of `input`, into at most `limit` bytes.
/// Returns the data and the number of input bytes the stream took (what follows it is the
/// container's).
pub(crate) fn inflate(input: &[u8], limit: usize) -> Result<(Vec<u8>, usize), InflateError> {
    let flags = inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;
    // Text compresses about 4-10 times; start there and double, never past the limit.
    let first = input.len().saturating_mul(4).max(FIRST_SIZE).min(limit);
    let mut out: Vec<u8> = alloc::vec![0; first];
    let mut state = Box::new(DecompressorOxide::new());
    let mut rest = input;
    let mut written = 0;
    loop {
        let (status, read, wrote) = decompress(&mut state, rest, &mut out, written, flags);
        written = written.saturating_add(wrote);
        rest = rest.get(read..).unwrap_or(&[]);
        let consumed = input.len().saturating_sub(rest.len());
        match status {
            TINFLStatus::Done => {
                out.truncate(written);
                return Ok((out, consumed));
            }
            TINFLStatus::HasMoreOutput => {
                if out.len() >= limit {
                    return Err(InflateError::Limit(consumed));
                }
                let grown = out.len().saturating_mul(2).min(limit);
                out.resize(grown, 0);
            }
            TINFLStatus::NeedsMoreInput | TINFLStatus::FailedCannotMakeProgress => {
                return Err(InflateError::Truncated(consumed));
            }
            _ => return Err(InflateError::Corrupt(consumed)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{InflateError, inflate};

    /// "hello hello hello\n" as raw deflate (a fixed-Huffman block with a back-reference).
    const HELLO: &[u8] = &[
        0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x57, 0xc8, 0x40, 0x90, 0x5c, 0x00,
    ];

    #[test]
    fn reads_a_stream_and_reports_its_length() {
        let mut input = HELLO.to_vec();
        input.extend_from_slice(b"trailer");
        let (data, used) = inflate(&input, 1 << 20).unwrap();
        assert_eq!(data, b"hello hello hello\n");
        assert_eq!(used, HELLO.len());
    }

    #[test]
    fn stops_at_the_limit() {
        assert!(matches!(inflate(HELLO, 17), Err(InflateError::Limit(_))));
        assert_eq!(inflate(HELLO, 18).unwrap().0.len(), 18);
    }

    #[test]
    fn truncated_and_corrupt() {
        assert!(matches!(
            inflate(&HELLO[..5], 1 << 20),
            Err(InflateError::Truncated(_))
        ));
        assert!(matches!(
            inflate(&[0xff; 8], 1 << 20),
            Err(InflateError::Corrupt(_))
        ));
        assert!(matches!(
            inflate(&[], 1 << 20),
            Err(InflateError::Truncated(0))
        ));
    }
}
