//! Shared by the integration tests. With the feature `bench-internals`, `parse_json` parses with
//! both the serde_json path and the hand-written reader (planning-parser.md, Phase B), checks
//! that they agree (`__proto::compare`: same model, or the same error kind, limit and path, with
//! the reader's offset where the path's value starts) and returns the reader's result, so every
//! assertion in these tests holds for the reader. Without the feature it is the real
//! `parse_json`.

#![allow(dead_code)]

#[cfg(not(feature = "bench-internals"))]
pub use lottier_format::parse_json;

#[cfg(feature = "bench-internals")]
pub fn parse_json(
    input: &[u8],
    opts: &lottier_format::LoadOptions,
) -> Result<lottier_format::Composition, lottier_format::Error> {
    use lottier_format::__proto::{FileResult, compare};
    match compare(input, opts) {
        Ok(FileResult::Ok(c)) => Ok(c),
        Ok(FileResult::Err(e)) => Err(e),
        Err(why) => panic!("paths disagree: {why}"),
    }
}
