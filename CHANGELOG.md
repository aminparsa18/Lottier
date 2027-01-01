# Changelog

All notable changes to Lottier's public API are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## Unreleased

- C API (`lottier-capi`): features `images` (default), `png`, `jpeg`, `webp`, so the library
  can be built with fewer image decoders (`--no-default-features --features png`).
- Android (`arm64-v8a`, `x86_64`) and iOS (XCFramework) builds of the C library on GitHub
  releases, smaller than the desktop builds: PNG as the only image format, no unwinding
  (`cargo xtask mobile`).

## [0.1.0] - 2026-12-31

The first release.

- `lottier`: parse Lottie JSON, Telegram `.tgs` stickers and dotLottie archives into a
  `Composition` (immutable, shared between threads) and render any frame with a `Player` into
  premultiplied RGBA8 or BGRA8 `Surface`s, getting back the dirty rectangle. Shape, solid,
  image, null and precomposition layers; fills, strokes with dashes, linear and radial
  gradients; trim paths, repeaters, round corners; masks, track mattes; normal, multiply and
  screen blend modes; time remapping and stretch; markers; PNG, JPEG and WebP images (embedded,
  in an archive, or from a callback). A `FeatureReport` lists what a file uses and cannot be
  drawn (text, effects, expressions…) and recoverable problems. `LoadOptions` bounds everything
  a file can make grow. No panics on bad input, no global state, no threads, no allocation per
  frame once warmed up; `no_std` with `alloc`.
- `lottier-format`: the data model and parser, with its own gzip and zip readers.
- `lottier-geom`: `f32` paths, beziers, flattening, stroking, dashing, trimming, shapes.
- `lottier-raster`: the coverage rasterizer and compositor (SSE2, AVX2 and NEON blends).
- `lottier-cli`: `lottier info`, `lottier render` (PNG, PNG sequences, APNG, GIF, WebP) and
  `lottier diff` (FLIP).
- Outside crates.io: the C API (`liblottier`, `lottier.h`) and the npm package `lottier`
  (WebAssembly), built from `crates/lottier-capi` and `crates/lottier-wasm`.

Rust 1.88 or later.

### Development history

What changed in the public API while it was built, before the first release; kept for
reference (planning.md has the milestones).


#### Changed
- `lottier`: `Player::render` returns the frame's dirty rectangle, a `PixelRect` (was `()`):
  every pixel outside it is as the player's previous frame left it; the whole surface for a
  first frame or a new size or format. Code that used the result as `()` needs a change.
- `lottier-raster`: `Paint`, `BlendMode`, `PixelFormat`, `SurfaceError` and `LayerError` are
  `#[non_exhaustive]`: a `match` on them outside the crate needs a wildcard arm.
- All crates: `rust-version` 1.88 (the oldest toolchain that builds them).
- `lottier-format`: a transform turns by `rz` only when it is 3D (has `rx`), and then ignores
  `r`, as lottie-web does: a 2D layer or shape group with only `rz` no longer rotates, and a 3D
  one with both `r` and `rz` turns by `rz` (`r` if it has no `rz`).
- `lottier-raster`: `Paint` has a new variant, `Paint::Image`, so a `match` on it needs an arm
  for it.

#### Added
- `lottier-wasm`: WebAssembly bindings and the npm package `lottier` (built by `cargo xtask
  wasm`, not published yet): `loadAnimation` with an async external-image resolver and limits,
  `openDotLottie`, `Animation.render` (a view of the module's memory, straight or premultiplied
  alpha, with the dirty rectangle) and `renderImageData`. A demo page in `examples/web`.
- `lottier-capi`: the C API, `liblottier` with `lottier.h` (not published to crates.io): load
  JSON, `.tgs` and `.lottie` with limits and an external-image callback, read dotLottie
  archives by animation id, query a composition, render into RGBA8 or BGRA8 buffers with a
  dirty rectangle. See `examples/c`.
- `lottier`: `PixelRect` (`x`, `y`, `width`, `height`, `is_empty`). Re-exports for what the
  facade's own types hand out: `lottier::format` (the `lottier-format` crate, whose model
  `Composition::model` returns), `Feature`, `Warning`, `WarningKind`, `Limit`, and with
  `dotlottie` `Manifest`, `ManifestAnimation` and `Loop`.
