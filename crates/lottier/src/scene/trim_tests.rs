//! Trim paths in the shape builder (planning.md M5.6, D33): which shapes a trim covers, the
//! order stacked trims apply in, paints before the trim, simultaneous and individual modes,
//! wrapping, empty and full ranges, hidden items and animated values.
//!
//! Lines are used where possible, so every expected point is a fraction of a length worked
//! out by hand.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use lottier_format::{Composition, LoadOptions};
use lottier_geom::{Path, PathEl, Point};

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

/// A trim item: start and end in percent, offset in degrees, mode 1 or 2.
fn trim(s: f32, e: f32, o: f32, m: u8) -> String {
    format!(r#"{{"ty":"tm","s":{{"k":{s}}},"e":{{"k":{e}}},"o":{{"k":{o}}},"m":{m}}}"#)
}

fn stroke() -> String {
    r#"{"ty":"st","c":{"k":[0,0,1,1]},"o":{"k":100},"w":{"k":2},"lc":1,"lj":1,"ml":4}"#.into()
}

fn fill() -> String {
    r#"{"ty":"fl","c":{"k":[1,0,0,1]},"o":{"k":100},"r":1}"#.into()
}

fn group(items: &[String]) -> String {
    format!(r#"{{"ty":"gr","it":[{}]}}"#, items.join(","))
}

fn scaled(items: &[String], percent: f32) -> String {
    let mut all: Vec<String> = items.to_vec();
    all.push(format!(
        r#"{{"ty":"tr","s":{{"k":[{percent},{percent}]}}}}"#
    ));
    group(&all)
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

fn list_at(shapes: &[String], frame: f32) -> DisplayList {
    let c = comp(shapes);
    let program = Program::compile(&c);
    let viewport = Viewport::fit(c.exact_width, c.exact_height, c.width, c.height).unwrap();
    let mut list = DisplayList::default();
    build(
        &c,
        &program,
        &LoadOptions::default(),
        frame,
        &viewport,
        &mut Scratch::default(),
        &mut list,
    );
    list
}

/// The paths of the list's drawings, in drawing order.
fn drawn(shapes: &[String]) -> Vec<Vec<PathEl>> {
    drawn_at(shapes, 0.0)
}

fn drawn_at(shapes: &[String], frame: f32) -> Vec<Vec<PathEl>> {
    let l = list_at(shapes, frame);
    l.commands
        .iter()
        .filter_map(|c| match c {
            Command::Fill { path, .. } | Command::Stroke { path, .. } => {
                Some(l.path(*path).unwrap().elements().collect())
            }
            _ => None,
        })
        .collect()
}

// --- Expected paths ---------------------------------------------------------------------------

fn m(x: f32, y: f32) -> PathEl {
    PathEl::MoveTo(Point::new(x, y))
}

fn l(x: f32, y: f32) -> PathEl {
    PathEl::LineTo(Point::new(x, y))
}

#[track_caller]
fn assert_els(got: &[PathEl], want: &[PathEl]) {
    let close = |a: Point, b: Point| (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3;
    let same = got.len() == want.len()
        && got.iter().zip(want).all(|(g, w)| match (g, w) {
            (PathEl::MoveTo(a), PathEl::MoveTo(b)) | (PathEl::LineTo(a), PathEl::LineTo(b)) => {
                close(*a, *b)
            }
            (PathEl::Close, PathEl::Close) => true,
            _ => false,
        });
    assert!(same, "got {got:?}\nwant {want:?}");
}

/// A 100-long horizontal line at height `y`.
fn bar(y: f32) -> String {
    line(&[(0.0, y), (100.0, y)], false)
}

// --- Tests ------------------------------------------------------------------------------------

#[test]
fn trims_the_shapes_before_it_in_its_group_and_nested_groups() {
    // The trim covers the bar before it and the one in the nested group; the bar after it is
    // whole. Paths come in file order, the nested group's bar second.
    let d = drawn(&[
        bar(0.0),
        group(&[bar(10.0)]),
        trim(25.0, 75.0, 0.0, 1),
        bar(20.0),
        stroke(),
    ]);
    assert_eq!(d.len(), 1);
    assert_els(
        &d[0],
        &[
            m(25.0, 0.0),
            l(75.0, 0.0),
            m(25.0, 10.0),
            l(75.0, 10.0),
            m(0.0, 20.0),
            l(100.0, 20.0),
        ],
    );

    // A trim in a sibling group, or at the start of its group, changes nothing. (The second
    // group draws first.)
    let d = drawn(&[
        group(&[bar(0.0), stroke()]),
        group(&[trim(0.0, 10.0, 0.0, 1), bar(10.0), stroke()]),
        group(&[trim(0.0, 10.0, 0.0, 1)]),
    ]);
    assert_eq!(d.len(), 2);
    assert_els(&d[0], &[m(0.0, 10.0), l(100.0, 10.0)]);
    assert_els(&d[1], &[m(0.0, 0.0), l(100.0, 0.0)]);
}

#[test]
fn every_paint_sees_the_trimmed_shape() {
    // The stroke sits between the bar and the trim; it still draws the trimmed bar, as the
    // fill after the trim does (lottie-web and the spec's render stack).
    let d = drawn(&[bar(0.0), stroke(), trim(0.0, 40.0, 0.0, 1), fill()]);
    assert_eq!(d.len(), 2);
    for path in &d {
        assert_els(path, &[m(0.0, 0.0), l(40.0, 0.0)]);
    }
}

#[test]
fn stacked_trims_apply_nearest_first() {
    // The inner trim keeps 0-50 (0 to 50 along the bar), then the outer one keeps its first
    // half: 0 to 25. The other way round would give the same here, so the outer trim keeps
    // 40-100 instead: of 0-50 that is 20 to 50; applied first, 40-100 then 0-50 would give 40
    // to 70.
    let d = drawn(&[
        group(&[bar(0.0), trim(0.0, 50.0, 0.0, 1), stroke()]),
        trim(40.0, 100.0, 0.0, 1),
    ]);
    assert_eq!(d.len(), 1);
    assert_els(&d[0], &[m(20.0, 0.0), l(50.0, 0.0)]);

    // Two trims in one group: the first in the file applies first.
    let d = drawn(&[
        bar(0.0),
        trim(0.0, 50.0, 0.0, 1),
        trim(40.0, 100.0, 0.0, 1),
        stroke(),
    ]);
    assert_els(&d[0], &[m(20.0, 0.0), l(50.0, 0.0)]);
}

#[test]
fn simultaneous_trims_each_shape_by_its_own_length() {
    // 100 and 300 long: each keeps its first half.
    let long = line(&[(0.0, 10.0), (300.0, 10.0)], false);
    let d = drawn(&[bar(0.0), long.clone(), trim(0.0, 50.0, 0.0, 1), stroke()]);
    assert_els(
        &d[0],
        &[m(0.0, 0.0), l(50.0, 0.0), m(0.0, 10.0), l(150.0, 10.0)],
    );

    // Individual: 400 in all, the first 200 kept: the whole bar, then 100 of the long line.
    let d = drawn(&[bar(0.0), long, trim(0.0, 50.0, 0.0, 2), stroke()]);
    assert_els(
        &d[0],
        &[m(0.0, 0.0), l(100.0, 0.0), m(0.0, 10.0), l(100.0, 10.0)],
    );
}

#[test]
fn individual_mode_details() {
    // A shape in a group scaled 2x counts at its own length (100), as in lottie-web: the 200
    // in all are cut at 100, so the scaled bar gets nothing. Measured after the scale (300 in
    // all, cut at 150) it would keep 0-50 of its own length.
    let d = drawn(&[
        bar(0.0),
        scaled(&[bar(10.0)], 200.0),
        trim(0.0, 50.0, 0.0, 2),
        stroke(),
    ]);
    assert_els(&d[0], &[m(0.0, 0.0), l(100.0, 0.0)]);

    // A wrapped range: 75% to 125% of 200 is 150-200 and 0-50, the second half of the second
    // bar and the first half of the first; the pieces are cut separately.
    let d = drawn(&[bar(0.0), bar(10.0), trim(0.0, 50.0, 270.0, 2), stroke()]);
    assert_els(
        &d[0],
        &[m(0.0, 0.0), l(50.0, 0.0), m(50.0, 10.0), l(100.0, 10.0)],
    );

    // A shape no paint covers still counts: the bar under the stroke is the first half of 200,
    // so it is kept whole. Alone it would keep 0-50.
    let d = drawn(&[bar(0.0), stroke(), bar(10.0), trim(0.0, 50.0, 0.0, 2)]);
    assert_eq!(d.len(), 1);
    assert_els(&d[0], &[m(0.0, 0.0), l(100.0, 0.0)]);

    // With a single shape, individual is simultaneous: a wrapped range joins on a closed path.
    let square = line(
        &[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)],
        true,
    );
    let d1 = drawn(&[square.clone(), trim(0.0, 50.0, 270.0, 2), stroke()]);
    let d2 = drawn(&[square, trim(0.0, 50.0, 270.0, 1), stroke()]);
    assert_eq!(d1, d2);
}

#[test]
fn wrapped_ranges_join_on_a_closed_path() {
    // 75% to 125% of the 400-long square: up the left side from (0, 100), then along the top,
    // as one piece through the corner at the origin.
    let square = line(
        &[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)],
        true,
    );
    let d = drawn(&[square, trim(0.0, 50.0, 270.0, 1), stroke()]);
    assert_els(&d[0], &[m(0.0, 100.0), l(0.0, 0.0), l(100.0, 0.0)]);

    // On an open path the two ends stay apart.
    let d = drawn(&[bar(0.0), trim(0.0, 50.0, 270.0, 1), stroke()]);
    assert_els(
        &d[0],
        &[m(75.0, 0.0), l(100.0, 0.0), m(0.0, 0.0), l(25.0, 0.0)],
    );
}

#[test]
fn empty_and_full_ranges() {
    // Start equals end: nothing left, so nothing is drawn.
    let d = drawn(&[bar(0.0), trim(30.0, 30.0, 0.0, 1), stroke()]);
    assert!(d.is_empty(), "{d:?}");

    // 0 to 100 keeps the shape as it is whatever the offset (the spec, D33): the square stays
    // closed, with no seam where the offset falls.
    let square = line(
        &[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)],
        true,
    );
    let d = drawn(&[square, trim(0.0, 100.0, 90.0, 1), stroke()]);
    assert_els(
        &d[0],
        &[
            m(0.0, 0.0),
            l(100.0, 0.0),
            l(100.0, 100.0),
            l(0.0, 100.0),
            PathEl::Close,
        ],
    );
}

#[test]
fn hidden_items_take_no_part() {
    // A hidden trim does nothing (the spec; lottie-web would trim).
    let d = drawn(&[bar(0.0), hidden(&trim(0.0, 50.0, 0.0, 1)), stroke()]);
    assert_els(&d[0], &[m(0.0, 0.0), l(100.0, 0.0)]);

    // A hidden shape adds no length to an individual trim: the bar is the only shape, so it
    // keeps its first half. Counted, the hidden bar would make it whole.
    let d = drawn(&[
        bar(0.0),
        hidden(&bar(10.0)),
        trim(0.0, 50.0, 0.0, 2),
        stroke(),
    ]);
    assert_els(&d[0], &[m(0.0, 0.0), l(50.0, 0.0)]);
}

#[test]
fn animated_start_end_and_offset() {
    // `e` from 0 to 100 over frames 0-10, linear; `o` from 0 to 36 degrees (a tenth of a
    // turn) over the same frames. At frame 5: end 50, offset 0.05, so 5 to 55.
    let anim = |from: f32, to: f32| {
        format!(
            r#"{{"a":1,"k":[{{"t":0,"s":[{from}],"i":{{"x":[1],"y":[1]}},"o":{{"x":[0],"y":[0]}}}},{{"t":10,"s":[{to}]}}]}}"#
        )
    };
    let tm = format!(
        r#"{{"ty":"tm","s":{{"k":0}},"e":{},"o":{},"m":1}}"#,
        anim(0.0, 100.0),
        anim(0.0, 36.0)
    );
    let shapes = [bar(0.0), tm, stroke()];
    assert_els(&drawn_at(&shapes, 5.0)[0], &[m(5.0, 0.0), l(55.0, 0.0)]);
    // At frame 0 start and end meet: nothing.
    assert!(drawn_at(&shapes, 0.0).is_empty());
    // From frame 10 on: 0 to 100 with an offset, the whole bar.
    assert_els(&drawn_at(&shapes, 12.0)[0], &[m(0.0, 0.0), l(100.0, 0.0)]);
}

#[test]
fn trimmed_strokes_are_dashed_after_trimming() {
    // Kept: 20 to 80. Dashes of 10 with gaps of 10 then start at 20.
    let dashed = r#"{"ty":"st","c":{"k":[0,0,1,1]},"o":{"k":100},"w":{"k":2},"lc":1,"lj":1,"ml":4,"d":[{"n":"d","nm":"dash","v":{"k":10}},{"n":"g","nm":"gap","v":{"k":10}}]}"#;
    let d = drawn(&[bar(0.0), trim(20.0, 80.0, 0.0, 1), dashed.into()]);
    assert_els(
        &d[0],
        &[
            m(20.0, 0.0),
            l(30.0, 0.0),
            m(40.0, 0.0),
            l(50.0, 0.0),
            m(60.0, 0.0),
            l(70.0, 0.0),
        ],
    );
}

#[test]
fn the_pool_is_reused_across_layers_and_frames() {
    // Two layers in one composition share the pool: the second layer's shapes take the
    // first entries again, and a second build keeps every entry's memory.
    let layer = |y: f32| {
        format!(
            r#"{{"ty":4,"ip":0,"op":30,"st":0,"ks":{{}},"shapes":[{},{},{}]}}"#,
            bar(y),
            trim(0.0, 50.0, 0.0, 1),
            stroke()
        )
    };
    let json = format!(
        r#"{{"v":"5.7.4","fr":30,"ip":0,"op":30,"w":100,"h":100,"layers":[{},{}]}}"#,
        layer(0.0),
        layer(10.0)
    );
    let c = lottier_format::parse_json(json.as_bytes(), &LoadOptions::default()).unwrap();
    let program = Program::compile(&c);
    let viewport = Viewport::fit(c.exact_width, c.exact_height, c.width, c.height).unwrap();
    let mut scratch = Scratch::default();
    let mut list = DisplayList::default();
    let options = LoadOptions::default();
    build(
        &c,
        &program,
        &options,
        0.0,
        &viewport,
        &mut scratch,
        &mut list,
    );
    let paths: Vec<Path> = list
        .commands
        .iter()
        .filter_map(|c| match c {
            Command::Stroke { path, .. } => list.path(*path).cloned(),
            _ => None,
        })
        .collect();
    // Layers draw last first.
    assert_els(
        &paths[0].elements().collect::<Vec<_>>(),
        &[m(0.0, 10.0), l(50.0, 10.0)],
    );
    assert_els(
        &paths[1].elements().collect::<Vec<_>>(),
        &[m(0.0, 0.0), l(50.0, 0.0)],
    );
    assert_eq!(scratch.shapes.pool_len(), 1);
}
