//! Differential target for the hand-written JSON reader (planning-parser.md, Phase B): the
//! serde_json path and the reader parse the same bytes and must agree (`__proto::compare`).
//!
//! Must agree on: Ok vs Err; on Ok, the whole `Composition` (model, warnings, features, slot
//! references); on Err, the kind of error, which limit, and the JSON path, and the reader's
//! offset must follow its own rules (B2): syntax errors at the first byte where the input stops
//! being valid JSON, others where the value their path names starts. Messages are not compared.
//!
//! Two kinds of input (B3): a first byte of 0x80 or above turns the rest into a structured Lottie
//! document (`lottier_fuzz::lottie`: the format's own structure, perturbed, with varied spelling
//! and sometimes one corrupt byte); anything else is parsed as it is, so a corpus of raw JSON
//! files (which start with `{`) keeps working.
//!
//! cd fuzz && cargo +nightly fuzz run differential corpus/differential ../tests/fixtures seeds
#![no_main]

use lottier_format::__proto::compare;

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let generated;
    let input = match data.split_first() {
        Some((&mode, rest)) if mode >= 0x80 => {
            generated = lottier_fuzz::lottie(rest);
            &generated[..]
        }
        _ => data,
    };
    if let Err(why) = compare(input, &lottier_fuzz::options()) {
        panic!("{why}");
    }
});
