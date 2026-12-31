//! `lottier render` end to end: the PNG it writes, read back, against the facade's pixels.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::io::Cursor;
use std::path::PathBuf;
use std::process::Command;

use lottier::{Composition, PixelFormat, Player, Surface};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn out_path(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    dir.join(name)
}

fn lottier(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_lottier"))
        .args(args)
        .output()
        .unwrap()
}

/// (width, height, straight RGBA).
fn read_png(path: &PathBuf) -> (u32, u32, Vec<u8>) {
    let bytes = std::fs::read(path).unwrap();
    let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    assert_eq!(info.bit_depth, png::BitDepth::Eight);
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

fn facade(name: &str, w: u32, h: u32, frame: f32) -> Vec<u8> {
    let comp = Composition::from_slice(&std::fs::read(fixture(name)).unwrap()).unwrap();
    let mut px = vec![0; (w * h * 4) as usize];
    let mut s = Surface::new(&mut px, w, h, w as usize * 4, PixelFormat::Rgba8Premul).unwrap();
    Player::new(comp).render(frame, &mut s).unwrap();
    px
}

/// Straight to premultiplied, rounded to nearest: undoes the CLI's unpremultiply exactly.
fn premultiply(p: &[u8]) -> [u8; 4] {
    let a = u32::from(p[3]);
    let m = |c: u8| ((u32::from(c) * a + 127) / 255) as u8;
    [m(p[0]), m(p[1]), m(p[2]), p[3]]
}

#[test]
fn renders_the_same_pixels_as_the_facade() {
    for (name, size) in [
        ("gradient-fill-linear.json", None),
        ("shape-stroke-dashes.json", Some((150, 90))),
        ("shape-nested-groups.json", None),
    ] {
        let out = out_path(&format!("{name}.png"));
        let mut args = vec![fixture(name).to_str().unwrap().to_owned(), "-o".into()];
        args.push(out.to_str().unwrap().to_owned());
        if let Some((w, h)) = size {
            args.extend(["--size".into(), format!("{w}x{h}")]);
        }
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let run = lottier(&[&["render"], &refs[..]].concat());
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        let (w, h, png) = read_png(&out);
        assert_eq!((w, h), size.unwrap_or((100, 100)), "{name}");
        let want = facade(name, w, h, 0.0);
        let got: Vec<u8> = png
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| premultiply(p))
            .collect();
        assert_eq!(got, want, "{name}");
        assert!(want.iter().any(|&b| b != 0), "{name} drew nothing");
    }
}

#[test]
fn a_background_makes_the_image_opaque() {
    let out = out_path("background.png");
    let run = lottier(&[
        "render",
        fixture("shape-ellipse.json").to_str().unwrap(),
        "-o",
        out.to_str().unwrap(),
        "--background",
        "#ffffff",
    ]);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let (_, _, png) = read_png(&out);
    assert!(png.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    // A corner is outside the ellipse: the background shows.
    assert_eq!(&png[..4], [255, 255, 255, 255]);
}

#[test]
fn errors_exit_with_failure_and_a_message() {
    for (args, says) in [
        (vec!["render"], "missing file"),
        (vec!["render", "nope.json", "-o", "x.png"], "nope.json"),
        (
            vec!["render", "a.json", "-o", "x.png", "--size", "10"],
            "bad size",
        ),
    ] {
        let run = lottier(&args);
        assert!(!run.status.success(), "{args:?}");
        let err = String::from_utf8_lossy(&run.stderr);
        assert!(err.contains(says), "{args:?}: {err}");
    }
    // Not a Lottie file: the parser's message, with the file name.
    let bad = out_path("bad.json");
    std::fs::write(&bad, b"{\"w\":").unwrap();
    let run = lottier(&["render", bad.to_str().unwrap(), "-o", "x.png"]);
    assert!(!run.status.success());
    assert!(String::from_utf8_lossy(&run.stderr).contains("bad.json"));
}

/// Runs `lottier render` on an animated fixture over frames 0, 3, 6 and 9 at 120 x 120.
fn render_range(out: &std::path::Path, extra: &[&str]) {
    let file = fixture("scene-anim-transform.json");
    let mut args = vec![
        "render",
        file.to_str().unwrap(),
        "-o",
        out.to_str().unwrap(),
        "--frames",
        "0..12:3",
        "--size",
        "120x120",
    ];
    args.extend_from_slice(extra);
    let run = lottier(&args);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
}

const FRAMES: [f32; 4] = [0.0, 3.0, 6.0, 9.0];

fn premultiplied(straight: &[u8]) -> Vec<u8> {
    straight
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| premultiply(p))
        .collect()
}

fn facade_frames() -> Vec<Vec<u8>> {
    FRAMES
        .iter()
        .map(|&f| facade("scene-anim-transform.json", 120, 120, f))
        .collect()
}

