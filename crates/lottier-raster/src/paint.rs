//! Colours and paint.

use crate::gradient::{LinearGradient, RadialGradient};
use crate::image::ImagePaint;

/// A colour with straight (not premultiplied) alpha, each channel from 0 to 1, in the stored
/// (sRGB-encoded) values, as Lottie files give them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Color {
    /// Red.
    pub r: f32,
    /// Green.
    pub g: f32,
    /// Blue.
    pub b: f32,
    /// Opacity: 0 transparent, 1 opaque.
    pub a: f32,
}

impl Color {
    /// Transparent black.
    pub const TRANSPARENT: Self = Self::new(0.0, 0.0, 0.0, 0.0);
    /// Opaque black.
    pub const BLACK: Self = Self::new(0.0, 0.0, 0.0, 1.0);
    /// Opaque white.
    pub const WHITE: Self = Self::new(1.0, 1.0, 1.0, 1.0);

    /// A colour from straight channels in [0, 1].
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// A colour from straight 8-bit channels.
    pub fn from_rgba8(r: u8, g: u8, b: u8, a: u8) -> Self {
        let f = |v: u8| v as f32 / 255.0;
        Self::new(f(r), f(g), f(b), f(a))
    }

    /// Premultiplied 8-bit RGBA, with `opacity` multiplied into the alpha. Channels and opacity
    /// are clamped to [0, 1]; NaN counts as 0.
    pub(crate) fn premul(self, opacity: f32) -> Premul {
        let a = unit(self.a) * unit(opacity);
        let q = |v: f32| to_u8(v * a);
        Premul([q(unit(self.r)), q(unit(self.g)), q(unit(self.b)), to_u8(a)])
    }
}

/// `v` clamped to [0, 1], NaN as 0 (`f32::clamp` would keep NaN).
pub(crate) fn unit(v: f32) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) }
}

/// [0, 1] to 0..=255, rounded.
fn to_u8(v: f32) -> u8 {
    // `as` saturates; v is in [0, 1] here.
    (v * 255.0 + 0.5) as u8
}

/// A premultiplied 8-bit colour, channels in RGBA order; no channel is above alpha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Premul(pub(crate) [u8; 4]);

impl Premul {
    /// The same colour with red and blue swapped (RGBA to BGRA and back).
    pub(crate) fn swap_rb(self) -> Self {
        let [r, g, b, a] = self.0;
        Self([b, g, r, a])
    }
}

/// What a fill paints with.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum Paint<'a> {
    /// One colour everywhere.
    Solid(Color),
    /// A linear gradient.
    LinearGradient(LinearGradient<'a>),
    /// A radial gradient, with an optional highlight (focal point).
    RadialGradient(RadialGradient<'a>),
    /// An image, sampled bilinearly.
    Image(ImagePaint<'a>),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn premul_rounds_and_clamps() {
        assert_eq!(
            Color::new(1.0, 0.5, 0.0, 0.5).premul(1.0).0,
            [128, 64, 0, 128]
        );
        assert_eq!(Color::WHITE.premul(0.25).0, [64, 64, 64, 64]);
        assert_eq!(
            Color::new(2.0, -1.0, 0.5, 1.0).premul(1.0).0,
            [255, 0, 128, 255]
        );
        assert_eq!(Color::new(1.0, 1.0, 1.0, 3.0).premul(2.0).0, [255; 4]);
        let nan = f32::NAN;
        assert_eq!(
            Color::new(nan, 1.0, 1.0, 1.0).premul(1.0).0,
            [0, 255, 255, 255]
        );
        assert_eq!(Color::new(1.0, 1.0, 1.0, nan).premul(1.0).0, [0; 4]);
        assert_eq!(Color::WHITE.premul(nan).0, [0; 4]);
        assert_eq!(
            Color::from_rgba8(255, 0, 51, 255),
            Color::new(1.0, 0.0, 0.2, 1.0)
        );
    }

    #[test]
    fn premul_channels_never_exceed_alpha() {
        for a in 0..=255_u8 {
            for v in [0_u8, 1, 127, 128, 254, 255] {
                let p = Color::from_rgba8(v, v, v, a).premul(1.0).0;
                assert!(p[0] <= p[3], "{v} {a} {p:?}");
            }
        }
    }
}
