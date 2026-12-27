//! Track mattes into the display list (planning.md M5.5, D20, D32): which layer is the source,
//! what draws by itself, the source's own transform, range, opacity, masks and matte, the
//! matted group, and precompositions on either side.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use lottier_format::model::{BlendMode, MatteMode};
use lottier_format::{Composition, LoadOptions};
use lottier_geom::Affine;

use super::display::{Command, DisplayList};
use super::program::Program;
use super::viewport::Viewport;
use super::{Scratch, build};

/// A solid layer with `ind` and extra keys (each starting with a comma).
fn solid(ind: u32, color: &str, extra: &str) -> String {
    format!(
        r##"{{"ty":1,"ind":{ind},"ip":0,"op":30,"st":0,"sc":"{color}","sw":40,"sh":40,"ks":{{}}{extra}}}"##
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

/// `F` fill, `[` `]` layer (`m` with masks), `{` `}` matte, `<` `>` clip.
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

/// The fills' colours (red channel) and transforms' translations, in order.
fn fills(l: &DisplayList) -> Vec<(f32, f32, f32)> {
    l.commands
        .iter()
        .filter_map(|c| match c {
            Command::Fill {
                paint: super::display::Paint::Solid(col),
                transform,
                ..
            } => Some((col.r, transform.e, transform.f)),
            _ => None,
        })
        .collect()
}

fn mattes(l: &DisplayList) -> Vec<MatteMode> {
    l.commands
        .iter()
        .filter_map(|c| match c {
            Command::PopMatte { mode } => Some(*mode),
            _ => None,
        })
        .collect()
}

const RED: &str = "#ff0000";
const GREY: &str = "#808080";

#[test]
fn the_layer_above_is_the_source_and_td_does_not_draw_by_itself() {
    // The source (grey, `td`) is above the matted layer (red); it draws only as the matte, in
    // its own place.
    let c = comp(
        &[
            solid(1, GREY, r#","td":1,"ks":{"p":{"k":[10,20]}}"#),
            solid(2, RED, r#","tt":1"#),
        ],
        "",
    );
    let l = list(&c, 0.0);
    assert_eq!(shape_of(&l), "[F{F}]");
    assert_eq!(fills(&l), [(1.0, 0.0, 0.0), (128.0 / 255.0, 10.0, 20.0)]);
    assert_eq!(mattes(&l), [MatteMode::Alpha]);
}

#[test]
fn every_mode_is_passed_on() {
    for (tt, mode) in [
        (1, MatteMode::Alpha),
        (2, MatteMode::AlphaInverted),
        (3, MatteMode::Luma),
        (4, MatteMode::LumaInverted),
    ] {
        let c = comp(
            &[
                solid(1, GREY, r#","td":1"#),
                solid(2, RED, &format!(r#","tt":{tt}"#)),
            ],
            "",
        );
        assert_eq!(mattes(&list(&c, 0.0)), [mode]);
    }
}

#[test]
fn tp_names_the_source_by_index() {
    // `tp` 7 picks the third layer, not the one just above.
    let c = comp(
        &[
            solid(3, "#0000ff", ""),
            solid(5, RED, r#","tt":1,"tp":7"#),
            solid(7, GREY, r#","td":1,"ks":{"p":{"k":[1,2]}}"#),
        ],
        "",
    );
    let l = list(&c, 0.0);
    assert_eq!(shape_of(&l), "[F{F}]F");
    assert_eq!(fills(&l)[1], (128.0 / 255.0, 1.0, 2.0));
}

#[test]
fn a_source_without_td_draws_by_itself_too() {
    // The spec's reading (D32): the named layer is the matte whether or not it has `td`.
    let c = comp(&[solid(1, GREY, ""), solid(2, RED, r#","tt":1"#)], "");
    assert_eq!(shape_of(&list(&c, 0.0)), "[F{F}]F");
}

#[test]
fn a_hidden_source_still_mattes() {
    // The spec: hidden layers contribute to track mattes (D32).
    let c = comp(
        &[solid(1, GREY, r#","hd":true"#), solid(2, RED, r#","tt":1"#)],
        "",
    );
    assert_eq!(shape_of(&list(&c, 0.0)), "[F{F}]");
}

#[test]
fn a_source_out_of_range_or_transparent_is_an_empty_matte() {
    // Alpha and luma mattes then hide the layer; an inverted one keeps it whole (the group
    // only carries the blend mode).
    for source in [
        solid(1, GREY, r#","td":1,"ip":10"#),
        solid(1, GREY, r#","td":1,"ks":{"o":{"k":0}}"#),
    ] {
        for (tt, want) in [(1, ""), (3, ""), (2, "[F]"), (4, "[F]")] {
            let c = comp(
                &[source.clone(), solid(2, RED, &format!(r#","tt":{tt}"#))],
                "",
            );
            assert_eq!(shape_of(&list(&c, 0.0)), want, "{source} tt {tt}");
        }
    }
}

#[test]
fn a_matted_layer_that_draws_nothing_draws_no_matte() {
    let c = comp(
        &[
            solid(1, GREY, r#","td":1"#),
            solid(2, RED, r#","tt":1,"sw":0"#),
        ],
        "",
    );
    assert!(list(&c, 0.0).commands.is_empty());
}

#[test]
fn opacity_masks_and_blend_mode_go_where_lottie_web_puts_them() {
    // The matted layer's opacity and masks stay on its own group, inside the matte; its blend
    // mode goes on the matted group. The source keeps its opacity and masks.
    let mask = r#","masksProperties":[{"mode":"a","pt":{"k":{"c":true,"v":[[0,0],[9,0],[9,9]],"i":[[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0]]}},"o":{"k":100},"x":{"k":0}}]"#;
    let c = comp(
        &[
            solid(
                1,
                GREY,
                &format!(r#","td":1,"ks":{{"o":{{"k":40}}}}{mask}"#),
            ),
            solid(
                2,
                RED,
                &format!(r#","tt":1,"bm":1,"ks":{{"o":{{"k":50}}}}{mask}"#),
            ),
        ],
        "",
    );
    let l = list(&c, 0.0);
    assert_eq!(shape_of(&l), "[mF]{mF]}]");
    let opacities: Vec<(f32, BlendMode)> = l
        .commands
        .iter()
        .filter_map(|c| match c {
            Command::PushLayer { opacity, blend, .. } => Some((*opacity, *blend)),
            _ => None,
        })
        .collect();
    assert_eq!(
        opacities,
        [
            (1.0, BlendMode::Multiply),
            (0.5, BlendMode::Normal),
            (0.4, BlendMode::Normal)
        ]
    );
}

#[test]
fn a_source_with_a_matte_of_its_own_draws_it_and_cycles_end() {
    // Layer 2 mattes layer 3 and is matted by layer 1.
    let c = comp(
        &[
            solid(1, GREY, r#","td":1"#),
            solid(2, "#00ff00", r#","td":1,"tt":2"#),
            solid(3, RED, r#","tt":1"#),
        ],
        "",
    );
    let l = list(&c, 0.0);
    assert_eq!(shape_of(&l), "[F{[F{F}]}]");
    assert_eq!(mattes(&l), [MatteMode::AlphaInverted, MatteMode::Alpha]);

    // Two layers matting each other: drawing stops after `MAX_MATTE_DEPTH` mattes.
    let c = comp(
        &[
            solid(1, GREY, r#","tt":1,"tp":2"#),
            solid(2, RED, r#","tt":1,"tp":1"#),
        ],
        "",
    );
    let l = list(&c, 0.0);
    let depth = 1 + super::MAX_MATTE_DEPTH;
    assert_eq!(mattes(&l).len(), 2 * super::MAX_MATTE_DEPTH);
    assert_eq!(fills(&l).len(), 2 * depth);
}

#[test]
fn precompositions_matte_and_are_matted() {
    // A precomposition as the source, under its own matrix and clip; inside an asset, a
    // matte pairs layers of that asset.
    let inner = [solid(1, GREY, r#","td":1"#), solid(2, RED, r#","tt":1"#)].join(",");
    let c = comp(
        &[
            r#"{"ty":0,"ind":1,"refId":"a","w":50,"h":50,"ip":0,"op":30,"st":0,"td":1,"ks":{"p":{"k":[5,6]}}}"#
                .into(),
            solid(2, RED, r#","tt":1"#),
        ],
        &format!(r#"{{"id":"a","layers":[{inner}]}}"#),
    );
    let l = list(&c, 0.0);
    assert_eq!(shape_of(&l), "[F{<[F{F}]>}]");
    let clip = l
        .commands
        .iter()
        .find_map(|c| match c {
            Command::PushClip { transform, .. } => Some(*transform),
            _ => None,
        })
        .unwrap();
    assert_eq!(clip, Affine::translate(5.0, 6.0));
}
