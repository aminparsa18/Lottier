//! Shared by the integration tests: `parse_json` is the real one, plus a check that any error's
//! byte offset follows the parser's rules (planning-parser.md, PD3; `__test_support`): a syntax
//! error at the first byte where the input stops being valid JSON, any other error where the
//! value its JSON path names starts. So every test in these files also checks offsets.

#![allow(dead_code, clippy::panic)]

use lottier_format::__test_support::check_offsets;
use lottier_format::{Composition, Error, LoadOptions};

pub fn parse_json(input: &[u8], opts: &LoadOptions) -> Result<Composition, Error> {
    let result = lottier_format::parse_json(input, opts);
    if let Err(why) = check_offsets(input, &result) {
        panic!("error offset breaks PD3: {why}");
    }
    result
}
