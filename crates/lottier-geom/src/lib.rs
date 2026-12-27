//! Geometry for Lottier, in `f32` (planning.md D14).
//!
//! Points ([`Point`]), affine transforms ([`Affine`]), rectangles ([`Rect`]) and paths of lines
//! and cubic beziers ([`Path`]), including building a path from Lottie's vertex-and-tangent form
//! ([`Path::push_bezier`]).
//!
//! Still to come in milestone M2 (`planning.md`): bezier maths and adaptive flattening, path
//! measuring and trimming, the shape builders for rectangles, ellipses and polystars, stroking
//! (caps, joins, miter limit) and dashing.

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
