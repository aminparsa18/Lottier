//! Offscreen layers (planning.md §3.5, M3 step R5): draw into a layer, then composite it onto
//! what is under it with an opacity, a mask and a blend mode, or use it as a track matte.

use alloc::vec::Vec;
use core::fmt;

use lottier_geom::Rect;

use crate::composite::{self, BlendMode, div255};
use crate::math;
use crate::paint::Paint;
use crate::spans::Spans;
use crate::surface::{PixelFormat, Pixels, Surface};

/// The most layers open at once. Precompositions nest at most 32 deep by default
/// (`LoadOptions::max_precomp_depth`), and each level may need a layer and a matte.
pub const MAX_LAYER_DEPTH: usize = 128;

/// How a track matte's pixels decide what of the layer under it stays (planning.md D20).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MatteKind {
    /// Kept by the matte's alpha.
    #[default]
    Alpha,
    /// Kept by one minus the matte's alpha.
    InvertedAlpha,
    /// Kept by the matte's luma (luminance times alpha).
    Luma,
    /// Kept by one minus the matte's luma.
    InvertedLuma,
}

/// Why a layer operation was refused. Nothing changes when one is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LayerError {
    /// [`MAX_LAYER_DEPTH`] layers are already open.
    TooDeep,
    /// No layer is open to pop.
    NoLayer,
    /// A matte needs a layer under it to apply to.
    NoMatteTarget,
}

impl fmt::Display for LayerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooDeep => "too many layers open",
            Self::NoLayer => "no layer to pop",
            Self::NoMatteTarget => "a matte needs a layer under it",
        })
    }
}

impl core::error::Error for LayerError {}

/// Where an open layer sits on the surface.
#[derive(Clone, Copy, Debug, Default)]
struct Frame {
    x0: u32,
    y0: u32,
    width: u32,
    height: u32,
}

/// The buffers of offscreen layers. Keep one and reuse it across frames: a buffer stays
/// allocated once used, so a steady state allocates nothing.
#[derive(Clone, Debug, Default)]
pub struct Layers {
    /// One buffer per depth, kept between frames.
    buffers: Vec<Vec<u8>>,
    frames: Vec<Frame>,
}

impl Layers {
    /// No buffers yet.
    pub fn new() -> Self {
        Self::default()
    }
}

/// Draws into a [`Surface`], directly or through offscreen layers.
#[derive(Debug)]
pub struct Canvas<'s, 'l> {
    target: Surface<'s>,
    layers: &'l mut Layers,
}

impl<'s, 'l> Canvas<'s, 'l> {
    /// A canvas drawing into `target`, with `layers`' buffers; no layer is open.
    pub fn new(target: Surface<'s>, layers: &'l mut Layers) -> Self {
        layers.frames.clear();
        Self { target, layers }
    }