- `lottier-format`: `gunzip` (the JSON inside a `.tgs`), `DotLottie::animation_json(id)` and
  `DotLottie::image(u, p)` (raw data for other players), and the `ShiftedArchive` warning: a
  zip directory misplaced by its end record is read from where it is.
- `lottier`: image layers (features `png`, `jpeg`, `webp`, and `images` for all three, on by
  default): images decoded once when a `Composition` is built, fitted by the asset's `pr`.
  `Composition::from_slice_with_images(bytes, options, resolver)` takes external images from
  the caller.
- `lottier-format`: `LoadOptions::max_image_pixels` (`Limit::ImagePixels`), warnings `BadImage`
  and `MissingImage`, `FeatureReport::add_warning`, and `AssetKind::Image::fit` (`pr`).
- `lottier-raster`: `ImagePaint::source`, the part of an image that may be sampled.
- `lottier-raster`: `Image` (premultiplied RGBA8 pixels, `Image::new(data, width, height)`) and
  `ImagePaint` (an image and the transform from its pixels to the surface), painted through
  `Paint::Image` with bilinear sampling, edge clamping and the fill's opacity.
- `lottier-format`: `parse(bytes, options)`, which reads JSON or a Telegram `.tgs` sticker
  (gzip, new default feature `gzip`), chosen from the first bytes; `parse_json` is unchanged.
  `LoadOptions::max_decompressed_bytes` (default 64 MiB, `Limit::DecompressedBytes`) bounds
  what a container holds; `Error::Container` reports a damaged container with an offset into
  it. `Composition::container` (`model::Container`: `Json`, `Gzip`, `DotLottie`) and
  `Composition::tgs` (the `tgs` field). Warnings `TrailingData` (bytes after the first gzip
  member, ignored) and `NotStickerProfile` (a `.tgs` outside Telegram's sticker limits).
- `lottier`: `Composition::from_slice` reads `.tgs` stickers too (feature `gzip`, default).
- `lottier-format`: dotLottie archives (feature `dotlottie`, default): `DotLottie::read`,
  `manifest()`, `initial_id()`, `initial()`, `composition(id)`, with `model::Manifest`,
  `ManifestAnimation` and `Loop`; `parse` reads an archive's initial animation. Images in the
  archive become embedded images. `LoadOptions::max_archive_entries` (`Limit::ArchiveEntries`).
  Warnings `MissingManifest`, `MissingInitialAnimation`, `DotLottieExtras`,
  `MissingArchiveImage`.
- `lottier`: `Composition::from_dotlottie(&archive, id)`, and `DotLottie` re-exported;
  `from_slice` reads an archive's initial animation.
- `lottier-raster`: `Spans::copy_from(other)`, a copy that reuses the buffers it has (no
  allocation once they are large enough).
- `lottier-format`: `Composition::exact_width` and `exact_height`, the canvas size as written.
  The spec makes `w` and `h` integers, but some files hold fractions; `width` and `height` are
  still the size rounded down.
- `lottier-geom`: `CornerRounder::round(path, radius, out)`, which rounds a path's corners as
  Lottie's round corners modifier does (corners between straight segments, cut at most half a
  segment, handles of `LOTTIE_KAPPA` times the distance); its buffers are kept between calls.
- `lottier`: `Composition::markers()` and `Composition::marker(name)`, the animation's named
  segments, with `Marker` (name, start frame, duration in frames) re-exported from
  `lottier_format::model`.
- `lottier-geom`: `Point`, `Affine` (Canvas `a..f` layout; `then`, `invert`, `rotate_degrees`
  exact at right angles), `Rect`, and `Path` (move, line, cubic, close; `elements()` yielding
  `PathEl`; `transform`, `extend_transformed`, `bounds`; `clear` keeps capacity) with
  `Path::push_bezier` building a sub-path from Lottie vertices (`BezierVertex`).
