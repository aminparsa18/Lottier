//! Image assets decoded once, when a [`Composition`](crate::Composition) is built (planning.md
//! M7.4, D39): PNG, JPEG and WebP (features `png`, `jpeg`, `webp`), told apart by their first
//! bytes, into premultiplied RGBA8 shared by every player. Only images an image layer uses are
//! decoded; [`LoadOptions::max_image_pixels`] bounds their total, checked against each header
//! before decoding. An image that cannot be decoded draws nothing, with a warning.

use alloc::string::String;
use alloc::vec::Vec;

use lottier_format::model::{AssetKind, AssetSource, LayerKind};
use lottier_format::{Composition, Error, Limit, LoadOptions, WarningKind};

/// A decoded image: premultiplied RGBA8, rows of `width * 4` bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Decoded {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Vec<u8>,
    /// Half-size copies, each from the one before (2x2 box average), down to 1 pixel on the
    /// longer side: what an image shrunk on screen is sampled from (D44, as Chrome's mipmaps).
    pub(crate) mips: Vec<Level>,
}

/// One mipmap level.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Level {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Vec<u8>,
}

impl Decoded {
    /// The pixels to sample when one image pixel covers `scale` surface pixels: the full image
    /// unless it is shrunk by 2 or more, else the level `floor(log2(1 / scale))`. Returns the
    /// level's size and pixels.
    pub(crate) fn level(&self, scale: f32) -> (u32, u32, &[u8]) {
        let mut k = 0;
        let mut s = scale;
        while s <= 0.5 && k < self.mips.len() {
            s *= 2.0;
            k += 1;
        }
        match k.checked_sub(1).and_then(|i| self.mips.get(i)) {
            Some(l) => (l.width, l.height, &l.pixels),
            None => (self.width, self.height, &self.pixels),
        }
    }
}

/// The mipmap chain of a `width` x `height` image.
fn mipmaps(width: u32, height: u32, pixels: &[u8]) -> Vec<Level> {
    let mut out: Vec<Level> = Vec::new();
    let (mut w, mut h) = (width, height);
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let src = out.last().map_or(pixels, |l| &l.pixels);
        let mut dst = Vec::with_capacity(nw as usize * nh as usize * 4);
        let at = |x: u32, y: u32, c: usize| {
            let (x, y) = (x.min(w - 1) as usize, y.min(h - 1) as usize);
            u32::from(src.get((y * w as usize + x) * 4 + c).copied().unwrap_or(0))
        };
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let sum = at(2 * x, 2 * y, c)
                        + at(2 * x + 1, 2 * y, c)
                        + at(2 * x, 2 * y + 1, c)
                        + at(2 * x + 1, 2 * y + 1, c);
                    dst.push(((sum + 2) / 4) as u8);
                }
            }
        }
        out.push(Level {
            width: nw,
            height: nh,
            pixels: dst,
        });
        (w, h) = (nw, nh);
    }
    out
}

/// The decoded images of a composition, by asset index.
#[derive(Clone, Debug, Default)]
pub(crate) struct Images {
    by_asset: Vec<Option<Decoded>>,
}

impl Images {
    /// The image of asset `index`, if it was decoded.
    pub(crate) fn get(&self, index: u32) -> Option<&Decoded> {
        self.by_asset.get(index as usize)?.as_ref()
    }
}

/// Where the bytes of an external image come from: called with the asset's `u` and `p`.
pub(crate) type Resolver<'r> = &'r mut dyn FnMut(&str, &str) -> Option<Vec<u8>>;

/// Decodes every image asset an image layer refers to.
pub(crate) fn decode(
    model: &mut Composition,
    options: &LoadOptions,
    mut resolver: Option<Resolver<'_>>,
) -> Result<Images, Error> {
    let mut used = alloc::vec![false; model.assets.len()];
    for layer in &model.layers {
        if let LayerKind::Image { asset: Some(a) } = layer.kind
            && let Some(u) = used.get_mut(a.0 as usize)
        {
            *u = true;
        }
    }
    let mut images = Images {
        by_asset: alloc::vec![None; model.assets.len()],
    };
    let mut budget = options.max_image_pixels;
    let mut warnings: Vec<(WarningKind, String)> = Vec::new();
    for (i, asset) in model.assets.iter().enumerate() {
        if !used.get(i).copied().unwrap_or(false) {
            continue;
        }
        let AssetKind::Image { source, .. } = &asset.kind else {
            continue;
        };
        let path = || alloc::format!("assets[{i}]");
        let fetched;
        let bytes: &[u8] = match source {
            AssetSource::Embedded { data, .. } => data,
            AssetSource::External { dir, file } => {
                fetched = resolver.as_mut().and_then(|r| r(dir, file));
                match &fetched {
                    Some(b) => b,
                    None => {
                        warnings.push((WarningKind::MissingImage, path()));
                        continue;
                    }
                }
            }
            AssetSource::Missing => continue,
            _ => continue,
        };
        match decode_one(bytes, budget) {
            Ok(mut d) => {
                d.mips = mipmaps(d.width, d.height, &d.pixels);
                budget -= d.width as usize * d.height as usize;
                if let Some(slot) = images.by_asset.get_mut(i) {
                    *slot = Some(d);
                }
            }
            Err(Failure::TooLarge) => {
                return Err(Error::LimitExceeded {
                    limit: Limit::ImagePixels,
                    max: options.max_image_pixels as u64,
                    offset: None,
                    path: path(),
                });
            }
            Err(Failure::Bad) => warnings.push((WarningKind::BadImage, path())),
        }
    }
    for (kind, path) in warnings {
        model.report.add_warning(kind, &path);
    }
    Ok(images)
}

