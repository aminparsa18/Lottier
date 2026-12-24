# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

Lottier is a Lottie animation renderer written from scratch in Rust: parse `.json` / `.tgs` /
`.lottie` files and render any frame into a caller-provided pixel buffer. It aims to be faster than
rlottie, safe on untrusted input, and free of global state.

**[planning.md](planning.md) is the source of truth** for goals, architecture, feature scope,
decisions and milestones. Read the relevant section before starting work, and keep it current in
the same change:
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

Exists now (M0 skeleton, all empty):
```
crates/lottier-geom     f32 geometry: paths, transforms, beziers, flattening, stroking, dashing, trim
crates/lottier-format   data model + parser, FeatureReport, LoadOptions limits, .tgs/.lottie containers
crates/lottier-raster   coverage rasterizer, span masks, compositing, gradients; unsafe only in src/simd.rs
crates/lottier          public facade: Composition, Player, Surface, Error;
                        scene evaluation lives in src/scene.rs until it is split into lottier-scene
xtask/                  corpus, golden images, benchmarks (`cargo xtask`, alias in .cargo/config.toml)
```

Planned:
```
crates/lottier-scene    load-time compile + per-frame evaluation -> backend-neutral display list
crates/lottier-capi     C API (cbindgen)            crates/lottier-cli   `lottier` command line tool
crates/lottier-wasm     wasm-bindgen bindings
tests/fixtures/         small hand-written one-feature Lottie files (our own; no licence questions)
corpus/manifest.toml    public animations with source URL + licence; downloaded, committed only if licence allows
fuzz/                   cargo-fuzz targets
docs/                   guide, adr/, benchmarks.md
```

## Commands

```bash
cargo build --workspace
cargo test --workspace
cargo test -p lottier-geom stroke          # one crate, tests matching a name
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
cargo deny check                           # licences, advisories, sources (deny.toml)
cargo build --target wasm32-unknown-unknown --no-default-features \
  -p lottier-geom -p lottier-format -p lottier-raster -p lottier   # proves the no_std build
cargo +nightly fuzz run parse              # fuzz targets live in fuzz/ (from M1)
# xtask subcommands are stubs until their milestone (corpus M1, golden M4, bench-compare M6)
cargo xtask corpus                         # download the test corpus
cargo xtask golden [--update]              # compare against reference renders; HTML report in out/
cargo xtask bench-compare                  # speed table vs rlottie and tlottie
cargo run -p lottier-cli -- render anim.json --frame 30 -o out.png
```

Run only the tests related to what changed, not the whole workspace, unless the change is
cross-cutting.

## Rules

- **No panics on file data.** No `unwrap`/`expect`/unchecked indexing on anything derived from
  input; return `lottier::Error`. Every fuzz crash becomes a regression test.
- **Limits**: anything that can grow with input (layers, keyframes, points, precomp depth, repeater
  copies, dash segments, surface size, decompressed size) is bounded by `LoadOptions`.
- **`unsafe` only in `lottier-raster`'s `simd` module**, each block with a `// SAFETY:` comment, and
  each SIMD function tested for equality against its scalar version. All other crates use
  `#![forbid(unsafe_code)]`.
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
