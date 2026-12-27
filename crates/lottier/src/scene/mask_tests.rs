//! Layer masks into the display list (planning.md M5.4, D31): which masks count, modes, where
//! the coverage starts, opacity, inversion, open paths, expansion, animated paths, the space
//! masks are in, and the layer they need.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use lottier_format::{Composition, LoadOptions};
use lottier_geom::{Affine, Path, PathEl, Point};

use super::display::{Command, DisplayList, LayerMask, Mask, MaskMode};
use super::program::Program;
use super::viewport::Viewport;
use super::{Scratch, build};

/// A closed or open path through `points`, with no tangents.
fn bezier(points: &[(f32, f32)], closed: bool) -> String {
    let v: Vec<String> = points.iter().map(|(x, y)| format!("[{x},{y}]")).collect();
    let z = alloc::vec!["[0,0]"; points.len()].join(",");
    format!(
        r#"{{"c":{closed},"v":[{}],"i":[{z}],"o":[{z}]}}"#,
        v.join(",")
    )
}

const SQUARE: [(f32, f32); 4] = [(10.0, 10.0), (30.0, 10.0), (30.0, 30.0), (10.0, 30.0)];

/// A mask of `mode` over [`SQUARE`], with extra keys (each starting with a comma).
fn mask(mode: &str, extra: &str) -> String {
    format!(
        r#"{{"mode":"{mode}","pt":{{"k":{}}},"o":{{"k":100}},"x":{{"k":0}}{extra}}}"#,
        bezier(&SQUARE, true)
    )
}

/// A solid layer filling the composition, with masks and extra keys.
fn solid(masks: &[String], extra: &str) -> String {
    format!(
        r##"{{"ty":1,"ip":0,"op":30,"st":0,"sc":"#ff0000","sw":100,"sh":100,"ks":{{}},"masksProperties":[{}]{extra}}}"##,
        masks.join(",")
    )
}

fn comp(layers: &[String], assets: &str) -> Composition {
    let json = format!(
        r#"{{"v":"5.7.4","fr":30,"ip":0,"op":30,"w":100,"h":100,"layers":[{}],"assets":[{assets}]}}"#,
        layers.join(",")
    );
    lottier_format::parse_json(json.as_bytes(), &LoadOptions::default()).unwrap()
}

fn list(c: &Composition, frame: f32) -> DisplayList {
    let program = Program::compile(c);
    let viewport = Viewport::fit(c.exact_width, c.exact_height, c.width, c.height).unwrap();
    let mut list = DisplayList::default();
    build(
        c,
        &program,
        &LoadOptions::default(),
        frame,
        &viewport,
        &mut Scratch::default(),
        &mut list,
    );
    list
}

/// `F` fill, `S` stroke, `[` layer, `m` masked layer, `]` end of layer, `<` `>` clip.
fn shape_of(l: &DisplayList) -> String {
    l.commands
        .iter()
        .map(|c| match c {
            Command::Fill { .. } => 'F',
            Command::Stroke { .. } => 'S',
            Command::PushLayer { mask: None, .. } => '[',
            Command::PushLayer { mask: Some(_), .. } => 'm',
            Command::PopLayer => ']',
            Command::PushClip { .. } => '<',
            Command::PopClip => '>',
            Command::PushMatte => '{',
            Command::PopMatte { .. } => '}',
        })
        .collect()
}

/// The mask of the first layer pushed, and its masks.
fn first_mask(l: &DisplayList) -> (LayerMask, &[Mask]) {
    let m = l
        .commands
        .iter()
        .find_map(|c| match c {
            Command::PushLayer { mask: Some(m), .. } => Some(*m),
            _ => None,
        })
        .expect("a masked layer");
    (m, l.layer_masks(m))
}

fn points_of(p: &Path) -> Vec<Point> {
    p.elements()
        .filter_map(|el| match el {
            PathEl::MoveTo(q) | PathEl::LineTo(q) => Some(q),
            PathEl::CubicTo(_, _, q) => Some(q),
            _ => None,
        })
        .collect()
}