/// Why an image was not decoded.
#[derive(Debug, PartialEq, Eq)]
enum Failure {
    /// More pixels than are left of the budget.
    TooLarge,
    /// Unknown format, damaged, or its decoder not built in.
    Bad,
}

/// Checks a header's size against what is left of the pixel budget.
#[cfg_attr(
    not(any(feature = "png", feature = "jpeg", feature = "webp")),
    allow(dead_code)
)]
fn fits(width: u32, height: u32, budget: usize) -> Result<usize, Failure> {
    let n = (width as usize)
        .checked_mul(height as usize)
        .ok_or(Failure::TooLarge)?;
    if n == 0 {
        return Err(Failure::Bad);
    }
    if n > budget {
        return Err(Failure::TooLarge);
    }
    Ok(n)
}

fn decode_one(bytes: &[u8], budget: usize) -> Result<Decoded, Failure> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return png(bytes, budget);
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return jpeg(bytes, budget);
    }
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return webp(bytes, budget);
    }
    let _ = budget;
    Err(Failure::Bad)
}

/// Straight RGBA8 to premultiplied, in place, rounded to nearest. (JPEG has no alpha.)
#[cfg_attr(not(any(feature = "png", feature = "webp")), allow(dead_code))]
fn premultiply(px: &mut [u8]) {
    for p in px.as_chunks_mut::<4>().0 {
        let a = u32::from(p[3]);
        if a == 255 {
            continue;
        }
        for c in &mut p[..3] {
            *c = ((u32::from(*c) * a + 127) / 255) as u8;
        }
    }
}

/// Expands `n` pixels of `channels` bytes (1 grey, 2 grey + alpha, 3 RGB, 4 RGBA) to RGBA8.
#[cfg_attr(
    not(any(feature = "png", feature = "jpeg", feature = "webp")),
    allow(dead_code)
)]
fn to_rgba(src: &[u8], channels: usize, n: usize) -> Option<Vec<u8>> {
    if channels == 4 {
        return src.get(..n * 4).map(<[u8]>::to_vec);
    }
    let src = src.get(..n * channels)?;
    let mut out = Vec::with_capacity(n * 4);
    for p in src.chunks_exact(channels) {
        let rgba = match *p {
            [g] => [g, g, g, 255],
            [g, a] => [g, g, g, a],
            [r, g, b] => [r, g, b, 255],
            _ => return None,
        };
        out.extend_from_slice(&rgba);
    }
    Some(out)
}

#[cfg(feature = "png")]
fn png(bytes: &[u8], budget: usize) -> Result<Decoded, Failure> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    // Palettes and low bit depths to 8 bits, 16-bit samples to 8, transparency chunks to alpha.
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|_| Failure::Bad)?;
    let (width, height) = {
        let info = reader.info();
        (info.width, info.height)
    };
    let n = fits(width, height, budget)?;
    let size = reader.output_buffer_size().ok_or(Failure::Bad)?;
    let mut buf = alloc::vec![0; size];
    // An animated PNG's default image, as browsers show in an SVG `<image>` (first frame).
    let frame = reader.next_frame(&mut buf).map_err(|_| Failure::Bad)?;
    let channels = match frame.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return Err(Failure::Bad),
    };
    if frame.bit_depth != png::BitDepth::Eight || frame.width != width || frame.height != height {
        return Err(Failure::Bad);
    }
    let stride = frame.line_size;
    let mut packed = Vec::with_capacity(n * channels);
    for row in buf.chunks(stride).take(height as usize) {
        packed.extend_from_slice(row.get(..width as usize * channels).ok_or(Failure::Bad)?);
    }
    let mut pixels = to_rgba(&packed, channels, n).ok_or(Failure::Bad)?;
    premultiply(&mut pixels);
    Ok(Decoded {
        width,
        height,
        pixels,
        mips: Vec::new(),
    })
}

