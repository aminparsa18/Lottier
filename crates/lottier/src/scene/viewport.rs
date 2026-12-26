//! How the composition is placed on the output surface.

use lottier_geom::{Affine, Rect};

/// The composition-to-surface transform and the clip rectangle, in surface pixels.
///
/// lottie-web's SVG renderer sets `viewBox="0 0 w h"` with `preserveAspectRatio="xMidYMid
/// meet"` by default: the composition is scaled uniformly to fit inside the surface and centred
/// along the other axis. Its root group is clipped to the composition rectangle (a `clipPath`
/// of `0 0 w h` in `SVGRendererBase.js`), so nothing is drawn in the margins, even content
/// placed outside the composition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Viewport {
    /// Composition coordinates to surface pixels.
    pub(crate) transform: Affine,
    /// The composition rectangle on the surface; nothing is drawn outside it.
    pub(crate) clip: Rect,
}

impl Viewport {
    /// Fits a `comp_w` x `comp_h` composition into a `width` x `height` surface, or `None` when
    /// either is empty (nothing can be drawn).
    pub(crate) fn fit(comp_w: u32, comp_h: u32, width: u32, height: u32) -> Option<Self> {
        if comp_w == 0 || comp_h == 0 || width == 0 || height == 0 {
            return None;
        }
        // f64: u32 sizes are exact, and the scale is rounded to f32 once.
        let (cw, ch) = (f64::from(comp_w), f64::from(comp_h));
        let (w, h) = (f64::from(width), f64::from(height));
        let s = (w / cw).min(h / ch);
        let (tx, ty) = ((w - cw * s) * 0.5, (h - ch * s) * 0.5);
        Some(Self {
            transform: Affine::new(s as f32, 0.0, 0.0, s as f32, tx as f32, ty as f32),
            clip: Rect::new(
                tx as f32,
                ty as f32,
                (tx + cw * s) as f32,
                (ty + ch * s) as f32,
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_size_is_identity() {
        let v = Viewport::fit(100, 50, 100, 50).unwrap();
        assert_eq!(v.transform, Affine::IDENTITY);
        assert_eq!(v.clip, Rect::new(0.0, 0.0, 100.0, 50.0));
    }

    #[test]
    fn fits_and_centres() {
        // Wider surface: scaled by the height, centred horizontally.
        let v = Viewport::fit(100, 50, 400, 100).unwrap();
        assert_eq!(v.transform, Affine::new(2.0, 0.0, 0.0, 2.0, 100.0, 0.0));
        assert_eq!(v.clip, Rect::new(100.0, 0.0, 300.0, 100.0));
        // Taller surface: scaled by the width, centred vertically.
        let v = Viewport::fit(100, 100, 50, 80).unwrap();
        assert_eq!(v.transform, Affine::new(0.5, 0.0, 0.0, 0.5, 0.0, 15.0));
        assert_eq!(v.clip, Rect::new(0.0, 15.0, 50.0, 65.0));
    }

    #[test]
    fn empty_sizes_draw_nothing() {
        assert_eq!(Viewport::fit(0, 10, 10, 10), None);
        assert_eq!(Viewport::fit(10, 0, 10, 10), None);
        assert_eq!(Viewport::fit(10, 10, 0, 10), None);
        assert_eq!(Viewport::fit(10, 10, 10, 0), None);
    }
}
