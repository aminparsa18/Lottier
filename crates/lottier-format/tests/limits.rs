//! Every `LoadOptions` limit, and the checks on numbers that could break later stages.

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
use lottier_format::{Error, Limit, LoadOptions};

fn doc(layers: &str, extra: &str) -> String {
    format!(r#"{{"v":"5.7.4","fr":30,"ip":0,"op":60,"w":100,"h":100{extra},"layers":[{layers}]}}"#)
}

fn shape_layer(shapes: &str) -> String {
    format!(r#"{{"ty":4,"ind":1,"ip":0,"op":60,"st":0,"ks":{{}},"shapes":[{shapes}]}}"#)
}

fn repeat(item: &str, n: usize) -> String {
    vec![item; n].join(",")
}

/// Parses with `options` changed by `set`, expecting the given limit to be hit.
fn expect_limit(json: &str, set: impl Fn(&mut LoadOptions), limit: Limit) {
    let mut o = LoadOptions::default();
    set(&mut o);
    match parse_json(json.as_bytes(), &o) {
        Err(Error::LimitExceeded { limit: l, max, .. }) => {
            assert_eq!(l, limit);
            assert_eq!(max, limit.max(&o));
        }
        Err(e) => panic!("expected {limit:?}, got {e}"),
        Ok(_) => panic!("expected {limit:?}, got a composition"),
    }
}

/// Parses with `options` changed by `set`, expecting success.
fn expect_ok(json: &str, set: impl Fn(&mut LoadOptions)) {
    let mut o = LoadOptions::default();
    set(&mut o);
    if let Err(e) = parse_json(json.as_bytes(), &o) {
        panic!("{e}");
    }
}

fn expect_invalid(json: &str, needle: &str) -> Error {
    match parse_json(json.as_bytes(), &LoadOptions::default()) {
        Err(e @ Error::Invalid { .. }) => {
            assert!(e.to_string().contains(needle), "{e}");
            e
        }
        other => panic!("expected invalid ({needle}), got {other:?}"),
    }
}

const NULL_LAYER: &str = r#"{"ty":3,"ip":0,"op":60,"ks":{}}"#;
const RECT: &str = r#"{"ty":"rc","p":{"k":[0,0]},"s":{"k":[1,1]}}"#;

#[test]
fn input_bytes() {
    let json = doc("", "");
    expect_limit(
        &json,
        |o| o.max_input_bytes = json.len() - 1,
        Limit::InputBytes,
    );
    expect_ok(&json, |o| o.max_input_bytes = json.len());
}

#[test]
fn layers_including_precomposition_layers() {
    let json = doc(
        &repeat(NULL_LAYER, 3),
        &format!(r#","assets":[{{"id":"a","layers":[{NULL_LAYER}]}}]"#),
    );
    expect_limit(&json, |o| o.max_layers = 3, Limit::Layers);
    expect_ok(&json, |o| o.max_layers = 4);
}

#[test]
fn shapes_including_nested_items() {
    let json = doc(
        &shape_layer(&format!(r#"{{"ty":"gr","it":[{}]}}"#, repeat(RECT, 4))),
        "",
    );
    expect_limit(&json, |o| o.max_shapes = 4, Limit::Shapes);
    expect_ok(&json, |o| o.max_shapes = 5);
}

#[test]
fn keyframes() {
    let kf = r#"{"t":0,"s":[1]}"#;
    let json = doc(
        &format!(
            r#"{{"ty":3,"ip":0,"op":60,"ks":{{"o":{{"a":1,"k":[{}]}}}}}}"#,
            repeat(kf, 5)
        ),
        "",
    );
    expect_limit(&json, |o| o.max_keyframes = 4, Limit::Keyframes);
    expect_ok(&json, |o| o.max_keyframes = 5);
}

#[test]
fn path_points_counted_while_reading_arrays() {
    let pts = repeat("[0,0]", 10);
    let path =
        format!(r#"{{"ty":"sh","ks":{{"k":{{"c":true,"v":[{pts}],"i":[{pts}],"o":[{pts}]}}}}}}"#);
    let json = doc(&shape_layer(&path), "");
    expect_limit(&json, |o| o.max_path_points = 9, Limit::PathPoints);
    expect_ok(&json, |o| o.max_path_points = 10);
    // A huge tangent array alone is stopped too, before it is stored.
    let path = format!(
        r#"{{"ty":"sh","ks":{{"k":{{"v":[[0,0]],"i":[{}]}}}}}}"#,
        repeat("[0,0]", 50)
    );
    expect_limit(
        &doc(&shape_layer(&path), ""),
        |o| o.max_path_points = 20,
        Limit::PathPoints,
    );
}

#[test]
fn masks() {
    let mask = r#"{"mode":"a","pt":{"k":{"v":[],"i":[],"o":[]}}}"#;
    let json = doc(
        &format!(
            r#"{{"ty":3,"ip":0,"op":60,"ks":{{}},"masksProperties":[{}]}}"#,
            repeat(mask, 3)
        ),
        "",
    );
    expect_limit(&json, |o| o.max_masks = 2, Limit::Masks);
    expect_ok(&json, |o| o.max_masks = 3);
}

#[test]
fn effects_and_parameters() {
    let ef = r#"{"ty":21,"ef":[{"ty":0,"v":{"k":1}},{"ty":0,"v":{"k":2}}]}"#;
    let json = doc(
        &format!(r#"{{"ty":3,"ip":0,"op":60,"ks":{{}},"ef":[{ef}]}}"#),
        "",
    );
    expect_limit(&json, |o| o.max_effects = 2, Limit::Effects);
    expect_ok(&json, |o| o.max_effects = 3);
}

fn precomp_chain(n: usize) -> String {
    let mut assets = Vec::new();
    for i in 0..n {
        let inner = if i + 1 < n {
            format!(
                r#"{{"ty":0,"refId":"a{}","ip":0,"op":60,"ks":{{}}}}"#,
                i + 1
            )
        } else {
            NULL_LAYER.to_string()
        };
        assets.push(format!(r#"{{"id":"a{i}","layers":[{inner}]}}"#));
    }
    doc(
        r#"{"ty":0,"refId":"a0","ip":0,"op":60,"ks":{}}"#,
        &format!(r#","assets":[{}]"#, assets.join(",")),
    )
}

#[test]
fn precomposition_depth() {
    let json = precomp_chain(5);
    expect_limit(&json, |o| o.max_precomp_depth = 4, Limit::PrecompDepth);
    expect_ok(&json, |o| o.max_precomp_depth = 5);
}

#[test]
fn precomposition_instances_fan_out() {
    // Each level uses the next one 4 times: 4^9 instances from a few hundred bytes.
    let mut assets = Vec::new();
    for i in 0..9 {
        let r = format!(
            r#"{{"ty":0,"refId":"a{}","ip":0,"op":60,"ks":{{}}}}"#,
            i + 1
        );
        assets.push(format!(r#"{{"id":"a{i}","layers":[{}]}}"#, repeat(&r, 4)));
    }
    assets.push(format!(r#"{{"id":"a9","layers":[{NULL_LAYER}]}}"#));
    let json = doc(
        r#"{"ty":0,"refId":"a0","ip":0,"op":60,"ks":{}}"#,
        &format!(r#","assets":[{}]"#, assets.join(",")),
    );
    expect_limit(&json, |_| {}, Limit::PrecompInstances);
    expect_ok(&json, |o| o.max_precomp_instances = 1 << 20);
}

#[test]
fn nesting_depth() {
    let mut g = RECT.to_string();
    for _ in 0..6 {
        g = format!(r#"{{"ty":"gr","it":[{g}]}}"#);
    }
    let json = doc(&shape_layer(&g), "");
    expect_limit(&json, |o| o.max_nesting_depth = 5, Limit::NestingDepth);
    expect_ok(&json, |o| o.max_nesting_depth = 6);
}

#[test]
fn deep_json_nesting_never_overflows_the_stack() {
    let deep = format!("{}1{}", "[".repeat(100_000), "]".repeat(100_000));
    // Where the parser descends, the reader's depth limit (127 levels) stops it.
    let json = format!(r#"{{"fr":{deep},"ip":0,"op":60,"w":1,"h":1,"layers":[]}}"#);
    let e = parse_json(json.as_bytes(), &LoadOptions::default()).unwrap_err();
    assert!(
        matches!(e, Error::Syntax { .. }) && e.to_string().contains("recursion"),
        "{e}"
    );
    // Unknown keys are skipped without recursion, however deep.
    let json = doc("", &format!(r#","deep":{deep}"#));
    parse_json(json.as_bytes(), &LoadOptions::default()).unwrap();
}

#[test]
fn canvas_size() {
    let json = r#"{"fr":30,"ip":0,"op":60,"w":2000,"h":100,"layers":[]}"#;
    expect_limit(json, |o| o.max_canvas_size = 1999, Limit::CanvasSize);
    expect_ok(json, |o| o.max_canvas_size = 2000);
}

#[test]
fn repeater_copies_compound() {
    let rp = |c: u32| format!(r#"{{"ty":"rp","c":{{"k":{c}}},"o":{{"k":0}},"tr":{{}}}}"#);
    // Stacked: 10 x 10 x 10.
    let json = doc(
        &shape_layer(&format!(
            r#"{{"ty":"gr","it":[{RECT},{},{},{}]}}"#,
            rp(10),
            rp(10),
            rp(10)
        )),
        "",
    );
    expect_limit(
        &json,
        |o| o.max_repeater_copies = 999,
        Limit::RepeaterCopies,
    );
    expect_ok(&json, |o| o.max_repeater_copies = 1000);
    // Nested: a group with 20 copies, repeated 50 times outside.
    let inner = format!(r#"{{"ty":"gr","it":[{RECT},{}]}}"#, rp(20));
    let json = doc(&shape_layer(&format!("{inner},{}", rp(50))), "");
    expect_limit(
        &json,
        |o| o.max_repeater_copies = 999,
        Limit::RepeaterCopies,
    );
    // Animated copies count at their largest keyframe value.
    let anim = r#"{"ty":"rp","c":{"a":1,"k":[{"t":0,"s":[0]},{"t":10,"s":[5000.5]}]},"tr":{}}"#;
    expect_limit(
        &doc(&shape_layer(&format!("{RECT},{anim}")), ""),
        |o| o.max_repeater_copies = 5000,
        Limit::RepeaterCopies,
    );
}

#[test]
fn dash_segments() {
    let d = r#"{"n":"d","v":{"k":1}}"#;
    let st = format!(
        r#"{{"ty":"st","c":{{"k":[0,0,0]}},"o":{{"k":100}},"w":{{"k":1}},"d":[{}]}}"#,
        repeat(d, 5)
    );
    let json = doc(&shape_layer(&st), "");
    expect_limit(&json, |o| o.max_dash_segments = 4, Limit::DashSegments);
    expect_ok(&json, |o| o.max_dash_segments = 5);
}

#[test]
fn gradient_stops() {
    let stops = repeat("0.5", 4 * 3);
    let gf = format!(
        r#"{{"ty":"gf","t":1,"s":{{"k":[0,0]}},"e":{{"k":[1,0]}},"g":{{"p":3,"k":{{"k":[{stops}]}}}}}}"#
    );
    let json = doc(&shape_layer(&gf), "");
    expect_limit(&json, |o| o.max_gradient_stops = 2, Limit::GradientStops);
    expect_ok(&json, |o| o.max_gradient_stops = 3);
}

#[test]
fn polystar_points() {
    // Telegram's rlottie fix 53c9679: a huge point count used as an allocation size.
    let sr = |pt: &str| {
        format!(r#"{{"ty":"sr","sy":1,"p":{{"k":[0,0]}},"pt":{{"k":{pt}}},"or":{{"k":10}}}}"#)
    };
    expect_limit(
        &doc(&shape_layer(&sr("1e38")), ""),
        |_| {},
        Limit::PolystarPoints,
    );
    expect_limit(
        &doc(&shape_layer(&sr("10001")), ""),
        |_| {},
        Limit::PolystarPoints,
    );
    expect_ok(&doc(&shape_layer(&sr("10000")), ""), |_| {});
}

#[test]
fn frame_rate_and_durations() {
    expect_invalid(
        r#"{"fr":0,"ip":0,"op":60,"w":1,"h":1,"layers":[]}"#,
        "frame rate",
    );
    expect_invalid(
        r#"{"fr":-30,"ip":0,"op":60,"w":1,"h":1,"layers":[]}"#,
        "frame rate",
    );
    expect_invalid(
        r#"{"fr":30,"ip":10,"op":5,"w":1,"h":1,"layers":[]}"#,
        "out point",
    );
    expect_invalid(
        r#"{"fr":30,"ip":0,"op":60,"w":-5,"h":1,"layers":[]}"#,
        "negative canvas",
    );
    // A zero-length animation is allowed.
    expect_ok(r#"{"fr":30,"ip":5,"op":5,"w":1,"h":1,"layers":[]}"#, |_| {});
}

#[test]
fn numbers_that_do_not_fit_f32_are_rejected() {
    expect_invalid(
        r#"{"fr":1e39,"ip":0,"op":60,"w":1,"h":1,"layers":[]}"#,
        "out of range",
    );
    let json = doc(r#"{"ty":3,"ip":0,"op":60,"ks":{"p":{"k":[1e300,0]}}}"#, "");
    let e = expect_invalid(&json, "out of range");
    assert_eq!(e.path(), "layers[0].ks.p.k[0]");
    // JSON itself has no NaN or infinity.
    assert!(matches!(
        parse_json(
            br#"{"fr":NaN,"ip":0,"op":60,"w":1,"h":1,"layers":[]}"#,
            &LoadOptions::default()
        ),
        Err(Error::Syntax { .. })
    ));
}

#[test]
fn missing_required_fields() {
    for (json, field) in [
        (r#"{"ip":0,"op":60,"w":1,"h":1,"layers":[]}"#, "fr"),
        (r#"{"fr":30,"ip":0,"w":1,"h":1,"layers":[]}"#, "op"),
        (r#"{"fr":30,"ip":0,"op":60,"h":1,"layers":[]}"#, "`w`"),
        (r#"{"fr":30,"ip":0,"op":60,"w":1,"h":1}"#, "layers"),
    ] {
        expect_invalid(json, field);
    }
}

#[test]
fn errors_carry_offset_and_path() {
    let json = "{\"fr\":30,\"ip\":0,\"op\":60,\"w\":1,\"h\":1,\n\"layers\":[{\"ty\":4,\"ks\":{},\"shapes\":[{\"ty\":\"fl\",\"c\":{\"k\":true}}]}]}";
    let e = parse_json(json.as_bytes(), &LoadOptions::default()).unwrap_err();
    assert_eq!(e.path(), "layers[0].shapes[0].c.k");
    let at = e.offset().unwrap();
    assert!(
        (json.find("true").unwrap()..=json.find("true").unwrap() + 4).contains(&at),
        "{at}: {e}"
    );

    let e = parse_json(b"{\"fr\":30,\n  \"layers\": [}", &LoadOptions::default()).unwrap_err();
    assert!(matches!(e, Error::Syntax { offset: 23, .. }), "{e:?}");
    assert_eq!(e.path(), "layers[0]");
    assert!(e.to_string().contains("at byte 23"), "{e}");

    let mut o = LoadOptions::default();
    o.max_layers = 1;
    let e = parse_json(doc(&repeat(NULL_LAYER, 2), "").as_bytes(), &o).unwrap_err();
    assert_eq!(e.path(), "layers[1]");
    assert!(e.offset().is_some());
}
