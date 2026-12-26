//! Keyframe interpolation against values worked out by hand (planning.md M5.1, D29).

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use lottier_format::Composition;
use lottier_format::model::{
    Color, CubicEase, Easing, LayerKind, Property, ShapeKind, SpatialTangents, Track, Vec2,
};
use lottier_geom::{Path, Point};

use super::*;
use crate::scene::display::DisplayList;

fn track<T>(times: &[f32], values: Vec<T>, easing: Vec<Easing>) -> Property<T> {
    Property::Animated(Box::new(Track {
        times: times.to_vec(),
        values,
        easing,
        axis_easing: vec![],
        spatial: vec![],
    }))
}

fn curve(x1: f32, y1: f32, x2: f32, y2: f32) -> CubicEase {
    CubicEase {
        out_tangent: Vec2::new(x1, y1),
        in_tangent: Vec2::new(x2, y2),
    }
}

/// The 1D cubic from 0 to 1 in Bernstein form: `3(1-t)²t·p1 + 3(1-t)t²·p2 + t³`.
fn bernstein(t: f64, p1: f64, p2: f64) -> f64 {
    let u = 1.0 - t;
    3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t
}

fn close(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

#[track_caller]
fn near(a: Vec2, b: Vec2) {
    assert!(
        close(a.x, b.x, 1e-4) && close(a.y, b.y, 1e-4),
        "{a:?} vs {b:?}"
    );
}

// --- Easing -----------------------------------------------------------------------------------

#[test]
fn ease_matches_the_cubic() {
    // CSS `ease`, a typical After Effects ease (0.333, 0, 0.667, 1), and an overshoot.
    for (x1, y1, x2, y2) in [
        (0.25, 0.1, 0.25, 1.0),
        (0.333, 0.0, 0.667, 1.0),
        (0.5, -0.6, 0.5, 1.6),
        (0.9, 0.0, 0.1, 1.0),
    ] {
        let c = curve(x1, y1, x2, y2);
        for i in 1..20 {
            let t = f64::from(i) / 20.0;
            let x = bernstein(t, f64::from(x1), f64::from(x2));
            let y = bernstein(t, f64::from(y1), f64::from(y2));
            let got = ease(&c, x as f32);
            assert!(close(got, y as f32, 1e-5), "{c:?} at x {x}: {got} vs {y}");
        }
    }
    // By hand for `ease` at t = 1/2: x = 3/16 · (0.25 + 0.25) + 1/8 = 0.3125,
    // y = 3/8 · 0.1 + 3/8 · 1 + 1/8 = 0.5375.
    assert!(close(
        ease(&curve(0.25, 0.1, 0.25, 1.0), 0.3125),
        0.5375,
        1e-6
    ));
}

#[test]
fn ease_shortcuts() {
    // Handles on the diagonal are linear, whatever they are.
    assert_eq!(ease(&curve(0.3, 0.3, 0.8, 0.8), 0.37), 0.37);
    // 0 and 1 map to themselves, even for an overshooting curve.
    let c = curve(0.5, 2.0, 0.5, -1.0);
    assert_eq!(ease(&c, 0.0), 0.0);
    assert_eq!(ease(&c, 1.0), 1.0);
    // Handles with x outside [0, 1] are clamped there: (1.5, 0) acts as (1, 0).
    let a = ease(&curve(1.5, 0.0, 0.0, 1.0), 0.4);
    let b = ease(&curve(1.0, 0.0, 0.0, 1.0), 0.4);
    assert_eq!(a, b);
    // A handle that is not finite falls back to linear.
    assert_eq!(ease(&curve(0.2, f32::INFINITY, 0.8, 1.0), 0.4), 0.4);
}

// --- Keyframe lookup --------------------------------------------------------------------------

#[test]
fn numbers_between_keyframes() {
    let p = track(
        &[0.0, 10.0, 20.0],
        vec![0.0f32, 100.0, 40.0],
        vec![Easing::Linear; 3],
    );
    assert_eq!(sample(&p, -5.0), 0.0, "before the first keyframe");
    assert_eq!(sample(&p, 0.0), 0.0);
    assert_eq!(sample(&p, 2.5), 25.0);
    assert_eq!(sample(&p, 10.0), 100.0, "a keyframe starts its own segment");
    assert_eq!(sample(&p, 15.0), 70.0);
    assert_eq!(sample(&p, 20.0), 40.0);
    assert_eq!(sample(&p, 99.0), 40.0, "after the last keyframe");
    assert_eq!(sample(&p, f32::NAN), 0.0, "NaN counts as before");
}

#[test]
fn hold_keeps_the_value() {
    let p = track(
        &[0.0, 10.0, 20.0],
        vec![1.0f32, 2.0, 3.0],
        vec![Easing::Hold, Easing::Linear, Easing::Hold],
    );
    assert_eq!(sample(&p, 9.99), 1.0);
    assert_eq!(sample(&p, 10.0), 2.0);
    assert_eq!(sample(&p, 15.0), 2.5);
    assert_eq!(sample(&p, 25.0), 3.0);
}

#[test]
fn equal_times_jump() {
    // Two keyframes at 10: the value jumps there to the second one's.
    let p = track(
        &[0.0, 10.0, 10.0, 20.0],
        vec![0.0f32, 10.0, 50.0, 60.0],
        vec![Easing::Linear; 4],
    );
    assert_eq!(sample(&p, 5.0), 5.0);
    assert_eq!(sample(&p, 10.0), 50.0);
    assert_eq!(sample(&p, 15.0), 55.0);
}

#[test]
fn eased_and_per_axis() {
    let c = curve(0.333, 0.0, 0.667, 1.0);
    let p = track(
        &[0.0, 10.0],
        vec![Vec2::new(0.0, 0.0), Vec2::new(100.0, 200.0)],
        vec![Easing::Bezier(c), Easing::Linear],
    );
    let v = sample(&p, 3.0);
    let e = ease(&c, 0.3);
    assert_eq!(v, Vec2::new(100.0 * e, 200.0 * e));

    // x eases, y is linear.
    let mut t = Track {
        times: vec![0.0, 10.0],
        values: vec![Vec2::new(0.0, 0.0), Vec2::new(100.0, 200.0)],
        easing: vec![Easing::PerAxis { start: 0, len: 2 }, Easing::Linear],
        axis_easing: vec![c, curve(0.0, 0.0, 1.0, 1.0)],
        spatial: vec![],
    };
    let v = sample(&Property::Animated(Box::new(t.clone())), 3.0);
    near(v, Vec2::new(100.0 * e, 60.0));
    // A colour's components past the curves' length take the first curve.
    t.axis_easing = vec![curve(0.0, 0.0, 1.0, 1.0), c];
    let colors = Track {
        times: t.times.clone(),
        values: vec![
            Color::new(0.0, 0.0, 0.0, 0.0),
            Color::new(1.0, 1.0, 1.0, 1.0),
        ],
        easing: t.easing.clone(),
        axis_easing: t.axis_easing.clone(),
        spatial: vec![],
    };
    let v = sample(&Property::Animated(Box::new(colors)), 3.0);
    let want = [0.3, e, 0.3, 0.3];
    for (got, want) in [v.r, v.g, v.b, v.a].into_iter().zip(want) {
        assert!(close(got, want, 1e-6), "{v:?}");
    }
}

// --- Spatial curves ---------------------------------------------------------------------------

/// The point at arc length `t · L` along the cubic, by summing 100 000 chords.
fn by_arc_length(p: [[f64; 2]; 4], t: f64) -> [f64; 2] {
    let at = |u: f64| {
        let v = 1.0 - u;
        let (a, b, c, d) = (v * v * v, 3.0 * v * v * u, 3.0 * v * u * u, u * u * u);
        [
            a * p[0][0] + b * p[1][0] + c * p[2][0] + d * p[3][0],
            a * p[0][1] + b * p[1][1] + c * p[2][1] + d * p[3][1],
        ]
    };
    let n = 100_000;
    let pts: Vec<[f64; 2]> = (0..=n).map(|i| at(f64::from(i) / f64::from(n))).collect();
    let len = |a: [f64; 2], b: [f64; 2]| ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
    let total: f64 = pts.windows(2).map(|w| len(w[0], w[1])).sum();
    let target = total * t;
    let mut acc = 0.0;
    for w in pts.windows(2) {
        let l = len(w[0], w[1]);
        if acc + l >= target {
            let f = (target - acc) / l;
            return [
                w[0][0] + (w[1][0] - w[0][0]) * f,
                w[0][1] + (w[1][1] - w[0][1]) * f,
            ];
        }
        acc += l;
    }
    pts[n as usize]
}

fn spatial_track(s: Vec2, e: Vec2, to: Vec2, ti: Vec2, easing: Easing) -> Property<Vec2> {
    Property::Animated(Box::new(Track {
        times: vec![0.0, 10.0],
        values: vec![s, e],
        easing: vec![easing, Easing::Linear],
        axis_easing: vec![],
        spatial: vec![
            SpatialTangents {
                out_tangent: to,
                in_tangent: ti,
            },
            SpatialTangents::default(),
        ],
    }))
}

#[test]
fn spatial_moves_by_arc_length() {
    // A curve that bulges up: from (0, 0) to (100, 0) through handles (0, -80) and (100, -80).
    let (s, e) = (Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0));
    let (to, ti) = (Vec2::new(0.0, -80.0), Vec2::new(0.0, -80.0));
    let c = curve(0.333, 0.0, 0.667, 1.0);
    let p = spatial_track(s, e, to, ti, Easing::Bezier(c));
    let ctrl = [[0.0, 0.0], [0.0, -80.0], [100.0, -80.0], [100.0, 0.0]];
    for f in [1.0f32, 2.5, 5.0, 7.0, 9.5] {
        let want = by_arc_length(ctrl, f64::from(ease(&c, f / 10.0)));
        let got = sample(&p, f);
        // The 150-point polyline is shorter than the curve by a few hundredths of a unit.
        assert!(
            close(got.x, want[0] as f32, 0.05) && close(got.y, want[1] as f32, 0.05),
            "frame {f}: {got:?} vs {want:?}"
        );
    }
    // The ends are the keyframes' values.
    assert_eq!(sample(&p, 0.0), s);
    assert_eq!(sample(&p, 10.0), e);
    // Not the parametric point: at the curve's t = 1/2 it is (50, -60), which arc length
    // reaches at a progress of exactly 1/2 by symmetry, but at x = 0.2 they differ.
    let lin = spatial_track(s, e, to, ti, Easing::Linear);
    let got = sample(&lin, 5.0);
    assert!(
        close(got.x, 50.0, 0.01) && close(got.y, -60.0, 0.01),
        "{got:?}"
    );
    let u: f64 = 0.2;
    let param_x = 3.0 * (1.0 - u) * u * u * 100.0 + u * u * u * 100.0;
    assert!((f64::from(sample(&lin, 2.0).x) - param_x).abs() > 1.0);
}

