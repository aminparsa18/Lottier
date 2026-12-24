//! The CPU rasterizer and compositor for Lottier.
//!
//! This crate will hold the coverage rasterizer that turns flattened paths into sparse spans
//! (non-zero and even-odd), span mask and track matte operations, offscreen layers, solid and
//! gradient paint, compositing into premultiplied 8-bit surfaces, and the SIMD versions of the
//! hot loops.
//!
//! Nothing is implemented yet (milestone M3 in `planning.md`).
//!
//! `unsafe` is denied in this crate except in the private `simd` module, the only module that
//! opts back in. Every `unsafe` block there needs a `// SAFETY:` comment, and every SIMD
//! function a test comparing it with the scalar version.

#![no_std]
#![deny(unsafe_code)]

extern crate alloc;

#[cfg(feature = "std")]
extern crate std;

#[allow(unsafe_code)]
mod simd;

#[cfg(test)]
mod tests {
    #[test]
    fn crate_builds() {
        assert_eq!(alloc::vec![0_u8; 4].len(), 4);
    }
}