    /// Ends drawing and gives the surface back. Layers still open are dropped.
    pub fn finish(self) -> Surface<'s> {
        self.layers.frames.clear();
        self.target
    }

    /// The number of open layers.
    pub fn depth(&self) -> usize {
        self.layers.frames.len()
    }

    /// Paints through `spans` into the top layer, or the surface when none is open; see
    /// [`Surface::fill`].
    pub fn fill(&mut self, spans: &Spans, paint: &Paint<'_>, opacity: f32) {
        let format = self.target.format();
        match self.layers.frames.len().checked_sub(1) {
            None => self.target.fill(spans, paint, opacity),
            Some(top) => {
                if let Some(mut px) = layer_pixels(self.layers, top, format) {
                    px.fill(spans, paint, opacity);
                }
            }
        }
    }

    /// Opens a transparent layer covering `bounds` (rounded out to whole pixels; `None` for
    /// everything), cut to the layer or surface under it. Drawing goes into it until it is
    /// popped. A layer that covers nothing still counts, and costs nothing.
    pub fn push_layer(&mut self, bounds: Option<Rect>) -> Result<(), LayerError> {
        let depth = self.layers.frames.len();
        if depth >= MAX_LAYER_DEPTH {
            return Err(LayerError::TooDeep);
        }
        let parent = self.layers.frames.last().copied().unwrap_or(Frame {
            x0: 0,
            y0: 0,
            width: self.target.width(),
            height: self.target.height(),
        });
        let frame = match bounds {
            None => parent,
            Some(r) => clip(r, parent),
        };
        if self.layers.buffers.len() <= depth {
            self.layers.buffers.resize_with(depth + 1, Vec::new);
        }
        if let Some(buf) = self.layers.buffers.get_mut(depth) {
            buf.clear();
            buf.resize(frame.width as usize * frame.height as usize * 4, 0);
        }
        self.layers.frames.push(frame);
        Ok(())
    }

    /// Closes the top layer and composites it onto what is under it with `opacity` (clamped to
    /// [0, 1]; NaN counts as 0), through `mask` (coverage in surface coordinates; `None` for
    /// none) and with `blend`. The factor per pixel, opacity times mask coverage, is rounded to
    /// 8 bits once; each result is then rounded once from the exact formula.
    pub fn pop_layer(
        &mut self,
        opacity: f32,
        blend: BlendMode,
        mask: Option<&Spans>,
    ) -> Result<(), LayerError> {
        let depth = self.layers.frames.len();
        let top = depth.checked_sub(1).ok_or(LayerError::NoLayer)?;
        let format = self.target.format();
        let o = if opacity.is_nan() {
            0.0
        } else {
            opacity.clamp(0.0, 1.0)
        };
        let mut factor = [0_u8; 256];
        for (c, f) in (0_u32..).zip(factor.iter_mut()) {
            *f = (o * c as f32 + 0.5) as u8;
        }
        {
            let (below, above) = self.layers.buffers.split_at_mut(top);
            let (Some(src_buf), Some(&frame)) = (above.first(), self.layers.frames.get(top)) else {
                self.layers.frames.pop();
                return Ok(());
            };
            let src = LayerView {
                buf: src_buf,
                frame,
            };
            match top.checked_sub(1) {
                None => composite_layer(&mut self.target.pixels, &src, &factor, blend, mask),
                Some(under) => {
                    let (Some(dst_buf), Some(&dst_frame)) =
                        (below.get_mut(under), self.layers.frames.get(under))
                    else {
                        self.layers.frames.pop();
                        return Ok(());
                    };
                    let mut dst = pixels_of(dst_buf, dst_frame, format);
                    composite_layer(&mut dst, &src, &factor, blend, mask);
                }
            }
        }
        self.layers.frames.pop();
        Ok(())
    }

    /// Closes the top layer as a track matte for the layer under it: each of that layer's
    /// pixels is scaled by the matte's value at the same place ([`MatteKind`]; outside the
    /// matte layer its pixels count as transparent). The layer under stays open, to be popped.
    pub fn pop_matte(&mut self, kind: MatteKind) -> Result<(), LayerError> {
        let depth = self.layers.frames.len();
        let top = depth.checked_sub(1).ok_or(LayerError::NoLayer)?;
        let under = top.checked_sub(1).ok_or(LayerError::NoMatteTarget)?;
        let format = self.target.format();
        {
            let (below, above) = self.layers.buffers.split_at_mut(top);
            if let (Some(matte_buf), Some(&matte_frame), Some(dst_buf), Some(&dst_frame)) = (
                above.first(),
                self.layers.frames.get(top),
                below.get_mut(under),
                self.layers.frames.get(under),
            ) {
                let matte = LayerView {
                    buf: matte_buf,
                    frame: matte_frame,
                };
                let mut dst = pixels_of(dst_buf, dst_frame, format);
                apply_matte(&mut dst, &matte, kind, format);
            }
        }
        self.layers.frames.pop();
        Ok(())
    }
}

