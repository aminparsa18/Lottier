//! Malformed inputs behind the crash fixes in rlottie's history.
//!
//! Each case recreates the kind of input a fix in Samsung rlottie (MIT,
//! https://github.com/Samsung/rlottie) or Telegram's fork (LGPL-2.1,
//! https://github.com/TelegramMessenger/rlottie) guarded against. Only the commit messages and
//! the shape of the input were used; no code was taken from either project. Lottier must
//! either load the file (with warnings where something was dropped) or reject it with an
//! error, never panic or hang.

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
use lottier_format::model::{LayerKind, Property, ShapeKind};
use lottier_format::{Composition, Error, LoadOptions, WarningKind};

fn parse(json: &str) -> Result<Composition, Error> {
    parse_json(json.as_bytes(), &LoadOptions::default())
}

fn ok(json: &str) -> Composition {
    parse(json).unwrap_or_else(|e| panic!("{e}"))
}

fn rejected(json: &str) -> Error {
    match parse(json) {
        Err(e) => {
            assert!(!e.to_string().is_empty());
            e
        }
        Ok(_) => panic!("expected an error"),
    }
}

fn doc(layers: &str, extra: &str) -> String {
    format!(r#"{{"v":"5.5.2","fr":30,"ip":0,"op":60,"w":64,"h":64{extra},"layers":[{layers}]}}"#)
}

fn shape_layer(shapes: &str) -> String {
    format!(r#"{{"ty":4,"ind":1,"ip":0,"op":60,"st":0,"ks":{{}},"shapes":[{shapes}]}}"#)
}

fn first_items(c: &Composition) -> Vec<ShapeKind> {
    let LayerKind::Shape { shapes } = c.layer_slice(c.root)[0].kind else {
        panic!()
    };
    c.shape_slice(shapes)
        .iter()
        .map(|s| s.kind.clone())
        .collect()
}

/// Samsung 1cda060: precompositions that include themselves.
#[test]
fn circular_asset_references() {
    let pre = |r: &str| format!(r#"{{"ty":0,"refId":"{r}","ip":0,"op":60,"ks":{{}}}}"#);
    let c = ok(&doc(
        &pre("a"),
        &format!(r#","assets":[{{"id":"a","layers":[{}]}}]"#, pre("a")),
    ));
    assert!(c.report.warning(WarningKind::PrecompCycle).is_some());
    let c = ok(&doc(
        &pre("a"),
        &format!(
            r#","assets":[{{"id":"a","layers":[{}]}},{{"id":"b","layers":[{}]}}]"#,
            pre("b"),
            pre("a")
        ),
    ));
    assert!(c.report.warning(WarningKind::PrecompCycle).is_some());
}

/// Samsung 507ea02, 729e5d0, 8756269; Telegram 839dcab, e0ea6af: gradient stop counts that do
/// not match the data (negative, larger than the data, overflowing when multiplied by 4) and
/// odd opacity arrays.
#[test]
fn gradient_stop_counts_that_do_not_match_the_data() {
    for (p, k) in [
        ("-1", "[0,1,0,0,1,0,0,1]"),
        ("5", "[0,1,0,0]"),
        ("2147483647", "[0,1,0,0,1,0,0,1]"),
        ("9223372036854775807", "[0,1,0,0]"),
        ("2", "[0,1,0,0,1,0,0,1,0,1,0.5]"),
        ("1", "[]"),
        ("0", "[0.5]"),
    ] {
        let gf = format!(
            r#"{{"ty":"gf","t":1,"s":{{"k":[0,0]}},"e":{{"k":[1,0]}},"g":{{"p":{p},"k":{{"k":{k}}}}}}}"#
        );
        let c = ok(&doc(&shape_layer(&gf), ""));
        let ShapeKind::GradientFill(g) = &first_items(&c)[0] else {
            panic!()
        };
        let (colors, opacities) = c.gradient_stops(g.gradient.stops.static_value().unwrap());
        assert_eq!(colors.len() % 4, 0, "p={p}");
        assert_eq!(opacities.len() % 2, 0, "p={p}");
    }
    // An animated gradient whose keyframes have different lengths.
    let gf = r#"{"ty":"gf","t":1,"g":{"p":2,"k":{"a":1,"k":[{"t":0,"s":[0,1,0,0,1,0,0,1]},{"t":9,"s":[0,1]}]}}}"#;
    ok(&doc(&shape_layer(gf), ""));
}

/// Samsung 507ea02; Telegram 7bfda26, 3c280ce: properties with an empty keyframe list.
#[test]
fn empty_keyframe_lists() {
    let c = ok(&doc(
        r#"{"ty":3,"ip":0,"op":60,"ks":{"o":{"a":1,"k":[]},"p":{"a":1,"k":[]}}}"#,
        "",
    ));
    assert_eq!(c.layers[0].transform.opacity, Property::Static(0.0));
    assert!(c.report.warning(WarningKind::EmptyValue).is_some());
}

/// Samsung bf689b7, 1cb2021, 829533e: empty path data, statically and in keyframes.
#[test]
fn empty_path_data() {
    for ks in [
        r#"{"k":{"c":true,"v":[],"i":[],"o":[]}}"#,
        r#"{"k":{}}"#,
        r#"{"a":1,"k":[{"t":0,"s":[{"v":[],"i":[],"o":[]}],"e":[{"v":[[0,0]],"i":[],"o":[]}]},{"t":10}]}"#,
        r#"{"a":1,"k":[{"t":0,"s":[]},{"t":10,"s":[{}]}]}"#,
        r#"{"a":1,"k":[{"t":0},{"t":10}]}"#,
    ] {
        ok(&doc(
            &shape_layer(&format!(r#"{{"ty":"sh","ks":{ks}}}"#)),
            "",
        ));
    }
}

/// Samsung c99f5d9, 661ec7e; Telegram af81076: input that is not a Lottie animation.
#[test]
fn not_a_lottie_file() {
    for input in [
        "",
        " ",
        "null",
        "42",
        "\"lottie\"",
        "[]",
        "{}",
        "{\"v\":\"5.5.2\"}",
        "\u{0}\u{1}",
        "{\"layers\":[]}",
        "{]",
    ] {
        rejected(input);
    }
    assert!(parse_json(&[0xff, 0xfe, 0x00, 0x7b], &LoadOptions::default()).is_err());
    assert!(parse_json(b"\x1f\x8b\x08\x00", &LoadOptions::default()).is_err());
}

/// Samsung 661ec7e; Telegram c490c7a: a layer without a transform, or with a transform that is
/// not an object.
#[test]
fn layer_transform_missing_or_not_an_object() {
    let c = ok(&doc(r#"{"ty":4,"ip":0,"op":60,"shapes":[]}"#, ""));
    assert!(c.report.warning(WarningKind::MissingTransform).is_some());
    let e = rejected(&doc(r#"{"ty":4,"ip":0,"op":60,"ks":5,"shapes":[]}"#, ""));
    assert_eq!(e.path(), "layers[0].ks");
}

/// Samsung f89efa7, bf689b7; Telegram ba6b92f: a layer that is its own parent, and cycles.
#[test]
fn parent_loops() {
    let c = ok(&doc(
        r#"{"ty":3,"ind":5,"parent":5,"ip":0,"op":60,"ks":{}}"#,
        "",
    ));
    assert_eq!(c.layers[0].parent, None);
    let chain: Vec<String> = (0..50)
        .map(|i| {
            format!(
                r#"{{"ty":3,"ind":{i},"parent":{},"ip":0,"op":60,"ks":{{}}}}"#,
                (i + 1) % 50
            )
        })
        .collect();
    let c = ok(&doc(&chain.join(","), ""));
    assert_eq!(c.layers.iter().filter(|l| l.parent.is_none()).count(), 1);
}

/// Samsung 7affa78: a solid layer without its colour.
#[test]
fn solid_without_colour() {
    let c = ok(&doc(r#"{"ty":1,"ip":0,"op":60,"ks":{}}"#, ""));
    assert!(matches!(
        c.layers[0].kind,
        LayerKind::Solid { width: 0.0, .. }
    ));
}

/// Samsung 9b57e42, 1c0ae74; Telegram 5106616: empty and malformed colour strings.
#[test]
fn bad_colour_strings() {
    for sc in [
        "",
        "#",
        "#12345",
        "#gggggg",
        "123456",
        "#1234567890",
        "#ééé",
    ] {
        let c = ok(&doc(
            &format!(r#"{{"ty":1,"sc":"{sc}","sw":1,"sh":1,"ip":0,"op":60,"ks":{{}}}}"#),
            "",
        ));
        assert!(c.report.warning(WarningKind::BadColor).is_some(), "{sc:?}");
    }
}

/// Samsung 33d4fca; Telegram d369d84: groups without a transform, empty groups.
#[test]
fn groups_without_transform_or_children() {
    ok(&doc(
        &shape_layer(
            r#"{"ty":"gr","it":[]},{"ty":"gr"},{"ty":"gr","it":null},{"ty":"gr","it":[{"ty":"gr","it":[]}]}"#,
        ),
        "",
    ));
}

/// Samsung 57afe9e: a mask whose mode is missing or not a string.
#[test]
fn mask_modes() {
    let masks = r#"[{"pt":{"k":{"v":[],"i":[],"o":[]}}},{"mode":"z","pt":{"k":{"v":[],"i":[],"o":[]}}},{"mode":null}]"#;
    ok(&doc(
        &format!(r#"{{"ty":3,"ip":0,"op":60,"ks":{{}},"masksProperties":{masks}}}"#),
        "",
    ));
    let c = ok(&doc(
        r#"{"ty":3,"ip":0,"op":60,"ks":{},"masksProperties":[{"mode":7}]}"#,
        "",
    ));
    assert!(c.report.warning(WarningKind::UnknownEnumValue).is_some());
}

/// Samsung cf21f89: keyframes without easing handles.
#[test]
fn keyframes_without_easing() {
    let c = ok(&doc(
        r#"{"ty":3,"ip":0,"op":60,"ks":{"o":{"a":1,"k":[{"t":0,"s":[0]},{"t":10,"s":[100]},{"t":20,"s":[50],"o":{"x":0.5,"y":0.5}}]}}}"#,
        "",
    ));
    let t = c.layers[0].transform.opacity.track().unwrap();
    assert_eq!(t.easing[0], lottier_format::model::Easing::Linear);
}

/// Samsung 4e08acd: values of unexpected types where the old parser asserted.
#[test]
fn unexpected_types() {
    // A numeric version string is accepted, and so is an object where a generic value (here a
    // fill colour, read before the shape type is known) was expected: it is skipped with a
    // warning. Other wrong types are errors with a path.
    ok(r#"{"v":5,"fr":30,"ip":0,"op":60,"w":1,"h":1,"layers":[]}"#);
    let c = ok(&doc(&shape_layer(r#"{"ty":"fl","c":{"k":{"x":1}}}"#), ""));
    assert!(c.report.warning(WarningKind::IgnoredValue).is_some());
    for (json, path) in [
        (
            doc(r#"{"ty":"four","ip":0,"op":60,"ks":{}}"#, ""),
            "layers[0].ty",
        ),
        (
            doc(r#"{"ty":3,"ip":"zero","op":60,"ks":{}}"#, ""),
            "layers[0].ip",
        ),
        (
            doc(&shape_layer(r#"{"ty":"sh","ks":{"k":[1,2,3]}}"#), ""),
            "layers[0].shapes[0].ks.k",
        ),
        (
            r#"{"fr":30,"ip":0,"op":60,"w":1,"h":1,"layers":{}}"#.into(),
            "layers",
        ),
    ] {
        let e = rejected(&json);
        assert_eq!(e.path(), path, "{e}");
    }
}

/// Telegram 7815337: arrays with more values than the type holds.
#[test]
fn arrays_longer_than_the_value() {
    let c = ok(&doc(
        r#"{"ty":3,"ip":0,"op":60,"ks":{"p":{"k":[1,2,3,4,5,6,7,8,9]},"s":{"k":[100,100,100,100,100]}}}"#,
        "",
    ));
    assert!(
        matches!(c.layers[0].transform.position, lottier_format::model::Position::Combined(Property::Static(v)) if v.x == 1.0 && v.y == 2.0)
    );
    ok(&doc(
        &shape_layer(r#"{"ty":"fl","c":{"k":[1,0,0,1,1,1,1,1,1]}}"#),
        "",
    ));
}

/// Telegram 839dcab: a dash pattern with a single entry, and zero-length dashes
/// (Samsung fc548c1).
#[test]
fn degenerate_dash_patterns() {
    for d in [
        r#"[{"n":"d","v":{"k":5}}]"#,
        r#"[{"n":"d","v":{"k":0}},{"n":"g","v":{"k":0}}]"#,
        "[]",
        r#"[{"n":"o"}]"#,
    ] {
        ok(&doc(
            &shape_layer(&format!(
                r#"{{"ty":"st","c":{{"k":[0,0,0]}},"w":{{"k":1}},"d":{d}}}"#
            )),
            "",
        ));
    }
}

/// Telegram 53c9679: star point counts that are negative, zero or fractional.
#[test]
fn odd_star_point_counts() {
    for pt in ["-5", "0", "0.5", "3.7"] {
        ok(&doc(
            &shape_layer(&format!(
                r#"{{"ty":"sr","pt":{{"k":{pt}}},"or":{{"k":10}}}}"#
            )),
            "",
        ));
    }
}

/// Telegram 69ccd75: 3D transform keys.
#[test]
fn three_d_keys() {
    let c = ok(&doc(
        r#"{"ty":3,"ddd":1,"ip":0,"op":60,"ks":{"rx":{"k":10},"ry":{"k":20},"rz":{"k":30},"or":{"k":[1,2,3]},"p":{"k":[1,2,3]}}}"#,
        "",
    ));
    assert_eq!(c.layers[0].transform.rotation, Property::Static(30.0));
}

/// D46: which of `r` and `rz` turns a layer or a group, as lottie-web's `TransformProperty.js`:
/// `rz` with `rx` (a 3D transform), `r` without; the other one is ignored.
#[test]
fn rotation_r_or_rz() {
    let cases = [
        (r#""rz":{"k":30}"#, 0.0),
        (r#""r":{"k":10},"rz":{"k":30}"#, 10.0),
        (r#""rx":{"k":0},"rz":{"k":30}"#, 30.0),
        (r#""rx":{"k":0},"r":{"k":10},"rz":{"k":30}"#, 30.0),
        // lottie-web throws on a 3D transform without `rz`; Lottier falls back to `r`.
        (r#""rx":{"k":0},"r":{"k":10}"#, 10.0),
    ];
    for (keys, want) in cases {
        let layer = format!(r#"{{"ty":3,"ip":0,"op":60,"ks":{{{keys}}}}}"#);
        let c = ok(&doc(&layer, ""));
        assert_eq!(
            c.layers[0].transform.rotation,
            Property::Static(want),
            "layer {keys}"
        );

        let group = format!(r#"{{"ty":"gr","it":[{{"ty":"tr",{keys}}}]}}"#);
        let c = ok(&doc(&shape_layer(&group), ""));
        let ShapeKind::Group { items } = first_items(&c)[0] else {
            panic!()
        };
        let ShapeKind::Transform(t) = &c.shape_slice(items)[0].kind else {
            panic!()
        };
        assert_eq!(t.rotation, Property::Static(want), "group {keys}");
    }
}

/// Found by comparing the two parsers (planning-parser.md, B2): a legacy text document (`t.d`
/// without `k`) with a key Lottier does not read left that key's value unread, so the next key
/// failed with a syntax error.
#[test]
fn legacy_text_document_with_unknown_keys() {
    let layer = r#"{"ty":5,"ind":1,"ip":0,"op":30,"st":0,"ks":{},"t":{"d":{"t":"Hi","xyz":[1,{"a":2}],"s":12,"q":null}}}"#;
    let c = ok(&doc(layer, ""));
    let LayerKind::Text(t) = &c.layers[0].kind else {
        panic!("not a text layer");
    };
    assert_eq!(t.documents.len(), 1);
    assert_eq!(t.documents[0].document.text, "Hi");
    assert_eq!(t.documents[0].document.size, 12.0);
}