#[test]
fn spatial_edges_follow_lottie_web() {
    let (s, e) = (Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0));
    let (to, ti) = (Vec2::new(0.0, -80.0), Vec2::new(0.0, -80.0));
    // An ease that starts below 0: lottie-web's walk never reaches a negative distance and
    // ends at the last point.
    let p = spatial_track(s, e, to, ti, Easing::Bezier(curve(0.5, -1.0, 0.8, 1.0)));
    assert!(ease(&curve(0.5, -1.0, 0.8, 1.0), 0.1) < 0.0);
    assert_eq!(sample(&p, 1.0), e);
    // Tangents along the line (here overshooting both ends) move the point straight.
    let p = spatial_track(
        s,
        e,
        Vec2::new(150.0, 0.0),
        Vec2::new(-150.0, 0.0),
        Easing::Linear,
    );
    near(sample(&p, 2.0), Vec2::new(20.0, 0.0));
    // Zero tangents: straight too.
    let p = spatial_track(s, e, Vec2::default(), Vec2::default(), Easing::Linear);
    near(sample(&p, 3.0), Vec2::new(30.0, 0.0));
    // A loop from a point back to itself is still a curve.
    let p = spatial_track(
        s,
        s,
        Vec2::new(0.0, -50.0),
        Vec2::new(50.0, 0.0),
        Easing::Linear,
    );
    assert_ne!(sample(&p, 5.0), s);
}