#[test]
fn modes_map_and_none_does_not_count() {
    // `n` is skipped; lighten, darken and difference draw as add (lottie-web).
    let masks: Vec<String> = ["n", "a", "s", "i", "l", "d", "f"]
        .iter()
        .map(|m| mask(m, ""))
        .collect();
    let l = list(&comp(&[solid(&masks, "")], ""), 0.0);
    assert_eq!(shape_of(&l), "mF]");
    let (m, items) = first_mask(&l);
    use MaskMode::*;
    let modes: Vec<_> = items.iter().map(|k| k.mode).collect();
    assert_eq!(modes, [Add, Subtract, Intersect, Add, Add, Add]);
    assert!(!m.full, "the first counted mask adds: starts empty");

    // Only `n` masks: no mask at all, and the layer is not pushed.
    let l = list(&comp(&[solid(&[mask("n", "")], "")], ""), 0.0);
    assert_eq!(shape_of(&l), "F");
    assert!(l.masks.is_empty());
}

#[test]
fn coverage_starts_full_when_the_first_counted_mask_subtracts_or_intersects() {
    for (masks, full) in [
        (&["s", "a"][..], true),
        (&["i"][..], true),
        (&["n", "s"][..], true),
        (&["n", "a", "s"][..], false),
        (&["a", "i"][..], false),
    ] {
        let masks: Vec<String> = masks.iter().map(|m| mask(m, "")).collect();
        let l = list(&comp(&[solid(&masks, "")], ""), 0.0);
        assert_eq!(first_mask(&l).0.full, full, "{masks:?}");
    }
}

