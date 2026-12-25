//! The hand-written reader (planning-parser.md, Phase B) must build exactly what the serde_json
//! path builds: on every fixture, and on edge cases of the parts ported last (text, fonts,
//! glyphs, slots). Errors must agree on kind, limit and path, with the reader's offset where the
//! value the path names starts (`__proto::compare`).
//!
//! `cargo test -p lottier-format --features bench-internals --test reader_equivalence`

#![cfg(feature = "bench-internals")]
#![allow(clippy::unwrap_used, clippy::panic, missing_docs)]

use lottier_format::__proto::compare;
use lottier_format::LoadOptions;

fn same(name: &str, input: &[u8], opts: &LoadOptions) {
    if let Err(why) = compare(input, opts) {
        panic!("{name}: {why}");
    }
}

fn tight() -> LoadOptions {
    let mut o = LoadOptions::default();
    o.max_keyframes = 2;
    o.max_shapes = 2;
    o.max_path_points = 4;
    o
}

#[test]
fn fixtures() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures");
    let mut n = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "json") {
            let input = std::fs::read(&path).unwrap();
            let name = path.display().to_string();
            same(&name, &input, &LoadOptions::default());
            same(&name, &input, &tight());
            n += 1;
        }
    }
    assert!(n > 50, "only {n} fixtures found");
}

