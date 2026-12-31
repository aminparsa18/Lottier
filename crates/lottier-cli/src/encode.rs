//! Output formats for `lottier render` (planning.md M7.5, D40): a PNG, a PNG sequence, APNG
//! (the `png` crate), GIF (the `gif` crate and its quantizer) and animated WebP (lossless frames
//! from `image-webp`, in a RIFF container written here).
//!
//! Frames arrive as straight RGBA8, one after another, each shown for `delay` seconds.

use std::fs::File;
use std::io::{BufWriter, Write};

/// An output format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Format {
    /// One PNG, or a numbered sequence when the output name has a `%d` pattern.
    Png,
    /// An animated PNG.
    Apng,
    /// An animated GIF.
    Gif,
    /// An animated WebP.
    Webp,
}

impl Format {
    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "png" => Some(Self::Png),
            "apng" => Some(Self::Apng),
            "gif" => Some(Self::Gif),
            "webp" => Some(Self::Webp),
            _ => None,
        }
    }

    /// From a file name's extension.
    pub(crate) fn from_path(path: &str) -> Option<Self> {
        Self::parse(std::path::Path::new(path).extension()?.to_str()?)
    }
}

/// Most frames one render writes.
pub(crate) const MAX_FRAMES: usize = 100_000;

/// `A..B[:STEP]`: frames `A`, `A + STEP`, … before `B` (`STEP` 1 by default). Either end may
/// be left out (`..60`, `30..`): the animation's in or out point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FrameRange {
    pub(crate) start: Option<f32>,
    pub(crate) end: Option<f32>,
    pub(crate) step: f32,
}

impl FrameRange {
    pub(crate) fn parse(s: &str) -> Option<Self> {
        let (range, step) = match s.split_once(':') {
            Some((r, st)) => (r, st.parse::<f32>().ok()?),
            None => (s, 1.0),
        };
        let (a, b) = range.split_once("..")?;
        let end = |v: &str| -> Option<Option<f32>> {
            if v.is_empty() {
                return Some(None);
            }
            let f: f32 = v.parse().ok()?;
            f.is_finite().then_some(Some(f))
        };
        let r = Self {
            start: end(a)?,
            end: end(b)?,
            step,
        };
        (step.is_finite() && step > 0.0).then_some(r)
    }

    /// The frames, given the animation's in and out points; an error past [`MAX_FRAMES`] or
    /// for an empty range.
    pub(crate) fn frames(&self, in_point: f32, out_point: f32) -> Result<Vec<f32>, String> {
        let (a, b) = (
            self.start.unwrap_or(in_point),
            self.end.unwrap_or(out_point),
        );
        let mut out = Vec::new();
        let mut i = 0_u32;
        loop {
            let f = a + self.step * i as f32;
            if f >= b {
                break;
            }
            if out.len() == MAX_FRAMES {
                return Err(format!("more than {MAX_FRAMES} frames"));
            }
            out.push(f);
            i += 1;
        }
        if out.is_empty() {
            return Err(format!("no frames in {a}..{b}"));
        }
        Ok(out)
    }
}

/// A `%d` or `%0Nd` pattern in a file name, with frame `index` written in: `None` when the name
/// has no pattern.
pub(crate) fn numbered(pattern: &str, index: usize) -> Option<String> {
    let at = pattern.find('%')?;
    let rest = pattern.get(at + 1..)?;
    let digits = rest.find('d')?;
    let spec = rest.get(..digits)?;
    let width: usize = if spec.is_empty() {
        0
    } else if spec.starts_with('0') && spec.bytes().all(|b| b.is_ascii_digit()) {
        spec.parse().ok()?
    } else {
        return None;
    };
    let (head, tail) = (pattern.get(..at)?, rest.get(digits + 1..)?);
    Some(format!("{head}{index:0width$}{tail}"))
}

/// Where frames go.
pub(crate) trait Sink {
    /// Takes the next frame (straight RGBA8, may be changed).
    fn frame(&mut self, straight: &mut [u8]) -> Result<(), String>;
    /// Finishes the file.
    fn finish(self: Box<Self>) -> Result<(), String>;
}

