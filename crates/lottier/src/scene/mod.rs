//! Scene evaluation: the load-time compile of a composition into a render program, and the
//! per-frame evaluation that produces a backend-neutral display list.
//!
//! Kept inside `lottier` until its boundary is clear, then split into `lottier-scene`
//! (planning.md §3.2). Milestone M4 builds it in steps (planning.md, M4):
//! - S1 (here): the render program ([`program::Program`]), layer transforms and the viewport fit;
//! - S2: shapes and paints into a display list;
//! - S3: the raster backend and the `Player` that owns the per-frame buffers.
//!
//! M4 evaluates every property at one value ([`value::sample`]); keyframe interpolation is M5.

// Nothing outside the tests calls the scene until S3's `Player` does.
#![cfg_attr(not(test), allow(dead_code))]

mod program;
mod transform;
mod value;
mod viewport;
