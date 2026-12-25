//! The JSON parser on two kinds of input. A first byte of 0x80 or above turns the rest into a
//! structured Lottie document (`lottier_fuzz::lottie`: the format's own structure, perturbed,
//! with varied spelling and sometimes one corrupt byte), which reaches the model code that
//! random bytes mostly stop short of; anything else is parsed as it is, so a corpus of raw JSON
//! files (which start with `{`) keeps working. Either way the model is checked
//! (`parse_and_check`) and so are error offsets (PD3).
//!
//! cd fuzz && cargo +nightly fuzz run parse corpus/parse ../tests/fixtures seeds
#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let generated;
    let input = match data.split_first() {
        Some((&mode, rest)) if mode >= 0x80 => {
            generated = lottier_fuzz::lottie(rest);
            &generated[..]
        }
        _ => data,
    };
    lottier_fuzz::parse_and_check_offsets(input);
});
