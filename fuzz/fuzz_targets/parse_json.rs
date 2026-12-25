//! Structured input: a JSON tree built from Lottie's own keys and values, so most inputs get
//! past the JSON syntax and the required fields and exercise the object readers.
#![no_main]

use arbitrary::{Arbitrary, Unstructured};
use serde_json::{Map, Number, Value};

const KEYS: &[&str] = &[
    "ty", "k", "a", "s", "e", "t", "i", "o", "h", "v", "c", "x", "y", "z", "to", "ti", "it",
    "ks", "p", "r", "w", "g", "d", "n", "m", "mm", "lc", "lj", "ml", "ml2", "or", "os", "ir",
    "is", "pt", "sy", "sk", "sa", "rx", "ry", "rz", "so", "eo", "tr", "nm", "hd", "bm", "ind",
    "parent", "refId", "ip", "op", "st", "sr", "tm", "tt", "tp", "td", "ao", "ddd", "shapes",
    "masksProperties", "inv", "mode", "pt", "ef", "en", "sc", "sw", "sh", "layers", "id", "u",
    "e", "fr", "f", "fc", "j", "tr", "lh", "sz", "ps", "sid", "closed", "fName", "fFamily",
    "list", "ch", "data", "cm", "dr", "slots", "meta", "assets", "markers", "fonts", "chars",
];
const STRINGS: &[&str] = &[
    "gr", "sh", "rc", "el", "sr", "fl", "st", "gf", "gs", "tr", "tm", "rd", "rp", "mm", "op",
    "zz", "pb", "tw", "no", "a", "s", "i", "n", "d", "f", "l", "g", "#ff0080", "#fff", "",
    "comp_0", "image_0", "data:image/png;base64,iVBORw0KGgo=", "data:,x", "5.7.4", "4.0.0",
    "seq", "wiggle(1,2)", "Arial",
];

/// A JSON value biased towards Lottie's shapes.
#[derive(Debug)]
struct Node(Value);

fn node(u: &mut Unstructured<'_>, depth: u32) -> arbitrary::Result<Value> {
    let choice = if depth > 8 { u.int_in_range(0..=4)? } else { u.int_in_range(0..=7)? };
    Ok(match choice {
        0 => Value::from(u.int_in_range(-3i64..=300)?),
        1 => Number::from_f64(f64::from(u.arbitrary::<f32>()?)).map_or(Value::Null, Value::Number),
        2 => Value::from(*u.choose(STRINGS)?),
        3 => Value::Bool(u.arbitrary()?),
        4 => Value::Null,
        5 | 6 => {
            let mut m = Map::new();
            for _ in 0..u.int_in_range(0..=6)? {
                m.insert((*u.choose(KEYS)?).to_owned(), node(u, depth + 1)?);
            }
            Value::Object(m)
        }
        _ => {
            let n = u.int_in_range(0..=5)?;
            Value::Array((0..n).map(|_| node(u, depth + 1)).collect::<Result<_, _>>()?)
        }
    })
}

impl<'a> Arbitrary<'a> for Node {
    fn arbitrary(u: &mut Unstructured<'a>) -> arbitrary::Result<Self> {
        let mut root = Map::new();
        root.insert("v".into(), Value::from(*u.choose(&["5.7.4", "4.0.0", "5.12.1"])?));
        root.insert("fr".into(), Value::from(30));
        root.insert("ip".into(), Value::from(0));
        root.insert("op".into(), Value::from(60));
        root.insert("w".into(), Value::from(64));
        root.insert("h".into(), Value::from(64));
        let n = u.int_in_range(0..=4)?;
        let layers = (0..n).map(|_| node(u, 1)).collect::<Result<Vec<_>, _>>()?;
        root.insert("layers".into(), Value::Array(layers));
        if u.arbitrary()? {
            let n = u.int_in_range(0..=3)?;
            let assets = (0..n).map(|_| node(u, 1)).collect::<Result<Vec<_>, _>>()?;
            root.insert("assets".into(), Value::Array(assets));
        }
        for _ in 0..u.int_in_range(0..=2)? {
            root.insert((*u.choose(KEYS)?).to_owned(), node(u, 1)?);
        }
        Ok(Node(Value::Object(root)))
    }
}

libfuzzer_sys::fuzz_target!(|n: Node| {
    let text = n.0.to_string();
    let _ = lottier_fuzz::parse_and_check(text.as_bytes());
});