/// Opens the sink for `format`: `frames` frames of `w` x `h`, each shown for `delay` seconds.
pub(crate) fn sink(
    format: Format,
    path: &str,
    w: u32,
    h: u32,
    frames: usize,
    delay: f32,
) -> Result<Box<dyn Sink>, String> {
    Ok(match format {
        Format::Png => {
            if frames > 1 && numbered(path, 0).is_none() {
                return Err(format!(
                    "{path}: {frames} frames need a numbered name, such as out-%04d.png"
                ));
            }
            Box::new(PngFiles {
                path: path.to_owned(),
                w,
                h,
                index: 0,
            })
        }
        Format::Apng => Box::new(Apng::new(path, w, h, frames, delay)?),
        Format::Gif => Box::new(Gif::new(path, w, h, delay)?),
        Format::Webp => Box::new(Webp::new(path, w, h, delay)?),
    })
}

fn create(path: &str) -> Result<BufWriter<File>, String> {
    File::create(path)
        .map(BufWriter::new)
        .map_err(|e| format!("{path}: {e}"))
}

/// One PNG, or one per frame when the name has a pattern.
struct PngFiles {
    path: String,
    w: u32,
    h: u32,
    index: usize,
}

impl Sink for PngFiles {
    fn frame(&mut self, straight: &mut [u8]) -> Result<(), String> {
        let path = numbered(&self.path, self.index).unwrap_or_else(|| self.path.clone());
        self.index += 1;
        let mut enc = png::Encoder::new(create(&path)?, self.w, self.h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let err = |e: png::EncodingError| format!("{path}: {e}");
        let mut writer = enc.write_header().map_err(err)?;
        writer.write_image_data(straight).map_err(err)?;
        writer.finish().map_err(err)
    }

    fn finish(self: Box<Self>) -> Result<(), String> {
        Ok(())
    }
}

/// A frame delay as a fraction for APNG: exact when the delay is a whole number of frames at a
/// whole frame rate (1/60 s is 1/60, not 17/1000), else in milliseconds.
fn delay_fraction(delay: f32) -> (u16, u16) {
    let fps = 1.0 / delay;
    if (fps - fps.round()).abs() < 1e-3 && fps.round() >= 1.0 && fps.round() <= 65535.0 {
        return (1, fps.round() as u16);
    }
    let ms = (delay * 1000.0).round().clamp(1.0, 65535.0);
    (ms as u16, 1000)
}

struct Apng {
    path: String,
    writer: png::Writer<BufWriter<File>>,
}

impl Apng {
    fn new(path: &str, w: u32, h: u32, frames: usize, delay: f32) -> Result<Self, String> {
        let err = |e: png::EncodingError| format!("{path}: {e}");
        let mut enc = png::Encoder::new(create(path)?, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let n = u32::try_from(frames).map_err(|_| format!("{path}: too many frames"))?;
        enc.set_animated(n, 0).map_err(err)?;
        let (num, den) = delay_fraction(delay);
        enc.set_frame_delay(num, den).map_err(err)?;
        let writer = enc.write_header().map_err(err)?;
        Ok(Self {
            path: path.to_owned(),
            writer,
        })
    }
}

impl Sink for Apng {
    fn frame(&mut self, straight: &mut [u8]) -> Result<(), String> {
        self.writer
            .write_image_data(straight)
            .map_err(|e| format!("{}: {e}", self.path))
    }

