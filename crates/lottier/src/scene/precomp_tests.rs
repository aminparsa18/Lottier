//! Precompositions and time (planning.md M5.3, D30): nested programs, the inner time, the clip,
//! opacity over the content, and the limits.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use lottier_format::{Composition, LoadOptions};
use lottier_geom::{Affine, Path, Point};

use super::display::{Command, DisplayList};
use super::program::Program;
use super::viewport::Viewport;
use super::{Scratch, build, inner_time};

/// A layer as JSON with its `ty`, `ind` and extra keys (each starting with a comma).
fn layer(ty: u32, ind: u32, extra: &str) -> String {
    let body = match ty {
        1 => r##","sc":"#ff0000","sw":10,"sh":10"##,
        _ => "",
    };
    format!(r#"{{"ty":{ty},"ind":{ind},"ip":0,"op":100,"st":0,"ks":{{}}{body}{extra}}}"#)
}

/// A precomposition layer drawing asset `id` with a `w` x `h` clip.
fn precomp(ind: u32, id: &str, w: f32, h: f32, extra: &str) -> String {
    layer(
        0,
        ind,
        &format!(r#","refId":"{id}","w":{w},"h":{h}{extra}"#),
    )
}

fn comp(layers: &[String], assets: &[(&str, &[String])]) -> Composition {
    let assets: Vec<String> = assets
        .iter()
        .map(|(id, ls)| format!(r#"{{"id":"{id}","layers":[{}]}}"#, ls.join(",")))
        .collect();
    let json = format!(
        r#"{{"v":"5.7.4","fr":30,"ip":0,"op":100,"w":100,"h":100,"layers":[{}],"assets":[{}]}}"#,
        layers.join(","),
        assets.join(",")
    );
    lottier_format::parse_json(json.as_bytes(), &LoadOptions::default()).unwrap()
}

fn list_at(c: &Composition, frame: f32, options: &LoadOptions) -> DisplayList {
    let program = Program::compile(c);
    let viewport = Viewport::fit(c.exact_width, c.exact_height, c.width, c.height).unwrap();
    let mut list = DisplayList::default();
    build(
        c,
        &program,
        options,
        frame,
        &viewport,
        &mut Scratch::default(),
        &mut list,
    );
    list
}

fn list(c: &Composition, frame: f32) -> DisplayList {
    list_at(c, frame, &LoadOptions::default())
}

/// `F` fill, `S` stroke, `[` `]` layer, `<` `>` clip.
fn shape_of(l: &DisplayList) -> String {
    l.commands
        .iter()
        .map(|c| match c {
            Command::Fill { .. } => 'F',
            Command::Stroke { .. } => 'S',
            Command::PushLayer { .. } => '[',
            Command::PopLayer => ']',
            Command::PushClip { .. } => '<',
            Command::PopClip => '>',
            Command::PushMatte => '{',
            Command::PopMatte { .. } => '}',
        })
        .collect()
}

/// Where each fill puts the origin of its path: the solid layers here draw from (0, 0), so this
/// is their matrix applied to the origin.
fn origins(l: &DisplayList) -> Vec<Point> {
    l.commands
        .iter()
        .filter_map(|c| match c {
            Command::Fill { transform, .. } => Some(transform.apply(Point::ZERO)),
            _ => None,
        })
        .collect()
}

fn near(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4
}

// --- Programs ---------------------------------------------------------------------------------

#[test]
fn an_asset_used_twice_is_compiled_once() {
    let c = comp(
        &[
            precomp(1, "a", 100.0, 100.0, ""),
            precomp(2, "a", 100.0, 100.0, ""),
        ],
        &[("a", &[layer(1, 1, "")])],
    );
    let p = Program::compile(&c);
    assert_eq!(p.comps.len(), 2);
    // Both layers draw it: two fills, each in its own clip.
    assert_eq!(shape_of(&list(&c, 0.0)), "<F><F>");
}

#[test]
fn content_goes_through_the_layer_matrix_and_inner_parents() {
    // The precomposition moves by (20, 10); inside, layer 2 (a solid) is a child of layer 1 (a
    // null at (5, 0)) and itself at (0, 3).
    let c = comp(
        &[precomp(
            1,
            "a",
            100.0,
            100.0,
            r#","ks":{"p":{"k":[20,10]}}"#,
        )],
        &[(
            "a",
            &[
                layer(1, 2, r#","parent":1,"ks":{"p":{"k":[0,3]}}"#),
                layer(3, 1, r#","ks":{"p":{"k":[5,0]}}"#),
            ],
        )],
    );
    let l = list(&c, 0.0);
    assert_eq!(origins(&l), [Point::new(25.0, 13.0)]);
    // The clip is the w x h rectangle under the layer's matrix.
    let Command::PushClip { path, transform } = l.commands[0] else {
        panic!("{:?}", l.commands);
    };
    let mut want = Path::new();
    want.move_to(Point::new(0.0, 0.0));
    want.line_to(Point::new(100.0, 0.0));
    want.line_to(Point::new(100.0, 100.0));
    want.line_to(Point::new(0.0, 100.0));
    want.close();
    assert_eq!(l.path(path), Some(&want));
    assert_eq!(transform, Affine::translate(20.0, 10.0));
}

#[test]
fn what_does_not_draw_a_precomposition() {
    let c = comp(
        &[
            precomp(1, "a", 100.0, 100.0, r#","hd":true"#),
            precomp(2, "missing", 100.0, 100.0, ""),
            precomp(3, "a", 0.0, 100.0, ""),
            precomp(4, "a", 100.0, -1.0, ""),
            precomp(5, "empty", 100.0, 100.0, ""),
        ],
        &[("a", &[layer(1, 1, "")]), ("empty", &[])],
    );
    assert_eq!(shape_of(&list(&c, 0.0)), "");
}

#[test]
fn opacity_and_blend_cover_the_content() {
    // One drawing inside: the opacity is folded into it, around the clip.
    let c = comp(
        &[precomp(1, "a", 100.0, 100.0, r#","ks":{"o":{"k":50}}"#)],
        &[("a", &[layer(1, 1, "")])],
    );
    let l = list(&c, 0.0);
    assert_eq!(shape_of(&l), "<F>");
    let Command::Fill { opacity, .. } = l.commands[1] else {
        panic!()
    };
    assert_eq!(opacity, 0.5);
    // Two drawings: a layer, so overlaps do not add up.
    let c = comp(
        &[precomp(1, "a", 100.0, 100.0, r#","ks":{"o":{"k":50}}"#)],
        &[("a", &[layer(1, 1, ""), layer(1, 2, "")])],
    );
    assert_eq!(shape_of(&list(&c, 0.0)), "[<FF>]");
    // A blend mode always makes a layer.
    let c = comp(
        &[precomp(1, "a", 100.0, 100.0, r#","bm":1"#)],
        &[("a", &[layer(1, 1, "")])],
    );
    assert_eq!(shape_of(&list(&c, 0.0)), "[<F>]");
}

// --- Time -------------------------------------------------------------------------------------

/// The inner time of the root's first layer at `frame`.
fn inner(c: &Composition, frame: f32) -> f32 {
    inner_time(c, c.layer_slice(c.root).first().unwrap(), frame)
}

#[test]
fn inner_time_by_hand() {
    let a = [("a", &[layer(1, 1, "")][..])];
    // Offset: (f − st).
    let c = comp(&[precomp(1, "a", 1.0, 1.0, r#","st":10"#)], &a);
    assert_eq!(inner(&c, 25.0), 15.0);
    // Stretch: (f − st) / sr, not the spec's f / sr − st (D30): (25 − 10) / 2 = 7.5, where the
    // spec would give 2.5.
    let c = comp(&[precomp(1, "a", 1.0, 1.0, r#","st":10,"sr":2"#)], &a);
    assert_eq!(inner(&c, 25.0), 7.5);
    // A negative stretch plays backwards: (25 − 60) / −0.5 = 70.
    let c = comp(&[precomp(1, "a", 1.0, 1.0, r#","st":60,"sr":-0.5"#)], &a);
    assert_eq!(inner(&c, 25.0), 70.0);
    // Time remapping: seconds times the frame rate (30), at the outer frame; it replaces the
    // offset and stretch. From 2 s at frame 0 to 0 s at frame 20: at 5, 1.5 s = frame 45.
    let tm = r#","st":7,"sr":3,"tm":{"a":1,"k":[{"t":0,"s":[2],"o":{"x":[0],"y":[0]},"i":{"x":[1],"y":[1]}},{"t":20,"s":[0]}]}"#;
    let c = comp(&[precomp(1, "a", 1.0, 1.0, tm)], &a);
    assert_eq!(inner(&c, 5.0), 45.0);
    assert_eq!(inner(&c, 0.0), 60.0);
    // A remapped time equal to the layer's `op` (here 60, as frame 0 maps to) is read as
    // `op` − 1 (lottie-web's `timeRemapped === this.data.op`).
    let c = comp(
        &[precomp(1, "a", 1.0, 1.0, &format!(r#"{tm},"op":60"#))],
        &a,
    );
    assert_eq!(inner(&c, 0.0), 59.0);
    assert_eq!(inner(&c, 5.0), 45.0);
}

#[test]
fn inner_layers_live_in_the_inner_time() {
    // The inner solid draws from inner frame 10 to 20 and moves from x = 0 to x = 40 over inner
    // frames 10 to 20. The precomposition starts at outer frame 30 (st) at half speed (sr 2).
    let inner_layer = layer(
        1,
        1,
        r#","ip":10,"op":20,"ks":{"p":{"a":1,"k":[{"t":10,"s":[0,0],"o":{"x":[0],"y":[0]},"i":{"x":[1],"y":[1]}},{"t":20,"s":[40,0]}]}}"#,
    );
    let c = comp(
        &[precomp(1, "a", 100.0, 100.0, r#","st":30,"sr":2"#)],
        &[("a", &[inner_layer])],
    );
    // Inner frame = (f − 30) / 2: 10 at f = 50, 20 at f = 70.
    assert!(origins(&list(&c, 49.0)).is_empty());
    assert_eq!(origins(&list(&c, 50.0)), [Point::new(0.0, 0.0)]);
    assert!(near(origins(&list(&c, 60.0))[0], Point::new(20.0, 0.0)));
    assert!(origins(&list(&c, 70.0)).is_empty());
    // The precomposition layer's own range is in the outer time (`ip`/`op` 0-100 here) and its
    // own transform is not stretched.
}

#[test]
fn nested_precompositions_compose_times_and_matrices() {
    // Root -> "outer" (st 10, at (10, 0)) -> "inner" (st 5, sr 0.5, at (0, 10)) -> a solid
    // moving with the innermost time: x = t.
    let moving = layer(
        1,
        1,
        r#","ks":{"p":{"a":1,"k":[{"t":0,"s":[0,0],"o":{"x":[0],"y":[0]},"i":{"x":[1],"y":[1]}},{"t":100,"s":[100,0]}]}}"#,
    );
    let c = comp(
        &[precomp(
            1,
            "outer",
            100.0,
            100.0,
            r#","st":10,"ks":{"p":{"k":[10,0]}}"#,
        )],
        &[
            (
                "outer",
                &[precomp(
                    1,
                    "inner",
                    100.0,
                    100.0,
                    r#","st":5,"sr":0.5,"ks":{"p":{"k":[0,10]}}"#,
                )],
            ),
            ("inner", &[moving]),
        ],
    );
    // At root frame 25: outer time 15, inner time (15 − 5) / 0.5 = 20, so x = 20; the matrices
    // add (10, 10).
    let l = list(&c, 25.0);
    assert_eq!(shape_of(&l), "<<F>>");
    assert!(
        near(origins(&l)[0], Point::new(30.0, 10.0)),
        "{:?}",
        origins(&l)
    );
}

#[test]
fn depth_past_the_limit_is_not_drawn() {
    let c = comp(
        &[precomp(1, "outer", 100.0, 100.0, "")],
        &[
            (
                "outer",
                &[precomp(1, "inner", 100.0, 100.0, ""), layer(1, 2, "")],
            ),
            ("inner", &[layer(1, 1, "")]),
        ],
    );
    // Last layer first: the solid, then the nested precomposition.
    assert_eq!(shape_of(&list(&c, 0.0)), "<F<F>>");
    // Rendering with a smaller limit than the file was loaded with stops at it.
    let mut options = LoadOptions::default();
    options.max_precomp_depth = 1;
    assert_eq!(shape_of(&list_at(&c, 0.0, &options)), "<F>");
}

#[test]
fn steady_state_reuses_the_stacks() {
    let c = comp(
        &[precomp(1, "a", 50.0, 50.0, ""), layer(1, 2, "")],
        &[
            ("a", &[precomp(1, "b", 50.0, 50.0, ""), layer(1, 2, "")]),
            ("b", &[layer(1, 1, "")]),
        ],
    );
    let program = Program::compile(&c);
    let viewport = Viewport::fit(100.0, 100.0, 100, 100).unwrap();
    let mut scratch = Scratch::default();
    let mut l = DisplayList::default();
    let options = LoadOptions::default();
    build(&c, &program, &options, 0.0, &viewport, &mut scratch, &mut l);
    let first = shape_of(&l);
    let (w, i) = (scratch.world.capacity(), scratch.instances.capacity());
    build(&c, &program, &options, 1.0, &viewport, &mut scratch, &mut l);
    assert_eq!(shape_of(&l), first);
    assert_eq!(
        (scratch.world.capacity(), scratch.instances.capacity()),
        (w, i)
    );
    // Emptied after each build: the stacks unwind.
    assert!(scratch.world.is_empty() && scratch.instances.is_empty());
}
