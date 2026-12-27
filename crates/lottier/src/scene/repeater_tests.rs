//! Repeaters and round corners in the shape builder (planning.md M5.7, D34): copies and their
//! order, transforms, offsets, opacity, paints inside and after the repeater, stacked
//! repeaters, modifiers seeing the copies, the copy limit, and which shapes round corners
//! covers.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use lottier_format::{Composition, LoadOptions};
use lottier_geom::{Affine, PathEl, Point};

use super::display::{Command, DisplayList};
use super::program::Program;
use super::viewport::Viewport;
use super::{Scratch, build};

// --- JSON helpers -----------------------------------------------------------------------------

/// A bezier path item through `points`, with no tangents.
fn line(points: &[(f32, f32)], closed: bool) -> String {
    let v: Vec<String> = points.iter().map(|(x, y)| format!("[{x},{y}]")).collect();
    let z = alloc::vec!["[0,0]"; points.len()].join(",");
    format!(
        r#"{{"ty":"sh","ks":{{"k":{{"c":{closed},"v":[{}],"i":[{z}],"o":[{z}]}}}}}}"#,
        v.join(",")
    )
}

/// A 10 square with its top-left corner at (x, y).
fn square(x: f32, y: f32) -> String {
    line(
        &[(x, y), (x + 10.0, y), (x + 10.0, y + 10.0), (x, y + 10.0)],
        true,
    )
}

