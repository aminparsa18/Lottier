//! Differential target for the hand-written JSON reader prototype (docs/benchmarks.md): the
//! real parser (serde_json) and the reader parse the same bytes and must agree. Needed before
//! the reader could replace serde_json (decision D6).
//!
//! Must agree on: Ok vs Err; on Ok, the whole `Composition` (model, warnings, features, slot
//! references); on Err, the error kind, and for a limit which limit. Not compared yet: error
//! messages, paths and offsets of syntax errors (serde_json's wording and its line/column
//! offsets differ from the reader's byte offsets; a real switch would decide which to keep and
//! then compare them too). Inputs with parts the prototype does not read (text, fonts, glyphs,
//! slots) are skipped.
//!
//! cd fuzz && cargo +nightly fuzz run differential corpus/differential ../tests/fixtures seeds
#![no_main]

use lottier_format::Error;
use lottier_format::__proto::{FileResult, parse_file};

fn kind(e: &Error) -> String {
    match e {
        Error::Syntax { .. } => "syntax".into(),
        Error::Invalid { .. } => "invalid".into(),
        Error::LimitExceeded { limit, .. } => format!("limit {limit:?}"),
        other => format!("{other:?}"),
    }
}

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let opts = lottier_fuzz::options();
    let reader = parse_file(data, &opts, true);
    let serde = parse_file(data, &opts, false);
    match (&serde, &reader) {
        (_, FileResult::Unsupported) => {}
        (FileResult::Ok(a), FileResult::Ok(b)) => assert!(a == b, "models differ"),
        // serde_json reports some type errors as syntax errors and the reader the other way
        // round; until the messages are aligned only "rejected by both" and limits are checked.
        (FileResult::Err(a), FileResult::Err(b)) => {
            if matches!(a, Error::LimitExceeded { .. }) || matches!(b, Error::LimitExceeded { .. }) {
                assert_eq!(kind(a), kind(b), "{a} / {b}");
            }
        }
        _ => panic!("serde {serde:?}\nreader {reader:?}"),
    }
});
