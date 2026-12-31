//! The CPU rasterizer and compositor for Lottier.
//!
//! [`Rasterizer`] turns a [`lottier_geom::Path`] (a fill, or a stroke outline from
//! `lottier_geom::Stroker`) into anti-aliased coverage, as sorted [`Spans`] per row, with the
//! non-zero or even-odd [`FillRule`] (planning.md §3.5, M3 step R1). [`Surface`] wraps the
//! caller's pixel buffer (premultiplied RGBA8 or BGRA8, [`PixelFormat`]) and paints spans into
//! it with a [`Paint`], source-over, each result rounded once from the exact value (R2): a solid
//! colour, or a [`LinearGradient`] or [`RadialGradient`] (with a highlight) whose colours come
//! from a [`ColorTable`] (R3), or an [`Image`] through an [`ImagePaint`], sampled bilinearly
//! (M7.3).
//!
//! [`Spans::combine`] applies a mask to coverage with a [`MaskOp`] (add, subtract, intersect,
//! lighten, darken, difference; opacity; inverted), keeping it sparse; alpha track mattes are
//! the same operation (R4).
//!
//! [`Canvas`] draws into a surface directly or through offscreen layers ([`Layers`] keeps their
//! buffers), composited with an opacity, a mask and a [`BlendMode`] (normal, multiply, screen),
//! or used as track mattes ([`MatteKind`]: alpha, luma, and their inversions) (R5).
//!
//! The hottest blends have SSE2, AVX2 and NEON versions in the private `simd` module, equal to
//! the scalar ones (R6).
//!
//! `unsafe` is denied in this crate except in the private `simd` module, the only module that
//! opts back in. Every `unsafe` block there needs a `// SAFETY:` comment, and every SIMD
//! function a test comparing it with the scalar version.

#![no_std]
#![deny(unsafe_code)]

extern crate alloc;

#[cfg(feature = "std")]
extern crate std;

mod canvas;
mod composite;
mod gradient;
mod image;
mod mask;
mod math;
mod paint;
mod rasterizer;
#[allow(unsafe_code)]
mod simd;
mod spans;
mod surface;

pub use canvas::{Canvas, LayerError, Layers, MAX_LAYER_DEPTH, MatteKind};
pub use composite::BlendMode;
pub use gradient::{
    ColorStop, ColorTable, LinearGradient, OpacityStop, RadialGradient, TABLE_SIZE,
};
pub use image::{Image, ImagePaint};
pub use mask::{MaskMode, MaskOp};
pub use paint::{Color, Paint};
pub use rasterizer::{BAND, DEFAULT_TOLERANCE, FillRule, MAX_DIMENSION, Rasterizer};
pub use spans::{Span, Spans};
pub use surface::{PixelFormat, Surface, SurfaceError};
