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

/// A white rectangle of `w` x `h` centred at (`x`, `y`), filled or stroked `stroke` wide.
fn small_rect(x: f32, y: f32, w: f32, h: f32, stroke: Option<f32>) -> String {
    let paint = match stroke {
        Some(sw) => format!(
            r#"{{"ty":"st","c":{{"k":[1,1,1,1]}},"o":{{"k":100}},"w":{{"k":{sw}}},"lc":2,"lj":2}}"#
        ),
        None => r#"{"ty":"fl","c":{"k":[1,1,1,1]},"o":{"k":100}}"#.to_string(),
    };
    format!(
        r#"{{"ty":"gr","it":[{{"ty":"rc","d":1,"p":{{"k":[{x},{y}]}},"s":{{"k":[{w},{h}]}},"r":{{"k":0}}}},{paint},{{"ty":"tr"}}]}}"#
    )
}

#[test]
fn drawings_too_small_to_change_a_byte_are_skipped_and_others_drawn() {
    // A 0.1 x 0.1 px square inside pixel (10, 10) covers 1% of it: 2.55 levels, drawn as 3.
    let tiny = comp(
        64,
        64,
        &[shape_layer(&small_rect(10.5, 10.5, 0.1, 0.1, None), "")],
    );
    let got = render(&tiny);
    assert_eq!(&got[(10 * N + 10) * 4..][..4], &[3, 3, 3, 3]);
    assert_eq!(got.iter().filter(|&&b| b != 0).count(), 4);
    // Below 1/1024 px² (here 0.02 x 0.02, 0.1 of a level) the backend skips the drawing, which
    // is what rounding would have made of it: the bytes are those of an empty frame. So are
    // those of drawings off the surface, filled or stroked (their outline's reach included).
    let empty = render(&comp(64, 64, &[]));
    for skipped in [
        small_rect(20.5, 20.5, 0.02, 0.02, None),
        small_rect(20.5, 20.5, 0.001, 30.0, None),
        small_rect(-20.0, 30.0, 30.0, 30.0, None),
        small_rect(-20.0, 30.0, 30.0, 30.0, Some(9.0)),
        small_rect(20.0, 30.0, 1e8, 1e-9, Some(1e-9)),
    ] {
        let c = comp(64, 64, &[shape_layer(&skipped, "")]);
        assert_eq!(render(&c), empty, "{skipped}");
    }
    // A stroke whose path is off the surface but whose outline reaches into it is drawn: a
    // square ending at x = -1, 6 px wide, reaches x = 2.
    let reaching = comp(
        64,
        64,
        &[shape_layer(
            &small_rect(-11.0, 30.0, 20.0, 20.0, Some(6.0)),
            "",
        )],
    );
    let got = render(&reaching);
    assert_eq!(got[(30 * N + 1) * 4 + 3], 255);
}