// --- Paths and gradients ----------------------------------------------------------------------

fn parse(shapes: &str) -> Composition {
    let json = format!(
        r#"{{"v":"5.7.4","fr":30,"ip":0,"op":10,"w":100,"h":100,"layers":[{{"ty":4,"ip":0,"op":10,"st":0,"ks":{{}},"shapes":[{shapes}]}}]}}"#
    );
    lottier_format::parse_json(json.as_bytes(), &lottier_format::LoadOptions::default()).unwrap()
}

fn first_shape(comp: &Composition) -> &ShapeKind {
    let layer = comp.layer_slice(comp.root).first().unwrap();
    let LayerKind::Shape { shapes } = &layer.kind else {
        panic!("not a shape layer");
    };
    &comp.shape_slice(*shapes).first().unwrap().kind
}

fn bez(closed: bool, v: &str) -> String {
    let n = v.matches('[').count() - 1;
    let zeros = vec!["[0,0]"; n].join(",");
    format!(r#"{{"c":{closed},"v":{v},"i":[{zeros}],"o":[{zeros}]}}"#)
}

#[test]
fn paths_mix_vertex_by_vertex() {
    let a = bez(true, "[[0,0],[10,0],[10,10]]");
    let b = bez(false, "[[20,0],[30,20],[10,30],[0,0]]");
    let comp = parse(&format!(
        r#"{{"ty":"sh","ks":{{"k":[{{"t":0,"s":[{a}]}},{{"t":10,"s":[{b}]}}]}}}}"#
    ));
    let ShapeKind::Path { path, .. } = first_shape(&comp) else {
        panic!("not a path");
    };
    let mut out = Path::default();
    sample_bezier(&comp, path, 5.0, &mut out);
    // The first keyframe's three vertices and closed flag, each halfway.
    let mut want = Path::default();
    want.move_to(Point::new(10.0, 0.0));
    want.line_to(Point::new(20.0, 10.0));
    want.line_to(Point::new(10.0, 20.0));
    want.close();
    assert_eq!(out, want);
    // After the last keyframe: its vertices, but still three and closed.
    out.clear();
    sample_bezier(&comp, path, 10.0, &mut out);
    want.clear();
    want.move_to(Point::new(20.0, 0.0));
    want.line_to(Point::new(30.0, 20.0));
    want.line_to(Point::new(10.0, 30.0));
    want.close();
    assert_eq!(out, want);
}

#[test]
fn a_vertex_one_keyframe_lacks_comes_from_the_other() {
    let a = bez(false, "[[0,0],[10,0],[10,10]]");
    let b = bez(false, "[[20,0],[30,20]]");
    let comp = parse(&format!(
        r#"{{"ty":"sh","ks":{{"k":[{{"t":0,"s":[{a}]}},{{"t":10,"s":[{b}]}}]}}}}"#
    ));
    let ShapeKind::Path { path, .. } = first_shape(&comp) else {
        panic!("not a path");
    };
    let mut out = Path::default();
    sample_bezier(&comp, path, 5.0, &mut out);
    let mut want = Path::default();
    want.move_to(Point::new(10.0, 0.0));
    want.line_to(Point::new(20.0, 10.0));
    want.line_to(Point::new(10.0, 10.0));
    assert_eq!(out, want);
}

#[test]
fn gradient_numbers_mix() {
    // Two colour stops and two opacity stops, every number moving.
    let comp = parse(
        r#"{"ty":"gf","o":{"k":100},"r":1,"t":1,"s":{"k":[0,0]},"e":{"k":[10,0]},
            "g":{"p":2,"k":{"k":[
              {"t":0,"s":[0,1,0,0, 1,0,0,1, 0,1, 1,0.5]},
              {"t":10,"s":[0.2,0,1,0, 0.8,0,1,1, 0,0, 1,1]}]}}}"#,
    );
    let ShapeKind::GradientFill(g) = first_shape(&comp) else {
        panic!("not a gradient fill");
    };
    let mut list = DisplayList::default();
    let stops = sample_stops(&comp, &g.gradient.stops, 5.0, &mut list);
    let colors = list.stop_numbers(stops.colors).to_vec();
    let opacities = list.stop_numbers(stops.opacities).to_vec();
    assert_eq!(colors, [0.1, 0.5, 0.5, 0.0, 0.9, 0.0, 0.5, 1.0]);
    assert_eq!(opacities, [0.0, 0.5, 1.0, 0.75]);
}
