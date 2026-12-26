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
