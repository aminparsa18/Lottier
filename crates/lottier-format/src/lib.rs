//! The Lottie data model and parser for Lottier.
//!
//! This crate holds the immutable, index-based model of a Lottie animation. The parser comes
//! in the next commit.

#![no_std]
#![forbid(unsafe_code)]
#![allow(dead_code)]

extern crate alloc;

#[cfg(feature = "std")]
extern crate std;

mod error;
pub mod model;
mod options;
pub mod report;

pub use error::Error;
pub use model::Composition;
pub use options::{Limit, LoadOptions};
pub use report::{Feature, FeatureReport, Warning, WarningKind};
