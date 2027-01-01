# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

Lottier is a Lottie animation renderer written from scratch in Rust: parse `.json` / `.tgs` /
`.lottie` files and render any frame into a caller-provided pixel buffer. It aims to be faster than
rlottie, safe on untrusted input, and free of global state.

**[planning.md](planning.md) is the source of truth** for goals, architecture, feature scope,
decisions and milestones. Parser speed work has its own plan, exit criteria and results log in
**[planning-parser.md](planning-parser.md)**, finished on 2026-12-26 (D13), so M2 can start.
Render speed work (M6) has its plan in **[planning-render.md](planning-render.md)**, written at
the end of M5 and finished on 2026-12-31 (results in docs/benchmarks.md). Read the relevant
section before starting work, and keep it current in the same change:
- a finished milestone is **marked "✅ Done"** in its heading in "Milestones", not deleted;
- an "Open decision" that gets settled moves to "Decisions" with its reason;
- a hard-to-reverse architecture decision also gets `docs/adr/NNNN-title.md` (numbered, never
  edited afterwards; a changed decision gets a new ADR that supersedes the old one).

## Not a port

rlottie is a reference for behaviour, edge cases and speed, not code to translate.
- Samsung rlottie (https://github.com/Samsung/rlottie) is MIT. If an algorithm is adapted closely
  from it, credit it in the source file and in `THIRD_PARTY.md`.
- Telegram's rlottie (https://github.com/TelegramMessenger/rlottie) is **LGPL-2.1: never copy its
  code**. Only use its commit history as a list of malformed inputs to test against.
- tlottie (https://github.com/dkaraush/tlottie) is MIT, an existing Rust renderer for the
  shape-only subset, and the speed bar (planning.md §2). Same rule as Samsung rlottie: read it,
  and credit any idea adapted closely from it.
- For reading, clone references into `reference/` (gitignored):
  `git clone https://github.com/Samsung/rlottie reference/rlottie`.
- When behaviour is unclear, the order of authority is: the Lottie spec
  (https://lottie.github.io/lottie-spec/), then lottie-web, then rlottie/Skottie.

## Layout (see planning.md §3.2)

Exists now:
```
crates/lottier-format   data model (src/model/), JSON parser (src/parse/: a hand-written pull
                        reader in reader.rs, one `Read` impl per object, a Ctx with arenas, limit
                        counters and the JSON path), validation (src/validate.rs), FeatureReport,
                        LoadOptions limits, Error; containers (src/container/: detection, gzip for
                        .tgs over miniz_oxide, zip + DotLottie with its manifest (parse/manifest.rs),
                        CRC-32; D38, D42, D43). tests/: variants, limits, malformed (rlottie
                        crash fixes), dos (tlottie cases), reader, containers, dotlottie; every one checks error offsets
                        (tests/common, feature `test-support`); benches/parse.rs
crates/lottier-cli      `lottier info <file> [--json]` (lottier-format), `lottier diff` (src/diff.rs: FLIP between
                        two PNGs or two animations; library target lottier_cli with src/flip.rs, M7.6)
                        and `lottier render` (src/render.rs:
                        facade + png, D21; frame ranges to PNG sequences, APNG, GIF, WebP in
                        src/encode.rs, D40, D47; tests/render.rs decodes each back and compares
                        with the facade) (binary name `lottier`; std)
crates/lottier-geom     f32 geometry (M2 done, D14): Point, Affine, Rect, Path (+ Lottie bezier input),
                        CubicBez, flattening (src/flatten.rs), PathMeasure + TrimRange
                        (src/measure.rs, src/trim.rs; lottie-web's trim rules), rect/ellipse/
                        polystar builders (src/shapes.rs; lottie-web's point placement),
                        Stroker (src/stroke.rs: flatten, then offset polylines), dashing
                        (src/dash.rs: PathMeasure::dash, Canvas/SVG rules), CornerRounder
                        (src/round.rs: round corners, the spec's corner rule, D34);
                        float functions via src/math.rs (std, or libm without std);
                        tests/tiny_skia.rs compares stroke output with tiny-skia (M2 exit)
crates/lottier-raster   rasterizer (M3 done; R1-R7 in planning.md): coverage rasterizer (src/rasterizer.rs:
                        signed area and cover per cell, bands of 16 rows, clipping in f64) into
                        sparse Spans (src/spans.rs); Surface (src/surface.rs: caller's RGBA8/BGRA8
                        premul buffer), Color/Paint (src/paint.rs), gradients with a 256-entry
                        ColorTable (src/gradient.rs; D18: lottie-web's SVG rules), image paint
                        (src/image.rs: bilinear, edges clamped; D44), source-over
                        loops rounded once (src/composite.rs), Spans::combine mask operations
                        (src/mask.rs; D19), Canvas with offscreen layers, blend modes and
                        track mattes (src/canvas.rs; D20); math.rs shim (std or libm); unsafe only in
                        src/simd.rs (SSE2/AVX2/NEON blends, each tested equal to its scalar version;
                        check NEON with `cargo clippy --target aarch64-unknown-linux-gnu`). tests/common: the exact f64 coverage reference (D17) every
                        pixel test compares with; tests/exit.rs: M3's exit over every primitive; benches/raster.rs (divan, coverage, paint, mask and layer rate)
crates/lottier          public facade: Composition, Player (render returns a dirty PixelRect, D50),
                        Error; re-exports lottier_format as `lottier::format` (the 0.1.0 API, M8.2);
                        images.rs decodes image assets at load (PNG, JPEG, WebP; mipmaps; D39, D45);
                        backend.rs draws a DisplayList with lottier-raster (D25; layer masks combined
                        with Spans::combine when a layer pops, D31);
                        backend/cache.rs keeps each fill's, stroke's, clip's and layer mask's
                        coverage for the next frame, reused when exactly equal (planning-render.md
                        RD7, RD8). Scene evaluation in
                        src/scene/ (M4 steps S1-S6, M5 steps in planning.md): program.rs (load-time
                        compile: one CompProgram per composition, root then each precomp asset
                        once; layers in draw order, parents resolved; per frame, LayerInstances
                        with matrix and opacity appended to stacks), mod.rs build() draws
                        compositions recursively (inner_time, clips: D30), transform.rs (lottie-web's ks/tr
                        matrix, D23; auto-orient), viewport.rs (xMidYMid meet fit + clip),
                        value.rs (keyframe interpolation, D29: easing, spatial curves, paths and
                        gradient stops mixed straight into their buffers; tests in value/tests.rs),
                        shapes.rs (shape tree -> commands, paint
                        scope and group opacity as lottie-web's SVG renderer, D24; masked_scope;
                        each layer's shapes built once into a pool, modifiers applied there:
                        trim paths D33, repeaters (copies of the first copy's entries) and
                        round corners D34),
                        masks.rs (layer masks -> the list's masks, D31), display.rs
                        (backend-neutral DisplayList: Fill/Stroke/PushLayer (with an optional
                        LayerMask)/PopLayer/PushClip/PopClip/PushMatte/PopMatte, reused path
                        buffers); mod.rs draw_node puts a matted layer in its group and draws
                        its source as the matte (D32); tests.rs, precomp_tests.rs,
                        mask_tests.rs, matte_tests.rs, trim_tests.rs, repeater_tests.rs. tests/render.rs (vs the
                        exact reference, sharing lottier-raster/tests/common), tests/alloc.rs
                        (counting allocator: a second render, and a second pass of an animation,
                        allocate nothing), tests/dirty.rs (nothing changes outside the dirty
                        rectangle, over every fixture), benches/render.rs (per fixture; keyframe lookup cost);
                        examples/render_loop.rs (files or a render-list.txt in a loop: profiling
                        with `--sample`, allocation counts with `--allocs`; planning-render.md §3);
                        src/math.rs (float functions: std or libm, D28)
xtask/                  `cargo xtask corpus [--check] [--offline]`; wasm (src/wasm.rs: npm package,
                        Node check, demo server); mobile (src/mobile.rs: Android jniLibs and the
                        iOS XCFramework with the `mobile` profile, PNG only, sizes.txt); size-compare
                        (src/size_compare.rs: library size vs tlottie and rlottie on Android and iOS,
                        report and card in out/size-compare/; programs in tools/size-compare/); bench-compare (parse speed
                        and memory, or render speed with --render; --ab-profile <p>: release
                        vs a workspace profile; src/bench.rs) with a live dashboard (src/live.rs), statistics
                        (src/stats.rs) and an SVG summary card (src/svg.rs); golden (src/golden.rs:
                        manifest tests/golden/manifest.toml, refs tests/golden/refs/, HTML report in
                        out/golden/; --corpus in src/golden_corpus.rs: D27's exit over the corpus,
                        exceptions in tests/golden/corpus.toml, refs in corpus/cache/golden/) with our own FLIP (lottier-cli's src/flip.rs since M7.6, checked
                        against NVIDIA's values on crates/lottier-cli/tests/flip/)
tools/golden/           Node + Playwright + lottie-web 5.13.0 (render.mjs) for `golden --update` only
                        (containers are unpacked for it into out/golden/unpacked/, M7.7);
                        records lottie-web's errors, including those it catches itself while rendering (D35)
tools/parse-compare/    timing programs for bench-compare (Lottier, rlottie, tlottie) and the heap
                        allocation counter (alloc-count.c, macOS), built by the xtask outside the
                        workspace into target/bench-compare/
tools/size-compare/     one small C program per engine (load, render a frame, free) and empty.c,
                        linked for iOS by `cargo xtask size-compare`
tools/render-compare/   render timing programs for bench-compare --render (Lottier, rlottie built
                        with LOTTIE_THREAD=OFF, tlottie): first and steady frame per file, and
                        an alpha sum for the report's drawing check
tests/fixtures/         hand-written one-feature Lottie files (our own; no licence questions); scene-*.json
                        are the golden-image fixtures, written by tests/golden/make_fixtures.py
tests/golden/           manifest.toml (cases, thresholds), refs/ (lottie-web PNGs, committed) and
                        corpus.toml (per-file corpus exceptions, each with a reason)
corpus/manifest.toml    public animations pinned by commit + SHA-256 (dotLottie archives too, one
                        golden entry per animation, `path#id`); corpus/files/ committed (spec
                        samples), everything else downloaded into corpus/cache/ (gitignored)
fuzz/                   cargo-fuzz targets parse (raw bytes, or a generated Lottie document when the
                        first byte is >= 0x80: src/lottie_gen.rs), parse_json, container (.tgs and
                        .lottie around generated documents, sometimes damaged: src/container_gen.rs), and render (parse,
                        then five frames at 40x32: valid premultiplied pixels, a frame rendered again
                        gives the same bytes; src/lib.rs render_and_check), and images (external
                        images: the callback serves the input's second part) (own workspace, nightly);
                        seeds in fuzz/seeds; CI runs each for 60 s
crates/lottier-capi     C API (M8.3; D51-D53, ADR 0011): library `lottier` (liblottier.{so,dylib,a},
                        lottier.dll), header include/lottier.h made by the cbindgen CLI from
                        cbindgen.toml and committed (CI checks it); src/lib.rs safe types and
                        helpers, src/ffi.rs every exported function (the only `unsafe`); build.rs
                        sets the install name / soname; src/capi_tests.rs calls every function,
                        NULL and bad arguments included, comparing pixels with the facade (run
                        under Miri too). Features images (png, jpeg, webp). cdylib + staticlib only: an rlib would collide with the
                        facade's liblottier.rlib, so tests are unit tests. Not on crates.io
crates/lottier-wasm     wasm-bindgen bindings (M8.4, D54): src/lib.rs (LoadOptions, externalImages,
                        ImageSet, Composition, DotLottie, Player rendering into its own buffer,
                        straight or premultiplied), js/lottier.js + lottier.d.ts (the ESM wrapper:
                        loadAnimation fetches external images first), tests/node.mjs (run by
                        `cargo xtask wasm --test`: Node pixels = native pixels). npm `lottier`,
                        not on crates.io
examples/web/           demo page (index.html, demo.js); `cargo xtask wasm --serve`
examples/c/             render.c: one frame to PPM through the C API, with an image callback;
                        README.md has the build lines CI uses (Linux, ASan, MSVC)
docs/guide.md           the user guide (Rust, CLI, C, JavaScript); its Rust examples run as doc tests
                        of `lottier` (lib.rs GuideExamples)
docs/release.md         the release checklist (D55); .github/workflows/release.yml builds the C libraries and
                        the npm tarball into a draft GitHub release on a v* tag
docs/benchmarks.md      parse speed and memory comparison with rlottie and tlottie (method, machine, numbers)
docs/adr/               architecture decision records
```

Each published crate has its own README.md (shown on crates.io) and a copy of LICENSE: a package
holds only its crate's directory.

Planned:
```
crates/lottier-scene    load-time compile + per-frame evaluation -> backend-neutral display list
```

## Commands

```bash
cargo build --workspace
cargo test --workspace
cargo test -p lottier-geom stroke          # one crate, tests matching a name
cargo test -p lottier-raster --no-default-features   # every no_std crate: test without std too
cargo bench -p lottier-raster --bench raster        # fill rates, 64-1024 px (docs/benchmarks.md)
cargo bench -p lottier --bench render               # render time per fixture at 512 px
cargo +nightly miri test -p lottier-raster --lib -- --skip blend_equals_rounded --skip layer_blends_equal \
  --skip luma_matches --skip modes_match_rounded --skip div255_is_exact   # ~15 min; after simd.rs changes
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
cargo deny check                           # licences, advisories, sources (deny.toml)
cargo +1.88 check -p lottier-geom -p lottier-format -p lottier-raster -p lottier -p lottier-cli
                                           # MSRV (D55); without -D warnings (1.88 lint noise)
cargo package -p lottier-geom -p lottier-format -p lottier-raster -p lottier   # as CI's package job
cbindgen --config crates/lottier-capi/cbindgen.toml --crate lottier-capi \
  --output crates/lottier-capi/include/lottier.h   # after a C API change (cbindgen 0.29.4, D52)
MIRIFLAGS=-Zmiri-disable-isolation cargo +nightly miri test -p lottier-capi   # ~7 min
cargo build -p lottier-capi --release      # then examples/c/README.md builds the C example
cargo xtask mobile [--android] [--ios]     # Android .so (ANDROID_NDK_HOME) + iOS XCFramework,
                                           # mobile profile, PNG only, into out/mobile/
cargo xtask size-compare                   # library size vs tlottie, rlottie (Android, iOS);
                                           # report and card in out/size-compare/
cargo xtask bench-compare [--render] --ab-profile mobile   # a profile change must keep parse
                                           # AND render speed: run both
cargo xtask wasm [--test] [--no-images]    # npm package into out/wasm/npm/; --test: Node vs native
                                           # (needs wasm-bindgen-cli at Cargo.lock's version, Node)
cargo xtask wasm --serve [port]            # demo page at http://127.0.0.1:8080/
cargo build --target wasm32-unknown-unknown --no-default-features \
  -p lottier-geom -p lottier-format -p lottier-raster -p lottier   # proves the no_std build
cd fuzz && cargo +nightly fuzz run parse corpus/parse ../tests/fixtures seeds   # or parse_json, container, render
cargo xtask corpus                         # download + verify the corpus into corpus/cache/
cargo xtask corpus --check                 # ...then parse every file: loads / rejections
cargo bench -p lottier-format --bench parse  # divan parse speed (corpus needs the cache)
cargo run -p lottier-cli -- info anim.json [--json]
cargo run -p lottier-cli -- render anim.json -o out.png [--frame N] [--size WxH] [--background '#ffffff']
cargo run -p lottier-cli -- render anim.json -o out.webp [--frames A..B[:STEP]]   # or .apng, .gif, out-%04d.png
cargo run -p lottier-cli -- diff a.json b.json [--frames A..B] [--out heat-%04d.png] [--threshold 0.025]
cargo xtask bench-compare                  # parse speed and memory vs rlottie and tlottie (~5 min);
                                           # report.md + summary.svg in out/bench-compare/<time>/
cargo xtask bench-compare --ab main        # working tree vs a commit: keep a change only if it measures
cargo xtask bench-compare --render [--ab main]  # render speed (planning-render.md §3): first and
                                           # steady frame per file at 512 px, the §1 criteria
cargo xtask bench-watch                    # follow a running bench-compare live, in another terminal
cargo xtask golden [names…]                # Lottier vs lottie-web references (FLIP); report in out/golden/
cargo xtask golden --update [names…]       # re-render references (Node: tools/golden/README.md)
cargo xtask golden --corpus [filters…]     # the corpus at three frames per file (D27); ~4 min;
                                           # report in out/golden/corpus-<time>/; fails below 90%
cargo xtask golden --corpus --update       # render missing corpus references into corpus/cache/golden/
```

When running bench-compare in the background, tell the user to run `cargo xtask bench-watch` in a
terminal of their own to follow it; read `out/bench-compare/live.txt` for progress yourself.
Both modes need `reference/rlottie` and `reference/tlottie`
(it builds them; `--engines lottier,tlottie` skips one) and the corpus cache.
```

Run only the tests related to what changed, not the whole workspace, unless the change is
cross-cutting.

## Rules

- **No panics on file data.** No `unwrap`/`expect`/unchecked indexing on anything derived from
  input; return `lottier::Error`. Every fuzz crash becomes a regression test.
- **Limits**: anything that can grow with input (layers, keyframes, points, precomp depth, repeater
  copies, dash segments, surface size, decompressed size) is bounded by `LoadOptions`.
- **`unsafe` only in `lottier-raster`'s `simd` module and `lottier-capi`'s `ffi` module** (D51,
  ADR 0011), each block with a `// SAFETY:` comment; each SIMD function tested for equality
  against its scalar version, each FFI function by `lottier-capi`'s tests under Miri. The rest of
  those two crates is `#![deny(unsafe_code)]`; all other crates use `#![forbid(unsafe_code)]`.
- **The model is immutable and index-based** (`LayerId(u32)` etc. into `Vec`s); no `Rc`/`Arc`
  inside it. Per-playback state (caches, keyframe cursors, dynamic property overrides, scratch
  buffers) lives in `Player`, never in `Composition`.
- **No global state and no threads unless the caller asks** (the `parallel` feature).
- **No heap allocation per frame in steady state**; a counting-allocator test enforces this.
- `f32` for geometry and pixels; `f64` only where error accumulates (long path-length sums).
- **Performance changes need a benchmark** (`divan`) showing the gain; otherwise keep the simpler code.
- Before adding a dependency, state which crate and why (and check planning.md §8 "Open decisions").
  Keep `lottier-geom`, `lottier-format`, `lottier-scene`, `lottier-raster` `no_std + alloc` compatible.
- Public API changes go in `CHANGELOG.md`.
