//! `lottier render <file> -o <out> [--frame N | --frames A..B[:STEP]] [--format F] [--size WxH]
//! [--background COLOR]`: one frame to a PNG, or a range of frames to a PNG sequence, APNG, GIF
//! or WebP (planning.md M7.5).

use std::process::ExitCode;

use lottier::{Composition, LoadOptions, PixelFormat, Player, Surface};

use crate::encode::{self, Format, FrameRange};

/// What `render` was asked to do.
#[derive(Debug, PartialEq)]
pub(crate) struct Args {
    pub(crate) file: String,
    pub(crate) output: String,
    pub(crate) frame: Option<f32>,
    pub(crate) frames: Option<FrameRange>,
    pub(crate) format: Option<Format>,
    pub(crate) size: Option<(u32, u32)>,
    /// Straight RGBA, 8 bits per channel.
    pub(crate) background: Option<[u8; 4]>,
}

/// Reads `render`'s arguments.
pub(crate) fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut file = None;
    let mut output = None;
    let mut frame = None;
    let mut frames = None;
    let mut format = None;
    let mut size = None;
    let mut background = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match a.as_str() {
            "-o" | "--output" => output = Some(value(a)?),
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
            "--format" => {
                let v = value(a)?;
                format = Some(
                    Format::parse(&v)
                        .ok_or_else(|| format!("bad format `{v}` (png, apng, gif or webp)"))?,
                );
            }
            "--size" => {
                let v = value(a)?;
                size = Some(parse_size(&v).ok_or_else(|| format!("bad size `{v}` (WxH)"))?);
            }
            "--background" => {
                let v = value(a)?;
                background = Some(
                    parse_color(&v)
                        .ok_or_else(|| format!("bad colour `{v}` (#rrggbb or #rrggbbaa)"))?,
                );
            }
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s => {
                if file.replace(s.to_owned()).is_some() {
                    return Err("more than one input file".into());
                }
            }
        }
    }
    if frame.is_some() && frames.is_some() {
        return Err("--frame and --frames cannot both be given".into());
    }
    Ok(Args {
        file: file.ok_or("missing file")?,
        output: output.ok_or("missing -o <out>")?,
        frame,
        frames,
        format,
        size,
        background,
    })
}