- `lottier-geom`: `CubicBez` (`eval`, `deriv`, `deriv2`, `split`, `subsegment`,
  `flatten_segments` with `MAX_FLATTEN_SEGMENTS`) and `Path::flatten(tolerance, callback)`, which
  turns curves into lines within a given tolerance without allocating.
- `lottier-geom`: `PathMeasure` (`set_path`, `length`, `extract(from, to, out)`, `trim`) and
  `TrimRange::lottie(start, end, offset)`, which computes the part of a path a Lottie trim keeps
  as lottie-web does (clamping, offset, swap, rounding to 1e-4, wraparound).
- `lottier-geom`: shape builders `Path::push_rect`, `Path::push_ellipse` and
  `Path::push_polystar` (`Polystar`, `PolystarKind`), with lottie-web's start points, point
  order, tangents and kappa (`LOTTIE_KAPPA` = 0.5519), and a `Direction` (clockwise or
  counter-clockwise).
- `lottier-geom`: `Stroker::stroke(path, &StrokeStyle, tolerance, out)`, which turns a path
  into its stroke outline (to fill with the non-zero rule), with `LineCap` (butt, round,
  square), `LineJoin` (miter, round, bevel) and a Canvas-style miter limit; the scratch buffer
  is kept between calls.
- `lottier-geom`: `PathMeasure::dash(pattern, offset, max_dashes, out) -> Dashing`, which cuts a
  path into the dashes of a Canvas/SVG dash pattern (odd patterns repeat, the offset wraps, the
  pattern restarts per sub-path, a dash through a closed sub-path's start is one dash as in Skia,
  zero-length dashes are dots); unusable patterns and patterns that would exceed `max_dashes`
  append the whole path instead.
- `lottier-raster`: `Rasterizer::fill(path, &transform, FillRule, width, height, &mut Spans)`,
  which turns a path (a fill, or a stroke outline) into anti-aliased coverage with the non-zero
  or even-odd `FillRule`, clipped to the surface; curves are flattened in device space within
  `Rasterizer::set_tolerance` (`DEFAULT_TOLERANCE` = 0.25 px). `Spans` holds the result as sorted
  runs of equal 8-bit coverage per row (`Span { x, len, coverage }`; `row`, `rows`,
  `y_start`/`y_end`), and keeps its buffers between fills. Constants `BAND` (rows per band) and
  `MAX_DIMENSION` (largest surface side a fill covers).
- `lottier-raster`: `Surface` over the caller's buffer (`Surface::new(data, width, height,
  stride, PixelFormat) -> Result<Surface, SurfaceError>`; `PixelFormat::Rgba8Premul` and
  `Bgra8Premul`), with `clear(Color)`, `fill(&Spans, &Paint, opacity)` (source-over),
  `pixel(x, y)` and accessors. `Color` (straight RGBA in [0, 1]; `from_rgba8`, `TRANSPARENT`,
  `BLACK`, `WHITE`) and `Paint::Solid(Color)`.
- `lottier-raster`: gradients. `ColorTable::new(&[ColorStop], &[OpacityStop])` (256 entries,
  colour and opacity stops interpolated separately and multiplied; `set`, `get`, `TABLE_SIZE`),
  and `Paint::LinearGradient(LinearGradient { table, start, end, transform })` and
  `Paint::RadialGradient(RadialGradient { table, center, radius, focal, transform })`, with
  `RadialGradient::lottie_focal(start, end, highlight_length, highlight_angle)`. `Paint` now has
  a lifetime (`Paint<'a>`) and is no longer `PartialEq`.
- `lottier-raster`: `Spans::combine(&mask, MaskOp, width, height, &mut out)`, which applies a
  mask to coverage and keeps it sparse; `MaskOp { mode, opacity, inverted }` (`MaskOp::new`) with
  `MaskMode::{Add, Subtract, Intersect, Lighten, Darken, Difference}`.
