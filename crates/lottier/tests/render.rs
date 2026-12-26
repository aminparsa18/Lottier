//! End to end: compositions rendered by `Player`, against the exact coverage reference (D17)
//! with the `f64` paint and compositing formulas (planning.md M4 S3).

#![allow(
    clippy::panic,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::expect_used
)]

#[path = "../../lottier-raster/tests/common/mod.rs"]
mod common;

use common::Exact;
use lottier::{Composition, Error, PixelFormat, Player, Surface, SurfaceError};
use lottier_geom::{Affine, Direction, LineCap, LineJoin, Path, Point, StrokeStyle, Stroker};
use lottier_raster::FillRule;

const N: usize = 64;

fn comp(w: u32, h: u32, layers: &[String]) -> Composition {
    let json = format!(
        r#"{{"v":"5.7.4","fr":30,"ip":0,"op":10,"w":{w},"h":{h},"layers":[{}]}}"#,
        layers.join(",")
    );
    Composition::from_slice(json.as_bytes()).unwrap()
}

fn shape_layer(shapes: &str, extra: &str) -> String {
    format!(r#"{{"ty":4,"ip":0,"op":10,"st":0,"ks":{{}},"shapes":[{shapes}]{extra}}}"#)
}

fn render_fmt(c: &Composition, w: usize, h: usize, format: PixelFormat) -> Vec<u8> {
    let mut px = vec![0xAB_u8; w * h * 4]; // render must replace old pixels
    let mut s = Surface::new(&mut px, w as u32, h as u32, w * 4, format).unwrap();
    Player::new(c.clone()).render(0.0, &mut s).unwrap();
    px
}

fn render(c: &Composition) -> Vec<u8> {
    render_fmt(c, N, N, PixelFormat::Rgba8Premul)
}

/// A straight colour times `opacity`, premultiplied and rounded to 8 bits once, as the surface
/// stores a paint (R2).
fn premul(rgb: [f64; 3], opacity: f64) -> [f64; 4] {
    let a = (opacity * 255.0).round();
    [
        (rgb[0] * opacity * 255.0).round(),
        (rgb[1] * opacity * 255.0).round(),
        (rgb[2] * opacity * 255.0).round(),
        a,
    ]
}

/// Source-over of `src` with coverage `c` onto `dst`, exact then rounded once (R2).
fn over(src: [f64; 4], c: f64, dst: [f64; 4]) -> [f64; 4] {
    let sa = src[3] / 255.0;
    core::array::from_fn(|i| (src[i] * c + dst[i] * (1.0 - sa * c)).round())
}

/// Largest difference over pixels without overlap (D17).
fn worst(got: &[u8], want: &[[f64; 4]], exact: &Exact) -> u32 {
    let mut worst = 0;
    for (i, w) in want.iter().enumerate() {
        if exact.overlap[i] {
            continue;
        }
        for ch in 0..4 {
            let d = (got[i * 4 + ch] as i32 - w[ch] as i32).unsigned_abs();
            worst = worst.max(d);
        }
    }
    worst
}

#[test]
fn a_fill_with_layer_opacity_matches_exact_compositing() {
    // Colour 0.5 is written as rgb(127) (D24); layer opacity 60% is folded into the fill.
    let c = comp(
        64,
        64,
        &[shape_layer(
            r#"{"ty":"el","p":{"k":[30,33]},"s":{"k":[41,27]}},{"ty":"fl","c":{"k":[1,0.5,0,1]},"o":{"k":100},"r":1}"#,
            r#","ks":{"o":{"k":60}}"#,
        )],
    );
    let mut path = Path::new();
    path.push_ellipse(
        Point::new(30.0, 33.0),
        Point::new(41.0, 27.0),
        Direction::Clockwise,
    );
    let exact = Exact::new(&path, &Affine::IDENTITY, 0.25, FillRule::NonZero, N, N);
    let src = premul([1.0, 127.0 / 255.0, 0.0], 0.6);
    let want: Vec<_> = exact
        .coverage
        .iter()
        .map(|&cov| over(src, cov, [0.0; 4]))
        .collect();
    assert!(worst(&render(&c), &want, &exact) <= 1);
}

#[test]
fn a_stroke_is_outlined_in_its_groups_space() {
    // A square stroked inside a group scaled 2x horizontally: the stroke is twice as wide on
    // the left and right sides as on the top and bottom.
    let group = r#"{"ty":"gr","it":[{"ty":"rc","d":1,"p":{"k":[0,0]},"s":{"k":[20,30]},"r":{"k":0}},{"ty":"st","c":{"k":[0,0,1,1]},"o":{"k":100},"w":{"k":3},"lc":1,"lj":1,"ml":4},{"ty":"tr","p":{"k":[32,32]},"s":{"k":[200,100]}}]}"#;
    let c = comp(64, 64, &[shape_layer(group, "")]);
    let mut square = Path::new();
    square.push_rect(
        Point::new(0.0, 0.0),
        Point::new(20.0, 30.0),
        0.0,
        Direction::Clockwise,
    );
    let style = StrokeStyle {
        width: 3.0,
        cap: LineCap::Butt,
        join: LineJoin::Miter,
        miter_limit: 4.0,
    };
    let m = Affine::new(2.0, 0.0, 0.0, 1.0, 32.0, 32.0);
    // The backend outlines at 0.25 px over |a|+|b|+|c|+|d| (D25).
    let mut outline = Path::new();
    Stroker::default().stroke(&square, &style, 0.25 / 3.0, &mut outline);
    let exact = Exact::new(&outline, &m, 0.25, FillRule::NonZero, N, N);
    let src = premul([0.0, 0.0, 1.0], 1.0);
    let want: Vec<_> = exact
        .coverage
        .iter()
        .map(|&cov| over(src, cov, [0.0; 4]))
        .collect();
    let got = render(&c);
    assert!(worst(&got, &want, &exact) <= 1);
    // Left side 6 px wide (x 9..15), top side 3 px tall (y 15.5..18.5).
    let alpha = |x: usize, y: usize| got[(y * N + x) * 4 + 3];
    assert_eq!((alpha(9, 32), alpha(14, 32), alpha(15, 32)), (255, 255, 0));
    assert_eq!((alpha(32, 16), alpha(32, 17), alpha(32, 19)), (255, 255, 0));
}

#[test]
fn group_opacity_over_overlapping_fills_uses_a_layer() {
    // Red and blue squares overlapping in a group at 50%: the overlap shows blue at 50%, not
    // blue at 50% over red at 50%.
    let group = r#"{"ty":"gr","it":[{"ty":"rc","d":1,"p":{"k":[40,32]},"s":{"k":[24,24]},"r":{"k":0}},{"ty":"fl","c":{"k":[0,0,1,1]},"o":{"k":100},"r":1},{"ty":"rc","d":1,"p":{"k":[24,32]},"s":{"k":[24,24]},"r":{"k":0}},{"ty":"fl","c":{"k":[1,0,0,1]},"o":{"k":100},"r":1},{"ty":"tr","o":{"k":50}}]}"#;
    let c = comp(64, 64, &[shape_layer(group, "")]);
    let got = render(&c);
    let px = |x: usize, y: usize| &got[(y * N + x) * 4..][..4];
    // The layer composites at factor round(0.5·255) = 128.
    assert_eq!(px(32, 32), [0, 0, 128, 128]); // overlap: blue drawn on top of red
    assert_eq!(px(16, 32), [128, 0, 0, 128]); // red only
    assert_eq!(px(48, 32), [0, 0, 128, 128]); // blue only
    assert_eq!(px(2, 2), [0, 0, 0, 0]);
}

#[test]
fn margins_outside_the_composition_stay_empty() {
    // A 64x32 composition in a 64x64 surface: drawn in rows 16..48 only, even though the solid
    // layer is much larger than the composition.
    let solid = r##"{"ty":1,"ip":0,"op":10,"st":0,"ks":{"p":{"k":[-100,-100]}},"sc":"#ffffff","sw":1000,"sh":1000}"##;
    let c = comp(64, 32, &[solid.into()]);
    let got = render(&c);
    for y in 0..N {
        let want = if (16..48).contains(&y) { 255 } else { 0 };
        for x in 0..N {
            assert_eq!(got[(y * N + x) * 4 + 3], want, "({x}, {y})");
        }
    }
}

#[test]
fn a_multiply_layer_blends_with_what_is_under_it() {
    let red = r##"{"ty":1,"ip":0,"op":10,"st":0,"ks":{},"sc":"#ff0000","sw":64,"sh":64}"##;
    let green = shape_layer(
        r#"{"ty":"rc","d":1,"p":{"k":[32,32]},"s":{"k":[20,20]},"r":{"k":0}},{"ty":"fl","c":{"k":[0,1,0,1]},"o":{"k":100},"r":1}"#,
        r#","bm":1"#,
    );
    // Layers draw last first: red at the bottom, green multiplied over it.
    let got = render(&comp(64, 64, &[green, red.into()]));
    let px = |x: usize, y: usize| &got[(y * N + x) * 4..][..4];
    assert_eq!(px(32, 32), [0, 0, 0, 255]);
    assert_eq!(px(2, 2), [255, 0, 0, 255]);
}

#[test]
fn a_linear_gradient_runs_from_start_to_end() {
    let shapes = r#"{"ty":"rc","d":1,"p":{"k":[32,32]},"s":{"k":[64,64]},"r":{"k":0}},{"ty":"gf","o":{"k":100},"r":1,"t":1,"s":{"k":[0,0]},"e":{"k":[64,0]},"g":{"p":2,"k":{"k":[0,1,0,0,1,0,0,1]}}}"#;
    let got = render(&comp(64, 64, &[shape_layer(shapes, "")]));
    let px = |x: usize| &got[(32 * N + x) * 4..][..4];
    assert!(px(0)[0] >= 250 && px(0)[2] <= 5, "{:?}", px(0));
    assert!(px(63)[2] >= 250 && px(63)[0] <= 5, "{:?}", px(63));
    let mut last = 255;
    for x in 0..N {
        assert!(px(x)[0] <= last, "red must fall left to right");
        last = px(x)[0];
    }
}

#[test]
fn bgra_surfaces_swap_red_and_blue() {
    let shapes = r#"{"ty":"rc","d":1,"p":{"k":[32,32]},"s":{"k":[64,64]},"r":{"k":0}},{"ty":"fl","c":{"k":[1,0,0,1]},"o":{"k":100},"r":1}"#;
    let c = comp(64, 64, &[shape_layer(shapes, "")]);
    assert_eq!(
        &render_fmt(&c, N, N, PixelFormat::Bgra8Premul)[..4],
        [0, 0, 255, 255]
    );
}

#[test]
fn empty_compositions_and_surfaces() {
    // Nothing to draw: the surface is cleared to transparent.
    assert!(render(&comp(64, 64, &[])).iter().all(|&b| b == 0));
    // A zero-size surface renders nothing and does not fail.
    let c = comp(64, 64, &[]);
    let mut s = Surface::new(&mut [], 0, 0, 0, PixelFormat::Rgba8Premul).unwrap();
    Player::new(c).render(0.0, &mut s).unwrap();
}

#[test]
fn errors_are_values() {
    let e = Composition::from_slice(b"{").unwrap_err();
    assert!(matches!(e, Error::Format(_)));
    let mut px = [0u8; 8];
    let e: Error = Surface::new(&mut px, 4, 4, 16, PixelFormat::Rgba8Premul)
        .unwrap_err()
        .into();
    assert_eq!(e, Error::Surface(SurfaceError::BufferTooSmall));
}

#[test]
fn composition_reports_its_header() {
    let c = comp(120, 80, &[]);
    assert_eq!((c.width(), c.height()), (120, 80));
    assert_eq!(
        (c.frame_rate(), c.in_point(), c.out_point()),
        (30.0, 0.0, 10.0)
    );
    assert_eq!(c.frame_count(), 10.0);
    assert!(c.feature_report().unsupported().next().is_none());
}

#[test]
fn compositions_are_shared_and_players_sent() {
    fn send_sync<T: Send + Sync>() {}
    fn send<T: Send>() {}
    send_sync::<Composition>();
    send::<Player>();
}

/// A composition with precomposition assets (`id`, layers).
fn comp_with(w: u32, h: u32, layers: &[String], assets: &[(&str, String)]) -> Composition {
    let assets: Vec<String> = assets
        .iter()
        .map(|(id, l)| format!(r#"{{"id":"{id}","layers":[{l}]}}"#))
        .collect();
    let json = format!(
        r#"{{"v":"5.7.4","fr":30,"ip":0,"op":10,"w":{w},"h":{h},"layers":[{}],"assets":[{}]}}"#,
        layers.join(","),
        assets.join(",")
    );
    Composition::from_slice(json.as_bytes()).unwrap()
}

#[test]
fn a_rotated_precomposition_is_clipped_to_its_rectangle() {
    // A 30 x 20 precomposition turned 30° and moved to (32, 20); inside, a solid that overhangs
    // the clip by 10 units on every side. What shows is exactly the turned rectangle.
    let solid = r##"{"ty":1,"ip":0,"op":10,"st":0,"sc":"#3366cc","sw":50,"sh":40,"ks":{"p":{"k":[-10,-10]}}}"##;
    let c = comp_with(
        64,
        64,
        &[r#"{"ty":0,"refId":"a","w":30,"h":20,"ip":0,"op":10,"st":0,"ks":{"p":{"k":[32,20]},"r":{"k":30}}}"#.into()],
        &[("a", solid.into())],
    );
    let m = Affine::rotate_degrees(30.0).then(Affine::translate(32.0, 20.0));
    let rect = common::polygon(&[(0.0, 0.0), (30.0, 0.0), (30.0, 20.0), (0.0, 20.0)]);
    let exact = Exact::new(&rect, &m, 0.25, FillRule::NonZero, N, N);
    let src = premul(
        [
            0x33 as f64 / 255.0,
            0x66 as f64 / 255.0,
            0xcc as f64 / 255.0,
        ],
        1.0,
    );
    let want: Vec<_> = exact
        .coverage
        .iter()
        .map(|&cov| over(src, cov, [0.0; 4]))
        .collect();
    assert!(worst(&render(&c), &want, &exact) <= 1);
}

#[test]
fn a_precomposition_the_size_of_the_frame_draws_as_its_content() {
    // The clip holds the whole viewport, so the backend skips it: the same bytes as the content
    // drawn straight in the root.
    let shapes = r#"{"ty":"el","p":{"k":[30,33]},"s":{"k":[41,27]}},{"ty":"fl","c":{"k":[1,0.5,0,1]},"o":{"k":100},"r":1}"#;
    let direct = comp(64, 64, &[shape_layer(shapes, "")]);
    let nested = comp_with(
        64,
        64,
        &[r#"{"ty":0,"refId":"a","w":64,"h":64,"ip":0,"op":10,"st":0,"ks":{}}"#.into()],
        &[("a", shape_layer(shapes, ""))],
    );
    assert_eq!(render(&nested), render(&direct));
}