pub(crate) fn parse_size(s: &str) -> Option<(u32, u32)> {
    let (w, h) = s.split_once(['x', 'X'])?;
    let (w, h) = (w.parse().ok()?, h.parse().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

fn parse_color(s: &str) -> Option<[u8; 4]> {
    let hex = s.strip_prefix('#')?;
    if !(hex.len() == 6 || hex.len() == 8) || !hex.is_ascii() {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    let a = if hex.len() == 8 { byte(6)? } else { 255 };
    Some([byte(0)?, byte(2)?, byte(4)?, a])
}

/// Runs `render`.
pub(crate) fn run(args: &[String], usage: &str) -> ExitCode {
    let args = match parse_args(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("render: {e}\n\n{usage}");
            return ExitCode::FAILURE;
        }
    };
    match render(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn render(args: &Args) -> Result<(), String> {
    let file = &args.file;
    let bytes = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
    let comp = Composition::from_slice_with_images(&bytes, &LoadOptions::default(), |u, p| {
        beside(file, u, p)
    })
    .map_err(|e| format!("{file}: {e}"))?;
    let (w, h) = args.size.unwrap_or((comp.width(), comp.height()));
    if w == 0 || h == 0 {
        return Err(format!(
            "{file}: the composition has no size; pass --size WxH"
        ));
    }
    let format = match args.format {
        Some(f) => f,
        None => Format::from_path(&args.output).ok_or_else(|| {
            format!(
                "{}: unknown format; name it .png, .apng, .gif or .webp, or pass --format",
                args.output
            )
        })?,
    };
    // One frame for a PNG unless a range or a numbered name asks for more; the whole animation
    // for the animated formats.
    let whole = FrameRange {
        start: None,
        end: None,
        step: 1.0,
    };
    let frames = match (args.frame, args.frames) {
        (Some(f), _) => vec![f],
        (None, Some(r)) => r.frames(comp.in_point(), comp.out_point())?,
        (None, None) if format == Format::Png && encode::numbered(&args.output, 0).is_none() => {
            vec![comp.in_point()]
        }
        (None, None) => whole.frames(comp.in_point(), comp.out_point())?,
    };
    let step = args.frames.map_or(1.0, |r| r.step);
    let delay = step / comp.frame_rate();
    let (stride, len) = (w as usize)
        .checked_mul(4)
        .and_then(|s| Some((s, s.checked_mul(h as usize)?)))
        .ok_or("size too large")?;
    let mut px = vec![0_u8; len];
    let mut sink = encode::sink(format, &args.output, w, h, frames.len(), delay)?;
    let mut player = Player::new(comp);
    for &frame in &frames {
        let mut surface = Surface::new(&mut px, w, h, stride, PixelFormat::Rgba8Premul)
            .map_err(|e| format!("size {w}x{h}: {e}"))?;
        player
            .render(frame, &mut surface)
            .map_err(|e| format!("{file}: {e}"))?;
        to_straight(&mut px, args.background);
        sink.frame(&mut px)?;
    }
    sink.finish()
}

/// The bytes of an external image (`u` a directory, `p` a file name) next to the animation
/// `file`: inside its directory only, so a file cannot make the CLI read elsewhere.
pub(crate) fn beside(file: &str, u: &str, p: &str) -> Option<Vec<u8>> {
    let base = std::path::Path::new(file).parent()?;
    let base = if base.as_os_str().is_empty() {
        std::path::Path::new(".")
    } else {
        base
    };
    let base = base.canonicalize().ok()?;
    let path = base
        .join(u.trim_start_matches('/'))
        .join(p.trim_start_matches('/'));
    let path = path.canonicalize().ok()?;
    if !path.starts_with(&base) {
        return None;
    }
    std::fs::read(path).ok()
}

/// Turns premultiplied RGBA into straight RGBA in place, first composited over `background`
/// (straight) when given.
pub(crate) fn to_straight(px: &mut [u8], background: Option<[u8; 4]>) {
    let bg = background.map(premultiply);
    for p in px.as_chunks_mut::<4>().0 {
        if let Some(b) = bg {
            *p = over(*p, b);
        }
        *p = unpremultiply(*p);
    }
}

/// Source-over of premultiplied `s` onto premultiplied `d`, rounded once.
pub(crate) fn over(s: [u8; 4], d: [u8; 4]) -> [u8; 4] {
    let inv = 255 - u32::from(s[3]);
    // s + d·(255 − sa)/255 rounded to nearest (255 is odd, so there are no ties); never above
    // 255 for premultiplied data.
    let f = |s: u8, d: u8| (u32::from(s) + (u32::from(d) * inv + 127) / 255).min(255) as u8;
    [f(s[0], d[0]), f(s[1], d[1]), f(s[2], d[2]), f(s[3], d[3])]
}

/// Straight RGBA to premultiplied, each channel rounded to nearest.
pub(crate) fn premultiply(p: [u8; 4]) -> [u8; 4] {
    let a = u32::from(p[3]);
    let m = |c: u8| ((u32::from(c) * a + 127) / 255) as u8;
    [m(p[0]), m(p[1]), m(p[2]), p[3]]
}

/// Premultiplied RGBA to straight, each channel rounded to nearest; fully transparent pixels
/// become 0. A channel above its alpha (not valid premultiplied data) is clamped to 255.
pub(crate) fn unpremultiply(p: [u8; 4]) -> [u8; 4] {
    let a = u32::from(p[3]);
    if a == 0 {
        return [0; 4];
    }
    let u = |c: u8| ((u32::from(c) * 255 + a / 2) / a).min(255) as u8;
    [u(p[0]), u(p[1]), u(p[2]), p[3]]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn arguments() {
        assert_eq!(
            parse_args(&args(
                "a.json -o b.png --frame 2.5 --size 30x20 --background #ff800080"
            )),
            Ok(Args {
                file: "a.json".into(),
                output: "b.png".into(),
                frame: Some(2.5),
                frames: None,
                format: None,
                size: Some((30, 20)),
                background: Some([255, 128, 0, 128]),
            })
        );
        assert_eq!(
            parse_args(&args("a.json --output b.png")).map(|a| (a.frame, a.size, a.background)),
            Ok((None, None, None))
        );
        assert_eq!(
            parse_args(&args("--background #fff a.json -o b.png")).map(|_| ()),
            Err("bad colour `#fff` (#rrggbb or #rrggbbaa)".into())
        );
        for bad in [
            "a.json",
            "-o b.png",
            "a.json -o",
            "a.json -o b.png --size 0x3",
            "a.json -o b.png --size 30",
            "a.json -o b.png --frame nan",
            "a.json -o b.png --frame 1 --frames 0..3",
            "a.json -o b.png --frames 3",
            "a.json -o b.png --frames 0..3:0",
            "a.json -o b.png --format bmp",
            "a.json -o b.png --frame x",
            "a.json -o b.png --wat",
            "a.json c.json -o b.png",
        ] {
            assert!(parse_args(&args(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn unpremultiplied_pixels_premultiply_back_exactly() {
        // Rounding to nearest both ways loses nothing: for every alpha and every valid
        // premultiplied channel, unpremultiplying then premultiplying gives the channel back.
        for a in 0..=255_u8 {
            for c in 0..=a {
                let p = [c, c / 2, 0, a];
                let back = premultiply(unpremultiply(p));
                let want = if a == 0 { [0; 4] } else { p };
                assert_eq!(back, want, "{p:?}");
            }
        }
        assert_eq!(unpremultiply([200, 0, 0, 100]), [255, 0, 0, 100]);
    }

    #[test]
    fn background_is_composited_under() {
        // Half-transparent red over opaque white: (255·0.5 + 255·0.5, 255·0.5, …) straight.
        let mut px = vec![128, 0, 0, 128];
        to_straight(&mut px, Some([255, 255, 255, 255]));
        assert_eq!(px, [255, 127, 127, 255]);
        // Transparent pixels show the background as is.
        let mut px = vec![0, 0, 0, 0];
        to_straight(&mut px, Some([10, 20, 30, 255]));
        assert_eq!(px, [10, 20, 30, 255]);
        assert_eq!(over([0, 0, 0, 255], [255; 4]), [0, 0, 0, 255]);
    }
}
