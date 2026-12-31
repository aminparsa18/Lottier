//! `lottier diff` end to end (planning.md M7.6): scores, exit status and heat maps.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::path::PathBuf;
use std::process::{Command, Output};

fn here(rel: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(rel)
        .to_str()
        .unwrap()
        .to_owned()
}

fn fixture(name: &str) -> String {
    here(&format!("../../tests/fixtures/{name}"))
}

fn tmp(name: &str) -> String {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(name)
        .to_str()
        .unwrap()
        .to_owned()
}

fn diff(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lottier"))
        .arg("diff")
        .args(args)
        .output()
        .unwrap()
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn an_animation_against_itself_scores_zero() {
    let a = fixture("scene-anim-transform.json");
    let o = diff(&[&a, &a, "--frames", "0..20:5", "--threshold", "0"]);
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let out = stdout(&o);
    assert_eq!(out.matches("FLIP 0.0000").count(), 4, "{out}");
    assert!(out.contains("0 of 4 above 0"), "{out}");
}

#[test]
fn pngs_score_as_nvidia_and_the_threshold_sets_the_status() {
    // An opaque pair of FLIP's own tests: the same over black and white, NVIDIA's 0.0620.
    let (a, b) = (
        here("tests/flip/shifted-disc-ref.png"),
        here("tests/flip/shifted-disc-test.png"),
    );
    let o = diff(&[&a, &b]);
    assert_eq!(o.status.code(), Some(0));
    assert!(
        stdout(&o).contains("FLIP 0.0620 (over black 0.0620, white 0.0620)"),
        "{}",
        stdout(&o)
    );
    assert_eq!(
        diff(&[&a, &b, "--threshold", "0.05"]).status.code(),
        Some(1)
    );
    assert_eq!(
        diff(&[&a, &b, "--threshold", "0.07"]).status.code(),
        Some(0)
    );
    // A heat map of the image's size.
    let map = tmp("shifted-heat.png");
    assert_eq!(diff(&[&a, &b, "--out", &map]).status.code(), Some(0));
    let decoder = png::Decoder::new(std::io::Cursor::new(std::fs::read(&map).unwrap()));
    let info = decoder.read_info().unwrap();
    assert_eq!((info.info().width, info.info().height), (64, 64));
}

#[test]
fn two_animations_over_a_range_with_heat_maps() {
    let (a, b) = (
        fixture("scene-anim-transform.json"),
        fixture("scene-anim-easing.json"),
    );
    let maps = tmp("heat-%02d.png");
    let o = diff(&[
        &a, &b, "--frames", "0..3", "--size", "50x40", "--out", &maps,
    ]);
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let out = stdout(&o);
    assert_eq!(out.lines().count(), 3, "{out}");
    assert!(!out.contains("FLIP 0.0000"), "{out}");
    for i in 0..3 {
        assert!(std::path::Path::new(&tmp(&format!("heat-{i:02}.png"))).exists());
    }
    // Several frames need a numbered name.
    let o = diff(&[&a, &b, "--frames", "0..3", "--out", &tmp("one.png")]);
    assert_eq!(o.status.code(), Some(2));
}

#[test]
fn what_cannot_be_compared_exits_with_2() {
    let png = here("tests/flip/same-ref.png");
    let json = fixture("scene-basic.json");
    let small = tmp("small.png");
    {
        let f = std::fs::File::create(&small).unwrap();
        let mut e = png::Encoder::new(f, 2, 2);
        e.set_color(png::ColorType::Rgba);
        let mut w = e.write_header().unwrap();
        w.write_image_data(&[0; 16]).unwrap();
    }
    for args in [
        vec![png.as_str(), json.as_str()],
        vec![png.as_str(), small.as_str()],
        vec![png.as_str(), png.as_str(), "--frame", "3"],
        vec![json.as_str(), "missing.json"],
        vec![json.as_str()],
    ] {
        let o = diff(&args);
        assert_eq!(o.status.code(), Some(2), "{args:?}");
        assert!(!o.stderr.is_empty(), "{args:?}");
    }
}