    fn finish(self: Box<Self>) -> Result<(), String> {
        let path = self.path;
        self.writer.finish().map_err(|e| format!("{path}: {e}"))
    }
}

struct Gif {
    path: String,
    encoder: gif::Encoder<BufWriter<File>>,
    w: u16,
    h: u16,
    /// Centiseconds.
    delay: u16,
}

impl Gif {
    fn new(path: &str, w: u32, h: u32, delay: f32) -> Result<Self, String> {
        let (Ok(w), Ok(h)) = (u16::try_from(w), u16::try_from(h)) else {
            return Err(format!("{path}: GIF is at most 65535 x 65535"));
        };
        let err = |e: gif::EncodingError| format!("{path}: {e}");
        let mut encoder = gif::Encoder::new(create(path)?, w, h, &[]).map_err(err)?;
        encoder.set_repeat(gif::Repeat::Infinite).map_err(err)?;
        Ok(Self {
            path: path.to_owned(),
            encoder,
            w,
            h,
            // GIF counts in hundredths of a second: 1/60 s is shown for 2.
            delay: (delay * 100.0).round().clamp(1.0, 65535.0) as u16,
        })
    }
}

impl Sink for Gif {
    fn frame(&mut self, straight: &mut [u8]) -> Result<(), String> {
        // One bit of transparency: below half alpha is the key colour, the rest opaque.
        for p in straight.as_chunks_mut::<4>().0 {
            *p = if p[3] < 128 {
                [0; 4]
            } else {
                [p[0], p[1], p[2], 255]
            };
        }
        let mut frame = gif::Frame::from_rgba_speed(self.w, self.h, straight, 10);
        frame.delay = self.delay;
        // Each frame replaces the last, transparent parts included.
        frame.dispose = gif::DisposalMethod::Background;
        self.encoder
            .write_frame(&frame)
            .map_err(|e| format!("{}: {e}", self.path))
    }

    fn finish(self: Box<Self>) -> Result<(), String> {
        let path = self.path;
        let mut w = self
            .encoder
            .into_inner()
            .map_err(|e| format!("{path}: {e}"))?;
        w.flush().map_err(|e| format!("{path}: {e}"))
    }
}

/// Animated WebP: each frame encoded losslessly by `image-webp` (a whole RIFF file with one
/// `VP8L` chunk), its `VP8L` chunk moved into an `ANMF` frame chunk, after `VP8X` (animation
/// and alpha flags, canvas size) and `ANIM` (transparent background, loop forever)
/// (<https://developers.google.com/speed/webp/docs/riff_container>).
struct Webp {
    path: String,
    w: u32,
    h: u32,
    /// Milliseconds.
    delay: u32,
    /// The `ANMF` chunks so far.
    frames: Vec<u8>,
}

/// VP8L stores sizes in 14 bits.
const WEBP_MAX: u32 = 16384;

impl Webp {
    fn new(path: &str, w: u32, h: u32, delay: f32) -> Result<Self, String> {
        if w > WEBP_MAX || h > WEBP_MAX {
            return Err(format!("{path}: WebP is at most {WEBP_MAX} x {WEBP_MAX}"));
        }
        Ok(Self {
            path: path.to_owned(),
            w,
            h,
            delay: (delay * 1000.0).round().clamp(1.0, 16_777_215.0) as u32,
            frames: Vec::new(),
        })
    }
}

/// Appends a chunk: four-character code, little-endian size, data, a pad byte to even length.
fn chunk(out: &mut Vec<u8>, code: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(code);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
}

fn u24(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes()[..3]);
}

/// The chunks of a RIFF WebP file after its 12-byte header: (code, data).
fn chunks(file: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut at = 12;
    std::iter::from_fn(move || {
        let code = file.get(at..at + 4)?;
        let len = u32::from_le_bytes(file.get(at + 4..at + 8)?.try_into().ok()?) as usize;
        let data = file.get(at + 8..at + 8 + len)?;
        at += 8 + len + len % 2;
        Some((code, data))
    })
}

impl Sink for Webp {
    fn frame(&mut self, straight: &mut [u8]) -> Result<(), String> {
        let err = |e: image_webp::EncodingError| format!("{}: {e}", self.path);
        let mut file = Vec::new();
        image_webp::WebPEncoder::new(&mut file)
            .encode(straight, self.w, self.h, image_webp::ColorType::Rgba8)
            .map_err(err)?;
        let Some((_, vp8l)) = chunks(&file).find(|(c, _)| *c == b"VP8L") else {
            return Err(format!(
                "{}: the WebP encoder wrote no VP8L chunk",
                self.path
            ));
        };
        let mut anmf = Vec::with_capacity(16 + 8 + vp8l.len() + 1);
        u24(&mut anmf, 0); // x / 2
        u24(&mut anmf, 0); // y / 2
        u24(&mut anmf, self.w - 1);
        u24(&mut anmf, self.h - 1);
        u24(&mut anmf, self.delay);
        // Do not blend with the previous frame (bit 1); keep it (no disposal): each frame
        // covers the whole canvas and replaces it.
        anmf.push(0b10);
        chunk(&mut anmf, b"VP8L", vp8l);
        chunk(&mut self.frames, b"ANMF", &anmf);
        Ok(())
    }

