//! The caller's pixel buffer.

use core::fmt;

use crate::composite;
use crate::gradient::Shader;
use crate::image::Sampler;
use crate::paint::{Color, Paint, Premul};
use crate::rasterizer::MAX_DIMENSION;
use crate::spans::Spans;

/// How a [`Surface`] stores its pixels: 4 bytes each, premultiplied alpha (planning.md D16).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PixelFormat {
    /// Red, green, blue, alpha, in that byte order.
    #[default]
    Rgba8Premul,
    /// Blue, green, red, alpha, in that byte order (Windows DIBs, Android bitmaps, rlottie's
    /// ARGB32 on little-endian machines).
    Bgra8Premul,
}

/// Why a buffer cannot be used as a [`Surface`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SurfaceError {
    /// The width or height is above [`MAX_DIMENSION`].
    TooLarge,
    /// The stride is smaller than `width * 4` bytes.
    StrideTooSmall,
    /// The buffer is smaller than `stride * (height - 1) + width * 4` bytes, or that size
    /// does not fit in `usize`.
    BufferTooSmall,
}

impl fmt::Display for SurfaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooLarge => "surface width or height is above the maximum",
            Self::StrideTooSmall => "surface stride is smaller than width * 4 bytes",
            Self::BufferTooSmall => "surface buffer is smaller than its size and stride need",
        })
    }
}

impl core::error::Error for SurfaceError {}

/// A caller's pixel buffer to draw into: `width` x `height` pixels of 4 bytes, rows `stride`
/// bytes apart. Checked once when made, so drawing never fails or panics.
#[derive(Debug)]
pub struct Surface<'a> {
    pub(crate) pixels: Pixels<'a>,
}

impl<'a> Surface<'a> {
    /// Wraps `data`. Bytes between rows (past `width * 4` in each stride) and after the last
    /// row are never touched. A zero width or height is allowed and draws nothing.
    pub fn new(
        data: &'a mut [u8],
        width: u32,
        height: u32,
        stride: usize,
        format: PixelFormat,
    ) -> Result<Self, SurfaceError> {
        if width > MAX_DIMENSION || height > MAX_DIMENSION {
            return Err(SurfaceError::TooLarge);
        }
        let row_bytes = width as usize * 4;
        if stride < row_bytes {
            return Err(SurfaceError::StrideTooSmall);
        }
        let needed = match height {
            0 => 0,
            h => stride
                .checked_mul(h as usize - 1)
                .and_then(|n| n.checked_add(row_bytes))
                .ok_or(SurfaceError::BufferTooSmall)?,
        };
        if data.len() < needed {
            return Err(SurfaceError::BufferTooSmall);
        }
        Ok(Self {
            pixels: Pixels {
                data,
                x0: 0,
                y0: 0,
                width,
                height,
                stride,
                format,
            },
        })
    }

    /// Width in pixels.
    pub fn width(&self) -> u32 {
        self.pixels.width
    }

    /// Height in pixels.
    pub fn height(&self) -> u32 {
        self.pixels.height
    }

    /// Bytes from the start of one row to the next.
    pub fn stride(&self) -> usize {
        self.pixels.stride
    }

    /// The pixel format.
    pub fn format(&self) -> PixelFormat {
        self.pixels.format
    }

    /// The buffer.
    pub fn data(&self) -> &[u8] {
        self.pixels.data
    }

    /// The pixel at (`x`, `y`) as stored, in the surface's byte order; `None` outside.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        self.pixels.pixel(x, y)
    }

    /// Sets every pixel to `color` (not blended).
    pub fn clear(&mut self, color: Color) {
        let c = self.pixels.to_order(color.premul(1.0));
        self.pixels.fill_all(c.0);
    }

    /// Paints `paint`, with `opacity` (clamped to [0, 1]; NaN paints nothing), through
    /// `spans` over the pixels already there (source-over). Spans outside the surface are cut.
    ///
    /// A gradient with a singular or non-finite transform, or non-finite points, paints nothing;
    /// one of zero length or radius paints its last colour everywhere, as SVG does.
    pub fn fill(&mut self, spans: &Spans, paint: &Paint<'_>, opacity: f32) {
        self.pixels.fill(spans, paint, opacity);
    }
}