#[test]
fn a_png_sequence_is_exact() {
    let out = out_path("seq-%03d.png");
    render_range(&out, &[]);
    for (i, want) in facade_frames().iter().enumerate() {
        let (_, _, png) = read_png(&out_path(&format!("seq-{i:03}.png")));
        assert_eq!(&premultiplied(&png), want, "frame {i}");
    }
    assert!(!out_path("seq-004.png").exists());
}

#[test]
fn an_apng_is_exact_and_timed() {
    let out = out_path("anim.apng");
    render_range(&out, &[]);
    let bytes = std::fs::read(&out).unwrap();
    let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
    let actl = reader.info().animation_control.unwrap();
    assert_eq!((actl.num_frames, actl.num_plays), (4, 0));
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    for (i, want) in facade_frames().iter().enumerate() {
        reader.next_frame(&mut buf).unwrap();
        let fc = reader.info().frame_control.unwrap();
        // Three frames at 30 fps: a tenth of a second.
        assert_eq!((fc.delay_num, fc.delay_den), (1, 10), "frame {i}");
        assert_eq!(&premultiplied(&buf), want, "frame {i}");
    }
}

#[test]
fn a_webp_is_exact_and_timed() {
    let out = out_path("anim.webp");
    render_range(&out, &[]);
    let bytes = std::fs::read(&out).unwrap();
    let mut d = image_webp::WebPDecoder::new(Cursor::new(bytes)).unwrap();
    assert!(d.is_animated());
    assert_eq!(d.num_frames(), 4);
    assert_eq!(d.dimensions(), (120, 120));
    assert_eq!(d.loop_count(), image_webp::LoopCount::Forever);
    let mut buf = vec![0; d.output_buffer_size().unwrap()];
    for (i, want) in facade_frames().iter().enumerate() {
        let ms = d.read_frame(&mut buf).unwrap();
        assert_eq!(ms, 100, "frame {i}");
        assert_eq!(&premultiplied(&buf), want, "frame {i}");
    }
}

#[test]
fn a_gif_is_close_and_timed() {
    for background in [None, Some("#ffffff")] {
        let out = out_path(&format!("anim-{}.gif", background.is_some()));
        let extra: Vec<&str> = background.map_or(vec![], |b| vec!["--background", b]);
        render_range(&out, &extra);
        let file = std::fs::File::open(&out).unwrap();
        let mut options = gif::DecodeOptions::new();
        options.set_color_output(gif::ColorOutput::RGBA);
        let mut d = options.read_info(file).unwrap();
        assert_eq!((d.width(), d.height()), (120, 120));
        for (i, want) in facade_frames().iter().enumerate() {
            let frame = d.read_next_frame().unwrap().expect("a frame");
            assert_eq!(frame.delay, 10, "frame {i}");
            assert_eq!((frame.width, frame.height), (120, 120));
            let mut total = 0_u64;
            for (got, want) in frame
                .buffer
                .as_chunks::<4>()
                .0
                .iter()
                .zip(want.as_chunks::<4>().0)
            {
                // The want pixel as the CLI hands it over: straight, over white when asked.
                let [r, g, b, a] = *want;
                let a = u32::from(a);
                let (bg, want_a) = match background {
                    Some(_) => (255 * (255 - a), 255),
                    None => (0, a),
                };
                let ch = |c: u8| ((u32::from(c) * 255 + bg + 127) / 255).min(255);
                if background.is_none() && a < 128 {
                    assert_eq!(got[3], 0, "frame {i}: below half alpha is transparent");
                    continue;
                }
                assert_eq!(got[3], 255, "frame {i}");
                assert!(want_a >= 128);
                // Straight colour (the CLI divides by alpha).
                let s = |c: u8| {
                    if background.is_some() {
                        ch(c)
                    } else {
                        (u32::from(c) * 255 + a / 2) / a
                    }
                };
                for (k, w) in [s(r), s(g), s(b)].into_iter().enumerate() {
                    total += (i64::from(got[k]) - i64::from(w)).unsigned_abs();
                }
            }
            // NeuQuant keeps colours close: a mean error under 2 levels per channel.
            let mean = total as f64 / (120.0 * 120.0 * 3.0);
            assert!(mean < 2.0, "frame {i}: mean error {mean}");
        }
        assert!(d.read_next_frame().unwrap().is_none());
    }
}

#[test]
fn several_frames_need_a_numbered_png() {
    let out = out_path("plain.png");
    let file = fixture("scene-anim-transform.json");
    let run = lottier(&[
        "render",
        file.to_str().unwrap(),
        "-o",
        out.to_str().unwrap(),
        "--frames",
        "0..3",
    ]);
    assert!(!run.status.success());
    assert!(String::from_utf8_lossy(&run.stderr).contains("numbered name"));
}
