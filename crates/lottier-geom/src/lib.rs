//! Geometry for Lottier, in `f32`.
//!
//! This crate will hold points, affine transforms, paths and cubic beziers, plus the operations
//! the renderer needs on them: adaptive flattening, stroking (caps, joins, miter limit), dashing,
//! path measuring and trimming, and the shape builders for rectangles, ellipses and polystars.
//!
//! Nothing is implemented yet (milestone M2 in `planning.md`).

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(feature = "std")]
extern crate std;

#[cfg(test)]
mod tests {
    #[test]
    fn crate_builds() {
        assert_eq!(alloc::vec![1.0_f32, 2.0].len(), 2);
    }
}