/// A rectangle of 4-byte pixels in a buffer: the caller's surface, or an offscreen layer that
/// covers surface columns `x0..x0 + width` and rows `y0..y0 + height`. Spans and gradients are
/// always in surface coordinates.
#[derive(Debug)]
pub(crate) struct Pixels<'a> {
    pub(crate) data: &'a mut [u8],
    pub(crate) x0: u32,
    pub(crate) y0: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) stride: usize,
    pub(crate) format: PixelFormat,
}

impl Pixels<'_> {
    pub(crate) fn to_order(&self, c: Premul) -> Premul {
        match self.format {
            PixelFormat::Rgba8Premul => c,
            PixelFormat::Bgra8Premul => c.swap_rb(),
        }
    }

    /// Where surface row `y` starts in `data`; `None` outside.
    fn row_start(&self, y: u32) -> Option<usize> {
        let local = y.checked_sub(self.y0)?;
        if local >= self.height {
            return None;
        }
        self.stride.checked_mul(local as usize)
    }

    /// The pixel at surface position (`x`, `y`); `None` outside.
    pub(crate) fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        let local = x.checked_sub(self.x0)?;
        if local >= self.width {
            return None;
        }
        let i = self.row_start(y)?.checked_add(local as usize * 4)?;
        let p = self.data.get(i..i + 4)?;
        let mut out = [0; 4];
        out.copy_from_slice(p);
        Some(out)
    }

    /// The `width * 4` bytes of surface row `y`.
    pub(crate) fn row_mut(&mut self, y: u32) -> Option<&mut [u8]> {
        let start = self.row_start(y)?;
        let end = start.checked_add(self.width as usize * 4)?;
        self.data.get_mut(start..end)
    }

    /// Surface rows `y0..y0 + height`.
    pub(crate) fn rows(&self) -> core::ops::Range<u32> {
        self.y0..self.y0.saturating_add(self.height)
    }

    pub(crate) fn fill_all(&mut self, c: [u8; 4]) {
        for y in self.rows() {
            if let Some(row) = self.row_mut(y) {
                row.as_chunks_mut::<4>().0.fill(c);
            }
        }
    }

    pub(crate) fn fill(&mut self, spans: &Spans, paint: &Paint<'_>, opacity: f32) {
        let x0 = self.x0;
        let (shader, table) = match *paint {
            Paint::Solid(color) => {
                let c = self.to_order(color.premul(opacity));
                if c.0[3] == 0 {
                    return;
                }
                // Chosen once per fill (an opaque colour's edge pixels are cheaper).
                if c.0[3] == 255 {
                    for (y, row_spans) in spans.rows() {
                        if let Some(row) = self.row_mut(y) {
                            composite::fill_opaque_row(row, x0, row_spans, c.0);
                        }
                    }
                } else {
                    for (y, row_spans) in spans.rows() {
                        if let Some(row) = self.row_mut(y) {
                            composite::fill_solid_row(row, x0, row_spans, c);
                        }
                    }
                }
                return;
            }
            Paint::LinearGradient(ref g) => (Shader::linear(g), g.table),
            Paint::RadialGradient(ref g) => (Shader::radial(g), g.table),
            Paint::Image(ref image) => {
                let swap = self.format == PixelFormat::Bgra8Premul;
                let Some(sampler) = Sampler::new(image, opacity, swap) else {
                    return;
                };
                for (y, row_spans) in spans.rows() {
                    if let Some(row) = self.row_mut(y) {
                        composite::fill_image_row(row, x0, row_spans, y, &sampler);
                    }
                }
                return;
            }
        };
        let Some(shader) = shader else {
            return;
        };
        let swap = self.format == PixelFormat::Bgra8Premul;
        let table = table.quantize(opacity, swap);
        if table.iter().all(|c| c[3] == 0) {
            return;
        }
        if composite::paints_in_runs(&shader) {
            for (y, row_spans) in spans.rows() {
                if let Some(row) = self.row_mut(y) {
                    composite::fill_linear_runs(row, x0, row_spans, y, &shader, &table);
                }
            }
            return;
        }
        let opaque = table.iter().all(|c| c[3] == 255);
        let mut chunk = composite::GradientChunk::new(&table);
        for (y, row_spans) in spans.rows() {
            if let Some(row) = self.row_mut(y) {
                composite::fill_table_row(
                    row, x0, row_spans, y, &shader, &table, opaque, &mut chunk,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use alloc::vec::Vec;

    #[test]
    fn new_checks_size_stride_and_buffer() {
        let mut buf = vec![0_u8; 100];
        let rgba = PixelFormat::Rgba8Premul;
        assert!(Surface::new(&mut buf, 5, 5, 20, rgba).is_ok());
        // The last row needs only width * 4 bytes, not a whole stride.
        assert!(Surface::new(&mut buf, 4, 4, 28, rgba).is_ok()); // 3 * 28 + 16 = 100
        assert_eq!(
            Surface::new(&mut buf, 4, 4, 29, rgba).err(),
            Some(SurfaceError::BufferTooSmall)
        );
        assert_eq!(
            Surface::new(&mut buf, 5, 5, 19, rgba).err(),
            Some(SurfaceError::StrideTooSmall)
        );
        assert_eq!(
            Surface::new(&mut buf, MAX_DIMENSION + 1, 1, usize::MAX, rgba).err(),
            Some(SurfaceError::TooLarge)
        );
        assert_eq!(
            Surface::new(&mut buf, 1, 3, usize::MAX, rgba).err(),
            Some(SurfaceError::BufferTooSmall)
        );
        assert!(Surface::new(&mut [], 0, 0, 0, rgba).is_ok());
        assert!(Surface::new(&mut [], 7, 0, 28, rgba).is_ok());
    }

    #[test]
    fn clear_respects_stride_and_byte_order() {
        let mut buf = vec![9_u8; 2 * 12 + 8];
        let mut s = Surface::new(&mut buf, 2, 3, 12, PixelFormat::Bgra8Premul).unwrap();
        s.clear(Color::new(1.0, 0.5, 0.0, 1.0));
        assert_eq!(s.pixel(1, 2), Some([0, 128, 255, 255]));
        assert_eq!(s.pixel(2, 0), None);
        assert_eq!(s.pixel(0, 3), None);
        // The padding between rows is untouched.
        assert_eq!(&buf[8..12], &[9; 4]);
        assert_eq!(&buf[20..24], &[9; 4]);
    }

    /// Opaque colours take their own row loop (`fill_opaque_row`); every colour paints what
    /// `fill_solid_row` gives, at and just below full alpha, in both byte orders.
    #[test]
    fn solid_fill_equals_the_row_loop_at_any_alpha() {
        let (w, h) = (9_u32, 4_u32);
        let mut spans = Spans::new();
        spans.begin(0);
        for y in 0..h {
            spans.push(y, 1, 40 + 50 * y as u8);
            spans.push(y + 1, 3, 255);
            spans.push(y + 4, 1, 200);
            spans.end_row();
        }
        spans.finish();
        let background: Vec<u8> = (0..w * h * 4).map(|i| (i * 37 % 256) as u8).collect();
        for format in [PixelFormat::Rgba8Premul, PixelFormat::Bgra8Premul] {
            for alpha in [253, 254, 255] {
                let color = Color::new(0.9, 0.3, 0.2, alpha as f32 / 255.0);
                let mut got = background.clone();
                let mut s = Surface::new(&mut got, w, h, w as usize * 4, format).unwrap();
                s.fill(&spans, &Paint::Solid(color), 1.0);
                let c = s.pixels.to_order(color.premul(1.0));
                assert_eq!(c.0[3], alpha);
                let mut want = background.clone();
                for (y, row_spans) in spans.rows() {
                    let row = &mut want[(y * w * 4) as usize..((y + 1) * w * 4) as usize];
                    composite::fill_solid_row(row, 0, row_spans, c);
                }
                assert_eq!(got, want, "{format:?} alpha {alpha}");
            }
        }
    }
}
