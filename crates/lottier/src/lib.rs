//! Lottier: a Lottie animation renderer.
//!
//! This is the public facade. It will hold `Composition` (a parsed, immutable animation shared
//! with `Arc`), `Player` (per-playback state: caches, keyframe cursors, dynamic property
//! overrides), `Surface` (the caller's pixel buffer) and the single `Error` type.
//!
//! Scene evaluation (load-time compile and per-frame evaluation into a display list) lives in
//! this crate for now and moves to its own `lottier-scene` crate once its boundary is clear.
//!
//! Nothing is public yet: milestone M4 is building the scene (planning.md, M4).

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(feature = "std")]
extern crate std;

// Not used until S3 draws the display list; this keeps the dependency edge.
use lottier_raster as _;

mod scene;

#[cfg(test)]
mod tests {
    #[test]
    fn crate_builds() {
        assert_eq!(alloc::vec![(); 3].len(), 3);
    }
}
