//! Parse plus render (planning.md §5): each input that loads is rendered at a few frames into a
//! small surface (`lottier_fuzz::render_and_check`), which checks the pixels are valid
//! premultiplied colour and that a frame rendered again gives the same bytes. A first byte of
//! 0x80 or above turns the rest into a generated Lottie document, as in the `parse` target.
//!
//! cd fuzz && cargo +nightly fuzz run render corpus/render ../tests/fixtures seeds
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
    lottier_fuzz::render_and_check(input);
});
