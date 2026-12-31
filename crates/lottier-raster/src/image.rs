//! Images as paint (planning.md M7.3): premultiplied RGBA8 pixels mapped to the surface by an
//! affine transform, sampled bilinearly at each surface pixel's centre.
//!
//! An image is drawn as a fill of the area it covers (its rectangle, or any path) with an
//! [`ImagePaint`], so coverage, masks, clips, layers and mattes apply to it as to any fill
//! (D25). Each surface pixel centre is mapped back into the image; the four texels around that
//! point (texel centres at half-integers) are mixed by distance, positions outside the image
//! clamped to its edge. The colour is multiplied by the fill's opacity and rounded to 8 bits
//! once, then composited with the pixel's coverage as a solid colour is.

use lottier_geom::{Affine, Point, Rect};

use crate::math;
use crate::paint::{Premul, unit};

/// Premultiplied RGBA8 pixels, rows of `width * 4` bytes with no padding, top row first. No
/// channel should be above alpha; one that is is clamped to it when sampled.
#[derive(Clone, Copy, Debug)]
pub struct Image<'a> {
    data: &'a [u8],
    width: u32,
    height: u32,
}

impl<'a> Image<'a> {
    /// An image of `width` x `height` pixels; `None` unless `data` holds exactly
    /// `width * height * 4` bytes, or if either side is 0.
    pub fn new(data: &'a [u8], width: u32, height: u32) -> Option<Self> {
        let len = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        (width > 0 && height > 0 && data.len() == len).then_some(Self {
            data,
            width,
            height,
        })
    }

    /// Width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// The pixel at offset `i` (a multiple of 4 inside the data).
    #[inline]
    fn at(&self, i: usize) -> [f32; 4] {
        match self.data.get(i..i + 4) {
            Some(&[r, g, b, a]) => [f32::from(r), f32::from(g), f32::from(b), f32::from(a)],
            _ => [0.0; 4],
        }
    }
}

/// Paint with an image: image pixel (x, y) covers `[x, x + 1] x [y, y + 1]` in image space,
/// which `transform` maps to the surface.
#[derive(Clone, Copy, Debug)]
pub struct ImagePaint<'a> {
    /// The pixels.
    pub image: Image<'a>,
    /// From image space (pixels) to the surface.
    pub transform: Affine,
    /// The part of the image that may be sampled, in image pixels; `None` for all of it.
    /// Samples are clamped half a pixel inside it, as if the image were cropped to it first
    /// (Skia's strict source rectangle: how Chrome draws an SVG `<image>` cut by a `slice`
    /// fit, so that texels outside the visible part never blend in).
    pub source: Option<Rect>,
}

/// An [`ImagePaint`] ready to sample: the inverse transform and the fill's opacity.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sampler<'a> {
    image: Image<'a>,
    inv: Affine,
    /// Where sample points are clamped: `[x0, x1] x [y0, y1]` in image pixels.
    clamp: Rect,
    opacity: f32,
    swap: bool,
}

impl<'a> Sampler<'a> {
    /// `None` paints nothing: a singular or non-finite transform, or no opacity. `swap`: the
    /// surface is BGRA.
    pub(crate) fn new(paint: &ImagePaint<'a>, opacity: f32, swap: bool) -> Option<Self> {
        let opacity = unit(opacity);
        if opacity == 0.0 || !paint.transform.is_finite() {
            return None;
        }
        let inv = paint.transform.invert()?;
        let (w, h) = (paint.image.width as f32, paint.image.height as f32);
        let src = paint.source.unwrap_or(Rect::new(0.0, 0.0, w, h));
        if !(src.x0.is_finite() && src.y0.is_finite() && src.x1.is_finite() && src.y1.is_finite()) {
            return None;
        }
        // Cut to the image, then half a pixel in (to the middle when less than a pixel wide).
        let inset = |a: f32, b: f32, size: f32| {
            let (a, b) = (a.max(0.0).min(size), b.max(0.0).min(size));
            let (lo, hi) = (a.min(b) + 0.5, a.max(b) - 0.5);
            if lo <= hi {
                (lo, hi)
            } else {
                ((a + b) / 2.0, (a + b) / 2.0)
            }
        };
        let (x0, x1) = inset(src.x0, src.x1, w);
        let (y0, y1) = inset(src.y0, src.y1, h);
        inv.is_finite().then_some(Self {
            image: paint.image,
            inv,
            clamp: Rect::new(x0, y0, x1, y1),
            opacity,
            swap,
        })
    }

    /// The image point under surface point (`px`, `py`), and its change per surface column.
    #[inline]
    pub(crate) fn map(&self, px: f32, py: f32) -> (Point, Point) {
        let p = self.inv.apply(Point::new(px, py));
        (p, Point::new(self.inv.a, self.inv.b))
    }

