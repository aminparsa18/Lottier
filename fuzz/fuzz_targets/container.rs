//! `.tgs` and dotLottie containers around generated Lottie documents (`lottier_fuzz::container`),
//! well-formed or damaged: `parse` picks the container, and for an archive every animation in
//! it is read and its model checked.
//!
//! cd fuzz && cargo +nightly fuzz run container corpus/container seeds
#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let input = lottier_fuzz::container(data);
    lottier_fuzz::check_container(&input);
});
