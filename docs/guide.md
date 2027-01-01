# Lottier guide

Lottier renders [Lottie](https://lottie.github.io/lottie-spec/) animations: it reads a `.json`
file, a Telegram `.tgs` sticker or a dotLottie `.lottie` archive, and draws any frame into a
pixel buffer you own. This guide covers using it from Rust, from C and from JavaScript, and the
command-line tool. Each crate's API documentation (`cargo doc`, docs.rs) has the details of
every item.

Contents:
[What Lottier draws](#what-lottier-draws) ·
[Rust: first frame](#rust-first-frame) ·
[Loading](#loading) ·
[Untrusted files and limits](#untrusted-files-and-limits) ·
[What a file uses](#what-a-file-uses-the-feature-report) ·
[Players and threads](#compositions-players-and-threads) ·
[Surfaces and pixels](#surfaces-and-pixels) ·
[Playing an animation](#playing-an-animation) ·
[dotLottie](#dotlottie-archives) ·
[Images](#images) ·
[`no_std`](#no_std) ·
[Command line](#the-command-line-tool) ·
[C](#c) ·
[JavaScript](#javascript-and-webassembly)

## What Lottier draws

Lottier follows the Lottie specification, and lottie-web where the specification is silent:
of 352 public animations in its test corpus, it renders 330 (93.8%) within a small perceptual
difference (FLIP) of lottie-web's frames.

| Drawn | Not drawn (reported, see below) |
|---|---|
| Shape, solid, image, null and precomposition layers; parenting | Text layers, fonts and glyphs |
| Rectangles, ellipses, stars and polygons, paths | Layer effects and layer styles |
| Fills, strokes (caps, joins, miter limit, dashes) | Expressions (detected, never run) |
| Linear and radial gradients, with highlight | 3D layers and cameras (the 2D part is used) |
| Trim paths, repeaters, round corners | Merge paths (ignored, as lottie-web) |
| Layer masks (every mode, opacity, expansion) | Offset path, zig-zag, pucker and bloat, twist |
| Track mattes (alpha, luma, inverted) | Mask feather; blend modes but normal, multiply and screen |
| Time remapping and stretch, markers | dotLottie themes, slots and state machines |
| PNG, JPEG and WebP images (embedded, in a dotLottie archive, or provided by you) | Audio |

A file that uses something from the right-hand column still loads and renders; the parts
Lottier cannot draw are left out, and the [feature report](#what-a-file-uses-the-feature-report)
says which.

## Rust: first frame

```toml
[dependencies]
lottier = "0.1"
```

```rust,no_run
use lottier::{Composition, PixelFormat, Player, Surface};

let bytes = std::fs::read("animation.json")?; // or .tgs, .lottie
let comp = Composition::from_slice(&bytes)?;
let mut player = Player::new(comp.clone());

let (w, h) = (512, 512);
let mut pixels = vec![0u8; w * h * 4];
let mut surface = Surface::new(&mut pixels, w as u32, h as u32, w * 4, PixelFormat::Rgba8Premul)?;
player.render(comp.in_point(), &mut surface)?;
// `pixels` now holds the first frame: premultiplied RGBA, 512 x 512.
# Ok::<(), Box<dyn std::error::Error>>(())
```

## Loading

`Composition::from_slice` tells the three formats apart by their first bytes: gzip (`.tgs`),
zip (`.lottie`, its initial animation) or JSON. A composition is parsed, checked and compiled
once; everything about it is then read-only.

```rust
# let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/markers.json"))?;
use lottier::Composition;

let comp = Composition::from_slice(&bytes)?;
println!(
    "{}x{}, frames {}..{} at {} fps",
    comp.width(), comp.height(), comp.in_point(), comp.out_point(), comp.frame_rate()
);
for m in comp.markers() {
    println!("marker {}: from frame {} for {} frames", m.name, m.time, m.duration);
}
let intro = comp.marker("intro").map(|m| m.time);
# assert_eq!(intro, Some(0.0));
# Ok::<(), Box<dyn std::error::Error>>(())
```

A file that cannot be read gives a `lottier::Error`. `Error::Format` carries the byte offset
where the problem was found and the JSON path of the value being read:

```rust
use lottier::{Composition, Error};

let broken = br#"{"v":"5.7.4","fr":30,"ip":0,"op":60,"w":64,"h":64,"layers":[{"ty":4,"ks":7}]}"#;
match Composition::from_slice(broken) {
    Err(Error::Format(e)) => {
        eprintln!("{e}"); // what went wrong, where
        println!("offset {:?}, path {}", e.offset(), e.path());
#       assert!(e.path().starts_with("layers[0]"));
    }
    other => panic!("expected a format error, got {other:?}"),
}
```

Nothing in Lottier panics on bad input: a malformed file is an error, never a crash.

## Untrusted files and limits

Lottie files can come from anywhere, so everything a file can make grow is bounded by
`LoadOptions`. The defaults suit stickers and UI animations; lower them for files from users,
raise them for files you trust.

```rust
# let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/scene-basic.json"))?;
use lottier::{Composition, LoadOptions};

// Start from the defaults: new limits may be added in later versions.
let mut options = LoadOptions::default();
options.max_input_bytes = 2 << 20; // 2 MiB of file
options.max_image_pixels = 4 << 20; // 4 Mi pixels of decoded images (16 MiB)
options.max_layers = 1_000;
let comp = Composition::from_slice_with(&bytes, &options)?;
# drop(comp);
# Ok::<(), Box<dyn std::error::Error>>(())
```

| Limit | Default | Bounds |
|---|---:|---|
| `max_input_bytes` | 64 MiB | the file |
| `max_decompressed_bytes` | 64 MiB | what a `.tgs` or `.lottie` decompresses to (a compression bomb stops here) |
| `max_archive_entries` | 10 000 | files in a dotLottie archive |
| `max_image_pixels` | 32 Mi | pixels of all decoded images together (4 bytes each) |
| `max_layers` | 10 000 | layers, counting precompositions' |
| `max_shapes` | 200 000 | shape items |
| `max_keyframes` | 1 000 000 | keyframes |
| `max_path_points` | 2 000 000 | path vertices |
| `max_masks` | 10 000 | masks |
| `max_effects` | 50 000 | effects and their parameters |
| `max_precomp_depth` | 32 | precompositions inside precompositions |
| `max_precomp_instances` | 200 000 | layers once precompositions are expanded |
| `max_nesting_depth` | 64 | nested shape groups |
| `max_canvas_size` | 16 384 | canvas width or height |
| `max_repeater_copies` | 10 000 | repeater copies, nested repeaters multiplied |
| `max_dash_segments` | 64 | entries in one dash pattern |
| `max_gradient_stops` | 1 024 | stops in one gradient |
| `max_polystar_points` | 10 000 | points of one star or polygon |
| `max_dashes` | 100 000 | dashes per stroke per frame (more draw as a solid line) |

A file over a limit is an error (`Error::Format`, a `LimitExceeded` naming the limit), except
`max_dashes`, which is checked while drawing. Cycles (a layer that is its own parent, a
precomposition that contains itself) are broken with a warning, not followed.

## What a file uses: the feature report

`Composition::feature_report` lists every feature the file uses, the ones Lottier cannot draw,
and warnings about things that were wrong but recoverable (a missing parent, an unsorted
keyframe, an image that failed to decode):

```rust
# let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/layer-text.json"))?;
use lottier::{Composition, Feature};

let comp = Composition::from_slice(&bytes)?;
let report = comp.feature_report();
for f in report.unsupported() {
    println!("not drawn: {}", f.name()); // "text-layer", "expressions", …
}
for w in &report.warnings {
    println!("warning: {w}"); // message, JSON path, how many times
}
if report.uses(Feature::TextLayer) {
    // fall back to another renderer, or tell the user
}
# assert!(report.uses(Feature::TextLayer));
# Ok::<(), Box<dyn std::error::Error>>(())
```

## Compositions, players and threads

- A `Composition` is immutable. Cloning it is cheap (a reference count), and it can be shared
  between threads (`Send + Sync`). Parse a file once, however many times it is shown.
- A `Player` is one playback: it owns every buffer rendering needs and keeps work from the
  previous frame (coverage of drawings that did not change). Make one per animation on screen,
  or per thread; it is `Send` but used from one thread at a time.
- Lottier starts no threads and keeps no global state or cache. Once a player has rendered a
  frame of a given size, rendering more frames allocates no memory.

```rust
# let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/scene-anim-shapes.json"))?;
use lottier::{Composition, PixelFormat, Player, Surface};

let comp = Composition::from_slice(&bytes)?;
// Four threads, each with its own player and buffer, rendering a quarter of the frames.
let frames = comp.frame_count() as u32;
std::thread::scope(|s| {
    for part in 0..4 {
        let comp = comp.clone();
        s.spawn(move || {
            let mut player = Player::new(comp.clone());
            let mut pixels = vec![0u8; 128 * 128 * 4];
            for f in (part..frames).step_by(4) {
                let mut surface =
                    Surface::new(&mut pixels, 128, 128, 128 * 4, PixelFormat::Rgba8Premul).unwrap();
                player.render(comp.in_point() + f as f32, &mut surface).unwrap();
                // … encode or upload frame f
            }
        });
    }
});
# Ok::<(), Box<dyn std::error::Error>>(())
```

## Surfaces and pixels

A `Surface` wraps your buffer: width, height, stride (bytes from one row to the next, at least
`width * 4`) and a `PixelFormat`:

- `Rgba8Premul`: bytes R, G, B, A, the colour multiplied by alpha (what most GPU APIs and image
  libraries take premultiplied).
- `Bgra8Premul`: B, G, R, A, premultiplied (Windows bitmaps, Android, rlottie's layout on
  little-endian machines).

The animation is fitted to the surface keeping its aspect ratio, centred, the margins left
transparent (lottie-web's default, `xMidYMid meet`). Every `render` replaces every pixel of the
surface; bytes past `width * 4` in each row are never touched. Surfaces are at most 65 536
pixels on a side.

Canvas `ImageData`, PNG encoders and most UI toolkits want straight (unpremultiplied) alpha:
divide each colour by alpha, as the WebAssembly package does for you (`render(…, straight)`).

## Playing an animation

Frames are composition frames, from `in_point()` to before `out_point()`; fractions are allowed
and interpolate. To play in real time, turn elapsed seconds into a frame:

```rust
# let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/scene-anim-shapes.json"))?;
use lottier::{Composition, PixelFormat, Player, Surface};

let comp = Composition::from_slice(&bytes)?;
let mut player = Player::new(comp.clone());
let mut pixels = vec![0u8; 256 * 256 * 4];

let frame_at = |seconds: f32| {
    let span = comp.out_point() - comp.in_point();
    comp.in_point() + (seconds * comp.frame_rate()) % span // looping
};
for tick in 0..10 {
    let mut surface = Surface::new(&mut pixels, 256, 256, 256 * 4, PixelFormat::Rgba8Premul)?;
    let dirty = player.render(frame_at(tick as f32 / 60.0), &mut surface)?;
    if !dirty.is_empty() {
        // Upload only dirty.width x dirty.height pixels from (dirty.x, dirty.y).
    }
}
# Ok::<(), Box<dyn std::error::Error>>(())
```

`render` returns the dirty rectangle: every pixel outside it is as this player's previous frame
left it. It is the whole surface for a player's first frame and after the size or pixel format
changes, and conservative (the area this frame and the last one drew, so a still animation
still reports where it draws). Use it to upload less to a texture or repaint less of a window.

## dotLottie archives

`from_slice` reads an archive's initial animation. To list and choose among several, read the
archive with `DotLottie`:

```rust
# let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/containers/v1.lottie"))?;
use lottier::{Composition, DotLottie};

let archive = DotLottie::read(&bytes, &Default::default())?;
for a in &archive.manifest().animations {
    println!("{} (loop: {:?}, speed: {:?})", a.id, a.looping, a.speed);
}
let first = Composition::from_dotlottie(&archive, archive.initial_id())?;
let other = Composition::from_dotlottie(&archive, "basic")?;
# drop((first, other));
# Ok::<(), Box<dyn std::error::Error>>(())
```

Images inside the archive are found by the animation's asset paths. The manifest's playback
settings (speed, loop, direction, autoplay) are read for you to act on; Lottier does not play
anything by itself. Themes and state machines are not read yet (a warning says so).

## Images

Image layers draw PNG, JPEG and WebP pictures (features `png`, `jpeg`, `webp`, and `images` for
all three, on by default). Images are decoded once, when the composition is built, and shared by
all its players; `max_image_pixels` bounds their total size, checked before decoding.

Images embedded in the file (`data:` URLs) or in a dotLottie archive need nothing more. An image
the file only names (an asset with `u` and `p`, for "directory" and "file") comes from you:
Lottier never opens files or fetches URLs, so you decide what may be read.

```rust
# let dir = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures"));
# let bytes = std::fs::read(dir.join("layer-image-external.json"))?;
use lottier::Composition;

let comp = Composition::from_slice_with_images(&bytes, &Default::default(), |u, p| {
    // `u` is the asset's directory ("images/"), `p` its file name. Refuse paths that leave
    // the animation's folder.
    if u.contains("..") || p.contains("..") {
        return None;
    }
    std::fs::read(dir.join(u).join(p)).ok()
})?;
// An image not provided draws nothing, with a warning.
# Ok::<(), Box<dyn std::error::Error>>(())
```

## `no_std`

Without its default `std` feature, `lottier` needs only `core` and `alloc` (float functions come
from `libm`). `gzip` and `dotlottie` work without `std`; image decoding does not.

```toml
lottier = { version = "0.1", default-features = false, features = ["gzip", "dotlottie"] }
```

## The command-line tool

`cargo install lottier-cli` installs `lottier`:

```sh
lottier info anim.lottie                     # size, frames, animations, features, warnings
lottier info anim.json --json                # the same as JSON
lottier render anim.json -o frame.png --frame 30 --size 512x512 --background '#ffffff'
lottier render sticker.tgs -o sticker.webp   # the whole animation: .webp, .apng or .gif
lottier render anim.json -o out-%04d.png --frames 0..60:2
lottier diff a.json b.json --frames 0..60 --out heat-%04d.png --threshold 0.05
```

`render` reads external images from beside the animation, inside its folder only. `diff` scores
two renders (or two PNGs) with FLIP, a perceptual difference, and exits with 1 above the
threshold.

## C

The C API is `liblottier` (shared or static) with the header `lottier.h`, from
`crates/lottier-capi`: build it with `cargo build -p lottier-capi --release`. Every symbol is
prefixed `lottier_`; handles are opaque and freed by their `_free` function.

```c
#include "lottier.h"

lottier_composition *comp = NULL;
lottier_error err;
if (lottier_composition_load(data, len, NULL, NULL, &comp, &err) != LOTTIER_OK) {
    fprintf(stderr, "%s\n", err.message); /* names the byte offset and JSON path */
    return 1;
}
lottier_player *player = lottier_player_new(comp);
lottier_composition_free(comp); /* the player keeps its own reference */

lottier_rect dirty;
if (lottier_player_render(player, 0.0f, pixels, 512, 512, 512 * 4,
                          LOTTIER_PIXEL_FORMAT_BGRA8_PREMUL, &dirty, &err) != LOTTIER_OK)
    fprintf(stderr, "%s\n", err.message);
lottier_player_free(player);
```

- Errors go into a `lottier_error` you pass (or NULL); there is no global error state.
- Limits: `lottier_load_options_new()`, then `lottier_load_options_set(options,
  LOTTIER_LIMIT_LAYERS, 1000)`, passed to the load.
- External images: a `lottier_image_resolver` with a `resolve` callback that hands over bytes
  and a `release` callback that gets them back once Lottier has copied them.
- dotLottie: `lottier_dotlottie_read`, `_animation_count`, `_animation_id`, `_initial_id`,
  `_load`.
- A composition may be used from several threads at once, a player from one at a time. Strings
  Lottier returns belong to the handle they came from.

Android and iOS: each GitHub release has `liblottier.so` for `arm64-v8a` and `x86_64`
(in the `jniLibs/` layout Gradle reads) and `Lottier.xcframework` for iOS devices and the
simulator (`import Lottier` from Swift). They are built for size (`cargo xtask mobile`) and
decode PNG images only; build `lottier-capi` yourself with the `jpeg` or `webp` feature if your
animations have those.

[`examples/c/render.c`](../examples/c/render.c) is a complete program (one frame to a PPM image,
external images from beside the file), with build lines for Linux, macOS and Windows in its
[README](../examples/c/README.md).

## JavaScript and WebAssembly

The npm package `lottier` is Lottier compiled to WebAssembly with a small ESM wrapper and
TypeScript types. It needs no DOM, so it runs in browsers, workers and Node.

```js
import { init, loadAnimation, openDotLottie } from "lottier";

await init(); // fetches lottier_wasm_bg.wasm beside the module
const bytes = new Uint8Array(await (await fetch("anim.json")).arrayBuffer());
const anim = await loadAnimation(bytes, {
  // External images: return bytes, a promise of them, or null to leave one out.
  resolveImage: async (dir, name) => new Uint8Array(await (await fetch(dir + name)).arrayBuffer()),
  limits: { layers: 1000, imagePixels: 1 << 22 },
});
console.log(anim.width, anim.height, anim.frameCount, anim.unsupported, anim.warnings);

const ctx = canvas.getContext("2d");
let start;
function tick(now) {
  start ??= now;
  const span = anim.outPoint - anim.inPoint;
  const frame = anim.inPoint + (((now - start) / 1000) * anim.frameRate) % span;
  const { imageData, dirty } = anim.renderImageData(frame, canvas.width, canvas.height);
  ctx.putImageData(imageData, 0, 0, dirty.x, dirty.y, dirty.width, dirty.height);
  requestAnimationFrame(tick);
}
requestAnimationFrame(tick);
```

- `render(frame, w, h)` returns `{ pixels, dirty }`: `pixels` views the module's memory (no
  copy) and is valid until the next render; straight alpha unless `{ premultiplied: true }`
  (for WebGL with `premultipliedAlpha`).
- `openDotLottie(bytes)` gives `ids`, `initialId` and `load(id)`.
- Call `free()` on animations and archives you are done with: the WebAssembly memory is not
  garbage-collected.
- In Node or a worker, `initSync(wasmBytes)` loads the module without `fetch`.
- The module is about 1.4 MB (490 KB compressed) with image decoders, 780 KB (265 KB) without.

[`examples/web`](../examples/web) is a demo page: drop a file to play it, scrub, and see its
report and dirty rectangles. In a checkout, `cargo xtask wasm --serve` builds the package and
serves the page at `http://127.0.0.1:8080/`.
