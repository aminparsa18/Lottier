//! Layer masks into the display list (planning.md M5.4, D31).
//!
//! Read from lottie-web's SVG renderer (`mask.js`, `SVGBaseElement.createContainerElements`)
//! and the spec (helpers, Mask):
//! - A layer's masks are in its own space, under its matrix (the `mask` sits on the layer's
//!   `<g>`, inside its transform), and multiply everything the layer draws, a
//!   precomposition's clipped content included, as one group with its opacity.
//! - Masks of mode `n` are skipped and do not count. The others combine in file order; the
//!   coverage starts empty, or full when the first of them subtracts or intersects
//!   (lottie-web's white rectangle).
//! - Add, subtract and intersect follow D19; lighten, darken and difference draw as add, as in
//!   lottie-web (the spec does not define them).
//! - Opacity scales the mask's coverage; an inverted mask covers `opacity·(1 − M)` everywhere
//!   (the spec's inversion; lottie-web's rectangle-plus-path is not followed).
//! - An open path has no coverage, inverted or not: lottie-web writes an empty `d` for it. A
//!   closed one is written without its `Z`, which only an expansion's stroke shows.
//! - Expansion follows lottie-web (the spec does not define it), resolved by the backend.

use lottier_format::Composition;
use lottier_format::model::{Layer, MaskMode as LottieMode};
use lottier_geom::Affine;

use super::display::{DisplayList, LayerMask, Mask, MaskMode};
use super::shapes::unit;
use super::value::{sample, sample_mask_path};

/// Whether `layer` has a mask that does something (a mode other than `n`).
pub(crate) fn has_masks(layer: &Layer) -> bool {
    layer.masks.iter().any(|m| m.mode != LottieMode::None)
}

/// Adds `layer`'s masks at `frame` to `list`, mapped to surface pixels by `matrix`, and returns
/// them as a layer's mask. Call only when [`has_masks`] is true.
pub(crate) fn push(
    comp: &Composition,
    layer: &Layer,
    frame: f32,
    matrix: Affine,
    list: &mut DisplayList,
) -> LayerMask {
    let start = list.masks.len();
    let mut full = None;
    for m in layer.masks.iter().filter(|m| m.mode != LottieMode::None) {
        let mode = match m.mode {
            LottieMode::Subtract => MaskMode::Subtract,
            LottieMode::Intersect => MaskMode::Intersect,
            _ => MaskMode::Add,
        };
        full.get_or_insert(mode != MaskMode::Add);
        // lottie-web keeps the first keyframe's closed flag for every frame.
        let closed = m.path.values().first().is_some_and(|b| b.closed);
        let mut path = list.take_path();
        if closed {
            sample_mask_path(comp, &m.path, frame, &mut path);
        }
        let path = list.push_path(path);
        let expansion = sample(&m.expansion, frame);
        list.masks.push(Mask {
            path,
            transform: matrix,
            mode,
            opacity: unit(sample(&m.opacity, frame) / 100.0),
            inverted: m.inverted && closed,
            expansion: if expansion.is_finite() {
                expansion
            } else {
                0.0
            },
        });
    }
    LayerMask {
        start: start as u32,
        len: (list.masks.len() - start) as u32,
        full: full.unwrap_or(false),
    }
}
