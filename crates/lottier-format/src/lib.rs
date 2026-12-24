//! The Lottie data model and parser for Lottier.
//!
//! This crate will hold the immutable, index-based model of a Lottie animation (layers, shapes,
//! assets, `Property<T>` and keyframe tracks), the JSON parser with the known format variants,
//! the `FeatureReport` of unsupported features a file uses, the `LoadOptions` limits for
//! untrusted input, and the `.tgs` (gzip) and dotLottie (zip) containers behind features.
//!
//! Nothing is implemented yet (milestone M1 in `planning.md`).

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(feature = "std")]
extern crate std;

#[cfg(test)]
mod tests {
    #[test]
    fn crate_builds() {
        assert_eq!(alloc::string::String::from("{}").len(), 2);
    }
}
