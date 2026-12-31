//! Image layers (planning.md M7.4, D39, D44): each decoder, premultiplication, the pixel limit,
//! images that fail, external images from the caller, and exact pixels at 1:1. The images are
//! our own, written by tests/golden/make_fixtures.py into tests/fixtures/images/.

#![cfg(feature = "images")]
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use lottier::{Composition, Error, LoadOptions, PixelFormat, Player, Surface};
use lottier_format::{Limit, WarningKind};

const CHECKER: &[u8] = include_bytes!("../../../tests/fixtures/images/checker.png");

fn b64(data: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            if k <= c.len() {
                out.push(A[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// A composition of `w` x `h` drawing image assets (`p` values) at the origin, one layer each,
/// the first on top.
fn doc(w: u32, h: u32, assets: &[(u32, u32, String)]) -> String {
    let assets_json: Vec<String> = assets
        .iter()
        .enumerate()
        .map(|(i, (aw, ah, p))| format!(r#"{{"id":"i{i}","w":{aw},"h":{ah},"u":"","p":"{p}"}}"#))
        .collect();
    let layers: Vec<String> = (0..assets.len())
        .map(|i| {
            format!(
                r#"{{"ty":2,"ind":{},"refId":"i{i}","ip":0,"op":10,"st":0,"ks":{{}}}}"#,
                i + 1
            )
        })
        .collect();
    format!(
        r#"{{"v":"5.7.4","fr":30,"ip":0,"op":10,"w":{w},"h":{h},"assets":[{}],"layers":[{}]}}"#,
        assets_json.join(","),
        layers.join(",")
    )
}

fn data_url(mime: &str, data: &[u8]) -> String {
    format!("data:{mime};base64,{}", b64(data))
}

fn render(comp: &Composition, w: u32, h: u32) -> Vec<u8> {
    let mut px = vec![0; (w * h * 4) as usize];
    let mut s = Surface::new(&mut px, w, h, w as usize * 4, PixelFormat::Rgba8Premul).unwrap();
    Player::new(comp.clone()).render(0.0, &mut s).unwrap();
    px
}

/// The checker as make_fixtures.py draws it: straight colour and alpha at (x, y).
fn checker(x: usize, y: usize) -> [u8; 4] {
    let (c, r) = (x / 4, y / 4);
    let colours = [[230, 51, 38], [38, 77, 230], [51, 178, 77], [242, 204, 26]];
    let [cr, cg, cb] = colours[(c + r) % 4];
    [cr, cg, cb, [255, 255, 128, 0][(c * 3 + r) % 4]]
}

fn premul([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    let m = |v: u8| ((u32::from(v) * u32::from(a) + 127) / 255) as u8;
    [m(r), m(g), m(b), a]
}

#[test]
fn png_at_one_to_one_is_exact() {
    let json = doc(16, 12, &[(16, 12, data_url("image/png", CHECKER))]);
    let comp = Composition::from_slice(json.as_bytes()).unwrap();
    assert!(comp.feature_report().warnings.is_empty());
    let px = render(&comp, 16, 12);
    for y in 0..12 {
        for x in 0..16 {
            let got = &px[(y * 16 + x) * 4..][..4];
            assert_eq!(got, premul(checker(x, y)), "({x}, {y})");
        }
    }
}

/// Each decoder's output, drawn at 1:1, against the checker (or the photo's own formula).
#[test]
fn every_format() {
    let case = |name: &str, mime: &str| {
        let bytes = std::fs::read(format!("../../tests/fixtures/images/{name}")).unwrap();
        let (w, h) = if name.starts_with("photo") {
            (24, 16)
        } else {
            (16, 12)
        };
        let json = doc(w, h, &[(w, h, data_url(mime, &bytes))]);
        let comp = Composition::from_slice(json.as_bytes()).unwrap();
        assert!(comp.feature_report().warnings.is_empty(), "{name}");
        (render(&comp, w, h), w as usize)
    };
    let grey = |[r, g, b, a]: [u8; 4]| {
        // Pillow's ITU-R 601 luma, rounded.
        let l = ((u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114 + 500) / 1000) as u8;
        [l, l, l, a]
    };
    let (px, w) = case("grey.png", "image/png");
    let (pa, _) = case("grey-alpha.png", "image/png");
    let (pp, _) = case("palette.png", "image/png");
    let (p16, _) = case("grey16.png", "image/png");
    for y in 0..12 {
        for x in 0..16 {
            let i = (y * w + x) * 4;
            let [l, _, _, _] = grey(checker(x, y));
            assert_eq!(&px[i..i + 4], [l, l, l, 255], "grey ({x}, {y})");
            assert_eq!(&p16[i..i + 4], [l, l, l, 255], "grey16 ({x}, {y})");
            assert_eq!(
                &pa[i..i + 4],
                premul(grey(checker(x, y))),
                "grey-alpha ({x}, {y})"
            );
            // The palette's index 0 is transparent; every other entry is opaque.
            let pal = &pp[i..i + 4];
            assert!(pal[3] == 0 || pal[3] == 255, "palette ({x}, {y}) {pal:?}");
        }
    }
    let photo = |x: usize, y: usize| [40 + x as u8 * 8, 60 + y as u8 * 10, 200 - x as u8 * 5, 255];
    let (webp, w) = case("photo-lossless.webp", "image/webp");
    let (jpeg, _) = case("photo.jpg", "image/jpeg");
    for y in 0..16 {
        for x in 0..24 {
            let i = (y * w + x) * 4;
            assert_eq!(&webp[i..i + 4], photo(x, y), "webp ({x}, {y})");
            // Lossy: close, and opaque.
            let j = &jpeg[i..i + 4];
            assert_eq!(j[3], 255);
            for k in 0..3 {
                assert!(j[k].abs_diff(photo(x, y)[k]) <= 12, "jpeg ({x}, {y}) {j:?}");
            }
        }
    }
    let (badge, _) = case("badge.webp", "image/webp");
    assert_eq!(&badge[0..4], [0, 0, 0, 0]);
    // The disc is opaque blue; the square inside it is yellow at 160/255 over it in the file.
    let disc = (7 * 16 + 2) * 4;
    assert_eq!(&badge[disc..disc + 4], [38, 77, 230, 255]);
    let square = (7 * 16 + 7) * 4;
    assert_eq!(&badge[square..square + 4], premul([242, 204, 26, 160]));
}

#[test]
fn pixel_limit() {
    let json = doc(16, 12, &[(16, 12, data_url("image/png", CHECKER))]);
    let mut o = LoadOptions::default();
    o.max_image_pixels = 16 * 12;
    assert!(Composition::from_slice_with(json.as_bytes(), &o).is_ok());
    o.max_image_pixels = 16 * 12 - 1;
    match Composition::from_slice_with(json.as_bytes(), &o) {
        Err(Error::Format(lottier_format::Error::LimitExceeded {
            limit: Limit::ImagePixels,
            path,
            ..
        })) => assert_eq!(path, "assets[0]"),
        other => panic!("{other:?}"),
    }
    // Two images share the budget.
    let two = doc(
        16,
        12,
        &[
            (16, 12, data_url("image/png", CHECKER)),
            (16, 12, data_url("image/png", CHECKER)),
        ],
    );
    o.max_image_pixels = 2 * 16 * 12 - 1;
    assert!(Composition::from_slice_with(two.as_bytes(), &o).is_err());
}

#[test]
fn bad_and_unused_images() {
    let mut damaged = CHECKER.to_vec();
    damaged.truncate(40);
    let json = doc(
        16,
        12,
        &[
            (16, 12, data_url("image/png", &damaged)),
            (16, 12, data_url("image/gif", b"GIF89a....")),
        ],
    );
    let comp = Composition::from_slice(json.as_bytes()).unwrap();
    let w = comp
        .feature_report()
        .warning(WarningKind::BadImage)
        .unwrap();
    assert_eq!((w.path.as_str(), w.count), ("assets[0]", 2));
    assert!(render(&comp, 16, 12).iter().all(|&b| b == 0));
    // An asset no layer draws is not decoded: no warning, and no budget used.
    let unused = format!(
        r#"{{"v":"5.7.4","fr":30,"ip":0,"op":10,"w":8,"h":8,"assets":[{{"id":"x","w":8,"h":8,"p":"{}"}}],"layers":[]}}"#,
        data_url("image/png", &damaged)
    );
    let mut o = LoadOptions::default();
    o.max_image_pixels = 0;
    let comp = Composition::from_slice_with(unused.as_bytes(), &o).unwrap();
    assert!(comp.feature_report().warnings.is_empty());
}

#[test]
fn external_images_come_from_the_caller() {
    let json =
        doc(16, 12, &[(16, 12, "checker.png".into())]).replace(r#""u":"""#, r#""u":"images/""#);
    // Without a resolver: not drawn, with a warning.
    let comp = Composition::from_slice(json.as_bytes()).unwrap();
    let w = comp
        .feature_report()
        .warning(WarningKind::MissingImage)
        .unwrap();
    assert_eq!(w.path, "assets[0]");
    assert!(render(&comp, 16, 12).iter().all(|&b| b == 0));
    // With one: asked for `u` and `p`, and drawn.
    let mut asked = Vec::new();
    let comp =
        Composition::from_slice_with_images(json.as_bytes(), &LoadOptions::default(), |u, p| {
            asked.push(format!("{u}|{p}"));
            Some(CHECKER.to_vec())
        })
        .unwrap();
    assert_eq!(asked, ["images/|checker.png"]);
    assert!(comp.feature_report().warnings.is_empty());
    assert_eq!(&render(&comp, 16, 12)[..4], premul(checker(0, 0)));
    // A resolver that has nothing.
    let comp =
        Composition::from_slice_with_images(json.as_bytes(), &LoadOptions::default(), |_, _| None)
            .unwrap();
    assert!(
        comp.feature_report()
            .warning(WarningKind::MissingImage)
            .is_some()
    );
}
