//! `lottier diff <a> <b> [--frame N | --frames A..B[:STEP]] [--size WxH] [--out heat.png]
//! [--threshold T]` (planning.md M7.6): FLIP between two PNGs, or between two animations rendered
//! at the same frames and size.
//!
//! Each pair is scored as `cargo xtask golden` scores (D21): both images over black and over
//! white, FLIP of each, and the worse mean; the heat map shows the worse of the two per pixel.
//! Exit status: 0 when every score is at most the threshold (or none is given), 1 when one is
//! above it, 2 when something cannot be compared.

use std::io::Cursor;
use std::process::ExitCode;

use lottier::{Composition, LoadOptions, PixelFormat, Player, Surface};
use lottier_cli::flip::{self, DEFAULT_PPD, Rgb};

use crate::encode::{self, FrameRange};

/// What `diff` was asked to do.
#[derive(Debug, PartialEq)]
pub(crate) struct Args {
    pub(crate) a: String,
    pub(crate) b: String,
    pub(crate) frame: Option<f32>,
    pub(crate) frames: Option<FrameRange>,
    pub(crate) size: Option<(u32, u32)>,
    pub(crate) out: Option<String>,
    pub(crate) threshold: Option<f32>,
}

pub(crate) fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut files = Vec::new();
    let (mut frame, mut frames, mut size, mut out, mut threshold) = (None, None, None, None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match a.as_str() {
            "--frame" => {
                let v = value(a)?;
                let f: f32 = v.parse().map_err(|_| format!("bad frame `{v}`"))?;
                if !f.is_finite() {
                    return Err(format!("bad frame `{v}`"));
                }
                frame = Some(f);
            }
            "--frames" => {
                let v = value(a)?;
                frames = Some(
                    FrameRange::parse(&v)
                        .ok_or_else(|| format!("bad frame range `{v}` (A..B or A..B:STEP)"))?,
                );
            }
            "--size" => {
                let v = value(a)?;
                size = Some(
                    crate::render::parse_size(&v).ok_or_else(|| format!("bad size `{v}` (WxH)"))?,
                );
            }
            "-o" | "--out" => out = Some(value(a)?),
            "--threshold" => {
                let v = value(a)?;
                let t: f32 = v.parse().map_err(|_| format!("bad threshold `{v}`"))?;
                if !(0.0..=1.0).contains(&t) {
                    return Err(format!("bad threshold `{v}` (0 to 1)"));
                }
                threshold = Some(t);
            }
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s => files.push(s.to_owned()),
        }
    }
    if frame.is_some() && frames.is_some() {
        return Err("--frame and --frames cannot both be given".into());
    }
    let [a, b]: [String; 2] = files
        .try_into()
        .map_err(|_| "two files to compare are needed".to_owned())?;
    Ok(Args {
        a,
        b,
        frame,
        frames,
        size,
        out,
        threshold,
    })
}

/// One compared pair: its label, the score and the worst pixel, and the heat map's errors.
struct Score {
    label: String,
    mean: f32,
    black: f32,
    white: f32,
    max: f32,
    errors: Vec<f32>,
    width: u32,
    height: u32,
}

/// Scores two images of `w` x `h`, each turned into sRGB over a grey by `over`.
fn score(
    label: String,
    w: u32,
    h: u32,
    over_a: impl Fn(f32) -> Rgb,
    over_b: impl Fn(f32) -> Rgb,
) -> Result<Score, String> {
    let run = |bg: f32| {
        flip::flip(&over_a(bg), &over_b(bg), DEFAULT_PPD).ok_or("the images differ in size")
    };
    let (black, white) = (run(0.0)?, run(1.0)?);
    let errors: Vec<f32> = black
        .errors
        .iter()
        .zip(&white.errors)
        .map(|(a, b)| a.max(*b))
        .collect();
    Ok(Score {
        label,
        mean: black.mean.max(white.mean),
        black: black.mean,
        white: white.mean,
        max: errors.iter().copied().fold(0.0, f32::max),
        errors,
        width: w,
        height: h,
    })
}

const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

/// A PNG as straight RGBA8: (width, height, pixels).
fn read_png(path: &str, bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let err = |e: png::DecodingError| format!("{path}: {e}");
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(err)?;
    let mut buf = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or(format!("{path}: too large"))?
    ];
    let info = reader.next_frame(&mut buf).map_err(err)?;
    let (w, h) = (info.width, info.height);
    let rows = buf.chunks(info.line_size).take(h as usize);
    let mut out = Vec::with_capacity(w as usize * h as usize * 4);
    for row in rows {
        let row = row
            .get(..w as usize * info.color_type.samples())
            .unwrap_or(&[]);
        match info.color_type {
            png::ColorType::Rgba => out.extend_from_slice(row),
            png::ColorType::Rgb => {
                for &[r, g, b] in row.as_chunks::<3>().0 {
                    out.extend_from_slice(&[r, g, b, 255]);
                }
            }
            png::ColorType::GrayscaleAlpha => {
                for &[g, a] in row.as_chunks::<2>().0 {
                    out.extend_from_slice(&[g, g, g, a]);
                }
            }
            png::ColorType::Grayscale => {
                for &g in row {
                    out.extend_from_slice(&[g, g, g, 255]);
                }
            }
            png::ColorType::Indexed => return Err(format!("{path}: unexpected palette")),
        }
    }
    if out.len() != w as usize * h as usize * 4 {
        return Err(format!("{path}: unreadable image data"));
    }
    Ok((w, h, out))
}

