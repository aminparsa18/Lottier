// Times `lottier_format::parse_json`. Built by `cargo xtask bench-compare` against the working
// tree, or against an older commit for `--ab`, so it must only use API that has been stable
// since M1: `parse_json(&[u8], &LoadOptions)`.

#[path = "timing.rs"]
mod timing;

fn main() {
    let opts = lottier_format::LoadOptions::default();
    timing::run(|bytes| lottier_format::parse_json(bytes, &opts));
}