#[test]
fn a_stroke_stretched_a_trillion_times_has_a_bounded_outline() {
    // Found by the `render` fuzz target (a repeater compounding its scale): a round-joined
    // circle of radius 10, 53 wide, scaled 10¹² times. In path units the backend's tolerance
    // is 0.25 / (2 · 10¹²), far below what the coordinates can hold; without the stroker's
    // floor (2⁻²⁰ of the outline's size) each of the 1024 points flattening puts on each
    // quarter of the circle got a 1024-point round join: 8 million points a frame. The circle's
    // left edge is near x = 0 (to within f32's spacing at 10¹³) and its stroke 5 · 10¹³ px
    // wide, so the surface is inside the stroke.
    let circle = r#"{"ty":"gr","it":[{"ty":"el","d":1,"p":{"k":[0,0]},"s":{"k":[20,20]}},{"ty":"st","c":{"k":[1,1,1,1]},"o":{"k":100},"w":{"k":53},"lc":2,"lj":2},{"ty":"tr","p":{"k":[1.0e13,32]},"s":{"k":[1.0e14,1.0e14]}}]}"#;
    let c = comp(64, 64, &[shape_layer(circle, "")]);
    let got = render(&c);
    assert!(got.as_chunks::<4>().0.iter().all(|p| *p == [255; 4]));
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
fn a_fractional_canvas_size_is_fitted_as_written() {
    // A 64 x 32.5 canvas filled white edge to edge, into 64 x 32: scaled by 32 / 32.5 and
    // centred, leaving (64 - 64 · 32/32.5) / 2 = 0.4923 px on each side (D37, lottie-web's
    // viewBox). The first and last columns are 0.5077 covered by the fill, times the viewport
    // clip's own 0.5077 there (D25). Coverage is held in 8 bits: 129 each, combined as
    // 129 · 129 / 255 = 65.3, so alpha 65. Rounding the height down to 32 first would fill
    // them.
    let json = br#"{"v":"5.7.4","fr":30,"ip":0,"op":10,"w":64,"h":32.5,"layers":[{"ty":4,"ip":0,"op":10,"st":0,"ks":{},"shapes":[{"ty":"rc","d":1,"p":{"k":[32,16.25]},"s":{"k":[64,32.5]},"r":{"k":0}},{"ty":"fl","c":{"k":[1,1,1,1]},"o":{"k":100}}]}]}"#;
    let c = Composition::from_slice(json).unwrap();
    assert_eq!((c.width(), c.height()), (64, 32));
    let got = render_fmt(&c, 64, 32, PixelFormat::Rgba8Premul);
    let alpha = |x: usize, y: usize| got[(y * 64 + x) * 4 + 3];
    for y in [0, 16, 31] {
        assert_eq!(
            (alpha(0, y), alpha(1, y), alpha(62, y), alpha(63, y)),
            (65, 255, 255, 65)
        );
    }
}

#[test]
fn a_background_over_the_whole_frame_replaces_what_the_buffer_held() {
    // An opaque solid over every pixel lets the frame skip clearing (planning-render.md D1c):
    // whatever the buffer held before, the frame is the same. A background one pixel short
    // still clears the rest.
    let frame = |solid_w: u32, prefill: u8| {
        let c = comp(
            64,
            48,
            &[
                shape_layer(&small_rect(20.0, 10.0, 12.0, 9.0, None), ""),
                format!(
                    r##"{{"ty":1,"ip":0,"op":10,"st":0,"sc":"#3080c0","sw":{solid_w},"sh":48,"ks":{{}}}}"##
                ),
            ],
        );
        let mut player = Player::new(c);
        let mut px = vec![prefill; 64 * 48 * 4];
        let mut s = Surface::new(&mut px, 64, 48, 64 * 4, PixelFormat::Rgba8Premul).unwrap();
        player.render(0.0, &mut s).unwrap();
        px
    };
    assert_eq!(frame(64, 0), frame(64, 0xa5));
    let short = frame(63, 0xa5);
    assert_eq!(short, frame(63, 0));
    // Column 63 is outside the 63 px solid and the rectangle: cleared.
    assert_eq!(&short[63 * 4..64 * 4], &[0, 0, 0, 0]);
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

// --- Masks (planning.md M5.4, D31) ------------------------------------------------------------

/// A mask over the polygon `points` (open when `closed` is false), with extra keys.
fn mask(mode: &str, points: &[(f32, f32)], closed: bool, extra: &str) -> String {
    let v: Vec<String> = points.iter().map(|(x, y)| format!("[{x},{y}]")).collect();
    let z = vec!["[0,0]"; points.len()].join(",");
    format!(
        r#"{{"mode":"{mode}","pt":{{"k":{{"c":{closed},"v":[{}],"i":[{z}],"o":[{z}]}}}},"o":{{"k":100}},"x":{{"k":0}}{extra}}}"#,
        v.join(",")
    )
}

/// A red solid layer of 100 x 100 at (`x`, `y`) with `masks`.
fn masked_solid(x: f32, y: f32, masks: &[String]) -> String {
    format!(
        r##"{{"ty":1,"ip":0,"op":10,"st":0,"sc":"#ff0000","sw":100,"sh":100,"ks":{{"p":{{"k":[{x},{y}]}}}},"masksProperties":[{}]}}"##,
        masks.join(",")
    )
}

/// Exact coverage of `points` mapped by `m`.
fn exact_polygon(points: &[(f32, f32)], m: &Affine) -> Exact {
    Exact::new(&common::polygon(points), m, 0.25, FillRule::NonZero, N, N)
}

/// The red solid composited through a mask of coverage `mask(i)` per pixel, against the
/// rendering, skipping pixels where any of `exacts` is not exact.
fn worst_masked(c: &Composition, exacts: &[&Exact], mask: impl Fn(usize) -> f64) -> u32 {
    let src = premul([1.0, 0.0, 0.0], 1.0);
    let want: Vec<_> = (0..N * N).map(|i| over(src, mask(i), [0.0; 4])).collect();
    let mut all = Exact {
        width: N,
        height: N,
        coverage: vec![0.0; N * N],
        overlap: vec![false; N * N],
    };
    for e in exacts {
        for (o, &x) in all.overlap.iter_mut().zip(&e.overlap) {
            *o |= x;
        }
    }
    worst(&render(c), &want, &all)
}

const TRI: [(f32, f32); 3] = [(4.5, 6.0), (50.0, 12.25), (20.0, 51.5)];

#[test]
fn an_add_mask_shows_the_layer_inside_its_path_in_layer_space() {
    // The solid is moved to (-30, -20); the mask, in the layer's space, moves with it.
    let pts: Vec<(f32, f32)> = TRI.iter().map(|&(x, y)| (x + 30.0, y + 20.0)).collect();
    let c = comp(
        64,
        64,
        &[masked_solid(-30.0, -20.0, &[mask("a", &pts, true, "")])],
    );
    let e = exact_polygon(&pts, &Affine::translate(-30.0, -20.0));
    assert!(worst_masked(&c, &[&e], |i| e.coverage[i]) <= 1);
}

#[test]
fn masks_combine_in_order_with_their_opacities() {
    // Add a rectangle, subtract the triangle at 50%, intersect a diamond at 80%; lighten adds.
    let rect = [(8.0, 8.0), (56.5, 8.0), (56.5, 44.0), (8.0, 44.0)];
    let diamond = [(32.0, 2.0), (62.0, 30.0), (32.0, 60.0), (2.0, 30.0)];
    let small = [(40.0, 50.0), (60.0, 50.0), (60.0, 60.0), (40.0, 60.0)];
    let c = comp(
        64,
        64,
        &[masked_solid(
            0.0,
            0.0,
            &[
                mask("a", &rect, true, ""),
                mask("s", &TRI, true, r#","o":{"k":50}"#),
                mask("i", &diamond, true, r#","o":{"k":80}"#),
                mask("l", &small, true, ""),
            ],
        )],
    );
    let id = Affine::IDENTITY;
    let (r, t, d, s) = (
        exact_polygon(&rect, &id),
        exact_polygon(&TRI, &id),
        exact_polygon(&diamond, &id),
        exact_polygon(&small, &id),
    );
    let m = |i: usize| {
        let a = r.coverage[i] * (1.0 - 0.5 * t.coverage[i]) * (0.8 * d.coverage[i]);
        a + s.coverage[i] - a * s.coverage[i]
    };
    // Each step rounds to 8 bits once.
    assert!(worst_masked(&c, &[&r, &t, &d, &s], m) <= 2);
}

#[test]
fn a_first_subtract_starts_from_full_coverage() {
    let c = comp(
        64,
        64,
        &[masked_solid(0.0, 0.0, &[mask("s", &TRI, true, "")])],
    );
    let e = exact_polygon(&TRI, &Affine::IDENTITY);
    assert!(worst_masked(&c, &[&e], |i| 1.0 - e.coverage[i]) <= 1);
}

#[test]
fn an_inverted_mask_covers_the_outside_whatever_its_winding() {
    // The spec's inversion (D31): opacity·(1 − M) everywhere, for either direction of the path.
    let reversed: Vec<(f32, f32)> = TRI.iter().rev().copied().collect();
    let one = |pts: &[(f32, f32)]| {
        comp(
            64,
            64,
            &[masked_solid(
                0.0,
                0.0,
                &[mask("a", pts, true, r#","inv":true,"o":{"k":60}"#)],
            )],
        )
    };
    let e = exact_polygon(&TRI, &Affine::IDENTITY);
    assert!(worst_masked(&one(&TRI), &[&e], |i| 0.6 * (1.0 - e.coverage[i])) <= 1);
    assert_eq!(render(&one(&TRI)), render(&one(&reversed)));
}

#[test]
fn an_open_mask_path_has_no_coverage() {
    // lottie-web writes an empty path: an open add mask hides the layer, even inverted.
    let c = comp(
        64,
        64,
        &[masked_solid(
            0.0,
            0.0,
            &[mask("a", &TRI, false, r#","inv":true"#)],
        )],
    );
    assert!(render(&c).iter().all(|&b| b == 0));
}

/// A `w` x `h` rectangle at (`x`, `y`), clockwise.
fn rect_points(x: f32, y: f32, w: f32, h: f32) -> [(f32, f32); 4] {
    [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
}

/// Exact coverage of the polygon's outline stroked `width` wide, as lottie-web strokes an
/// expansion: miter joins (limit 4), and the outline left open where it returns to the first
/// point, so butt caps meet there.
fn stroke_exact(points: &[(f32, f32)], width: f32) -> Exact {
    let mut line = Path::new();
    for (i, &(x, y)) in points.iter().chain(points.first()).enumerate() {
        if i == 0 {
            line.move_to(common::p(x, y));
        } else {
            line.line_to(common::p(x, y));
        }
    }
    let mut outline = Path::new();
    Stroker::new().stroke(
        &line,
        &StrokeStyle {
            width,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter_limit: 4.0,
        },
        0.01,
        &mut outline,
    );
    Exact::new(&outline, &Affine::IDENTITY, 0.25, FillRule::NonZero, N, N)
}

#[test]
fn a_positive_expansion_adds_a_stroke_at_full_opacity() {
    // lottie-web strokes the path at twice the expansion, with no stroke opacity: the fill at
    // the mask's 50% under a stroke 6 wide at 100% (notched at the first corner).
    let pts = rect_points(15.5, 12.25, 30.0, 25.0);
    let c = comp(
        64,
        64,
        &[masked_solid(
            0.0,
            0.0,
            &[mask("a", &pts, true, r#","o":{"k":50},"x":{"k":3}"#)],
        )],
    );
    let fill = exact_polygon(&pts, &Affine::IDENTITY);
    let stroke = stroke_exact(&pts, 6.0);
    let m = |i: usize| {
        let (f, s) = (0.5 * fill.coverage[i], stroke.coverage[i]);
        s + f - s * f
    };
    assert!(worst_masked(&c, &[&fill, &stroke], m) <= 2);
}

#[test]
fn a_negative_expansion_shrinks_the_path() {
    // lottie-web erodes the path, stroked at 1 px, by 3.5: the edge moves in by 3.
    let c = comp(
        64,
        64,
        &[masked_solid(
            0.0,
            0.0,
            &[mask(
                "a",
                &rect_points(15.5, 12.25, 30.0, 25.0),
                true,
                r#","x":{"k":-3.5}"#,
            )],
        )],
    );
    // The corners, where the stroke that cuts the edge overlaps itself, are not exact (D17).
    let pts = rect_points(15.5, 12.25, 30.0, 25.0);
    let inset = exact_polygon(&rect_points(18.5, 15.25, 24.0, 19.0), &Affine::IDENTITY);
    let cut = stroke_exact(&pts, 6.0);
    assert!(worst_masked(&c, &[&inset, &cut], |i| inset.coverage[i]) <= 1);
}

#[test]
fn a_mask_covers_overlapping_drawings_as_one_group() {
    // Two opaque squares overlap; a mask at 50% over the layer halves the group, so the overlap
    // shows the top square at 50%, not a mix of both (which masking each drawing would give).
    let sq = |x: f32, rgb: &str| {
        format!(
            r#"{{"ty":"gr","it":[{{"ty":"rc","p":{{"k":[{x},32]}},"s":{{"k":[30,30]}},"r":{{"k":0}}}},{{"ty":"fl","c":{{"k":[{rgb},1]}},"o":{{"k":100}},"r":1}}]}}"#
        )
    };
    let whole = rect_points(0.0, 0.0, 64.0, 64.0);
    let c = comp(
        64,
        64,
        &[shape_layer(
            &format!("{},{}", sq(24.0, "0,0,1"), sq(40.0, "0,1,0")),
            &format!(
                r#","masksProperties":[{}]"#,
                mask("a", &whole, true, r#","o":{"k":50}"#)
            ),
        )],
    );
    let px = render(&c);
    // (32, 32) is inside both; the blue square is above (drawn last first: the first group in
    // the file is on top).
    let i = (32 * N + 32) * 4;
    let want = premul([0.0, 0.0, 1.0], 0.5);
    for ch in 0..4 {
        assert!(
            (px[i + ch] as f64 - want[ch]).abs() <= 1.0,
            "{:?}",
            &px[i..i + 4]
        );
    }
}

#[test]
fn expansion_of_an_inverted_mask_moves_the_hole_the_other_way() {
    // lottie-web's inverted mask is the outside of the path: the stroke of a positive
    // expansion eats 3 into the hole, the erosion of a negative one widens it by 3 (the
    // erosion has no notch: it starts from a 1 px stroke).
    let pts = rect_points(15.5, 12.25, 30.0, 25.0);
    let one = |x: &str| {
        comp(
            64,
            64,
            &[masked_solid(
                0.0,
                0.0,
                &[mask(
                    "a",
                    &pts,
                    true,
                    &format!(r#","inv":true,"x":{{"k":{x}}}"#),
                )],
            )],
        )
    };
    let cut = stroke_exact(&pts, 6.0);
    let inset = exact_polygon(&rect_points(18.5, 15.25, 24.0, 19.0), &Affine::IDENTITY);
    assert!(worst_masked(&one("3"), &[&inset, &cut], |i| 1.0 - inset.coverage[i]) <= 1);
    let outset = exact_polygon(&rect_points(12.5, 9.25, 36.0, 31.0), &Affine::IDENTITY);
    assert!(worst_masked(&one("-3.5"), &[&outset, &cut], |i| 1.0 - outset.coverage[i]) <= 1);
}

// --- Track mattes (planning.md M5.5, D20, D32) ----------------------------------------------

/// A shape layer filling the polygon `points` with `rgb`, with `ind` and extra keys.
fn polygon_layer(ind: u32, points: &[(f32, f32)], rgb: &str, extra: &str) -> String {
    let v: Vec<String> = points.iter().map(|(x, y)| format!("[{x},{y}]")).collect();
    let z = vec!["[0,0]"; points.len()].join(",");
    format!(
        r#"{{"ty":4,"ind":{ind},"ip":0,"op":10,"st":0,"ks":{{}}{extra},"shapes":[{{"ty":"sh","ks":{{"k":{{"c":true,"v":[{}],"i":[{z}],"o":[{z}]}}}}}},{{"ty":"fl","c":{{"k":[{rgb},1]}},"o":{{"k":100}},"r":1}}]}}"#,
        v.join(",")
    )
}

/// The red solid matted by `source` with matte mode `tt`.
fn matted(source: String, tt: u32) -> Composition {
    comp(
        64,
        64,
        &[
            source,
            format!(
                r##"{{"ty":1,"ind":2,"ip":0,"op":10,"st":0,"sc":"#ff0000","sw":64,"sh":64,"ks":{{}},"tt":{tt}}}"##
            ),
        ],
    )
}

#[test]
fn alpha_mattes_keep_the_layer_inside_or_outside_the_source() {
    // The source is moved by its own transform, and does not draw by itself (`td`).
    let src = |tt| {
        matted(
            polygon_layer(1, &TRI, "0,0,1", r#","td":1,"ks":{"p":{"k":[3,4]}}"#),
            tt,
        )
    };
    let e = exact_polygon(&TRI, &Affine::translate(3.0, 4.0));
    assert!(worst_masked(&src(1), &[&e], |i| e.coverage[i]) <= 1);
    assert!(worst_masked(&src(2), &[&e], |i| 1.0 - e.coverage[i]) <= 1);
}

#[test]
fn luma_mattes_keep_the_layer_by_the_sources_luminance() {
    // D20: the luminance of the premultiplied source (CSS weights on the stored values); a grey
    // of 0.6 (rgb 153) keeps 153/255 of the layer inside the triangle, and nothing outside.
    // Inverted luma keeps the rest: 102/255 inside, all outside.
    let src = |tt| matted(polygon_layer(1, &TRI, "0.6,0.6,0.6", r#","td":1"#), tt);
    let e = exact_polygon(&TRI, &Affine::IDENTITY);
    let g = 153.0 / 255.0;
    assert!(worst_masked(&src(3), &[&e], |i| g * e.coverage[i]) <= 1);
    assert!(worst_masked(&src(4), &[&e], |i| 1.0 - g * e.coverage[i]) <= 1);
}

#[test]
fn a_source_without_td_mattes_and_draws_by_itself() {
    // The spec's reading (D32). The green source draws over the red layer it mattes, so where
    // it covers fully only green shows; outside it nothing does.
    let c = matted(polygon_layer(1, &TRI, "0,1,0", ""), 1);
    let e = exact_polygon(&TRI, &Affine::IDENTITY);
    let px = render(&c);
    for (i, &cov) in e.coverage.iter().enumerate() {
        if cov == 1.0 {
            assert_eq!(&px[i * 4..i * 4 + 4], &[0, 255, 0, 255]);
        } else if cov == 0.0 {
            assert_eq!(&px[i * 4..i * 4 + 4], &[0, 0, 0, 0]);
        }
    }
}

#[test]
fn a_trimmed_fill_is_filled_closed() {
    // A square 47 on a side, 188 around, starting at its top-left corner and running
    // clockwise. A fill closes each trimmed piece straight back to its start, as SVG fills
    // open paths (M5.6).
    let square = r#"{"ty":"sh","ks":{"k":{"c":true,"v":[[8.5,8.25],[55.5,8.25],[55.5,55.25],[8.5,55.25]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]]}}}"#;
    let fill = r#"{"ty":"fl","c":{"k":[1,0,0,1]},"o":{"k":100},"r":1}"#;
    let cases: [(&str, &[(f32, f32)]); 2] = [
        // 0 to 62.5%: 117.5 along, so the top, the right side and half the bottom.
        (
            r#""s":{"k":0},"e":{"k":62.5},"o":{"k":0}"#,
            &[(8.5, 8.25), (55.5, 8.25), (55.5, 55.25), (32.0, 55.25)],
        ),
        // 0 to 50% turned by 270°: 75% to 125%, up the left side and along the top, joined
        // at the corner: a triangle.
        (
            r#""s":{"k":0},"e":{"k":50},"o":{"k":270}"#,
            &[(8.5, 55.25), (8.5, 8.25), (55.5, 8.25)],
        ),
    ];
    for (trim, polygon) in cases {
        let c = comp(
            64,
            64,
            &[shape_layer(
                &format!(r#"{square},{{"ty":"tm",{trim},"m":1}},{fill}"#),
                "",
            )],
        );
        let exact = exact_polygon(polygon, &Affine::IDENTITY);
        let src = premul([1.0, 0.0, 0.0], 1.0);
        let want: Vec<_> = exact
            .coverage
            .iter()
            .map(|&cov| over(src, cov, [0.0; 4]))
            .collect();
        let w = worst(&render(&c), &want, &exact);
        assert!(w <= 1, "{trim}: off by {w}");
    }
}

#[test]
fn repeated_copies_each_get_their_step_and_opacity() {
    // A square with its fill, repeated three times 18.5 right and 6.25 down per step, opacity
    // 100% to 50% (M5.7): copy g is the square moved g steps, at 100%, 75% and 50%. The
    // copies do not overlap, so each pixel is one copy's coverage.
    let shapes = r#"{"ty":"sh","ks":{"k":{"c":true,"v":[[4.5,4.25],[16.5,4.25],[16.5,16.25],[4.5,16.25]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]]}}},
        {"ty":"fl","c":{"k":[0,0,1,1]},"o":{"k":100},"r":1},
        {"ty":"rp","c":{"k":3},"o":{"k":0},"m":1,"tr":{"ty":"tr","p":{"k":[18.5,6.25]},"so":{"k":100},"eo":{"k":50}}}"#;
    let c = comp(64, 64, &[shape_layer(shapes, "")]);
    let got = render(&c);
    let mut want = vec![[0.0; 4]; N * N];
    let mut overlap = vec![false; N * N];
    for (g, opacity) in [(0.0, 1.0), (1.0, 0.75), (2.0, 0.5)] {
        let (dx, dy) = (18.5 * g, 6.25 * g);
        let square = [
            (4.5 + dx, 4.25 + dy),
            (16.5 + dx, 4.25 + dy),
            (16.5 + dx, 16.25 + dy),
            (4.5 + dx, 16.25 + dy),
        ];
        let exact = exact_polygon(&square, &Affine::IDENTITY);
        let src = premul([0.0, 0.0, 1.0], opacity);
        for i in 0..N * N {
            if exact.coverage[i] > 0.0 {
                want[i] = over(src, exact.coverage[i], want[i]);
            }
            overlap[i] |= exact.overlap[i];
        }
    }
    let all = Exact {
        width: N,
        height: N,
        coverage: vec![0.0; N * N],
        overlap,
    };
    let w = worst(&got, &want, &all);
    assert!(w <= 1, "off by {w}");
}