/// `r` rounded out to whole pixels and cut to `parent`; empty (at the parent's corner) when
/// they do not meet or `r` is not finite.
fn clip(r: Rect, parent: Frame) -> Frame {
    let px1 = parent.x0.saturating_add(parent.width);
    let py1 = parent.y0.saturating_add(parent.height);
    // `as` saturates and turns NaN into 0; NaN is excluded first so it cannot widen anything.
    let finite = r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite();
    let empty = Frame {
        x0: parent.x0,
        y0: parent.y0,
        width: 0,
        height: 0,
    };
    if !finite {
        return empty;
    }
    let lo = |v: f32, min: u32, max: u32| (math::floor(v).max(0.0) as u32).clamp(min, max);
    let hi = |v: f32, min: u32, max: u32| ((-math::floor(-v)).max(0.0) as u32).clamp(min, max);
    let (x0, x1) = (lo(r.x0, parent.x0, px1), hi(r.x1, parent.x0, px1));
    let (y0, y1) = (lo(r.y0, parent.y0, py1), hi(r.y1, parent.y0, py1));
    if x1 <= x0 || y1 <= y0 {
        return empty;
    }
    Frame {
        x0,
        y0,
        width: x1 - x0,
        height: y1 - y0,
    }
}

fn pixels_of(buf: &mut [u8], frame: Frame, format: PixelFormat) -> Pixels<'_> {
    Pixels {
        data: buf,
        x0: frame.x0,
        y0: frame.y0,
        width: frame.width,
        height: frame.height,
        stride: frame.width as usize * 4,
        format,
    }
}

fn layer_pixels(layers: &mut Layers, depth: usize, format: PixelFormat) -> Option<Pixels<'_>> {
    let frame = *layers.frames.get(depth)?;
    let buf = layers.buffers.get_mut(depth)?;
    Some(pixels_of(buf, frame, format))
}

/// A layer read as a source.
struct LayerView<'a> {
    buf: &'a [u8],
    frame: Frame,
}

impl LayerView<'_> {
    /// The pixels of surface row `y`, the first at column `frame.x0`; `None` outside.
    fn row(&self, y: u32) -> Option<&[u8]> {
        let local = y.checked_sub(self.frame.y0)?;
        if local >= self.frame.height {
            return None;
        }
        let w = self.frame.width as usize * 4;
        let start = (local as usize).checked_mul(w)?;
        self.buf.get(start..start.checked_add(w)?)
    }
}

/// Composites `src` onto `dst` (whose rectangle contains it).
fn composite_layer(
    dst: &mut Pixels<'_>,
    src: &LayerView<'_>,
    factor: &[u8; 256],
    blend: BlendMode,
    mask: Option<&Spans>,
) {
    let full = factor.get(255).copied().unwrap_or(0);
    if full == 0 {
        return; // fully transparent layer: opacity 0
    }
    let (fx0, fw) = (src.frame.x0, src.frame.width);
    let dx0 = dst.x0;
    for y in src.frame.y0..src.frame.y0.saturating_add(src.frame.height) {
        let (Some(s_row), Some(d_row)) = (src.row(y), dst.row_mut(y)) else {
            continue;
        };
        let (s_px, _) = s_row.as_chunks::<4>();
        let (d_px, _) = d_row.as_chunks_mut::<4>();
        // The destination pixels under the layer's row.
        let off = fx0.saturating_sub(dx0) as usize;
        let Some(d_px) = d_px.get_mut(off..off.saturating_add(fw as usize)) else {
            continue;
        };
        match mask {
            None => composite::blend_layer_run(d_px, s_px, full, blend),
            Some(mask) => {
                for span in mask.row(y) {
                    let a = span.x.max(fx0);
                    let b = span.x.saturating_add(span.len).min(fx0.saturating_add(fw));
                    if a >= b {
                        continue;
                    }
                    let f = factor.get(span.coverage as usize).copied().unwrap_or(0);
                    let range = (a - fx0) as usize..(b - fx0) as usize;
                    if let (Some(d), Some(s)) = (d_px.get_mut(range.clone()), s_px.get(range)) {
                        composite::blend_layer_run(d, s, f, blend);
                    }
                }
            }
        }
    }
}

