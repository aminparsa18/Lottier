//! The JSON reader (ADR 0008) on every fixture, on edge cases of text, fonts, glyphs and slots,
//! and on about 10,000 malformed variants of the fixtures. Every parse goes through
//! `common::parse_json`, which checks that any error's offset follows PD3
//! (planning-parser.md): syntax errors at the first byte where the input stops being valid JSON,
//! others where the value their JSON path names starts.

#![allow(clippy::unwrap_used, clippy::panic, missing_docs)]

mod common;
use common::parse_json;
use lottier_format::__test_support::value_offsets;
use lottier_format::{Error, LoadOptions};

fn tight() -> LoadOptions {
    let mut o = LoadOptions::default();
    o.max_keyframes = 2;
    o.max_shapes = 2;
    o.max_path_points = 4;
    o
}

/// Parses `input` with default and tight limits. `want` and `want_tight`: `None` if it must
/// load, else a part of the error's message (`Display`).
fn expect(name: &str, input: &[u8], want: Option<&str>, want_tight: Option<&str>) {
    for (opts, want, which) in [
        (LoadOptions::default(), want, "default"),
        (tight(), want_tight, "tight"),
    ] {
        match (parse_json(input, &opts), want) {
            (Ok(_), None) => {}
            (Err(e), Some(part)) if e.to_string().contains(part) => {}
            (got, _) => panic!("{name} ({which} limits): want {want:?}, got {got:?}"),
        }
    }
}

