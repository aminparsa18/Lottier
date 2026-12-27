//! Display lists of small shape trees: paint scope, order, transforms, opacity, hidden items,
//! colours, gradients, dashes and limits (planning.md M4 S2, D24).

use alloc::format;
use alloc::string::String;

use lottier_format::model::{BlendMode, FillRule};
use lottier_format::{Composition, LoadOptions};
use lottier_geom::{self as geom, Affine, Path, Point, Rect};

use super::display::{Command, DisplayList, Paint};
use super::program::Program;
use super::viewport::Viewport;
use super::{Scratch, build};

// --- JSON helpers -----------------------------------------------------------------------------

fn rect(x: f32, y: f32, w: f32, h: f32) -> String {
    format!(r#"{{"ty":"rc","p":{{"k":[{x},{y}]}},"s":{{"k":[{w},{h}]}},"r":{{"k":0}}}}"#)
}

fn ellipse(x: f32, y: f32, w: f32, h: f32) -> String {
    format!(r#"{{"ty":"el","p":{{"k":[{x},{y}]}},"s":{{"k":[{w},{h}]}}}}"#)
}

fn fill(rgb: [f32; 3], opacity: f32) -> String {
    let [r, g, b] = rgb;
    format!(r#"{{"ty":"fl","c":{{"k":[{r},{g},{b},1]}},"o":{{"k":{opacity}}},"r":1}}"#)
}

fn stroke(width: f32, extra: &str) -> String {
    format!(
        r#"{{"ty":"st","c":{{"k":[0,0,1,1]}},"o":{{"k":100}},"w":{{"k":{width}}},"lc":1,"lj":1,"ml":4{extra}}}"#
    )
}

fn tr(extra: &str) -> String {
    format!(r#"{{"ty":"tr"{extra}}}"#)
}

fn group(items: &[String]) -> String {
    format!(r#"{{"ty":"gr","it":[{}]}}"#, items.join(","))
}

fn hidden(item: &str) -> String {
    // Insert `"hd":true` after the opening brace.
    format!(r#"{{"hd":true,{}"#, item.get(1..).unwrap())
}

fn shape_layer(shapes: &[String], extra: &str) -> String {
    format!(
        r#"{{"ty":4,"ip":0,"op":10,"st":0,"ks":{{}},"shapes":[{}]{extra}}}"#,
        shapes.join(",")
    )
}

fn comp(layers: &[String]) -> Composition {
    let json = format!(
        r#"{{"v":"5.7.4","fr":30,"ip":0,"op":10,"w":100,"h":100,"layers":[{}]}}"#,
        layers.join(",")
    );
    lottier_format::parse_json(json.as_bytes(), &LoadOptions::default()).unwrap()
}

fn list_with(c: &Composition, options: &LoadOptions) -> DisplayList {
    let program = Program::compile(c);
    let viewport = Viewport::fit(c.exact_width, c.exact_height, c.width, c.height).unwrap();
    let mut list = DisplayList::default();
    build(
        c,
        &program,
        options,
        0.0,
        &viewport,
        &mut Scratch::default(),
        &mut list,
    );
    list
}

fn list(c: &Composition) -> DisplayList {
    list_with(c, &LoadOptions::default())
}

/// The layer's shapes only.
fn shapes(items: &[String]) -> DisplayList {
    list(&comp(&[shape_layer(items, "")]))
}

// --- Expected paths ---------------------------------------------------------------------------

/// A rectangle as lottie-web builds it with no `d` (counter-clockwise, D15).
fn rect_path(x: f32, y: f32, w: f32, h: f32) -> Path {
    let mut p = Path::new();
    p.push_rect(
        Point::new(x, y),
        Point::new(w, h),
        0.0,
        geom::Direction::CounterClockwise,
    );
    p
}

fn ellipse_path(x: f32, y: f32, w: f32, h: f32) -> Path {
    let mut p = Path::new();
    p.push_ellipse(
        Point::new(x, y),
        Point::new(w, h),
        geom::Direction::Clockwise,
    );
    p
}

fn joined(parts: &[(Path, Affine)]) -> Path {
    let mut p = Path::new();
    for (part, m) in parts {
        p.extend_transformed(part, m);
    }
    p
}

// --- Reading the list -------------------------------------------------------------------------

fn path_of<'a>(l: &'a DisplayList, c: &Command) -> &'a Path {
    match c {
        Command::Fill { path, .. } | Command::Stroke { path, .. } => l.path(*path).unwrap(),
        _ => panic!("not a draw: {c:?}"),
    }
}

fn opacity_of(c: &Command) -> f32 {
    match c {
        Command::Fill { opacity, .. } | Command::Stroke { opacity, .. } => *opacity,
        _ => panic!("not a draw: {c:?}"),
    }
}

fn transform_of(c: &Command) -> Affine {
    match c {
        Command::Fill { transform, .. } | Command::Stroke { transform, .. } => *transform,
        _ => panic!("not a draw: {c:?}"),
    }
}

fn solid_of(c: &Command) -> [f32; 3] {
    match c {
        Command::Fill {
            paint: Paint::Solid(col),
            ..
        }
        | Command::Stroke {
            paint: Paint::Solid(col),
            ..
        } => [col.r, col.g, col.b],
        _ => panic!("not a solid draw: {c:?}"),
    }
}

/// A short form of the command sequence: `F` fill, `S` stroke, `[` push, `]` pop, `<` clip,
/// `>` end of clip.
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

const RED: [f32; 3] = [1.0, 0.0, 0.0];
const GREEN: [f32; 3] = [0.0, 1.0, 0.0];

// --- Paint scope and order --------------------------------------------------------------------

#[test]
fn a_paint_covers_the_shapes_before_it_and_draws_under_earlier_paints() {
    // [A, red, B, green]: red covers A; green covers A and B. Items draw last first, so green
    // is at the bottom and red on top of it.
    let l = shapes(&[
        rect(10.0, 10.0, 4.0, 4.0),
        fill(RED, 100.0),
        ellipse(50.0, 50.0, 10.0, 20.0),
        fill(GREEN, 100.0),
    ]);
    assert_eq!(shape_of(&l), "FF");
    let (green, red) = (&l.commands[0], &l.commands[1]);
    assert_eq!(solid_of(green), GREEN);
    assert_eq!(solid_of(red), RED);
    let a = rect_path(10.0, 10.0, 4.0, 4.0);
    let b = ellipse_path(50.0, 50.0, 10.0, 20.0);
    // One path for all the shapes a paint covers.
    assert_eq!(
        *path_of(&l, green),
        joined(&[(a.clone(), Affine::IDENTITY), (b, Affine::IDENTITY)])
    );
    assert_eq!(*path_of(&l, red), a);
}

#[test]
fn paints_reach_into_nested_groups_but_not_sideways() {
    let inner = group(&[
        rect(0.0, 0.0, 2.0, 2.0),
        fill(RED, 100.0),
        tr(r#","p":{"k":[10,0]}"#),
    ]);
    // [inner group, green, sibling group with a rect after the fill]
    let l = shapes(&[
        inner,
        fill(GREEN, 100.0),
        group(&[rect(90.0, 90.0, 2.0, 2.0)]),
    ]);
    // Draw order: the sibling group (nothing paints it), green, then the inner group's red.
    assert_eq!(shape_of(&l), "FF");
    let (green, red) = (&l.commands[0], &l.commands[1]);
    assert_eq!(solid_of(green), GREEN);
    // Green lives in the layer's space: the inner rect is moved by the group's transform.
    assert_eq!(
        *path_of(&l, green),
        joined(&[(rect_path(0.0, 0.0, 2.0, 2.0), Affine::translate(10.0, 0.0))])
    );
    assert_eq!(transform_of(green), Affine::IDENTITY);
    // Red lives in the inner group's space: its path is untouched, its transform moved.
    assert_eq!(*path_of(&l, red), rect_path(0.0, 0.0, 2.0, 2.0));
    assert_eq!(transform_of(red), Affine::translate(10.0, 0.0));
}

#[test]
fn a_paint_with_nothing_before_it_draws_nothing() {
    let l = shapes(&[fill(RED, 100.0), rect(0.0, 0.0, 5.0, 5.0)]);
    assert_eq!(shape_of(&l), "");
}

#[test]
fn strokes_are_outlined_in_the_paints_space() {
    // A stroke inside a scaled group: the path is not scaled; the transform is.
    let scaled = tr(r#","s":{"k":[200,100]}"#);
    let l = shapes(&[group(&[
        rect(0.0, 0.0, 4.0, 4.0),
        stroke(1.0, ""),
        scaled.clone(),
    ])]);
    assert_eq!(shape_of(&l), "S");
    assert_eq!(*path_of(&l, &l.commands[0]), rect_path(0.0, 0.0, 4.0, 4.0));
    assert_eq!(transform_of(&l.commands[0]), Affine::scale(2.0, 1.0));
    match l.commands[0] {
        Command::Stroke { style, .. } => {
            assert_eq!(style.width, 1.0);
            assert_eq!(style.cap, geom::LineCap::Butt);
            assert_eq!(style.join, geom::LineJoin::Miter);
            assert_eq!(style.miter_limit, 4.0);
        }
        _ => unreachable!(),
    }
    // The same stroke outside the group: the path is scaled, the stroke is not.
    let l = shapes(&[group(&[rect(0.0, 0.0, 4.0, 4.0), scaled]), stroke(1.0, "")]);
    assert_eq!(
        *path_of(&l, &l.commands[0]),
        joined(&[(rect_path(0.0, 0.0, 4.0, 4.0), Affine::scale(2.0, 1.0))])
    );
    assert_eq!(transform_of(&l.commands[0]), Affine::IDENTITY);
}

// --- Opacity and layers -----------------------------------------------------------------------

#[test]
fn group_opacity_folds_into_one_drawing_and_makes_a_layer_over_two() {
    let half = tr(r#","o":{"k":50}"#);
    let l = shapes(&[group(&[
        rect(0.0, 0.0, 4.0, 4.0),
        fill(RED, 80.0),
        half.clone(),
    ])]);
    assert_eq!(shape_of(&l), "F");
    assert!((opacity_of(&l.commands[0]) - 0.4).abs() < 1e-6);

    let l = shapes(&[group(&[
        rect(0.0, 0.0, 4.0, 4.0),
        stroke(2.0, ""),
        fill(RED, 100.0),
        half.clone(),
    ])]);
    assert_eq!(shape_of(&l), "[FS]");
    assert_eq!(
        l.commands[0],
        Command::PushLayer {
            opacity: 0.5,
            blend: BlendMode::Normal,
            mask: None,
        }
    );
    assert_eq!(opacity_of(&l.commands[1]), 1.0);

    // Nested: the inner group's two drawings make a layer; the outer group's opacity has only
    // that layer inside, which is still more than one drawing, so it is a layer too.
    let l = shapes(&[group(&[
        group(&[
            rect(0.0, 0.0, 4.0, 4.0),
            stroke(2.0, ""),
            fill(RED, 100.0),
            half.clone(),
        ]),
        half.clone(),
    ])]);
    assert_eq!(shape_of(&l), "[[FS]]");

    // A paint outside the group covering a shape inside it does not get the group's opacity.
    let l = shapes(&[group(&[rect(0.0, 0.0, 4.0, 4.0), half]), fill(RED, 100.0)]);
    assert_eq!(shape_of(&l), "F");
    assert_eq!(opacity_of(&l.commands[0]), 1.0);
}

#[test]
fn transparent_groups_and_paints_draw_nothing() {
    let l = shapes(&[group(&[
        rect(0.0, 0.0, 4.0, 4.0),
        fill(RED, 100.0),
        tr(r#","o":{"k":0}"#),
    ])]);
    assert_eq!(shape_of(&l), "");
    let l = shapes(&[rect(0.0, 0.0, 4.0, 4.0), fill(RED, 0.0)]);
    assert_eq!(shape_of(&l), "");
}

#[test]
fn layer_opacity_and_blend_modes() {
    let two = [rect(0.0, 0.0, 4.0, 4.0), stroke(1.0, ""), fill(RED, 100.0)];
    let one = [rect(0.0, 0.0, 4.0, 4.0), fill(RED, 100.0)];
    let half = r#","ks":{"o":{"k":50}}"#;
    assert_eq!(shape_of(&list(&comp(&[shape_layer(&two, half)]))), "[FS]");
    let l = list(&comp(&[shape_layer(&one, half)]));
    assert_eq!(shape_of(&l), "F");
    assert_eq!(opacity_of(&l.commands[0]), 0.5);
    // A blend mode needs the layer even over one drawing.
    let l = list(&comp(&[shape_layer(&one, r#","bm":1"#)]));
    assert_eq!(shape_of(&l), "[F]");
    assert_eq!(
        l.commands[0],
        Command::PushLayer {
            opacity: 1.0,
            blend: BlendMode::Multiply,
            mask: None,
        }
    );
    // A layer that draws nothing pushes nothing.
    assert_eq!(
        shape_of(&list(&comp(&[shape_layer(&[], r#","bm":1"#)]))),
        ""
    );
}

#[test]
fn layers_draw_bottom_first_with_their_matrix() {
    let c = comp(&[
        shape_layer(
            &[rect(0.0, 0.0, 4.0, 4.0), fill(RED, 100.0)],
            r#","ks":{"p":{"k":[5,0]}}"#,
        ),
        shape_layer(&[rect(0.0, 0.0, 4.0, 4.0), fill(GREEN, 100.0)], ""),
    ]);
    let l = list(&c);
    assert_eq!(solid_of(&l.commands[0]), GREEN);
    assert_eq!(solid_of(&l.commands[1]), RED);
    assert_eq!(transform_of(&l.commands[1]), Affine::translate(5.0, 0.0));
}

// --- Hidden items -----------------------------------------------------------------------------

#[test]
fn hidden_items_are_skipped() {
    // A hidden paint paints nothing; a hidden shape is not in any path.
    let l = shapes(&[
        rect(0.0, 0.0, 4.0, 4.0),
        hidden(&rect(50.0, 50.0, 4.0, 4.0)),
        hidden(&fill(GREEN, 100.0)),
        fill(RED, 100.0),
    ]);
    assert_eq!(shape_of(&l), "F");
    assert_eq!(*path_of(&l, &l.commands[0]), rect_path(0.0, 0.0, 4.0, 4.0));
    // A hidden group draws nothing and gives nothing to paints outside it (the spec; lottie-web
    // would draw it, D24).
    let l = shapes(&[
        hidden(&group(&[rect(0.0, 0.0, 4.0, 4.0), fill(GREEN, 100.0)])),
        fill(RED, 100.0),
    ]);
    assert_eq!(shape_of(&l), "");
}

// --- Paints -----------------------------------------------------------------------------------

#[test]
fn colours_are_rounded_down_to_8_bits() {
    let l = shapes(&[rect(0.0, 0.0, 4.0, 4.0), fill([0.5, 0.999, 0.2], 100.0)]);
    // 0.5·255 = 127.5 → 127; 0.999·255 = 254.7 → 254; 0.2·255 = 51.000004 in f32 → 51.
    assert_eq!(
        solid_of(&l.commands[0]),
        [127.0 / 255.0, 254.0 / 255.0, 51.0 / 255.0]
    );
}

#[test]
fn even_odd_and_opacity_carry_over() {
    let l = shapes(&[
        rect(0.0, 0.0, 4.0, 4.0),
        r#"{"ty":"fl","c":{"k":[1,0,0,1]},"o":{"k":30},"r":2}"#.into(),
    ]);
    match l.commands[0] {
        Command::Fill { rule, opacity, .. } => {
            assert_eq!(rule, FillRule::EvenOdd);
            assert!((opacity - 0.3).abs() < 1e-6);
        }
        _ => panic!(),
    }
}

#[test]
fn gradients_keep_their_points_and_stops() {
    let stops = r#""g":{"p":2,"k":{"k":[0,1,0,0,1,0,0,1,0,1,1,0.5]}}"#;
    let linear = format!(
        r#"{{"ty":"gf","o":{{"k":100}},"r":1,"t":1,"s":{{"k":[0,0]}},"e":{{"k":[10,0]}},{stops}}}"#
    );
    let radial = format!(
        r#"{{"ty":"gs","o":{{"k":100}},"w":{{"k":2}},"lc":2,"lj":2,"t":2,"s":{{"k":[5,5]}},"e":{{"k":[9,5]}},"h":{{"k":30}},"a":{{"k":45}},{stops}}}"#
    );
    let l = shapes(&[rect(0.0, 0.0, 4.0, 4.0), linear, radial]);
    assert_eq!(shape_of(&l), "SF");
    match l.commands[1] {
        Command::Fill {
            paint: Paint::Linear { start, end, stops },
            ..
        } => {
            assert_eq!((start, end), (Point::new(0.0, 0.0), Point::new(10.0, 0.0)));
            assert_eq!(
                l.stop_numbers(stops.colors),
                [0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]
            );
            assert_eq!(l.stop_numbers(stops.opacities), [0.0, 1.0, 1.0, 0.5]);
        }
        c => panic!("{c:?}"),
    }
    match l.commands[0] {
        Command::Stroke {
            paint:
                Paint::Radial {
                    start,
                    end,
                    highlight_length,
                    highlight_angle,
                    ..
                },
            ..
        } => {
            assert_eq!((start, end), (Point::new(5.0, 5.0), Point::new(9.0, 5.0)));
            assert_eq!((highlight_length, highlight_angle), (30.0, 45.0));
        }
        c => panic!("{c:?}"),
    }
}

#[test]
fn strokes_without_width_draw_nothing() {
    for w in ["0", "-1"] {
        let l = shapes(&[rect(0.0, 0.0, 4.0, 4.0), stroke(w.parse().unwrap(), "")]);
        assert_eq!(shape_of(&l), "", "width {w}");
    }
}

// --- Shapes -----------------------------------------------------------------------------------

#[test]
fn shapes_use_lottie_web_directions() {
    // Rectangles: reversed unless d is 1 or 2; ellipses and stars: reversed only for 3 (D15).
    let rect_d =
        |d: &str| format!(r#"{{"ty":"rc","p":{{"k":[0,0]}},"s":{{"k":[4,6]}},"r":{{"k":1}}{d}}}"#);
    for (d, dir) in [
        ("", geom::Direction::CounterClockwise),
        (r#","d":1"#, geom::Direction::Clockwise),
        (r#","d":2"#, geom::Direction::Clockwise),
        (r#","d":3"#, geom::Direction::CounterClockwise),
    ] {
        let l = shapes(&[rect_d(d), fill(RED, 100.0)]);
        let mut want = Path::new();
        want.push_rect(Point::new(0.0, 0.0), Point::new(4.0, 6.0), 1.0, dir);
        assert_eq!(*path_of(&l, &l.commands[0]), want, "d {d:?}");
    }
    let star = r#"{"ty":"sr","sy":1,"d":3,"p":{"k":[1,2]},"or":{"k":10},"os":{"k":20},"ir":{"k":4},"is":{"k":5},"r":{"k":15},"pt":{"k":5.7}}"#;
    let l = shapes(&[star.into(), fill(RED, 100.0)]);
    let mut want = Path::new();
    want.push_polystar(&geom::Polystar {
        kind: geom::PolystarKind::Star,
        center: Point::new(1.0, 2.0),
        points: 5,
        outer_radius: 10.0,
        outer_roundness: 20.0,
        inner_radius: 4.0,
        inner_roundness: 5.0,
        rotation: 15.0,
        direction: geom::Direction::CounterClockwise,
    });
    assert_eq!(*path_of(&l, &l.commands[0]), want);
}

#[test]
fn bezier_paths_ignore_direction() {
    let sh = r#"{"ty":"sh","d":3,"ks":{"k":{"c":true,"v":[[0,0],[10,0],[10,10]],"i":[[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0]]}}}"#;
    let l = shapes(&[sh.into(), fill(RED, 100.0)]);
    let mut want = Path::new();
    want.move_to(Point::new(0.0, 0.0));
    want.line_to(Point::new(10.0, 0.0));
    want.line_to(Point::new(10.0, 10.0));
    want.close();
    assert_eq!(*path_of(&l, &l.commands[0]), want);
}

#[test]
fn polystar_points_are_bounded() {
    let star = r#"{"ty":"sr","sy":2,"p":{"k":[0,0]},"or":{"k":10},"os":{"k":0},"r":{"k":0},"pt":{"k":50}}"#;
    let c = comp(&[shape_layer(&[star.into(), fill(RED, 100.0)], "")]);
    let mut options = LoadOptions::default();
    options.max_polystar_points = 6;
    let l = list_with(&c, &options);
    // A polygon of 6 points: a move, 5 lines and the close back to the start.
    let p = path_of(&l, &l.commands[0]);
    assert_eq!(p.points().len(), 6);
}

#[test]
fn solid_layers_fill_their_rectangle() {
    let c = comp(&[
        r##"{"ty":1,"ip":0,"op":10,"st":0,"ks":{},"sc":"#ff8000","sw":30,"sh":20}"##.into(),
    ]);
    let l = list(&c);
    assert_eq!(shape_of(&l), "F");
    assert_eq!(solid_of(&l.commands[0]), [1.0, 128.0 / 255.0, 0.0]);
    assert_eq!(
        path_of(&l, &l.commands[0]).bounds(),
        Some(Rect::new(0.0, 0.0, 30.0, 20.0))
    );
}

// --- Dashes -----------------------------------------------------------------------------------

#[test]
fn dashes_are_cut_and_bounded() {
    let dashes = r#","d":[{"n":"d","v":{"k":2}},{"n":"g","v":{"k":2}},{"n":"o","v":{"k":0}}]"#;
    // A 40-unit line: 10 dashes.
    let line = r#"{"ty":"sh","ks":{"k":{"c":false,"v":[[0,0],[40,0]],"i":[[0,0],[0,0]],"o":[[0,0],[0,0]]}}}"#;
    let c = comp(&[shape_layer(&[line.into(), stroke(1.0, dashes)], "")]);
    let moves = |l: &DisplayList| {
        path_of(l, &l.commands[0])
            .elements()
            .filter(|e| matches!(e, geom::PathEl::MoveTo(_)))
            .count()
    };
    assert_eq!(moves(&list(&c)), 10);
    // Over max_dashes the line is drawn solid (D22).
    let mut options = LoadOptions::default();
    options.max_dashes = 5;
    assert_eq!(moves(&list_with(&c, &options)), 1);
}

// --- Buffers ----------------------------------------------------------------------------------

#[test]
fn a_second_frame_reuses_path_buffers() {
    let c = comp(&[shape_layer(
        &[ellipse(50.0, 50.0, 40.0, 40.0), fill(RED, 100.0)],
        "",
    )]);
    let program = Program::compile(&c);
    let viewport = Viewport::fit(100.0, 100.0, 100, 100).unwrap();
    let options = LoadOptions::default();
    let (mut scratch, mut list) = (Scratch::default(), DisplayList::default());
    build(
        &c,
        &program,
        &options,
        0.0,
        &viewport,
        &mut scratch,
        &mut list,
    );
    let before = list.paths[0].points().as_ptr();
    build(
        &c,
        &program,
        &options,
        1.0,
        &viewport,
        &mut scratch,
        &mut list,
    );
    assert_eq!(list.paths[0].points().as_ptr(), before);
}
