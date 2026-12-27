# Render speed: timing programs

Used by `cargo xtask bench-compare --render` (see `xtask/src/bench.rs`), which builds them outside
the workspace into `target/bench-compare/` and runs them. Don't build them by hand. The parse
timers, the shared build steps and the allocation counter are in `tools/parse-compare/`.

| File | Times | Built from |
|---|---|---|
| `lottier-render.rs` | `lottier::Player::render` | the working tree, or a git worktree of an older commit (`--ab`) |
| `tlottie-render.rs` | `tlottie::CPURenderer::render` (default options) | `reference/tlottie` (features `std`, `cpu`) |
| `rlottie-render.cpp` | `rlottie::Animation::renderSync` | `reference/rlottie`, a second CMake build with `LOTTIE_THREAD=OFF` in `build-release-st/` |
| `timing.rs` | the method, shared by the two Rust programs | |

**Input.** The xtask keeps the corpus files Lottier fully renders (D27's counted scope: it loads,
uses no feature v1 leaves out and no image; D27's exclusions are about matching lottie-web, so
they stay) and writes `render-list.txt`, one file per line:
`path \t width \t height \t frames`. The size keeps the composition's aspect ratio with the longer
side 512 px, so no engine draws margins (tlottie stretches to the buffer, the others fit). The
frames are D27's three (the in-point, the middle, 3/4 of the way, rounded down), counted from
the in-point, which is how rlottie and tlottie take them.

**Method** (planning-render.md §3). All files in memory first, parsed once per file outside any
timing. Per file, two numbers, each the fastest of runs repeated until 30 ms and at least 5 runs:
- **first frame**: a new player (rlottie: an `Animation` built from its model cache; tlottie: a
  `CPURenderer`) renders the first frame; the player is dropped outside the timed region;
- **steady frame**: one player that has rendered every frame renders them again in turn; the
  run's time divided by the number of frames.

The pixel buffer belongs to the caller and is sized before timing. All three clear it themselves.
rlottie's first frame includes copying the file's bytes, which `loadFromData` takes by value even
when the model is cached.

**Output**, one line per file, flushed as it goes:
`path \t bytes \t ok \t steady_best_ns \t runs \t steady_median_ns \t first_best_ns \t first_median_ns \t alpha`.
`ok` is 0 when the file does not load or a frame fails. `alpha` is the sum of the first frame's
alpha channel; the report's drawing check flags files where an engine's sum is more than 10%
away from Lottier's (a feature it skips, or a different reading of the file). rlottie-render.cpp
repeats the method by hand, so change it together with `timing.rs`.

**Hangs.** rlottie loops for ever in its rasterizer on some files (`repro_infinite_loop.json`).
When a timer prints nothing for 60 s, the xtask kills it, records the file as failed for that
engine (listed in the report), and restarts it after that file.

`lottier-render.rs` only uses API stable since M4 (`Composition::from_slice`, `Player::new`,
`Player::render`, `Surface::new`), so A/B runs can build it against older commits.