#[test]
fn fixtures() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures");
    let mut n = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "json") {
            let input = std::fs::read(&path).unwrap();
            let _ = parse_json(&input, &LoadOptions::default());
            let _ = parse_json(&input, &tight());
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
    let kf_limit = "limit of 2 keyframes at byte 153 (layers[0].t.d.k[2])";
    let cases: &[(&str, Option<&str>, Option<&str>)] = &[
        // Keyframed documents, null and missing values.
        (
            r#"{"d":{"k":[{"s":{"t":"Hi","f":"Arial","s":12,"fc":[1,0,0],"j":2},"t":0},{"s":{"t":null},"t":10}]}}"#,
            None,
            None,
        ),
        (r#"{"d":null,"p":null,"m":null,"a":null}"#, None, None),
        (r#"{"d":{"k":[null,{"s":{"t":"x"},"t":0}]}}"#, None, None),
        // Legacy document (no `k`), escapes, numbers where strings are expected.
        (
            r##"{"d":{"t":"a\"b\u00e9\ud83d\ude00","f":7,"sz":[10,20],"ps":[1,2],"sc":"#ff0000"}}"##,
            None,
            None,
        ),
        (r#"{"d":{"x":"","sid":"s","a":1}}"#, None, None),
        // Colours: 0-1, 0-255, hex, keyframed (first value kept), an object without `k`.
        (r#"{"d":{"t":"x","fc":[255,128,0,255]}}"#, None, None),
        (
            r#"{"d":{"t":"x","fc":{"a":1,"k":[{"t":0,"s":[1,0,0]},{"t":5,"s":[0,1,0]}]}}}"#,
            None,
            None,
        ),
        (r#"{"d":{"t":"x","fc":{}}}"#, None, None),
        // Path options, more options.
        (
            r#"{"p":{"m":0,"f":{"k":5},"l":{"k":1},"r":{"k":0},"a":{"k":0},"p":{"k":1}},"m":{"a":{"k":[0,0]},"g":2}}"#,
            None,
            None,
        ),
        (r#"{"m":{"g":null}}"#, None, None),
        // Animators: one selector object, an array with nulls, an expression, a 3D key.
        (
            r#"{"a":[{"nm":"A","s":{"s":{"k":0},"e":{"k":100},"b":2,"sh":3,"r":2,"rn":1,"x":"var a"},"a":{"o":{"k":50},"fc":{"k":[1,0,0]},"rx":{"k":1}}}]}"#,
            None,
            None,
        ),
        (
            r#"{"a":[{"s":[null,{"o":{"k":1}}],"a":null},null]}"#,
            None,
            None,
        ),
        (r#"{"a":[{"s":null}]}"#, None, None),
        (r#"{"a":[{"s":{"x":"  "}}]}"#, None, None),
        (
            r#"{"a":[{"a":{"p":{"k":[1,2]},"s":{"k":[100,100]},"sk":{"k":0},"sa":{"k":0},"sw":{"k":1},"sc":{"k":[0,0,0]},"fh":{"k":0},"fs":{"k":0},"fb":{"k":0},"t":{"k":0},"r":{"k":0},"a":{"k":[0,0]}}}]}"#,
            None,
            None,
        ),
        // Wrong types: "expected X, found Y" where the value starts.
        (
            r#"{"d":5}"#,
            Some("expected text documents, found a number at byte 117 (layers[0].t.d)"),
            Some("found a number"),
        ),
        (
            r#"{"a":[{"s":5}]}"#,
            Some("expected an object or an array of objects, found a number at byte 123"),
            Some("found a number"),
        ),
        (
            r#"{"a":[{"s":"x"}]}"#,
            Some("expected an object or an array of objects, found a string at byte 123"),
            Some("found a string"),
        ),
        (
            r#"{"d":{"k":[{"s":5}]}}"#,
            Some("expected a text document, found a number at byte 128 (layers[0].t.d.k[0].s)"),
            Some("found a number"),
        ),
        (
            r#"{"p":[]}"#,
            Some("expected text path options, found an array at byte 117 (layers[0].t.p)"),
            Some("found an array"),
        ),
        (
            r#"[]"#,
            Some("expected text data, found an array at byte 112 (layers[0].t)"),
            Some("found an array"),
        ),
        (
            r#"{"d":{"t":"x","s":"big"}}"#,
            Some("expected a number, found a string at byte 130 (layers[0].t.d.s)"),
            Some("found a string"),
        ),
        // Too many text keyframes for the tight limits.
        (
            r#"{"d":{"k":[{"s":{},"t":0},{"s":{},"t":1},{"s":{},"t":2}]}}"#,
            None,
            Some(kf_limit),
        ),
    ];
    for (t, want, want_tight) in cases {
        let input = doc(&text_layer(t), "");
        expect(&format!("text {t}"), input.as_bytes(), *want, *want_tight);
    }
}

#[test]
fn fonts_glyphs_slots_edge_cases() {
    let solid =
        r##"{"ty":1,"ind":1,"ip":0,"op":30,"st":0,"ks":{},"sw":10,"sh":10,"sc":"#ff0000"}"##;
    let cases: &[(&str, Option<&str>, Option<&str>)] = &[
        (
            r#","fonts":{"list":[{"fName":"A","fFamily":"Arial","fStyle":"Bold","fPath":"p","fWeight":700,"ascent":75.5,"origin":1,"fClass":"c"}]}"#,
            None,
            None,
        ),
        (r#","fonts":{"list":[null,{"fName":null}]}"#, None, None),
        (r#","fonts":null"#, None, None),
        (r#","fonts":{"list":null,"x":[1,{"y":2}]}"#, None, None),
        (
            r#","fonts":[]"#,
            Some("expected a font list, found an array at byte 149 (fonts)"),
            Some("found an array"),
        ),
        (
            r#","chars":[{"ch":"A","fFamily":"Arial","style":"Bold","size":100,"w":60,"data":{"shapes":[{"ty":"sh","ks":{"k":{"v":[[0,0],[1,1]],"i":[[0,0],[0,0]],"o":[[0,0],[0,0]],"c":true}}}]}}]"#,
            None,
            None,
        ),
        (
            r#","chars":[{"ch":"B","data":{}},{"ch":"C","data":null},null]"#,
            None,
            None,
        ),
        (
            r#","chars":[{"data":{"shapes":[{"ty":"gr","it":[{"ty":"sh","ks":{"k":{"v":[[0,0],[1,1],[2,2]],"i":[],"o":[]}}},{"ty":"fl","c":{"k":[1,0,0]}}]}]}}]"#,
            None,
            Some("limit of 2 shape items at byte 249 (chars[0].data.shapes[0].it[1])"),
        ),
        (
            r#","chars":{}"#,
            Some("expected an array, found an object at byte 149 (chars)"),
            Some("found an object"),
        ),
        (
            r#","slots":{"a":{"p":{"a":0,"k":[1, 0,  0]}},"b\u00e9":{"p":  5  ,"q":1},"c":{}}"#,
            None,
            None,
        ),
        (r#","slots":{"x":{"p":"str\"ing"}}"#, None, None),
        (r#","slots":null"#, None, None),
        (r#","slots":{}"#, None, None),
        (
            r#","slots":{"x":5}"#,
            Some("expected a slot, found a number at byte 154 (slots.x)"),
            Some("found a number"),
        ),
        // An empty slot id: the path is `slots.` (found by fuzzing the offset checks, B4).
        (
            r#","slots":{"":5}"#,
            Some("expected a slot, found a number at byte 153 (slots.)"),
            Some("found a number"),
        ),
        (
            r#","slots":{"":{"p":[1,]}}"#,
            Some("trailing comma at byte 161 (slots..p)"),
            Some("trailing comma"),
        ),
        (
            r#","slots":[]"#,
            Some("expected slots, found an array at byte 149 (slots)"),
            Some("found an array"),
        ),
        (
            r#","slots":{"x":{"p":[1,]}}"#,
            Some("invalid JSON: trailing comma at byte 162 (slots.x.p)"),
            Some("trailing comma"),
        ),
    ];
    for (extra, want, want_tight) in cases {
        let input = doc(solid, extra);
        expect(
            &format!("root {extra}"),
            input.as_bytes(),
            *want,
            *want_tight,
        );
    }
}

/// The syntax messages documented in `src/parse/reader.rs` (serde_json's wording, PD3). Any
/// other would mean a bug in the parser.
const SYNTAX_MESSAGES: &[&str] = &[
    "EOF while parsing a value",
    "EOF while parsing a string",
    "EOF while parsing a list",
    "EOF while parsing an object",
    "expected value",
    "expected ident",
    "expected `,` or `]`",
    "expected `,` or `}`",
    "expected `:`",
    "key must be a string",
    "trailing comma",
    "trailing characters",
    "invalid number",
    "number out of range",
    "invalid escape",
    "invalid unicode code point",
    "lone leading surrogate in hex escape",
    "control character (\\u0000-\\u001F) found while parsing a string",
    "recursion limit exceeded",
    "invalid UTF-8",
];

/// Malformed variants of every fixture (truncated, a byte deleted, a stray token inserted):
/// offsets follow PD3 (`common`), and every syntax error has one of the documented messages.
#[test]
fn malformed_variants() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures");
    let opts = LoadOptions::default();
    let (mut n, mut syntax) = (0, 0);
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
                if let Err(Error::Syntax { message, .. }) = parse_json(&input, &opts) {
                    assert!(
                        SYNTAX_MESSAGES.contains(&message.as_str()),
                        "{} mutated at {i}: undocumented syntax message `{message}`",
                        path.display()
                    );
                    syntax += 1;
                }
                n += 1;
            }
        }
    }
    assert!(n > 10_000, "{n}");
    assert!(
        syntax > n / 2,
        "only {syntax} of {n} variants were syntax errors"
    );
}

/// Found by the differential fuzz target (B2): a number too large for an `f64` where another
/// type was expected is a syntax error ("number out of range"), as serde_json read it; one too
/// large for an `f32` is a Lottie error at the number.
#[test]
fn out_of_range_numbers() {
    let big_point = doc(
        &text_layer("{}"),
        r#","chars":[{"data":{"shapes":[{"ty":"sh","ks":{"k":{"v":[[0,0],[1,1e300]],"i":[],"o":[]}}}]}}]"#,
    );
    let at_number = "number out of range at byte 181 (chars[0].data.shapes[0].ks.k.v[1][1])";
    expect(
        "big point",
        big_point.as_bytes(),
        Some(at_number),
        Some(at_number),
    );
    for input in [
        "5e518e",
        "1e400",
        "-1e400",
        r#"{"layers":1e999}"#,
        r#"{"meta":{"g":1e999}}"#,
    ] {
        let want = Some("invalid JSON: number out of range");
        expect(input, input.as_bytes(), want, want);
    }
}

/// `value_offsets` follows every kind of path step, including empty keys (a slot id `""`
/// writes `slots.`; found by fuzzing, B4) and repeated keys.
#[test]
fn value_offsets_follow_paths() {
    let json = br#"{"slots":{"":5,"a":{"":[7,[8]]}},"k":[0,{"x":1}],"k":2}"#;
    for (path, want) in [
        ("", vec![0]),
        ("slots", vec![9]),
        ("slots.", vec![13]),
        ("slots.a.", vec![23]),
        ("slots.a.[1][0]", vec![27]),
        ("k", vec![37, 53]),
        ("k[1].x", vec![45]),
        ("missing", vec![]),
    ] {
        assert_eq!(value_offsets(json, path), want, "{path}");
    }
    // A byte order mark counts in the offsets.
    assert_eq!(value_offsets(b"\xEF\xBB\xBF{\"a\":1}", "a"), vec![8]);
}
