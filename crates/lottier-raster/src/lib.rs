//! The CPU rasterizer and compositor for Lottier.
//!
//! [`Rasterizer`] turns a [`lottier_geom::Path`] (a fill, or a stroke outline from
//! `lottier_geom::Stroker`) into anti-aliased coverage, as sorted [`Spans`] per row, with the
//! non-zero or even-odd [`FillRule`] (planning.md §3.5, M3 step R1).
//!
//! Still to come in M3: surfaces and solid paint (R2), gradients (R3), span masks (R4),
//! offscreen layers and blend modes (R5), and the SIMD versions of the hot loops (R6).
//!
//! `unsafe` is denied in this crate except in the private `simd` module, the only module that
//! opts back in. Every `unsafe` block there needs a `// SAFETY:` comment, and every SIMD
//! function a test comparing it with the scalar version.

#![no_std]
#![deny(unsafe_code)]

extern crate alloc;

#[cfg(feature = "std")]
extern crate std;

mod math;
mod rasterizer;
#[allow(unsafe_code)]
mod simd;
mod spans;

pub use rasterizer::{BAND, DEFAULT_TOLERANCE, FillRule, MAX_DIMENSION, Rasterizer};
pub use spans::{Span, Spans};