/// A minimal animation with `layer` as its only layer and `extra` added to the root.
fn doc(layer: &str, extra: &str) -> String {
    format!(r#"{{"v":"5.7.0","w":100,"h":100,"fr":30,"ip":0,"op":30,"layers":[{layer}]{extra}}}"#)
}

fn text_layer(t: &str) -> String {
    format!(r#"{{"ty":5,"ind":1,"ip":0,"op":30,"st":0,"ks":{{}},"t":{t}}}"#)
}

#[test]
fn text_edge_cases() {
    let cases = [
        // Keyframed documents, null and missing values.
        r#"{"d":{"k":[{"s":{"t":"Hi","f":"Arial","s":12,"fc":[1,0,0],"j":2},"t":0},{"s":{"t":null},"t":10}]}}"#,
        r#"{"d":null,"p":null,"m":null,"a":null}"#,
        r#"{"d":{"k":[null,{"s":{"t":"x"},"t":0}]}}"#,
        // Legacy document (no `k`), escapes, numbers where strings are expected.
        r##"{"d":{"t":"a\"b\u00e9\ud83d\ude00","f":7,"sz":[10,20],"ps":[1,2],"sc":"#ff0000"}}"##,
        r#"{"d":{"x":"","sid":"s","a":1}}"#,
        // Colours: 0-1, 0-255, hex, keyframed (first value kept).
        r#"{"d":{"t":"x","fc":[255,128,0,255]}}"#,
        r#"{"d":{"t":"x","fc":{"a":1,"k":[{"t":0,"s":[1,0,0]},{"t":5,"s":[0,1,0]}]}}}"#,
        // Path options, more options.
        r#"{"p":{"m":0,"f":{"k":5},"l":{"k":1},"r":{"k":0},"a":{"k":0},"p":{"k":1}},"m":{"a":{"k":[0,0]},"g":2}}"#,
        r#"{"m":{"g":null}}"#,
        // Animators: one selector object, an array with nulls, an expression, a 3D key.
        r#"{"a":[{"nm":"A","s":{"s":{"k":0},"e":{"k":100},"b":2,"sh":3,"r":2,"rn":1,"x":"var a"},"a":{"o":{"k":50},"fc":{"k":[1,0,0]},"rx":{"k":1}}}]}"#,
        r#"{"a":[{"s":[null,{"o":{"k":1}}],"a":null},null]}"#,
        r#"{"a":[{"s":null}]}"#,
        r#"{"a":[{"s":{"x":"  "}}]}"#,
        r#"{"a":[{"a":{"p":{"k":[1,2]},"s":{"k":[100,100]},"sk":{"k":0},"sa":{"k":0},"sw":{"k":1},"sc":{"k":[0,0,0]},"fh":{"k":0},"fs":{"k":0},"fb":{"k":0},"t":{"k":0},"r":{"k":0},"a":{"k":[0,0]}}}]}"#,
        // Wrong types: rejected by both.
        r#"{"d":5}"#,
        r#"{"a":[{"s":5}]}"#,
        r#"{"a":[{"s":"x"}]}"#,
        r#"{"d":{"k":[{"s":5}]}}"#,
        r#"{"p":[]}"#,
        r#"[]"#,
        r#"{"d":{"t":"x","fc":{}}}"#,
        r#"{"d":{"t":"x","s":"big"}}"#,
        // Too many text keyframes for the tight limits.
        r#"{"d":{"k":[{"s":{},"t":0},{"s":{},"t":1},{"s":{},"t":2}]}}"#,
    ];
    for (i, t) in cases.iter().enumerate() {
        let input = doc(&text_layer(t), "");
        same(
            &format!("text case {i}: {t}"),
            input.as_bytes(),
            &LoadOptions::default(),
        );
        same(
            &format!("text case {i} (tight): {t}"),
            input.as_bytes(),
            &tight(),
        );
    }
}

#[test]
fn fonts_glyphs_slots_edge_cases() {
    let solid =
        r##"{"ty":1,"ind":1,"ip":0,"op":30,"st":0,"ks":{},"sw":10,"sh":10,"sc":"#ff0000"}"##;
    let cases = [
        r#","fonts":{"list":[{"fName":"A","fFamily":"Arial","fStyle":"Bold","fPath":"p","fWeight":700,"ascent":75.5,"origin":1,"fClass":"c"}]}"#,
        r#","fonts":{"list":[null,{"fName":null}]}"#,
        r#","fonts":null"#,
        r#","fonts":{"list":null,"x":[1,{"y":2}]}"#,
        r#","fonts":[]"#,
        r#","chars":[{"ch":"A","fFamily":"Arial","style":"Bold","size":100,"w":60,"data":{"shapes":[{"ty":"sh","ks":{"k":{"v":[[0,0],[1,1]],"i":[[0,0],[0,0]],"o":[[0,0],[0,0]],"c":true}}}]}}]"#,
        r#","chars":[{"ch":"B","data":{}},{"ch":"C","data":null},null]"#,
        r#","chars":[{"data":{"shapes":[{"ty":"gr","it":[{"ty":"sh","ks":{"k":{"v":[[0,0],[1,1],[2,2]],"i":[],"o":[]}}},{"ty":"fl","c":{"k":[1,0,0]}}]}]}}]"#,
        r#","chars":{}"#,
        r#","slots":{"a":{"p":{"a":0,"k":[1, 0,  0]}},"b\u00e9":{"p":  5  ,"q":1},"c":{}}"#,
        r#","slots":{"x":{"p":"str\"ing"}}"#,
        r#","slots":null"#,
        r#","slots":{}"#,
        r#","slots":{"x":5}"#,
        r#","slots":[]"#,
        r#","slots":{"x":{"p":[1,]}}"#,
    ];
    for (i, extra) in cases.iter().enumerate() {
        let input = doc(solid, extra);
        same(
            &format!("root case {i}: {extra}"),
            input.as_bytes(),
            &LoadOptions::default(),
        );
        same(
            &format!("root case {i} (tight): {extra}"),
            input.as_bytes(),
            &tight(),
        );
    }
}

/// Malformed variants of every fixture (truncated, a byte deleted, a stray token inserted):
/// both paths must agree (`compare`), and syntax errors must carry serde_json's message, which
/// the reader keeps, except "trailing comma" inside a skipped value (serde_json says
/// "expected value" there).
#[test]
fn malformed_variants() {
    use lottier_format::__proto::{FileResult, parse_file};
    use lottier_format::Error;
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures");
    let opts = LoadOptions::default();
    let mut n = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let src = std::fs::read(&path).unwrap();
        let step = (src.len() / 12).max(1);
        for i in (0..src.len()).step_by(step) {
            let mut inputs = vec![src[..i].to_vec()];
            let mut d = src.clone();
            d.remove(i);
            inputs.push(d);
            for token in [
                &b"x"[..],
                b",",
                b"]",
                b"}",
                b"\"",
                b"1.",
                b"01",
                b"-",
                b"\\",
                b"tru",
                b"\x01",
                b":",
            ] {
                let mut d = src.clone();
                d.splice(i..i, token.iter().copied());
                inputs.push(d);
            }
            for input in inputs {
                let name = format!("{} mutated at {i}", path.display());
                let reader = match compare(&input, &opts) {
                    Ok(r) => r,
                    Err(why) => panic!("{name}: {why}"),
                };
                if let (
                    FileResult::Err(Error::Syntax { message: a, .. }),
                    FileResult::Err(Error::Syntax { message: b, .. }),
                ) = (parse_file(&input, &opts, false), reader)
                {
                    assert!(
                        a == b || (a == "expected value" && b == "trailing comma"),
                        "{name}: serde `{a}`, reader `{b}`"
                    );
                }
                n += 1;
            }
        }
    }
    assert!(n > 10_000, "{n}");
}

/// Found by the differential fuzz target: a number too large for an `f64` where another type
/// was expected is a syntax error ("number out of range"), as serde_json reads it first.
#[test]
fn out_of_range_number_where_another_type_is_expected() {
    let big_point = doc(
        &text_layer("{}"),
        r#","chars":[{"data":{"shapes":[{"ty":"sh","ks":{"k":{"v":[[0,0],[1,1e300]],"i":[],"o":[]}}}]}}]"#,
    );
    same("big point", big_point.as_bytes(), &LoadOptions::default());
    for input in [
        "5e518e",
        "1e400",
        "-1e400",
        r#"{"layers":1e999}"#,
        r#"{"meta":{"g":1e999}}"#,
    ] {
        same(input, input.as_bytes(), &LoadOptions::default());
    }
}
