//! Raw bytes into the JSON parser.
#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    lottier_fuzz::parse_and_check(data);
});
