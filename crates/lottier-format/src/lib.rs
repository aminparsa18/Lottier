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
//! The `.tgs` (gzip) and dotLottie (zip) containers come in milestone M7.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(feature = "std")]
extern crate std;

mod error;
pub mod model;
mod options;
mod parse;
pub mod report;
mod validate;

pub use error::Error;

/// Prototype of a hand-written JSON reader, for the `reader_proto` benchmark only. Not part of
/// the API.
#[cfg(feature = "bench-internals")]
#[doc(hidden)]
pub mod __proto {
    pub use crate::parse::proto::{
        AnyProp, FileResult, Outcome, Which, compare, parse_all, parse_file, run, value_offsets,
    };
}
pub use model::Composition;
pub use options::{Limit, LoadOptions};
pub use report::{Feature, FeatureReport, Warning, WarningKind};

/// Parses and validates a Lottie JSON file.
///
/// The input must be UTF-8 JSON (a leading byte order mark is skipped). Limits from `options`
/// are enforced while reading, so oversized input is rejected early.
pub fn parse_json(input: &[u8], options: &LoadOptions) -> Result<Composition, Error> {
    parse::parse(input, options)
}
