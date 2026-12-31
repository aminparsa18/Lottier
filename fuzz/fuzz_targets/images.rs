//! External images (planning.md M8.3): the input is split in two at a length read from its
//! first bytes; the first part is the file (or, with the mode byte at 0x80 or above, a generated
//! Lottie document, whose image assets are sometimes external `img.png`), the second the bytes
//! the image callback hands over for every external image, so the decoders see damaged images
//! as well as embedded ones. Each loaded composition renders as in the `render` target
//! (`lottier_fuzz::render_composition`). The C API passes the same callback through
//! (`lottier-capi`'s tests run its FFI layer under Miri).
//!
//! cd fuzz && cargo +nightly fuzz run images corpus/images seeds
#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let [mode, a, b, rest @ ..] = data else {
        return;
    };
    let split = (usize::from(*a) << 8 | usize::from(*b)).min(rest.len());
    let (doc, image) = rest.split_at(split);
    let generated;
    let doc = if *mode >= 0x80 {
        generated = lottier_fuzz::lottie(doc);
        &generated[..]
    } else {
        doc
    };
    let give = mode & 1 == 1;
    let mut asked = 0_u32;
    let loaded = lottier::Composition::from_slice_with_images(
        doc,
        &lottier_fuzz::render_options(),
        |_dir, _name| {
            asked += 1;
            give.then(|| image.to_vec())
        },
    );
    if let Ok(comp) = loaded {
        // Asked at most once per image asset.
        assert!(asked as usize <= comp.model().assets.len());
        lottier_fuzz::render_composition(comp);
    }
});
