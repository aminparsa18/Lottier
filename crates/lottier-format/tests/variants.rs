//! One test per format variant: each loads a hand-written fixture from `tests/fixtures/` and
//! checks the model built from it.

// Test helpers may panic and index: a panic is how a test fails. clippy.toml only exempts
// #[test] functions themselves.
#![allow(
    clippy::panic,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::expect_used
)]

mod common;
use common::parse_json;
use lottier_format::model::*;
use lottier_format::{Composition, Feature, LoadOptions, WarningKind};

fn load(name: &str) -> Composition {
    let path = format!(
        "{}/../../tests/fixtures/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    parse_json(&bytes, &LoadOptions::default()).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn root(c: &Composition) -> &[Layer] {
    c.layer_slice(c.root)
}

/// The items of the first group of the first shape layer.
fn group_items(c: &Composition) -> &[Shape] {
    let LayerKind::Shape { shapes } = root(c)[0].kind else {
        panic!("not a shape layer")
    };
    let ShapeKind::Group { items } = c.shape_slice(shapes)[0].kind else {
        panic!("not a group")
    };
    c.shape_slice(items)
}

fn fill(c: &Composition) -> &Fill {
    group_items(c)
        .iter()
        .find_map(|s| match &s.kind {
            ShapeKind::Fill(f) => Some(f),
            _ => None,
        })
        .expect("fill")
}

fn track<T>(p: &Property<T>) -> &Track<T> {
    p.track().expect("animated")
}

fn assert_close(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-4, "{a} != {b}");
}

#[test]
fn every_fixture_loads_without_unexpected_warnings() {
    let dir = format!("{}/../../tests/fixtures", env!("CARGO_MANIFEST_DIR"));
    let mut n = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        // Only the Lottie files (tests/fixtures/images/ holds the image fixtures, M7.4).
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let comp = parse_json(&bytes, &LoadOptions::default())
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let name = path.file_stem().unwrap().to_str().unwrap();
        let expects_warnings = [
            "keyframes-unsorted",
            "path-short-tangents",
            "parent-cycle",
            "precomp-cycle",
        ];
        if !expects_warnings.contains(&name) {
            assert!(
                comp.report.warnings.is_empty(),
                "{name}: {:?}",
                comp.report.warnings
            );
        }
        n += 1;
    }
    assert!(n >= 70, "only {n} fixtures");
}

#[test]
fn minimal_composition() {
    let c = load("minimal");
    assert_eq!((c.width, c.height), (100, 100));
    assert_eq!(c.frame_rate, 30.0);
    assert_eq!(c.frame_count(), 60.0);
    assert_eq!(c.duration_seconds(), 2.0);
    assert_eq!(c.version.as_deref(), Some("5.7.4"));
    assert!(c.layers.is_empty());
    assert_eq!((c.exact_width, c.exact_height), (100.0, 100.0));
}

#[test]
fn a_fractional_canvas_size_is_kept_as_written() {
    // As issue_1460.json (an SVG converter's output): `width` and `height` round down, the
    // exact size is what rendering fits (D37).
    let json = br#"{"v":"5.6.6","fr":60,"ip":0,"op":1,"w":100,"h":58.84,"layers":[]}"#;
    let c = parse_json(json, &LoadOptions::default()).unwrap();
    assert_eq!((c.width, c.height), (100, 58));
    assert_eq!((c.exact_width, c.exact_height), (100.0, 58.84));
}