/// A repeater; `extra` adds keys to its transform (each starting with a comma).
fn rp(c: f32, o: f32, m: u8, extra: &str) -> String {
    format!(r#"{{"ty":"rp","c":{{"k":{c}}},"o":{{"k":{o}}},"m":{m},"tr":{{"ty":"tr"{extra}}}}}"#)
}

/// A repeater moving each copy by (dx, dy).
fn step(c: f32, dx: f32, dy: f32) -> String {
    rp(c, 0.0, 1, &format!(r#","p":{{"k":[{dx},{dy}]}}"#))
}

fn fill() -> String {
    r#"{"ty":"fl","c":{"k":[1,0,0,1]},"o":{"k":100},"r":1}"#.into()
}

fn stroke() -> String {
    r#"{"ty":"st","c":{"k":[0,0,1,1]},"o":{"k":100},"w":{"k":2},"lc":1,"lj":1,"ml":4}"#.into()
}

fn trim(s: f32, e: f32, m: u8) -> String {
    format!(r#"{{"ty":"tm","s":{{"k":{s}}},"e":{{"k":{e}}},"o":{{"k":0}},"m":{m}}}"#)
}

fn round(r: f32) -> String {
    format!(r#"{{"ty":"rd","r":{{"k":{r}}}}}"#)
}

fn group(items: &[String]) -> String {
    format!(r#"{{"ty":"gr","it":[{}]}}"#, items.join(","))
}

fn hidden(item: &str) -> String {
    format!(r#"{{"hd":true,{}"#, item.get(1..).unwrap())
}

fn comp(shapes: &[String]) -> Composition {
    let json = format!(
        r#"{{"v":"5.7.4","fr":30,"ip":0,"op":30,"w":100,"h":100,"layers":[{{"ty":4,"ip":0,"op":30,"st":0,"ks":{{}},"shapes":[{}]}}]}}"#,
        shapes.join(",")
    );
    lottier_format::parse_json(json.as_bytes(), &LoadOptions::default()).unwrap()
}

fn list_with(shapes: &[String], options: &LoadOptions) -> DisplayList {
    let c = comp(shapes);
    let program = Program::compile(&c);
    let viewport = Viewport::fit(c.exact_width, c.exact_height, c.width, c.height).unwrap();
    let mut list = DisplayList::default();
    build(
        &c,
        &program,
        options,
        0.0,
        &viewport,
        &mut Scratch::default(),
        &mut list,
    );
    list
}

fn list(shapes: &[String]) -> DisplayList {
    list_with(shapes, &LoadOptions::default())
}

/// The drawings in order: transform, opacity and path elements.
fn draws(l: &DisplayList) -> Vec<(Affine, f32, Vec<PathEl>)> {
    l.commands
        .iter()
        .filter_map(|c| match c {
            Command::Fill {
                path,
                transform,
                opacity,
                ..
            }
            | Command::Stroke {
                path,
                transform,
                opacity,
                ..
            } => Some((
                *transform,
                *opacity,
                l.path(*path).unwrap().elements().collect(),
            )),
            _ => None,
        })
        .collect()
}

/// The top-left corner of each sub-path (its first point), mapped by the drawing's transform.
fn corners(d: &(Affine, f32, Vec<PathEl>)) -> Vec<Point> {
    d.2.iter()
        .filter_map(|e| match e {
            PathEl::MoveTo(p) => Some(d.0.apply(*p)),
            _ => None,
        })
        .collect()
}

#[track_caller]
fn assert_points(got: &[Point], want: &[(f32, f32)]) {
    let same = got.len() == want.len()
        && got
            .iter()
            .zip(want)
            .all(|(g, &(x, y))| (g.x - x).abs() < 1e-3 && (g.y - y).abs() < 1e-3);
    assert!(same, "got {got:?}\nwant {want:?}");
}

#[track_caller]
fn assert_near(got: f32, want: f32) {
    assert!((got - want).abs() < 1e-5, "got {got}, want {want}");
}

// --- Repeater ---------------------------------------------------------------------------------

#[test]
fn copies_are_groups_drawn_first_copy_on_top() {
    // A square with its fill, three copies 20 apart. Each copy draws its own fill; copy 2 is
    // drawn first and copy 0 last, on top. With m 1 copy g is g steps along.
    let d = draws(&list(&[square(0.0, 0.0), fill(), step(3.0, 20.0, 0.0)]));
    assert_eq!(d.len(), 3);
    let firsts: Vec<Point> = d.iter().map(|d| corners(d)[0]).collect();
    assert_points(&firsts, &[(40.0, 0.0), (20.0, 0.0), (0.0, 0.0)]);

    // With m 2 copy g is n − 1 − g steps along: the copy on top is the last step.
    let d = draws(&list(&[
        square(0.0, 0.0),
        fill(),
        rp(3.0, 0.0, 2, r#","p":{"k":[20,0]}"#),
    ]));
    let firsts: Vec<Point> = d.iter().map(|d| corners(d)[0]).collect();
    assert_points(&firsts, &[(0.0, 0.0), (20.0, 0.0), (40.0, 0.0)]);
}

#[test]
fn opacity_runs_from_the_top_copy_to_the_bottom_one() {
    // Start 100%, end 20% over three copies: the copy on top (drawn last) gets the start
    // opacity, then 60%, then 20%, whichever way the copies step (lottie-web).
    for m in [1, 2] {
        let d = draws(&list(&[
            square(0.0, 0.0),
            fill(),
            rp(
                3.0,
                0.0,
                m,
                r#","p":{"k":[20,0]},"so":{"k":100},"eo":{"k":20}"#,
            ),
        ]));
        let opacities: Vec<f32> = d.iter().map(|d| d.1).collect();
        assert_eq!(opacities.len(), 3);
        assert_near(opacities[0], 0.2);
        assert_near(opacities[1], 0.6);
        assert_near(opacities[2], 1.0);
    }
}

#[test]
fn a_paint_after_the_repeater_covers_the_copies_only() {
    // Offset 1: the copies are 1, 2 and 3 steps along. The original square is not drawn
    // again (D34; lottie-web would add it at 0). One fill over all three, copy 0 first.
    let d = draws(&list(&[
        square(0.0, 0.0),
        rp(3.0, 1.0, 1, r#","p":{"k":[20,0]}"#),
        fill(),
    ]));
    assert_eq!(d.len(), 1);
    assert_points(&corners(&d[0]), &[(20.0, 0.0), (40.0, 0.0), (60.0, 0.0)]);
}

#[test]
fn offsets_step_evenly_both_ways() {
    // Offset −1 with four copies: −1, 0, 1 and 2 steps (lottie-web puts two copies at 0).
    let d = draws(&list(&[
        square(50.0, 0.0),
        rp(4.0, -1.0, 1, r#","p":{"k":[12,0]}"#),
        fill(),
    ]));
    assert_points(
        &corners(&d[0]),
        &[(38.0, 0.0), (50.0, 0.0), (62.0, 0.0), (74.0, 0.0)],
    );
    // Offset −1.5: −1.5, −0.5, 0.5, 1.5 steps.
    let d = draws(&list(&[
        square(50.0, 0.0),
        rp(4.0, -1.5, 1, r#","p":{"k":[12,0]}"#),
        fill(),
    ]));
    assert_points(
        &corners(&d[0]),
        &[(32.0, 0.0), (44.0, 0.0), (56.0, 0.0), (68.0, 0.0)],
    );
}

#[test]
fn rotation_and_scale_turn_around_the_anchor() {
    // Two copies, 90° per step around (10, 0): copy 1 takes the square's corner at (20, 0)
    // to (10, 10).
    let d = draws(&list(&[
        square(20.0, 0.0),
        rp(2.0, 0.0, 1, r#","a":{"k":[10,0]},"r":{"k":90}"#),
        fill(),
    ]));
    assert_points(&corners(&d[0]), &[(20.0, 0.0), (10.0, 10.0)]);

    // Scale 50% per step around the origin, one copy with offset 1.5: one whole step (0.5)
    // and half a step (0.5 + 0.5 · 0.5 = 0.75), so 0.375. Offset −1.5 divides: 1/0.375.
    for (o, want) in [(1.5, 0.375), (-1.5, 1.0 / 0.375)] {
        let d = draws(&list(&[
            square(0.0, 0.0),
            rp(1.0, o, 1, r#","s":{"k":[50,50]}"#),
            fill(),
        ]));
        // The copy's transform is in the path (the paint is outside the copy): the square's
        // corner at (10, 0) lands at 10 times the scale.
        let Some(PathEl::LineTo(corner)) = d[0].2.get(1).copied() else {
            panic!("{:?}", d[0].2)
        };
        assert_near(corner.x / 10.0, want);
    }

    // Rotation comes before a scale that differs per axis: 90° then x 2, so a unit step
    // along x ends up along y, not doubled.
    let d = draws(&list(&[
        square(0.0, 0.0),
        rp(2.0, 0.0, 1, r#","r":{"k":90},"s":{"k":[200,100]}"#),
        fill(),
    ]));
    let PathEl::MoveTo(_) = d[0].2[0] else {
        panic!()
    };
    // The second copy's corner (10, 0) of the square: turned to (0, 10), then x doubled: (0, 10).
    let second: Vec<Point> = d[0]
        .2
        .iter()
        .filter_map(|e| match e {
            PathEl::LineTo(p) => Some(*p),
            _ => None,
        })
        .collect();
    // Lines of copy 0 are (10,0), (10,10), (0,10); copy 1's first line end is its (10, 0).
    assert_points(&second[3..4], &[(0.0, 10.0)]);
}

#[test]
fn copy_counts() {
    let count = |c: f32| draws(&list(&[square(0.0, 0.0), fill(), step(c, 12.0, 0.0)])).len();
    // Rounded up; none when not positive.
    assert_eq!(count(2.3), 3);
    assert_eq!(count(1.0), 1);
    assert_eq!(count(0.0), 0);
    assert_eq!(count(-2.0), 0);

    // A hidden repeater takes no part: the square is drawn once, as it is.
    let d = draws(&list(&[
        square(0.0, 0.0),
        fill(),
        hidden(&step(3.0, 12.0, 0.0)),
    ]));
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].0, Affine::IDENTITY);
}

#[test]
fn stacked_repeaters_repeat_the_copies() {
    // Two across, then those three times down: six squares, in file order.
    let d = draws(&list(&[
        square(0.0, 0.0),
        step(2.0, 10.0, 0.0),
        step(3.0, 0.0, 10.0),
        fill(),
    ]));
    assert_points(
        &corners(&d[0]),
        &[
            (0.0, 0.0),
            (10.0, 0.0),
            (0.0, 10.0),
            (10.0, 10.0),
            (0.0, 20.0),
            (10.0, 20.0),
        ],
    );
    // A repeater inside a repeated group: the same six.
    let d = draws(&list(&[
        group(&[square(0.0, 0.0), step(2.0, 10.0, 0.0)]),
        step(3.0, 0.0, 10.0),
        fill(),
    ]));
    assert_eq!(corners(&d[0]).len(), 6);
}

#[test]
fn modifiers_see_the_copies() {
    let bar = line(&[(0.0, 0.0), (100.0, 0.0)], false);
    let ends = |d: &(Affine, f32, Vec<PathEl>)| -> Vec<Point> {
        d.2.iter()
            .filter_map(|e| match e {
                PathEl::MoveTo(p) | PathEl::LineTo(p) => Some(d.0.apply(*p)),
                _ => None,
            })
            .collect()
    };
    // An individual trim after the repeater lays the two copies end to end: the first half of
    // 200 is all of copy 0.
    let d = draws(&list(&[
        bar.clone(),
        step(2.0, 0.0, 10.0),
        trim(0.0, 50.0, 2),
        stroke(),
    ]));
    assert_points(&ends(&d[0]), &[(0.0, 0.0), (100.0, 0.0)]);
    // A trim before the repeater trims each copy.
    let d = draws(&list(&[
        bar,
        trim(0.0, 50.0, 1),
        step(2.0, 0.0, 10.0),
        stroke(),
    ]));
    assert_points(
        &ends(&d[0]),
        &[(0.0, 0.0), (50.0, 0.0), (0.0, 10.0), (50.0, 10.0)],
    );
}

#[test]
fn the_copy_limit_holds_at_render() {
    // Loaded with the default limit, rendered with 4: three copies of three copies would be
    // nine, so the inner repeater gets the one copy the outer three leave.
    let mut options = LoadOptions::default();
    options.max_repeater_copies = 4;
    let shapes = [
        group(&[square(0.0, 0.0), step(3.0, 10.0, 0.0)]),
        step(3.0, 0.0, 10.0),
        fill(),
    ];
    let d = draws(&list_with(&shapes, &options));
    assert_points(&corners(&d[0]), &[(0.0, 0.0), (0.0, 10.0), (0.0, 20.0)]);
    // One repeater past the limit gets the limit.
    let d = draws(&list_with(
        &[square(0.0, 0.0), step(9.0, 10.0, 0.0), fill()],
        &options,
    ));
    assert_eq!(corners(&d[0]).len(), 4);
}

// --- Round corners ----------------------------------------------------------------------------

#[test]
fn round_corners_cover_the_shapes_before_them() {
    // The square before the modifier (in a nested group too) is rounded: it starts 3 below
    // its first corner. The one after it is not.
    let d = draws(&list(&[
        group(&[square(0.0, 0.0)]),
        round(3.0),
        square(20.0, 0.0),
        fill(),
    ]));
    let starts = corners(&d[0]);
    assert_points(&starts, &[(0.0, 3.0), (20.0, 0.0)]);

    // Radius 0 changes nothing; a hidden modifier takes no part.
    for item in [round(0.0), hidden(&round(3.0))] {
        let d = draws(&list(&[square(0.0, 0.0), item, fill()]));
        assert_points(&corners(&d[0]), &[(0.0, 0.0)]);
    }
}

#[test]
fn round_corners_and_trims_apply_in_file_order() {
    // Rounded, then trimmed to its first half (from the rounded path's start, 3 below the
    // first corner); trimmed first, the open half has corners left to round but starts at
    // the square's first corner, which stays.
    let rounded_first = draws(&list(&[
        square(0.0, 0.0),
        round(3.0),
        trim(0.0, 50.0, 1),
        stroke(),
    ]));
    assert_points(&corners(&rounded_first[0]), &[(0.0, 3.0)]);
    let trimmed_first = draws(&list(&[
        square(0.0, 0.0),
        trim(0.0, 50.0, 1),
        round(3.0),
        stroke(),
    ]));
    assert_points(&corners(&trimmed_first[0]), &[(0.0, 0.0)]);
    // The half from (0, 0) round to (10, 10) has one corner inside it, at (10, 0): rounded
    // into a cubic.
    assert!(
        trimmed_first[0]
            .2
            .iter()
            .any(|e| matches!(e, PathEl::CubicTo(..)))
    );
}