    /// The premultiplied colour at image point `p`, in the surface's channel order.
    #[inline]
    pub(crate) fn sample(&self, p: Point) -> Premul {
        // `max` then `min` rather than `clamp`, which panics on NaN bounds (they cannot be NaN
        // here) and keeps a NaN point NaN (it samples as transparent).
        let c = &self.clamp;
        let (u, v) = (p.x.max(c.x0).min(c.x1) - 0.5, p.y.max(c.y0).min(c.y1) - 0.5);
        let (fu, fv) = (math::floor(u), math::floor(v));
        let (tx, ty) = (u - fu, v - fv);
        // `as` saturates (and maps NaN to 0); the block is clamped to the image below.
        let (x0, y0) = (fu as i64, fv as i64);
        // The 2x2 block's columns and rows, clamped once.
        let img = &self.image;
        let (w, h) = (i64::from(img.width) - 1, i64::from(img.height) - 1);
        let xa = x0.clamp(0, w) as usize;
        let xb = x0.saturating_add(1).clamp(0, w) as usize;
        let row = img.width as usize * 4;
        let ya = y0.clamp(0, h) as usize * row;
        let yb = y0.saturating_add(1).clamp(0, h) as usize * row;
        let [a, b, c, d] = [
            img.at(ya + xa * 4),
            img.at(ya + xb * 4),
            img.at(yb + xa * 4),
            img.at(yb + xb * 4),
        ];
        let mut out = [0_u8; 4];
        let corners = a.into_iter().zip(b).zip(c.into_iter().zip(d));
        for (o, ((a, b), (c, d))) in out.iter_mut().zip(corners) {
            let top = a + (b - a) * tx;
            let bottom = c + (d - c) * tx;
            let v = (top + (bottom - top) * ty) * self.opacity;
            // `as` saturates; NaN cannot occur (finite texels and weights in [0, 1]).
            *o = (v + 0.5) as u8;
        }
        let [r, g, bl, al] = out;
        let c = Premul([r.min(al), g.min(al), bl.min(al), al]);
        if self.swap { c.swap_rb() } else { c }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn new_checks_the_size() {
        let px = vec![0_u8; 2 * 3 * 4];
        assert!(Image::new(&px, 2, 3).is_some());
        assert!(Image::new(&px, 3, 2).is_some());
        assert!(Image::new(&px, 2, 2).is_none());
        assert!(Image::new(&px, 0, 6).is_none());
        assert!(Image::new(&[], 0, 0).is_none());
        assert!(Image::new(&px, u32::MAX, u32::MAX).is_none());
    }

    #[test]
    fn samples_texel_centres_exactly_and_clamps_edges() {
        // 2x1: red, then half-transparent blue.
        let px = [255, 0, 0, 255, 0, 0, 128, 128];
        let image = Image::new(&px, 2, 1).unwrap();
        let paint = ImagePaint {
            image,
            transform: Affine::IDENTITY,
            source: None,
        };
        let s = Sampler::new(&paint, 1.0, false).unwrap();
        assert_eq!(s.sample(Point::new(0.5, 0.5)).0, [255, 0, 0, 255]);
        assert_eq!(s.sample(Point::new(1.5, 0.5)).0, [0, 0, 128, 128]);
        // Halfway: the average of the two, rounded.
        assert_eq!(s.sample(Point::new(1.0, 0.5)).0, [128, 0, 64, 192]);
        // Outside: the nearest edge texel.
        assert_eq!(s.sample(Point::new(-5.0, -9.0)).0, [255, 0, 0, 255]);
        assert_eq!(s.sample(Point::new(1e30, 7.0)).0, [0, 0, 128, 128]);
        let bgra = Sampler::new(&paint, 0.5, true).unwrap();
        assert_eq!(bgra.sample(Point::new(0.5, 0.5)).0, [0, 0, 128, 128]);
    }

    #[test]
    fn nothing_to_paint() {
        let px = [255; 4];
        let image = Image::new(&px, 1, 1).unwrap();
        let paint = |transform| ImagePaint {
            image,
            transform,
            source: None,
        };
        let singular = Affine::new(0.0, 0.0, 0.0, 0.0, 1.0, 1.0);
        assert!(Sampler::new(&paint(singular), 1.0, false).is_none());
        let nan = Affine::new(f32::NAN, 0.0, 0.0, 1.0, 0.0, 0.0);
        assert!(Sampler::new(&paint(nan), 1.0, false).is_none());
        assert!(Sampler::new(&paint(Affine::IDENTITY), 0.0, false).is_none());
        assert!(Sampler::new(&paint(Affine::IDENTITY), f32::NAN, false).is_none());
    }
}
