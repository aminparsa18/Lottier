// Times `tlottie::Composition::parse` (reference/tlottie, MIT).

#[path = "timing.rs"]
mod timing;

fn main() {
    let limits = tlottie::Limits::default();
    timing::run(|bytes| tlottie::Composition::parse(bytes, &limits));
}