/// Scales every pixel of `dst` by the matte's value at the same place.
fn apply_matte(dst: &mut Pixels<'_>, matte: &LayerView<'_>, kind: MatteKind, format: PixelFormat) {
    let bgra = format == PixelFormat::Bgra8Premul;
    let luma = move |&[c0, g, c2, _]: &[u8; 4]| {
        let (r, b) = if bgra { (c2, c0) } else { (c0, c2) };
        composite::luma(r, g, b)
    };
    // One loop per kind, so the kind is not tested per pixel.
    match kind {
        MatteKind::Alpha => matte_rows(dst, matte, 0, |m| m[3]),
        MatteKind::InvertedAlpha => matte_rows(dst, matte, 255, |m| 255 - m[3]),
        MatteKind::Luma => matte_rows(dst, matte, 0, luma),
        MatteKind::InvertedLuma => matte_rows(dst, matte, 255, move |m| 255 - luma(m)),
    }
}

/// Scales every pixel of `dst` by `value` of the matte pixel over it, or by `outside` where the
/// matte has none (an empty matte pixel's value). Each row is split once into the part the
/// matte covers and the parts it does not.
#[inline(always)]
fn matte_rows(
    dst: &mut Pixels<'_>,
    matte: &LayerView<'_>,
    outside: u8,
    value: impl Fn(&[u8; 4]) -> u8,
) {
    let (mx0, mw) = (matte.frame.x0 as usize, matte.frame.width as usize);
    let dx0 = dst.x0 as usize;
    for y in dst.rows() {
        let m_row = matte.row(y).map(|r| r.as_chunks::<4>().0);
        let Some(d_row) = dst.row_mut(y) else {
            continue;
        };
        let d_row = d_row.as_chunks_mut::<4>().0;
        let Some(m_row) = m_row else {
            scale_all(d_row, outside);
            continue;
        };
        // The matte's columns within this row: d_row[a..b] lies over m_row[a + dx0 - mx0..].
        let n = d_row.len();
        let a = mx0.saturating_sub(dx0).min(n);
        let b = (mx0 + mw).saturating_sub(dx0).clamp(a, n);
        let from = (dx0 + a).saturating_sub(mx0);
        let (head, rest) = d_row.split_at_mut(a);
        let (mid, tail) = rest.split_at_mut(b - a);
        scale_all(head, outside);
        scale_all(tail, outside);
        let m = m_row.get(from..).unwrap_or(&[]);
        for (d, p) in mid.iter_mut().zip(m) {
            scale(d, value(p));
        }
        // A matte row shorter than its frame (it never is) would leave the rest unscaled.
        if let Some(left) = mid.get_mut(m.len()..) {
            scale_all(left, outside);
        }
    }
}

/// Scales a premultiplied pixel by `g` / 255.
#[inline(always)]
fn scale(d: &mut [u8; 4], g: u8) {
    match g {
        255 => {}
        0 => *d = [0; 4],
        g => {
            for c in d.iter_mut() {
                *c = div255(*c as u32 * g as u32) as u8;
            }
        }
    }
}