#[cfg(not(feature = "png"))]
fn png(_: &[u8], _: usize) -> Result<Decoded, Failure> {
    Err(Failure::Bad)
}

#[cfg(feature = "jpeg")]
fn jpeg(bytes: &[u8], budget: usize) -> Result<Decoded, Failure> {
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGBA)
        .set_max_width(1 << 16)
        .set_max_height(1 << 16);
    let mut decoder =
        zune_jpeg::JpegDecoder::new_with_options(std::io::Cursor::new(bytes), options);
    decoder.decode_headers().map_err(|_| Failure::Bad)?;
    let info = decoder.info().ok_or(Failure::Bad)?;
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    let n = fits(width, height, budget)?;
    let out = decoder.decode().map_err(|_| Failure::Bad)?;
    let channels = decoder
        .output_colorspace()
        .map_or(0, |c| c.num_components());
    // JPEG has no alpha: RGBA output is opaque, so it is already premultiplied.
    let pixels = to_rgba(&out, channels, n).ok_or(Failure::Bad)?;
    Ok(Decoded {
        width,
        height,
        pixels,
        mips: Vec::new(),
    })
}

#[cfg(not(feature = "jpeg"))]
fn jpeg(_: &[u8], _: usize) -> Result<Decoded, Failure> {
    Err(Failure::Bad)
}

#[cfg(feature = "webp")]
fn webp(bytes: &[u8], budget: usize) -> Result<Decoded, Failure> {
    let mut decoder =
        image_webp::WebPDecoder::new(std::io::Cursor::new(bytes)).map_err(|_| Failure::Bad)?;
    let (width, height) = decoder.dimensions();
    let n = fits(width, height, budget)?;
    let size = decoder.output_buffer_size().ok_or(Failure::Bad)?;
    let mut buf = alloc::vec![0; size];
    // An animated WebP's first frame.
    decoder.read_image(&mut buf).map_err(|_| Failure::Bad)?;
    let channels = if decoder.has_alpha() { 4 } else { 3 };
    let mut pixels = to_rgba(&buf, channels, n).ok_or(Failure::Bad)?;
    premultiply(&mut pixels);
    Ok(Decoded {
        width,
        height,
        pixels,
        mips: Vec::new(),
    })
}

#[cfg(not(feature = "webp"))]
fn webp(_: &[u8], _: usize) -> Result<Decoded, Failure> {
    Err(Failure::Bad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mipmaps_halve_and_average() {
        // 5 x 2: odd width, the last column is averaged with itself.
        let px: Vec<u8> = (0..10_u8).flat_map(|i| [i * 20, 0, 0, 200]).collect();
        let mips = mipmaps(5, 2, &px);
        let sizes: Vec<(u32, u32)> = mips.iter().map(|l| (l.width, l.height)).collect();
        assert_eq!(sizes, [(2, 1), (1, 1)]);
        // (0, 20, 100, 120) / 4 = 60; (40, 60, 140, 160) / 4 = 100.
        assert_eq!(mips[0].pixels, [60, 0, 0, 200, 100, 0, 0, 200]);
        assert_eq!(mips[1].pixels, [80, 0, 0, 200]);
        assert!(mipmaps(1, 1, &[1, 2, 3, 4]).is_empty());
    }

    #[test]
    fn level_follows_the_shrink() {
        let px = alloc::vec![0_u8; 8 * 8 * 4];
        let d = Decoded {
            width: 8,
            height: 8,
            mips: mipmaps(8, 8, &px),
            pixels: px,
        };
        let size = |s: f32| {
            let (w, h, _) = d.level(s);
            (w, h)
        };
        assert_eq!(size(3.0), (8, 8));
        assert_eq!(size(0.51), (8, 8));
        assert_eq!(size(0.5), (4, 4));
        assert_eq!(size(0.3), (4, 4));
        assert_eq!(size(0.25), (2, 2));
        assert_eq!(size(0.01), (1, 1));
        assert_eq!(size(0.0), (1, 1));
        assert_eq!(size(f32::NAN), (8, 8));
    }

    #[test]
    fn premultiplies_and_expands() {
        let mut px = [255, 128, 0, 128, 10, 20, 30, 255, 99, 99, 99, 0];
        premultiply(&mut px);
        assert_eq!(px, [128, 64, 0, 128, 10, 20, 30, 255, 0, 0, 0, 0]);
        assert_eq!(
            to_rgba(&[7, 9, 1, 2, 3], 1, 2).unwrap(),
            [7, 7, 7, 255, 9, 9, 9, 255]
        );
        assert_eq!(to_rgba(&[7, 9], 2, 1).unwrap(), [7, 7, 7, 9]);
        assert_eq!(to_rgba(&[1, 2, 3], 3, 1).unwrap(), [1, 2, 3, 255]);
        assert!(to_rgba(&[1, 2], 3, 1).is_none());
    }
}