#[test]
fn opacity_inversion_and_expansion_are_carried() {
    let l = list(
        &comp(
            &[solid(
                &[
                    mask("a", r#","o":{"k":40},"inv":true,"x":{"k":-3}"#),
                    mask("s", r#","o":{"k":150},"x":{"k":2.5}"#),
                ],
                "",
            )],
            "",
        ),
        0.0,
    );
    let (_, items) = first_mask(&l);
    assert_eq!(items[0].opacity, 0.4);
    assert!(items[0].inverted);
    assert_eq!(items[0].expansion, -3.0);
    assert_eq!(items[1].opacity, 1.0, "clamped");
    assert!(!items[1].inverted);
    assert_eq!(items[1].expansion, 2.5);
}

#[test]
fn an_open_path_has_no_coverage_even_inverted() {
    // lottie-web writes an empty `d` for an open mask path; it still counts as a mask.
    let open = format!(
        r#"{{"mode":"i","inv":true,"pt":{{"k":{}}},"o":{{"k":100}},"x":{{"k":4}}}}"#,
        bezier(&SQUARE, false)
    );
    let l = list(&comp(&[solid(&[open], "")], ""), 0.0);
    let (m, items) = first_mask(&l);
    assert!(m.full);
    assert!(l.path(items[0].path).unwrap().is_empty());
    assert!(!items[0].inverted);
}

#[test]
fn masks_are_in_the_layers_space_under_its_matrix() {
    // Layer at (5, 7), scaled 200%, turned 90°: its matrix is the mask's transform, and the
    // path stays as written.
    let l = list(
        &comp(
            &[solid(
                &[mask("a", "")],
                r#","ks":{"p":{"k":[5,7]},"s":{"k":[200,200]},"r":{"k":90}}"#,
            )],
            "",
        ),
        0.0,
    );
    let (_, items) = first_mask(&l);
    let want = Affine::scale(2.0, 2.0)
        .then(Affine::rotate_degrees(90.0))
        .then(Affine::translate(5.0, 7.0));
    let t = items[0].transform;
    for (a, b) in [
        (t.a, want.a),
        (t.b, want.b),
        (t.c, want.c),
        (t.d, want.d),
        (t.e, want.e),
        (t.f, want.f),
    ] {
        assert!((a - b).abs() < 1e-5, "{t:?} vs {want:?}");
    }
    let pts = points_of(l.path(items[0].path).unwrap());
    let want: Vec<Point> = SQUARE.iter().map(|&(x, y)| Point::new(x, y)).collect();
    assert_eq!(&pts[..4], &want[..]);
}

#[test]
fn an_animated_mask_path_is_sampled_at_the_frame() {
    // Linear from the square to one moved by (20, 10) over 10 frames: at frame 2.5, a quarter.
    let moved: Vec<(f32, f32)> = SQUARE.iter().map(|&(x, y)| (x + 20.0, y + 10.0)).collect();
    let lin = r#""o":{"x":[0],"y":[0]},"i":{"x":[1],"y":[1]}"#;
    let m = format!(
        r#"{{"mode":"a","pt":{{"a":1,"k":[{{"t":0,"s":[{}],{lin}}},{{"t":10,"s":[{}]}}]}},"o":{{"k":100}},"x":{{"k":0}}}}"#,
        bezier(&SQUARE, true),
        bezier(&moved, true)
    );
    let l = list(&comp(&[solid(&[m], "")], ""), 2.5);
    let (_, items) = first_mask(&l);
    let pts = points_of(l.path(items[0].path).unwrap());
    assert_eq!(pts[0], Point::new(15.0, 12.5));
    assert_eq!(pts[2], Point::new(35.0, 32.5));
}

#[test]
fn a_masked_layer_is_always_a_layer_with_its_opacity() {
    // One drawing at full opacity still needs a layer for its mask; the layer's opacity goes
    // on that layer instead of into the drawing.
    let l = list(
        &comp(&[solid(&[mask("a", "")], r#","ks":{"o":{"k":50}}"#)], ""),
        0.0,
    );
    assert_eq!(shape_of(&l), "mF]");
    match l.commands[0] {
        Command::PushLayer { opacity, .. } => assert_eq!(opacity, 0.5),
        _ => unreachable!(),
    }
    match l.commands[1] {
        Command::Fill { opacity, .. } => assert_eq!(opacity, 1.0),
        _ => unreachable!(),
    }
}

#[test]
fn a_layer_that_draws_nothing_adds_no_masks() {
    let l = list(&comp(&[solid(&[mask("a", "")], r#","sw":0"#)], ""), 0.0);
    assert_eq!(shape_of(&l), "");
    assert!(l.masks.is_empty());
    assert!(l.paths.is_empty());
}

#[test]
fn a_masked_precomposition_masks_its_clipped_content() {
    // The mask goes around the clip, in the precomposition layer's space; a masked layer inside
    // has its own mask in the inner space.
    let inner = solid(&[mask("s", "")], r#","ks":{"p":{"k":[3,4]}}"#);
    let outer = format!(
        r#"{{"ty":0,"refId":"a","w":50,"h":40,"ip":0,"op":30,"st":0,"ks":{{"p":{{"k":[10,20]}}}},"masksProperties":[{}]}}"#,
        mask("i", "")
    );
    let l = list(
        &comp(&[outer], &format!(r#"{{"id":"a","layers":[{inner}]}}"#)),
        0.0,
    );
    assert_eq!(shape_of(&l), "m<mF]>]");
    let outer_masks: Vec<_> = l
        .commands
        .iter()
        .filter_map(|c| match c {
            Command::PushLayer { mask: Some(m), .. } => Some(l.layer_masks(*m)[0]),
            _ => None,
        })
        .collect();
    assert_eq!(outer_masks[0].mode, MaskMode::Intersect);
    assert_eq!(outer_masks[0].transform, Affine::translate(10.0, 20.0));
    assert_eq!(outer_masks[1].mode, MaskMode::Subtract);
    assert_eq!(outer_masks[1].transform, Affine::translate(13.0, 24.0));
}
