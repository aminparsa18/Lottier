//! Denial-of-service regression cases for the parser.
//!
//! Ported from tlottie's `src/tests/dos.rs` (https://github.com/dkaraush/tlottie, MIT,
//! copyright dkaraush): the cases that attack parsing and model building rather than
//! rendering. The JSON generators follow tlottie's; sizes are adjusted so debug builds stay
//! fast. tlottie checks a memory budget with a counting allocator; Lottier keeps `unsafe` out
//! of this crate, so these tests check time, the result, and the size of the shared buffers
//! instead. Credited in THIRD_PARTY.md.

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
use std::time::{Duration, Instant};

use lottier_format::model::LayerKind;
use lottier_format::{Composition, Error, Limit, LoadOptions};

/// Generous for debug builds; a regression to super-linear work blows far past it.
const BUDGET: Duration = Duration::from_secs(10);

/// Parses within the time budget. Success or a limit error are both fine.
fn bounded(json: &str) -> Option<Composition> {
    bounded_with(json, &LoadOptions::default())
}

fn bounded_with(json: &str, o: &LoadOptions) -> Option<Composition> {
    let start = Instant::now();
    let r = parse_json(json.as_bytes(), o);
    let took = start.elapsed();
    assert!(took < BUDGET, "parsing took {took:?}");
    match r {
        Ok(c) => Some(c),
        Err(Error::LimitExceeded { .. }) => None,
        Err(e) => panic!("unexpected error: {e}"),
    }
}

fn expect_limit(json: &str, limit: Limit) {
    match parse_json(json.as_bytes(), &LoadOptions::default()) {
        Err(Error::LimitExceeded { limit: l, .. }) => assert_eq!(l, limit),
        Err(e) => panic!("expected {limit:?}, got {e}"),
        Ok(_) => panic!("expected {limit:?}, got a composition"),
    }
}

const HEAD: &str = r#""v":"5.5.0","w":64,"h":64,"fr":60,"ip":0,"op":60"#;

fn unknown_field_junk(fields: usize) -> String {
    (0..fields).map(|j| format!(r#","u{j}":1"#)).collect()
}

#[test]
fn precomp_reference_fan_out_is_rejected() {
    // Asset "a" holds four precomp layers that each reference "a" again; a naive walk
    // instantiates ~4^16 layers. Lottier drops the self references (cycles).
    let c = bounded(&format!(
        r#"{{{HEAD},"layers":[{{"ty":0,"refId":"a","ip":0,"op":1000,"st":0,"ks":{{}}}}],
        "assets":[{{"id":"a","layers":[
          {{"ty":0,"refId":"a","ip":0,"op":1000,"st":0,"ks":{{}}}},
          {{"ty":0,"refId":"a","ip":0,"op":1000,"st":0,"ks":{{}}}},
          {{"ty":0,"refId":"a","ip":0,"op":1000,"st":0,"ks":{{}}}},
          {{"ty":0,"refId":"a","ip":0,"op":1000,"st":0,"ks":{{}}}}]}}]}}"#
    ))
    .unwrap();
    assert!(c.layer_slice(c.root).len() == 1);
}

#[test]
fn compounding_repeaters_are_rejected() {
    // Three stacked 64-copy repeaters: 64^3 copies of one rect.
    expect_limit(
        &format!(
            r#"{{{HEAD},"layers":[{{"ty":4,"ind":0,"ip":0,"op":60,"st":0,"ks":{{}},"shapes":[
          {{"ty":"gr","it":[
            {{"ty":"rc","p":{{"a":0,"k":[0,0]}},"s":{{"a":0,"k":[10,10]}},"r":{{"a":0,"k":0}}}},
            {{"ty":"rp","c":{{"a":0,"k":64}},"o":{{"a":0,"k":0}},"tr":{{}}}},
            {{"ty":"rp","c":{{"a":0,"k":64}},"o":{{"a":0,"k":0}},"tr":{{}}}},
            {{"ty":"rp","c":{{"a":0,"k":64}},"o":{{"a":0,"k":0}},"tr":{{}}}},
            {{"ty":"tr"}}]}}]}}]}}"#
        ),
        Limit::RepeaterCopies,
    );
}

