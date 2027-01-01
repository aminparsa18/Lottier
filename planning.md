# Lottier: planning

Lottier is a Lottie animation renderer written from scratch in Rust. It is not a port of
[rlottie](https://github.com/Samsung/rlottie). We read rlottie, the
[Lottie specification](https://lottie.github.io/lottie-spec/), lottie-web, Skottie and
[tlottie](https://github.com/dkaraush/tlottie) (an existing Rust renderer, see §2) to understand
the format and its edge cases, then design our own architecture with the goal of being faster,
safer on untrusted input, and easier to embed.

This file is the single source of truth for scope, architecture, decisions and milestones. Keep it
current: when a milestone is done, mark its heading "✅ Done" in the "Milestones" section (keep its
items as the record), and when a decision is made, move it from "Open decisions" into "Decisions".

---

## 1. Goals and non-goals

### Goals
1. **Correct rendering** of the Lottie features that real-world animations use (stickers, UI
   animations, illustrations), measured against a reference corpus.
2. **Faster than rlottie, and on par with tlottie**, on the same corpus, same output size,
   single-threaded, on both aarch64 (Apple Silicon) and x86_64. Targets: at least 1.5x faster than
   rlottie per frame on median with no file slower, and no more than 10% slower than
   [tlottie](https://github.com/dkaraush/tlottie) on the shape-only files both support.
3. **Lower memory**: one parsed animation shared by any number of players and threads; no per-frame
   heap allocation once a player has warmed up.
4. **Safe on untrusted input**: no panics, no unbounded memory or time, no `unsafe` outside a small
   audited SIMD module. Fuzzed from the first parser commit.
5. **Easy to embed**: a small Rust API, a C API, WebAssembly, and no global state (no hidden thread
   pool, no global cache).
6. **Modular**: the code that works out what the animation looks like at frame N is separate from
   the code that draws it, so other drawing backends (GPU, tiny-skia, vello) can be added later.

### Non-goals for v1
- **Expressions** (JavaScript inside Lottie files). Parsed and reported as unsupported. A later
  optional feature could add them (see Milestone 9).
- **3D layers and 3D cameras.** 3D keyframes are parsed and their 2D part is used, as rlottie does.
- **Editing or saving Lottie files.** Lottier reads and renders; it does not write.
- **Being a player UI.** No windowing, timing loop or audio. Callers ask for frame N and get pixels.

---

## 2. What we learned from rlottie

rlottie's pipeline is: parse JSON (rapidjson, SAX style) into a model; build a tree of render
items (composition, layers, groups, shapes, paints); for each frame, update the tree (dirty flags,
rebuild paths), turn each path into run-length coverage spans (a rasterizer derived from FreeType's
"grays"), then blend those spans into an ARGB32 buffer using pixman-style blend functions with SSE2
and NEON versions. Masks and track mattes are done by combining span lists or with offscreen
bitmaps.

What rlottie does well, and we keep in spirit:
- Span-based (run-length) coverage. It makes masks and mattes cheap: intersecting two span lists is
  much cheaper than compositing two bitmaps.
- Dirty flags, so static parts are not rebuilt every frame.
- Small dependency footprint.

Where we expect to do better:

| Area | rlottie | Lottier plan |
|---|---|---|
| Model ownership | Shared pointers everywhere; model and render state are mixed | Immutable, index-based model (`Arc<Composition>`); all per-player state lives in the player |
| Global state | Global thread pool and global model cache keyed by file path | None. Caching and threading are the caller's choice |
| Threading | One raster task per path, results collected with futures | No threads by default. Optional parallelism by tile or by frame, which needs much less synchronisation |
| Static content | Paths rebuilt when dirty flags say so | Static analysis at load: fully static subtrees are rendered once and reused as cached coverage |
| Keyframe lookup | Search per property per frame | Remember the last keyframe position per property, so normal playback is O(1) |
| Easing | Cubic bezier solved per evaluation | Precomputed lookup table per easing curve, refined with Newton's method only when needed |
| Untrusted input | Crash fixes added over time (Telegram's fork carries many more) | No panics by design, explicit limits, fuzzing in CI, cycle detection at load |
| Pixel formats | ARGB32 premultiplied only | Premultiplied RGBA8 and BGRA8, with an optional unpremultiplied conversion |
| Backends | CPU only, drawing code tied to the render tree | Display list in between, so the CPU rasterizer is one backend among possible others |
| Feature reporting | Unsupported features are silently ignored | The parser reports which unsupported features a file uses, so callers can warn or fall back |

### Existing Rust work: tlottie

[tlottie](https://github.com/dkaraush/tlottie) (MIT, about 28k lines, v1.0.7 in December 2026,
mostly one author, not on crates.io) is a Rust replacement for rlottie aimed at Telegram stickers.
It is much further along than Lottier and already does much of what §3 plans:
- one crate, no dependencies, its own JSON parser, `no_std` support, C API and WebAssembly;
- SIMD for NEON, SSE2, AVX2, AVX-512 and wasm, with tests comparing SIMD and scalar output;
- untrusted-input hardening: configurable `Limits`, a per-frame work budget, about 3,000 lines of
  denial-of-service tests;
- reuse of static subtrees, an internal renderer-neutral list of frame commands, and an
  alpha-only output mode;
- benchmarked on 17,000+ Telegram stickers against Telegram's 2019 rlottie and ThorVG: 23–70% less
  frame time depending on device and size.

Its scope is deliberately narrow: shape, null, precomp and solid layers; masks and mattes; trim,
round corners and repeater. It has no image or text layers, merge paths, offset/zig-zag/pucker,
blend modes, effects, dotLottie or dynamic properties by key path. It aims to match **Telegram's
2019 rlottie** pixel for pixel, not lottie-web.

What this means for Lottier:
- **tlottie, not rlottie, is the speed bar.** Benchmarks compare against both (§5).
- **Lottier's reason to exist is breadth and structure**: the full spec rendered like lottie-web,
  dotLottie, images and text, dynamic properties, several crates with a public display list for
  other backends. A tlottie clone with a different name would have no reason to exist (D4).
- tlottie is MIT, so reading it is fine and adapting an idea with credit (in the source file and
  `THIRD_PARTY.md`) is allowed. Its DoS tests and Telegram-specific compatibility fixes are a good
  list of cases to cover.

### rlottie forks

Telegram's copy of rlottie is LGPL-2.1 and its code must not be copied. Its list of crash fixes is
still useful as a list of malformed-input cases to add to our tests and fuzz seeds. Samsung's
rlottie is MIT (with bundled parts under their own licences); if any algorithm is adapted closely
from it, credit it in the source file and in `THIRD_PARTY.md`.

---

## 3. Architecture

### 3.1 Pipeline

```mermaid
flowchart TD
    bytes["bytes: .json / .tgs / .lottie"]
    comp["<b>Composition</b><br/>immutable, Send + Sync, shared with Arc"]
    player["<b>Player</b><br/>one per playback; owns caches and scratch buffers<br/>Send, not Sync"]
    dl["<b>Display list</b> (backend-neutral)<br/>fill path / stroke path / push mask / push matte / push layer…"]
    raster["lottier-raster<br/>our CPU rasterizer: the main backend"]
    skia["tiny-skia backend<br/>tests only, a second opinion"]
    gpu["GPU backends (vello / wgpu)<br/>later, not in v1"]
    surface["<b>Surface</b><br/>caller's pixel buffer: width, height, stride, format"]

    bytes -->|"lottier-format: decompress (gzip, zip), parse, validate,<br/>report unsupported features"| comp
    comp -->|"load-time compile: resolve precomps and parents, mark static/animated,<br/>visibility ranges, easing tables, gradient stop tables"| player
    player -->|"evaluate(frame): interpolate properties, build paths, apply modifiers<br/>(trim, round corners, offset, repeater, merge), transforms, opacity"| dl
    dl --> raster
    dl -.-> skia
    dl -.-> gpu
    raster --> surface
```

### 3.2 Crates (Cargo workspace)

| Crate | Role | `no_std` + `alloc` |
|---|---|---|
| `lottier-geom` | Points, affine transforms, paths, cubic beziers, flattening, stroking, dashing, path measuring and trimming | yes |
| `lottier-format` | Lottie data model and parser; `.tgs` (gzip) and dotLottie (zip) containers behind features | yes (containers too, D38) |
| `lottier-scene` | Load-time compile and per-frame evaluation; produces the display list | yes |
| `lottier-raster` | Coverage rasterizer, span masks, compositing, gradients, image sampling, SIMD | yes |
| `lottier` | Public facade: `Composition`, `Player`, `Surface`, errors, features | yes |
| `lottier-capi` | C API (`cbindgen` header), shipped as `cdylib` and `staticlib` | no |
| `lottier-cli` | `lottier render/info/bench/diff`: PNG frames, APNG/GIF/WebP, feature report | no |
| `lottier-wasm` | `wasm-bindgen` bindings plus a small JS wrapper | no |
| `xtask` | Corpus download, golden image generation, benchmarks against rlottie, release chores | no |

Start with `lottier-geom`, `lottier-format`, `lottier-raster` and `lottier`; split
`lottier-scene` out of `lottier` once its boundary is clear. Bindings come later.

How the crates depend on each other (solid: exists; dashed: planned):

```mermaid
flowchart BT
    geom[lottier-geom]
    format[lottier-format]
    raster[lottier-raster]
    scene[lottier-scene]:::planned
    facade[lottier]
    cli[lottier-cli]
    capi[lottier-capi]
    wasm[lottier-wasm]
    xtask[xtask]

    facade --> geom
    facade --> format
    facade --> raster
    facade -.-> scene
    scene -.-> geom
    scene -.-> format
    raster --> geom
    cli --> format
    cli --> facade
    capi --> facade
    wasm --> facade
    xtask --> format

    classDef planned stroke-dasharray: 5 5
```

Arrows point from a crate to what it depends on. `lottier info` and `xtask` read files with
`lottier-format` directly; `lottier render` uses the facade (M4 S4).

### 3.3 Data model (`lottier-format`)
Recorded in [ADR 0002](docs/adr/0002-immutable-index-based-model.md).

- **Arena and indices, not pointers.** Layers, shapes and assets live in `Vec`s inside the
  `Composition` and refer to each other by typed indices (`LayerId(u32)`, `AssetId(u32)`). No
  `Rc`/`Arc` inside the model, no cycles, cheap to share.
- **Properties are enums of static or animated values.**
  `Property<T> = Static(T) | Animated(Track<T>)`. Most properties in real files are static; the
  static case costs one branch and no lookup.
- **Tracks are stored as structure-of-arrays**: keyframe times in one `Vec<f32>`, values in
  another, easing in a third. Lookups touch less memory.
- **Shape data (bezier paths) is stored once** in a shared buffer of points, with keyframes
  pointing into ranges of it, instead of one allocation per keyframe.
- **Lenient where real files are messy, strict where safety matters.** Accept the known variants
  (a value given as a number or a one-element array, old and new keyframe layouts, `"s"` arrays
  versus scalars). Reject or clamp anything that could explode memory or time (see 3.8).
- **Unknown and unsupported fields are recorded**, not silently dropped, in a `FeatureReport`
  (for example: expressions present, 3D layer, unsupported effect type, text layer without fonts).

How a `Composition` is laid out: every item lives in one arena and is reached by a typed index
or a contiguous range, never a pointer.

```mermaid
flowchart LR
    subgraph C["Composition"]
        root["root: LayerRange"]
        layers[("layers: Vec&lt;Layer&gt;<br/>parent, matte source: LayerId<br/>of another layer in the same list")]
        shapes[("shapes: Vec&lt;Shape&gt;<br/>a group's children: ShapeRange")]
        assets[("assets: Vec&lt;Asset&gt;")]
        points[("points: Vec&lt;Vec2&gt;")]
        grad[("gradient_data: Vec&lt;f32&gt;")]
    end

    root -->|LayerRange| layers
    layers -->|"shape layer: ShapeRange"| shapes
    layers -->|"precomp / image layer: AssetId"| assets
    assets -->|"precomp asset: LayerRange"| layers
    shapes -->|"path: start + len"| points
    shapes -->|"gradient: DataRange"| grad
```

Every animatable value is a `Property<T>`:

```mermaid
flowchart LR
    P["Property&lt;T&gt;"] --> S["Static(T)<br/>most properties: one branch, no lookup"]
    P --> A["Animated(Box&lt;Track&lt;T&gt;&gt;)"]
    A --> T["Track&lt;T&gt; (structure of arrays)<br/>times: Vec&lt;f32&gt;<br/>values: Vec&lt;T&gt;<br/>easing: Vec&lt;Easing&gt;<br/>axis_easing, spatial"]
```

Loading a file (M1). Limits are counted while reading; only the ones that need the whole file
are checked after parsing.

```mermaid
flowchart TD
    input["input bytes"] --> size{"larger than<br/>max_input_bytes?"}
    size -->|yes| err["Error (offset + JSON path)"]
    size -->|no| bom["skip UTF-8 BOM"]
    bom --> json["JSON reader (pull, byte offsets)"]
    json --> visitors["object readers with a parse context:<br/>arenas, limit counters, JSON path, FeatureReport"]
    visitors -->|"wrong type, bad number,<br/>count over a limit"| err
    visitors --> validate["validate"]
    validate --> refs["resolve parents, refIds and track mattes per layer list"]
    refs --> cycles["break parent and precomposition cycles"]
    cycles --> whole["whole-file limits: precomposition depth and instances,<br/>compounded repeater copies"]
    whole -->|over a limit| err
    whole --> done["Composition + FeatureReport"]
    refs -. "unusable reference:<br/>dropped with a warning" .-> done
```

### 3.4 Evaluation (`lottier-scene`)
- **Load-time compile step** turns the `Composition` into a flat "render program": layers in draw
  order, parent chains resolved, precomps linked, track mattes paired, and per-node flags for
  "static", "animated" and "visible in frame range [a, b)".
- **Per-frame evaluation** walks only nodes visible at that frame. Results that don't change
  (static transforms, static paths) are computed once and kept in the player.
- **Cached coverage for static subtrees.** If a whole layer or group is static, including its
  transform, its rasterized coverage is kept and reused until the output size changes. For typical
  stickers with static backgrounds this skips most of the drawing work.
- **Keyframe lookup** is a binary search over the track's times. A per-track cursor (the last
  keyframe used, O(1) in sequential playback) was planned here and measured in M5.1: on corpus
  tracks (median 3 keyframes) it cannot save 1% of a frame, so it is not built (D29).
- **Modifiers** (trim paths, round corners, offset path, zig-zag, pucker/bloat, twist, repeater;
  merge paths after v1, D26) are applied in the spec's order on the geometry types from `lottier-geom`.
- **Dynamic properties.** Callers can override properties by key path (`"**.Fill 1.Color"`), as
  rlottie and lottie-ios allow. Overrides live in the player, never in the shared composition.
  Telegram-style colour replacement becomes a special case of this.

### 3.5 Rasterizer (`lottier-raster`)
- **Coverage, not supersampling.** Curves are flattened to lines with a tolerance in device pixels
  (0.25 px by default, adaptive by curvature). Lines accumulate signed area and cover per cell,
  the method used by FreeType, font-rs and stb_truetype, which gives exact anti-aliasing in one pass.
- **Sparse output.** Coverage comes out as sorted runs (spans) per row, so empty space costs
  nothing. Both non-zero and even-odd fill rules.
- **Span masks.** Masks (add, subtract, intersect, difference, with opacity and feather) and track
  mattes (alpha, inverted alpha, luma, inverted luma) are done as operations on span lists where
  possible, and fall back to an offscreen layer only when needed (luma mattes, blend modes,
  layer opacity on overlapping content).
- **Tiles.** Work is organised in horizontal bands (for example 16 or 32 rows) so the working set
  stays in L1/L2 cache, and so bands can later be rendered in parallel without locks.
- **Compositing** on premultiplied 8-bit colour in 16-bit lanes, 4 to 16 pixels at a time.
  Blend modes from the spec (normal, multiply, screen, overlay…), normal first.
- **Gradients** (linear and radial, with highlight) use a 256-entry colour table per gradient,
  rebuilt only when stops change, with opacity stops merged in.
- **SIMD** in one internal module with a portable scalar version, plus `core::arch` versions for
  NEON (aarch64), SSE2/AVX2 (x86_64, detected at run time) and SIMD128 (wasm). Every SIMD
  function has a test that compares it with the scalar version. This module is the only place
  `unsafe` is allowed.

### 3.6 Public API sketch

```rust
use lottier::{Composition, Player, Surface, PixelFormat};

let comp = Composition::from_slice(&bytes)?;          // detects JSON / .tgs / .lottie
println!("{}x{}, {} frames at {} fps", comp.width(), comp.height(),
         comp.frame_count(), comp.frame_rate());
for f in comp.feature_report().unsupported() { eprintln!("unsupported: {f}"); }

let mut player = Player::new(comp.clone());           // comp is cheap to clone (Arc)
player.set_property("**.Fill 1.Color", Color::rgb(1.0, 0.2, 0.2))?;

let mut pixels = vec![0u8; 512 * 512 * 4];
let mut surface = Surface::new(&mut pixels, 512, 512, 512 * 4, PixelFormat::Rgba8Premul)?;
player.render(frame, &mut surface)?;                  // frame: f32, sub-frames allowed
```

- `render` returns the dirty rectangle (the part that changed since the previous frame rendered by
  this player) so callers can upload less to the GPU.
- Errors are a single `lottier::Error` enum; nothing panics on bad input.
- The C API mirrors this with opaque handles. It is designed so an rlottie user can switch with
  small changes, without copying rlottie's API exactly.

### 3.7 Threading and memory
- `Composition`: immutable, `Send + Sync`, shared with `Arc`. Parse once, render from many threads.
- `Player`: `Send`, not `Sync`. One per thread or per on-screen animation.
- Optional `parallel` feature (rayon): render bands of one frame in parallel, or pre-render a range
  of frames in parallel. Off by default. No threads are ever started without the caller asking.
- Steady state has no heap allocation per frame: scratch buffers are kept in the player and
  reused. A test with a counting allocator enforces this.

### 3.8 Limits for untrusted input
Configurable through `LoadOptions`, with safe defaults:
- maximum input size (compressed and decompressed, which also stops zip/gzip bombs)
- maximum layers, shapes, keyframes and path points
- maximum precomp nesting depth, and detection of precomp and parent cycles
- maximum canvas size and maximum output surface size
- maximum repeater copies and maximum dash segments per path
- frame rate and frame range checks (no NaN, infinity or negative durations)

---

## 4. Feature scope

The [Lottie specification](https://lottie.github.io/lottie-spec/) and its JSON schema are the
primary reference; lottie-web behaviour decides the cases the spec leaves open.

| Feature | v1 | Later |
|---|---|---|
| Shape layers: rectangle, ellipse, polystar, path | ✅ | |
| Fill, stroke (caps, joins, miter limit, dashes) | ✅ | |
| Linear and radial gradients (fill and stroke), highlight | ✅ | |
| Groups and transforms (anchor, position incl. separated, scale, rotation, skew, opacity) | ✅ | |
| Parenting, null layers, solid layers | ✅ | |
| Precomposition layers, time remapping, time stretch, start offset | ✅ | |
| Masks (all modes, opacity, expansion) | ✅ | Feather |
| Track mattes (alpha, inverted alpha, luma, inverted luma), including the newer `tp` field | ✅ | |
| Trim paths (simultaneous and individual) | ✅ | |
| Repeater, round corners | ✅ | |
| Merge paths | Ignored, as lottie-web (D26) | ✅ boolean operations |
| Offset path, zig-zag, pucker/bloat, twist | | ✅ |
| Layer blend modes | Normal, multiply, screen | All |
| Image layers (embedded base64 and dotLottie assets; PNG, JPEG, WebP) | ✅ (feature `images`) | |
| Telegram `.tgs` (gzip) | ✅ (feature `gzip`) | |
| dotLottie `.lottie` (zip, manifest, multiple animations) | ✅ (feature `dotlottie`) | Themes and slots |
| Dynamic properties by key path | | ✅ (M9, D50) |
| Markers (named segments) | ✅ | |
| Text layers | | ✅ glyph outlines through `skrifa`, with font provided by caller |
| Layer effects (fill, tint, tritone, drop shadow, gaussian blur) | | ✅ |
| Expressions | | Optional feature, see Milestone 9 |
| 3D layers and cameras | ❌ | |

---

## 5. Testing and quality

- **Unit tests** per crate for the maths: bezier evaluation, flattening error bounds, stroker
  output, keyframe interpolation and easing, colour and blending maths.
- **Feature fixtures.** Small hand-written Lottie files, one feature each, in `tests/fixtures/`.
  We write these ourselves, so their licence is never in question.
- **Golden images.** For every fixture and every corpus file, render chosen frames and compare with
  stored reference PNGs using a perceptual metric (FLIP, our own implementation in `xtask`: D21)
  with a per-file threshold, not exact bytes, since anti-aliasing differs slightly between
  renderers.
  - References come from lottie-web (run headless with Playwright), which is the closest to After
    Effects behaviour. rlottie (through its C API, used only by `xtask`, never shipped) is a second
    reference and the speed baseline.
  - `cargo xtask golden --update` regenerates them; a diff report (HTML with side-by-side images)
    is written to `out/`.
- **Corpus.** A list of public animations with their licences and source URLs in
  `corpus/manifest.toml`, downloaded by `cargo xtask corpus`; files are committed only when their
  licence allows. Includes the malformed inputs behind the crash fixes in Telegram's and Samsung's
  rlottie history.
- **Fuzzing** with `cargo-fuzz`: parser, containers, and full parse-plus-render of a few frames.
  Run briefly in CI on each PR and longer on a schedule. Every crash becomes a regression test.
- **Property tests** (`proptest`) for geometry: flattening stays within tolerance, trim of [0, 1]
  equals the input, stroking never produces NaN.
- **Miri** on the non-SIMD parts of `lottier-geom` and `lottier-raster`.
- **Benchmarks** with `divan`: parse time, first frame, steady-state frame, memory, for the corpus
  at 64, 256, 512 and 1024 px. `cargo xtask bench-compare` runs the same files through Lottier,
  rlottie (Samsung's current version and Telegram's 2019 version) and tlottie, and writes a
  comparison table.
- **CI** (GitHub Actions): fmt, clippy (`-D warnings`), tests on macOS aarch64, Linux x86_64 and
  Windows; `wasm32` build; `cargo deny` (licences and advisories); MSRV check; short fuzz run.

---

## 6. Engineering rules
- Rust edition 2024. MSRV is set when the first version is published and only raised on purpose.
- `#![forbid(unsafe_code)]` in every crate except `lottier-raster`, where `unsafe` is limited to
  the `simd` module and every block has a `// SAFETY:` comment.
- No `unwrap`/`expect`/indexing that can panic on data that came from a file. Clippy lints
  (`unwrap_used`, `indexing_slicing` in the parser and scene code) enforce it.
- `f32` for geometry and rendering (enough precision at screen sizes and faster with SIMD); `f64`
  only where error builds up, such as long path-length sums for trim paths.
- Every optimisation lands with a benchmark that shows it helps; keep the simpler version if it
  doesn't.
- Public API changes are recorded in `CHANGELOG.md`; architecture decisions that are hard to reverse
  get a short ADR in `docs/adr/NNNN-title.md`.

---

## 7. Decisions

Each entry: what was decided and why. Record new ones here (and as an ADR if significant).

- **D1. Written from scratch, not ported.** rlottie is a reference for behaviour and edge cases,
  not a source to translate. This lets us choose an arena model, no global state, and a
  backend-neutral display list.
- **D2. Own rasterizer as the main backend** ([ADR 0005](docs/adr/0005-own-rasterizer.md)). Speed is a main goal and the rasterizer is where
  most of the time goes; owning it lets us do span masks, cached static coverage and band-based
  parallelism. tiny-skia is used only in tests as a second opinion.
- **D3. No global state, no threads by default** ([ADR 0006](docs/adr/0006-no-global-state-no-threads.md)). Embedders (mobile apps, browsers, game engines)
  want control over threads and caches.
- **D4. Lottier is built separately from tlottie, as the full-spec renderer** (decided 2026-12-24).
  Rejected: contributing to tlottie (its scope and direction are its author's, and it aims at
  2019-rlottie pixel parity rather than lottie-web behaviour), and starting from tlottie's code (it
  would bring that parity goal and its single-crate structure with it). tlottie stays a reference
  and the speed bar for the shape-only subset (§2, goal 2).
- **D5. Licence: MIT** (decided 2026-12-24; [ADR 0007](docs/adr/0007-mit-licence.md)). Same licence as Samsung rlottie and tlottie, so ideas
  adapted from them with credit stay compatible. Rules out copying LGPL code, which we don't do.
  Every crate sets `license = "MIT"`; `cargo deny` allows only licences compatible with MIT.

- **D6. JSON parser: a hand-written pull reader** (decided 2026-12-24 as `serde_json` with
  hand-written visitors, [ADR 0001](docs/adr/0001-json-parser.md); changed 2026-12-25 by
  [ADR 0008](docs/adr/0008-hand-written-json-reader.md), which supersedes it; in place since
  planning-parser.md B4). One pass of our own reader (`parse/reader.rs`, safe Rust,
  `no_std + alloc`), driven by one reader per object (`Read`) that builds the model directly,
  with limits enforced while reading. Reason: after a first speed pass the per-file median was
  still 1.13x rlottie and 1.26x tlottie, mostly the cost per value of serde's visitor interface;
  the reader builds an identical model 12-20% faster on whole files, with exact byte offsets and
  two fewer dependencies (planning-parser.md PD2). Its rules (ADR 0008; planning-parser.md PD1,
  PD3): strict RFC 8259 syntax, also inside skipped values; nesting limited to 127 where the
  parser descends, none on skipped values; a syntax error points at the first byte where the
  input stops being valid JSON, any other error at where the value its JSON path names starts;
  syntax messages keep serde_json's wording, wrong-type errors read "expected X, found Y".
  Checked by an independent JSON grammar checker, a path resolver and fuzzing. `simd-json` was
  measured and rejected (planning-parser.md D1, PD6): its first stage alone is no faster.
- **D7. Static vs animated is decided from the shape of `k`, not from `a`** (decided 2026-12-24),
  as lottie-web does: a number, string, object or array of numbers is static; an array of objects
  is a keyframe list. Colours: 0-255 for exporter versions before 4.1.9 (lottie-web's rule), and
  otherwise divided by 255 when a channel is above 1 (a heuristic for hand-edited files);
  `#rrggbb` strings are accepted.
- **D8. Shape items are read into one superset record** (decided 2026-12-24). Some keys change
  meaning with `ty` (`r`, `c`, `s`, `e`, `a`, `or`, `d`, `ml`) and `ty` may come last, so those keys
  are read in a generic form and converted once `ty` is known. Every value is read once, with no
  buffering or re-parsing, which keeps late-`ty` input linear (a tlottie DoS case).
- **D9. Lenient on references, strict on structure** (decided 2026-12-24;
  [ADR 0004](docs/adr/0004-lenient-references-strict-structure.md)). A reference that cannot
  be used (missing or self parent, missing or wrong-kind asset, a matte with no matte layer, a link
  closing a parent or precomposition cycle) is dropped with a warning, matching what lottie-web
  ends up doing; values of the wrong JSON type are errors with a path, except in a few places real
  files proved messy (effect and layer style types written as strings, strings in `sy`, objects
  where a generic value was expected). Warnings are grouped by kind with a count, so a file cannot
  flood the report.
- **D10. Limits beyond planning.md §3.8** (decided 2026-12-24;
  [ADR 0003](docs/adr/0003-limits-enforced-while-parsing.md)). Besides the listed limits,
  `LoadOptions` bounds masks, effects, gradient stops per value, star points and **expanded
  precomposition instances** (a precomposition used N times counts N times; stops fan-out files).
  Counts are checked while reading; precomposition depth and instances and compounded repeater
  copies (stacked and nested repeaters multiply) need the whole file and are checked right after
  parsing.
- **D11. Corpus policy** (decided 2026-12-24). `corpus/manifest.toml` pins each source to a commit
  and each file to a SHA-256. Only the Lottie spec's samples (MIT sample code) are committed; the
  rest (lottie-web, Samsung rlottie examples whose individual origins are unclear, lottie-ios,
  Skia) are downloaded into a gitignored cache.
- **D12. Invalid UTF-8 is read as `?` with a warning, not rejected** (decided 2026-12-25). The
  whole input is checked for UTF-8 once (so strings are not checked again one by one; per-file
  median -5.6%, measured on serde_json's `&str` reader; the reader of D6 does the same). Each
  invalid byte is replaced by `?`, one byte for one, so error offsets stay exact, and
  `WarningKind::InvalidUtf8` is reported. Reason: browsers decode
  such files with replacement characters and lottie-web plays them (and rlottie does not check),
  while before Lottier rejected them only when the bad bytes sat in a string it kept. Invalid
  bytes outside strings are still a syntax error at the same offset.
- **D13. The parser is optimized fully before M2 starts** (decided 2026-12-25). The work, its
  exit criteria (faster than rlottie and tlottie per file on the shared corpus, no weak size
  bucket, nothing lost) and its results log are in [planning-parser.md](planning-parser.md).
  M2 starts when that plan is marked done. **Done on 2026-12-26:** per-file median 0.752x rlottie and
  0.807x tlottie, total 77 ms against 194 and 137 ms ([docs/benchmarks.md](docs/benchmarks.md)).
- **D14. Own `f32` geometry types in `lottier-geom`** (decided 2026-12-26, was O3;
  [ADR 0009](docs/adr/0009-own-f32-geometry.md)). `Point`, `Affine`, `Rect`, `Path` and the
  bezier, flattening, stroking, dashing and trimming code are ours, with no runtime dependency.
  Rejected: `kurbo`, which is excellent but `f64`-based and broader than we need, while the
  rasterizer wants `f32`. kurbo's flattening and stroker, tiny-skia's stroker and tlottie are read
  as references, credited where an algorithm is adapted closely. Tests use two dev-only
  dependencies: `proptest` (property tests, §5) and `tiny-skia` (the stroke comparison in M2's
  exit criterion; BSD-3-Clause). `core` has no `sqrt`, `sin`, `cos`…, so `no_std` builds call
  `libm` (pure Rust, MIT OR Apache-2.0) and `std` builds the standard library, behind one internal
  `math` module; `libm` is a plain dependency because Cargo cannot enable one only when a feature
  is off. Declaring the C functions, as tlottie does, would need `unsafe`.
- **D15. Shape direction `d` is kept as written; its meaning is decided per shape** (decided
  2026-12-26, was O10). The model's `Direction` is `Missing`, `Clockwise` (1), `Two`,
  `CounterClockwise` (3) or `Other`, and two methods give lottie-web's reading:
  `reversed_rect()` (rectangles run clockwise only for 1 and 2, so a missing `d` is reversed,
  which follows from lottie-web's `d === 1 || d === 2` test) and `reversed()`
  (ellipses and stars: reversed only for 3). lottie-web ignores `d` on bezier paths. Before, the
  parser read 2 as reversed and a missing `d` as normal, and could not tell missing from 1, so a
  trimmed or dashed rectangle without `d` would have run the wrong way. The scene (M4) calls these
  methods and passes `lottier_geom::Direction` to the shape builders.
- **D16. Surfaces are premultiplied RGBA8 or BGRA8** (decided 2026-12-26, was O8;
  [ADR 0010](docs/adr/0010-premultiplied-rgba8-bgra8-surfaces.md)). `PixelFormat::Rgba8Premul`
  and `Bgra8Premul`. Inside, everything is premultiplied RGBA; the channel order is applied only
  when pixels are loaded and stored, so the loops are shared. Colour maths runs on the stored
  (sRGB-encoded) values, as browsers blend. BGRA covers Windows DIBs, Android bitmaps and
  rlottie's ARGB32 buffers. Straight-alpha output can come later as a conversion helper.
- **D17. The rasterizer is checked against an exact reference, and accepts the signed-area
  method's error on overlapping outlines** (decided 2026-12-26). tiny-skia anti-aliases in steps
  of 1/16 of a pixel, so M3's exit compares with an exact coverage reference in the tests instead
  (`f64`; each pixel row cut into strips at segment ends and crossings, the area inside the fill
  integrated in closed form in each pixel: first planned as 256 sampled sub-scanlines, made
  exact in R1 because sampling near-horizontal edges came within 1/512 of the 1/255 budget), and
  paint, masks and blending with the `f64`
  formulas applied to it. tiny-skia is not a dependency of `lottier-raster`. Accumulating signed
  area and cover per cell (§3.5; FreeType, font-rs, rlottie) is exact only where the winding
  inside a pixel stays within 0 and one sign of 1 (a pixel half at +1 and half at -1 sums to 0):
  a pixel holding a real boundary and an interior overlap edge (stroke inner corners, strokes wider than their shape, overlapping sub-paths, even-odd
  overlaps) is over-counted even after clamping. That is kept, because it is the fastest method
  and what rlottie does: the exit requires 1/255 where the winding stays within 0 and ±1, and on
  overlapping outlines allows error only in pixels holding an overlap edge, with the measured
  maximum and a total-area bound recorded in R7. Rejected: an exact fallback for cells with
  crossing windings (more code and cost, for a difference FreeType users do not see), and a
  sub-scanline rasterizer like Skia's (slower, and inexact on plain edges). `lottier-raster`
  depends on `lottier-geom` and on `libm` through its own `math.rs` (as D14); its dev-only
  dependencies are `proptest` and `divan`, both already in the workspace.
- **D18. Gradients follow lottie-web's SVG renderer** (decided 2026-12-26, in R3). Colour stops
  and opacity stops are two independent gradients, each interpolated in straight values, then
  multiplied. lottie-web merges the opacity into `stop-opacity` when the two stop lists share
  their positions and otherwise draws the opacity as a separate gradient in a mask; with Chrome
  interpolating stops unpremultiplied (Skia's default for SVG and Canvas), both come to
  `colour(t) × opacity(t)`. lottie-web's canvas renderer drops opacity stops that do not match
  the colour stops; that is not followed. Stops are clamped to [0, 1] and an offset below the
  previous one is raised to it (SVG); positions are not rounded to whole percent and colours not
  to 8 bits before interpolating, as lottie-web does. Extend is pad. The radial highlight is
  lottie-web's: focal point at `s + |e − s|·clamp(h/100, ±0.99)` in the direction of the angle
  from `s` to `e` plus `a`, focal radius 0, circle centred on `s` through `e`. A zero-length
  or zero-radius gradient paints its last colour (SVG); a singular transform paints nothing. The
  256-entry table (§3.5) is checked against the paint as stored, as solid fills are; against
  the continuous gradient it is within 2/255 (R3). Confirmed against lottie-web renders in M4
  S6: inside linear and radial gradient fills and strokes, with a highlight and with opacity
  stops at other positions than the colour stops, every pixel is within 2/255 of Chrome's
  (which dithers gradients), and the highlight sits in the same place.
- **D19. Mask operations in the rasterizer; the mapping from Lottie is the scene's** (decided
  2026-12-26, in R4). Read from lottie-web's `mask.js`: add paints the mask white over what is
  accumulated (`A + M − A·M`), subtract black (`A·(1 − M)`), intersect uses the mask as an alpha
  mask over everything accumulated so far (`A·M`); lighten, darken and difference have no code of
  their own and are drawn as add. A mask's opacity is the path's `fill-opacity`, and an inverted
  mask adds the composition rectangle to the same path, so the outside gets the opacity:
  `o·(1 − M)`. The accumulation starts empty, or full when the first drawn mask is subtract or
  intersect. Expansion is a stroke of twice the amount (positive) or an erode filter (negative).
  The canvas renderer ignores modes, opacity and expansion (one clip path), so the SVG renderer
  is the reference. `lottier-raster` offers the operations on coverage (with lighten as max,
  darken as min, difference as `abs(A − M)`, their After Effects meaning) and value inversion;
  the scene (M5) decides the start value and whether lighten, darken and difference follow
  lottie-web (add) or After Effects. One lottie-web quirk is left for M5 to decide: its
  inversion is geometric with the non-zero rule, so it only inverts when the mask path winds
  opposite to the rectangle. (All three settled in D31.)
- **D20. Track mattes: the SVG renderer's luminance, After Effects' inverted luma** (decided
  2026-12-26, in R5). Read from lottie-web: an alpha matte (`tt` 1) is an SVG alpha mask; inverted
  alpha (2) maps the matte's alpha a to 1 − a (a component-transfer filter); luma (3) is the
  browser's luminance mask, with no colour matrix of lottie-web's own. lottie-web's SVG renderer
  has no code for inverted luma (4): the layer points at a mask that is never created. Its canvas
  renderer does luma with its own matrix (0.3 R + 0.3 G + 0.3 B, weights summing to 0.9) and
  inverts with `source-out`. Lottier follows the SVG renderer: luma is the CSS Masking luminance
  (0.2125 R + 0.7154 G + 0.0721 B) of the premultiplied pixel, so luminance times alpha, and
  inverted luma is 255 − luma (After Effects; transparent counts as black, so it shows the
  layer). Confirmed in M4 S6: Chrome computes the luminance mask on the stored sRGB values, not
  in linear light. In a lottie-web luma matte of grey and primary bands over opaque white, the
  output alpha is 51, 102, 127, 153 and 204 for greys 0.2-0.8 (linear light would give 8 for
  0.2), and 54, 182 and 18 for pure red, green and blue: the CSS weights times 255.
  (`tests/fixtures/scene-luma-matte.json`; compared since M5.5, at 0.0000.)
- **D21. Golden images: lottie-web through Playwright, our own FLIP, the `png` crate** (decided
  2026-12-26, for M4). References come from lottie-web 5.13.0's SVG renderer in headless
  Chromium, driven by a Node script in `tools/golden/` (Playwright and lottie-web pinned with a
  lockfile), called by `cargo xtask golden --update`. References of our own fixtures are
  committed, so CI and `cargo xtask golden` need no Node; corpus references are downloaded into
  the cache like the corpus. Rejected: driving Chrome from Rust (chromiumoxide, headless_chrome: a
  large async dependency tree, and Chrome is still needed) and rlottie references (lottie-web is
  the behaviour reference, §5). The metric is FLIP for LDR images, written in `xtask` from the
  published paper (Andersson et al., 2020) with no dependency. Rejected: `dssim-core` (AGPL-3.0,
  not allowed by `deny.toml`), `nv-flip` (bindings to NVIDIA's C++, so building `xtask` would need
  a C++ compiler) and `image-compare` (SSIM on top of the large `image` crate). PNG encoding
  (`lottier render`) and decoding (`xtask golden`) use the `png` crate (MIT OR Apache-2.0),
  which D39 also picks for image layers in M7. It is not a dependency of the `no_std` crates.
- **D22. `max_dashes` is a `LoadOptions` field** (decided 2026-12-26, was open in G6). The most
  dashes one stroke may draw before it is drawn solid (`Dashing::TooManyDashes`), default
  100 000 per path. It travels with the composition to the scene. §3.8 already lists dash segments
  per path as a `LoadOptions` limit, and callers tune it as they do the others. Rejected: a fixed
  constant in the scene (the only limit callers could not tune).
- **D23. Layer order, transforms and the viewport follow lottie-web's SVG renderer** (decided
  2026-12-26, in S1). Read from lottie-web 5.13.0: a transform is, applied in this order,
  translate by minus the anchor, scale by `s/100`, skew (`skewFromAxis(-sk, sa)`: rotate by the
  axis, shear x by `-tan(sk)`, rotate back), rotate by `r` clockwise, translate by the position
  (`TransformProperty.js`; its matrices multiply row vectors, so each call appends a later step).
  A layer's matrix is its own followed by each parent's up the chain; its opacity is its own
  only, on its own `<g>` (`TransformElement.renderTransform`, `SVGBaseElement`). Layers draw from
  the last in the list to the first; `hd` and `td` layers do not draw but can be parents; a layer
  draws when `ip ≤ f < op` in composition frames (`checkLayerLimits` compares local time with
  `ip - st` and `op - st`); a layer at opacity 0 is not drawn (`hideOnTransparent`). The
  composition is fitted into the surface as `preserveAspectRatio="xMidYMid meet"` (uniform
  scale, centred) and clipped to its rectangle (the root `clipPath` in `SVGRendererBase.js`), so
  margins stay empty. On 3D layers only `rz` is used. Values are divided by 100, not multiplied
  by 0.01 as lottie-web does in `f64`, so that `f32` gives the nearest value (20% is 0.2, not
  0.19999999).
- **D24. Shape trees follow lottie-web's SVG renderer, except hidden groups** (decided
  2026-12-26, in S2). Read from `SVGShapeElement.searchShapes` and `SVGElementsRenderer`: a
  group's items are walked from last to first, and each paint (`fl`, `st`, `gf`, `gs`) becomes a
  `<path>` in the `<g>` of the group that holds it, so a paint lower in the file draws on top of
  the ones after it. A paint covers the shapes before it in its group and in the groups nested
  there (a shape takes every paint still open when it is reached; a group's paints close when its
  walk ends), never a sibling group after it. All the shapes one paint covers become one path
  (`d` is their concatenation), filled or stroked once: shapes overlapping under one fill do not
  add up and even-odd applies across them. That path is in the space of the paint's group:
  shapes in nested groups go through those groups' transforms first (`renderPath`), and the
  stroke is outlined there, so the paint's group and layer transforms shape the stroke. A
  group's opacity is set on its `<g>`, a group opacity over the paints and groups inside it, not
  over shapes inside it that a paint outside covers. Colours are written as `rgb()` of
  `floor(c·255)` (`bmFloor`), so solid colours are rounded down to 8 bits; gradient stops are
  not rounded (D18). Dashes: every non-offset entry in file order, the last `o` as the offset
  (`DashProperty`). Exception: lottie-web skips hidden paints (`SVGStyleData.closed`) and hidden
  shapes (`renderPath`) but never tests `hd` on a group, so it draws a hidden group's content;
  the spec says a hidden item is not drawn, and the spec comes first (CLAUDE.md), so Lottier
  skips hidden groups. A group's `tr` is used even when marked hidden, as lottie-web does. In
  the display list an opacity scope becomes a layer only over two or more drawings or with a
  blend mode; over one drawing the opacity is multiplied into it, which composites the same.
- **D25. How the CPU backend draws a display list** (decided 2026-12-26, in S3). Paths are
  rasterized in surface pixels at 0.25 px. A stroke is outlined in path space at
  `0.25 / (|a| + |b| + |c| + |d|)` (that sum bounds how far the transform stretches a length, so
  the outline stays within 0.25 px on the surface without a square root), then filled non-zero.
  The viewport's clip (D23) multiplies each drawing's coverage (`Spans::combine`, intersect)
  when it cuts into the surface, and costs nothing otherwise; SVG clips the composited group
  instead, which differs only in pixels on a fractional clip edge where two drawings overlap.
  A layer covers the surface bounds of what is drawn inside it (path bounds, grown by
  `width/2 · max(miter limit, 1.5)` for strokes, plus a pixel), cut to the clip, not the whole
  surface. Each gradient of a frame has a table slot in order of appearance, rebuilt only when
  its stops differ from that slot's last ones. `Player::render` clears the surface to
  transparent first. Layer blend modes other than normal, multiply and screen draw as normal
  (§4). A layer past `MAX_LAYER_DEPTH` is not pushed and its content draws straight through.
  Steady state: every buffer is kept in the `Player`; display-list paths keep their buffers in
  order (a path gets the one it had last frame), dashes are copied back rather than swapped,
  and the free list makes room while a frame is built. A counting-allocator test checks that a
  second render of a frame allocates nothing.
- **D26. Merge paths are ignored in v1, as lottie-web does** (decided 2026-12-26, for M5). The
  Lottie spec does not define them and lottie-web 5.13.0 registers no `mm` modifier
  (`ShapeModifiers.registerModifier` covers `tm`, `pb`, `rp`, `rd`, `zz`, `op`, `ms`), so the
  shapes draw as if `mm` were absent, and that is what the references show. 53 of the 531 corpus
  files use them. After Effects' meaning (boolean union, subtract, intersect, exclude) needs path
  booleans in `lottier-geom` with no reference renderer to check them, and moves to M9 with the
  other modifiers. `Feature::MergePaths` stays `supported_in_v1` (it renders as the reference
  renders it), and its documentation says it is ignored.
- **D27. How M5's exit is measured** (decided 2026-12-26). The files that count are the corpus
  files that load and whose `FeatureReport` uses no feature with `supported_in_v1() == false`
  (text, effects, expressions, 3D, cameras, layer styles, mask feather, offset path and the other
  later modifiers, blend modes v1 does not draw) and no image, as a layer or an asset (M7;
  settled in M5.2, where a file holding only an unused image asset showed up). Each is rendered
  at its in-point, its middle frame and 3/4 of the way through (rounded down, repeats dropped),
  at its own size fitted within 512 px (never enlarged), and passes within the default
  threshold (0.025) or a per-file one with a reason (`tests/golden/corpus.toml`), as fixtures
  do. At least 90% of the counted files must pass every frame. A reference lottie-web raised
  errors on counts as a failure unless `tests/golden/corpus.toml` excludes the file with a
  reason. Files out of scope are rendered and listed in the report but not counted. Corpus
  references live in the gitignored cache (D21).
- **D28. `lottier` gets its own `math.rs` over `libm`** (decided 2026-12-26, for M5).
  Interpolation needs `sqrt` (spatial bezier lengths), `atan2` (auto-orient) and `floor` (time
  remapping, frame rounding) in the facade crate, and `core` has none of them; `f32::floor` and
  friends compile in tests (std is linked) but break the `no_std` wasm build. As in
  `lottier-geom` (D14) and `lottier-raster` (D17): std builds call the standard library, `no_std`
  builds `libm` (MIT OR Apache-2.0, already in the workspace). Rejected: moving easing into
  `lottier-geom` so the facade needs no float functions (easing is not geometry, and later steps
  need maths in the scene too).

- **D29. Keyframe interpolation follows lottie-web** (decided 2026-12-26, in M5.1). Read from
  lottie-web 5.13.0 (`PropertyFactory.js` `interpolateValue` and
  `KeyframedMultidimensionalProperty`, `ShapeProperty.js` `interpolateShape`, `BezierEaser.js`,
  `bez.js` `buildBezierData`, `TransformProperty.js`, `TransformElement.js`):
  - Keyframe times are in the time of the composition that holds the layer: lottie-web subtracts
    the layer's `st` from the frame and from every keyframe time, so it cancels, and a layer's
    own `sr` does not enter (time stretch applies to a precomposition's content: `CompElement`
    divides the inner time by `sr`; M5.3).
  - Before the first keyframe, the first value; from the last keyframe on, the last value;
    otherwise the segment ending at the first keyframe later than the frame, so a frame on a
    keyframe starts its segment and two keyframes at one time jump there to the second's value
    (the spec allows either). A hold keyframe keeps its value until the next one. A frame that is
    not a number counts as before the first keyframe.
  - Easing is the CSS cubic bezier from `o` to `i`, one curve per component when the handles
    are arrays, the first curve past their length; handles on the diagonal are linear, and 0
    and 1 map to themselves. `t` is solved to 1e-9 (Newton steps inside a bisection bracket)
    where lottie-web runs four Newton steps from an 11-sample table, which agrees within its own
    error. Handle `x` values are clamped to [0, 1], as the spec says they are. Paths and spatial
    points take a single progress, the first curve's.
  - Values mix component by component in straight values: numbers, points, colours, gradient
    numbers (colour and opacity stops as lottie-web's one array, so curve `i` eases number
    `i`), path vertices and tangents. A path keeps the first keyframe's vertex count and closed
    flag at every frame (lottie-web interpolates into a copy of it); a vertex or gradient number
    one keyframe lacks is taken from the other, where lottie-web reads past the array.
  - Spatial tangents (`to`, `ti`, on any point-valued property): the point moves along the
    cubic from the value to the next by arc length, the eased progress choosing the distance
    along a 150-point polyline of it. Tangents whose ends lie on the line between the values
    (determinant within ±0.001, `pointOnLine2D`), or zero tangents between equal values, are
    dropped at load, and the point moves straight with per-component easing. lottie-web's walk
    returns the end for a distance it never reaches (an ease below 0 or above 1), which is
    followed. Hold wins over tangents (lottie-web would throw on a hold keyframe with `to`; none
    in the corpus has one).
  - Auto-orient (layers only) adds `atan2` of the position's motion to the rotation, from 0.01
    frames back to now; from the first keyframe to 0.01 later before it, from 0.05 before the
    last (0.01 for a split position) to the last after it; nothing without keyframes.
  - No keyframe cursor (§3.4): `benches/render.rs` `keyframes` renders 40 shapes with 4 tracks
    each at 64 px, with 2 and with 1000 keyframes per track (values linear in time, so the
    frames are identical). The difference, the whole cost of the binary search at 10 steps, is
    about 5 µs of 38 (≈30 ns a lookup). Corpus tracks have a median of 3 keyframes (p99 41,
    max 239), 1 or 2 steps, where a cursor would save a few nanoseconds a track: under 1% of a
    frame. M6 can revisit with corpus frames.

- **D30. Precompositions and their time follow lottie-web, not the spec's time stretch**
  (decided 2026-12-26, in M5.3; the time rule chosen by the project owner over the spec).
  Read from lottie-web 5.13.0 (`CompElement.prepareFrame`, `SVGCompElement`,
  `SVGBaseElement.createContainerElements`, `RenderableElement.checkLayerLimits`):
  - The time inside a precomposition layer at outer frame `f` is `(f − st) / sr`. The spec
    (layers.md, Time Stretch) writes `f / sr − st`, applies the stretch to the layer's own
    properties too, and with time remapping applies the stretch first. lottie-web, After
    Effects' meaning (`st` is an offset in the parent's frames, the stretch comes after it) and
    Skia's `skottie-time-reverse` test (`st` 600, `sr` −2, which only plays under this rule)
    agree on `(f − st) / sr`, so the spec is not followed. The layer's own transform and range
    stay in the outer time, unstretched. In the corpus 6 precompositions have `sr` ≠ 1, 2 of
    them with `st` ≠ 0; none combines `sr` with `tm`.
  - Time remapping replaces the offset and stretch: `tm` at the outer frame (its keyframes in
    the outer time, like the layer's other properties), in seconds, times the root's frame rate
    (an asset's `fr` is never read); a result equal to the layer's `op` is read as `op − 1`. A
    zero `sr` reads as 1 (lottie-web's `!sr`; the parser warns).
  - The inner layers are evaluated in the inner time: their `ip`/`op`, keyframes and parents
    within the asset's layer list.
  - The content is clipped to the rectangle (0, 0, `w`, `h`) in the layer's own space (the
    `clipPath` on the layer's `<g>`), under its matrix; a clip of no area draws nothing (in
    lottie-web the path is then empty). The backend multiplies each drawing's coverage by the
    clip (and the clips around it), as it does the viewport's (D25), and skips a clip that is an
    axis-aligned rectangle holding the clip around it.
  - Opacity and blend mode cover the content as one group (a layer when needed; folded into a
    single drawing, clip or not, otherwise).
  - Each asset is compiled once however many layers draw it; drawing recurses into it, bounded by
    `LoadOptions::max_precomp_depth` at render as at load, with the instance count checked at
    load (D10).

- **D31. Masks follow lottie-web, except inversion, which follows the spec** (decided
  2026-12-26, in M5.4; inversion, expansion and the lighten/darken/difference modes chosen by
  the project owner). Read from lottie-web 5.13.0 (`mask.js`, `SVGBaseElement`, `DataManager`)
  and the spec (helpers, Mask; constants, Mask Mode), which defines only `n`, `a`, `s`, `i`,
  opacity and `inv`:
  - A layer's masks are in its own space under its matrix (the `mask` is on the layer's `<g>`,
    inside its transform) and multiply everything the layer draws as one group, with the layer's
    opacity and blend mode: the display list's `PushLayer` carries them, and the backend combines
    them with `Spans::combine` (D19) when the layer is popped. A precomposition's masks cover its
    clipped content. A layer with masks is always an offscreen layer (a mask between 0 and 1
    multiplies the group, which per-drawing coverage only matches for one drawing).
  - Masks of mode `n` are skipped and do not count. The coverage starts empty, or full when the
    first counted mask subtracts or intersects (lottie-web's white rectangle). Add, subtract and
    intersect are D19's formulas. Lighten, darken and difference draw as add: lottie-web has no
    code for them, and the spec does not define them (After Effects' max, min and `|A − M|` are
    not followed). Opacity scales the mask's coverage.
  - Inversion is the spec's: `opacity·(1 − M)` everywhere. lottie-web prepends a rectangle the
    root composition's size, at the origin of the layer's space, to the path and fills it
    non-zero, so a path winding the same way as the rectangle inverts to the whole rectangle and
    nothing outside it shows (the quirk D19 left open). Only `cactus.json` inverts in the corpus,
    counter-clockwise and inside the rectangle, where both agree.
  - An open path has no coverage, inverted or not (lottie-web writes an empty `d`); it still
    counts, so an open add mask hides the layer. Files before 4.4.18 mark a closed mask path
    with `cl` on the mask (`DataManager` copies it into the path), read as `closed` already was
    on shapes. lottie-web also writes a closed mask path without its `Z`: the closing segment
    ends at the first vertex, which only an expansion's stroke shows.
  - Expansion (`x`; the spec has none) is lottie-web's, quirks kept. For `x > 0` the path is
    also stroked `2x` wide (miter joins, limit 4, butt caps), open at its first vertex (a notch
    there), at full opacity over the fill at the mask's opacity (no `stroke-opacity`). For
    `x < 0` lottie-web erodes the path, stroked at the default 1 px, by `|x|` with a square
    (`feMorphology`): the edge moves in by `|x| − 0.5`, done as the path minus a stroke of the
    closed path, which matches along straight edges; on curves and diagonal edges the square
    erosion reaches further, and lottie-web's erosion also eats into its composition rectangle
    at the layer's origin, which the spec's inversion does not have. An inverted mask is the
    outside of the path in lottie-web too, so its expansion moves the hole's edge the other way.
    No counted corpus file uses expansion (two files do, both out of scope).
  - A layer that draws nothing adds no masks; a layer past `MAX_LAYER_DEPTH` draws unmasked
    (D25). When no mask can cover more than its adding masks (it starts empty and none is
    inverted), the layer is cut to their bounds.

- **D32. Track mattes follow lottie-web, except where the matte source comes from, which
  follows the spec** (decided 2026-12-26, in M5.5; sources without `td` and hidden sources
  chosen by the project owner). Read from lottie-web 5.13.0 (`SVGRendererBase.buildItem`,
  `SVGBaseElement.createContainerElements`/`getMatte`/`setMatte`, `RenderableDOMElement`) and
  the spec (layers, Mattes and Hidden Layers; constants, Matte Mode):
  - The source is the layer whose `ind` is `tp`, or else the layer just above (the model pairs
    them, D9); a `tp` naming no layer leaves the layer unmatted.
  - The source is drawn as it draws itself, in the same composition at the same time: its
    transform and parents, its opacity, its masks and its range. Out of its range or at opacity
    0 it draws nothing (lottie-web hides its element), so an alpha or luma matte hides the
    layer and an inverted one keeps it whole.
  - The matted layer's own group (its transform, opacity and masks) goes inside a group masked
    by the source, which carries the layer's blend mode (`matteElement`, `setBlendMode`): the
    display list's `PushLayer` (blend), the layer, `PushMatte`, the source, `PopMatte`,
    `PopLayer`; the backend draws the source into a layer of its own and applies it with
    `Canvas::pop_matte` (D20's alpha, inverted alpha, luma and inverted luma). The source's
    blend mode is not used (in lottie-web it blends with nothing inside the mask).
  - The spec does not define `td`, and calls `tp` "the layer used as matte": the named layer is
    the matte whether or not it has `td`; one without `td` also draws by itself. lottie-web only
    gives the source's element the `id` the matte refers to when it has `td`, so its matte is
    then empty (2 counted corpus files, both Skia tests, differ for this).
  - A hidden source (`hd`) is not drawn by itself but still mattes, as the spec says; lottie-web
    never renders a hidden layer, so its matte is empty (no corpus file has one).
  - A source with a matte of its own draws it, up to 4 mattes deep (`MAX_MATTE_DEPTH`); past
    that, sources draw without theirs, so chains and cycles end. lottie-web ignores a `td`
    layer's own `tt` (its element is not inside the masked group).
  - A matte section never adds to the bounds of the layer it mattes. A matted layer that draws
    nothing draws no matte.

- **D33. Trim paths follow lottie-web, except hidden items and a full range with an offset,
  which follow the spec** (decided 2026-12-27, in M5.6; those two and the individual mode's
  space chosen by the project owner). Read from lottie-web 5.13.0 (`TrimModifier.js`,
  `ShapeModifiers.js`, `ShapeElement.renderModifiers`, `SVGShapeElement.searchShapes`,
  `bez.js`) and the spec (shapes, Shape Rendering Model and Trim Path):
  - A modifier changes the shapes themselves, before any paint reads them: lottie-web's trim
    rewrites each covered shape's path, and the spec's render stack applies every modifier
    after the shape (`Index(shape) < Index(modifier)`) whatever the style's index. So every
    paint covering a shape draws it trimmed, a paint placed between the shape and the trim too
    (15 corpus files have one).
  - A trim covers the shapes before it in its group and in the groups nested there, as paints
    do (D24), never a sibling group after it. A shape's modifiers apply nearest first: those
    after it in its own group in file order, then those after that group in the enclosing one
    (lottie-web fills its modifier list walking backwards and runs it backwards; the spec's
    `Trim(Trim(shape))`). Lottier builds each layer's shapes once per frame, in file order,
    into a pool, applies each trim when the walk reaches it, and paints read the pool.
  - Start, end and offset are `TrimRange::lottie`'s (G3): clamped, offset, swapped, rounded to
    1e-4; equal values keep nothing.
  - **Full range (spec):** a clamped start of 0 and end of 100 keep the shape as it is for any
    offset ("rendered as-is"). lottie-web adds the offset first, trims from it round to it, and
    so opens a closed path at the offset (a seam on strokes) and splits an open one there. One
    counted corpus file has this (`issue_1979`, an open path with round caps: no visible
    difference).
  - Simultaneous (`m` 1, or anything but 2): each shape trimmed by the range as a fraction of
    its own length, its sub-paths measured as one. A range past the end wraps to the start; on
    a shape whose last sub-path is closed the two pieces join into one (no seam).
  - Individual (`m` 2) with two or more shapes: the shapes laid end to end in file order (the
    first in the file first), the range taken of their total length, each piece cut on its
    own (`calculateShapeEdges`). Each shape is measured in its own space, before the
    transforms of the groups nested inside the trim's group, so a shape scaled 2x by its group
    counts at its unscaled length (lottie-web; the spec only says "in render order"). Shapes
    no paint covers still count. With one shape, individual is simultaneous.
  - **Hidden items (spec):** a hidden trim does nothing, and hidden shapes add no length and do
    not count as shapes. lottie-web never tests `hd` on a trim (it still trims) and counts a
    hidden shape in individual mode though it does not draw it. No corpus file has either.
  - Lengths: lottie-web measures each cubic with 150 points and rounds cut points to 1/1000;
    `PathMeasure` samples each curve by its shape (up to ~120 points, sums in `f64`). Cut
    points agree within a small fraction of a pixel at corpus sizes (`issue_1847` at 480 px:
    the same extents). A shape whose last sub-path is closed and that has several sub-paths
    (only stacked modifiers make one) would get a straight seam joint in lottie-web where
    `PathMeasure` starts a new piece; no corpus file has one.

- **D34. Repeaters follow lottie-web except for its bugs; round corners follow the spec**
  (decided 2026-12-27, in M5.7; paints after a repeater, negative offsets, stacking and the
  corner rule chosen by the project owner). Read from lottie-web 5.13.0
  (`RepeaterModifier.js`, `RoundCornersModifier.js`, `SVGShapeElement.searchShapes`) and
  confirmed by rendering small cases in it; the spec defines round corners (shapes, Rounded
  Corners) but has no repeater:
  - **Repeater, what is copied:** the items before it in its group (shapes, paints, groups,
    modifiers) become `n` copies, each a group of those items with the copy's transform and
    opacity, placed where the items were. Items after the repeater stay single, and a paint or
    modifier after it covers every copy. `n` is `c` rounded up (`Math.ceil`), none when not
    positive, bounded at render by `max_repeater_copies` with the enclosing repeaters' copies
    counted (D10; eased values can overshoot the keyframes the load check saw). A hidden
    repeater does nothing (as D33). With several repeaters in one group, the last repeats
    everything before it, the earlier ones included (After Effects' meaning).
  - **Copies only (After Effects):** lottie-web leaves the original items in the tree when it
    inserts the copies, so a paint after the repeater draws the original shapes once more (an
    extra copy at offset 0 when the offset is not 0), and a modifier after it also counts them.
    Lottier draws the copies only. 1 corpus file has a paint after a repeater, not counted.
  - **Steps:** copy `k` is `o + k` steps along, `o` the offset. A step rotates by `r` around the
    anchor, then scales by `s` around it, then moves by `p` (lottie-web composes the rotation,
    scale and position matrices in that order; skew is not used). Rotation and position grow
    linearly with the steps; whole steps multiply the scale, a fractional step `f` of the offset
    scales by `s + (1 − s)(1 − f)`, and a negative offset divides by the same factors.
    **Negative whole offsets (correct steps):** lottie-web's loop resets the matrix to identity
    when its step counter is exactly 0 without taking a step, so with `o` = −1 its copies sit
    at −1, 0, 0, 1 steps; Lottier gives −1, 0, 1, 2. 4 corpus files have one, none counted.
  - **Stacking and opacity (lottie-web):** the copies come first in their group, so they draw
    above the items after the repeater. The copy at the front, drawn on top, is copy 0 with
    `m` 1 and copy `n − 1` with `m` 2. Opacity goes by position, not by step: the top copy gets
    the start opacity `so`, the bottom one the end opacity `eo`, linearly between. A copy's
    opacity is a group opacity over the paints inside it (D24). lottie-web reads a missing `m`
    as 2 (`m === 1`); the parser defaults it to 1; every corpus repeater has `m`.
  - Not followed: lottie-web clones the items as JSON after an inner repeater has already
    inserted its copies, so nested and stacked repeaters double copies and give odd
    transforms; and with several repeaters it builds their copies one repeater per frame
    (`renderModifiers` stops after a repeater reloads the shapes). No corpus file nests or
    stacks repeaters.
  - Each layer's copies are built once: the first copy's shapes go into the pool (D33) and are
    copied for the others, so drawing a copy reads the first copy's entries plus the copy's
    stride.
  - **Round corners (spec):** a vertex is rounded when both segments around it are straight:
    lines, or cubics whose handles lie on the line between their ends (within `1e-4` of the
    segment's length). lottie-web instead rounds a vertex whose own two tangents are zero,
    whatever its neighbours do: it rounds a vertex beside a curve that ends with a handle, and
    keeps one between straight segments written with handles (as its own trims write cut
    segments). 1 corpus file differs, not counted. The rest is lottie-web's and the spec's: the
    corner becomes two vertices on its segments at `r` from it but at most half the segment's
    length (lottie-web's `min(length / 2, r)`; the spec's "merge with existing vertices" read
    that way), joined by a cubic with handles towards the old corner `0.5519` times the
    distance to it; the ends of open paths stay; `r` of 0 changes nothing, and a negative one
    too (lottie-web would push the points outward). It runs in each shape's own space, in file
    order with the other modifiers (D33). Vertices are read back from Lottier's paths as
    `push_bezier` writes them; a closed path whose last vertex repeats the first with a curved
    segment into it reads as one vertex there (no corpus file has a corner there).
- **D35. lottie-web's caught errors are recorded; files it cannot draw are excluded, and
  flattening stays at 0.25 px** (decided 2026-12-27, in M5.8, by the owner).
  - lottie-web catches exceptions met while rendering a frame (`AnimationItem.renderFrame`
    fires an `error` event instead), so a reference could be blank with no error recorded.
    `tools/golden/render.mjs` now collects those events into the job's errors; D27 then counts
    the file as failing unless `tests/golden/corpus.toml` excludes it. Re-rendering all 1 534
    corpus references showed 13 counted files with caught errors (the rest are out of scope),
    and changed no other reference beyond two nondeterministic out-of-scope frames and one
    frame of `issue_2330`.
  - Excluded (15): the 11 Skottie phonehub files, valid by the spec (`o` is optional on fills,
    strokes and group transforms; lottie-web's `SVGTransformData` and `SVGFillStyleData` throw
    without it; with `o` written in, lottie-web matches Lottier at frame 0 but for edges);
    `pr_1599` and `issue_1643` (a transform property animated with one keyframe:
    `interpolateValue` reads the missing next keyframe; Lottier holds the value); `pr_1632_1`
    and `pr_1632_2` (keyframe values that are numbers, not arrays, with `i`/`o` null: invalid by
    the spec; lottie-web never sets the value and draws nothing; Lottier keeps reading a number
    as one value, as lottie-ios does).
  - Flattening stays at 0.25 px (D25). Measured over the corpus: at 0.1 px five files pass and
    one regresses (`abstract_circle`); at 0.05 px six pass and two regress. Several small files
    get worse with finer flattening (`issue_1887` 0.034 → 0.048, `skottie_sample_search` 0.030
    → 0.041, `issue_2130` 0.030 → 0.036): Chrome's curves carry their own flattening error, so
    exact curves are not what the references show. A tolerance change trades files; it is not a
    fix.

- **D36. Gradients get a threshold for Chrome's dithering; layer compositing keeps rounding to
  nearest** (decided 2026-12-27, in M5.8, by the owner). Chrome dithers gradients (neighbouring
  pixels alternate by one level); Lottier paints smooth steps from its 256-entry table (D18).
  On `gradient_2.json` (also in rlottie as `gradient_animated_background.json`) every pixel is
  within one level, neither renderer is off the exact gradient by more than about half a level
  on average, and FLIP is 0.0251: both copies get a threshold of 0.026 in
  `tests/golden/corpus.toml`. Lottier does not imitate the dither. Translucent layers: Chrome
  truncates where Lottier rounds to nearest (seen first in M5.3's `scene-precomp-nested`); on
  `lottie-web/demo/gatin` a fill of blue 87 at 90% over 230 is 101.3 exactly, Lottier 101,
  Chrome 100. Lottier keeps the correctly rounded result (D17's exact reference) and `gatin`
  stays failing (0.0265; its other differences lie along edges, with no single cause).

- **D37. Three corner cases: a missing `st` is 0, a broken parent link drops only itself,
  a fractional canvas size is used as written** (decided 2026-12-27, in M5.8, by the owner).
  - A layer without `st` starts at 0, the spec's default. lottie-web computes `ip − st` with
    `st` undefined, gets NaN and never shows the layer; the spec's own `metadata.json` samples
    (3 files) are excluded with that reason.
  - A layer whose `parent` names no layer loses only that link (it becomes a root, with a
    `MissingParent` warning, as before). lottie-web's `buildElementParenting` then never calls
    `setHierarchy` for a child below it, so the child loses its valid parents too;
    `pr_1699` is excluded with that reason.
  - `w`/`h` are integers in the spec; a file with a fraction (`issue_1460`, `h` 58.84, from an
    SVG converter) is drawn at the size as written, as lottie-web's `viewBox` does:
    `lottier_format::Composition` keeps `exact_width`/`exact_height` beside the rounded-down
    `width`/`height`, and the viewport (D23) fits the exact size. Precomposition sizes stay
    whole numbers (no corpus file has a fraction there).

- **D38. Containers: our own gzip and zip readers over `miniz_oxide`** (decided 2026-12-31, was
  O5, by the owner). `.tgs` (gzip) and dotLottie (zip) are read in `lottier-format` by a gzip
  header and trailer check and a small zip reader (end of central directory, central entries,
  stored and deflate only, CRC-32 checked), with `miniz_oxide` (MIT/Zlib/Apache-2.0) doing the
  inflating. Why not the `zip` crate: it needs std, and it brings encryption, other methods and a
  record of advisories that a reader of untrusted archives does not need; the part dotLottie
  uses is a few hundred lines that can be fuzzed with the rest of the parser. `miniz_oxide`
  works without std, so containers stay `no_std + alloc` like the rest of `lottier-format`.
  Each container has its own feature (`gzip`, `dotlottie`), on by default. Every size is bounded
  before it is allocated: decompressed bytes, archive entries, and the ratio of decompressed to
  compressed size (zip and gzip bombs).

- **D39. Images: `png`, `zune-jpeg` and `image-webp`, decoded once at load; `images` needs std**
  (decided 2026-12-31, was O4, by the owner). One feature per format (`png`, `jpeg`, `webp`) and
  `images` for all three, in `lottier` (decoding is not the model's job: `lottier-format` keeps
  the encoded bytes, as it does now). The `png` crate needs std, so `images` does too; a no_std
  build has no image decoding and draws image layers as nothing, with the feature reported as
  unsupported. Images are decoded when the `Composition` is built, into premultiplied RGBA8
  shared by every `Player`, so playback still allocates nothing; their pixel count is bounded by
  `LoadOptions`. `png` is already in the tree for the CLI and the xtask (D21).

- **D40. CLI animation output: APNG through `png`, GIF through `gif`, WebP muxed by us**
  (decided 2026-12-31, by the owner). The `png` crate writes APNG; the `gif` crate (MIT/Apache-2.0)
  writes GIF, with its own colour quantizer. No pure-Rust crate writes animated WebP, so each
  frame is encoded losslessly by `image-webp` (already chosen in D39) and the CLI writes the RIFF
  `VP8X`/`ANIM`/`ANMF` chunks around them (about a hundred lines). These are dependencies of
  `lottier-cli` only.

- **D41. M7's exit samples: our own containers, plus MIT dotLottie files** (decided 2026-12-31,
  by the owner). Real Telegram stickers belong to their artists and are not committed. `.tgs`
  samples are made by us: corpus and fixture files that fit Telegram's sticker profile (512x512,
  60 fps, at most 3 s, at most 64 KB compressed) gzipped with `"tgs":1`, plus any real stickers
  that can be pinned by commit and SHA-256, kept in `corpus/cache/` only. dotLottie samples come
  from LottieFiles' own test files (dotlottie-rs or dotlottie-web, if their licence is MIT; to
  check when they are added) and rlottie's `1st_animation.lottie`, pinned in
  `corpus/manifest.toml`, beside our own (manifest versions 1 and 2, images in the archive,
  several animations).

- **D42. A `.tgs` is one gzip member, and Telegram's sticker limits are warnings** (decided
  2026-12-31, in M7.1). Bytes after the first member are ignored with a `TrailingData` warning:
  Telegram's clients inflate a sticker with one zlib stream that stops at the end of the first
  member, so a second one is never seen there either. The header CRC-16 (`FHCRC`) is skipped,
  not checked; the trailer's CRC-32 and size are checked and a mismatch is an error, since a
  damaged sticker would otherwise render as truncated JSON. The sticker profile (512x512,
  60 fps, at most 3 s, at most 64 KB compressed) is checked only for gzip input and only warns
  (`NotStickerProfile`, naming the first field that breaks it): other players read `.tgs`
  files that break it, and the renderer does not depend on it.

- **D43. How dotLottie archives are read** (decided 2026-12-31, in M7.2).
  - Entry sizes, CRC and offsets come from the central directory; local headers are only
    checked for their signature and name. Data descriptors then need no reading.
  - No per-entry compression ratio limit, unlike the plan: an entry's declared size is checked
    against what is left of `max_decompressed_bytes` before inflating, and inflating stops at
    that size, so a bomb costs at most the budget, and a ratio would only refuse honest
    archives of very repetitive JSON. The budget covers one animation and its images
    (`DotLottie::composition`); the manifest has its own.
  - Names are not rejected, unlike the plan: nothing is written to disk, so a name like
    `../x` cannot escape anything. They are compared as bytes with what is looked up, and a
    lookup through a `..` component is never made.
  - The animation is `animations/<id>.json` or `a/<id>.json` (version 2 looks in `a/` first).
    No manifest, or one listing no animations, falls back to the `.json` files directly in
    those folders (`MissingManifest`). The initial animation is `initial.animation`, else
    `activeAnimationId`, else the first; one that names nothing warns
    (`MissingInitialAnimation`) and the first is used.
  - An external image asset is looked up as `u` + `p` from the root (leading `/` and `./`
    removed), then by its file name in `images/` and `i/`, as lottie-web's `getAssetsPath`
    does when a player sets an assets path. Found, it becomes an embedded image with a media
    type from its extension; not found, it stays external with `MissingArchiveImage`.
  - The manifest's playback fields (speed, loop, direction, autoplay, play mode) are kept for
    the caller and not acted on; themes and state machines are ignored with
    `DotLottieExtras` (M9).
  - Errors in a JSON file of the archive keep the JSON's offset; their path starts with the
    file's name (`animations/a.json: layers[0]`).

- **D44. Images are sampled bilinearly at pixel centres, clamped at the edges, and rounded
  once** (decided 2026-12-31, in M7.3). Image pixel (x, y) covers [x, x+1] x [y, y+1]; each
  surface pixel centre is mapped back by the inverse transform and the four texels around it
  (texel centres at half-integers) are mixed by distance in `f32`, positions outside clamped to
  the edge texel, so a fill wider than the image stretches its border (what Chrome's SVG
  `<image>` does at its edges, and lottie-web draws images through SVG). The colour times the
  fill's opacity is rounded to 8 bits once, its colour channels kept at or below alpha, then
  composited with the pixel's coverage as a solid colour is: the same two roundings as a
  gradient's table (D18). An image is drawn as a fill of the area it covers with this paint, so
  clips, masks, mattes and layers need nothing new (D25). Whether downscaled images need
  Chrome's mipmaps is left to M7.4's golden fixtures.

- **D45. Image layers follow lottie-web's SVG `<image>`** (decided 2026-12-31, in M7.4).
  - The image is fitted to its asset's `w` x `h` box by `pr` as SVG's `preserveAspectRatio`;
    without `pr`, lottie-web's renderer default `xMidYMid slice` (`SVGRenderer.js`; not SVG's
    own `xMidYMid meet`, which applies only to a `pr` the browser cannot read). Only the part of
    the box the picture covers is drawn: a `meet` fit leaves the rest empty, a `slice` fit is cut
    to the box. The fill is that rectangle with the image paint, so layer transforms, opacity,
    masks and mattes need nothing new (D25).
  - A cut image samples only its visible part, clamped half a pixel inside (Chrome draws with
    Skia's strict source rectangle; `scene-image-fit` showed texels beyond the cut blending in
    otherwise).
  - Shrunk images are sampled from mipmaps (D44's open question): a chain of half-size copies
    by 2x2 box average, made at load; the level is `floor(log2(1 / scale))` of the transform's
    area scale. It took `29056-nepenthe` (43 images at a third of their size) from 0.0288 to
    0.017 and left the fixtures as they were. The chain adds a third to each image's memory;
    `max_image_pixels` counts the full-size pixels only.
  - Images are decoded at load, so a player renders without allocating; only images an image
    layer uses. The format comes from the bytes, not the media type. A damaged, unknown
    (GIF, SVG) or not-built-in image draws nothing with `BadImage`; an external image the caller
    does not provide, with `MissingImage`. Over `max_image_pixels` the load fails (a limit, like
    the others): the default, 32 Mi pixels (128 MiB), rejects one corpus file of 87 Mi pixels.
  - Lottier never opens files: external images come from the caller's callback. The CLI's reads
    files beside the animation and refuses paths that leave its directory.

- **D46. `rz` on a 2D layer: as lottie-web, used only when `rx` is present** (recorded
  2026-12-31 in M7.4, decided 2026-12-31 by the owner for M8.1). Until then the parser took
  `r`, else `rz`, as the rotation on every layer (D23). lottie-web reads `rz` only in a 3D
  transform, one with `rx` (`TransformProperty.js`), so it does not turn a 2D layer that has
  only `rz`; lottie-ios does since its pull request 1930. lottie-web is the reference wherever
  the spec is silent (CLAUDE.md), so Lottier follows it. `lottie-ios/.../pr_1930_rz.json`, the
  only corpus file with it, was excluded until this was settled.

- **D47. How `lottier render` writes several frames** (decided 2026-12-31, in M7.5).
  - `--frames A..B[:STEP]` excludes `B`, like a Rust range, so `0..60` at 60 fps is one second;
    the default is the animation's in and out points, step 1. `--frame` and `--frames` exclude
    each other; at most 100 000 frames.
  - A `.png` output stays one frame (the first, or `--frame`) unless its name has a `%d` or
    `%0Nd` pattern, which numbers the files from 0; several frames into a plain name are an
    error rather than one file overwritten.
  - Each frame lasts `STEP / fr` seconds. APNG stores it as an exact fraction when that is one
    over a whole number (1/60 s, not 17/1000), else in milliseconds; GIF in hundredths (1/60 s is
    shown for 2/100: the format cannot say better); WebP in milliseconds. All loop forever.
  - GIF has one bit of alpha: a pixel below half alpha is the transparent colour, the rest is
    its straight colour, opaque; frames dispose to the background so transparent parts clear.
    `--background` flattens first, as for PNG. Colours go through `gif`'s NeuQuant at speed 10.
  - WebP frames are whole-canvas lossless frames that replace the canvas (no blending, no
    disposal); the canvas starts transparent.

- **D48. A zip directory that is not where its end record says is read from right before
  that record** (decided 2026-12-31, in M7.7). The directory must end where the end record
  starts. When its stated offset disagrees but an entry starts at `end - size`, it is read from
  there (warning `ShiftedArchive`). Each entry's local header is looked for where the entry says
  first, then moved by the same difference: writers that add data in front shift every offset
  (Info-ZIP's `unzip` and the `zip` crate assume that), others only misstate the directory's
  (dotlottie-web's `multi.lottie`: 16 bytes). Found by the corpus. That file is otherwise damaged
  (from its sixth entry on, headers drift by a few bytes; Info-ZIP and Python's `zipfile` fail
  on 60 of 63 entries) and is left out of the corpus: what cannot be found is an error, not
  searched for.

- **D49. `max_image_pixels` stays 32 Mi by default** (decided 2026-12-31 by the owner,
  planning M8). 32 Mi pixels is 128 MiB decoded, plus a third for mipmaps (D45). It is a
  limit on untrusted input like the others, and a caller who trusts its files raises it.
  `lottie-ios/.../issue_1403.json` (144 images, 87 Mi pixels) stays rejected: the corpus
  report lists it among the rejected files with the limit it breaks.

- **D50. M6's unbuilt API: dynamic properties wait for M9, the dirty rectangle comes in M8.2**
  (decided 2026-12-31 by the owner, planning M8). Dynamic properties by key path (§3.4) are a
  feature of their own (key path matching, overrides in the player, evaluation hooks, no
  allocation per frame) and are not needed for a first release; they go to M9 (0.2), and §4
  says so. `render` returns a dirty rectangle in 0.1.0 so the C and JS APIs copy the final
  signature: the bounds this frame drew joined with the last frame's, a conservative answer
  the backend already has the parts for (it keeps drawing bounds for culling).

- **D51. `unsafe` is allowed in `lottier-capi`'s FFI functions** (decided 2026-12-31 by
  the owner, planning M8). `extern "C"` functions over raw pointers cannot be written without
  it. Only there, each block with a `// SAFETY:` comment, the crate's tests run under Miri.
  Recorded in an ADR and in CLAUDE.md's rule when M8.3 builds it. `lottier-wasm` keeps
  `#![forbid(unsafe_code)]`: wasm-bindgen's generated code compiles under it.

- **D52. The C header is made by `cbindgen` run as a tool, and committed** (decided
  2026-12-31 by the owner, planning M8). `cbindgen` is MPL-2.0, which `deny.toml` does not allow
  as a dependency; installed as a command in CI it never enters the build or what is shipped.
  The header is committed and CI fails when a fresh one differs.

- **D53. C names** (decided 2026-12-31 by the owner, planning M8). Crate `lottier-capi`, not
  published to crates.io: it is shipped as source and as prebuilt libraries on a GitHub
  release. Library `liblottier` (`lottier.dll` on Windows), header `lottier.h`, every symbol
  prefixed `lottier_`.

- **D54. Wasm: wasm-bindgen with a pinned `wasm-bindgen-cli`, npm package `lottier`** (decided
  2026-12-31 by the owner, planning M8). `wasm-bindgen` (MIT/Apache-2.0), no `wasm-pack`; the CLI
  pinned to the crate's version and driven by `cargo xtask wasm`. The npm package is named
  `lottier`, published by the owner, and built with `images` on (1.30 MB, 453 KB gzipped,
  measured while planning M8).

- **D55. Release process** (decided 2026-12-31 by the owner, planning M8). Versions in lockstep.
  The four library crates are all published (`lottier` cannot be published before what it
  depends on), and `lottier-cli` too, for `cargo install lottier-cli`. Publishing is done by
  hand from a checklist in `docs/release.md`, with no release tooling, only after the owner's
  go-ahead each time. MSRV is the oldest toolchain that builds, set as `rust-version` and
  checked in CI.

- **D56. Mobile libraries: a `mobile` profile, PNG only** (decided 2027-01-01 by the owner,
  planning M9; revised the same day, see below). The Android and iOS builds of `lottier-capi`
  use `[profile.mobile]`: release with `panic = "abort"` and `strip`, no part built for size.
  `opt-level = "s"` or `"z"` for everything is 1.9x or 2.6x slower per frame (fat LTO then
  optimizes the whole library for size, so keeping the renderer's crates at 3 does not help:
  still 1.9x). The first version (#101) built `lottier-format` and the decoders with `"z"`
  (859 KB); it drew at the same speed but **parsed 2.3x slower**, which only a parse A/B
  showed. `"s"` for the parser alone: 949 KB, parsing 1.09x slower. The owner chose no
  slowdown: 1.03 MB. In a PNG-only build, the decoders at `"z"` save nothing. They decode PNG
  only (`lottier-capi`'s
  features `png`, `jpeg`, `webp`): JPEG and WebP are 310 KB of the 1.6 MB library, and images
  in Lottie files are mostly PNG; a JPEG or WebP image loads with a warning and draws nothing.
  Desktop, C and wasm builds are unchanged.

## 8. Open decisions

Each has a recommendation; confirm or change before the milestone that needs it.

| # | Question | Recommendation | Needed by |
|---|---|---|---|
| O6 | Text shaping | `skrifa` for glyph outlines, simple left-to-right layout first; `rustybuzz` only if complex scripts are needed | M9 |
| O7 | Expressions engine | Skip for v1. Later candidates: `rquickjs` (fast, C dependency) or `boa` (pure Rust, slower) | M9 |

---

## 9. Milestones

Each milestone ends with its exit criteria met and passing CI. Mark its heading "✅ Done" when
finished; don't delete it.

### M0. Project setup ✅ Done
- Cargo workspace with `lottier-geom`, `lottier-format`, `lottier-raster`, `lottier`, `xtask`.
- `LICENSE` (MIT, D5), `README.md`, `CHANGELOG.md`, `THIRD_PARTY.md`, `deny.toml`, `rustfmt.toml`,
  clippy configuration, GitHub Actions CI.
- Exit: `cargo test --workspace` and CI pass on an empty skeleton.

### M1. Data model and parser ✅ Done
- Model types for the whole spec (including the parts v1 doesn't render), `Property<T>` and tracks.
- Parser with the known format variants, `FeatureReport`, `LoadOptions` limits, cycle detection.
- `cargo-fuzz` target for the parser; seed corpus with the malformed inputs from rlottie history.
- `lottier-cli info file.json`: size, frames, layers, features used, unsupported features.
- Exit: parses every corpus file or rejects it with a clear error; 1 hour of fuzzing without a
  crash; parse time measured against rlottie.

Status (2026-12-24, branches `m1-model-parser` and `m1-finish`): done.
- Done: model for the whole spec (`lottier-format::model`), parser with every known format
  variant (D6-D8), validation (D9), `FeatureReport`, `LoadOptions` limits (D10), 75 fixtures in
  `tests/fixtures/` with one test per variant, limit tests, regression tests from rlottie's crash
  fixes and tlottie's DoS cases, cargo-fuzz targets `parse` and `parse_json` with seeds,
  `cargo xtask corpus [--check]` over 531 files (D11), `lottier info [--json]`.
- Corpus: 530 of 531 files load; the one rejected is rlottie's deliberately malformed
  `repro_propertyhelper_type_confusion2.json` (a keyframe list mixed with numbers), with a clear
  error.
- Fuzzing: 1 hour per target on 2026-12-24 (macOS x86_64, nightly), no crash: `parse` 36.4
  million runs (14 096 coverage edges), `parse_json` 20.9 million runs (11 108 edges); peak memory
  about 1.1 GB per process with libFuzzer's corpus.
- Parse speed ([docs/benchmarks.md](docs/benchmarks.md)): a `divan` benchmark
  (`cargo bench -p lottier-format --bench parse`: whole corpus, committed samples, six
  representative files) and a one-off comparison on the 500 files all three load, same method for
  each. **Lottier is slower per file**: median 1.22-1.24x Samsung rlottie and 1.37-1.40x tlottie.
  Its corpus total (184-193 ms) beats rlottie's (236 ms) only because rlottie decodes embedded
  images; without the 21 image files Lottier is 18% slower in total (175 ms against 148 ms).
  tlottie: 175-183 ms. Tokenizing (serde_json into `IgnoredAny`) is 26-27% of Lottier's parse
  time, so most of the cost is in our visitors, model building and validation, not in serde_json
  (see D6). Known slow spots for M6: base64 `data:` URL decoding (byte at a time, about 130 MB/s;
  up to 15x tlottie on image-heavy files), a high fixed cost on small files (1.50x tlottie under
  10 KB), and 8-10% of the time in `malloc`/`free`.
- CI: a 60-second fuzz run per target (`parse`, `parse_json`) on every push and PR, seeded with
  `tests/fixtures` and `fuzz/seeds`; artifacts are uploaded on a crash.

### M2. Geometry ✅ Done
Can start: [planning-parser.md](planning-parser.md) is done (D13).
- Paths, transforms, bezier maths, adaptive flattening, path measuring, trimming.
- Stroker (caps, joins, miter limit) and dasher.
- Shape builders for rectangle (with roundness), ellipse and polystar (matching lottie-web point
  placement).
- Exit: unit and property tests; stroke output compared with tiny-skia on test shapes.

Steps, one PR each (decided 2026-12-26). Mark a step "✅ Done" with a line on what landed.
- **G1. Core types. ✅ Done** `Point`, `Affine`, `Rect`, `Path` (move, line, cubic, close) that
  keeps its capacity when cleared, element iteration, transform and bounds, and building a path
  from Lottie's vertices with tangents relative to them. Landed: a segment whose two tangents are
  zero becomes a line, and a straight closing segment becomes only the close;
  `Affine::rotate_degrees` is exact at multiples of 90°; property tests for inversion and
  composition; tests pass with and without `std` (libm).
- **G2. Bezier maths and adaptive flattening. ✅ Done** Evaluation, derivatives, splitting; the
  number of line segments chosen from the curve's shape for a tolerance in device pixels (0.25 px
  default, §3.5); a property test that the flattened output stays within that tolerance. Landed:
  Wang's formula (`n = ⌈√(0.75·M / tol)⌉`, M the largest second difference of the control
  points), uniform steps in `t`: a proven bound and the simplest method. Methods that place fewer
  segments (kurbo's parabola approximation) wait for a benchmark showing they pay (§6). At most
  1024 segments per curve, so huge or non-finite coordinates cannot make it unbounded.
  `Path::flatten` passes elements to a callback and allocates nothing.
- **G3. Path measuring and trimming. ✅ Done** Segment lengths summed in `f64`; a sub-path
  between two distances; Lottie start/end/offset with wraparound (the per-shape and simultaneous
  modes themselves are scene work in M5). Landed: `TrimRange::lottie` follows lottie-web's
  `TrimModifier` (clamp to [0, 1], add the offset folded into one turn, swap, round to 1e-4;
  equal is empty, 0-1 is untouched, past 1 wraps, and on a closed path the wrapped pieces join).
  `PathMeasure` samples each curve at a count set by its shape, not its size (tolerance 1e-4 of
  the control polygon, at most ~120 points; lottie-web always uses 200), and uses the same
  samples to find where to cut, so lengths and cuts agree. Whole segments keep their points; a
  sub-path stays closed only when kept whole. Property tests: trim of [0, 1] equals the input,
  and a piece is as long as asked (within 1e-3 of the length, cusps included).
- **G4. Shape builders. ✅ Done** Rectangle with roundness, ellipse and polystar, with
  lottie-web's point placement, start point and direction. Landed: `Path::push_rect`,
  `push_ellipse`, `push_polystar`, transcribed from lottie-web's `ShapeProperty.js` (its kappa is
  0.5519, not 0.5523). Rectangles start on the right edge below the top-right corner (four
  vertices, or eight when rounded, roundness limited to half the shorter side); ellipses start at
  the top; stars and polygons at the outer point straight up, turned by `r`. The builders take an
  explicit `Direction`; how the file's `d` maps to it is D15. The point count is a `u32` the
  scene bounds with `LoadOptions::max_polystar_points`.
- **G5. Stroker. ✅ Done** Butt/round/square caps, miter/round/bevel joins, miter limit; output
  is a path filled with the non-zero rule. Degenerate input (zero length, coincident points,
  cusps) gives no NaN. Landed: `Stroker` flattens first (as tlottie does), then offsets each
  polyline: one contour per open sub-path, two opposite rings per closed one. Corners of the
  original path get the requested join (miter over the limit becomes a bevel, as in Canvas);
  vertices inside a flattened curve get a round join, which adds no points at small angles and
  rounds cusps. On the inner side of a turn the outline goes through the vertex, as in Skia: a
  shortcut through the crossing point of the offset lines was tried and dropped, because with a
  stroke wider than a closed shape it folds the inner ring over and leaves holes (found by the
  property test below). That costs two edges per inner corner; revisit with a benchmark in M6.
  Zero-length sub-paths are dots (round or square caps, nothing for butt). Property tests: no
  NaN and nothing beyond the widest join or cap; and, with round caps and joins, the non-zero
  fill covers exactly the points within half the width of the path (checked at sample points;
  a deliberately broken inner join fails it).
- **G6. Dasher. ✅ Done** Lottie dash/gap/offset semantics, with the number of dash segments
  bounded (`LoadOptions` limit, §3.8). Landed: `PathMeasure::dash`. lottie-web hands dashes to
  Canvas or SVG (every non-offset entry in file order, the `o` entry as the offset), so the rules
  are theirs: odd patterns repeat twice, the offset wraps into one period, the pattern restarts
  on every sub-path, zero-length dashes
  are dots (round and square caps), and an empty, all-zero, negative or non-finite pattern draws
  a solid line. (A dash through a closed sub-path's start was first split in two; G7 changed it
  to one dash joined through the start, as Skia draws it.) Dashes are found in one pass over the segments, and whole segments inside a dash
  keep their points. The dash count is estimated first; over `max_dashes` the path is drawn solid
  (as Skia gives up on huge dash counts) and `Dashing::TooManyDashes` says so. `LoadOptions`
  only bounds pattern entries (`max_dash_segments`), so where the scene gets `max_dashes` (a new
  `LoadOptions` field or a fixed default) is decided in M4.
- **G7. Exit. ✅ Done** Our stroke outlines and tiny-skia's, both filled by tiny-skia, compared as
  coverage masks on test shapes; property tests (flattening within tolerance, trim of [0, 1]
  equals the input, stroking never gives NaN); `no_std` wasm build; mark M2 done. Landed:
  `crates/lottier-geom/tests/tiny_skia.rs`, 82 cases (caps on lines at five angles, every join at
  seven turns, miter limits either side of the cut-off, short segments under a wide stroke, a
  stroke wider than a closed triangle, curves, ellipses, rectangles, rounded rectangles and
  stars in both directions, dots, dashes). Our outline (tolerance 0.05 px) and tiny-skia's
  stroke are both filled by tiny-skia: no pixel differs by more than 64/255 and the total stays
  within 2.5% of the stroke's area. Straight-sided shapes match within 0-2 px of coverage over the
  whole shape; curves differ by up to 1.8%, and a second test shows why: against the exact stroke
  (points within half the width, sampled 4x4 per pixel), ours is 2-4x closer than tiny-skia's
  on every curve (ellipse 10 px of coverage against 31, S-curve 5 against 23), so the gap is
  tiny-skia's curve approximation. Dashes on curves are compared by area only, because tiny-skia
  measures curves with a 0.5 px tolerance and its dashes drift. The comparison found one rule to
  change: Skia (and so Chrome's Canvas and SVG, which lottie-web runs on) joins the dash that runs
  through the start of a closed path into one dash; the dasher now does too, and dashed
  rectangles match exactly.

### M3. Rasterizer and compositing ✅ Done
- Coverage rasterizer with sparse spans, both fill rules, band-based processing.
- Solid fills, linear and radial gradients, premultiplied RGBA8 and BGRA8 surfaces.
- Span mask operations; offscreen layers.
- Scalar version first, then NEON and SSE2/AVX2 with equality tests against scalar.
- Exit: pixel tests on primitive shapes within 1/255 of an exact coverage reference (D17; was
  "of tiny-skia", which cannot hold at edges); benchmarks for fill rate.

Steps, one PR each (decided 2026-12-26, with D16 and D17). Mark a step "✅ Done" with a line on
what landed. The rasterizer's input is what M2 produces: a `lottier_geom::Path` (fills, or stroke outlines from
`Stroker`, which are meant for the non-zero rule and overlap themselves), an `Affine` and a
flattening tolerance in device pixels. The display list that drives it is M4's; until then the
crate offers an imperative API (fill this path with this paint, through this mask, into this
surface or layer).
- **R1. Coverage rasterizer. ✅ Done** `lottier-raster` depends on `lottier-geom`. `Path::flatten`
  (MoveTo/LineTo/Close only) feeds line segments, transformed to device space, into cells that
  accumulate signed area and cover (FreeType, font-rs, stb_truetype; §3.5). Work goes band by
  band (16 rows to start; the height is settled by a benchmark later), so the cell buffer is
  width x band rows and edges are binned per band once. Output: sorted spans per row (start, length,
  coverage, with runs of equal coverage merged), so empty space costs nothing. Non-zero and
  even-odd; accumulated winding is clamped to 1 (non-zero) or folded (even-odd), so overlapping
  outlines do not overflow. Clipping: segments left of the surface still add their cover to
  column 0, the rest is clipped to the surface rectangle; a path with a NaN or infinite point
  covers nothing (checked explicitly: `f32::min`/`max` ignore NaN). Buffers are kept in a
  `Rasterizer` and reused, so a steady state allocates nothing. Own `math.rs` shim (`std` or `libm`), as in
  `lottier-geom`. Tests: an exact reference in `f64` (below), property tests (random polygons;
  coverage stays in [0, 1], fills never write outside their bounds, non-zero equals even-odd on
  simple polygons), real `Stroker` outlines (inner corners through the vertex, closed strokes as
  two opposite rings, strokes wider than the shape), with and without `std`. A first divan
  benchmark of coverage rate (shapes at 64-1024 px) as the baseline for later changes.
  Landed: `Rasterizer::fill(path, transform, rule, width, height, &mut Spans)`, the tolerance a
  field (`set_tolerance`, 0.25 px by default). Clipping is done in `f64`, so huge finite
  coordinates cannot overflow; a path with a point that is not finite after the transform
  covers nothing (dropping one segment would leave its contour open and smear coverage along the
  row). The accumulation buffer spans the path's clipped width only, and each row is summed only
  over the cells its segments touched; to the right of them the winding is constant, and a
  non-zero rest (a part right of the surface was dropped) becomes one span to the edge. Interior
  cells are still summed one by one: a sparse cell list (FreeType) waits for a benchmark. The
  exact reference became exact rather than sampled (D17). Against it: every plain pixel of
  polygons, curves under rotation, scale and skew, shapes across every surface edge and
  self-intersecting stars is within 1/255 in both fill rules, and a property test on random
  polygons (512 cases, self-intersecting ones included) checks the same, failing on two
  deliberately broken versions (area on the wrong side of the cell, parts left of the surface
  dropped). On real stroke outlines (zigzags with each join, a curve, a circle, rectangles, a
  stroke wider than its triangle, dashes) the pixels holding an overlap differ by up to 83/255
  and the total coverage is up to 1.45% too high (a 1.7 px rounded rectangle; 0.1-1.1%
  otherwise), bounded in the test at 96/255 and 2%. Baseline (x86_64, `cargo bench -p
  lottier-raster --bench raster`): a filled ellipse 10.6 µs at 64 px, 0.43 ms at 512 px,
  1.67 ms at 1024 px; a 7-point star 0.30 ms at 512 px; a stroked ellipse 0.31 ms at 512 px.
- **R2. Surface and solid fills. ✅ Done** `Surface` borrows the caller's `&mut [u8]` with width, height,
  stride and `PixelFormat` (D16), checked once (stride, overflow, `max_surface` size); every
  error is a value, never a panic. `Color` (straight `f32` RGBA) turns into premultiplied 8-bit
  once per paint. Source-over of spans with coverage x opacity in premultiplied 8-bit, with
  exact rounding (`(x + 128 + ((x + 128) >> 8)) >> 8` for /255); the channel order is applied at
  the edges, so the loops do not care about it. Colour maths in the stored (sRGB-encoded) values,
  as browsers and so lottie-web blend. Tests against the same formula in `f64` (within 1/255),
  for every coverage and alpha in a sweep; clear, fill and overlap cases.
  Landed: `Surface::new(data, width, height, stride, PixelFormat) -> Result<_, SurfaceError>`
  (each side at most `MAX_DIMENSION`; the last row needs only `width * 4` bytes; padding
  between rows is never touched), `Surface::clear(Color)` and
  `Surface::fill(&Spans, &Paint, opacity)` with `Paint::Solid(Color)`. The paint is
  premultiplied and rounded to 8 bits once, opacity folded in, and put in the surface's byte
  order there, so the loop (`composite.rs`, R6's target) never looks at the format. Each pixel
  is rounded once from the exact value: `S + d·(255 − Sa)/255` at full coverage, and
  `(S·c·255 + d·(65025 − Sa·c)) / 65025` otherwise, instead of rounding the source first (two
  roundings can add up past 1/255). With 255 and 65025 odd there are no ties, so the result
  equals the `f64` formula rounded, exactly: checked for every coverage and destination value
  over a grid of colours, and by a property test on random premultiplied pixels, colours,
  opacities and coverages (failing on two deliberately broken blends). End to end, shapes
  rasterized and painted over a varying background are within 1/255 of the `f64` composite of
  the exact coverage. Baseline (x86_64, an ellipse's spans at 512 px): opaque 23 µs (mostly a
  copy), translucent 0.20 ms (every pixel blended; 1.3 Gpixel/s of surface).
- **R3. Gradients. ✅ Done** Linear and radial with highlight (Lottie `h`, `a`: a focal point inside
  the circle, as lottie-web draws it), pad extend, mapped through the inverse of the paint
  transform. A 256-entry premultiplied colour table per gradient, built from colour stops with
  opacity stops merged in (the interpolation space follows lottie-web on Chrome: checked here
  and recorded as a decision), rebuilt only when stops change. Degenerate gradients (zero length,
  zero radius, NaN) paint the last stop's colour, as Canvas does, or nothing. Tests against a
  per-pixel `f64` evaluation.
  Landed (rules in D18): `ColorTable::new(&[ColorStop], &[OpacityStop])` (256 premultiplied
  `f32` entries; rounded to 8 bits with the opacity, once per fill), `Paint::LinearGradient` and
  `Paint::RadialGradient` (centre, radius, focal point, transform; `RadialGradient::lottie_focal`
  gives lottie-web's focal point from `h` and `a`). A radial position is
  `(b + √(b² − a·c)) / (r² − |f|²)` per pixel: no division by zero, since the focal point is
  kept inside the circle. Tests against an independent `f64` evaluation (stops interpolated
  directly, the transform inverted in `f64`, the ray-circle quadratic solved), composited with
  the exact coverage: every pixel within 1/255 of the paint as stored (the table entry nearest
  the pixel, rounded to 8 bits once, as for solid fills); against the continuous gradient,
  within 1/255 too, except gradients whose alpha varies, drawn over a background, which reach
  2/255 (the table's half-entry offset plus its 8-bit colours rounded once more by the blend).
  A property test on random linear and radial gradients with highlights, transforms, opacity
  stops and opacities checks both, failing on two broken shaders. Choosing the shader's kind once
  per row instead of per pixel measured 17-24% faster for linear gradients and 4-12% for radial
  ones, so it was kept. Baseline (x86_64, an ellipse at 512 px): linear 0.55 ms, radial 1.2 ms
  (a square root per pixel).
- **R4. Span masks. ✅ Done** Operations on two span lists: add, subtract, intersect, difference (Lottie
  mask modes), each with an opacity, and inversion; alpha and inverted-alpha track mattes become
  the same operations on the matte's coverage. Results stay sparse. Mask expansion is geometry
  (scene, M5) and feather is M9. Tests: each mode against the per-pixel formula on the exact
  coverage of two shapes, and algebra (A add nothing = A, A intersect A = A, ...).
  Landed (rules in D19): `Spans::combine(&mask, MaskOp { mode, opacity, inverted }, width,
  height, &mut out)` with `MaskMode` add, subtract, intersect, lighten, darken and difference.
  The mask is inverted, then scaled by its opacity, rounded once (a 256-entry map per call);
  then each pixel is rounded once from the exact formula, so results equal the formulas on the
  stored coverages exactly (every pair of 8-bit values; rasterized shapes in every mode, opacity
  and inversion; a property test on random shapes, failing on two broken versions: a span walk
  off by one, opacity applied before inversion). Against the exact coverage of two shapes every
  mode is within 1/255. The two rows are walked together span by span, so the work follows the
  edges, not the area; pixels outside both inputs are visited only when the operation covers
  them (an inverted mask added or lightened). "A intersect A = A" in the plan above holds only
  for full coverage (a·a ≠ a), so the tests check identities that hold: adding, subtracting or
  differencing nothing and intersecting with everything change nothing, subtracting a mask equals
  intersecting with its inverse, a zero-opacity mask is no mask. Baseline (x86_64, an ellipse
  and a star): intersect 4 µs at 64 px, 72 µs at 1024 px.
- **R5. Offscreen layers and blend modes. ✅ Done** Push/pop a layer: a premultiplied RGBA8 buffer for
  the layer's bounds (clipped to the surface, size bounded, buffers pooled and reused), then
  composite it with an opacity, a mask and a blend mode: normal, multiply and screen for v1
  (§4). Luma and inverted-luma mattes, which need the matte's pixels, use a layer. Tests against
  the `f64` blend formulas; nested layers; a layer outside the surface costs nothing.
  Landed (mattes in D20): `Canvas::new(surface, &mut Layers)` with `fill`, `push_layer(bounds)`,
  `pop_layer(opacity, BlendMode, mask)`, `pop_matte(MatteKind)`, `depth` and `finish`. A layer is
  a premultiplied buffer for its bounds (rounded out, cut to the layer under it), one buffer per
  depth kept in `Layers` between frames; at most `MAX_LAYER_DEPTH` (128) open, a push beyond is
  refused with `LayerError::TooDeep` (precompositions nest 32 deep by default). Layers and the
  surface share one pixel view with an origin, so spans and gradients stay in surface
  coordinates. Compositing rounds the factor (opacity times mask coverage) to 8 bits once, then
  each result once from the W3C formula, so it equals the `f64` formulas exactly (a sweep over
  pixels and factors in every mode; nested layers; a property test on random content, bounds,
  opacity, mode and mask, failing on two broken versions: mask coverage without the opacity, a
  wrong screen formula). A matte scales the layer under it by alpha, one minus alpha, luma (CSS
  Masking weights in 16-bit fixed point, within 1/255 of the exact weights) or one minus luma;
  outside the matte's bounds its pixels count as transparent. Baseline (x86_64, whole-surface
  layer at 512 px: clear, paint an ellipse, composite): normal 0.65 ms, multiply 0.97 ms, with a
  luma matte 0.98 ms.
- **R6. SIMD. ✅ Done** The loops the R1-R5 benchmarks show to be hot (expected: coverage accumulation
  into spans, solid and gradient source-over, layer compositing) get NEON (aarch64), SSE2 and
  AVX2 (x86_64; AVX2 detected at run time with `std`, chosen at compile time without it)
  versions in `simd.rs`, the only place with `unsafe`, each block with a `// SAFETY:` comment.
  Every SIMD function is tested for equality with its scalar version on fixed and random input
  (lengths 0-67, unaligned starts), and that test is shown to fail once on a deliberate bug. A
  version is kept only if a divan benchmark shows it faster. wasm SIMD128 waits for M8.
  Landed: the two loops whose exact formula fits 16-bit lanes, both `s + d·(255 − Sa)/255`
  rounded once: translucent solid spans at full coverage (`simd::blend_solid_full`) and layer
  compositing at full factor, normal mode (`simd::blend_over_full`). SSE2, AVX2 (run-time
  detection with `std`; without `std` compiled only when the build enables AVX2) and NEON, each
  `#[target_feature]` function called from a safe dispatcher. Equal to scalar on 0-67 pixels,
  three start offsets and random premultiplied input, and on every alpha against every
  destination; a broken alpha broadcast (SSE2) and a wrong rounding constant (AVX2) each fail
  those tests. Measured (x86_64, 512 px; paint, and a whole-surface layer at opacity 1
  including its clear and paint): translucent paint 203 µs scalar, 63 µs SSE2 (3.2x), 42 µs
  AVX2 (4.8x); layer 585 µs, 190 µs (3.1x), 114 µs (5.1x). Both kept. NEON compiles and its
  equality tests run on CI's macOS (aarch64) runner, but it has not been benchmarked on aarch64
  yet: measure it on Apple silicon before M6's comparison, and drop it if it is not faster.
  Still scalar: partial coverage and factors below 255 (single rounding there needs 32-bit
  intermediates), gradients (a table lookup per pixel), multiply and screen, mattes, and the
  rasterizer's row summing, which pushes one span per pixel and is the next hot spot (the
  ellipse fill at 512 px is 0.43 ms, ten times its translucent paint); M6 works on those with
  the same rule: a benchmark first.
- **R7. Exit. ✅ Done** Pixel tests on primitive shapes (rectangles, rounded rectangles, ellipses,
  stars, thin and wide strokes with every cap and join, dashes, both fill rules, shapes partly
  outside the surface, gradients, masks, layers) against the exact reference (D17): within
  1/255 where the winding stays within 0 and ±1; on overlapping outlines, error only in pixels
  holding an overlap edge, with the measured maximum and total-area bound recorded here; paint
  checked as stored, 8-bit (D18); fill-rate benchmarks (Mpixel/s for solid and gradient fills, strokes, masks and layers, at
  64, 256, 512 and 1024 px) recorded in `docs/benchmarks.md`; Miri on the non-SIMD code; `no_std`
  wasm build; mark M3 done.
  Landed so far (`crates/lottier-raster/tests/exit.rs`): 368 fill cases (rectangles, rounded
  rectangles and ellipses at three sizes down to under a pixel, in both directions; stars and
  polygons, sharp and rounded; each centred, rotated, scaled and skewed, and across every edge
  and a corner; both fill rules): every pixel within 1/255 of exact. 495 stroke cases (zigzag,
  sharp, right and shallow turns, a curve, a circle, a rounded rectangle, a star, a triangle
  narrower than its stroke, dashes on a circle and a line, dots, a path past every edge; widths
  0.5 to 14 px; every cap and join): every pixel without an overlap within 1/255. Pixels holding
  an overlap edge (D17), worst per path: 39-107/255, total coverage +0.08% to +1.84% above exact,
  bounded in the test at 120/255 and 2.5%. Dashes that overlap each other (gaps of 1-2.5 px
  under strokes of 6-14 px, square caps) are worse: 162/255 and +4.93%, bounded at 176/255 and
  6%, because each dash's ends cross the next dash inside the line's boundary pixels.
  The rest (paint, gradients, masks, layers) is checked by R2-R5's tests against the formulas
  on stored values. Fill rates (rasterize, paint solid and gradients, masks, layers at 64-1024
  px) are in [docs/benchmarks.md](docs/benchmarks.md#rasterizer-fill-rates-m3-2026-12-26):
  at 512 px a filled ellipse rasterizes in 0.42 ms, paints in 0.04 ms translucent, a linear
  gradient in 0.57 ms, a radial one in 1.3 ms; the rasterizer's per-pixel span output is the
  first thing for M6. Miri (`cargo +nightly miri test -p lottier-raster --lib`, skipping the five
  exhaustive arithmetic sweeps, which would take hours interpreted) passes all 32 other unit
  tests in 15 minutes with no undefined behaviour, the SIMD equality tests included (SSE2; Miri
  reports no AVX2, so the AVX2 versions are not interpreted). The integration tests are not run
  under Miri: they exercise the same safe code at larger sizes, and Miri's value is mostly in
  `simd.rs`. Miri is not in CI (15 minutes); run it after changing `simd.rs`. The `no_std` wasm
  build passes. M3 is done (2026-12-26).

The exact reference (D17), in the tests (`crates/lottier-raster/tests/common`) and in `f64`:
each pixel row is cut into strips at every segment end and every crossing of two segments;
inside a strip the order of the segments does not change and each one's x is linear in y, so
the region inside the fill (by its winding and the fill rule) is a set of trapezoids whose area
in each pixel is integrated in closed form. Nothing is sampled. It also marks the pixels where
the winding takes a value other than 0 and one sign of 1 (overlap pixels). Paint, masks and
blending are checked against the `f64` formulas applied to that coverage.

### M4. Scene evaluation, static shapes ✅ Done
- Load-time compile, render program, display list.
- Shape layers, groups, transforms, parenting, fills, strokes, gradients, opacity.
- `lottier-cli render file.json --frame N -o out.png`.
- Golden image tooling (`xtask golden`) with lottie-web references.
- Exit: the static-shape fixtures match the references.

Steps, one PR each (decided 2026-12-26, with D21 and D22). Mark a step "✅ Done" with a line on
what landed. The scene lives in `crates/lottier/src/scene/` until its boundary is clear (§3.2).
"Static" means M4 evaluates every property at one value: a `Property::Static` as stored, and an
animated one at its first keyframe's value until M5 adds interpolation; precompositions, masks,
mattes and modifiers are M5. Behaviour questions are settled by reading lottie-web's SVG renderer
(the canvas renderer drops features), each recorded as a decision with its evidence, and checked
by the golden images in S5-S6.
- **S1. Render program and transforms.** The load-time compile: the root's layers in draw order
  (lottie-web draws the list from last to first), skipping hidden layers and matte sources;
  parent chains resolved to indices (cycles are already broken at load, D9); for each layer its
  kind (shape, solid and null for M4; others are skipped and stay in the `FeatureReport`) and its
  visibility range from `ip`/`op`. Per frame: which layers are visible, and each layer's matrix
  and opacity: the `ks` transform as lottie-web composes it (anchor, scale, skew along the skew
  axis, rotation, position, split or combined), times the parents' matrices (parents' opacity is
  not inherited); a composition-to-surface transform that fits the composition into the output
  size as lottie-web's default `xMidYMid meet` does. Tests: matrices against the formula written
  out by hand for each property alone and combined, parent chains, visibility at the `ip`/`op`
  boundaries, every layer kind the compile skips.
  Landed (rules in D23): `scene::Program::compile` (one node per root layer with its parent
  index, kind, range and blend mode; the draw order; an evaluation order holding only drawn
  layers and their ancestors, parents first) and `Program::evaluate(frame, viewport, …)`, which
  fills a caller-kept list of `LayerInstance`s (matrix to surface pixels, opacity) and reuses
  its scratch buffers. `scene::transform` builds the matrix with the new
  `lottier_geom::Affine::skew_axis` (lottie-web's skew in closed form, rounded once);
  `scene::Viewport::fit` gives the `meet` transform and the clip rectangle. Layers M4 does not
  draw (precompositions, images, text, …) keep their transform as parents. A matted layer is
  drawn without its matte and masks are ignored until M5. Tests: each transform property alone
  and all combined against the formula per point, the order shown to matter (swapping skew and
  rotation, or parent and child, fails them), parent chains declared before or after the child,
  hidden and matte layers as parents, `ip`/`op` edges, opacity clamping and NaN, the fit for
  wider and taller surfaces.
- **S2. Shapes and paints into a display list.** Each shape layer's tree walked as lottie-web
  does: a fill or stroke paints the paths before it in its group and in the groups nested there,
  not those after it; group transforms (`tr`) compose with the layer's; hidden items are
  skipped. Paths from `lottier-geom`: bezier paths, rectangles, ellipses and polystars, with D15's
  `reversed_rect()` / `reversed()` and `max_polystar_points`. Paints: fill (colour, opacity,
  rule), stroke (width, cap, join, miter limit, dashes bounded by `LoadOptions::max_dashes`,
  D22), gradient fill and stroke (D18; stops split into `ColorStop`/`OpacityStop` by
  `color_stop_count`). Where group and layer opacity apply (multiplied into each paint, or a group
  opacity over overlapping content) is read from lottie-web and recorded as a decision. Strokes are
  outlined where SVG outlines them, in the space of the stroke's own transform, so a non-uniform
  scale shapes the stroke. The output is a backend-neutral display list (fill a path with a paint
  and opacity, push and pop a layer with opacity and blend mode) with its paths in one buffer
  reused from frame to frame. Tests: display lists of small trees (paint scope, order, nested
  groups, transforms, opacity), each shape's path against `lottier-geom`'s builders, the dash
  limit.
  Landed (rules in D24): `scene::build(comp, program, options, frame, viewport, scratch,
  list)` fills a `DisplayList`. Its commands are `Fill` and `Stroke`, each carrying a path
  index, a transform to surface pixels, a paint and an opacity; a stroke also carries its
  `StrokeStyle`, and dashes are already cut. `PushLayer` (opacity, blend mode) and `PopLayer`
  complete the set. Paints are `Solid`, `Linear` and `Radial`, with the radial highlight as
  stored and gradient stops copied into the list. Paths go back to a free list at the next frame
  and their buffers are reused. `scene::shapes::ShapeBuilder` walks the tree and keeps its
  scratch path, `PathMeasure` and dash pattern between frames. Solid layers are a rectangle
  fill. `LoadOptions::max_dashes` (D22, default 100 000). Conic gradients, which lottie-web does
  not draw, and blend modes on shape items are ignored; modifiers wait for M5. Tests (19):
  - paint scope and order, nested groups, sibling groups, strokes outlined in the paint's space;
  - group and layer opacity folded or layered, nested layers, blend modes;
  - hidden paints, shapes and groups;
  - colours rounded down, even-odd and opacity, gradients;
  - D15 directions for rectangles, stars and paths;
  - the polystar and dash limits, solid layers, buffer reuse.

  Two deliberate breaks fail them: a paint covering every item of its group, and opacity folded
  over two drawings.
- **S3. Raster backend and a first facade.** The display list drawn with `lottier-raster`:
  `Rasterizer::fill` in device space at 0.25 px, stroke outlines from `Stroker` filled non-zero,
  `Surface::fill` with the opacity, a `ColorTable` per gradient rebuilt only when its stops change,
  and `Canvas` layers opened only where needed (opacity over overlapping content, blend modes
  multiply and screen, §4; M3's cost model: rasterizing is about 10x painting, a layer under
  opacity 1 about 6x one at opacity 1). A first facade: `lottier::Composition` (parsed model and
  its options), `Player` (owns the `Rasterizer`, `Spans`, `Layers`, `Stroker`, path buffers and
  gradient tables), `Player::render(frame, &mut Surface)` and `lottier::Error`; the final API is
  M6's. Tests: rendered fixtures against the exact coverage reference (D17) composited with the
  `f64` paint formulas; layers opened only where needed; a counting-allocator test that
  rendering the same frame a second time allocates nothing (§3.7). Benchmarks: render time per
  fixture as M6's starting point.
  Landed (rules in D25):
  - The public API: `lottier::Composition` (`from_slice`, `from_slice_with`, header accessors,
    `feature_report`, `model`; an `Arc` around the model, its `LoadOptions` and the compiled
    program), `Player` (`new`, `composition`, `render(frame, &mut Surface)`) and
    `Error::{Format, Surface}`. `Surface`, `PixelFormat`, `SurfaceError`, `LoadOptions` and
    `FeatureReport` are re-exported.
  - `backend::RasterBackend`, which draws a `DisplayList`.

  Tests (`crates/lottier/tests/render.rs`):
  - a fill with layer opacity and a stroke in a scaled group, both against the exact coverage
    with the `f64` formulas (within 1/255 off overlap pixels);
  - group opacity over overlapping fills, exact values that only a layer gives;
  - letterbox margins left empty, a multiply layer, a linear gradient's direction;
  - BGRA output, empty compositions and surfaces, errors as values.

  `tests/alloc.rs`: a second render of a frame using every kind of command makes 0
  allocations; the test first failed on swapped dash buffers and on the free list's growth.
  Deliberate breaks fail the tests: popping layers at opacity 1, ignoring the clip. Benchmark
  (`benches/render.rs`, [docs/benchmarks.md](docs/benchmarks.md#render-time-per-fixture-m4-s3-2026-12-26)):
  31-85 µs per fixture at 512 px.
- **S4. `lottier render`.** `lottier render file.json --frame N [--size WxH] [--background
  COLOR] -o out.png` on the facade, with the `png` crate (D21); the premultiplied surface turned
  into straight alpha for PNG. `lottier info` stays on `lottier-format`. Tests: a render of a
  fixture read back and compared with the facade's pixels; size and argument errors.
  Landed: `lottier render <file> -o <out.png> [--frame N] [--size WxH] [--background COLOR]`
  in `crates/lottier-cli/src/render.rs`. The defaults are the composition's in-point, its size
  and a transparent background; COLOR is `#rrggbb` or `#rrggbbaa`. A background is composited
  under the premultiplied frame, rounded once. Each channel is then unpremultiplied to nearest
  (`(c·255 + a/2) / a`; fully transparent pixels become 0), which premultiplying to nearest
  undoes exactly. A test checks this for every alpha and every valid channel, and fails when
  unpremultiplying truncates. The PNG is written as 8-bit RGBA with `png` 0.18 (D21); png
  brings two versions of `miniz_oxide` (0.8 directly, 0.9 through `flate2`), which `cargo deny`
  reports as a warning only.

  Tests:
  - the PNG of three fixtures, one letterboxed, read back and premultiplied again, equals the
    facade's pixels byte for byte;
  - a background makes every pixel opaque;
  - a missing file, a bad size and a file that does not parse fail with a message naming the
    problem;
  - argument parsing.
- **S5. Golden image tooling.** `tools/golden/`: a Node script (Playwright and lottie-web
  5.13.0, pinned with a lockfile) that renders a file with lottie-web's SVG renderer in headless
  Chromium at chosen frames and size, transparent background. `cargo xtask golden --update` runs
  it and writes references; `cargo xtask golden` renders the same frames with Lottier, compares
  them with our own FLIP (D21; `xtask/src/flip.rs`, alpha handled by compositing over black and
  over white and taking the worse), checks each against its threshold from a manifest
  (`tests/golden/manifest.toml`: file, frames, size, threshold, a reason for any threshold above
  the default) and writes an HTML report (reference, ours, FLIP error map, side by side) to
  `out/golden/<time>/`. References of our own fixtures are committed, so CI runs
  `cargo xtask golden` without Node; corpus references go in the gitignored cache. Tests: FLIP
  against values from the paper and NVIDIA's reference implementation (identical images give 0,
  known pairs give their published mean), and the manifest and report on a toy case.
  Landed:
  - `tools/golden/render.mjs`: Playwright 1.66.1 and lottie-web 5.13.0, pinned by
    `package-lock.json`. Chromium runs headless with an sRGB colour profile, and each frame is
    screenshotted with a transparent background. `tools/golden/README.md` has the setup.
  - `cargo xtask golden [--update] [names…]` (`xtask/src/golden.rs`):
    - The manifest is `tests/golden/manifest.toml`; it rejects unknown keys and requires a
      `reason` for any threshold above the default.
    - References are `tests/golden/refs/<stem>-f<frame>-<w>x<h>.png`, committed.
    - The score is the worse mean FLIP over black and over white.
    - The report is `out/golden/<time>/index.html`: lottie-web, Lottier and a magma error map
      side by side, on a checkerboard.
    - It exits with failure when a case is over its threshold or has no reference.
  - `xtask/src/flip.rs`: LDR FLIP with separable filters and edge-repeating borders. Run on
    seven pairs (`xtask/tests/flip/`, made by `make_pairs.py`), it is within 1e-4 of NVIDIA's
    `flip-evaluator` means. The pairs range from identical (0) to a colour swap (0.952): solid
    greys 0.169, a disc shifted by 0.6 px 0.062, a softer edge 0.042, noise 0.073, a checker
    against grey 0.493. Dropping the Hunt adjustment fails that test.
  - The default threshold started at 0.02; S6 set it to 0.025 from the fixtures' reports.
  - The toy case `scene-basic` (a rounded rectangle with fill and stroke under a translucent
    ellipse, at 200 px) scores 0.0044, with error only along anti-aliased edges; changing its
    fill's green by 0.1 scores 0.041 and fails.
  - CI runs `cargo xtask golden` (ubuntu, no Node) and uploads the report when it fails.
- **S6. Static-shape fixtures and exit.** One-feature fixtures for what M4 renders: each shape
  kind in both directions, both fill rules, strokes with every cap and join, miter limits and
  dashes, linear and radial gradients with highlight and opacity stops (confirms D18), group and
  layer transforms including skew and parenting, group and layer opacity over overlapping content,
  solid and null layers, multiply and screen, hidden items, `ip`/`op`. Each matches its
  lottie-web reference within the default threshold, or within a recorded per-file one with the
  reason (§10: review the report rather than raise thresholds). Each difference found becomes a
  decision. A luma-matte reference is rendered too and its pixels read, to settle D20's colour
  space before M5 draws mattes. `no_std` wasm build; mark M4 done.
  Landed:
  - 21 fixtures, written by `tests/golden/make_fixtures.py` into `tests/fixtures/scene-*.json`
    (each a 100x100 composition, rendered at 200x200), plus the hand-written `scene-basic`. They
    cover:
    - fill rules: a pentagram, and overlapping shapes under one fill;
    - strokes: caps, joins, a miter limit, and dashes on lines and on shapes in each direction;
    - gradients: linear, radial and stroked;
    - transforms (rotation, scale, skew on two axes, anchor) and parenting (a null whose
      opacity is not inherited);
    - group, layer and fill-plus-stroke opacity; a transformed translucent solid layer;
      multiply and screen;
    - hidden shapes, paints and layers; in/out points at frames 0 and 15; stars and polygons;
      rounded rectangles; a letterboxed render; paint scope; strokes under non-uniform scale.
  - All 22 frames pass `cargo xtask golden`. Mean FLIP runs from 0.0000 (axis-aligned shapes
    on whole pixels match exactly) to 0.0182 (gradient strokes).
  - Away from edges every case is within 2/255 of lottie-web; the larger differences are on
    anti-aliased edges, internal ones included.
  - The default threshold is 0.025: about a third of headroom over the worst case, while a
    colour change of 0.1 in one channel scores 0.041.
  - One case has its own threshold: `scene-hidden-group` (0.12), the D24 difference, since
    lottie-web draws hidden groups (0.114).
  - D15's dash start points and directions, D18's gradients and D20's luma colour space are
    confirmed (see those decisions). No other difference from lottie-web was found.
  - Found on the way: lottie-web's SVG build has its expression interface built in, and it
    throws "Cannot redefine property" when a stroke's dash entries share a name. The error is
    swallowed and the whole layer is left out of the SVG. After Effects writes unique names
    ("Dash", "Gap", "Dash 2", "Offset"), so the fixtures do too. Lottier does not copy the
    failure. `render.mjs` now reports page errors per job, although this one never reaches the
    page.
  - `no_std` wasm build passes. M4 is done (2026-12-26).

### M5. Animation ✅ Done
- Keyframe interpolation (linear, hold, bezier easing, spatial bezier for position), keyframe cursor.
- Precomps, time remapping, time stretch, in/out points, markers.
- Masks, track mattes, trim paths, repeater, round corners, merge paths (ignored, D26).
- Exit: at least 90% of the corpus within the image-difference threshold on sampled frames
  (which files and frames: D27).

Steps, one PR each (decided 2026-12-26, with D26-D28). Mark a step "✅ Done" with a line on
what landed. As in M4: behaviour is read from lottie-web 5.13.0's SVG renderer
(`reference/lottie-web`) and the spec, each finding recorded as a decision with the file it came
from; each step adds one-feature golden fixtures (`tests/golden/make_fixtures.py`, 100x100
rendered at 200x200, frames at keyframes and mid-segment) and extends `tests/alloc.rs` so a
second render of an animated frame still allocates nothing. Local checks per step: tests with
and without std, clippy `-D warnings` in both, the wasm `no_std` build, `cargo deny`, docs, fmt,
`cargo xtask golden`.
- **M5.1. Keyframe interpolation.** ✅ Done. `scene::value::sample` interpolates (the single
  place M4 left for it): linear, hold, cubic bezier easing (lottie-web's `BezierEaser`: Newton
  steps and subdivision on an 11-sample table), per-axis easing, values before the first and
  after the last keyframe, the hold quirks of `interpolateValue` (`PropertyFactory.js`). Kinds:
  numbers, vectors, colours (straight values), bezier paths (vertex by vertex) and gradient
  stops (number by number). Spatial bezier for position (`to`/`ti`): lottie-web walks a
  polyline of the segment by length (`bez.buildBezierData`), which is followed. Auto-orient
  (`ao`). Which time keyframes are in is read from lottie-web. A keyframe cursor in `Scratch`
  (§3.4), kept only if a divan benchmark shows it beats binary search (§6). The `lottier`
  crate's `math.rs` (D28). Tests: easing against the cubic solved by hand, each value kind,
  segment edges, hold, spatial paths against the bezier at the eased arc length; golden
  fixtures for each kind of animation at several frames.
  Landed (rules in D29):
  - `scene/value.rs`: `sample` for numbers, points and colours (a `Lerp` trait), with spatial
    curves (`SpatialCurve`: lottie-web's 150-point polyline walked by arc length, in `f64`);
    `sample_bezier` builds an animated path straight into the shape builder's path, and
    `sample_stops` mixes gradient stops straight into the display list
    (`DisplayList::push_stops_with`), so animation adds no buffer. `ease` solves the cubic.
    Keyframes are found by binary search; no cursor (D29: under 1% of a frame on corpus
    tracks, measured by the new `keyframes` bench).
  - `scene/transform.rs`: `oriented_matrix` adds auto-orient for layers.
  - `src/math.rs` (D28): `atan2`, `abs64`, `sqrt64` over `libm` without std.
  - Keyframe times turned out to be in the containing composition's time, not `(f − st) / sr`
    as this plan first said: `st` cancels in lottie-web and `sr` only enters precompositions.

  Tests (value and transform, 12 new):
  - easing against the Bernstein cubic at 19 points for four curves (one overshooting), the
    linear, 0/1, clamped-handle and non-finite shortcuts;
  - segment lookup before, on and after keyframes, NaN, hold, two keyframes at one time;
  - bezier and per-axis easing on points and colours;
  - spatial points against a 100 000-chord arc-length reference within 0.05, the ends, the
    difference from the parametric point, lottie-web's walk edge, tangents on the line, zero
    tangents, a loop;
  - path morphs (vertex count and closed flag from the first keyframe, a vertex one keyframe
    lacks), gradient numbers;
  - auto-orient through segments and past both ends, on top of `r`, split positions, static
    positions.

  Two deliberate breaks fail them (a keyframe that ends its segment instead of starting the
  next; the motion direction reversed). `tests/alloc.rs` gains an animation played twice at
  quarter frames: eased, per-axis, hold and spatial keyframes, auto-orient, a morph from four
  vertices to five, gradient stops, a dash offset and a polystar's point count. The second pass
  allocates nothing; an allocation slipped into `sample_bezier` fails it. Six golden fixtures
  (`scene-anim-transform`, `-easing`, `-spatial`, `-path`, `-paint`, `-shapes`) at 5-7 frames
  each, on keyframes and inside segments: all 33 frames pass, mean FLIP 0.0000-0.0115.
- **M5.2. Corpus golden images.** ✅ Done. Extend `cargo xtask golden` to the corpus (D27):
  pick the in-scope files from their `FeatureReport`, render their references with lottie-web
  into `corpus/cache/golden/` (`--update --corpus`), compare at the three frames, and write the
  report with a summary (counted, passing, failing by FLIP, out of scope by feature). A corpus
  manifest holds per-file thresholds and reasons. Done early so each later step reports the pass
  rate it reaches; this step records the starting rate.
  Landed:
  - `cargo xtask golden --corpus [--update] [filters…]` (`xtask/src/golden_corpus.rs`). It sorts
    every corpus file into counted, out of scope (with the features), excluded and rejected,
    renders and compares the three frames of each loaded file on all cores, and exits with
    failure while D27's 90% is not met.
    - `--update` renders only missing references, into
      `corpus/cache/golden/<source>/<path>-f<frame>-<w>x<h>.png`.
    - The report is `out/golden/corpus-<time>/`: `index.html` (failing counted files first,
      worst first, then passing, out of scope, excluded, rejected) and `summary.txt`.
    - Filters keep the files whose `source/path` contains one of them.
  - `tests/golden/corpus.toml`: per-file thresholds above the default, or `exclude = true`, each
    with a required reason. An entry naming no corpus file is an error.
  - `tools/golden/render.mjs`:
    - a 30 s timeout per job, with a fresh page after a failure;
    - an optional `error_file` per job: corpus jobs keep lottie-web's errors in a `.err` file
      beside the reference instead of failing the run, while fixtures still must render
      cleanly;
    - every job still loads its file afresh, so a reference never depends on the frames rendered
      before it.
  - `golden.rs` now shares `compare_one`, the report rows and `update_refs` with the corpus
    mode. Fixture behaviour is unchanged (all 55 frames pass).
  - xtask and the PNG crates build optimized in the dev profile (`Cargo.toml`): scoring went from
    13 s to 2 s for three 512 px frames. No library crate depends on them, so the workspace's
    debug builds are unchanged.
  - Times: the 1 534 references take 5 minutes to render; comparing takes 4 minutes on 10
    cores.

  **Starting rate: 130 of 286 counted files pass (45.5%).**
  - Of the 531 files, 244 are out of scope: fonts 97, text 96, effects 89, images 65, 3D 30,
    expressions 29, … One is rejected (a malformed rlottie crash case).
  - 128 of the 156 failing files use a feature later steps add: precompositions 55, trim 50,
    masks 35, alpha mattes 23, merge paths 20, repeaters 8, time remapping 6, time stretch 5,
    round corners 3, luma mattes 2.
  - The other 28 use only what M4 and M5.1 draw, and go to M5.8. Two causes are found so far:
    - lottie-web draws nothing for a layer without `st`: `ip − st` is NaN, so the layer is never
      in range (the lottie-spec `metadata.json` samples). Lottier reads a missing `st` as 0.
    - lottie-web leaves the minified Skottie `phonehub` files blank without an error, and no
      layer element is built. Adding the missing transform and fill properties, names or `ddd`
      does not change it; not yet explained.
  - Only 3 files raise lottie-web errors. None is counted: an unused image asset with an invalid
    data URL, a footage file that times out, and a lottie-ios issue file that throws.
- **M5.3. Precompositions and time.** ✅ Done. Nested programs: a precomposition layer compiles
  its asset's layers once, and each use becomes an instance with its own time, bounded by
  `LoadOptions::max_precomp_instances` and depth (already checked at load, D10). Time: start
  offset, time stretch, time remapping (`tm`, seconds × frame rate), the precomposition clipped
  to its `w`/`h`, a precomposition's opacity as one layer over its content, in/out points of
  inner layers in the inner time. Markers: `Composition::markers()` (name, start, duration).
  Tests: frame mapping by hand for each time feature and nested ones, the instance limit,
  clipping; golden fixtures.
  Landed (rules in D30):
  - `scene::Program` holds one `CompProgram` per composition: the root, then each
    precomposition asset that a drawn layer uses, compiled once (a worklist, no recursion).
    `NodeKind::Precomp` points at its program and carries the clip's size.
  - `CompProgram::evaluate` appends to stacks kept in `Scratch` instead of clearing them.
  - `scene::build` draws recursively (`draw_comp`). For each precomposition layer it computes
    the inner time (`inner_time`), opens the layer's opacity and blend scope and a clip, and draws
    the asset under the layer's matrix.
  - New display commands `PushClip { path, transform }` / `PopClip`. The backend keeps a stack
    of clip coverages, one per depth, reused from frame to frame. A clip that changes nothing
    shares its parent's coverage.
  - `Composition::markers()` and `Composition::marker(name)`, with `lottier::Marker`
    re-exported.

  Tests:
  - 9 scene tests (`scene/precomp_tests.rs`):
    - an asset compiled once for two uses;
    - matrices through the layer and inner parents, and the clip path and its transform;
    - what draws nothing (hidden, missing asset, no area, empty asset);
    - opacity folded or layered, blend modes;
    - the inner time by hand for offset, stretch, negative stretch, remapping and the `op`
      quirk;
    - inner ranges and keyframes in the inner time;
    - nested times and matrices;
    - the depth guard;
    - the stacks unwinding and keeping their capacity.
  - 2 pixel tests: a rotated precomposition against the exact coverage of its turned
    rectangle, and a frame-sized one giving the same bytes as its content drawn directly.
  - `tests/alloc.rs`: nested, rotated, remapped and stretched precompositions played twice
    allocate nothing.
  - Deliberate breaks fail them: the spec's time formula fails 3 scene tests, ignoring clips
    the pixel test, emptying the clip pool the allocation test.

  Golden fixtures `scene-precomp` (one asset twice, scaled and turned at 60%),
  `scene-precomp-time` (offset, stretch, remapping and reversal side by side at 6 frames) and
  `scene-precomp-nested` (two levels, stretched, clipped, at 80% over overlapping layers): all
  11 frames pass. `scene-precomp-nested` has threshold 0.03 with a reason (0.027). Every flat
  area under its 80% group is one premultiplied level off: Chrome rounds the layer's colour
  down where Lottier rounds to nearest. At opacity 100 it scores 0.009.

  **Corpus: 159 of 286 counted files pass (55.6%, from 45.5%).** Of the failing files, only one
  uses precompositions without masks, mattes or modifiers: `lottie-ios/…/issue_1732.json` at
  0.035, with error along a translucent rim and in gradient dithering (left for M5.8).
- **M5.4. Masks.** ✅ Done. New display commands for a layer's mask (coverage built with
  `Spans::combine`, D19) and the scene's mapping: modes add, subtract, intersect, lighten,
  darken, difference and none; opacity; inversion (D19 leaves lottie-web's geometric inversion
  open); expansion (stroke or erode); the start value; animated mask paths. Masks in a layer's
  space under its transform and over its precomposition content. Tests against the exact
  coverage reference; golden fixtures per mode.
  Landed (rules in D31):
  - `scene/masks.rs` maps a layer's masks into `DisplayList::masks` (`Mask`: path, transform,
    mode, opacity, inverted, expansion); `Command::PushLayer` carries an optional `LayerMask`
    (the range and whether the coverage starts full). `shapes::masked_scope` always makes a
    masked layer an offscreen layer, and adds its masks only once the layer has drawn
    something. `value::sample_mask_path` writes a mask path as lottie-web does (no `Z`).
  - `backend.rs` combines the masks when the layer pops (`build_mask`: two accumulation buffers
    used in a fixed order, a fill, a stroke and a scratch coverage, all kept in the backend) and
    composites the layer through them (`Canvas::pop_layer`). A mask that only adds cuts the
    layer to its reach.
  - `lottier-format` reads a mask's legacy `cl`.

  Tests:
  - 9 scene tests (`scene/mask_tests.rs`): modes and `n`, the start value, opacity, inversion
    and expansion carried, open paths, the layer's space and matrix, an animated path at a frame
    inside its segment, the layer a mask needs, a layer that draws nothing, a masked
    precomposition holding a masked layer.
  - 9 pixel tests (`tests/render.rs`) against the exact coverage: an add mask in layer space,
    four modes with opacities, a first subtract, inversion with either winding, an open path,
    positive expansion (opaque stroke over a 50% fill, notched at the first vertex), negative
    expansion, a 50% mask over overlapping drawings (one group), inverted expansion both ways.
  - `tests/alloc.rs`: masked layers and a masked precomposition holding a masked layer, with
    animated paths, opacity and expansion, played twice, allocate nothing.
  - `lottier-format`: `legacy_closed_flag_on_the_mask`.
  - Deliberate breaks fail them: ignoring `cl`, starting full only for subtract, ignoring
    inversion, an allocation in `build_mask`, drawing open paths, a mask without a layer over
    one drawing.

  Golden fixtures `scene-mask-modes`, `-opacity`, `-expansion`, `-anim` (5 frames) and
  `-precomp`: all 9 frames pass, FLIP 0.0021-0.0146. Writing them showed lottie-web's open
  outline (the notch) and its square erosion; the expansion fixture keeps to straight edges and
  away from the layer's origin, where the erosion differs (D31).

  **Corpus: 179 of 286 counted files pass (62.6%, from 55.6%).** 20 files are fixed, none
  regressed. Failing files with masks that use no feature a later step adds (all for M5.8):
  - `lottie-ios/…/cactus.json` (0.031, from 0.060): its masked layers now match; the error left
    is along every outline, the unmasked eyes too, and stays with masks removed.
  - `lottie-ios/…/pr_1699.json` (0.148): not masks. The NULL parent's own `parent` names no
    layer, and lottie-web then drops the whole chain (`buildElementParenting` never calls
    `setHierarchy`), drawing the layer with only its own transform; Lottier keeps the NULL.
  - `lottie-ios/…/issue_2262.json` (0.030, 70 px): not masks. A 25-unit circle comes out
    0.14 px smaller in radius than lottie-web's, filled or as a mask: flattening at 0.25 px
    (D25) puts every chord inside the curve. Small files feel it most.
  Others with masks still fail on trim, repeaters or mattes.
- **M5.5. Track mattes.** ✅ Done. Matte commands on `Canvas::pop_matte` (D20): alpha, inverted alpha,
  luma, inverted luma, the matte source found by `tp` or as the layer above, any layer kind as
  a source (precompositions included), the source's own transform, parents and visibility.
  `scene-luma-matte` joins the manifest. Tests; golden fixtures per mode.
  Landed (rules in D32):
  - `scene/program.rs`: a node carries its matte (`NodeMatte`: mode and source node) and
    whether it draws by itself; matte sources are compiled with their real kind and get
    matrices, hidden and `td` ones included. `CompProgram::instance` gives a source's matrix
    and opacity at a frame, or `None` out of range or transparent.
  - `scene/mod.rs`: `draw_node` wraps a matted layer in its group and draws the source as the
    matte (recursively, bounded by `MAX_MATTE_DEPTH`); `draw_layer` is a layer by itself.
  - Display commands `PushMatte` / `PopMatte { mode }`; the backend pushes a layer for the
    source and applies it with `Canvas::pop_matte`, and leaves matte sections out of the
    matted layer's bounds.
  - **Golden tooling fix** (`tools/golden/render.mjs`): lottie-web's `goToAndStop` counts from
    the animation's first frame (`firstFrame = round(ip)`), so every reference of a file whose
    `ip` is not 0 showed the wrong frame. Jobs now pass `frame − round(ip)`; the 45 references
    of the 15 such corpus files were rendered again (our fixtures all start at 0). Alone it
    makes `issue_1223`, `anubis` and `pr_1728` pass; `pr_1699`'s diagnosis in M5.4 holds at
    the right frame.

  Tests:
  - 10 scene tests (`scene/matte_tests.rs`): the layer above as the source and `td` not drawn,
    every mode, `tp`, a source without `td`, a hidden source, sources out of range or
    transparent with each mode, a matted layer drawing nothing, where opacity, masks and the
    blend mode go, a chain and a cycle, precompositions as the source and inside an asset.
  - 3 pixel tests (`tests/render.rs`) against the exact coverage: alpha and inverted alpha with
    the source's own transform, luma and inverted luma of a grey (D20), a source without `td`.
  - `tests/alloc.rs`: every mode, a moving source leaving its range, a masked and matted
    source, a hidden source and a precomposition source inside a precomposition, played twice,
    allocate nothing.
  - Deliberate breaks fail them: ignoring the source's range, not compiling hidden sources,
    luma read as alpha, the blend mode on the inner group, an allocation in `PushMatte`.

  Golden fixtures: `scene-luma-matte` (written in M4 S6) now compares at 0.0000, confirming
  D20; `scene-matte-modes` (alpha, inverted alpha, luma) and `scene-matte-source` (`tp`, a
  parented and masked source, a source leaving its range, a precomposition source, a matte
  inside a precomposition) at 5 frames: all 7 frames pass, FLIP 0.0000-0.0064. Inverted luma,
  sources without `td` and hidden sources are not in fixtures: lottie-web differs there by
  D20 and D32.

  **Corpus: 195 of 286 counted files pass (68.2%, from 62.6%).** 16 files are fixed (13 by
  mattes, 3 by the tooling fix), none regressed. Failing files with mattes that use no feature
  a later step adds: the two Skia tests D32 departs from (`skottie-chained-mattes`,
  `skottie-matte-visible`), and two just over the threshold, for M5.8: `issue_1762` (0.027, a
  glow of stacked translucent rings, error across it) and `emoji_shock` (0.027, along curved
  outlines, like M5.4's flattening finding).
- **M5.6. Trim paths.** ✅ Done. In `ShapeBuilder`, with the scope lottie-web gives modifiers within
  groups (read from `SVGShapeElement.searchShapes` and `TrimModifier.js`): start, end, offset,
  simultaneous and individual modes, trims stacked on trims, on `lottier-geom`'s `TrimRange`.
  Tests; golden fixtures.
  Landed (rules in D33):
  - `scene/shapes.rs`: `ShapeBuilder::layer` first builds the layer's visible shapes once, in
    file order, into a pool of paths kept between layers and frames (`modify`), and applies each
    trim to the shapes before it in its group when the walk reaches it (`trim`: simultaneous
    with `PathMeasure::trim`, individual through each shape's offset along the total). Paints
    read the pool (`collect`), so a shape covered by several paints is now built once. Every
    layer takes this path, trims or not.
  - `lottier-geom`: `TrimRange::lottie` gives `Full` for a 0-100 range at any offset (D33).

  Tests:
  - 11 scene tests (`scene/trim_tests.rs`): scope (nested groups, siblings, a trim before its
    shapes), a paint between shape and trim, stacking order (inner and in-group, with ranges
    where the other order differs), each mode's lengths, individual mode's own-space lengths,
    wrapping, uncovered shapes and the single-shape case, wrapping on closed and open paths,
    empty and full ranges, hidden trims and shapes, animated start/end/offset, dashes after
    trimming, the pool shared across layers.
  - A pixel test (`tests/render.rs`): a trimmed square filled closed, plain and wrapped,
    against the exact coverage of its polygon.
  - `tests/alloc.rs`: both modes with animated values, wrapping, stacked trims over a nested
    group, a dashed trimmed stroke, a star whose point count grows, two layers of different
    sizes (one in a precomposition) sharing the pool, played twice, allocate nothing.
  - `lottier-geom`: the full-range cases.
  - Deliberate breaks fail them: applying hidden trims, a trim covering every shape built so
    far, individual as simultaneous, walking backwards, lottie-web's full range, allocations
    in `trim`, trims ignored.

  Golden fixtures `scene-trim-modes` (both modes over a square, circle and star, one scaled by
  its group), `scene-trim-offset` (offsets over two turns and negative, a wrapping open path,
  a fill of a trimmed star) and `scene-trim-stack` (stacked trims, a trim over a trimmed nested
  group, a paint before the trim over a dashed stroke, a layer-level individual trim): all 16
  frames pass, FLIP 0.0006-0.0105.

  Performance: `benches/render.rs`, main and this branch run alternately twice: every fixture
  within 1.5% (noise; dashes 1.5% faster). Individual trims measure each shape twice (once for
  the total, once to cut); not tuned.

  **Corpus: 235 of 286 counted files pass (82.2%, from 68.2%).** 40 files are fixed, none
  regressed. Five failing files use trims, all small and just over the threshold:
  `issue_1847` (24 px, 0.038), `issue_2094` (64 px, 0.031), `issue_2130` (70 px, 0.030),
  `skottie_sample_search` (24 px, 0.030), `done.json` (70 px, 0.028). Rendered at 480 px they
  match lottie-web (same extents, trim ends in place); the error runs along every curved
  outline, untrimmed ones too: M5.4's flattening finding, for M5.8. No new cause found.
- **M5.7. Repeater and round corners.** ✅ Done. Repeater (`RepeaterModifier.js`): copies of what
  precedes it in its group, paints included, with the per-copy transform and start and end
  opacity, composite order, bounded by the repeater limit (D10). Round corners
  (`RoundCornersModifier.js`, the spec's rules). Merge paths ignored (D26). Tests; golden
  fixtures.
  Landed (rules in D34):
  - `scene/shapes.rs`: the three walks (`modify` building the pool, `group` drawing, `collect`
    gathering a paint's shapes) take a group's first `end` items and treat the items before
    its last repeater as that repeater's copies (`last_repeater`, `copies`, `copy_transform`).
    `modify` builds the first copy and copies its pool entries for the others, recording the
    count and stride per repeater; `group` and `collect` read copy `g` at the first copy's slots
    plus `g` strides. Round corners run in `modify` like trims.
  - `lottier-geom`: `CornerRounder` (`src/round.rs`): vertices read back from a path, the
    spec's corner rule, lottie-web's cut and handles.
  - `lottier`'s `math.rs` gains `floor` and `powi` (scale per step).

  Tests:
  - 11 scene tests (`scene/repeater_tests.rs`): copy order and steps for both composites,
    opacity by position, a paint after the repeater (copies only), offsets −1 and −1.5,
    rotation and scale around the anchor and their order, fractional, zero and negative counts,
    a hidden repeater, stacked and nested repeaters, trims before and after a repeater, the copy
    limit compounded at render; round corners' scope, radius 0, a hidden modifier, and their
    order with trims.
  - 7 `lottier-geom` tests: a square's four arcs by hand, short segments cut at the middle,
    open ends and curves, handles on the line, a curved closing segment, odd radii, buffers kept.
  - A pixel test (`tests/render.rs`): three copies of a square at their steps and opacities
    against the exact coverage.
  - `tests/alloc.rs`: animated counts, offsets and opacity, a repeater inside a repeated group,
    a trim after a repeater and animated round corners, played twice, allocate nothing.
  - Deliberate breaks fail them: the first copy at the bottom, opacity by step, the offset
    ignored, scale before rotation, copies left empty, the limit not compounded, lottie-web's
    corner rule, opacity reversed (pixels), a new rounder per shape and a cloned path per copy
    (allocations).

  Golden fixtures `scene-repeater` (petals turned with fading opacity, shrinking squares with
  `m` 2, a growing fractional count with an offset, turned copies under a trim; 5 frames) and
  `scene-round-corners` (a square up to past half its side, a star, an open zig-zag, a group
  rounded from outside; 3 frames): all 8 frames pass, FLIP 0.0074-0.0105. A first version of
  `scene-repeater` with a repeater inside a repeated group scored 0.034-0.046: lottie-web's
  nested repeaters, left out (D34).

  Performance: `benches/render.rs` fastest times within 1% of main on every fixture (no fixture
  has a repeater). Each copy costs a path copy in the pool and a walk of its items per paint;
  copies of the same shapes are not shared; not tuned.

  **Corpus: 243 of 286 counted files pass (85.0%, from 82.2%).** 8 files are fixed (7 with
  repeaters and the spec's `rounded_corners.json`), none regressed. One counted file with a
  repeater still fails, for M5.8: `rlottie/…/repro_infinite_loop.json` (0.27, from 0.42), a
  crash reproduction whose copies are scaled 9x in x per step with an offset of 5 (up to about
  10²² wide): both renderers draw horizontal stripes, in different places; probably flattening
  and stroking at that stretch (segment caps), not yet checked.
- **M5.8. Fuzzing and the exit.** ✅ Done. The parse-plus-render fuzz target (§5: a few frames
  of each input at a small size). Close the gaps the corpus report shows; each difference from
  lottie-web becomes a fix or a decision. Exit per D27; mark M5 done.
  Landed, part 1 (the fuzz target):
  - `fuzz/fuzz_targets/render.rs`: inputs as in `parse` (raw, or generated when the first
    byte is ≥ 0x80), loaded with lower render-time limits (`render_options`: 500 repeater
    copies, 5 000 precomposition instances, 1 000 star points, 5 000 dashes) and rendered at the
    in-point, the middle, 3/4, half a frame before and past the end, at 40x32. Checks: every
    pixel is valid premultiplied colour, and the first frame rendered again after the others
    gives the same bytes. CI runs it for 60 s with the other two.
  - Three 5-minute runs (about 600 inputs a second). The second found a timeout: a repeater of
    87 copies whose scale compounds to about 10¹² under a 53-wide round-joined stroke, 3.6 s
    for five frames. The backend outlines strokes in path space at `0.25 / stretch` (D25),
    here 10⁻¹³, far below what f32 can hold at the path's coordinates; flattening caps each
    curve at 1024 points, but each of those inner points got a round join of up to 1024 arc
    points, 3.7 million points per outline. Fixes:
    - `Stroker::stroke` uses at least 2⁻²⁰ times the outline's magnitude (largest coordinate
      plus half the width) as its tolerance, which bounds a curve's inner joins to about 2 300
      points. Ordinary strokes are far above it; golden scores are identical.
    - The backend skips fills and strokes whose bounds miss the clip, or whose bounding
      parallelogram covers under 1/1024 px² (no pixel can move a quarter of a level, so the
      bytes are unchanged); a skipped gradient keeps its table slot.
    The input now takes 18 ms; the third run (136 000 inputs, this one among them) was clean.
  - Tests: `tolerance_is_floored_at_the_outline_precision` (lottier-geom: any tolerance below
    the floor strokes as the floor does, bounded); `drawings_too_small_to_change_a_byte_…` and
    `a_stroke_stretched_a_trillion_times_…` (`tests/render.rs`). Deliberate breaks fail them:
    no floor; the area bound at a whole pixel; strokes culled without their reach. The
    stretched-stroke test takes 0.5 s instead of 0 s without the floor, the same pixels: the
    geometry test is the one that catches it. The case is also a seed
    (`fuzz/seeds/render-stretched-stroke.json`).
  Landed, part 2 (lottie-web's caught errors, D35):
  - `tools/golden/render.mjs` records the errors lottie-web catches while rendering; all corpus
    references were rendered again to find them: 13 counted files, all blank references.
  - `tests/golden/corpus.toml` excludes 15 files with reasons (D35): the 13, and `pr_1632_1/2`.
  - **Corpus: 243 of 271 counted files pass (89.7%, from 243 of 286, 85.0%).** One more passing
    file meets D27. Flattening tried at 0.1 and 0.05 px and kept at 0.25 (D35).
  - Sorting the 28 failing files so far: curves at small sizes (issue_2262, 1847, 2094, 2130,
    1887, 2205, skottie_sample_search, done, emoji_shock, movie_loading, 9squares and its copy
    issue_1837_opacity: these match at 4x; finer flattening trades them, D35); a fractional
    canvas height (`issue_1460`, `h` 58.84, kept as 58; the only such file); a missing `st`
    (3 metadata files); a parent chain lottie-web drops (`pr_1699`); the two D32 matte tests;
    gradient banding (`gradient_pill`); not yet looked at closely: repro_infinite_loop, cactus,
    issue_1762, issue_1732, issue_1744, gatin, gradient_2, gradient_animated_background.
  Landed, part 3 (the exit, D36):
  - The near misses: `gradient_2` and its copy `gradient_animated_background` (0.0251) differ by
    Chrome's gradient dithering, every pixel within a level: threshold 0.026 (D36).
    `gradient_pill` (0.0386) shows the same dithering plus its rim at small size. `gatin`
    (0.0265): Chrome truncates translucent layers where Lottier rounds (D36), plus edge
    differences; kept failing.
  - **Corpus: 245 of 271 counted files pass (90.4%): D27's exit is met.** From 45.5% at M5.2.
  - Left failing (26), by cause: curves at small sizes (12, D35: matching them would mean
    matching Chrome's flattening); a missing `st` (3), a parent chain lottie-web drops
    (`pr_1699`) and a fractional canvas height (`issue_1460`), open for the owner; the two D32
    matte tests; Chrome's dithering and rounding (`gradient_pill`, `gatin`); not explained:
    `repro_infinite_loop` (copies ~10²² wide), `cactus`, `issue_1762`, `issue_1732`,
    `issue_1744`.
  - Performance: not tuned in M5. The inputs collected along the way, and the plan for M6,
    are in [planning-render.md](planning-render.md).
  Landed, part 4 (corner cases, D37):
  - The viewport fits the canvas size as written (`exact_width`/`exact_height`); the spec's
    `metadata.json` samples (3) and `pr_1699` are excluded with their reasons.
  - Tests: `a_fractional_canvas_size_is_kept_as_written` (lottier-format),
    `fractional_sizes_are_fitted_as_written` (viewport, by hand), and
    `a_fractional_canvas_size_is_fitted_as_written` (pixels: the 0.49 px margins of a
    64 x 32.5 canvas at 64 x 32). Fitting the rounded size instead fails the pixel test.
  - `issue_1460` now has the same extents as lottie-web (at 480 px both cover x 4-476) and
    goes from 0.1795 to 0.0507; what is left is the small-size outline error of its thin
    strokes (D35), so it still fails.
  - **Corpus: 245 of 267 counted files pass (91.8%).**

### M6. Public API and performance
- Performance work follows [planning-render.md](planning-render.md) (written at the end of M5):
  goals, exit criteria, method, tasks and results log. **✅ Done 2026-12-31** on x86_64: steady
  frame per-file median 0.878x rlottie, total 0.574x, every feature bucket below 1.0 (RD9);
  tlottie 1.81x, reported without a bar; numbers in docs/benchmarks.md. Left for M6: aarch64
  (not measured) and Miri over the last SIMD code (D1i, D1j).
- Final `Composition` / `Player` / `Surface` API, dynamic properties, dirty rectangles.
  Dynamic properties moved to M9 and dirty rectangles to M8.2 (the owner, 2026-12-31; D50).
- Cached coverage for static subtrees, zero-allocation steady state (enforced by test).
- Optional `parallel` feature: moved to M9 (the owner, 2026-12-28; planning-render.md D2).
- Clearing only what the last frame drew: moved to M9 (the owner, 2026-12-31; planning-render.md
  D3).
- `xtask bench-compare` with results published in `docs/benchmarks.md`. Rendering is in since
  2026-12-27 (`--render`, planning-render.md A1).
- Exit: goal 2 met against rlottie on aarch64 and x86_64; tlottie's numbers reported, without a
  bar (planning-render.md RD9).

### M7. Containers, images, CLI ✅ Done
- `.tgs` and dotLottie support, image layers, the `images` feature.
- CLI: render a frame range to PNG sequence, APNG, GIF or WebP; `diff` between two renders.
- Exit: Telegram sticker samples and dotLottie samples render correctly.

Steps, one PR each (decided 2026-12-31, with D38-D41). Mark a step "✅ Done" with a line on
what landed. As in M5: behaviour comes from the spec, lottie-web 5.13.0 and the dotLottie
specification (https://dotlottie.io/spec/), each finding recorded as a decision with the file
it came from. New input paths get fuzzed and every limit gets a test with its error offset.
Local checks per step: tests with and without std, clippy `-D warnings` in both, the wasm
`no_std` build, `cargo deny`, docs, fmt, `cargo xtask golden`, and `golden --corpus` when
rendering changes.
- **M7.1. `.tgs` and format detection.** ✅ Done. gzip in `lottier-format` (feature `gzip`, D38): the
  header (method 8, flags, optional name, comment, extra and header CRC skipped with bounds), raw
  inflate through `miniz_oxide` into a buffer bounded by a new `LoadOptions::max_decompressed_bytes`
  (checked while inflating, not after), then the trailer's CRC-32 and size. One entry point,
  `lottier_format::parse(bytes, options)`, picks the container from the first bytes (`1F 8B`
  gzip, `PK\x03\x04` zip, else JSON); `parse_json` stays. `Composition::from_slice` uses it.
  Telegram's sticker profile is not enforced; a `.tgs` that breaks it (not 512x512, not 60 fps,
  over 3 s, over 64 KB) gets a warning, and `tgs: 1` is kept in the model. `lottier info`
  prints the container. Tests: truncated and corrupt streams at each point, a CRC or size
  mismatch, a bomb stopped at the limit with its offset, multi-member gzip (first member only,
  with a warning, or an error: decided in the step from what Telegram accepts). Fuzz: the
  `parse` target already reaches this through detection; seeds of `.tgs` files.
  Landed (rules in D42):
  - `lottier-format/src/container/`: `mod.rs` (detection, `parse`, the sticker profile),
    `gzip.rs`, `inflate.rs` (raw deflate through `miniz_oxide`'s core decompressor into a
    buffer that doubles up to `max_decompressed_bytes`, reporting the input it used so the
    trailer can be found) and `crc32.rs` (slicing-by-8, checked against the bitwise definition
    at every length and alignment). Feature `gzip`, on by default in `lottier-format` and
    `lottier`; it builds for `wasm32` without std.
  - `Error::Container` (offset into the container); JSON errors inside keep offsets into the
    JSON, checked by the PD3 rules in `tests/containers.rs`. `max_input_bytes` bounds the
    compressed input, `max_decompressed_bytes` the JSON.
  - `Composition::container` and `tgs`; `lottier info` prints the container (and `--json`
    gives `container` and `tgs`).
  - Tests: `lottier-format/tests/containers.rs` (12: every optional header field, each header,
    stream and trailer error at its offset, a 4 MiB bomb stopped at 1 MiB, the limit exactly
    met, trailing data, the sticker profile, JSON errors inside); `lottier/tests/containers.rs`
    (a `.tgs` renders byte for byte as its JSON at three frames). Fuzz: `parse_and_check` uses
    `parse`, three `.tgs` seeds; 65 000 runs without a crash.
  - Not covered: the self dev-dependency in `lottier-format` turns default features on in its
    tests, so `--no-default-features` tests still have `gzip` (and `std`); the no-gzip path is
    checked by clippy and the wasm build only.
- **M7.2. dotLottie.** ✅ Done. A zip reader in `lottier-format` (feature `dotlottie`, D38): end of
  central directory searched within the last 64 KB + 22 bytes, central entries checked against
  their local headers, stored and deflate only, no zip64, encryption or data descriptors beyond
  what the spec's writers produce; names compared as bytes, `..` and absolute paths rejected.
  Limits: archive entries (new `max_archive_entries`), total decompressed bytes (shared with
  M7.1) and per-entry ratio. `manifest.json` in versions 1 (`animations/`, `images/`) and 2
  (`a/`, `i/`, themes and state machines ignored with a warning, as M9 adds themes). The model:
  a `DotLottie` with the manifest's animations (id, and the parts of the manifest that change
  playback: speed, loop, direction, kept but not acted on in v1); `parse` on a `.lottie` returns
  the active animation (the manifest's first if none is marked), and
  `DotLottie::composition(id)` the others. An image asset whose `u`/`p` names a file in the
  archive becomes `AssetSource::Embedded` with the bytes from the archive (lottie-web's
  `getAssetsPath` rules for the path). Tests: each structure error, both manifest versions, a
  missing manifest (first animation file, with a warning), names that escape, a bomb, an archive
  over the entry limit. Fuzz: a `container` target generating archives around generated Lottie
  documents (as `src/lottie_gen.rs` does for JSON).
  Landed (rules in D43):
  - `container/zip.rs` (the directory, entries checked against their local headers when read,
    stored and deflate, CRC-32 and size checked; zip64, encryption, multi-disk and other
    methods refused), `container/dotlottie.rs` (`DotLottie`: `read`, `manifest`, `initial_id`,
    `initial`, `composition(id)`), `parse/manifest.rs` (the manifest through the same JSON
    reader: `parse::read_document` is now generic over what it reads) and `model::Manifest`,
    `ManifestAnimation`, `Loop`. Feature `dotlottie`, on by default; builds for `wasm32`
    without std. `LoadOptions::max_archive_entries` (default 10 000).
  - `lottier::Composition::from_dotlottie(&archive, id)`; `from_slice` reads the initial
    animation. `lottier info` lists the archive's animations and marks the one shown.
  - Two departures from the plan: no per-entry ratio limit, and names are not rejected (D43).
  - Tests: `lottier-format/tests/dotlottie.rs` (10, with their own zip writer: both manifest
    versions, the initial animation, no manifest, five image path forms, `..`, a missing
    image, data descriptors, errors naming their file with the JSON's own offset and path, every
    directory and entry error at its offset, the entry limit, one budget for an animation and
    its images); `lottier/tests/containers.rs` (two animations of an archive render byte for
    byte as their JSON). rlottie's `1st_animation.lottie` reads and renders.
  - Fuzz: `container` target (`fuzz/src/container_gen.rs`: gzip and zip around generated
    documents, any manifest or none, images, stored and deflate entries, data descriptors, then
    one byte changed or the file cut), added to CI. Its first minute found a central entry
    pointing its local header past the end of the file, reported at that made-up offset; now
    reported at the entry's field (a test covers it). 85 000 runs clean after that; a `.lottie`
    seed.
- **M7.3. Image drawing in `lottier-raster`.** ✅ Done. An image paint: premultiplied RGBA8 pixels, an
  inverse transform from device to image space, sampled bilinearly at pixel centres, clamped
  at the image's edges, times the paint's opacity. An image is drawn as a fill of its rectangle
  with that paint, so coverage, masks, clips, mattes and layers work unchanged (D25). Which
  filter matches Chrome when an image is scaled down a lot (Chrome uses mipmaps there) is
  measured in M7.4's fixtures; bilinear first. Scalar first; SIMD only with a `divan` gain (§6).
  Tests: against an exact `f64` bilinear reference (tests/common) at identity, scale up, scale
  down, rotation and subpixel offsets; opacity; a 1x1 image; edges. Benchmark: image fill rate
  at 64-1024 px.
  Landed (rules in D44):
  - `src/image.rs`: `Image` (premultiplied RGBA8, checked size), `ImagePaint` (image and
    transform), and the private `Sampler` (inverse transform, opacity, channel order);
    `Paint::Image`; `composite::fill_image_row` maps each span's first pixel centre and steps
    along it. Layers, masks and mattes take it unchanged through `Pixels::fill`.
  - Tests: `tests/image.rs` (6) against an independent `f64` bilinear reference over the exact
    coverage, within 1/255 of the colour as stored, exact where texel centres fall on pixel
    centres; identity and whole-pixel offsets, subpixel offsets, scaled up, down and mirrored,
    rotated and skewed, opacity, BGRA, edge clamping past the image, a 1x1 image, singular and
    non-finite transforms. Shifting the sample point by 0.1 px fails five of them. Three unit
    tests in `image.rs`.
  - Speed (`paint_image`, `paint_image_rotated`; x86_64, a 256 px opaque image over the
    ellipse): about 70-80 Mpixel/s at every size (3.5 ms at 512 px), against 1.4 Gpixel/s for
    a linear gradient. The loop without the sampling takes 0.2 ms at 512 px, so the cost is
    the sampling. Clamping the 2x2 block once, a floor without the library call, and integer
    weights in 1/256 (as pixman and Skia) were each measured and gave nothing, so the plain
    `f32` version stays (§6). Left for later, with a profile of real image layers (M7.4's
    corpus files): a SIMD sampler, or an identity-scale fast path.
- **M7.4. Image layers.** ✅ Done. In `lottier` (D39): features `png`, `jpeg`, `webp` and `images`; images
  decoded when the `Composition` is built, with `LoadOptions::max_image_pixels` (per image and
  in total) checked against the header before decoding; an image that fails to decode draws
  nothing, with a warning. External images (`AssetSource::External`) come from the caller: a
  resolver given when loading (shape settled in the step, kept out of `LoadOptions`, which is
  `Copy`), which the CLI implements with files beside the animation, inside its directory only.
  Scene: an image layer draws its asset at `w`x`h` from the layer's origin, fitted by the asset's
  `pr` (default `xMidYMid meet`, lottie-web's `IImageElement`), through the display list as a new
  `DrawImage` command, with the layer's transform, opacity, masks and mattes. `FeatureReport`
  stops calling images unsupported when the feature is on. Golden fixtures: PNG, JPEG and WebP
  images (written by `make_fixtures.py`, committed), scaled, rotated, masked, under a matte,
  with `pr` set. Corpus: the files that were out of scope only for images (65 in M5.2's count)
  come into scope; the step reports the new pass rate and keeps D27's 90%. `tests/alloc.rs`:
  an image layer renders a second time allocating nothing.
  Landed (rules in D45):
  - `lottier/src/images.rs`: PNG (`png`), JPEG (`zune-jpeg`) and WebP (`image-webp`) told
    apart by their first bytes, decoded when the `Composition` is built into premultiplied
    RGBA8 with a mipmap chain; only assets an image layer uses. Features `png`, `jpeg`, `webp`
    and `images` (default). `LoadOptions::max_image_pixels` (32 Mi over a composition,
    checked against each header first); `WarningKind::BadImage` and `MissingImage`;
    `FeatureReport::add_warning`.
  - `Composition::from_slice_with_images(bytes, options, |u, p| ...)` for external images;
    `lottier render` reads them beside the animation, inside its directory only.
  - Scene: `NodeKind::Image` (compiled once: the `pr` fit, the drawn rectangle, the visible
    part of the image), drawn as a `Fill` of that rectangle with the new `Paint::Image`; the
    backend picks the mipmap level from the transform. `lottier-raster`: `ImagePaint::source`,
    samples clamped half a pixel inside a source rectangle (Skia's strict source rectangle).
    The model keeps `pr` (`AssetKind::Image::fit`).
  - Golden fixtures (`make_fixtures.py`, with Pillow; images also in `tests/fixtures/images/`):
    `scene-image` (PNG 1:1, JPEG scaled, WebP turning and growing; 0.003), `scene-image-fit`
    (four `pr` values; 0.025, threshold 0.03 with a reason), `scene-image-masked` (mask and
    matte; 0.009).
  - Tests: `lottier/tests/images.rs` (5: exact pixels at 1:1, every format and PNG colour type
    against the drawing's formula, the pixel limit shared by two images, damaged and unknown
    images, unused assets, external images with and without a resolver); unit tests for the
    fit, mipmaps and level choice, premultiplication; `lottier-raster/tests/image.rs` gains
    source rectangles; `tests/alloc.rs` renders the three fixtures twice, allocating nothing.
    Fuzz `render` (the fixtures are seeds): 15 550 runs clean.
  - **Corpus: 251 of 273 counted files pass (91.9%)** (from 245 of 267). Eight files came in
    (six pass); two are excluded with reasons (`embedded-image`: no picture in its data URL;
    `pr_1930_rz`: D46). `issue_1403` (144 images of 828 x 734, 87 Mi pixels) is now rejected
    by `max_image_pixels`. External images stay out of scope (14 files): the corpus does not
    hold their files.
- **M7.5. CLI output.** ✅ Done. `lottier render` gains `--frames A..B[:STEP]` (default the whole
  animation) and `--format png|apng|gif|webp` (from `-o`'s extension by default). PNG writes a
  sequence (`-o out-%04d.png`); APNG, GIF and WebP one file timed at the composition's frame
  rate (D40). GIF: frames quantized by the `gif` crate, transparency as one key colour below
  half alpha, `--background` to flatten instead. WebP: lossless frames from `image-webp` in our
  own `ANIM`/`ANMF` container, with a decoder test. Tests: each format decoded back (the `png`,
  `gif` and `image-webp` decoders) and compared with the facade's frames: exact for PNG, APNG
  and WebP, within the quantizer's error for GIF; frame count and timing.
  Landed (rules in D47):
  - `lottier-cli/src/encode.rs`: `Format`, `FrameRange` (`A..B[:STEP]`, either end optional),
    `%d`/`%0Nd` names, and one `Sink` per format: PNG files, APNG (`png`), GIF (`gif` 0.14 with
    its NeuQuant quantizer; MIT OR Apache-2.0, `color_quant` MIT, `weezl` MIT OR Apache-2.0),
    WebP (lossless frames from `image-webp`, our `VP8X`/`ANIM`/`ANMF` container). Frames are
    rendered one at a time through one `Player`; only WebP keeps its encoded frames until the
    end.
  - Tests: `lottier-cli/tests/render.rs` (5 new): a PNG sequence, an APNG and a WebP decoded back
    equal the facade's frames byte for byte, with their timing (1/10 s for every third frame at
    30 fps) and frame count; a GIF with and without `--background` keeps transparency below half
    alpha and colours within a mean of 2 levels; several frames into a plain `.png` fail with a
    message. Unit tests for formats, ranges, patterns and delays. libwebp's `webpinfo` and Pillow
    read all three animated files (4 frames, 100 ms each, looping).
- **M7.6. `lottier diff`.** ✅ Done. `lottier diff A B` compares two PNGs, or two animations rendered at
  the same frames and size, with FLIP: mean and maximum per frame, an optional heat-map PNG
  (`--out`), and a failing exit status above `--threshold`. FLIP moves from `xtask/src/flip.rs`
  to a library module of `lottier-cli`, which the xtask then uses, so there is one copy, still
  checked against NVIDIA's values (`xtask/tests/flip`).
  Landed:
  - `lottier-cli` has a library target (`lottier_cli`, `src/lib.rs`) holding `flip` (moved from
    the xtask with its NVIDIA test and the pairs, now `crates/lottier-cli/tests/flip/`), which
    gains `Rgb::over_straight`, `Rgb::over_premul` and `magma` (moved from `golden.rs`).
    `flip::flip` returns `None` for images of different sizes instead of panicking, now that
    it sees user files. The xtask depends on `lottier-cli`; it builds optimized in the dev
    profile like the xtask, so `golden --corpus` still takes 3.5 minutes (251 of 273, as
    before).
  - `src/diff.rs`: `lottier diff A B` on two PNGs (any colour type, compared as given) or two
    animations (rendered at A's size or `--size`, at `--frame`, `--frames` or A's first frame,
    external images read beside each file). Each pair is scored as the golden check scores:
    over black and over white, the worse mean; the heat map the worse per pixel. One line per
    frame; `--out` writes heat maps (numbered for several frames); exit status 0, 1 above
    `--threshold`, 2 when the inputs cannot be compared (as `diff`).
  - Tests: `lottier-cli/tests/diff.rs` (4): an animation against itself scores 0 at four frames;
    FLIP's own `shifted-disc` pair gives NVIDIA's 0.0620 through the CLI, with the threshold
    setting the status and a heat map of the image's size; two animations over a range at a
    chosen size with numbered heat maps; mixed inputs, sizes that differ, animation options on
    PNGs, a missing file and one input exit with 2.
- **M7.7. Exit.** ✅ Done. The samples of D41 go into `corpus/manifest.toml` (dotLottie sources pinned
  by commit and SHA-256) and `tests/fixtures/containers/` (our own `.tgs` and `.lottie` files,
  made by `make_fixtures.py`). `cargo xtask golden --corpus` reads containers: references are
  rendered by lottie-web from the unpacked JSON with archive images inlined as data URLs. Exit:
  every `.tgs` and dotLottie sample in scope passes its threshold, each exception recorded in
  `tests/golden/corpus.toml` with a reason, and the corpus pass rate stays at or above D27's 90%.
  Landed (D48):
  - `corpus/manifest.toml`: sources `dotlottie-rs` and `dotlottie-web` (both MIT, D41), 30
    archives pinned by commit and SHA-256, cache only. Left out: five scripting examples with
    no animation, and `multi.lottie`, a damaged zip that Info-ZIP and Python cannot read either.
    No real Telegram sticker could be pinned to a public commit with a clear licence, so the
    `.tgs` samples are our own.
  - `tests/fixtures/containers/` (written by `make_fixtures.py`): `sticker.tgs` (Telegram's
    profile: 512 x 512, 60 fps, 3 s, `tgs: 1`), `v1.lottie` (two animations, the second shown
    first, a PNG in `images/`) and `v2.lottie` (`a/`, `i/`, a WebP named by file name, an
    empty themes list). Golden cases for every animation: 8 frames, FLIP 0.002-0.012.
  - The golden tools read containers. A manifest case may name a dotLottie `animation`; corpus
    archives count once per animation (`path#id`). Lottier renders through `from_slice` or
    `from_dotlottie`; lottie-web is given the JSON taken out (`out/golden/unpacked/`), with
    archive images inlined as data URLs. `cargo xtask corpus --check` parses through `parse`;
    the speed tools (bench-compare, the parse bench) keep to JSON files.
  - `lottier-format`: `gunzip`, `DotLottie::animation_json` and `DotLottie::image`, the raw
    data for other players; a misplaced zip directory is read from before its end record
    (D48, `ShiftedArchive`).
  - Tests: both kinds of directory damage, the raw-data methods, `gunzip`.
  - **Exit met.** Corpus: **329 of 351 counted entries pass (93.7%)**. All 78 in-scope dotLottie
    animations pass, one (`emojis.lottie#relaxed`, edges and Chrome's gradient dither, D36)
    with a recorded threshold of 0.031. 14 are out of scope (slots, audio, text, 3D, effects).
    The 22 failures are the JSON files that failed before.

### M8. Bindings and first release ✅ Done
- C API with `cbindgen` header and a small C example; WebAssembly package with a JS demo page.
- Documentation (rustdoc for every public item, a guide in `docs/`), crates.io release 0.1.0.
- Exit: published crates, C and wasm examples built in CI.

Steps, one PR each (decided 2026-12-31, with D46 and D49-D55). Mark a step "✅ Done" with
a line on what landed. Nothing is published to crates.io or npm without the owner's go-ahead
for that publish. Local checks per step: as M7 (tests with and without std, clippy `-D warnings`
per crate for each feature set: `lottier-format` and `lottier` with `--no-default-features` and
with each feature alone; the wasm `no_std` build, `cargo deny`, docs with `-D warnings`, fmt,
`cargo xtask golden`, and `golden --corpus` when rendering changes), plus each new crate's own.

Found while planning (2026-12-31):
- `images` builds for `wasm32-unknown-unknown` with std, for each format alone and all three,
  and works there: `scene-image.json` loaded in a wasm module run by Node (no imports needed)
  renders three frames byte for byte as natively, with no warnings. Size of a release module
  with LTO, symbols stripped, no `wasm-opt`: 705 KB (241 KB gzipped) without images, 822 KB
  with PNG, 1.30 MB (453 KB gzipped) with all three decoders.
- rustdoc builds for the four library crates with `-D warnings`; `missing_docs` is already
  denied, so every public item has a doc comment. What is missing is the guide, crate READMEs,
  and crate-level docs that are out of date (`lottier`'s still calls itself "a first API
  (milestone M4)"; the README says "nothing renders yet").
- M6's API items are not built: dynamic properties by key path (§3.4, §4 marks them v1) and
  `render` returning a dirty rectangle (§3.6). The C and JS APIs wrap whatever `Player` is at
  0.1.0 (D50).
- wasm-bindgen's generated code compiles under `#![forbid(unsafe_code)]`, so `lottier-wasm`
  keeps the rule; pixels reach JS as a pointer and length into the module's memory, which
  needs no `unsafe` on the Rust side. A C API cannot: `extern "C"` functions taking raw
  pointers need `unsafe` (D51).
- `cbindgen` is MPL-2.0, which `deny.toml` does not allow as a dependency (D52).
- The names `lottier`, `lottier-geom`, `-format`, `-raster`, `-capi`, `-wasm`, `-cli` and
  `-scene` are free on crates.io, and `lottier` on npm.
- `lottier-raster` has no wasm SIMD128 path (§3.5 plans one); the wasm build uses the scalar
  blends. Left for M9 unless a demo shows it matters.

- **M8.1. Behaviour settled before 0.1.0.** ✅ Done. D46: `rz` turns a layer only when `rx`
  is present, as lottie-web; `pr_1930_rz` comes back into the corpus. D49: `max_image_pixels`
  stays 32 Mi, and `issue_1403` stays rejected. `golden --corpus` rerun and its pass rate
  recorded.
  Landed:
  - `lottier-format`: `RawTransform::build` picks the rotation for layers and shape groups
    (`tr`, which now passes `r` and `rz` through instead of merging them first): `rz` when
    `rx` is present, else `r`; a 3D transform without `rz` falls back to `r` (lottie-web throws
    on it). Two changes for files: a 2D transform with only `rz` no longer turns, and a 3D one
    with both turns by `rz` instead of `r`.
  - Test: `tests/malformed.rs` `rotation_r_or_rz`, five key sets on a layer and on a group;
    the old parser fails it.
  - Corpus: `pr_1930_rz`'s exclusion removed; it passes at 0.0052 on its three frames, as its
    `r` twin does. **330 of 352 counted entries pass (93.8%)**, from 329 of 351; the same 22
    files fail. `issue_1403` is one of the two rejected files, reported with the limit it
    breaks (`assets[55]`); rejected files are never counted, so it needs no exception entry.
- **M8.2. The Rust API for 0.1.0.** ✅ Done. `Player::render` returns a dirty rectangle
  (D50): the bounds this frame drew joined with the last frame's. Then a review of every
  public item of the
  four library crates: `#[non_exhaustive]` on public enums and structs that may grow (errors,
  warnings, features, options, model types), nothing public that only tests need (or behind
  `test-support`),
  re-exports the facade's users need without naming the inner crates, `Composition::model()`
  documented as the inner crate's model (its semver is the inner crate's). Crate-level docs
  rewritten for what each crate does now; each crate's README; `Cargo.toml` metadata
  (description, keywords, categories, readme, `documentation`), `[package.metadata.docs.rs]`
  features; MSRV found by building with older toolchains, set as `rust-version`, checked in CI.
  `cargo package` for each library crate in CI (catches files missing from the package).
  Landed:
  - **Dirty rectangle** (D50): the backend returns the union of the surface bounds of every
    fill and stroke it draws (each one pixel wider for anti-aliasing and cut to its clip; the
    same bounds that cull it, so nothing new is computed); `Player` keeps the last frame's
    and returns both joined, in whole pixels, as `PixelRect`. The whole surface on the first
    frame and when the size or pixel format changes; empty when neither frame drew. Layers,
    masks and mattes composite only inside what their drawings cover, so nothing outside can
    change. `tests/dirty.rs`: over every fixture that loads (2 074 frames at 96 x 80, in order,
    backwards, jumping, outside the animation), no pixel outside the rectangle changes; every
    one of those rectangles is smaller than the surface (the fitted animations leave margins).
    Also first frame, size and format changes, empty frames. Dropping the last frame's bounds, or shrinking them by half a pixel, fails it. The
    allocation tests still count nothing.
  - **API**: `#[non_exhaustive]` on `lottier-raster`'s `Paint`, `BlendMode`, `PixelFormat`,
    `SurfaceError` and `LayerError` (the model's types and the errors, options and reports of
    `lottier-format` had it already). Plain value structs with public fields (geometry,
    gradients and stops, `MaskOp`, `ImagePaint`, the model's `Track`) stay as they are: other
    crates build them with literals, and a field added to one is a breaking change, recorded
    as such. Only `lottier-format`'s `__test_support` is public for tests, hidden and behind
    its feature. The facade re-exports `lottier_format` as `lottier::format` and the types its
    own methods hand out (`Feature`, `Warning`, `WarningKind`, `Limit`; `Manifest`,
    `ManifestAnimation`, `Loop`), so a user needs no other crate.
  - **Docs**: `lottier`'s and `lottier-geom`'s crate docs rewritten for what they do now; a
    README for each crate (shown by crates.io); `LICENSE` copied into each crate, since a
    package holds only its own directory. Metadata: `readme`, `documentation`, `keywords`,
    `categories`, docs.rs features (every feature, but `test-support`).
  - **MSRV 1.88**: 1.85 fails on let chains and `as_chunks` (both 1.88); 1.88 builds every
    crate with and without default features. `rust-version` in the workspace. 1.88's
    dead-code lint flags parser code stable sees as used, so the CI job checks without
    `-D warnings`.
  - **CI**: jobs `msrv`, `docs` (`-D warnings`) and `package` (`cargo package` of the four
    library crates together, each verified against the others' packages); the clippy job runs
    `lottier-format` and `lottier` with no default features and with each feature alone.
    `lottier-cli` keeps `publish = false` until M8.6 (D55 publishes it).
- **M8.3. C API** ✅ Done (`crates/lottier-capi`, names and header per D51-D53). Opaque
  handles:
  `lottier_composition` (load from bytes with options; external images through a callback
  with a `void *user` that copies what it is given before returning; feature report and
  warnings as counts and strings; size, frame rate, in and out points, markers),
  `lottier_dotlottie` (read an archive, count and ids of its animations, initial id, load one
  by id), `lottier_player` (new, render a frame into a caller buffer with width, height,
  stride and pixel format). Every function checks its pointers and returns a status code; the
  last error's message is kept per handle, not in a global. No panics cross the boundary
  (Rust aborts there; the facade does not panic on input). `cdylib` and `staticlib`.
  `examples/c/`: render one frame to a PPM file with no library but the C standard one, built
  and run in CI on Linux, macOS and Windows (MSVC), and under AddressSanitizer on Linux. Rust
  tests call every function, null and bad arguments included; Miri runs them. Fuzz: the
  `render` target through the C API is not needed (same code); one through the callback is.
  Landed (ADR 0011). Two departures from the plan: errors go into a `lottier_error` the
  caller provides, not a message kept per handle (a load that fails has no handle to keep it
  in); and macOS runs the example locally, not in CI (the workflow keeps macOS to `test`, its
  minutes costing 10x).
  - `crates/lottier-capi`: library `lottier` (`liblottier.so`/`.dylib`/`.a`, `lottier.dll`),
    `cdylib` and `staticlib` only: an `rlib` would be `target/*/liblottier.rlib`, the facade's
    file name (Cargo warns of the collision, and may refuse it later), so the tests are unit
    tests and no other crate links the C API as Rust;
    `include/lottier.h` from cbindgen 0.29.4 (committed). Handles `lottier_composition`
    (load from bytes with options and an image resolver; size, frame rate, in and out points,
    frame count, markers, unsupported features and warnings as strings it owns),
    `lottier_dotlottie` (read, animation ids, initial id, load by id with
    `LOTTIER_NOT_FOUND`), `lottier_player` (render into the caller's RGBA8 or BGRA8 buffer,
    with the dirty rectangle) and `lottier_load_options` (each limit by a `LOTTIER_LIMIT_`
    constant, so new limits change no layout). `lottier_error` holds the status, the offset
    and a 512-byte message cut at a character, written whole with `ptr::write`, so
    uninitialized memory is fine; NULL means no error wanted. Strings handed out stop at an
    interior NUL. The image callback's bytes are copied, then given back through `release`.
    `build.rs` names the shared library as installed (`@rpath/liblottier.dylib`, soname
    `liblottier.so`): a prebuilt dylib otherwise named the path it was built at.
  - `unsafe` only in `src/ffi.rs` (D51), every block with `// SAFETY:`; `lib.rs` is
    `#![deny(unsafe_code)]`. CLAUDE.md's rule and ADR 0011 say so.
  - Tests: `src/capi_tests.rs` (7) calls every function, with NULL and bad arguments (unknown
    limits and formats, overflowing sizes, short strides, non-UTF-8 ids, damaged archives);
    pixels and dirty rectangles equal the facade's, a player outlives its composition, every
    limit constant sets its own `LoadOptions` field and reads its default back; two unit tests
    for message cutting. All pass under Miri (7 minutes; `-Zmiri-disable-isolation` to read
    the fixtures).
  - `examples/c/render.c`: one frame to PPM over white, printing the composition's report,
    external images read beside the file through the callback; builds with `-Wall -Wextra
    -Werror -pedantic`. Run here on macOS against the dylib and, under ASan and UBSan,
    against the static library (JSON, `.tgs`, `.lottie`, images, a load error).
  - CI: `capi` (Linux: the example against the shared library, and the static one under
    ASan, UBSan and LeakSanitizer; Windows: MSVC against the DLL), `capi-header` (a fresh
    header must equal the committed one), `capi-miri`.
  - Fuzz: target `images` (the facade's image callback serving the input's second part, so
    damaged images reach the decoders; generated documents name external `img.png`): 86 774
    runs in 90 s clean; in CI's fuzz matrix, with a seed. It goes through the facade, not the
    C API, which has no `rlib` to link; a first version through the C API ran 81 617 runs
    clean, `release` always given back exactly what `resolve` gave.
- **M8.4. WebAssembly package** ✅ Done (`crates/lottier-wasm`, npm package `lottier`, D54).
  wasm-bindgen classes `Composition` (from bytes; external images from a map the JS wrapper fills: it asks
  which images a file names, fetches them, then loads; dotLottie animations listed and picked
  by id) and `Player` (render a frame at a size; pixels as a view over the module's memory,
  ready for `ImageData`). A small ESM wrapper and TypeScript types. Built by
  `cargo xtask wasm` with `wasm-bindgen-cli` pinned to the crate's version (D54). Tests under
  Node in CI (`wasm-bindgen-test`, or the Node check above): a fixture renders equal to the
  native facade's pixels. `examples/web/`: a demo page (file picker or drop, play and pause,
  frame slider, size, feature report), built in CI, served by `cargo xtask wasm --serve`.
  Module size recorded per feature set.
  Landed:
  - `crates/lottier-wasm` (wasm-bindgen 0.2.132, pinned with `=`; no `js-sys`;
    `#![forbid(unsafe_code)]`): `LoadOptions` (limits by camel-case name, whole numbers
    only), `externalImages(bytes, options)` (the external images a file names, each once),
    `ImageSet`, `Composition` (`load(bytes, images, options)`; size, frames, markers,
    unsupported features, warnings), `DotLottie` (ids, initial id, `load(id)`), `Player`
    (`render(frame, w, h, straight)` into a buffer it keeps, returning the dirty rectangle;
    `pixelsPtr`/`pixelsLen` for a view of the module's memory). `ImageData` wants straight
    alpha, so `render` can unpremultiply in place (rounded to nearest; a change of mode, like
    one of size, makes the whole buffer dirty). Options and images are taken by reference:
    wasm-bindgen 0.2.132 has no optional references, and by value it would consume the JS
    object, so the wrapper passes defaults. Feature `images` (default) passes through.
  - `js/lottier.js` (ESM) and `js/lottier.d.ts`: `init`/`initSync`, `loadAnimation(bytes,
    { resolveImage, limits })` (lists external images, awaits `resolveImage` for each,
    loads), `openDotLottie`, `Animation` (`render` gives a view and the dirty rectangle,
    `renderImageData` an `ImageData`), `free()` on everything held.
  - `cargo xtask wasm [--no-images] [--test] [--serve [port]]` (`xtask/src/wasm.rs`): checks
    `wasm-bindgen --version` against `Cargo.lock`, builds, runs `wasm-bindgen --target web`,
    writes `out/wasm/npm/` (`package.json` written out in order: `exports` lists `types`
    first; `npm pack --dry-run`: 9 files, 501 kB). `--test` runs `tests/node.mjs`: 12
    fixtures (shapes, gradients, masks, mattes, precompositions, images embedded and external,
    a `.tgs`, a `.lottie`) give the same pixel hash and dirty rectangles under Node as natively
    (one frame off fails it), plus checks of limits, errors, markers, unsupported features,
    external images through `resolveImage`, straight alpha and dotLottie. `--serve` serves the
    demo with the package and four fixtures (`application/wasm`, no `..`).
  - Module sizes (release, LTO, no `wasm-opt`), with bindings: **1.41 MB (490 KB deflated)**
    with images, **779 KB (265 KB)** without.
  - `examples/web/` (`index.html`, `demo.js`): pick or drop a file (with its images, matched
    by name), samples, an animation picker for dotLottie archives, play and pause, frame
    slider, size, details, markers, unsupported features, warnings, render time, and the
    dirty rectangle: only that part is put each frame, optionally outlined. Checked in
    Chromium (Playwright): images, shapes, a `.tgs` and both animations of a `.lottie`, no
    console errors.
  - CI: `wasm-package` (Node 22, `wasm-bindgen-cli` cached at the locked version, `cargo xtask
    wasm --test`, the no-images build, the demo's syntax; the package as an artifact); MSRV
    covers the crate. Native unit tests: every limit name its own field, whole-number values,
    unpremultiplying.

- **M8.5. Guide.** ✅ Done. `docs/guide.md`: loading (formats, `LoadOptions` and what each limit
  stops, untrusted input), the feature report and warnings, `Composition` and `Player`
  (sharing, threads, no allocation per frame), surfaces and pixel formats, images (formats,
  external images, the pixel limit), dotLottie, markers, the CLI, the C API and the wasm
  package, with examples that are tested (doc tests or CI builds). README rewritten for the
  state at 0.1.0 (what renders, corpus pass rate, speed against rlottie and tlottie).
  Landed:
  - `docs/guide.md`, for people embedding Lottier: what it draws and what it reports instead
    (a table), the first frame, loading and errors, limits for untrusted files (every
    `LoadOptions` field with its default), the feature report, compositions, players and
    threads, surfaces and pixel formats, playing in real time with the dirty rectangle,
    dotLottie archives, images and the external-image callback, `no_std`, the command line,
    the C API and the WebAssembly package.
  - Its 9 Rust examples run as doc tests of `lottier` (`GuideExamples`, under
    `cfg(doctest)` with the default features, so neither the package nor builds without them
    read the guide), against real fixtures through hidden lines. They found one mistake in the
    guide's first draft: `LoadOptions` is `#[non_exhaustive]`, so callers set fields on
    `LoadOptions::default()` rather than using `..LoadOptions::default()`; the guide says so.
    Its C and JavaScript snippets mirror `examples/c` and `examples/web` (built in CI) and were
    checked here with `cc -fsyntax-only` against `lottier.h` and `node --check`.
  - README rewritten for 0.1.0: what renders (330 of 352, 93.8%), Rust, C, JavaScript and
    command-line examples, render speed (docs/benchmarks.md's M6 table) and parse speed,
    safety, the crates. Its Rust example compiles; its C and JS snippets pass the same checks.
    The render comparison's `summary.svg` is not used: its title and footer say "parse"
    (`xtask/src/svg.rs` was written for the parse comparison), and its "median file" row is
    the file with the median Lottier time, not the median ratio, which reads against the
    summary.

- **M8.6. Release 0.1.0.** Release process per D55: version 0.1.0 on the published crates,
  `CHANGELOG.md`'s "Unreleased" becomes 0.1.0, a `docs/release.md` checklist, CI jobs from
  M8.2-M8.4 green, `cargo publish --dry-run` for each crate in order (geom, format, raster,
  lottier, then `lottier-cli`), a tag; prebuilt C libraries on the GitHub release (D53);
  the npm package by the owner (D54). Then, with the owner's go-ahead, the publish itself.
  **Exit**: published crates, C and wasm examples built in CI.
  Prepared (2026-12-31; the tag and the publishes wait for the owner's go-ahead):
  - Version 0.1.0 everywhere (workspace, its dependency entries, path dependencies).
    `lottier-cli` publishable (D55), its binary `doc = false` (its rustdoc page collided with
    the `lottier` library's).
  - `CHANGELOG.md`: `[0.1.0] - unreleased` with a summary of what ships; the entries written
    while building it kept below as "Development history".
  - `docs/release.md`: the checklist (prepare, tag, publish, after), commands included.
  - `.github/workflows/release.yml`: on a `v*` tag, checks it against the version, builds
    `liblottier` and `lottier.h` for Linux x86_64, macOS arm64 and x86_64 and Windows x86_64
    (shared and static, with LICENSE and README), runs the Node check and packs the npm
    tarball, and makes a **draft** GitHub release with them and the CHANGELOG section as
    notes. Nothing in it publishes to crates.io or npm.
  - `cargo publish --dry-run` of the five crates together: each packaged and built from the
    others' packages, uploads aborted. Packages 50-125 KB.
  - The repository was already public when M8.6 started (checked 2026-12-31): no tracked
    secrets or large files.
  - Pre-publish (2026-12-31): CHANGELOG dated, README says 0.1.0 and links crates.io, and
    shows the corrected render card (`docs/images/render-m6.svg`, rebuilt from the M6 run by
    `regenerate_card` with #96's code). The checklist's local checks pass: golden fixtures
    (119), corpus 330 of 352 (93.8%, as at M8.1), `--no-default-features` tests, MSRV 1.88,
    `cargo deny`, the publish dry run of all five crates.
  - **Released 0.1.0** (tag `v0.1.0` on `e62cd7d`, 2026-12-31; published 2027-01-01, with the
    owner's go-ahead, from a clean checkout of the tag): `lottier-geom`, `lottier-format`,
    `lottier-raster`, `lottier` and `lottier-cli` on crates.io (the first upload was refused
    until the account had a verified email; nothing went up before that); the npm package
    `lottier` 0.1.0, published by the owner (npm asks for a one-time password); the GitHub
    release with the C libraries for four targets and the npm tarball, built by the release
    workflow. `cargo install lottier-cli` from crates.io installs a working `lottier`.
    **M8's exit is met**: published crates, the C and wasm examples built in CI.


### M9. After v1
- Text layers, layer effects, remaining modifiers and blend modes, mask feather.
- Dynamic properties by key path (§3.4), moved from M6 (D50).
- dotLottie themes and slots.
- Optional expressions (O7).
- GPU backend experiment (vello or wgpu) driven by the same display list.
- Optional `parallel` feature (§3.7), moved from M6: bands of one frame on a caller-chosen pool.
  Only frames of 1 ms or more would gain (15 of 286 corpus files at the end of M6's speed work;
  the median file takes about 0.12 ms), and M6's criteria compare per-core speed (planning-render.md
  RD1, D2).
- Clearing only what the last frame drew (planning-render.md D3), moved from M6 (the owner,
  2026-12-31). `Surface::clear` is about 8% of a typical frame at memory speed. Needs a contract
  first (was planning-render.md O3): how a caller says its buffer still holds the last frame (an
  opt-in on `Player`, a separate render call, or the default, which would break what `render`
  promises; an opt-in would not show in timings that use each engine's defaults), and what
  happens when the size or surface changes; then an ADR. Measure first how
  much of each frame the last frame's drawings cover over the corpus.
- Smaller native library for mobile apps (the owner, 2026-12-31). `liblottier.so` for Android
  arm64 (release, fat LTO, one codegen unit, NDK 28.2) is 1.9 MB, 1.6 MB stripped; the
  WebAssembly module, the same code, is 1.41 MB with the image decoders and 779 KB without
  (M8.4), so the decoders are about 0.6 MB of it. Measure first, then cut, keeping render speed
  (`cargo xtask bench-compare --render`; §6: a smaller build that is slower needs the owner's
  say):
  - where the bytes are, by crate and function (a size tool such as `cargo-bloat` run as a
    tool, not a dependency), for the `.so` and the wasm module;
  - a size-tuned profile for the C and wasm builds: `opt-level = "s"` or `"z"`,
    `panic = "abort"` (a panic already aborts at the C boundary, so unwind tables buy nothing
    there), `strip`; each measured for size and for frame time;
  - features in `lottier-capi`, as `lottier-wasm` has: build without `images`, or with one
    format (PNG is the common one), for apps whose animations have no images;
  - generic code instantiated many times (properties per value type, SIMD paths per CPU
    feature: AVX2 is useless on ARM, so check only the target's paths are built);
  - the release workflow then ships Android (`arm64-v8a`, `x86_64`) and iOS (an XCFramework of
    the static library) builds, which it does not yet, and records each one's size.

  **Landed** (2027-01-01, D56):
  - Measured (cargo-bloat, `arm64-v8a`, 1.59 MB stripped): of 1.2 MB of code, the parser is
    334 KB (text layers included, parsed though not drawn), std 306 KB (with the backtrace
    symbolizer its panic hook pulls in, which stable Rust cannot leave out), the decoders
    about 370 KB (JPEG 201, WebP 110, PNG and deflate 45), the renderer about 180 KB. The
    SIMD code is chosen by `target_arch`: ARM builds hold only the NEON paths.
  - Stripped `arm64-v8a` size and steady-frame time against release (geometric mean over the
    286 render-list files, this machine, x86_64; every file's pixels equal): `panic =
    "abort"` 1.54 MB, x1.025; `opt-level = "s"` + abort 1.27 MB, x1.94; `"z"` + abort
    1.20 MB, x2.56; `"z"` with `lottier`, raster and geom at 3: x1.89; abort + `"z"` for the
    parser and decoders only 1.37 MB, x1.022 (within the noise: one round of abort alone
    against release measured x1.001).
  - `lottier-capi` features `images` (default) = `png` + `jpeg` + `webp`: without decoders
    944 KB, PNG only 1.06 MB (release profile).
  - `[profile.mobile]` (D56) and `cargo xtask mobile`: PNG only, **1.03 MB** for `arm64-v8a`
    (from 1.59 MB), 1.20 MB for `x86_64`; the iOS library adds 957 KB to a linked, stripped
    app. Each library links `examples/c/render.c`; the `.so` files need only libc, libm and
    libdl, export the header's 28 functions, and have 16 KB-aligned segments (Android 15).
  - Parser built for size (`cargo xtask bench-compare --ab-profile`, 530 files): `"z"`
    (859 KB) median 2.312 (2.270-2.354), `"s"` (949 KB) 1.089 (1.081-1.097), both slower in
    every round. Only the render A/B was run before #101 merged: parse speed is checked too
    from now on.
  - The profile as shipped, against release: parse **no measurable
    difference**, median 0.997 (0.987-1.007); render **no measurable difference**, median
    1.001 (0.996-1.006) (load average about 3 in both).
  - The release workflow ships both (jobs `android`, `ios`; sizes in `sizes.txt` and the job
    summary); CI builds Android on every change (job `mobile`), iOS is checked on a Mac
    before a release (docs/release.md).
  - Left: measuring on an ARM device.
  - Not pursued (the owner, 2027-01-01): a size profile for the wasm module (phones matter
    more than web size); leaving text-layer parsing out of the mobile builds (a `text`
    feature skipping `t`, `fonts` and `chars`: 1,029,328 -> 962,624 bytes, 67 KB, for
    `arm64-v8a`), because text will matter once text layers are drawn, and then the code is
    needed again.

---

## 10. Risks

| Risk | Mitigation |
|---|---|
| Lottie files depend on undocumented lottie-web behaviour | lottie-web is the reference renderer for golden images; record each such case as a fixture with a comment |
| Beating rlottie's tuned SIMD code takes longer than expected | Gains come mostly from doing less work (static caching, sparse spans, O(1) keyframes), not only from SIMD; measure from M3 on so it shows early |
| tlottie already covers the Telegram-sticker case and is faster than rlottie | Compete on breadth (D4), lottie-web accuracy and modular design, and measure against tlottie from M3 on |
| Corpus licences unclear | Write our own fixtures; only commit corpus files with a known permissive licence, download the rest |
| Scope creep (text, effects, expressions) | Kept out of v1 and listed in M9; the `FeatureReport` lets callers see what a file needs |
| Differences in anti-aliasing make golden tests noisy | Perceptual metric with per-file thresholds; review the HTML diff report rather than raising thresholds blindly |

---

## 11. References
- Lottie specification and schema: https://lottie.github.io/lottie-spec/
- Samsung rlottie (MIT, behaviour and speed baseline): https://github.com/Samsung/rlottie
- Telegram rlottie (LGPL-2.1, read only for its crash-case list): https://github.com/TelegramMessenger/rlottie
- tlottie (MIT, Rust, current speed bar for the shape subset): https://github.com/dkaraush/tlottie
- ThorVG (another fast C++ vector and Lottie renderer): https://github.com/thorvg/thorvg
- lottie-web (reference behaviour): https://github.com/airbnb/lottie-web
- Skottie (Skia's Lottie player): https://skia.org/docs/user/modules/skottie/
- dotLottie format: https://dotlottie.io/
- Rasterization background: FreeType "grays", font-rs, tiny-skia, vello's CPU renderer
