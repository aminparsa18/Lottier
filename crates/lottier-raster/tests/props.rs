//! Property tests for the rasterizer (planning.md §5, D17): on random polygons, including
//! self-intersecting ones, the spans are well formed and every pixel whose winding stays within
//! 0 and one sign of 1 is within 1/255 of the exact reference.

// Test helpers may panic and index: a panic is how a test fails.
#![allow(clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use common::{compare, polygon};
use lottier_geom::Affine;
use lottier_raster::FillRule;
use proptest::prelude::*;

const SIZE: usize = 24;

fn point() -> impl Strategy<Value = (f32, f32)> {
    // Reaching past every side of the surface, so clipping is exercised.
    (-8.0_f32..32.0, -8.0_f32..32.0)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn plain_pixels_are_exact(
        pts in prop::collection::vec(point(), 3..9),
        even_odd in any::<bool>(),
    ) {
        let rule = if even_odd { FillRule::EvenOdd } else { FillRule::NonZero };
        // `compare` also checks that the spans are sorted, merged and inside the surface.
        let c = compare(&polygon(&pts), &Affine::IDENTITY, 0.25, rule, SIZE, SIZE);
        prop_assert!(c.max_plain <= 1, "{:?}", c);
    }
}
