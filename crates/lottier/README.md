# lottier

A [Lottie](https://lottie.github.io/lottie-spec/) animation renderer written from scratch in
Rust. It parses `.json`, Telegram `.tgs` and dotLottie `.lottie` files and renders any frame into
a pixel buffer you provide, matching lottie-web's output.

```rust
use lottier::{Composition, PixelFormat, Player, Surface};

let bytes = std::fs::read("animation.json")?;
let comp = Composition::from_slice(&bytes)?; // JSON, .tgs or .lottie
let mut player = Player::new(comp.clone()); // one per playback; comp is shared

let mut pixels = vec![0u8; 512 * 512 * 4];
let mut surface = Surface::new(&mut pixels, 512, 512, 512 * 4, PixelFormat::Rgba8Premul)?;
for frame in 0..comp.frame_count() as u32 {
    let dirty = player.render(comp.in_point() + frame as f32, &mut surface)?;
    // upload `dirty` of `pixels` …
}
```

- Safe on untrusted input: no panics, every size bounded by `LoadOptions`, fuzzed.
- No global state, no threads, no allocation per frame once a player is warmed up.
- Shapes, gradients, masks, track mattes, trim paths, repeaters, precompositions, time
  remapping, image layers (PNG, JPEG, WebP). What a file uses that Lottier cannot render (text,
  effects, expressions) is reported by `Composition::feature_report`.
- `no_std` with `alloc` (without the default features; images need `std`).

Features: `std`, `gzip` (`.tgs`), `dotlottie`, `images` (`png`, `jpeg`, `webp`); all on by
default.

Part of [Lottier](https://github.com/aminparsa18/Lottier); MIT licence.
