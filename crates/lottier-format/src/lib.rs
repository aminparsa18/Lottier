//! The Lottie data model and parser for Lottier.
//!
//! [`parse_json`] reads a Lottie JSON file into a [`Composition`]: an immutable, index-based
//! model of the whole format (including the parts Lottier v1 does not render), with a
//! [`FeatureReport`] of what the file uses and what was wrong but recoverable. Every quantity
//! that grows with the input is bounded by [`LoadOptions`], and nothing panics on bad input:
//! every failure is an [`Error`] with a byte offset and a JSON path.
//!
//! ```
//! let json = br#"{"v":"5.7.4","fr":30,"ip":0,"op":60,"w":100,"h":100,"layers":[]}"#;
//! let comp = lottier_format::parse_json(json, &lottier_format::LoadOptions::default())?;
//! assert_eq!(comp.frame_count(), 60.0);
//! # Ok::<(), lottier_format::Error>(())
//! ```
//!
//! [`parse`] also reads Telegram's `.tgs` stickers (gzip, feature `gzip`) and dotLottie
//! archives (zip, feature `dotlottie`: their initial animation; [`DotLottie`] reads the others).

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(feature = "std")]
extern crate std;

mod container;
mod error;
pub mod model;
mod options;
mod parse;
pub mod report;
mod validate;

pub use error::Error;

/// Checks on error offsets for this crate's tests and the fuzz targets (feature
/// `test-support`). Not part of the API.
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod __test_support {
    pub use crate::parse::check::{check_offsets, value_offsets};
}
#[cfg(feature = "dotlottie")]
pub use container::dotlottie::DotLottie;
pub use model::Composition;
pub use options::{Limit, LoadOptions};
pub use report::{Feature, FeatureReport, Warning, WarningKind};

/// Parses and validates a Lottie file: JSON, or JSON in a container, told apart by the first
/// bytes (`1F 8B` gzip, as in Telegram's `.tgs`; `PK` zip, as in dotLottie; anything else JSON).
///
/// [`LoadOptions::max_input_bytes`] bounds `input`; [`LoadOptions::max_decompressed_bytes`]
/// bounds what a container holds. Offsets in errors from inside a container count bytes of the
/// decompressed JSON, except [`Error::Container`]'s, which count bytes of `input`.
pub fn parse(input: &[u8], options: &LoadOptions) -> Result<Composition, Error> {
    container::parse(input, options)
}

/// The JSON inside a Telegram `.tgs` sticker (gzip), decompressed and checked, without parsing
/// it: for tools that hand it to another player. Bounded by
/// [`LoadOptions::max_decompressed_bytes`].
#[cfg(feature = "gzip")]
pub fn gunzip(input: &[u8], options: &LoadOptions) -> Result<alloc::vec::Vec<u8>, Error> {
    container::gunzip(input, options)
}

/// Parses and validates a Lottie JSON file.
///
/// The input must be UTF-8 JSON (a leading byte order mark is skipped). Limits from `options`
/// are enforced while reading, so oversized input is rejected early.
pub fn parse_json(input: &[u8], options: &LoadOptions) -> Result<Composition, Error> {
    parse::parse(input, options)
}