#[test]
fn animated_repeater_product_is_rejected() {
    // Zero copies at frame 0 but 64 at frame 1: the check uses every keyframe, not frame 0.
    let rp = r#"{"ty":"rp","c":{"a":1,"k":[{"t":0,"s":[0],"h":1},{"t":1,"s":[64]}]},"o":{"a":0,"k":0},"tr":{}}"#;
    let rps = [rp; 5].join(",");
    expect_limit(
        &format!(
            r#"{{{HEAD},"layers":[{{"ty":4,"ip":0,"op":60,"ks":{{}},"shapes":[{{"ty":"gr","it":[{{"ty":"el","s":{{"k":[1,1]}},"p":{{"k":[0,0]}}}},{rps}]}}]}}]}}"#
        ),
        Limit::RepeaterCopies,
    );
}

#[test]
fn deep_parent_chain_stays_bounded() {
    let n = 5_000;
    let layers: Vec<String> = (0..n)
        .map(|i| {
            let parent = if i + 1 < n {
                format!(r#","parent":{}"#, i + 1)
            } else {
                String::new()
            };
            format!(r#"{{"ty":3,"ind":{i}{parent},"ip":0,"op":60,"st":0,"ks":{{}}}}"#)
        })
        .collect();
    let c = bounded(&format!(r#"{{{HEAD},"layers":[{}]}}"#, layers.join(","))).unwrap();
    assert!(c.layers.iter().take(n - 1).all(|l| l.parent.is_some()));
}

#[test]
fn many_layers_parented_to_a_cycle_stay_bounded() {
    // Every layer points into one long cycle; cycle detection must stay linear.
    let n = 5_000;
    let layers: Vec<String> = (0..n)
        .map(|i| {
            format!(
                r#"{{"ty":3,"ind":{i},"parent":{},"ip":0,"op":60,"ks":{{}}}}"#,
                (i + 1) % n
            )
        })
        .collect();
    bounded(&format!(r#"{{{HEAD},"layers":[{}]}}"#, layers.join(","))).unwrap();
}

#[test]
fn keyframe_value_inheritance_does_not_copy_paths() {
    // Old-format keyframes without `s` inherit the previous `e`. With a big path in `e`,
    // copying it per keyframe would multiply memory; ranges into the point buffer do not.
    let verts: String = (0..2_000)
        .map(|i| format!("[{i},0]"))
        .collect::<Vec<_>>()
        .join(",");
    let mut kfs = format!(
        r#"{{"t":0,"s":[{{"v":[[0,0]],"i":[[0,0]],"o":[[0,0]]}}],"e":[{{"v":[{verts}],"c":true}}]}}"#
    );
    for t in 1..20_000 {
        kfs.push_str(&format!(r#",{{"t":{t}}}"#));
    }
    let json = format!(
        r#"{{{HEAD},"layers":[{{"ty":4,"ip":0,"op":60,"ks":{{}},"shapes":[{{"ty":"sh","ks":{{"a":1,"k":[{kfs}]}}}}]}}]}}"#
    );
    let c = bounded(&json).unwrap();
    assert!(c.points.len() <= 3 * (2_000 + 1), "{}", c.points.len());
}

#[test]
fn gradient_keyframe_inheritance_does_not_copy_stops() {
    let stops: String = vec!["0.5"; 4_000].join(",");
    let mut kfs = format!(r#"{{"t":0,"s":[0,1,0,0],"e":[{stops}]}}"#);
    for t in 1..20_000 {
        kfs.push_str(&format!(r#",{{"t":{t}}}"#));
    }
    let json = format!(
        r#"{{{HEAD},"layers":[{{"ty":4,"ip":0,"op":60,"ks":{{}},"shapes":[{{"ty":"gf","t":1,"g":{{"p":1,"k":{{"a":1,"k":[{kfs}]}}}}}}]}}]}}"#
    );
    let c = bounded(&json).unwrap();
    assert!(c.gradient_data.len() <= 4_004);
}

fn nested_shape_groups_json(depth: usize) -> String {
    let mut group = r#"{"ty":"fl","c":{"a":0,"k":[1,0,0,1]},"o":{"a":0,"k":100}}"#.to_string();
    for _ in 0..depth {
        group = format!(r#"{{"ty":"gr","it":[{group}]}}"#);
    }
    format!(
        r#"{{{HEAD},"layers":[{{"ty":4,"ind":0,"ip":0,"op":60,"st":0,"ks":{{}},"shapes":[{group}]}}]}}"#
    )
}

#[test]
fn shape_group_nesting_at_the_limit_stays_on_the_stack() {
    // Run on a thread with a small stack, as tlottie does, to catch deep recursion. Debug builds
    // use several times more stack per level (measured at 60 nested groups: about 240-290 KB in
    // release, 860 KB-1 MB in debug), so they get 2 MB; release keeps 1 MB.
    let stack = if cfg!(debug_assertions) {
        2 << 20
    } else {
        1 << 20
    };
    let at_limit = nested_shape_groups_json(LoadOptions::default().max_nesting_depth);
    let beyond = nested_shape_groups_json(10_000);
    std::thread::Builder::new()
        .stack_size(stack)
        .spawn(move || {
            // Reaches the reader's JSON depth limit (127) before Lottier's nesting limit.
            let r = parse_json(at_limit.as_bytes(), &LoadOptions::default());
            assert!(
                r.is_ok()
                    || matches!(
                        r,
                        Err(Error::Syntax { .. }) | Err(Error::LimitExceeded { .. })
                    )
            );
            let r = parse_json(beyond.as_bytes(), &LoadOptions::default());
            assert!(matches!(
                r,
                Err(Error::Syntax { .. }) | Err(Error::LimitExceeded { .. })
            ));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn shape_nesting_limit() {
    let mut o = LoadOptions::default();
    o.max_nesting_depth = 20;
    assert!(matches!(
        parse_json(nested_shape_groups_json(21).as_bytes(), &o),
        Err(Error::LimitExceeded {
            limit: Limit::NestingDepth,
            ..
        })
    ));
    bounded_with(&nested_shape_groups_json(20), &o).unwrap();
}

#[test]
fn delayed_type_dispatch_stays_linear() {
    // `ty` after the other keys, with many unknown keys: no buffering, no re-parsing.
    let items: Vec<String> = (0..20_000)
        .map(|_| format!(r#"{{"ty":"tr"{}}}"#, unknown_field_junk(10)))
        .collect();
    let json = format!(
        r#"{{{HEAD},"layers":[{{"ty":4,"ind":0,"ip":0,"op":60,"st":0,"ks":{{}},"shapes":[{{"it":[{}],"ty":"gr"}}]}}]}}"#,
        items.join(",")
    );
    bounded(&json).unwrap();
    let json = format!(
        r#"{{{HEAD},"layers":[{{"shapes":[{}],"ty":4,"ind":0,"ip":0,"op":60,"st":0,"ks":{{}}}}]}}"#,
        items.join(",")
    );
    bounded(&json).unwrap();
    let layers: Vec<String> = (0..5_000)
        .map(|i| {
            format!(
                r#"{{"ty":4,"ind":{i},"ip":0,"op":60,"st":0,"ks":{{}},"shapes":[] {}}}"#,
                unknown_field_junk(20)
            )
        })
        .collect();
    let json = format!(
        r#"{{{HEAD},"layers":[{{"ty":0,"refId":"a","ip":0,"op":60,"st":0,"ks":{{}}}}],"assets":[{{"id":"a","layers":[{}]}}]}}"#,
        layers.join(",")
    );
    bounded(&json).unwrap();
}

#[test]
fn duplicate_shape_arrays_do_not_bypass_the_shape_budget() {
    let rects = vec![r#"{"ty":"rc","s":{"k":[1,1]},"p":{"k":[0,0]}}"#; 600].join(",");
    let json = format!(
        r#"{{{HEAD},"layers":[{{"ty":4,"ip":0,"op":60,"ks":{{}},"shapes":[{rects}],"shapes":[{rects}]}}]}}"#
    );
    let mut o = LoadOptions::default();
    o.max_shapes = 1_000;
    assert!(matches!(
        parse_json(json.as_bytes(), &o),
        Err(Error::LimitExceeded {
            limit: Limit::Shapes,
            ..
        })
    ));
}

#[test]
fn duplicate_keys_stay_bounded() {
    // Repeated keys are each read once (the last wins); work stays linear in the input.
    let pts = vec!["[0,0]"; 200].join(",");
    let ks = format!(r#""ks":{{"k":{{"v":[{pts}],"v":[{pts}],"i":[{pts}],"o":[{pts}]}}}}"#);
    let path = format!(r#"{{"ty":"sh",{}}}"#, vec![ks.as_str(); 200].join(","));
    let json = format!(
        r#"{{{HEAD},"layers":[{{"ty":4,"ip":0,"op":60,"ks":{{}},"ks":{{}},"shapes":[{path}]}}]}}"#
    );
    let c = bounded(&json).unwrap();
    assert!(c.points.len() <= 200 * 600);
    let k = vec![r#""k":[{"t":0,"s":[1]},{"t":1,"s":[2]}]"#; 5_000].join(",");
    let json =
        format!(r#"{{{HEAD},"layers":[{{"ty":3,"ip":0,"op":60,"ks":{{"o":{{"a":1,{k}}}}}}}]}}"#);
    bounded(&json).unwrap();
}

#[test]
fn many_minimal_masks_stay_bounded() {
    let masks =
        vec![r#"{"mode":"a","pt":{"a":0,"k":{"c":false,"v":[[0,0]],"i":[],"o":[]}}}"#; 9_000]
            .join(",");
    let json = format!(
        r#"{{{HEAD},"layers":[{{"masksProperties":[{masks}],"hasMask":true,"ty":4,"ind":0,"ip":0,"op":60,"st":0,"ks":{{}},"shapes":[]}}]}}"#
    );
    let c = bounded(&json).unwrap();
    assert_eq!(c.layers[0].masks.len(), 9_000);
}

#[test]
fn static_path_tangent_padding_is_bounded_by_the_point_limit() {
    // Only `v` given: tangents are padded to 3x the vertices. The point limit bounds it.
    let verts = vec!["[0,0]"; 300_000].join(",");
    let json = format!(
        r#"{{{HEAD},"layers":[{{"ty":4,"ind":0,"ip":0,"op":60,"st":0,"ks":{{}},"shapes":[{{"ty":"sh","ks":{{"a":0,"k":{{"c":true,"v":[{verts}]}}}}}}]}}]}}"#
    );
    let c = bounded(&json).unwrap();
    assert_eq!(c.points.len(), 900_000);
    let mut o = LoadOptions::default();
    o.max_path_points = 100_000;
    assert!(matches!(
        parse_json(json.as_bytes(), &o),
        Err(Error::LimitExceeded {
            limit: Limit::PathPoints,
            ..
        })
    ));
}

#[test]
fn long_array_tails_are_skipped_without_storing() {
    // Easing handle, position and colour arrays with huge tails: read, not stored.
    let tail = vec!["0.5"; 1_000_000].join(",");
    let json = format!(
        r#"{{{HEAD},"layers":[{{"ty":4,"ind":0,"ip":0,"op":60,"st":0,"ks":{{"p":{{"s":false,"k":[1,2,{tail}]}}}},"shapes":[{{"ty":"rc","p":{{"a":1,"k":[{{"t":0,"s":[32,32],"e":[33,33],"o":{{"x":[{tail}],"y":0.5}},"i":{{"x":0.5,"y":0.5}}}},{{"t":1,"s":[33,33]}}]}}}},{{"ty":"fl","c":{{"k":[1,0,0,{tail}]}}}}]}}]}}"#
    );
    let c = bounded(&json).unwrap();
    assert!(c.points.is_empty());
}

#[test]
fn unknown_top_level_flood_is_skipped() {
    // tlottie: a top-level table nobody asked for (`fitz`) allocated per entry.
    let fitz = vec![r#"{"o":0}"#; 1_000_000].join(",");
    bounded(&format!(r#"{{{HEAD},"fitz":[{fitz}],"layers":[]}}"#)).unwrap();
}

#[test]
fn oversized_gradient_stop_tables_are_rejected() {
    let stops = vec!["0.5"; 4 * 2_000].join(",");
    expect_limit(
        &format!(
            r#"{{{HEAD},"layers":[{{"ty":4,"ip":0,"op":60,"ks":{{}},"shapes":[{{"ty":"gf","t":1,"g":{{"p":2000,"k":{{"k":[{stops}]}}}}}}]}}]}}"#
        ),
        Limit::GradientStops,
    );
}

#[test]
fn unsorted_keyframes_stay_bounded() {
    let mut kfs = String::from(r#"{"t":-1,"s":[100]},{"t":0,"s":[100]}"#);
    for _ in 0..100_000 {
        kfs.push_str(r#",{"t":-1,"s":[100]}"#);
    }
    kfs.push_str(r#",{"t":1000000,"s":[100]}"#);
    let refs: Vec<String> = (0..200)
        .map(|i| format!(r#"{{"ty":0,"ind":{i},"refId":"p","ip":0,"op":60,"st":0,"ks":{{}}}}"#))
        .collect();
    let json = format!(
        r#"{{{HEAD},"layers":[{}],"assets":[{{"id":"p","layers":[{{"ty":4,"ind":0,"ip":0,"op":60,"st":0,"ks":{{"o":{{"a":1,"k":[{kfs}]}}}},"shapes":[]}}]}}]}}"#,
        refs.join(",")
    );
    let c = bounded(&json).unwrap();
    let t = c
        .layers
        .iter()
        .find_map(|l| l.transform.opacity.track())
        .unwrap();
    assert!(t.times.windows(2).all(|w| w[0] <= w[1]));
}

#[test]
fn long_prefix_missing_asset_lookup_stays_bounded() {
    let prefix = "a".repeat(3_199);
    let missing = format!("{prefix}Z");
    let layers: Vec<String> = (0..3_600)
        .map(|i| {
            format!(r#"{{"ty":0,"ind":{i},"refId":"{missing}","ip":0,"op":60,"st":0,"ks":{{}}}}"#)
        })
        .collect();
    let assets: Vec<String> = (0..512)
        .map(|i| {
            format!(
                r#"{{"id":"{prefix}{}","layers":[]}}"#,
                (b'A' + (i % 25) as u8) as char
            )
        })
        .collect();
    let json = format!(
        r#"{{{HEAD},"layers":[{}],"assets":[{}]}}"#,
        layers.join(","),
        assets.join(",")
    );
    let c = bounded(&json).unwrap();
    assert!(
        c.layers
            .iter()
            .all(|l| !matches!(l.kind, LayerKind::Precomp { asset: Some(_), .. }))
    );
}

#[test]
fn duplicate_asset_ids_before_late_target_stay_bounded() {
    let prefix = "a".repeat(3_199);
    let target = format!("{prefix}Z");
    let decoy = format!("{prefix}A");
    let layers: Vec<String> = (0..3_600)
        .map(|i| {
            format!(r#"{{"ty":0,"ind":{i},"refId":"{target}","ip":0,"op":60,"st":0,"ks":{{}}}}"#)
        })
        .collect();
    let mut assets: Vec<String> = (0..511)
        .map(|_| format!(r#"{{"id":"{decoy}","layers":[]}}"#))
        .collect();
    let children: Vec<String> = (0..20)
        .map(|i| format!(r#"{{"ty":3,"ind":{i},"ip":0,"op":60,"st":0,"hd":true,"ks":{{}}}}"#))
        .collect();
    assets.push(format!(
        r#"{{"id":"{target}","layers":[{}]}}"#,
        children.join(",")
    ));
    let json = format!(
        r#"{{{HEAD},"layers":[{}],"assets":[{}]}}"#,
        layers.join(","),
        assets.join(",")
    );
    bounded(&json).unwrap();
}

#[test]
fn reused_precomp_with_cyclic_parents_stays_bounded() {
    let n = 2_000;
    let inner: Vec<String> = (0..n)
        .map(|i| {
            format!(
                r#"{{"ty":3,"ind":{i},"parent":{},"ip":0,"op":60,"ks":{{}}}}"#,
                (i + 1) % n
            )
        })
        .collect();
    let refs: Vec<String> = (0..50)
        .map(|i| format!(r#"{{"ty":0,"ind":{i},"refId":"p","ip":0,"op":60,"ks":{{}}}}"#))
        .collect();
    let json = format!(
        r#"{{{HEAD},"layers":[{}],"assets":[{{"id":"p","layers":[{}]}}]}}"#,
        refs.join(","),
        inner.join(",")
    );
    bounded(&json).unwrap();
}