- `lottier-raster`: offscreen layers. `Canvas::new(Surface, &mut Layers)` with `fill`,
  `push_layer(Option<Rect>)`, `pop_layer(opacity, BlendMode, Option<&Spans>)`,
  `pop_matte(MatteKind)`, `depth` and `finish`; `Layers` keeps the buffers between frames;
  `BlendMode::{Normal, Multiply, Screen}`, `MatteKind::{Alpha, InvertedAlpha, Luma,
  InvertedLuma}`, `LayerError` and `MAX_LAYER_DEPTH`.
- `lottier-geom`: `Affine::skew_axis(skew_degrees, axis_degrees)`, Lottie's skew along a skew
  axis as lottie-web builds it, in closed form.
- `lottier-format`: `LoadOptions::max_dashes` (default 100 000), the most dashes one stroke
  draws before it is drawn solid.
- `lottier`: a first public API (M4). `Composition` (`from_slice`, `from_slice_with`, `width`,
  `height`, `frame_rate`, `in_point`, `out_point`, `frame_count`, `feature_report`, `model`;
  cheap to clone, `Send + Sync`), `Player` (`new`, `composition`, `render(frame, &mut
  Surface)`), `Error` (`Format`, `Surface`), and re-exports of `Surface`, `PixelFormat`,
  `SurfaceError`, `LoadOptions` and `FeatureReport`. Renders shape, solid and null layers with
  groups, transforms, fills, strokes, dashes, gradients, opacity and the normal, multiply and
  screen blend modes; animation and the rest come in M5.
- `lottier-format`: `parse_json(bytes, &LoadOptions) -> Result<Composition, Error>` and the full
  data model in `lottier_format::model`: every layer type, every shape item, text, effects, masks,
  track mattes, assets, markers, fonts, glyphs and slots; `Property<T>` (static or keyframe
  `Track<T>`), bezier points and gradient stops in shared buffers. Names (`nm`, `mn`) of layers,
  shapes, effects, masks and assets are `Name` ranges into `Composition::names`; read one with
  `Composition::name_text`. Rare large records are boxed: `ShapeKind::Repeater` and
  `GradientStroke`, `LayerKind::Text`, and the 3D fields of `Transform`.
- `lottier-format`: `LoadOptions` limits with safe defaults, the `Limit` enum, and a single
  `Error` enum with byte offset and JSON path.
- `lottier-format`: `FeatureReport`: features used (`Feature`), features v1 cannot render, and
  grouped warnings (`Warning`, `WarningKind`).
- `lottier-cli`: `lottier info <file> [--json]`.
- `lottier-cli`: `lottier render <file> -o <out.png> [--frame N] [--size WxH] [--background
  COLOR]`, one frame to an 8-bit RGBA PNG.
- Workspace skeleton: `lottier`, `lottier-geom`, `lottier-format` and `lottier-raster` crates,
  with no public API yet.
- `lottier-format`: `WarningKind::InvalidUtf8`.