#[test]
fn shape_direction_is_kept_as_written() {
    // planning.md D15: `d` is stored as written; lottie-web's reading differs per shape.
    let cases: [(&str, Direction, bool, bool); 7] = [
        ("", Direction::Missing, true, false),
        (r#","d":1"#, Direction::Clockwise, false, false),
        (r#","d":2"#, Direction::Two, false, false),
        (r#","d":3"#, Direction::CounterClockwise, true, true),
        (r#","d":3.0"#, Direction::CounterClockwise, true, true),
        (r#","d":2.5"#, Direction::Other, true, false),
        (r#","d":0"#, Direction::Other, true, false),
    ];
    for (d, expected, reversed_rect, reversed) in cases {
        let json = format!(
            r#"{{"v":"5.7.4","fr":30,"ip":0,"op":60,"w":100,"h":100,"layers":[
            {{"ty":4,"ip":0,"op":60,"st":0,"ks":{{}},"shapes":[
            {{"ty":"rc","p":{{"a":0,"k":[0,0]}},"s":{{"a":0,"k":[10,10]}},"r":{{"a":0,"k":0}}{d}}}]}}]}}"#
        );
        let c = parse_json(json.as_bytes(), &LoadOptions::default()).unwrap();
        let LayerKind::Shape { shapes } = root(&c)[0].kind else {
            panic!("not a shape layer")
        };
        let ShapeKind::Rect { direction, .. } = c.shape_slice(shapes)[0].kind else {
            panic!("not a rectangle")
        };
        assert_eq!(direction, expected, "d = {d:?}");
        assert_eq!(direction.reversed_rect(), reversed_rect, "d = {d:?}");
        assert_eq!(direction.reversed(), reversed, "d = {d:?}");
    }
}

#[test]
fn escaped_and_long_keys() {
    // Keys with escapes are unescaped into an owned string rather than borrowed from the input;
    // a key longer than the inline key buffer is ignored like any unknown key.
    let json = br#"{"\u0076":"5.7.4","f\u0072":30,"ip":0,"op":60,"w":100,"h":100,
        "a_key_much_longer_than_twenty_three_bytes":1,"layers":[]}"#;
    let c = parse_json(json, &LoadOptions::default()).unwrap();
    assert_eq!(c.version.as_deref(), Some("5.7.4"));
    assert_eq!(c.frame_rate, 30.0);
}

#[test]
fn invalid_utf8_is_read_as_question_marks() {
    let opts = LoadOptions::default();
    let count = |c: &Composition| {
        c.report
            .warnings
            .iter()
            .find(|w| w.kind == WarningKind::InvalidUtf8)
            .map_or(0, |w| w.count)
    };
    // In a string that is kept, and in one that is skipped.
    let json = b"{\"nm\":\"a\xFFb\xC3\",\"zz\":\"\x80\x80\",\"fr\":30,\"ip\":0,\"op\":60,\"w\":1,\"h\":1,\"layers\":[]}";
    let c = parse_json(json, &opts).unwrap();
    assert_eq!(c.name.as_deref(), Some("a?b?"));
    // `\xFF`, `\xC3` (cut short by the quote), and each `\x80`.
    assert_eq!(count(&c), 4);
    // Outside a string it is still a syntax error, at the same byte offset as before.
    let json = b"{\"fr\":30,\xFF}";
    match parse_json(json, &opts) {
        Err(lottier_format::Error::Syntax { offset, .. }) => assert_eq!(offset, 9),
        other => panic!("expected a syntax error, got {other:?}"),
    }
    // Cut off inside a sequence at the very end.
    assert!(parse_json(b"{\"nm\":\"\xE2\x82", &opts).is_err());
}

#[test]
fn utf8_byte_order_mark_is_skipped() {
    assert_eq!(load("utf8-bom").frame_count(), 60.0);
}

#[test]
fn static_number_one_element_array_and_bare_value() {
    assert_eq!(
        fill(&load("property-static-number")).opacity,
        Property::Static(50.0)
    );
    assert_eq!(
        fill(&load("property-one-element-array")).opacity,
        Property::Static(50.0)
    );
    assert_eq!(
        fill(&load("property-bare-value")).opacity,
        Property::Static(75.0)
    );
}

#[test]
fn animated_without_a_flag_is_detected_from_k() {
    let c = load("property-no-a-flag");
    assert_eq!(track(&fill(&c).opacity).values, vec![0.0, 100.0]);
}

#[test]
fn new_keyframe_format() {
    let c = load("keyframes-new-format");
    let t = track(&root(&c)[0].transform.opacity);
    assert_eq!(t.times, vec![0.0, 30.0, 60.0]);
    assert_eq!(t.values, vec![0.0, 100.0, 0.0]);
    let Easing::Bezier(e) = t.easing[0] else {
        panic!("{:?}", t.easing[0])
    };
    assert_close(e.out_tangent.x, 0.333);
    assert_close(e.in_tangent.x, 0.667);
    assert_close(e.in_tangent.y, 1.0);
}

#[test]
fn old_keyframe_format_with_end_values() {
    let c = load("keyframes-old-format");
    let t = track(&root(&c)[0].transform.opacity);
    assert_eq!(t.times, vec![0.0, 30.0, 60.0]);
    // The last keyframe has only `t`: it takes the previous keyframe's `e`.
    assert_eq!(t.values, vec![0.0, 100.0, 0.0]);
}

#[test]
fn missing_start_value_inherits_previous_end() {
    let c = load("keyframes-old-format-inherit");
    let t = track(&root(&c)[0].transform.opacity);
    assert_eq!(t.values, vec![10.0, 20.0, 30.0]);
}

#[test]
fn hold_keyframe() {
    let c = load("keyframes-hold");
    assert_eq!(
        track(&root(&c)[0].transform.opacity).easing[0],
        Easing::Hold
    );
}

#[test]
fn scalar_easing_handles() {
    let c = load("keyframes-scalar-easing");
    let Position::Combined(p) = &root(&c)[0].transform.position else {
        panic!()
    };
    let Easing::Bezier(e) = track(p).easing[0] else {
        panic!()
    };
    assert_close(e.out_tangent.x, 0.8);
    assert_close(e.in_tangent.x, 0.2);
}

#[test]
fn per_axis_easing_handles() {
    let c = load("keyframes-per-axis-easing");
    let t = track(&root(&c)[0].transform.scale);
    let Easing::PerAxis { start, len } = t.easing[0] else {
        panic!("{:?}", t.easing[0])
    };
    assert_eq!(len, 3);
    let axes = &t.axis_easing[start as usize..(start + len) as usize];
    assert_close(axes[1].in_tangent.x, 0.2);
    assert_close(axes[2].out_tangent.x, 0.6);
    // 3D values keep their 2D part.
    assert_eq!(t.values[0], Vec2::new(0.0, 0.0));
}

#[test]
fn spatial_tangents() {
    let c = load("keyframes-spatial-tangents");
    let Position::Combined(p) = &root(&c)[0].transform.position else {
        panic!()
    };
    let t = track(p);
    assert_eq!(t.spatial.len(), 2);
    assert_eq!(t.spatial[0].out_tangent, Vec2::new(10.0, 0.0));
    assert_eq!(t.spatial[0].in_tangent, Vec2::new(0.0, -10.0));
    assert!(c.report.uses(Feature::SpatialTangents));
}

#[test]
fn unsorted_keyframes_are_sorted_with_a_warning() {
    let c = load("keyframes-unsorted");
    let t = track(&root(&c)[0].transform.opacity);
    assert_eq!(t.times, vec![0.0, 30.0]);
    assert_eq!(t.values, vec![0.0, 100.0]);
    assert!(c.report.warning(WarningKind::UnsortedKeyframes).is_some());
}

#[test]
fn split_position() {
    let c = load("position-split");
    let Position::Split { x, y } = &root(&c)[0].transform.position else {
        panic!()
    };
    assert_eq!(track(x).values, vec![0.0, 100.0]);
    assert_eq!(*y, Property::Static(40.0));
    assert!(c.report.uses(Feature::SplitPosition));
}

#[test]
fn colours_in_every_encoding() {
    assert_eq!(
        fill(&load("color-unit")).color,
        Property::Static(Color::new(0.5, 0.25, 1.0, 1.0))
    );
    let Property::Static(c) = fill(&load("color-255")).color else {
        panic!()
    };
    assert_close(c.r, 1.0);
    assert_close(c.g, 128.0 / 255.0);
    assert_close(c.a, 1.0);
    // Exporters before 4.1.9 always use 0–255, alpha included.
    let Property::Static(c) = fill(&load("color-legacy-version")).color else {
        panic!()
    };
    assert_eq!((c.r, c.g, c.a), (1.0, 0.0, 1.0));
    let Property::Static(c) = fill(&load("color-hex")).color else {
        panic!()
    };
    assert_eq!((c.r, c.g), (0.0, 1.0));
    assert_close(c.b, 128.0 / 255.0);
}

fn path(c: &Composition) -> &Property<Bezier> {
    group_items(c)
        .iter()
        .find_map(|s| match &s.kind {
            ShapeKind::Path { path, .. } => Some(path),
            _ => None,
        })
        .expect("path")
}

#[test]
fn static_bezier_path() {
    let c = load("path-static");
    let Property::Static(b) = path(&c) else {
        panic!()
    };
    let pts = c.bezier(b);
    assert!(pts.closed);
    assert_eq!(
        pts.vertices,
        &[
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0)
        ]
    );
    assert_eq!(pts.out_tangents[1], Vec2::new(0.0, 1.0));
    assert_eq!(pts.in_tangents.len(), 3);
}

#[test]
fn animated_bezier_paths_share_the_point_buffer() {
    for name in ["path-animated", "path-animated-old-format"] {
        let c = load(name);
        let t = track(path(&c));
        assert_eq!(t.values.len(), 2, "{name}");
        assert_eq!(
            c.bezier(&t.values[1]).vertices[1],
            Vec2::new(20.0, 0.0),
            "{name}"
        );
        assert_eq!(c.points.len(), 2 * 3 * 3, "{name}");
    }
}

#[test]
fn static_bezier_wrapped_in_an_array() {
    let c = load("path-static-in-array");
    let Property::Static(b) = path(&c) else {
        panic!("{:?}", path(&c))
    };
    assert_eq!(b.len, 3);
}

#[test]
fn legacy_closed_flag_on_the_shape() {
    let c = load("path-closed-legacy");
    assert!(path(&c).values()[0].closed);
}

#[test]
fn short_tangent_arrays_are_padded() {
    let c = load("path-short-tangents");
    let Property::Static(b) = path(&c) else {
        panic!()
    };
    let pts = c.bezier(b);
    assert_eq!(pts.in_tangents, &[Vec2::default(), Vec2::default()]);
    assert_eq!(pts.out_tangents, &[Vec2::new(1.0, 1.0), Vec2::default()]);
    assert!(c.report.warning(WarningKind::ShortTangents).is_some());
}

#[test]
fn linear_gradient_fill_with_opacity_stops() {
    let c = load("gradient-fill-linear");
    let ShapeKind::GradientFill(g) = &group_items(&c)[1].kind else {
        panic!()
    };
    assert_eq!(g.gradient.kind, GradientKind::Linear);
    assert_eq!(g.gradient.color_stop_count, 2);
    let Property::Static(stops) = &g.gradient.stops else {
        panic!()
    };
    let (colors, opacities) = c.gradient_stops(stops);
    assert_eq!(colors, &[0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
    assert_eq!(opacities, &[0.0, 1.0, 1.0, 0.5]);
}

#[test]
fn animated_radial_gradient_stroke() {
    let c = load("gradient-stroke-radial");
    let ShapeKind::GradientStroke(g) = &group_items(&c)[1].kind else {
        panic!()
    };
    assert_eq!(g.gradient.kind, GradientKind::Radial);
    assert_eq!(g.gradient.highlight_angle, Property::Static(45.0));
    assert_eq!(g.line.width, Property::Static(4.0));
    let t = track(&g.gradient.stops);
    let (colors, opacities) = c.gradient_stops(&t.values[1]);
    assert_eq!(colors, &[0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 0.0]);
    assert!(opacities.is_empty());
    assert!(c.report.uses(Feature::RadialGradient));
}

#[test]
fn legacy_gradient_without_colour_count() {
    let c = load("gradient-legacy-count");
    let ShapeKind::GradientFill(g) = &group_items(&c)[1].kind else {
        panic!()
    };
    let (colors, opacities) = c.gradient_stops(g.gradient.stops.static_value().unwrap());
    assert_eq!(colors.len(), 8);
    assert!(opacities.is_empty());
}

#[test]
fn rectangle_ellipse_polystar() {
    let c = load("property-static-number");
    let ShapeKind::Rect {
        size, roundness, ..
    } = &group_items(&c)[0].kind
    else {
        panic!()
    };
    assert_eq!(*size, Property::Static(Vec2::new(40.0, 20.0)));
    assert_eq!(*roundness, Property::Static(4.0));

    let c = load("shape-ellipse");
    let ShapeKind::Ellipse {
        direction, size, ..
    } = &group_items(&c)[0].kind
    else {
        panic!()
    };
    assert_eq!(*direction, Direction::CounterClockwise);
    assert!(direction.reversed());
    assert_eq!(*size, Property::Static(Vec2::new(30.0, 30.0)));

    let c = load("shape-polystar");
    let ShapeKind::Polystar(p) = &group_items(&c)[0].kind else {
        panic!()
    };
    assert_eq!(p.star_type, StarType::Star);
    assert_eq!(p.outer_radius, Property::Static(40.0));
    assert_eq!(p.inner_radius, Property::Static(20.0));
    assert_eq!(p.rotation, Property::Static(10.0));

    let c = load("shape-polygon");
    let ShapeKind::Polystar(p) = &group_items(&c)[0].kind else {
        panic!()
    };
    assert_eq!(p.star_type, StarType::Polygon);
    assert_eq!(p.points, Property::Static(6.0));
}

#[test]
fn strokes_with_dashes_and_animated_miter() {
    let c = load("shape-stroke-dashes");
    let ShapeKind::Stroke(s) = &group_items(&c)[1].kind else {
        panic!()
    };
    assert_eq!((s.line.cap, s.line.join), (LineCap::Butt, LineJoin::Miter));
    assert_eq!(s.line.miter_limit, Property::Static(10.0));
    let kinds: Vec<_> = s.line.dashes.iter().map(|d| d.kind).collect();
    assert_eq!(kinds, vec![DashKind::Dash, DashKind::Gap, DashKind::Offset]);
    assert!(c.report.uses(Feature::DashedStroke));

    let c = load("shape-stroke-ml2");
    let ShapeKind::Stroke(s) = &group_items(&c)[1].kind else {
        panic!()
    };
    assert_eq!(
        (s.line.cap, s.line.join),
        (LineCap::Square, LineJoin::Bevel)
    );
    assert_eq!(track(&s.line.miter_limit).values, vec![1.0, 8.0]);
}

#[test]
fn fill_rule() {
    assert_eq!(fill(&load("shape-fill-even-odd")).rule, FillRule::EvenOdd);
    assert_eq!(fill(&load("color-unit")).rule, FillRule::NonZero);
}

#[test]
fn modifiers() {
    let c = load("shape-trim");
    let ShapeKind::Trim(t) = &group_items(&c)[2].kind else {
        panic!()
    };
    assert_eq!(
        (t.start.clone(), t.end.clone()),
        (Property::Static(10.0), Property::Static(90.0))
    );
    assert_eq!(t.mode, TrimMode::Individually);

    let c = load("shape-round-corners");
    let ShapeKind::RoundCorners { radius } = &group_items(&c)[2].kind else {
        panic!()
    };
    assert_eq!(*radius, Property::Static(8.0));

    let c = load("shape-repeater");
    let ShapeKind::Repeater(r) = &group_items(&c)[2].kind else {
        panic!()
    };
    assert_eq!(r.copies, Property::Static(3.0));
    assert_eq!(r.composite, RepeaterComposite::Below);
    assert_eq!(r.end_opacity, Property::Static(30.0));
    assert_eq!(r.transform.rotation, Property::Static(15.0));

    let c = load("shape-merge-paths");
    let ShapeKind::MergePaths { mode } = group_items(&c)[2].kind else {
        panic!()
    };
    assert_eq!(mode, MergeMode::Intersect);

    let c = load("shape-offset-path");
    let ShapeKind::OffsetPath {
        amount,
        join,
        miter_limit,
    } = &group_items(&c)[1].kind
    else {
        panic!()
    };
    assert_eq!(
        (amount.clone(), *join),
        (Property::Static(5.0), LineJoin::Round)
    );
    assert_eq!(*miter_limit, Property::Static(4.0));

    let c = load("shape-zig-zag");
    let ShapeKind::ZigZag {
        frequency,
        amplitude,
        point_type,
    } = &group_items(&c)[1].kind
    else {
        panic!()
    };
    assert_eq!(*frequency, Property::Static(5.0));
    assert_eq!(*amplitude, Property::Static(3.0));
    assert_eq!(*point_type, Property::Static(2.0));

    let c = load("shape-pucker-bloat");
    let ShapeKind::PuckerBloat { amount } = &group_items(&c)[1].kind else {
        panic!()
    };
    assert_eq!(*amount, Property::Static(-30.0));

    let c = load("shape-twist");
    let ShapeKind::Twist { angle, center } = &group_items(&c)[1].kind else {
        panic!()
    };
    assert_eq!(*angle, Property::Static(90.0));
    assert_eq!(*center, Property::Static(Vec2::new(50.0, 50.0)));

    for (name, f) in [
        ("shape-offset-path", Feature::OffsetPath),
        ("shape-zig-zag", Feature::ZigZag),
        ("shape-pucker-bloat", Feature::PuckerBloat),
        ("shape-twist", Feature::Twist),
    ] {
        let c = load(name);
        assert!(c.report.unsupported().any(|u| u == f), "{name}");
    }
}

#[test]
fn unknown_shape_is_kept() {
    let c = load("shape-unknown");
    assert!(matches!(&group_items(&c)[1].kind, ShapeKind::Unknown { ty } if ty == "xx"));
    assert!(c.report.uses(Feature::UnknownShape));
}

#[test]
fn type_after_other_keys() {
    let c = load("shape-ty-last");
    let items = group_items(&c);
    let ShapeKind::Rect {
        roundness, size, ..
    } = &items[0].kind
    else {
        panic!()
    };
    assert_eq!(*roundness, Property::Static(4.0));
    assert_eq!(*size, Property::Static(Vec2::new(40.0, 20.0)));
    let ShapeKind::Fill(f) = &items[1].kind else {
        panic!()
    };
    assert_eq!(f.rule, FillRule::EvenOdd);
    assert_eq!(f.color, Property::Static(Color::new(0.0, 1.0, 0.0, 1.0)));
    assert!(matches!(items[2].kind, ShapeKind::Transform(_)));
}

#[test]
fn nested_groups_are_contiguous() {
    let c = load("shape-nested-groups");
    let mut items = group_items(&c);
    for _ in 0..2 {
        let ShapeKind::Group { items: inner } = items[0].kind else {
            panic!()
        };
        items = c.shape_slice(inner);
    }
    assert!(matches!(items[0].kind, ShapeKind::Rect { .. }));
    assert!(group_items(&load("shape-hidden"))[0].hidden);
}

#[test]
fn layer_types() {
    let c = load("layer-precomp");
    let LayerKind::Precomp {
        asset: Some(a),
        width,
        ..
    } = root(&c)[0].kind
    else {
        panic!()
    };
    assert_eq!(width, 100.0);
    let AssetKind::Precomp { layers, .. } = c.asset(a).unwrap().kind else {
        panic!()
    };
    assert_eq!(layers.len, 1);

    let c = load("layer-solid");
    let LayerKind::Solid {
        color,
        width,
        height,
    } = root(&c)[0].kind
    else {
        panic!()
    };
    assert_eq!((width, height), (100.0, 50.0));
    assert_close(color.b, 1.0);
    assert_close(color.r, 0.2);

    let c = load("layer-null-parent");
    assert!(matches!(root(&c)[0].kind, LayerKind::Null));
    assert_eq!(root(&c)[1].parent, Some(LayerId(0)));

    let c = load("layer-camera");
    assert!(matches!(
        &root(&c)[0].kind,
        LayerKind::Camera {
            perspective: Some(_)
        }
    ));
    assert!(root(&c)[0].transform.rotation_y.is_some());
    assert!(c.report.unsupported().any(|f| f == Feature::ThreeD));

    let c = load("layer-unknown");
    assert!(matches!(root(&c)[0].kind, LayerKind::Unknown { ty: 99 }));
    assert_eq!(
        root(&c)[0].transform.position,
        Position::Combined(Property::Static(Vec2::new(50.0, 50.0)))
    );

    let c = load("layer-3d");
    assert!(root(&c)[0].three_d);
}

#[test]
fn image_assets() {
    let c = load("layer-image-embedded");
    let LayerKind::Image { asset: Some(a) } = root(&c)[0].kind else {
        panic!()
    };
    let AssetKind::Image {
        source: AssetSource::Embedded { mime, data },
        ..
    } = &c.asset(a).unwrap().kind
    else {
        panic!()
    };
    assert_eq!(mime, "image/png");
    assert_eq!(&data[..4], b"\x89PNG");
    assert!(c.report.uses(Feature::EmbeddedImage));

    let c = load("layer-image-external");
    let LayerKind::Image { asset: Some(a) } = root(&c)[0].kind else {
        panic!()
    };
    let AssetKind::Image {
        source: AssetSource::External { dir, file },
        width,
        ..
    } = &c.asset(a).unwrap().kind
    else {
        panic!()
    };
    assert_eq!(
        (dir.as_str(), file.as_str(), *width),
        ("images/", "img_0.png", 64.0)
    );
    assert!(c.report.unsupported().any(|f| f == Feature::ExternalImage));
}

#[test]
fn audio_and_data_assets() {
    let c = load("layer-audio");
    let LayerKind::Audio { asset: Some(a) } = root(&c)[0].kind else {
        panic!()
    };
    assert!(matches!(c.asset(a).unwrap().kind, AssetKind::Sound { .. }));

    let c = load("layer-data");
    let LayerKind::Data { asset: Some(a) } = root(&c)[0].kind else {
        panic!()
    };
    assert!(matches!(
        c.asset(a).unwrap().kind,
        AssetKind::DataSource { .. }
    ));
}

#[test]
fn text_layer() {
    let c = load("layer-text");
    let LayerKind::Text(t) = &root(&c)[0].kind else {
        panic!()
    };
    assert_eq!(t.documents.len(), 2);
    assert_eq!(t.documents[1].time, 30.0);
    let d = &t.documents[0].document;
    assert_eq!(
        (d.text.as_str(), d.font.as_str(), d.size, d.justify),
        ("Hello", "Roboto-Regular", 24.0, 2)
    );
    assert_eq!(d.fill_color, Some(Color::new(1.0, 0.0, 0.0, 1.0)));
    assert_eq!(t.animators.len(), 1);
    let sel = &t.animators[0].selectors[0];
    assert_eq!(sel.end, Some(Property::Static(50.0)));
    assert_eq!(t.animators[0].style.opacity, Some(Property::Static(0.0)));
    assert_eq!(c.fonts[0].family, "Roboto");
    assert!(c.report.unsupported().any(|f| f == Feature::TextLayer));

    let c = load("layer-text-legacy-document");
    let LayerKind::Text(t) = &root(&c)[0].kind else {
        panic!()
    };
    assert_eq!(t.documents.len(), 1);
    assert_eq!(t.documents[0].document.text, "old");
}

#[test]
fn glyphs() {
    let c = load("layer-glyphs");
    assert_eq!(c.glyphs[0].character, "A");
    assert_eq!(c.glyphs[0].shapes.len, 1);
}

#[test]
fn masks() {
    let c = load("layer-masks");
    let modes: Vec<_> = root(&c)[0].masks.iter().map(|m| m.mode).collect();
    use MaskMode::*;
    assert_eq!(
        modes,
        vec![None, Add, Subtract, Intersect, Lighten, Darken, Difference]
    );
    assert!(c.report.uses(Feature::MaskExpansion));
    assert!(!c.report.uses(Feature::MaskFeather));

    let c = load("layer-mask-feather");
    assert!(root(&c)[0].masks[0].inverted);
    assert!(c.report.unsupported().any(|f| f == Feature::MaskFeather));
}

#[test]
fn legacy_closed_flag_on_the_mask() {
    // `cl` closes the path, static or keyframed; without it the path stays open.
    let c = load("mask-closed-legacy");
    let closed: Vec<_> = root(&c)[0]
        .masks
        .iter()
        .map(|m| m.path.values().iter().all(|b| b.closed))
        .collect();
    assert_eq!(closed, vec![true, false, true]);
}

#[test]
fn track_matte_old_style() {
    let c = load("matte-tt-td");
    let l = root(&c);
    assert!(l[0].is_matte_source);
    assert_eq!(
        l[1].matte,
        Some(TrackMatte {
            mode: MatteMode::Alpha,
            source: LayerId(0)
        })
    );
    assert_eq!(
        l[3].matte,
        Some(TrackMatte {
            mode: MatteMode::Luma,
            source: LayerId(2)
        })
    );
    assert!(c.report.uses(Feature::AlphaMatte) && c.report.uses(Feature::LumaMatte));
}

#[test]
fn track_matte_with_tp() {
    let c = load("matte-tp");
    let l = root(&c);
    assert_eq!(
        l[2].matte,
        Some(TrackMatte {
            mode: MatteMode::AlphaInverted,
            source: LayerId(0)
        })
    );
    assert_eq!(l[1].matte, None);
}

#[test]
fn timing() {
    let c = load("layer-time-remap");
    assert_eq!(
        track(root(&c)[0].time_remap.as_ref().unwrap()).values,
        vec![0.0, 1.0]
    );
    let c = load("layer-time-stretch");
    assert_eq!(
        (root(&c)[0].time_stretch, root(&c)[0].start_time),
        (2.0, 10.0)
    );
    assert!(c.report.uses(Feature::TimeStretch));
    assert!(root(&load("layer-auto-orient"))[0].auto_orient);
}

#[test]
fn blend_modes() {
    let c = load("layer-blend-modes");
    let modes: Vec<_> = root(&c).iter().map(|l| l.blend_mode).collect();
    assert_eq!(modes[0], BlendMode::Normal);
    assert_eq!(modes[2], BlendMode::Screen);
    assert_eq!(modes[16], BlendMode::Add);
    assert!(c.report.uses(Feature::BasicBlendMode));
    assert!(c.report.unsupported().any(|f| f == Feature::OtherBlendMode));
}

#[test]
fn effects_and_styles() {
    let c = load("layer-effects");
    let e = &root(&c)[0].effects[0];
    assert_eq!((e.ty, e.enabled), (21, true));
    assert_eq!(e.values.len(), 7);
    let color = e.values[2].value.as_ref().unwrap().static_value().unwrap();
    assert_eq!(color.as_slice(), &[1.0, 0.0, 0.0, 1.0]);
    assert!(e.values[3].value.as_ref().unwrap().is_animated());
    let inner = e.values[6].values[0].name.unwrap();
    assert_eq!(c.name_text(inner), "Inner");

    let c = load("layer-styles");
    assert_eq!(root(&c)[0].styles[0].ty, 1);
    assert!(c.report.unsupported().any(|f| f == Feature::LayerStyles));
}

#[test]
fn expressions_are_reported_not_run() {
    let c = load("expressions");
    assert_eq!(c.report.expression_count, 2);
    assert!(c.report.unsupported().any(|f| f == Feature::Expressions));
    assert_eq!(root(&c)[0].transform.rotation, Property::Static(0.0));
}

#[test]
fn markers_slots_metadata() {
    let c = load("markers");
    assert_eq!(c.markers[1].name, "loop");
    assert_eq!((c.markers[1].time, c.markers[1].duration), (30.0, 30.0));

    let c = load("slots");
    assert_eq!(c.slots[0].id, "main-color");
    let compact: String = c.slots[0].value_json.split_whitespace().collect();
    assert!(compact.contains("[0,1,0,1]"), "{compact}");
    assert_eq!(c.slot_refs[0].sid, "main-color");
    assert_eq!(c.slot_refs[0].path, "layers[0].shapes[0].it[1].c");

    let c = load("metadata");
    assert_eq!(c.metadata.generator.as_deref(), Some("Fixture Writer 1.0"));
    assert_eq!(c.metadata.author.as_deref(), Some("Lottier"));
}

#[test]
fn parent_cycles_and_missing_parents_are_dropped() {
    let c = load("parent-cycle");
    let l = root(&c);
    assert_eq!(l[0].parent, Some(LayerId(1)));
    assert_eq!(l[1].parent, None);
    assert_eq!(l[2].parent, None);
    assert_eq!(l[3].parent, None);
    for k in [
        WarningKind::ParentCycle,
        WarningKind::SelfParent,
        WarningKind::MissingParent,
    ] {
        assert!(c.report.warning(k).is_some(), "{k:?}");
    }
}

#[test]
fn precomp_cycles_are_broken() {
    let c = load("precomp-cycle");
    assert!(c.report.warning(WarningKind::PrecompCycle).is_some());
    assert!(c.report.warning(WarningKind::MissingAsset).is_some());
    let refs = c
        .layers
        .iter()
        .filter(|l| matches!(l.kind, LayerKind::Precomp { asset: Some(_), .. }))
        .count();
    assert_eq!(refs, 2);
}

/// Warnings about references name the first layer or asset they happened on, by its index in the
/// file (`null` elements count), however the parser stores the paths.
#[test]
fn reference_warnings_name_the_first_place() {
    // A few assets are searched one by one, more through an index: the same result either way.
    for extra in [0, 20] {
        reference_warnings(extra);
    }
}

fn reference_warnings(extra_assets: usize) {
    let extra: String = (0..extra_assets)
        .map(|i| format!(r#",{{"id":"x{i}","layers":[]}}"#))
        .collect();
    let json = r#"{"w":10,"h":10,"fr":30,"ip":0,"op":60,
        "assets":[
            {"id":"b","layers":[null,{"ty":3,"ks":{},"ind":7},{"ty":3,"ks":{},"ind":2},
                {"ty":3,"ks":{},"ind":7,"parent":99},{"ty":3,"ks":{},"ind":2}]},
            {"id":"a","layers":[{"ty":0,"ks":{},"refId":"b"}]},
            {"id":"b","layers":[]},
            {"id":"a","layers":[]},
            {"id":"b","layers":[]}EXTRA],
        "layers":[null,{"ty":0,"ks":{},"refId":"a","ind":1,"parent":2},
            {"ty":3,"ks":{},"ind":2,"parent":1},{"ty":0,"ks":{},"refId":"b"},
            {"ty":2,"ks":{},"refId":"a"},{"ty":0,"ks":{},"refId":"none"},
            {"ty":3,"ks":{},"tt":1,"tp":50}]}"#
        .replace("EXTRA", &extra);
    let c = parse_json(json.as_bytes(), &LoadOptions::default()).unwrap();
    let assets: Vec<_> = root(&c)
        .iter()
        .filter_map(|l| match l.kind {
            LayerKind::Precomp { asset, .. } => Some(asset.map(|a| a.0)),
            _ => None,
        })
        .collect();
    assert_eq!(assets, [Some(1), Some(0), None]);
    let got: Vec<_> = c
        .report
        .warnings
        .iter()
        .map(|w| (w.kind, w.path.as_str(), w.count))
        .collect();
    assert_eq!(
        got,
        [
            (WarningKind::DuplicateAssetId, "assets[2]", 3),
            (WarningKind::WrongAssetKind, "layers[4]", 1),
            (WarningKind::MissingAsset, "layers[5]", 1),
            (WarningKind::MissingMatte, "layers[6]", 1),
            (WarningKind::DuplicateLayerIndex, "assets[0].layers[3]", 2),
            (WarningKind::MissingParent, "assets[0].layers[3]", 1),
            (WarningKind::ParentCycle, "layers[2]", 1),
        ]
    );
}

/// Names share one buffer; each resolves to its own text, whatever its spelling.
#[test]
fn names_resolve_to_their_text() {
    let json = r#"{"v":"5.7.4","fr":30,"ip":0,"op":60,"w":100,"h":100,"layers":[
        {"ty":4,"nm":"Layer \u00e9\n","ip":0,"op":60,"st":0,"ks":{},"shapes":[
            {"ty":"gr","nm":"","mn":"ADBE Vector Group","it":[{"ty":"el","nm":7}]},
            {"ty":"fl","nm":null}]}]}"#;
    let c = parse_json(json.as_bytes(), &LoadOptions::default()).unwrap();
    let text = |n: Option<Name>| n.map(|n| c.name_text(n));
    assert_eq!(text(c.layers[0].name), Some("Layer \u{e9}\n"));
    let shapes: Vec<_> = c
        .shapes
        .iter()
        .map(|s| (text(s.name), text(s.match_name)))
        .collect();
    assert_eq!(
        shapes,
        [
            (Some("7"), None),
            (Some(""), Some("ADBE Vector Group")),
            (None, None),
        ]
    );
    assert_eq!(size_of::<Option<Name>>(), 8);
    // A name of another file is out of range here at worst: no panic.
    let other = parse_json(
        br#"{"v":"5","fr":30,"ip":0,"op":1,"w":1,"h":1,"layers":[]}"#,
        &LoadOptions::default(),
    )
    .unwrap();
    assert_eq!(other.name_text(c.shapes[1].match_name.unwrap()), "");
}
