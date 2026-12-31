<p align="center"><img src="docs/images/banner.png" alt="A vector curve with bezier handles turning into anti-aliased pixels and filled shapes"></p>

# <img src="docs/images/logo.png" alt="" width="40" align="top"> Lottier

Lottier is a [Lottie](https://lottie.github.io/lottie-spec/) animation renderer written from
scratch in Rust. It reads `.json` files, Telegram `.tgs` stickers and dotLottie `.lottie`
archives, and renders any frame into a pixel buffer you provide. It is faster than rlottie,
safe on untrusted input, free of global state, and usable from Rust, C and JavaScript.

**Status: first release, 0.1.0.** Of 352 public animations in its test corpus,
Lottier renders 330 (93.8%) within a small perceptual difference of lottie-web, the reference
renderer. It draws shape, solid, image and precomposition layers, gradients, dashes, trim paths,
repeaters, round corners, masks, track mattes and PNG, JPEG and WebP images. Text layers,
effects and expressions are not drawn yet; Lottier tells you when a file uses them.

## Use it

Rust ([`lottier`](https://crates.io/crates/lottier) on crates.io):

```rust
use lottier::{Composition, PixelFormat, Player, Surface};

let comp = Composition::from_slice(&std::fs::read("animation.json")?)?; // or .tgs, .lottie
let mut player = Player::new(comp.clone());
let mut pixels = vec![0u8; 512 * 512 * 4];
let mut surface = Surface::new(&mut pixels, 512, 512, 512 * 4, PixelFormat::Rgba8Premul)?;
let dirty = player.render(comp.in_point(), &mut surface)?; // what changed since the last frame
```

C (`liblottier` and `lottier.h`, [examples/c](examples/c)):

```c
lottier_composition *comp = NULL;
lottier_error err;
if (lottier_composition_load(data, len, NULL, NULL, &comp, &err) != LOTTIER_OK)
    fprintf(stderr, "%s\n", err.message);
lottier_player *player = lottier_player_new(comp);
lottier_player_render(player, 0.0f, pixels, 512, 512, 512 * 4,
                      LOTTIER_PIXEL_FORMAT_RGBA8_PREMUL, NULL, &err);
```

JavaScript (the npm package `lottier`, WebAssembly; demo page in [examples/web](examples/web)):

```js
import { init, loadAnimation } from "lottier";
await init();
const anim = await loadAnimation(bytes, {
  resolveImage: async (dir, name) => new Uint8Array(await (await fetch(dir + name)).arrayBuffer()),
});
const { imageData, dirty } = anim.renderImageData(frame, 512, 512);
ctx.putImageData(imageData, 0, 0, dirty.x, dirty.y, dirty.width, dirty.height);
```

Command line (`lottier-cli`):

```sh
lottier info sticker.tgs
lottier render anim.lottie -o anim.webp          # or .apng, .gif, frame-%04d.png
lottier diff a.json b.json --frames 0..60        # perceptual difference between two renders
```

**[The guide](docs/guide.md)** covers loading, limits for untrusted files, the feature report,
players and threads, pixel formats, playback, dotLottie archives, images, `no_std`, the C API
and the WebAssembly package.

## Speed

Rendering, one thread, 512 px, the 271 corpus files all three renderers draw
([method and every number](docs/benchmarks.md)):

| | Steady frame, total | Steady frame, median file | First frame, total |
|---|---:|---:|---:|
| Lottier | 68.8 ms | 0.11 ms | 82.3 ms |
| [rlottie](https://github.com/Samsung/rlottie) | 119.8 ms | 0.13 ms | 104.5 ms |
| [tlottie](https://github.com/dkaraush/tlottie) | 35.2 ms | 0.05 ms | 93.5 ms |

Per file, Lottier takes 0.88 of rlottie's time at the median (0.57 in total), and no feature
group is slower. tlottie is faster on the files it draws: it reads only shapes, and copies a
kept frame when nothing in a file is animated.

![Render time of Lottier, rlottie and tlottie: totals, per-file ratios and each feature group](docs/images/render-m6.svg)

Parsing, 500 files: Lottier takes 2.5x less time than rlottie in total and 1.8x less than
tlottie, with 2.1x and 4.2x fewer heap allocations.

![Parse time, allocations and peak memory of Lottier, rlottie and tlottie](docs/images/parse-final.svg)

## Safe on untrusted input

- No panics on any input: a bad file is an error with a byte offset and a JSON path.
- Every size a file controls is bounded (`LoadOptions`): input, decompressed data, layers,
  shapes, keyframes, points, precomposition depth, repeater copies, dashes, image pixels.
- Fuzzed (parser, containers, rendering, images) on every change.
- `unsafe` only in the rasterizer's SIMD blends (each tested equal to its scalar version) and in
  the C API's exported functions (tested under Miri).
- No global state, no threads unless you start them, no allocation per frame once a player has
  warmed up.

## Crates

| Crate | |
|---|---|
| [`lottier`](crates/lottier) | the library: `Composition`, `Player`, `Surface` |
| [`lottier-format`](crates/lottier-format) | the data model and parser, `.tgs` and dotLottie containers |
| [`lottier-geom`](crates/lottier-geom) | paths, beziers, stroking, dashing, trimming |
| [`lottier-raster`](crates/lottier-raster) | the anti-aliased rasterizer and compositor |
| [`lottier-cli`](crates/lottier-cli) | the `lottier` command |
| [`lottier-capi`](crates/lottier-capi) | the C API |
| [`lottier-wasm`](crates/lottier-wasm) | the WebAssembly package `lottier` |

Lottier is written from scratch, not ported: rlottie, lottie-web, Skottie and tlottie are read
for behaviour and edge cases. [planning.md](planning.md) holds the goals, architecture,
decisions and milestones.

## Licence

MIT, see [LICENSE](LICENSE). Credits for adapted third-party work are in
[THIRD_PARTY.md](THIRD_PARTY.md).