#### Changed
- `lottier`: `Player::render` fits the canvas size as written, fractions included (as
  lottie-web's `viewBox`), instead of the size rounded down: a 100 x 58.84 animation is no
  longer stretched by 1.4%.
- `lottier-geom`: `Stroker::stroke` uses a tolerance of at least 2⁻²⁰ times the outline's
  magnitude (the path's largest coordinate plus half the width), the precision of f32 at that
  size. A smaller tolerance only added points: under a huge transform (a repeater compounding
  its scale, found by fuzzing) one curve could become a million points. Outlines at ordinary
  tolerances are unchanged.
- `lottier`: `Player::render` skips fills and strokes that cannot change a pixel: those whose
  bounds miss the clip, and those covering under 1/1024 of a pixel in all. The pixels are the
  same; the time spent on such drawings (outlining, flattening) is saved.
- `lottier`: `Player::render` draws repeaters and round corners (M5.7). Repeaters: copies of
  the items before them with each copy's step (rotation and scale around the anchor, then
  position), offset, composite order and start/end opacity as lottie-web, bounded by
  `max_repeater_copies` at render too; paints after a repeater draw only the copies, and
  negative offsets step evenly (planning.md D34). Round corners: corners between straight
  segments, as the spec defines them. Before, both were ignored.
- `lottier`: `Player::render` draws trim paths (M5.6): start, end and offset (animated too),
  simultaneous and individual modes, trims stacked on trims and trims over nested groups, as
  lottie-web applies them: a trim changes the shapes before it, and every paint covering them
  draws them trimmed, a paint placed between the shape and the trim included. Hidden trims and
  hidden shapes take no part, as the spec says (planning.md D33). Before, trims were ignored.
- `lottier-geom`: `TrimRange::lottie` returns `Full` when start and end (clamped and rounded)
  are 0 and 100 whatever the offset, so the shape is kept as it is, as the spec says; before, an
  offset made it a `Wrapped` range that opened a closed path at the offset, as lottie-web does.
- `lottier`: `Player::render` draws track mattes (M5.5): alpha, inverted alpha, luma and
  inverted luma, the source named by `tp` or the layer above, drawn with its own transform,
  parents, opacity, masks and range (precompositions included); a source without `td` or a
  hidden one still mattes, as the spec says (planning.md D32). Before, mattes were ignored and
  matte sources never drew.
- `lottier`: `Player::render` draws layer masks (M5.4): add, subtract and intersect (lighten,
  darken and difference as add, as lottie-web), mask opacity, inversion (the outside of the path,
  as the spec says), lottie-web's expansion, and animated mask paths, in the layer's space and
  over a precomposition's content (planning.md D31). Before, masks were ignored.
- `lottier-format`: a mask's legacy `cl` flag (files exported before 4.4.18) closes its path, as
  the legacy `closed` flag already did for shape paths.
- `lottier`: `Player::render` draws precomposition layers (M5.3): each asset compiled once,
  drawn with its own time (start offset, time stretch, time remapping, as lottie-web), clipped
  to the layer's `w` x `h` and under the layer's opacity and blend mode.
- `lottier`: `Player::render` animates (M5.1): keyframes are interpolated as lottie-web does
  (linear, hold, bezier and per-axis easing; points, colours, paths and gradient stops; spatial
  tangents by arc length) and auto-oriented layers turn along their motion. Before, an animated
  property kept its first keyframe's value at every frame.
- `lottier-format`: `Feature::MergePaths` is documented as drawn the way lottie-web draws it:
  ignored, the shapes painted as if the modifier were absent (planning.md D26).
- `lottier-format`: `Direction` keeps the shape's `d` as written (`Missing`, `Clockwise`, `Two`,
  `CounterClockwise`, `Other`) instead of `Normal`/`Reversed`; `Direction::reversed_rect()` and
  `Direction::reversed()` give lottie-web's reading for rectangles and for ellipses and stars
  (planning.md D15). Before, `d` = 2 read as reversed and a missing `d` could not be told from 1.
- `lottier-format`: input that is not valid UTF-8 is no longer rejected when the bad bytes are
  inside strings; each invalid byte is read as `?` and reported as `WarningKind::InvalidUtf8`
  (lottie-web plays such files). Invalid bytes outside strings are still a syntax error at the
  same offset.
- `lottier-format`: error paths inside `slots` now name the slot (`slots.<id>.p`).
- `lottier-format`: JSON is read by Lottier's own reader instead of `serde_json`
  (ADR 0008), so `lottier-format` no longer depends on `serde` or `serde_json`. What callers see:
  - error offsets are exact byte offsets: a syntax error points at the first byte where the
    input stops being valid JSON (the end of the input if it stops too early), any other error
    at where the value its JSON path names starts. Before, offsets came from serde_json's line
    and column and pointed wherever it had stopped reading;
  - wrong-type errors read "expected X, found Y" (for example "expected a keyframe, found a
    number") instead of serde_json's "invalid type: …" wording. Syntax messages are unchanged,
    except "trailing comma" is also reported inside values Lottier skips (was "expected value");
  - numbers with many digits are correctly rounded; serde_json (without its `float_roundtrip`
    feature) could be one ulp off;
  - JSON nesting is limited to 127 levels where the parser reads values ("recursion limit
    exceeded", as before); values it skips (unknown keys) have no depth limit.

#### Fixed
- `lottier-format`: a legacy text document (`t.d` without `k`) with a key Lottier does not read
  was rejected with a syntax error; the key is now skipped.
