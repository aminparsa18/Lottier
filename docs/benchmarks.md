# Benchmarks

**Latest render comparison:** [M6, 2026-12-31](#render-time-against-rlottie-and-tlottie-m6-2026-12-31).
Steady frame per-file median 0.878x rlottie (total 0.574x), every feature bucket below 1.0;
1.81x tlottie, which draws a shape-only subset.
**Latest parse comparison:** [the final measurement](#final-measurement-2026-12-26-d2).
Per-file median 0.752x rlottie and 0.807x tlottie.
**Rasterizer fill rates (M3):** [below](#rasterizer-fill-rates-m3-2026-12-26).

After the render comparison, the sections below are in the order they were measured.

## Render time against rlottie and tlottie (M6, 2026-12-31)

The result of M6's render speed work (planning-render.md, exit criteria in its §1, settled in
RD9-RD11). Regenerate with `cargo xtask bench-compare --render`; this run is
`out/bench-compare/20261231-153118/` (report.md, summary.svg), main at `60b431e` (after D1j).

### Summary

- **Lottier renders faster than rlottie.** Steady frame, per file: median Lottier/rlottie
  **0.878** (95% interval 0.790-0.965; each round 0.897, 0.875, 0.845), total **0.574**
  (68.8 ms against 119.8 ms over 271 files). Lottier is slower on 93 of 271 files.
- **No feature is a weak spot against rlottie**: every bucket's median is below 1.0, in each
  round alone too (table below).
- **First frame** (a new player): median 0.906 against rlottie, 0.894 against tlottie; total
  82.3 ms against 104.5 ms (rlottie) and 93.5 ms (tlottie).
- **tlottie is faster in steady state**: median Lottier/tlottie 1.809 (1.598-2.020), total
  1.96. That comparison has no bar (RD9): tlottie draws a shape-only subset, and for a
  composition with no animated property it copies a frame it kept (about 90 of the 271 files,
  about 33 µs each at 512 px), which Lottier does not do.
- **Where it started** (A1, 2026-12-27, same files and method): median 3.53x rlottie and 7.08x
  tlottie, total 288.4 ms. The steps between are in the table below and in planning-render.md §6.

### Results

Corpus: the 286 files Lottier fully renders (D27's counted scope); rlottie rejects 11 (one by
looping for ever in its rasterizer: `repro_infinite_loop.json`, stopped after 60 s), tlottie 8.
The numbers cover the 271 files all three render. Times per frame, 512 px on the longer side.

| | Steady frame, total | Steady frame, median file | First frame, total | First frame, median file |
|---|---:|---:|---:|---:|
| Lottier | 68.8 ms | 0.11 ms | 82.3 ms | 0.13 ms |
| rlottie | 119.8 ms | 0.13 ms | 104.5 ms | 0.15 ms |
| tlottie | 35.2 ms | 0.05 ms | 93.5 ms | 0.16 ms |

Per-file ratio, Lottier time / other time, steady frame (below 1: Lottier is faster). The
intervals combine a bootstrap over the files with the spread of the rounds (xtask/src/stats.rs):

| | Median (95% interval) | Total ratio (95% interval) | 10th pct | 90th pct | Lottier slower on |
|---|---:|---:|---:|---:|---:|
| Lottier / rlottie | 0.878 (0.790-0.965) | 0.574 (0.388-0.760) | 0.290 | 1.664 | 93 of 271 |
| Lottier / tlottie | 1.809 (1.598-2.020) | 1.957 (1.693-2.222) | 0.887 | 4.294 | 226 of 271 |

Median ratio by feature, steady frame (a file counts in every bucket whose feature it uses):

| Feature | Files | Lottier / rlottie | Lottier / tlottie |
|---|---:|---:|---:|
| plain shapes | 100 | 0.952 | 1.594 |
| gradients | 35 | 0.660 | 2.728 |
| masks | 40 | 0.921 | 1.218 |
| mattes | 31 | 0.588 | 1.809 |
| trims | 62 | 0.952 | 2.011 |
| repeaters | 8 | 0.812 | 1.484 |
| precomps | 66 | 0.823 | 2.003 |

The heaviest files (steady frame, µs; 13 files take 1 ms or more in Lottier, 40% of its total):

| File | Lottier | rlottie | tlottie |
|---|---:|---:|---:|
| `rlottie/example/resource/confetti.json` | 513 | 19,903 | 250 |
| `lottie-ios/Tests/Samples/Issues/issue_1762.json` | 2,875 | 7,676 | 993 |
| `lottie-ios/Tests/Samples/Issues/issue_1732.json` | 6,743 | 7,235 | 3,345 |
| `rlottie/example/resource/1667-firework.json` | 2,510 | 3,135 | 144 |
| `skia/resources/skottie/skottie-mergepaths-effect.json` | 1,922 | 2,787 | 870 |
| `skia/resources/skottie/skottie-chained-mattes.json` | 2,569 | 669 | 1,312 |
| `rlottie/example/resource/tractor.json` | 422 | 2,467 | 200 |
| `rlottie/example/resource/heart.json` | 135 | 2,353 | 78 |
| `lottie-ios/Tests/Samples/Issues/issue_769.json` | 515 | 2,028 | 195 |
| `lottie-ios/Tests/Samples/Issues/issue_2055.json` | 1,773 | 1,867 | 1,022 |
| `rlottie/example/resource/waves_.json` | 1,014 | 1,840 | 238 |

**Files that are not like for like** (RD11: they stay in every number above). The drawing check
compares the sum of the first frame's alpha with Lottier's; 14 files differ by more than 10%
for rlottie and 6 for tlottie (the list is in report.md). The highest ratios against rlottie
are among them or similar: `pr_2478` 14.1x, `skottie_sample_search` 6.2x (rlottie draws
nothing on either) and `skottie-gradient-opacity` 6.2x (rlottie draws none of its gradients).
Then come `pr_1604_2` 8.1x, `bacon` 5.6x, `happy2016` 4.1x and `skottie-chained-mattes` 3.8x,
which the check does not flag and which have not been looked into. Against tlottie the
highest are `1667-firework` 17.4x (rlottie draws 0.45 of its alpha too), `issue_1887` 13.2x
and `blend-mode` 9.4x.

### How it got there

Every three-way run on the same 271 files, steady frame (planning-render.md §2):

| Run (main at) | After | Lottier total | median vs rlottie | total vs rlottie | median vs tlottie |
|---|---|---:|---:|---:|---:|
| 2026-12-27 (89e93da) | baseline (A1) | 288.4 ms | 3.53 | 2.28 | 7.08 |
| 2026-12-27 (3ff7575) | B2 coverage cache, C4 mattes, D1a | 128.4 ms | 1.104 | 1.034 | 2.363 |
| 2026-12-28 (aae954d) | D1b-D1d | 104.6 ms | 1.036 | 0.865 | 2.162 |
| 2026-12-28 (eafc0c3) | D1e-D1g | 84.2 ms | 0.941 | 0.695 | 1.877 |
| 2026-12-31 (36a4c33) | D1h, D1i (busy machine) | 90.0 ms | 0.969 | 0.718 | 1.978 |
| 2026-12-31 (60b431e) | D1j | 68.8 ms | 0.878 | 0.574 | 1.809 |

What made the difference: keeping each drawing's coverage for the next frame when its path,
transform and style are equal (B2, RD7, RD8), which is what static and slowly changing files
needed; mattes applied row by row (C4); then the rasterizer's empty cells skipped in runs
(D1a, D1f), masks combined over covered rows only (D1d), opaque edge pixels blended in SIMD
(D1i), and gradients: linear run by run (D1e) and in chunks (D1h), radial and linear table
indices converted four at a time (D1g, D1j). Tried and not kept: span masks without a layer
(C1), per-row span writers, and other variants listed in planning-render.md §6.

### Method

- **Input.** `cargo xtask bench-compare --render` writes `render-list.txt`: the corpus files
  Lottier fully renders (D27's scope), each at its aspect ratio with the longer side 512 px
  (RD3; tlottie stretches to the buffer, the others fit, so at the composition's own ratio all
  three draw the same pixels), at D27's three frames (in-point, ½ and ¾ of a pass).
- **Steady frame** (RD10): one player that has rendered the three frames renders them again in
  turn; time per frame. **First frame**: a new player for the parsed composition renders the
  in-point. Each is the fastest of runs repeated until 30 ms and at least 5 runs; three rounds,
  the best per file. Parsing is outside every timing; the caller's buffer is sized first, and
  every engine clears it itself.
- **Each engine at its defaults** (RD2): curve tolerance 0.25 px for Lottier, 0.125 px for
  tlottie. **One thread each** (RD1): rlottie is built a second time with `LOTTIE_THREAD=OFF`,
  since with threads even `renderSync` rasterizes on a pool.
- The timing programs are in `tools/render-compare/` (README there); rlottie and tlottie are
  built from `reference/`, outside the workspace, never dependencies.
- Machine: the parse comparison's (Intel Core i5-1038NG7, 4 cores, 8 threads, AVX2; macOS
  26.5.2, x86_64), plugged in; load average 2.1, 1.7, 2.2 at the rounds' ends (the report flags
  163 of Lottier's 286 files as noisy, so single files move by 10-20% between runs; medians and
  totals are steadier). Lottier: rustc 1.100.1, workspace release profile (fat LTO, one codegen
  unit), no `target-cpu`, so SSE2 (AVX2 chosen at run time where `simd.rs` has it). rlottie
  Samsung v0.2-92-gea06d2f, Apple clang 21.0.0, CMake 4.5.1, `-O3`; tlottie v1.0.7-4-gb648861
  (features `std`, `cpu`), same rustc and profile.
- **Not measured:** aarch64 (NEON code paths exist; D1i's and D1j's SIMD have only scalar
  versions there), and sizes other than 512 px.

### Per fixture (divan)

`cargo bench -p lottier --bench render`, a warmed player, frame 0 of a 100x100 fixture into a
512x512 surface, fastest of 100: at the start of M6 (planning-render.md §2, 2026-12-27) and now
(2026-12-31, load about 3, one run). Most of what is left is clearing the 1 MiB surface (about
26 µs, `clear_surface` in the raster bench), since a static fixture's coverage is reused. The
keyframe cases are different: 40 rectangles whose colour, opacity, position and rotation
change every frame, at 64x64, a new frame each iteration, so nothing is reused. They did not
get faster (one run on a busier machine; not looked into).

| Fixture | Start of M6 | Now |
|---|---:|---:|
| `layer-solid` | 39.8 µs | 33.8 µs |
| `shape-ellipse` | 32.3 µs | 28.5 µs |
| `shape-polystar` | 38.7 µs | 30.6 µs |
| `shape-nested-groups` | 30.6 µs | 28.4 µs |
| `shape-stroke-dashes` | 49.1 µs | 31.4 µs |
| `gradient-fill-linear` | 85.4 µs | 40.5 µs |
| `gradient-stroke-radial` | 77.8 µs | 41.6 µs |
| keyframes, 2 / 1000 per track | 35.2 / 41.0 µs | 37.8 / 43.4 µs |

## Parse time against rlottie and tlottie (M1, 2026-12-24)

A one-off comparison for milestone M1's exit criterion "parse time measured against rlottie". It
can now be regenerated with `cargo xtask bench-compare`, which M6 extends to rendering.

### Summary

- **Lottier parses more slowly than both on most files.** Per file, the median Lottier time is
  **1.22-1.24x rlottie's** and **1.37-1.40x tlottie's** (two runs). Lottier is slower than rlottie
  on 438-446 of the 500 files all three load, and slower than tlottie on 405-434.
- On the whole corpus, Lottier's total time is lower than rlottie's (184-193 ms against 236 ms)
  only because rlottie also decodes the embedded images. **Without the 21 files that embed
  images, Lottier takes 175 ms and rlottie 148 ms**: Lottier is 18% slower in total.
- **Files with embedded images are Lottier's worst case against tlottie** (up to 15x): Lottier
  decodes every base64 `data:` URL at load with a byte-at-a-time decoder (about 130 MB/s), while
  tlottie ignores image assets. On the largest file (8.9 MB, 145 embedded JPEGs) Lottier takes
  65-69 ms, of which tokenizing is 1.7 ms: nearly all the rest is base64 decoding.
- The gap is narrowest on files of 100 KB to 1 MB (1.10-1.14x rlottie per file). On files under
  10 KB it is 1.30x rlottie and 1.50x tlottie, so Lottier's fixed cost per file is high.
- **Tokenizing is about a quarter of Lottier's parse time.** serde_json reading the same files into
  `IgnoredAny` takes 49 ms of Lottier's 184-193 ms (26-27%; per-file median 24-25%). Even a
  tokenizer twice as fast (the usual claim for simd-json) would save at most about 13%. Most
  of the time is in Lottier's own visitors, model building and validation. A sampling profile
  shows serde_json's number and string readers, our property and keyframe visitors, and about
  8-10% in `malloc`/`free`.

### What each one does in the measured call

| | Call | Work beyond reading JSON |
|---|---|---|
| Lottier | `lottier_format::parse_json(bytes, &LoadOptions::default())` | Builds the whole-spec model (text, effects, masks, every property), enforces `LoadOptions` limits while reading, validates references and cycles after parsing (D9, D10), fills the `FeatureReport`, decodes base64 `data:` URLs into bytes (does not decode the image). |
| rlottie | `rlottie::Animation::loadFromData(data, key, "", false)` (model cache off) | Copies the input string (taken by value; RapidJSON parses it in place), builds its model, resolves layers and assets, decodes embedded images (base64, then the PNG/JPEG with stb_image), then builds the renderer tree (`renderer::Composition`). |
| tlottie | `tlottie::Composition::parse(bytes, &Limits::default())` | Its own JSON reader and a model of the shape-only subset; enforces `Limits`; image assets are ignored. |

So the comparison is not like for like. rlottie does more work (image decoding, renderer tree),
and tlottie does less (a smaller model, no images). Lottier sits in between and is still the
slowest per file.

### Results

Corpus: the 531 files in `corpus/manifest.toml` (about 31 MB). Loaded: Lottier 530, tlottie 521,
rlottie 505. Rejected by Lottier: `repro_propertyhelper_type_confusion2.json` (intended). The
totals and ratios below cover the 500 files all three load (30.9 MB). Run 2 is shown, with run 1
in brackets where it differs by more than 2%.

| | Total (500 files) | Throughput | Total without the 21 image files (484 files, 28.7 MB) |
|---|---:|---:|---:|
| Lottier | 193.0 ms (184.2) | 160 MB/s (168) | 174.8 ms |
| rlottie | 235.8 ms | 131 MB/s | 148.1 ms |
| tlottie | 175.0 ms (183.1) | 177 MB/s (169) | 172.1 ms |
| serde_json into `IgnoredAny` (tokenizing only) | 49.3 ms | 627 MB/s | |

Per-file ratio, Lottier time / other time (below 1 means Lottier is faster):

| | Median | 10th pct | 90th pct | Min | Max | Lottier slower on |
|---|---:|---:|---:|---:|---:|---:|
| Lottier / rlottie | 1.24 (1.22) | 0.99 (0.97) | 1.61 (1.57) | 0.05 | 1.96 | 446 of 500 (438) |
| Lottier / tlottie | 1.40 (1.37) | 0.97 (0.91) | 3.05 (2.85) | 0.59 | 14.9 | 434 of 500 (405) |

Median ratio by file size (run 2):

| Size | Files | Lottier / rlottie | Lottier / tlottie |
|---|---:|---:|---:|
| under 10 KB | 181 | 1.30 | 1.50 |
| 10-100 KB | 248 | 1.24 | 1.40 |
| 100 KB-1 MB | 66 | 1.14 | 1.22 |
| 1 MB and over | 5 | 1.23 | 0.79 |

Representative files (the same ones as the `sample` benchmarks; fastest time, µs, run 2):

| Role | File | KB | Lottier | rlottie | tlottie |
|---|---|---:|---:|---:|---:|
| smallest | `lottie-spec/tests/animations/valid/unknown-layer.json` | 0.4 | 3.0 | 1.6 | 0.9 |
| median | `skia/resources/skottie/skottie-invert-effect.json` | 17.2 | 75.3 | 62.4 | 41.0 |
| largest | `lottie-ios/Tests/Samples/Issues/issue_1403.json` (145 embedded JPEGs) | 8,873.7 | 69,496 | rejected | 5,605 |
| largest without images | `lottie-web/test/animations/monster.json` | 4,713.1 | 27,560 | 27,182 | rejected |
| text-heavy | `lottie-web/test/animations/banner.json` (11 text layers, 52 glyphs) | 195.8 | 1,437 | 1,265 | 1,059 |
| shape-heavy | `rlottie/example/resource/loading.json` (2,323 shape items) | 526.2 | 4,105 | 2,976 | 2,834 |

rlottie rejects 26 files (3D layers and cameras from Skia and lottie-ios, the spec's `metadata`
samples, three of its own type-confusion repros, a few lottie-ios issue files); tlottie rejects 10
(`monster.json`, the same three repros, two lottie-ios files, four Skia files).

### Method

- **Same method for all three.** Each program reads every corpus file into memory first. Then,
  for each file, it repeats the call until at least 30 ms have passed and it has run at least 5
  times, and keeps the fastest run. The result is passed through `black_box` (Rust) and dropped,
  or destroyed (C++), outside the timed region. Files run one after another, one program at a
  time, on an otherwise idle machine.
- The timing programs are in `tools/parse-compare/`, and `cargo xtask bench-compare` builds and
  runs them (since 2026-12-25; this M1 run used earlier copies of the same programs). rlottie and
  tlottie are built from `reference/` (gitignored), outside the workspace: neither is ever a
  dependency of the workspace.
- Machine: Intel Core i5-1038NG7 @ 2.0 GHz (4 cores, 8 threads, Ice Lake), 16 GB, macOS 26.5.2
  (x86_64), on mains power. Laptop timings drift by about 5% between runs; the medians are
  steadier than the totals.
- Lottier: commit `facb5df` (main after M1's PR #2), rustc 1.100.1 stable, `--release` with
  `lto = "fat"`, `codegen-units = 1` (the workspace profile), no `target-cpu`.
- tlottie: v1.0.7-4-gb648861, same rustc and profile (`opt-level = 3`, fat LTO, one codegen unit),
  `default-features = false, features = ["std"]` (parser only, no renderer).
- rlottie: Samsung v0.2-92-gea06d2f, Apple clang 21.0.0, CMake 4.5.1 with Ninja 1.13.2:
  `cmake -S reference/rlottie -B build-release -G Ninja -DCMAKE_BUILD_TYPE=Release
  -DBUILD_SHARED_LIBS=OFF -DCMAKE_POLICY_VERSION_MINIMUM=3.5` (rlottie's
  `cmake_minimum_required` is older than CMake 4 accepts; the flag is enough, no patch needed).
  That is `-O3 -DNDEBUG` plus rlottie's own `-std=c++14 -fno-exceptions -fno-rtti`, static library,
  thread support on (default). The timing program: `c++ -std=c++17 -O3 -DNDEBUG`, linked against
  `librlottie.a`.
- Tokenizing share: the Lottier program also times `serde_json::from_slice::<IgnoredAny>` on each
  file with the same method.

## After the first speed pass (2026-12-25, branch `parse-speed`)

Same machine and method as above, but the three parsers were each run twice and the best time
per file was kept, because the machine was busier (browser and editor running; load average
about 4). Each change below was measured on its own: the old and new builds ran alternately
(three rounds each, best time per file), and changes that did not measure were reverted.

| Change | Per-file median | Corpus total | Kept |
|---|---:|---:|---|
| base64 decoded four characters at a time (lookup table) | unchanged | -25% (largest file 66.9 -> 13.0 ms) | yes |
| object keys taken from serde_json's borrowed slice, not re-checked as UTF-8 | -5% | -2.4% | yes |
| shape `ty` read into an inline string; shape-list buffers reused | within noise | -2.8% (allocations 214k -> 159k) | yes |
| whole input checked for UTF-8 once, parsed with serde_json's `&str` reader | -5.6% | -6.1% | yes |
| keyframe-track arrays built in reused buffers | within noise | -1.6% (reallocations 40k -> 28k) | no |
| JSON-path index updated in place instead of push and pop per element | within noise | +1.4% | no |

Result on the 500 files all three load:

| | Total | Throughput | Per-file median, Lottier / other | Lottier slower on |
|---|---:|---:|---:|---:|
| Lottier | 160.1 ms (was 184-193) | 193 MB/s | | |
| rlottie | 230.1 ms | 134 MB/s | 1.13 (was 1.22-1.24) | 405 of 500 (was 438-446) |
| tlottie | 176.2 ms | 175 MB/s | 1.26 (was 1.37-1.40) | 384 of 500 (was 405-434) |
| serde_json into `IgnoredAny` | 51.5 ms | 600 MB/s | | |

- Lottier now has the lowest total, but **it is still slower than both on most files**. The gap
  is largest on small files: under 10 KB, 1.20x rlottie and 1.38x tlottie; from 100 KB to 1 MB,
  1.06x and 1.01x.
- The worst files against tlottie are now small text files with embedded glyph outlines
  (`Text_*.json` from lottie-ios, up to 6.5x). tlottie does not read text; rlottie is 1.6x faster
  than Lottier on them.
- Tokenizing alone is now 32% of Lottier's parse time (per-file median 27%). Allocation and our
  own bookkeeping no longer show up as large costs (the two reverted changes). What remains is
  the per-value cost of reading through serde_json's visitor interface (numbers through
  `deserialize_any`, f64 then f32, every value through a visitor) plus building the model.
  Closing the rest of the gap likely needs a different JSON reader (D6).

Representative files after the pass (fastest time, µs):

| Role | Lottier | rlottie | tlottie |
|---|---:|---:|---:|
| smallest | 2.8 | 1.7 | 0.9 |
| median | 73.1 | 61.9 | 40.9 |
| largest (145 embedded JPEGs) | 12,943 | rejected | 5,553 |
| largest without images | 24,559 | 24,713 | rejected |
| text-heavy | 1,414 | 1,259 | 1,035 |
| shape-heavy | 3,458 | 3,078 | 2,623 |

divan after the pass (fastest; medians on a busy machine are less reliable): `corpus/all`
227.4 ms (was 304.7), `committed` 870 µs (was 980), `sample/largest` 12.9 ms (was 60.7),
`sample/median` 72.7 µs (was 80.2), `sample/smallest` 2.72 µs (was 2.90),
`sample/text_heavy` 1.29 ms (was 1.39), `sample/shape_heavy` 3.29 ms (was 3.59).

## Hand-written reader prototype (2026-12-25, branch `json-reader-proto`)

The question (D6): would a hand-written JSON reader be worth replacing serde_json for? Before
rewriting the parser, a prototype reader (`parse/reader.rs`) and a port of only the hottest
path, properties and keyframes (`parse/proto.rs`), were measured against the current serde
path on the same input.

Method: every `f32`, `Vec2`, `Vector` and `Bezier` property in the corpus was extracted as a
standalone snippet (`benches/reader_proto_snippets.py`; 132,246 snippets, 22.6 MB). Each
snippet is parsed by both paths into the same model with the same `Ctx` (limits, JSON path,
warnings, features), and the results are compared: **all 132,246 give identical results**
(property, point buffer, warnings, features, slots). Then both paths parse all snippets,
alternately, 7 rounds, best time kept
(`cargo bench -p lottier-format --features bench-internals --bench reader_proto`).

| Step | f32 | Vec2 | Vector | Bezier | All properties |
|---|---:|---:|---:|---:|---:|
| reader, same structure as the serde visitors | 0.83 | 0.91 | 0.97 | 1.00 | 0.96 |
| ...numbers read in one pass | 0.88 | 0.83 | 0.82 | 0.91 | 0.89 |
| ...plain `[x, y]` points read in one step | 0.87 | 0.81 | 0.88 | 0.72 | 0.77 |
| ...plain numbers in arrays without a path step | **0.81** | **0.75** | **0.77** | **0.71** | **0.74** |

(Time of the reader path divided by the serde path; below 1 is faster.)

What it shows:

- **Replacing the tokenizer alone gains little** (first row: 4%). serde_json's number and
  string reading is fast, and its visitor calls are mostly inlined away.
- **The gain comes from fast paths for Lottie's common shapes**, which a peek-based reader makes
  cheap: a plain `[x, y]` point or a plain number in an array is read in one step, skipping the
  general machinery (type dispatch, the `Numbers` buffer, a JSON-path step per element). The
  general code still handles everything else, and the path is still recorded where an error or
  warning can happen, so results stay identical.
- Properties are about 70% of whole-file parse time, which projected about 19% off whole-file
  parsing. The whole-file measurement below replaces that projection.

### Whole files (2026-12-25, second session)

To measure instead of project, the rest of the parser was ported to the reader enough to parse
whole files: root, assets, layers, transforms, masks, effects, layer styles, shapes, positions and
gradients (`parse/proto_root.rs`, `proto_asset.rs`, `proto_layer.rs`, `proto_shape.rs`; each is a
child module of the serde visitor's file, so both paths fill the same raw records and call the same
`build` and validation code). Text, fonts, glyphs and slots are not ported; files with them are
left out (99 of 531).

Method: `reader_proto` now also parses every manifest file with the real parser
(`parse_json`, serde_json) and with the reader (`__proto::parse_file`), checks the results are
identical (the whole `Composition`, feature report and warnings included), then times both per
file, alternately, keeping the best time of each (at least 3 and up to 200 pairs per file). Each
configuration below was run 3 times and the best time per file across runs was kept, since the
machine was busy (load average 4-5).

**Result: all 431 files the reader reads give an identical model** (1 more is rejected by both).

| | serde (real parser) | reader | reader / serde |
|---|---:|---:|---:|
| Total, 431 files | 185.9 ms | 147.9 ms | **0.80** |
| Per-file median | | | **0.88** (p10 0.75, p90 0.95) |
| under 10 KB (170 files), median | | | 0.90 |
| 10-100 KB (203), median | | | 0.86 |
| 100 KB-1 MB (51), median | | | 0.81 |
| 1 MB and over (7), median | | | 0.75 |
| shape-heavy (`loading.json`) | 3,674 µs | 2,781 µs | 0.76 |
| largest without images (`monster.json`) | 25,721 µs | 17,321 µs | 0.67 |
| median file (`skottie-invert-effect.json`) | 71 µs | 64 µs | 0.90 |
| 145 embedded JPEGs (`issue_1403.json`) | 13,319 µs | 14,449 µs | 1.08 |

The reader is slower on 10 of 431 files, mostly files with long base64 strings, where serde_json's
string scanning is still faster than ours. A single later run on a busier machine (load average
5+) gave total 0.85 and median 0.94: the gain is real but its size moves with machine load, so
take **12-20% off whole-file parsing** as the measured range. Against the per-file medians after
the first speed pass (1.13x rlottie, 1.26x tlottie), 0.88 would put Lottier at about 0.99x
rlottie and 1.11x tlottie: level with rlottie, still behind tlottie (which reads less).

### Ideas from gjson.rs (MIT)

Both were measured on snippets and on whole files, old and new builds run alternately (3 rounds,
best time per file).

| Idea | Snippets | Whole files | Kept |
|---|---|---|---|
| (a) string runs checked 8 bytes per step with a byte-class table (safe `as_chunks`, no `unsafe`), on every string | within noise | total -3.5%, but per-file median +2.8% | no |
| (a) the same, only after a string has run 16 plain bytes (short keys stay in the byte loop) | within noise | total -6.6%, per-file median unchanged; `issue_1403.json` 19.5 -> 13.6 ms | **yes** (credited in THIRD_PARTY.md) |
| (b) "squash": skip unknown arrays and objects by tracking only quotes and brackets | within noise | per-file median +0.8%, total -1.8% (serde's own time moved -3% in the same runs: noise) | **no**, removed |

Snippet strings average 4 bytes (keys like `"k"`), so (a) can only show on whole files, where 24%
of all bytes are in strings longer than 64 bytes (base64 images, expressions).

**(b) is a behaviour change**, and that is a decision, not only a speed question: squash does not
look inside skipped values, so malformed JSON there (`[1 2]`, `{"a" 1}`, `[1,]`, `{,}`, mismatched
brackets) would be accepted instead of rejected, against D9 ("strict on structure"), and Lottier
would accept files serde_json, lottie-web's `JSON.parse` and rlottie's RapidJSON reject. Lottie
readers read almost every key, so there is little to skip in real files, and it measured no gain.
Recommendation: don't adopt it.

### Differential fuzzing

`fuzz/fuzz_targets/differential.rs` parses the same bytes with both paths (fuzz limits) through
`__proto::compare`. Since B2 (2026-12-25) it fails if they disagree on Ok vs Err, on the whole
model when both succeed, or, when both reject, on the kind of error, the limit or the JSON path;
and it checks the reader's offsets against the reader's own rules (planning-parser.md PD3), not
against serde_json: syntax errors against an independent JSON grammar checker
(`parse/json_check.rs`, "first byte where the input stops being valid JSON"), other errors
against where the value their path names starts. The same `compare` runs every integration test
on both paths (`tests/common`) and about 10,000 malformed variants of the fixtures
(`tests/reader_equivalence.rs`). Since B1 no input is skipped.

B2 runs: 5 minutes, 1.9 million inputs, after fixing two finds (a number too large for an `f64`
where another type was expected was a type error on the reader and a syntax error on serde_json;
an out-of-range point on the `[x, y]` fast path had its parent's path); 3 minutes, 1.0 million
inputs, clean, after the speed tuning.

B3 (2026-12-25) added a structured generator (`fuzz/src/lottie_gen.rs`, used when an input's
first byte is 0x80 or above): six 10-minute rounds, about 2.9 million inputs, coverage from
21,710 to 26,315, rounds 5 and 6 under 0.5% growth (the stop rule). One find: serde_json without
`float_roundtrip` reads a long number one ulp off, where the reader is correctly rounded; the
fuzz build now turns that feature on so the reference is exact.

Within seconds it found a disagreement the 132,246 snippets had missed: a keyframe that triggers
a warning when added to its track got the warning path `ks.k[1]` on the reader and `ks.k` on the
serde path (the reader added the keyframe before taking its index off the path). Fixed. A 3-minute
run after the fix (1.02 million inputs, seeded with `tests/fixtures` and `fuzz/seeds`) found
nothing more. Before a switch it should run for hours, with a structured generator as
`parse_json` has, and in CI next to the other targets.

### Every file: text, fonts, glyphs and slots ported (2026-12-25, B1)

`parse/proto_text.rs` (text data, documents, animators, selectors, styles, fonts, glyphs) and
slots in `proto_root.rs` (the reader hands out the raw slice of `p`, as serde_json's `RawValue`
did) complete the port, so the reader now reads every corpus file and `FileResult::Unsupported`
is gone. `tests/reader_equivalence.rs` compares both paths on every fixture and on 39 text, font,
glyph and slot edge cases, with default and tight limits.

**Result: all 530 files that load give an identical model on both paths** (the 1 intended
rejection is rejected by both). Two runs, machine load 7 then 2.6; second run shown, the first
was within 0.015 on every line:

| | serde (real parser) | reader | reader / serde |
|---|---:|---:|---:|
| Total, 530 files | 212.6 ms | 170.8 ms | **0.80** |
| Per-file median | | | **0.88** (p10 0.78, p90 0.94) |
| under 10 KB (195 files), median | | | 0.88 |
| 10-100 KB (260), median | | | 0.86 |
| 100 KB-1 MB (68), median | | | 0.88 |
| 1 MB and over (7), median | | | 0.73 |
| text, fonts, glyphs or slots (98 files) | | | median 0.89, total 0.87, worst 1.03 |
| none of those (432 files) | | | median 0.87, total 0.80 |
| 145 embedded JPEGs (`issue_1403.json`) | 13,504 µs | 15,386 µs | 1.14 |

Text files gain about as much as the rest: their time is mostly glyph shapes, which already used
the ported shape reader. A 5-minute differential fuzz run (2.1 million inputs, seeded with
`tests/fixtures` and `fuzz/seeds`), no longer skipping text inputs, found no disagreement.

### Three-way preview: the reader against rlottie and tlottie (2026-12-25, after B2)

![Parse speed of the reader vs rlottie and tlottie](images/parse-reader-b2.svg)

`cargo xtask bench-compare` times `parse_json`, which is still serde_json until B4. For this
preview its Lottier timer was pointed at the reader for one run (`__proto::parse_file` with
`bench-internals`; the change was reverted after the run), so the numbers are what B4 should
ship. 3 rounds, best time per file, load average 2.0-2.8 (busier than the ±1.5% of
planning-parser.md §3). Report: `out/bench-compare/20261225-135733/report.md` (not committed).

On the 500 files all three load (30.9 MB):

| | Total | Per-file median, Lottier / other (95% interval) | Verdict |
|---|---:|---:|---|
| Lottier (reader) | 114.5 ms (270 MB/s) | | |
| rlottie | 204.9 ms | 0.988 (0.907-1.070) | within noise |
| tlottie | 153.3 ms | 1.135 (1.023-1.246) | Lottier slower |

| Size | Files | Lottier / rlottie | Lottier / tlottie |
|---|---:|---:|---:|
| under 10 KB | 181 | 1.088 | 1.276 |
| 10-100 KB | 248 | 0.968 | 1.063 |
| 100 KB-1 MB | 66 | 0.828 | 0.867 |
| 1 MB and over | 5 | 0.682 | 0.531 |

Against serde_json on main (158 ms total, median 1.16x rlottie and 1.29x tlottie, §2 of
planning-parser.md) the reader brings the total to 114.5 ms and the median level with rlottie.
Exit criteria (planning-parser.md §1) still open: the median against tlottie (1.135), the under
10 KB bucket against rlottie (1.088; per-file fixed cost, task C3), and 166 files over 1.5x
tlottie, led by files with embedded images (up to 5.5x; tlottie does not read images, C1) and
small spec samples.

### After the swap (2026-12-25, B4)

![Parse speed after the swap to the reader](images/parse-reader-b4.svg)

`parse_json` now runs on the reader; serde_json is gone. Battery power (Low Power Mode off),
other apps closed, 3 rounds, best time per file, load average 2.1-3.9 (busier than the ±1.5% of
planning-parser.md §3). Reports: `out/bench-compare/20261225-184210/` (A/B) and
`20261225-184541/` (three-way), not committed.

`cargo xtask bench-compare --ab main` (main is serde_json) on the 530 files both load:

| | Total | Per-file median new / old (95% interval) | Total ratio (95% interval) | Verdict |
|---|---:|---:|---:|---|
| new / old | 191.4 → 150.4 ms | 0.875 (0.825-0.926) | 0.786 (0.716-0.856) | faster |

By size, new / old: under 10 KB 0.901, 10-100 KB 0.859, 100 KB-1 MB 0.834, 1 MB and over 0.688.
New is slower on 56 of 530 files, at most 1.23x (`base64Test.json`, a 475 KB embedded image:
long strings and base64 are task C1).

Three-way, on the 500 files all three load (30.9 MB):

| | Total | Per-file median, Lottier / other (95% interval) | Verdict |
|---|---:|---:|---|
| Lottier | 118.3 ms (261 MB/s) | | |
| rlottie | 208.8 ms | 0.971 (0.922-1.020) | within noise |
| tlottie | 158.5 ms | 1.121 (1.040-1.203) | Lottier slower |

| Size | Files | Lottier / rlottie | Lottier / tlottie |
|---|---:|---:|---:|
| under 10 KB | 181 | 1.061 | 1.243 |
| 10-100 KB | 248 | 0.956 | 1.033 |
| 100 KB-1 MB | 66 | 0.860 | 0.926 |
| 1 MB and over | 5 | 0.721 | 0.532 |

This is close to the preview above (114.5 ms; 0.988 and 1.135), as expected: the swap moved
the reader's code without changing it (the same model and error on 104,692 inputs). Exit criteria
(planning-parser.md §1) still open: the median against tlottie (1.121), the under 10 KB bucket
against rlottie (1.061; C3), and 159 files over 1.5x tlottie, led by small text files (up to
5.2x; tlottie does not read text) and files with embedded images (tlottie does not read images).

### Long strings and base64 (2026-12-25, C1)

![Parse speed of the 21 files with embedded images, main against C1](images/parse-c1-images.svg)

Strings scanned 32 bytes per step, base64 decoded in blocks of 32 characters through shifted
tables, and `data:` URLs borrowed from the input instead of copied. Mains power, load average
2.7-4.0 (busier than the ±1.5% of planning-parser.md §3), best time per file. Reports:
`out/bench-compare/20261225-191038/` (images, against main), `20261225-191112/` (images, against
the last serde_json commit, `b0ec150`) and `20261225-191155/` (whole corpus), not committed.

| Files | Against | Rounds | Total | Per-file median new / old (95% interval) | Verdict |
|---|---|---:|---:|---:|---|
| 21 with embedded images | main (reader) | 9 | 16.0 → 10.9 ms | 0.762 (0.663-0.861) | faster |
| 21 with embedded images | serde_json | 9 | 16.0 → 10.9 ms | 0.772 (0.706-0.838) | faster |
| all 530 | main (reader) | 3 | 149.1 → 145.5 ms | 0.997 (0.988-1.006) | within noise |

| File | serde_json | main (reader) | C1 |
|---|---:|---:|---:|
| `issue_1403.json` (8.9 MB, 145 embedded JPEGs) | 12,143 µs | 12,408 µs | 8,101 µs |
| `base64Test.json` (475 KB, one PNG) | 389 µs | 412 µs | 206 µs |

rlottie and tlottie were not timed again; the three-way numbers above are from before C1.

### Number parsing (2026-12-25, C8)

![Parse speed of the whole corpus, main against C8](images/parse-c8.svg)

Short plain numbers are read straight to an `f32`; the rest go through the general path as before.
`cargo xtask bench-compare --ab main` (main includes C1), mains power, 3 rounds, best time per
file, load average 2.2-2.5 (busier than the ±1.5% of planning-parser.md §3). Report:
`out/bench-compare/20261225-192256/`, not committed.

| | Total (530 files) | Per-file median new / old (95% interval) | Total ratio (95% interval) | Verdict |
|---|---:|---:|---:|---|
| new / old | 146.3 → 134.2 ms | 0.960 (0.928-0.992) | 0.918 (0.875-0.960) | faster |

By size, new / old: under 10 KB 0.968, 10-100 KB 0.958, 100 KB-1 MB 0.938, 1 MB and over 0.947.
The seven files that looked slowest (1.13-1.19x) were timed again with 15 rounds: 0.96-1.00x, so
that was noise. So are the chart's two "slower" bars: over 15 rounds (`20261225-192729/`)
`bm_ronda.json`, the median file of 1 MB and over, is 0.90x and `skottie-invert-effect.json` 0.98x.
rlottie and tlottie are timed again when Phase C is done.

### Fixed cost per file (2026-12-25, C3)

![Parse speed of the files under 10 KB, main against C3](images/parse-c3-small.svg)

Validation after parsing no longer copies layer references and paths, and layers and shapes are
read with fewer temporary buffers. `cargo xtask bench-compare --ab main` (main includes C8), mains
power, best time per file. The machine was busy (load average 2.7-4.0), so expect more noise than
the ±1.5% of planning-parser.md §3. Reports: `out/bench-compare/20261225-202205/` (small files) and
`20261225-202434/` (whole corpus), not committed.

| new / old | Rounds | Total | Per-file median (95% interval) | Total ratio (95% interval) | Verdict |
|---|---:|---:|---:|---:|---|
| 201 files under 10 KB | 9 | 4.2 → 3.9 ms | 0.924 (0.905-0.943) | 0.934 (0.911-0.957) | faster |
| Whole corpus (530 files) | 3 | 131.0 → 128.3 ms | 0.960 (0.933-0.986) | 0.979 (0.850-1.109) | faster (median); total within noise |

By size in the whole-corpus run, new / old: under 10 KB 0.937, 10-100 KB 0.971, 100 KB-1 MB 0.971,
1 MB and over 0.973. The 30 files that looked slowest there (1.09-1.16x) were timed again with 15
rounds (`20261225-202630/`): median 0.974. Two stayed above 1.02x. `issue_2270.json` (1.15x) is an
artefact of keeping the best round: 13 of 15 old rounds took about 116 µs, as did every new one, and
two old rounds were faster. `skottie-gradient-radial-highlight.json` was 1.05x there, but 0.95x in
a separate loop over that file.

### Three-way after C1, C3 and C6-C9 (2026-12-25)

![Parse speed after C6: Lottier, rlottie and tlottie](images/parse-after-c6.svg)

The first comparison with rlottie and tlottie since B4, on main at `b0518f2`.
`cargo xtask bench-compare`, 3 rounds, mains power, load average 2.3-2.7 (busy, so expect more noise
than the ±1.5% of planning-parser.md §3). Report: `out/bench-compare/20261225-220646/`, not
committed. The 500 files all three load:

| | Total | Throughput |
|---|---:|---:|
| Lottier | 95.9 ms | 322 MB/s |
| rlottie | 211.2 ms | 146 MB/s |
| tlottie | 157.6 ms | 196 MB/s |

| Lottier / other | Per-file median (95% interval) | After B4 | Total ratio (95% interval) | Lottier slower on | Verdict |
|---|---:|---:|---:|---:|---|
| rlottie | 0.830 (0.803-0.857) | 0.971 | 0.454 (0.328-0.581) | 124 of 500 | faster |
| tlottie | 0.962 (0.899-1.025) | 1.121 | 0.609 (0.514-0.704) | 228 of 500 | within noise (total: faster) |

rlottie also decodes embedded images, which dominates its total. Without the 16 files that have
`data:image` URLs: Lottier 93.8 ms, rlottie 137.1 ms, tlottie 154.9 ms.

| Size | Files | Median / rlottie | Median / tlottie |
|---|---:|---:|---:|
| under 10 KB | 181 | 0.934 | 1.081 |
| 10-100 KB | 248 | 0.818 | 0.902 |
| 100 KB-1 MB | 66 | 0.714 | 0.737 |
| 1 MB and over | 5 | 0.599 | 0.460 |

**Slower than 1.5x tlottie: 112 of the 500 files** (up to 5.14x), the one exit criterion about
speed that is not met. 106 of them use text, effects, images, layer styles or slots; tlottie
renders shapes only and skips these, while Lottier reads them into the model:

| Files | Count | Median / tlottie | Over 1.5x |
|---|---:|---:|---:|
| Shapes only (markers allowed) | 299 | 0.823 | 6 |
| With text, effects, images, layer styles or slots | 201 | 1.543 | 106 |

The six with shapes only are all under 5 KB: `unknown-layer.json` 2.64x (2.0 µs),
`unknown-shape.json` 1.97x, `matte_two_item_with_lowerlayer.json` 1.60x, `Zoom.json` 1.57x,
`pr_1536.json` 1.54x and `GeometryTransformTest.json` 1.51x (24.3 µs).

What C6, C7 and C9 each gained against main is in the results log of planning-parser.md §6.

### Three-way after C2 (2026-12-25)

![Parse speed after C2: Lottier, rlottie and tlottie](images/parse-after-c2.svg)

C2 reads a static property or an easing handle made of plain numbers in one step instead of key by
key, and scans short keys and skipped numbers faster. Both runs: `cargo xtask bench-compare`,
3 rounds, mains power, load average 2.1-2.6 (busy, so expect more noise than the ±1.5% of
planning-parser.md §3). Reports, not committed: `out/bench-compare/20261225-224200/` (against main)
and `20261225-224422/` (three-way).

Against main at `c64a769`, all 530 files: per-file median 0.872 (0.847-0.896), total 118.2 → 104.4 ms
(0.883). By size: under 10 KB 0.867, 10-100 KB 0.869, 100 KB-1 MB 0.914, 1 MB and over 0.877. Ten
files measured 1.05-1.10x. Six of the slowest-looking files, timed again by CPU cycles for a fixed
amount of work, gave 0.87-0.96x for five and 1.00x for `unknown-layer.json`.

The 500 files all three load:

| | Total | Throughput |
|---|---:|---:|
| Lottier | 84.2 ms | 367 MB/s |
| rlottie | 214.0 ms | 144 MB/s |
| tlottie | 158.5 ms | 195 MB/s |

| Lottier / other | Per-file median (95% interval) | After C6 | Total ratio (95% interval) | Lottier slower on | Verdict |
|---|---:|---:|---:|---:|---|
| rlottie | 0.716 (0.670-0.761) | 0.830 | 0.394 (0.283-0.504) | 63 of 500 | faster |
| tlottie | 0.829 (0.789-0.869) | 0.962 | 0.531 (0.453-0.609) | 184 of 500 | faster |

| Size | Files | Median / rlottie | Median / tlottie |
|---|---:|---:|---:|
| under 10 KB | 181 | 0.795 | 0.955 |
| 10-100 KB | 248 | 0.701 | 0.781 |
| 100 KB-1 MB | 66 | 0.599 | 0.660 |
| 1 MB and over | 5 | 0.522 | 0.395 |

Still slower than 1.5x tlottie: 78 files (112 after C6), up to 4.88x.

### Smaller records (2026-12-25, C4)

Rare large records in the model are boxed, so `Shape` is 176 bytes instead of 280 and `Layer` 384
instead of 552. `cargo xtask bench-compare --ab main` (main includes C2), 6 rounds, load average
2.3-2.6. Report: `out/bench-compare/20261225-231029/`, not committed. All 530 files: per-file median
0.986 (0.984-0.989), total 104.3 → 101.2 ms (0.970, 0.953-0.987), faster in every round. By size:
under 10 KB 0.992, 10-100 KB 0.984, 100 KB-1 MB 0.976, 1 MB and over 0.958. Not yet timed again
against rlottie and tlottie.

### Tiny files with assets (2026-12-26)

`malformed-embedded-image.json` (314 bytes) was the one row of the summary card where Lottier was slower
than rlottie. Two thirds of its time was `malloc` and `free`: 14 allocations, half of them for things
the file does not have. Now the precomposition checks run only if a layer draws a precomposition,
up to 8 assets are searched without a sorted index, assets are read straight into their arena, and
an empty layer list keeps no path. That leaves 6 allocations, and 1.0 µs against rlottie's 1.3 µs.

The gain is limited to such files. `cargo xtask bench-compare --ab main` (main includes C4), 3 rounds,
mains power, load average 1.7-2.3 (`out/bench-compare/20261226-111732/`, not committed): per-file
median 0.993 (0.978-1.008), total 95.1 → 95.0 ms, both within noise. The first version made files
that are mostly one embedded image up to 1.2x slower, because the compiler had inlined the base64
decoder into the asset reader; it is now kept out of line, and `base64Test.json` measured 0.91x main.

### Final measurement (2026-12-26, D2)

![Parse speed and memory: Lottier, rlottie and tlottie](images/parse-final.svg)

`cargo xtask bench-compare` twice in a row, 3 rounds each, mains power, network off, editor and
browser closed, load average 1.5-2.6. Reports, not committed: `out/bench-compare/20261226-111914/`
(run 1) and `20261226-112216/` (run 2, the card above). The 500 files all three load (30.9 MB):

| | Total, run 1 | Total, run 2 | Throughput, run 2 |
|---|---:|---:|---:|
| Lottier | 77.3 ms | 76.9 ms | 402 MB/s |
| rlottie | 193.4 ms | 194.2 ms | 159 MB/s |
| tlottie | 138.8 ms | 137.4 ms | 225 MB/s |

| Lottier / other | Median, run 1 (95% interval) | Median, run 2 (95% interval) | Total ratio, run 2 | Lottier slower on (runs 1, 2) | Verdict |
|---|---:|---:|---:|---:|---|
| rlottie | 0.755 (0.720-0.790) | 0.752 (0.724-0.780) | 0.396 (0.281-0.511) | 47, 38 of 500 | faster |
| tlottie | 0.815 (0.742-0.888) | 0.807 (0.766-0.849) | 0.559 (0.474-0.645) | 171, 172 of 500 | faster |

| Size (run 2) | Files | Median / rlottie | Median / tlottie |
|---|---:|---:|---:|
| under 10 KB | 181 | 0.794 | 0.918 |
| 10-100 KB | 248 | 0.720 | 0.770 |
| 100 KB-1 MB | 66 | 0.627 | 0.646 |
| 1 MB and over | 5 | 0.528 | 0.447 |

The median against rlottie was 0.716 after C2. Lottier did not get slower (total 84.2 → 76.9 ms): all
three ran faster on the quieter machine, and rlottie gained the most per file. The worst files against
rlottie in both runs are `blend-mode.json` (1.26x, 1.44x) and `unknown-layer.json` (1.27x, 1.25x).

**Files slower than 1.5x tlottie: 80 and 82** of the 521 both load, up to 4.6x. In all of them tlottie
does less work, which is the exception planning-parser.md §1 allows:

| Files | Count | Median / tlottie (runs 1, 2) | Over 1.5x (runs 1, 2) |
|---|---:|---:|---:|
| With text, fonts, effects, images, layer styles or slots, which tlottie skips | 206 | 1.313, 1.310 | 77, 79 |
| Without | 315 | 0.718, 0.715 | 3, 3 |

The three without are 6 µs or less each: `unknown-layer.json` (2.35x) and `unknown-shape.json` (1.55x)
consist of a layer and a shape that tlottie drops and Lottier keeps, and in `issue_1687.json` (1.64x)
every shape is hidden, which tlottie also drops.

#### Memory

Heap use of one parse per file, the same 500 files. Every `malloc`, `calloc`, `realloc` and aligned
allocation of the process is counted, in Rust and C++ alike, in a separate pass after the timing
(`tools/parse-compare/alloc-count.c`, macOS only). The counts were the same in both runs.

| | Allocations, total | Bytes asked for, total | Allocations, median file | Peak, median file | Held after parsing, median file | Highest peak |
|---|---:|---:|---:|---:|---:|---:|
| Lottier | 89,202 | 63.2 MB | 73 | 22.3 KB | 18.4 KB | 2.0 MB |
| rlottie | 191,622 | 216.2 MB | 98 | 31.2 KB | 12.7 KB | 22.5 MB |
| tlottie | 378,461 | 94.8 MB | 82 | 28.0 KB | 26.5 KB | 3.1 MB |

- Per file, Lottier makes 0.620x rlottie's allocations and 0.688x tlottie's (medians), and its peak is
  0.715x and 0.548x. It makes more than rlottie on 113 files and more than tlottie on 189.
- rlottie holds less once parsing is done (12.7 against 18.4 KB on the median file): Lottier's model
  keeps the whole format, names included.
- rlottie copies the input first and decodes embedded images, which is most of its highest peak.
- Peak includes the allocator's rounding. A `realloc` is counted as growing in place, so a moment with
  both the old and the new block is not in it.

### simd-json (2026-12-26, D1)

Would simd-json be a faster base than Lottier's own reader? simd-json 0.19.0 (AVX2, chosen at run time)
was timed on its first stage alone: copy the input, which it needs to modify, and build the tape. Best
of 5 per file, the 530 files Lottier loads, a one-off program:

| | Total | Per-file median, against Lottier's whole parse |
|---|---:|---:|
| simd-json tape, buffers reused between files | 93.8 ms | 0.47 |
| simd-json tape, fresh buffers | 107.4 ms | |
| Lottier's reader skipping the whole file (all syntax checked) | 70.9 ms | 0.46 |
| Lottier, whole parse | 115.5 ms | 1 |

The tape is no faster to build than the file is to walk with our reader, and the model would still have
to be built from it. Not used (planning-parser.md PD6). (The laptop was on battery, so compare these
only with each other.)

### What a full switch would take (done: B1-B4)

1. ✅ Done (B1, section above). Port the rest: text documents, animators and selectors (`text.rs`, about 380 lines of
   visitors), fonts, glyphs (`chars`, whose shapes reuse the shape reader) and slots (the reader
   can hand out the raw slice for `p`, so `RawValue` is not needed). About one session.
2. ✅ Done (B2). Errors: decide messages and offsets (the reader has exact byte offsets, so the line/column
   conversion goes away), make the differential target compare them, port the malformed-input
   and limit tests to run on both paths. About one session.
3. ✅ Done (B3, B4, section above). Fuzz the differential target for hours, then swap `parse` to the reader, delete the serde
   visitors and drop `serde` and `serde_json` from `lottier-format` (`Ctx`'s helpers are generic
   over `de::Error` today; they would take the reader's error type). A new ADR superseding
   ADR 0001 (D6). About one session, including review.

So about **three sessions**, and afterwards Lottier owns a JSON reader: a parser for untrusted
input with no outside maintainers. It is about 800 lines, safe Rust, no `unsafe`, already fuzzed,
and simpler than the visitor code it would replace.

## divan benchmarks

`cargo bench -p lottier-format --bench parse` runs:

- `corpus/all`: every manifest file in one iteration (needs `cargo xtask corpus`; left out with a
  message otherwise);
- `committed`: the 32 committed Lottie spec samples (always present);
- `sample/<role>`: the six representative files above (each left out if its file is missing).

These are for tracking Lottier against itself over time. Their times are higher than the
comparison's (for example `corpus/all` 305 ms fastest, 316 ms median, against the 184-193 ms sum
of per-file best times above), because each iteration walks 31 MB with cold caches and divan
reports the distribution, not the best run per file.

Results on the machine above (commit with the benchmark, 2026-12-24):

| Benchmark | Fastest | Median | Median throughput |
|---|---:|---:|---:|
| `corpus/all` | 304.7 ms | 316.4 ms | 143 MB/s |
| `committed` | 980 µs | 1.011 ms | 365 MB/s |
| `sample/smallest` | 2.90 µs | 2.98 µs | 136 MB/s |
| `sample/median` | 80.2 µs | 81.5 µs | 211 MB/s |
| `sample/largest` | 60.7 ms | 66.9 ms | 133 MB/s |
| `sample/largest_no_images` | 23.0 ms | 26.3 ms | 179 MB/s |
| `sample/text_heavy` | 1.39 ms | 1.61 ms | 122 MB/s |
| `sample/shape_heavy` | 3.59 ms | 4.03 ms | 131 MB/s |

## Rasterizer fill rates (M3, 2026-12-26)

M3's exit criterion "benchmarks for fill rate" (planning.md R7). Lottier alone: the comparison
with rlottie and tlottie on whole frames comes with rendering in `cargo xtask bench-compare`
(M6), when there is a scene to render.

**Method.** `cargo bench -p lottier-raster --bench raster` (divan, 100 samples, median shown).
Each shape fills most of a square surface of the given size; buffers (`Rasterizer`, `Spans`,
`Layers`, the surface) are made once and reused, so every number is a steady state with no
allocation. Rates are surface pixels per second (size² / time), not covered pixels, so rows
compare as "how long for a frame of this size". Machine: Intel Core i5-1038NG7 (x86_64, 4 cores,
AVX2), macOS, Rust 1.100.1, release profile (fat LTO); single-threaded. The SIMD loops used AVX2
(R6); NEON is not measured yet.

**What each row times.** "Rasterize" is `Rasterizer::fill` from a path to spans (flattening at
0.25 px, accumulation, span output); "Paint" is `Surface::fill` of spans made once; "Mask" is
`Spans::combine`; "Layer" is a whole-surface `push_layer`, painting an ellipse into it and
`pop_layer` (with a star as luma matte in the last row), which includes clearing the layer.

Median time per frame, and in brackets Mpixel/s of surface:

| | 64 px | 256 px | 512 px | 1024 px |
|---|---|---|---|---|
| Rasterize: filled ellipse | 10.9 µs (375) | 117.5 µs (558) | 424.7 µs (617) | 1.65 ms (635) |
| Rasterize: 7-point star | 8.7 µs (470) | 87.6 µs (748) | 295.6 µs (887) | 1.09 ms (962) |
| Rasterize: stroke outline of an ellipse (width size/64) | 16.8 µs (244) | 91.1 µs (719) | 270.6 µs (969) | 1.17 ms (898) |
| Paint: opaque solid (ellipse spans) | 1.1 µs (3,710) | 5.6 µs (11,626) | 19.7 µs (13,287) | 73.3 µs (14,303) |
| Paint: translucent solid | 1.6 µs (2,576) | 11.7 µs (5,597) | 38.4 µs (6,830) | 130.8 µs (8,017) |
| Paint: linear gradient | 13.2 µs (310) | 161.5 µs (406) | 569.0 µs (461) | 2.45 ms (428) |
| Paint: radial gradient with highlight | 21.6 µs (189) | 296.2 µs (221) | 1.32 ms (198) | 5.28 ms (199) |
| Mask: intersect (ellipse with star) | 4.2 µs (973) | 17.6 µs (3,722) | 35.4 µs (7,403) | 70.5 µs (14,884) |
| Mask: subtract, inverted, opacity 0.8 | 4.3 µs (957) | 17.7 µs (3,698) | 37.3 µs (7,036) | 75.0 µs (13,972) |
| Layer at opacity 1 (clear + paint + composite) | 2.7 µs (1,518) | 26.1 µs (2,511) | 107.3 µs (2,443) | 687.0 µs (1,526) |
| Layer at opacity 0.5 | 10.9 µs (377) | 153.6 µs (427) | 665.8 µs (394) | 2.78 ms (377) |
| Layer, multiply, opacity 0.5 | 14.1 µs (291) | 204.8 µs (320) | 817.8 µs (321) | 3.39 ms (309) |
| Layer with a luma matte, opacity 0.5 | 19.6 µs (209) | 262.1 µs (250) | 1.02 ms (256) | 4.28 ms (245) |

**Reading it.**
- **Rasterizing is the slowest step for solid shapes:** a 512 px ellipse takes 0.42 ms to turn
  into spans and 0.04 ms to paint translucent (0.02 ms opaque). The rasterizer adds every cell
  of a row one by one and pushes one span per pixel, merging runs afterwards; that loop is the
  first target for M6 (planning.md R6).
- **Painting a solid is fast** where the SIMD loops apply (full coverage): 7-14 Gpixel/s opaque,
  6-8 Gpixel/s translucent with AVX2. Edge pixels (partial coverage) are scalar.
- **Gradients are 10-30x slower than solid paint** (a table lookup per pixel, a square root per
  pixel for radial ones, all scalar).
- **Masks cost by edges, not by area:** intersecting two shapes at 1024 px takes 70 µs, as at
  512 px times two, since the work follows the span count.
- **Layers below opacity 1** take the scalar blend (exact single rounding there needs 32-bit
  intermediates): about 6x the cost of a layer at opacity 1, which takes the SIMD path.

## Render time per fixture (M4 S3, 2026-12-26)

`cargo bench -p lottier --bench render`: a warmed-up `Player` renders frame 0 of a
`tests/fixtures` file (100x100 compositions) into a 512x512 RGBA8 surface: surface clear, scene
evaluation, rasterizing and painting, no allocation. Same machine as above (x86_64, AVX2),
divan median. The starting point for M6; clearing the 1 MiB surface is about 20 µs of each.

| Fixture | What it draws | Median |
|---|---|---|
| `layer-solid` | one solid layer | 40.4 µs |
| `shape-ellipse` | a filled ellipse | 32.3 µs |
| `shape-polystar` | a filled star | 39.3 µs |
| `shape-nested-groups` | nested groups, one fill | 30.7 µs |
| `shape-stroke-dashes` | a dashed stroke | 48.7 µs |
| `gradient-fill-linear` | a linear gradient fill | 85.3 µs |
| `gradient-stroke-radial` | a radial gradient stroke | 78.1 µs |
