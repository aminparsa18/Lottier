// Times Lottier's rendering through `lottier::Player`. Built by `cargo xtask bench-compare
// --render` against the working tree, or against an older commit for `--ab`, so it must only
// use API that has been stable since M4: `Composition::from_slice`, `Player::new`,
// `Player::render` and `Surface::new`.

#[path = "timing.rs"]
mod timing;

use lottier::{Composition, PixelFormat, Player, Surface};

fn main() {
    timing::run(
        |bytes| Composition::from_slice(bytes).ok(),
        |comp| Player::new(comp.clone()),
        |player, pixels: &mut Vec<u8>, frame, w, h| {
            let (wu, hu) = (w as usize, h as usize);
            // No allocation once the buffer has this file's size.
            pixels.resize(wu * hu * 4, 0);
            let Ok(mut surface) = Surface::new(pixels, w, h, wu * 4, PixelFormat::Bgra8Premul)
            else {
                return false;
            };
            let ip = player.composition().in_point();
            player.render(ip + frame, &mut surface).is_ok()
        },
        |pixels| {
            pixels
                .iter()
                .skip(3)
                .step_by(4)
                .map(|&a| u64::from(a))
                .sum()
        },
    );
}
