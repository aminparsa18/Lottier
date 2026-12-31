//! Geometry for Lottier, in `f32` (planning.md D14).
//!
//! - Points ([`Point`]), affine transforms ([`Affine`]), rectangles ([`Rect`]) and paths of
//!   lines and cubic beziers ([`Path`]), including building a path from Lottie's
//!   vertex-and-tangent form ([`Path::push_bezier`]).
//! - Bezier maths ([`CubicBez`]) and flattening within a tolerance ([`Path::flatten`]).
//! - Lottie's shapes with lottie-web's point placement: [`Path::push_rect`],
//!   [`Path::push_ellipse`], [`Path::push_polystar`].
//! - Measuring and cutting paths: [`PathMeasure`], trim paths ([`TrimRange`]) and dashes
//!   ([`PathMeasure::dash`]).
//! - Stroke outlines ([`Stroker`]: caps, joins, miter limit) and round corners
//!   ([`CornerRounder`]).
//!
//! Nothing here allocates per call once its buffers have grown: builders append to a `Path`
//! the caller keeps, and the stateful tools keep their scratch space between calls. It is
//! `no_std` (with `alloc`); without the default `std` feature the float functions come from
//! `libm`.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(feature = "std")]
extern crate std;

// `libm` is only called without `std` (src/math.rs), but Cargo cannot make it conditional on a
// feature being off; this keeps std builds from warning that it is unused.
#[cfg(feature = "std")]
use libm as _;

mod affine;
mod cubic;
mod dash;
mod flatten;
mod math;
mod measure;
mod path;
mod point;
mod rect;
mod round;
mod shapes;
mod stroke;
mod trim;

pub use affine::Affine;
pub use cubic::CubicBez;
pub use dash::Dashing;
pub use measure::PathMeasure;
pub use path::{BezierVertex, Elements, Path, PathEl};
pub use point::Point;
pub use rect::Rect;
pub use round::CornerRounder;
pub use shapes::{Direction, LOTTIE_KAPPA, Polystar, PolystarKind};
pub use stroke::{LineCap, LineJoin, StrokeStyle, Stroker};
pub use trim::TrimRange;