fn scale_all(d: &mut [[u8; 4]], g: u8) {
    match g {
        255 => {}
        0 => d.fill([0; 4]),
        g => d.iter_mut().for_each(|p| scale(p, g)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The loop before rows were split (M6), kept to check the faster one against.
    fn apply_matte_reference(
        dst: &mut Pixels<'_>,
        matte: &LayerView<'_>,
        kind: MatteKind,
        format: PixelFormat,
    ) {
        let (ri, bi) = match format {
            PixelFormat::Rgba8Premul => (0, 2),
            PixelFormat::Bgra8Premul => (2, 0),
        };
        let value = |m: [u8; 4]| -> u8 {
            let l = || {
                composite::luma(
                    m.get(ri).copied().unwrap_or(0),
                    m[1],
                    m.get(bi).copied().unwrap_or(0),
                )
            };
            match kind {
                MatteKind::Alpha => m[3],
                MatteKind::InvertedAlpha => 255 - m[3],
                MatteKind::Luma => l(),
                MatteKind::InvertedLuma => 255 - l(),
            }
        };
        let outside = value([0; 4]);
        let (mx0, mw) = (matte.frame.x0, matte.frame.width);
        let dx0 = dst.x0;
        for y in dst.rows() {
            let m_row = matte.row(y).map(|r| r.as_chunks::<4>().0);
            let Some(d_row) = dst.row_mut(y) else {
                continue;
            };
            for (x, d) in (dx0..).zip(d_row.as_chunks_mut::<4>().0.iter_mut()) {
                let g = match (m_row, x.checked_sub(mx0)) {
                    (Some(m), Some(i)) if i < mw => {
                        m.get(i as usize).map_or(outside, |&p| value(p))
                    }
                    _ => outside,
                };
                match g {
                    255 => {}
                    0 => *d = [0; 4],
                    g => {
                        for c in d.iter_mut() {
                            *c = div255(*c as u32 * g as u32) as u8;
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn apply_matte_equals_the_pixel_by_pixel_loop() {
        // Frames that overlap in every way: inside, across each edge, apart.
        let frames = [
            frame(2, 3, 9, 7),
            frame(0, 0, 4, 4),
            frame(6, 1, 12, 3),
            frame(1, 6, 5, 9),
            frame(20, 20, 3, 3),
            frame(4, 4, 0, 0),
        ];
        let dst_frame = frame(3, 2, 10, 8);
        let mut seed = 1_u32;
        let mut byte = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            // Mostly 0 and 255, as mattes are, with values between.
            match seed >> 29 {
                0 | 1 => 0,
                2 | 3 => 255,
                _ => (seed >> 16) as u8,
            }
        };
        let kinds = [
            MatteKind::Alpha,
            MatteKind::InvertedAlpha,
            MatteKind::Luma,
            MatteKind::InvertedLuma,
        ];
        for format in [PixelFormat::Rgba8Premul, PixelFormat::Bgra8Premul] {
            for mf in frames {
                for kind in kinds {
                    let m: Vec<u8> = (0..mf.width * mf.height * 4).map(|_| byte()).collect();
                    let d: Vec<u8> = (0..dst_frame.width * dst_frame.height * 4)
                        .map(|_| byte())
                        .collect();
                    let matte = LayerView { buf: &m, frame: mf };
                    let (mut a, mut b) = (d.clone(), d);
                    apply_matte(
                        &mut pixels_of(&mut a, dst_frame, format),
                        &matte,
                        kind,
                        format,
                    );
                    apply_matte_reference(
                        &mut pixels_of(&mut b, dst_frame, format),
                        &matte,
                        kind,
                        format,
                    );
                    assert_eq!(
                        a,
                        b,
                        "{kind:?} {format:?} matte {:?}",
                        (mf.x0, mf.y0, mf.width, mf.height)
                    );
                }
            }
        }
    }

    fn frame(x0: u32, y0: u32, width: u32, height: u32) -> Frame {
        Frame {
            x0,
            y0,
            width,
            height,
        }
    }

    fn eq(a: Frame, b: Frame) -> bool {
        (a.x0, a.y0, a.width, a.height) == (b.x0, b.y0, b.width, b.height)
    }

    #[test]
    fn clip_rounds_out_and_cuts_to_the_parent() {
        let parent = frame(0, 0, 20, 10);
        assert!(eq(
            clip(Rect::new(2.5, 1.2, 7.1, 3.0), parent),
            frame(2, 1, 6, 2)
        ));
        assert!(eq(clip(Rect::new(-5.0, -5.0, 50.0, 50.0), parent), parent));
        let inner = frame(4, 3, 5, 5);
        assert!(eq(
            clip(Rect::new(0.0, 0.0, 6.5, 100.0), inner),
            frame(4, 3, 3, 5)
        ));
        for empty in [
            Rect::new(30.0, 0.0, 40.0, 5.0),
            Rect::new(5.0, 5.0, 5.0, 8.0),
            Rect::new(8.0, 0.0, 2.0, 5.0),
            Rect::new(f32::NAN, 0.0, 5.0, 5.0),
            Rect::new(0.0, 0.0, f32::INFINITY, 5.0),
        ] {
            let f = clip(empty, parent);
            assert!(f.width == 0 || f.height == 0, "{empty:?}");
        }
    }
}