fn render(comp: &Composition, w: u32, h: u32, frame: f32, path: &str) -> Result<Vec<u8>, String> {
    let stride = (w as usize).checked_mul(4).ok_or("size too large")?;
    let mut px = vec![0; stride.checked_mul(h as usize).ok_or("size too large")?];
    let mut s = Surface::new(&mut px, w, h, stride, PixelFormat::Rgba8Premul)
        .map_err(|e| format!("size {w}x{h}: {e}"))?;
    Player::new(comp.clone())
        .render(frame, &mut s)
        .map_err(|e| format!("{path}: {e}"))?;
    Ok(px)
}

fn load(path: &str, bytes: &[u8]) -> Result<Composition, String> {
    Composition::from_slice_with_images(bytes, &LoadOptions::default(), |u, p| {
        crate::render::beside(path, u, p)
    })
    .map_err(|e| format!("{path}: {e}"))
}

fn compare(args: &Args) -> Result<Vec<Score>, String> {
    let read = |p: &str| std::fs::read(p).map_err(|e| format!("{p}: {e}"));
    let (bytes_a, bytes_b) = (read(&args.a)?, read(&args.b)?);
    let (png_a, png_b) = (
        bytes_a.starts_with(PNG_MAGIC),
        bytes_b.starts_with(PNG_MAGIC),
    );
    if png_a != png_b {
        return Err("compare two PNGs or two animations, not one of each".into());
    }
    if png_a {
        if args.frame.is_some() || args.frames.is_some() || args.size.is_some() {
            return Err("--frame, --frames and --size apply to animations, not PNGs".into());
        }
        let (wa, ha, a) = read_png(&args.a, &bytes_a)?;
        let (wb, hb, b) = read_png(&args.b, &bytes_b)?;
        if (wa, ha) != (wb, hb) {
            return Err(format!(
                "the images differ in size: {wa}x{ha} and {wb}x{hb}"
            ));
        }
        let (w, h) = (wa as usize, ha as usize);
        let s = score(
            "image".into(),
            wa,
            ha,
            |bg| Rgb::over_straight(&a, w, h, bg),
            |bg| Rgb::over_straight(&b, w, h, bg),
        )?;
        return Ok(vec![s]);
    }
    let (ca, cb) = (load(&args.a, &bytes_a)?, load(&args.b, &bytes_b)?);
    let (w, h) = args.size.unwrap_or((ca.width(), ca.height()));
    if w == 0 || h == 0 {
        return Err(format!(
            "{}: the composition has no size; pass --size WxH",
            args.a
        ));
    }
    let frames = match (args.frame, args.frames) {
        (Some(f), _) => vec![f],
        (None, Some(r)) => r.frames(ca.in_point(), ca.out_point())?,
        (None, None) => vec![ca.in_point()],
    };
    let mut out = Vec::with_capacity(frames.len());
    for f in frames {
        let a = render(&ca, w, h, f, &args.a)?;
        let b = render(&cb, w, h, f, &args.b)?;
        let (wu, hu) = (w as usize, h as usize);
        out.push(score(
            format!("frame {f}"),
            w,
            h,
            |bg| Rgb::over_premul(&a, wu, hu, bg),
            |bg| Rgb::over_premul(&b, wu, hu, bg),
        )?);
    }
    Ok(out)
}

/// Writes the heat maps: one file, or one per frame with a numbered name.
fn write_maps(path: &str, scores: &[Score]) -> Result<(), String> {
    if scores.len() > 1 && encode::numbered(path, 0).is_none() {
        return Err(format!(
            "{path}: {} frames need a numbered name, such as heat-%04d.png",
            scores.len()
        ));
    }
    for (i, s) in scores.iter().enumerate() {
        let name = encode::numbered(path, i).unwrap_or_else(|| path.to_owned());
        let file = std::fs::File::create(&name).map_err(|e| format!("{name}: {e}"))?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), s.width, s.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let err = |e: png::EncodingError| format!("{name}: {e}");
        let mut w = enc.write_header().map_err(err)?;
        w.write_image_data(&flip::magma(&s.errors)).map_err(err)?;
        w.finish().map_err(err)?;
    }
    Ok(())
}

/// Runs `diff`.
pub(crate) fn run(args: &[String], usage: &str) -> ExitCode {
    let args = match parse_args(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("diff: {e}\n\n{usage}");
            return ExitCode::from(2);
        }
    };
    let scores = match compare(&args) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    if let Some(out) = &args.out
        && let Err(e) = write_maps(out, &scores)
    {
        eprintln!("{e}");
        return ExitCode::from(2);
    }
    let mut over = 0;
    for s in &scores {
        let flag = match args.threshold {
            Some(t) if s.mean > t => {
                over += 1;
                "  over"
            }
            _ => "",
        };
        println!(
            "{}: FLIP {:.4} (over black {:.4}, white {:.4}), worst pixel {:.4}{flag}",
            s.label, s.mean, s.black, s.white, s.max
        );
    }
    if let Some(t) = args.threshold {
        println!("{} of {} above {t}", over, scores.len());
    }
    if over > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn arguments() {
        let a = parse_args(&args(
            "a.json b.json --frames 0..4 --size 30x20 --out m.png --threshold 0.05",
        ))
        .unwrap();
        assert_eq!((a.a.as_str(), a.b.as_str()), ("a.json", "b.json"));
        assert_eq!(a.size, Some((30, 20)));
        assert_eq!(a.threshold, Some(0.05));
        assert_eq!(a.out.as_deref(), Some("m.png"));
        for bad in [
            "a.png",
            "a.png b.png c.png",
            "a b --threshold 2",
            "a b --threshold x",
            "a b --frame 1 --frames 0..2",
            "a b --what",
        ] {
            assert!(parse_args(&args(bad)).is_err(), "{bad}");
        }
    }
}
