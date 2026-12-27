// Times tlottie's rendering through `tlottie::CPURenderer` (reference/tlottie, MIT), with its
// default RenderOptions (curve tolerance 0.125 px). Its frames are counted from the in-point,
// as the list gives them.

#[path = "timing.rs"]
mod timing;

use std::sync::Arc;

use tlottie::{CPURenderer, Composition, Limits, RenderOptions};

fn main() {
    let limits = Limits::default();
    timing::run(
        |bytes| Composition::parse(bytes, &limits).ok().map(Arc::new),
        |comp| CPURenderer::from_shared(Arc::clone(comp)),
        |renderer, pixels: &mut Vec<u32>, frame, w, h| {
            pixels.resize(w as usize * h as usize, 0);
            renderer
                .render(frame, pixels, w, h, RenderOptions::default())
                .is_ok()
        },
        |pixels| pixels.iter().map(|&p| u64::from(p >> 24)).sum(),
    );
}