    fn finish(self: Box<Self>) -> Result<(), String> {
        let mut body = Vec::with_capacity(self.frames.len() + 64);
        body.extend_from_slice(b"WEBP");
        let mut vp8x = Vec::with_capacity(10);
        // Flags: alpha (bit 4) and animation (bit 1).
        vp8x.extend_from_slice(&[0b0001_0010, 0, 0, 0]);
        u24(&mut vp8x, self.w - 1);
        u24(&mut vp8x, self.h - 1);
        chunk(&mut body, b"VP8X", &vp8x);
        // Background colour (BGRA, transparent) and loop count (0: forever).
        chunk(&mut body, b"ANIM", &[0, 0, 0, 0, 0, 0]);
        body.extend_from_slice(&self.frames);
        let mut out = create(&self.path)?;
        let err = |e: std::io::Error| format!("{}: {e}", self.path);
        out.write_all(b"RIFF").map_err(err)?;
        let len = u32::try_from(body.len()).map_err(|_| format!("{}: over 4 GB", self.path))?;
        out.write_all(&len.to_le_bytes()).map_err(err)?;
        out.write_all(&body).map_err(err)?;
        out.flush().map_err(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(Format::from_path("a/b.GIF"), Some(Format::Gif));
        assert_eq!(Format::from_path("x.apng"), Some(Format::Apng));
        assert_eq!(Format::from_path("x.webp"), Some(Format::Webp));
        assert_eq!(Format::from_path("x-%04d.png"), Some(Format::Png));
        assert_eq!(Format::from_path("x.jpg"), None);
        assert_eq!(Format::from_path("x"), None);
    }

    #[test]
    fn ranges() {
        let r = FrameRange::parse("0..3").unwrap();
        assert_eq!(r.frames(0.0, 60.0).unwrap(), [0.0, 1.0, 2.0]);
        let r = FrameRange::parse("10..12:0.5").unwrap();
        assert_eq!(r.frames(0.0, 60.0).unwrap(), [10.0, 10.5, 11.0, 11.5]);
        let r = FrameRange::parse("..").unwrap();
        assert_eq!(r.frames(5.0, 8.0).unwrap(), [5.0, 6.0, 7.0]);
        let r = FrameRange::parse("58..:2").unwrap();
        assert_eq!(r.frames(0.0, 61.0).unwrap(), [58.0, 60.0]);
        assert!(FrameRange::parse("3..3").unwrap().frames(0.0, 9.0).is_err());
        let huge = FrameRange::parse("0..1000000:1").unwrap();
        assert!(huge.frames(0.0, 9.0).is_err());
        for bad in [
            "3", "a..b", "0..3:0", "0..3:-1", "0..inf", "0..3:nan", "0..3:",
        ] {
            assert_eq!(FrameRange::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn patterns() {
        assert_eq!(numbered("out-%04d.png", 7).as_deref(), Some("out-0007.png"));
        assert_eq!(numbered("f%d.png", 12).as_deref(), Some("f12.png"));
        assert_eq!(numbered("out.png", 1), None);
        assert_eq!(numbered("out-%4d.png", 1), None);
        assert_eq!(numbered("out-%x.png", 1), None);
    }

    #[test]
    fn delays() {
        assert_eq!(delay_fraction(1.0 / 60.0), (1, 60));
        assert_eq!(delay_fraction(1.0 / 29.97), (33, 1000));
        assert_eq!(delay_fraction(2.0 / 30.0), (1, 15));
    }
}
