//! Differential target for the hand-written JSON reader (planning-parser.md, Phase B): the
//! serde_json path and the reader parse the same bytes and must agree (`__proto::compare`).
//!
//! Must agree on: Ok vs Err; on Ok, the whole `Composition` (model, warnings, features, slot
//! references); on Err, the kind of error, which limit, and the JSON path, and the reader's
//! offset must be where the value that path names starts (B2). Messages are not compared:
//! the reader's wrong-type messages are its own ("expected X, found Y").
//!
//! cd fuzz && cargo +nightly fuzz run differential corpus/differential ../tests/fixtures seeds
#![no_main]

use lottier_format::__proto::compare;

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    if let Err(why) = compare(data, &lottier_fuzz::options()) {
        panic!("{why}");
    }
});
