# Lottier: render optimization plan ✅ Done (2026-12-31)

This file is the source of truth for making rendering (`lottier`'s scene and backend,
`lottier-raster`, `lottier-geom`) as fast as we can, the performance half of M6.
[planning.md](planning.md) stays the source of truth for everything else; the parser has its
own finished plan, [planning-parser.md](planning-parser.md), which this one is modelled on.

Written at the end of M5 (2026-12-27); M6 started the same day with A1. **Finished
2026-12-31**: every RD9 bar holds after D1j (§2), D1 closed by the stop rule (RD12), the
results in docs/benchmarks.md (E1). D2 and D3 moved to planning.md M9.

Keep this file current in the same change as the work: mark a finished task "✅ Done" with its
result (don't delete it), move a settled open decision to "Decisions" with its reason, and add
every attempted change to the results log, kept or not.

---

## 1. Goal and exit criteria (settled 2026-12-28, RD9)

"Fast" is measured per frame on the corpus files that Lottier, Samsung rlottie and tlottie all
render, with the method in §3, at 512 px (and checked at 64, 256 and 1024 px, planning.md §5).
Two numbers per file: the **first frame** (cold player: buffers growing) and the **steady
frame** (a player that has rendered the animation once, playing it again). The plan is done when
all of these hold:

1. **Faster than both references per file:** median Lottier/rlottie ≤ 1.0 and median
   Lottier/tlottie ≤ 1.0 on steady frames, and a lower total than both. tlottie renders only
   shapes (planning.md §2), so its comparison uses the files it renders fully.
2. **No weak spot:** by feature bucket (plain shapes, gradients, masks, mattes, trims,
   repeaters, precompositions) the median against rlottie is ≤ 1.0, and no file is slower than
   1.5x the faster reference. An exception needs its numbers and reason in docs/benchmarks.md.
3. **Nothing lost:** golden fixtures and the corpus (D27) pass as before or better; every test
   passes; `tests/alloc.rs` still finds no allocation in steady state; no `unsafe` outside
   `lottier-raster`'s `simd` module; `no_std + alloc`; the `render` fuzz target clean.
4. **Stop rule:** the last profile shows no remaining cost above 5% of frame time that a change
   could plausibly cut, or the last three attempted changes each gained less than 2%.

Settled by the owner (RD9): the plan closes on the **rlottie** bars of 1 and 2 (median and
total, by bucket) with 3 and 4; tlottie's numbers are reported in docs/benchmarks.md, with no
bar (it draws a shape-only subset and copies a kept frame for static compositions). The steady
frame is D27's three frames (RD10); files the drawing check flags stay in, named (RD11).

When they hold: mark this plan done in planning.md (M6), update docs/benchmarks.md. **Done
2026-12-31** (E1, E2).

---

## 2. Where we are (2026-12-27)

Intel Core i5-1038NG7 (8 threads), macOS. Only Lottier's own fixtures are timed so far:
`cargo bench -p lottier --bench render` (divan, one frame at 512 px, fastest of 100):

| fixture | fastest |
|---|---:|
| shape-nested-groups | 30.6 µs |
| shape-ellipse | 32.3 µs |
| shape-polystar | 38.7 µs |
| layer-solid | 39.8 µs |
| shape-stroke-dashes | 49.1 µs |
| gradient-stroke-radial | 77.8 µs |
| gradient-fill-linear | 85.4 µs |
| keyframes (2 / 1000 per track) | 35.2 / 41.0 µs |

**Corpus, first run of `bench-compare --render`** (A1, 2026-12-27, main at 89e93da, 3 rounds,
load average 3-5 so noisy; out/bench-compare/20261227-123528). 286 files in scope, 271 render
with all three (rlottie rejects 11, one by hanging; tlottie 8). Steady frame:

| | total | median file | first frame total | first frame median |
|---|---:|---:|---:|---:|
| Lottier | 288.4 ms | 0.68 ms | 234.8 ms | 0.51 ms |
| rlottie | 126.4 ms | 0.14 ms | 109.9 ms | 0.16 ms |
| tlottie | 37.7 ms | 0.05 ms | 109.9 ms | 0.20 ms |

- Per file, steady: Lottier/rlottie median **3.53** (95% 2.93-4.12), slower on 237 of 271;
  Lottier/tlottie median **7.08** (5.88-8.29), slower on 269. First frame: 1.75 and 1.40.
- By feature vs rlottie: plain shapes 4.34 (100 files), gradients 2.92 (35), masks 3.80 (40),
  mattes 2.22 (31), trims 3.84 (62), repeaters 6.41 (8), precomps 3.25 (66).
- Worst files are static or nearly static (`Nonanimating/Zoom` 59x tlottie, `DisableNodesTest`
  36x rlottie, the `TypeFace/*` letters): rlottie skips work for a frame whose values did not
  change and tlottie keeps a bitmap of a static composition, while Lottier redraws everything.
  That points at Phase B (static work) before C (O3).
- Drawing check (RD4): rlottie draws more than 10% differently on 14 files, tlottie on 6; the
  times on those are not like for like.
- Every §1 criterion fails; this is the baseline.

**After B2, C4 and D1a** (2026-12-27 evening, main at 3ff7575, 3 rounds, load 2.2-2.8;
out/bench-compare/20261227-174157), the same 271 files:

| | steady total | steady median file | first frame total | first frame median |
|---|---:|---:|---:|---:|
| Lottier | 128.4 ms | 0.15 ms | 150.5 ms | 0.20 ms |
| rlottie | 124.2 ms | 0.14 ms | 106.5 ms | 0.16 ms |
| tlottie | 37.4 ms | 0.05 ms | 108.2 ms | 0.18 ms |

- Per file, steady: Lottier/rlottie median **1.104** (1.012-1.195; from 3.53), total 1.034
  (0.660-1.408: even); Lottier/tlottie median **2.363** (2.070-2.656; from 7.08), total 3.43.
  First frame: 1.20 against rlottie, 1.07 against tlottie.
- By feature, against rlottie / tlottie: plain shapes 1.02 / 1.97, **gradients 1.63 / 6.34**,
  masks 1.22 / 1.77, mattes 0.68 / 2.11 (faster than rlottie), trims 1.27 / 2.64, repeaters
  1.10 / 2.11, precomps 1.21 / 2.67.
- Worst files against the faster reference are gradient files: `issue_1887` 61x,
  `skottie-gradient-opacity` 47x, `gradient.json` 31x. Gradient painting is the next cost.
- Every §1 criterion still fails, the rlottie ones narrowly.

**After D1a-D1d** (2026-12-28, main at aae954d, run by the owner offline with
`CARGO_NET_OFFLINE=true caffeinate -i cargo xtask bench-compare --render --no-live`, 3 rounds,
load 4.5 / 2.1 / 4.3; out/bench-compare/20261228-182702), the same 271 files:

| | steady total | steady median file | first frame total | first frame median |
|---|---:|---:|---:|---:|
| Lottier | 104.6 ms | 0.13 ms | 129.2 ms | 0.18 ms |
| rlottie | 121.0 ms | 0.13 ms | 104.6 ms | 0.15 ms |
| tlottie | 35.3 ms | 0.05 ms | 94.0 ms | 0.16 ms |

- Per file, steady: Lottier/rlottie median **1.036** (0.837-1.235, within noise), total
  **0.865** (0.472-1.257): Lottier's total is below rlottie's for the first time;
  Lottier/tlottie median **2.162** (1.651-2.672), total 2.96. First frame: 1.18 against
  rlottie, 1.14 against tlottie.
- By feature, against rlottie / tlottie: plain shapes 1.02 / 1.88, **gradients 1.49 / 5.47**,
  masks 1.09 / 1.72, mattes 0.67 / 2.02, trims 1.07 / 2.34, repeaters 1.07 / 1.79, precomps
  1.02 / 2.35.
- Worst against the faster reference, still gradient files: `gradient.json` 33.5x,
  `issue_1887` 27.2x, `1667-firework` 25.3x, `issue_1407` 24.0x.
- **Noisy run**: 252 of Lottier's 286 files flagged noisy (rlottie 236, tlottie 160), and the
  rounds' medians against rlottie fell 1.106, 1.018, 0.954. Likely CPU frequency (heat or
  battery); the totals hold up better than the per-file medians. Re-run plugged in, after the
  machine has idled a few minutes, before reading the rlottie criteria off it.
- §1: every criterion still fails; the rlottie ones are within noise of passing; 188 files are
  over 1.5x the faster reference.

**After D1e-D1g** (2026-12-28 night, main at eafc0c3, run by the owner plugged in,
`CARGO_NET_OFFLINE=true caffeinate -i cargo xtask bench-compare --render --no-live`, 3 rounds,
load 2.8 / 2.2 / 2.0; out/bench-compare/20261228-232427), the same 271 files:

| | steady total | steady median file | first frame total | first frame median |
|---|---:|---:|---:|---:|
| Lottier | 84.2 ms | 0.12 ms | 97.6 ms | 0.13 ms |
| rlottie | 121.1 ms | 0.13 ms | 104.4 ms | 0.15 ms |
| tlottie | 35.6 ms | 0.05 ms | 94.0 ms | 0.16 ms |

- Per file, steady: Lottier/rlottie median **0.941** (0.866-1.015; rounds 0.970, 0.952,
  0.925), total **0.695** (0.466-0.924), slower on 124 of 271; Lottier/tlottie median 1.877
  (1.641-2.114), total 2.36. First frame: 0.962 against rlottie, 0.948 against tlottie.
- By feature, against rlottie / tlottie: plain shapes 0.990 / 1.58, **gradients 1.309** /
  4.09, masks 0.931 / 1.23, mattes 0.617 / 1.81, trims 0.984 / 2.03, repeaters 0.920 / 1.46,
  precomps 0.884 / 2.06.
- §1 against rlottie (RD9): median 0.941 and total 0.695 pass (the median's interval reaches
  1.015); every bucket passes but **gradients** (22 of 35 files slower, most 1.5-1.8x:
  `issue_2205` 1.82, `gradient_pill` 1.82, `issue_2055` 1.66, `issue_1887` 1.63,
  `issue_1732` 1.49; `skottie-gradient-opacity` 14.3x, 703 against 49 µs).
- Drawing check: rlottie 14 files, tlottie 6, as before (`pr_2478`, `skottie_sample_search`,
  `skottie_fill_rule`: rlottie draws nothing, so their high ratios are not like for like).
- Fewer noisy files than the battery run: 136 of Lottier's 286 (from 252).

**After D1h and D1i** (2026-12-31, main at 36a4c33, run by the owner,
`CARGO_NET_OFFLINE=true caffeinate -i cargo xtask bench-compare --render --no-live`, 3 rounds,
load **13.2** / 4.7 / 4.1; out/bench-compare/20261231-145408), the same 271 files:

| | steady total | steady median file | first frame total | first frame median |
|---|---:|---:|---:|---:|
| Lottier | 90.0 ms | 0.13 ms | 105.1 ms | 0.14 ms |
| rlottie | 125.2 ms | 0.14 ms | 108.2 ms | 0.15 ms |
| tlottie | 37.5 ms | 0.05 ms | 99.5 ms | 0.17 ms |

- **Busy run**: something else ran during round 1; 176 of Lottier's 286 files flagged noisy
  (136 in the last clean run), and both engines are slower than in that run (Lottier 84.2 →
  90.0 ms, rlottie 121.1 → 125.2 ms) although D1h and D1i only made Lottier faster.
- Per file, steady: Lottier/rlottie median **0.969** (0.899-1.040; rounds 0.943, 0.982,
  0.953), total **0.718** (0.469-0.968), slower on 125 of 271; Lottier/tlottie median 1.978,
  total 2.40. First frame: 1.011 against rlottie, 0.961 against tlottie.
- By feature against rlottie (best of 3; each round alone in brackets): plain shapes 0.970
  (0.989, 0.995, 0.951), **gradients 1.084** (1.099, 1.080, 0.977), masks 1.003 (0.948,
  1.096), mattes 0.665, trims 1.036 (1.000, 0.971, 1.027), repeaters 0.949 (0.899-1.118),
  precomps 0.958. Masks and trims swing across 1.0 between rounds and were 0.931 and 0.984 in
  the last clean run (nothing since made them slower): noise. Gradients are over 1.0 in two
  rounds of three, and the same files are slower in every round: real.
- Gradient files slower than rlottie in every round: `issue_1732` 1.56 (11.8 / 7.6 ms, the
  largest in time), `issue_2055` 1.66 (3.1 / 1.9 ms), `waves_` 1.50 (2.4 / 1.6 ms),
  `skottie-gradient-radial-highlight` 1.53, `issue_1717` 1.95, `birth_stone_logo` 1.60,
  `success` 2.85 (51 / 18 µs), `issue_1887` 1.29, `repro_sbof` 1.25, `issue_2205` 1.23;
  `skottie-gradient-opacity` 11.3 is not like for like (D1h).
- §1 against rlottie (RD9): median and total pass; buckets fail on **gradients** (22 of 35
  files slower). A quieter run is needed before reading masks and trims off it.

**After D1j** (2026-12-31, main at 60b431e, run by the owner,
`CARGO_NET_OFFLINE=true caffeinate -i cargo xtask bench-compare --render --no-live`, 3 rounds,
load 2.1 / 1.7 / 2.2; out/bench-compare/20261231-153118), the same 271 files:

| | steady total | steady median file | first frame total | first frame median |
|---|---:|---:|---:|---:|
| Lottier | 68.8 ms | 0.11 ms | 82.3 ms | 0.13 ms |
| rlottie | 119.8 ms | 0.13 ms | 104.5 ms | 0.15 ms |
| tlottie | 35.2 ms | 0.05 ms | 93.5 ms | 0.16 ms |

- Per file, steady: Lottier/rlottie median **0.878** (0.790-0.965; rounds 0.897, 0.875,
  0.845: faster), total **0.574** (0.388-0.760), slower on 93 of 271; Lottier/tlottie median
  1.809 (1.598-2.020), total 1.96. First frame: 0.906 against rlottie.
- By feature against rlottie / tlottie: plain shapes 0.952 / 1.59, **gradients 0.660** / 2.73,
  masks 0.921 / 1.22, mattes 0.588 / 1.81, trims 0.952 / 2.01, repeaters 0.812 / 1.48,
  precomps 0.823 / 2.00. Every bucket is below 1.0 in each round alone too (highest: plain
  shapes 0.958, trims 0.963, masks 0.950).
- Highest against rlottie, all flagged by the drawing check or not like for like:
  `pr_2478` 14.1 and `skottie_sample_search` 6.2 (rlottie draws nothing),
  `skottie-gradient-opacity` 6.2 (rlottie draws none of its gradients, D1h); then
  `pr_1604_2` 8.1, `bacon` 5.6, `happy2016` 4.1.
- Drawing check: rlottie 14 files, tlottie 6, as before. Lottier noisy on 163 of 286 files.
- **§1 against rlottie (RD9): every bar holds**: median 0.878 and total 0.574, every
  feature bucket ≤ 1.0. With 3 (checked per change; Miri on D1i's and D1j's SIMD code still
  to run, on a faster machine) and 4 (D1 closed by the stop rule, RD12; B3, B4 not built),
  Phase E is what is left: docs/benchmarks.md and marking the plan done.

**Profile** (A2, the same list, `render_loop` for 20 s, out/profile/a2-*.txt). Over the whole
list, three files take a fifth of the time (`issue_1732` 32 ms a frame, `1667-firework` 23 ms,
`issue_1762` 20 ms). Without the ten heaviest (276 files), self time:

| function | share |
|---|---:|
| `Rasterizer::fill` (with what it inlines: cell accumulation, span output) | 66.9% |
| `composite::fill_table_row` (gradients) | 6.4% |
| `Spans::combine` (masks) | 5.4% |
| `composite::fill_solid_row` | 4.8% |
| `Surface::clear` | 4.2% |
| `Canvas::pop_matte` | 1.6% |
| `composite::blend_layer_run` | 1.5% |
| `rasterizer::push_clipped` | 1.2% |

Scene evaluation, shape building and stroking are each under 1%. So B1 (building static shapes
once) saves little by itself; what pays is not rasterizing static content again (B2), and then
`Rasterizer::fill` itself (D1).

**Allocations** (A2, `render_loop --allocs`): 286 files, 33,361 allocations (61.8 MB) for their
first frames. One file allocates in steady state: `IconTransitions.json`, once in the second
pass and never in the third, a buffer that reaches its size only when the frames come in a new
order (last frame, then the first again). `tests/alloc.rs` would catch it on a fixture that
does this; B1 was not built, so it stays open (not in the way of any criterion: steady state
on every other file allocates nothing). **Fixed 2026-12-28** (§6): the display list's free list of path
buffers, grown in `clear` when paths were given back after a frame's last `push_path`; no
corpus file allocates in steady state now.

What is known about the costs, collected during M5 (planning.md M5.3-M5.8):
- **Every masked or matted layer is an offscreen layer** (D31, D32): a layer buffer the size of
  its bounds, cleared, drawn into, then composited through the mask or matte coverage. Span
  operations without a layer (§3.5 "Span masks") would avoid that for a layer that draws one
  path, or whose drawings don't overlap.
- **Static shapes are rebuilt every frame.** `ShapeBuilder::modify` builds every visible shape
  of a layer into the pool each frame, keyframed or not, and the backend flattens and strokes
  every drawing again. planning.md §3.4 plans static flags at compile time and cached coverage
  for static subtrees.
- **Individual trims measure each shape twice** (once for the total length, once to cut) (D33).
- **Repeater copies are path copies** in the pool (D34): the first copy is built, then copied
  and transformed per copy, and each paint walks every copy's items. Copies of the same shapes
  could share one path with a transform each.
- **Strokes are outlined in path space** then filled (D25): every frame for every stroke, with
  round joins at the points flattening adds inside curves. The outline is bounded since M5.8
  (the stroker's tolerance floor), not cheap.
- **Gradients:** a 256-entry table per gradient slot, rebuilt only when its stops change (D25).
- **Culling** since M5.8: fills and strokes whose bounds miss the clip, or covering under
  1/1024 px², are skipped before outlining or flattening. Layers, mattes and masks are not culled
  as a whole yet.
- **Flattening** stays at 0.25 px (D25, D35): finer tolerances trade corpus files, so it is not
  a speed lever to spend.

---

## 3. How to measure (every change)

- **A change is kept only if it measures** (CLAUDE.md). Old and new builds alternately, at least
  2 rounds each, fastest time per case. On this machine `cargo bench -p lottier --bench render`
  is noisy in its medians; trust the fastest column, and use a case the change cannot touch
  (`layer-solid` today) to tell when the machine is busy. Compare against main in a git
  worktree, removed afterwards.
- **Pixels must not change** unless the change is meant to: golden fixtures with
  `cargo xtask golden`, the corpus with `cargo xtask golden --corpus` (compare the failing lists
  of the two `summary.txt` files), and the exact-coverage tests (D17). A change meant to be
  pixel-identical can be checked byte for byte: render every corpus file at its three frames
  before and after and compare the buffers.
- **Allocation:** `tests/alloc.rs` (a second render, and a second pass of an animation,
  allocate nothing). Extend it for every new cache.
- **Corpus timing:** `cargo xtask bench-compare --render` (A1; tools/render-compare/README.md):
  first and steady frame per file, three engines, the same statistics and report as parsing,
  `--ab <rev>` against an older commit. Its drawing check compares how much each engine draws
  (RD4).
- **Profiling and allocations** (A2): `crates/lottier/examples/render_loop.rs` renders files, or
  a bench-compare `render-list.txt` (exactly what the benchmark renders), in a loop. Build it
  without LTO so functions stay visible, into its own target folder:
  ```
  CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 \
  CARGO_PROFILE_RELEASE_DEBUG=line-tables-only \
    cargo build --release -p lottier --example render_loop --target-dir target/profile
  target/profile/release/examples/render_loop --seconds 20 --sample out/profile/x.txt <list>
  ```
  It prints each file's share of the time; `--sample` runs macOS `sample` over the loop (read
  the "Sort by top of stack" section through `c++filt`). `--allocs` counts each file's
  allocations: the first frame with a new player, and a second and third pass (steady state).
- **References:** Samsung rlottie and tlottie in `reference/` (CLAUDE.md), built by the xtask
  outside the workspace, never dependencies.

---

## 4. Tasks (proposed)

### Phase A: tooling
- **A1. ✅ Done** (2026-12-27). Rendering in `bench-compare`: render each common file at 512 px
  with all three engines (rlottie through its C++ API, tlottie through its Rust API, Lottier
  through `Player`), first frame and steady frames over a fixed set (D27's three frames), best
  of 3 rounds; the §2 numbers, buckets and §1 criteria in the report; `--ab` as for parsing.
  Result: `cargo xtask bench-compare --render [--ab <rev>]`, timers in `tools/render-compare/`.
  Settled on the way: RD1-RD5. Feature buckets come from Lottier's `FeatureReport` (a file is
  in each bucket whose features it uses; "plain shapes" when none). rlottie hangs on
  `repro_infinite_loop.json`, so a timer silent for 60 s is restarted after its file (RD5).
- **A2. ✅ Done** (2026-12-27). A corpus loop binary for profiling (one file or all, N frames),
  and allocation counts per frame for the first frame. Result: the `render_loop` example (§3).
  Findings (§2): rasterizing is two-thirds of a typical frame; one corpus file allocates once in
  its second pass.
- **A3. ✅ Done** (2026-12-28). Starting numbers in §2 and §6; §1 settled by the owner (RD9-RD11).

### Phase B: work not done twice
- **B1. Not built** (closed 2026-12-27, RD7). Static flags at compile time (§3.4): which layers,
  groups and shapes have no keyframes in range. Build their pool entries once per player, not
  per frame. The A2 profile caps the pool half at about 1.25% of a typical frame (scene
  evaluation 1.0%, path building 0.25%), under the 2% stop rule; and B2 turned out not to need
  the flags (RD7).
- **B2. ✅ Done** (2026-12-27). Cached coverage for static subtrees (§3.4): keep a static layer's spans until the
  output size changes; skip its scene work and rasterization entirely. Built as a cache of
  each drawing's coverage, checked by equality (RD7; `crates/lottier/src/backend/cache.rs`):
  scene work still runs (about 1%), rasterizing and stroking an unchanged drawing do not.
  **✅ Done** (2026-12-27): steady frame per-file median new/old **0.847** (95% 0.756-0.938,
  every round agrees), total 0.782; plain shapes 0.647, gradients 0.742, repeaters 0.841,
  trims 0.885, masks 0.892, mattes and precomps 0.918. First frame 1.019 (the path copy on a
  miss). Extended to masks and clips (RD8): masked files 0.737, precomps 0.869, total 0.749.
  Matte sources were drawings already.
- **B3. Not built** (closed 2026-12-30; §6). Repeater copies share their first copy's path
  with a transform per copy, instead of a transformed path copy each. In the repeater files
  path copying (`extend_transformed`) is 0.7% and all scene work 2.2%: at most about 1.5% to
  gain, under the stop rule. Their cost is rasterizing (line sorting 18.6%, `push_clipped`
  12.3%), mostly `repro_infinite_loop.json` (61% of their time; rlottie cannot render it).
- **B4. Not built** (closed 2026-12-30; §6). Individual trims: measure each shape once per
  frame (keep the lengths from the total pass for the cut). Measuring and trimming are 1.0%
  of the trim files' time, so measuring once saves at most about 0.5%.

### Phase C: fewer offscreen layers
- **C1. Tried, not kept** (2026-12-27; §6). A masked layer that draws one path, or drawings
  that do not overlap, composites through the mask coverage straight onto its parent (span
  masks, §3.5), without a layer. Built (the mask as a clip on each drawing, the layer's opacity
  on each drawing's; masks given stamps) and measured within noise; the owner dropped it for
  the mattes, which cost more (§6).
- **C2. Not built** (closed 2026-12-28, the owner's call; §6). The same for alpha mattes
  whose content is one drawing. Of 144 mattes a pass over the masked and matted files, 64
  qualify (alpha matte, source one opaque solid fill, content without nested layers); all
  layer and matte work is 15-20% of those files, so at most about 2% of the corpus, and not
  bit-identical (as C1, which measured within noise).
- **C4. ✅ Done** (2026-12-27). Applying a track matte row by row: `Canvas::pop_matte` was
  10.7% of the masked and matted files' time, a loop testing the matte's kind and frame at
  every pixel. Now one loop per kind, each row split once into the part the matte covers and
  the parts it does not (a fill there). Bit-identical (a test checks it against the old loop).
  Matted files 0.846, those 68 files 0.954 per file (§6). Chosen by the owner over C2, which
  would only remove layers for mattes over one drawing.
- **C3. Not built** (closed 2026-12-28, the owner's call; §6). Layer bounds already cut
  layers to what they draw (D25); cull whole layers, masks and matte sources whose bounds
  miss the clip. Only 5 of 372 layers a pass end up empty over the masked and matted files,
  and the per-layer work (`layer_bounds`, `matching_push`, `build_mask`) is under 0.7%.

### Phase D: inner loops
- **D1. ✅ Done** (closed 2026-12-30 by the stop rule, RD12; reopened for D1j and closed again
  2026-12-31). Profile the corpus at 512 px and
  take the costs above 5% one by one: likely the
  stroker (joins inside curves), flattening, the rasterizer's accumulation and span output,
  gradient painting, and layer compositing (SIMD since M3, R7).
  - **D1a. ✅ Done** (2026-12-27): `emit_row` pushes a run of empty cells as one span. A
    profile with the rasterizer's parts kept out of line put `Band::emit_row` at 32.8% of a
    typical frame and `Spans::push` at 16.8% (accumulation, `add_row` and `accumulate`, under
    10%): every cell between a shape's edges was summed, cleared and pushed one pixel at a
    time. Bit-identical (a test checks it against the old loop on 2,000 random rows). Fill
    benches 1.8-4.8x faster; corpus steady frame 0.911 per file, first frame 0.774 (§6).
  - **D1b. ✅ Done** (2026-12-27): gradient painting (`fill_table_row`), the weakest bucket in
    the three-way comparison (1.63x rlottie). Translucent full-coverage spans look their colours
    up 64 at a time and blend them with the SIMD source-over (`simd::blend_over_full`);
    radial ones compute their positions in a loop the compiler vectorizes (square roots
    included) with a branch-free `table_index`; on linear and constant gradients, a span whose
    table entries are all transparent (checked from a prefix count, exact because the position
    is monotonic along a row) is skipped. Opaque linear gradients keep the per-pixel loop: the
    branch-free index and the chunks made them slower. Bit-identical (a test against the old
    loop). Translucent 2.2x, radial 1.25x; gradient files total 0.756 (§6).
  - **D1c. ✅ Done** (2026-12-27): solid painting looked at, nothing to gain cheaply; clearing
    skipped under a full opaque first drawing. Of solid painting's pixels 92% are opaque fills
    (already a memory fill); the rest of its 9.9% is per-span overhead on single-pixel edge
    spans (§6). Clearing a 512 px surface costs 26 µs, near memory speed; a frame whose first
    drawing is a solid rectangle at full opacity over every pixel (after clips that hold the
    surface) now skips it: about 11% of corpus frames, up to 1.6x on those files, within
    noise over the corpus (§6).
  - **D1d. ✅ Done** (2026-12-27): `Spans::combine` walks only the rows and columns that can
    come out covered. Almost every call is a clip intersection (6,904 calls, 2.15 M rows in a
    sample, against hundreds for the other modes), and an intersection walked the union of
    its inputs: a small drawing in a frame-sized clip walked all the clip's rows. Where an
    uncovered pixel of one side always gives an uncovered result (from the mode and the mask
    table's ends; a test checks the rule against every value), only that side's rows and
    columns are walked. Same coverage on every row (a test against the old code). Corpus
    total 0.954, precomps 0.897, `confetti` 2.9x (§6).
  - **D1e. ✅ Done** (2026-12-28): slowly changing linear gradients painted run by run. The
    worst files against tlottie (`gradient.json`, `issue_1887`, `issue_1407`,
    `skottie-gradient-opacity`) are static: tlottie keeps a copy of a static composition's
    frame and copies it out (about 33 µs at 512 px), on about 90 of the 271 files; the owner
    chose painting speed over a frame cache for now. Against rlottie, which repaints, they
    are `fill_table_row` (about 90% of their time; 4 ns a pixel on opaque linear). Of the
    typical files' 6.5 M full-coverage linear gradient pixels a pass, 2.2 M lie in runs of
    16 px or more sharing one table entry. A linear gradient whose index changes at most
    once in 8 px is now painted a run at a time: each run's end guessed from the table
    entry's edge and checked on both sides (the index is monotonic along a row), then one
    fill or one SIMD blend. Shorter runs keep the pixel by pixel loop (runs cost more there:
    break-even about 7 px). Bit-identical (tests against the old loop and of the run search
    from every guess). `gradient.json` 15x, `issue_1407` 9x; gradient files total 0.927 (§6).
  - **D1f. ✅ Done** (2026-12-28): `emit_row` looks for the next written cell eight cells at
    a time. A profile of the typical files after D1e: `Rasterizer::fill` 41% of a frame, of
    which turning cells into spans (`emit_row`, `coverage`, `Spans::push`) about 28%; per
    pass it scans 46.4 M empty cells between shapes' edges (0.62 M runs, 75 cells each) one
    float at a time, besides 3.17 M written cells. The scan now checks chunks of eight in a
    loop the compiler vectorizes. Same spans (the D1a test, now with long sparse rows and
    −0 cells). Fill benches 1.6-3.1x; corpus steady frame 0.943 per file, total 0.905, first
    frame 0.858 (§6).
  - **D1g. ✅ Done** (2026-12-28): radial gradient positions vectorized for real.
    `issue_1762` (the heaviest corpus file, 9 ms a frame, level with rlottie, 8x tlottie)
    paints 0.9 M translucent radial pixels a frame, all through D1b's chunk loop, at about
    9 ns a pixel. The loop computing the table indices did not vectorize: the index went
    from float to `usize`, which SSE converts one at a time. Through `i32` (the clamped value
    fits; same truncation, NaN 0 both ways; `table_index_branchless_equals_table_index`
    covers it) it does. *(Corrected 2026-12-31, D1j: it did not. Rust's `as` saturates and maps
    NaN to 0, which the compiler does not vectorize: the release build had no `cvttps2dq` at
    all. The gain came from `i32` conversions being cheaper than `usize` ones.)* Radial bench 1.5-1.7x; gradient files total 0.804 (§6).
  - **D1h. ✅ Done** (2026-12-29): linear gradients a chunk at a time too. After D1g the
    gradient bucket was the one §1 bar failing (1.309 against rlottie, 22 of 35 files slower,
    most 1.5-1.8x). Opaque linear gradients changing faster than D1e's runs were still
    painted pixel by pixel: D1b had found chunks slower for them, but with the index's
    `usize` conversion that D1g fixed, so the chunk loop never vectorized. Linear spans of
    16+ px now take the chunk path; the transparent-span skip stays (whether the position is
    monotonic is its own flag now), and the per-pixel loop keeps each shader's own index
    (branchy for linear, branch-free for radial, whose position is not monotonic). Same
    pixels (the D1b test; two mutations caught). Linear benches 1.3-1.6x; gradient files
    per-file median 0.917, total 0.930 (§6). `skottie-gradient-opacity`'s 14x against
    rlottie is not like for like: rlottie draws none of its four gradients (only the white
    solid under them), which the drawing check misses because that solid makes every
    engine's alpha full.
  - **D1i. ✅ Done** (2026-12-30): an opaque colour's edge pixels blended in one SIMD
    register. A profile of the typical files after D1h (`fill_solid_row` 14%) split the
    partial-coverage path out: 11.7% of a frame, the memory fill of opaque spans 3.2%. Per
    pass 2.32 M partial spans, 92% of an opaque colour, 99.5% one pixel long. `blend_pixel`
    was already vectorized by the compiler (a pixel's channels in 32-bit lanes, two `pmulld`,
    the division a multiply), but replacing it with a trivial write halved an edge-heavy
    bench: the arithmetic is half of an edge pixel's cost. With alpha 255 the exact formula
    is `div255(S·c + d·(255 − c))`, which fits 16-bit lanes: `simd::blend_opaque_partial`
    (SSE2, the scalar version elsewhere: NEON not measured), in a row loop of its own chosen
    once per fill (`fill_opaque_row`). Safe-Rust versions were slower (§6). Same pixels (every
    channel, coverage and destination value against `blend_pixel`; the old row loop; three
    mutations caught). Edge bench 1.3x; corpus steady frame per-file median 0.984, plain
    shapes 0.968 (§6).
  - **D1j. ✅ Done** (2026-12-31): gradient table indices four at a time, for real. The
    three-way run after D1i left gradients the one failing bucket (1.084 against rlottie; the
    same files slower in every round). Profile of those files: `fill_table_row` 68%; split
    on `issue_1732` (57% of them), computing the positions 55.7%, at about 5 ns a pixel: the
    float-to-index conversion was scalar (D1g's correction). `simd::table_indices` converts
    four at a time with SSE2 (`max` with 0, which also turns NaN into 0, `min` with 255,
    truncate: exactly `table_index_branchless`; the scalar version elsewhere), after a loop
    that writes the positions to a buffer. Used by the chunk loop, linear and radial. Same
    pixels (special values and steps against the scalar version; the D1b row test; four
    mutations caught). Radial bench 2.2-2.4x, linear 2.2x; gradient files 0.708, corpus total
    0.876 (§6).
- **D2. Not in M6** (the owner, 2026-12-28; moved to planning.md M9). The `parallel` feature
  (§3.7): bands of one frame in parallel, if A1 shows frames long enough to gain. After D1g
  the median corpus file takes 116 µs a steady frame; 15 files take 1 ms or more (52% of the
  total time), 2 take 5 ms or more (23%); handing bands to threads costs tens of µs a frame, and
  the §1 criteria compare per-core speed (RD1).
- **D3. Not in M6** (the owner, 2026-12-31; moved to planning.md M9, with O3). Clearing only
  what the last frame drew (chosen by the owner 2026-12-30 to plan; not started).
  `Surface::clear` is 8.4% of a typical frame after D1i, at memory speed (D1c already skips it
  under a full opaque first drawing). A player that knows the caller's buffer
  still holds its last frame could clear only the pixels that frame drew (the union of its
  drawings' bounds, which the backend has for culling) instead of the whole surface. That
  changes what the caller's buffer may hold between frames: today every `render` rewrites
  every pixel, whatever was there. Open decision O3 settles the contract before any code; it
  then gets an ADR (a public API contract). To measure first: how much of each frame's
  surface the last frame's drawings cover over the corpus, which bounds the gain.

### Phase E: close-out
- **E1. ✅ Done** (2026-12-31): docs/benchmarks.md gains the render comparison (method,
  machine, numbers), from the run after D1j (out/bench-compare/20261231-153118): summary,
  totals and per-file ratios, buckets, the heaviest files, the files that are not like for
  like (RD11), every three-way run since A1, and the per-fixture divan numbers again.
- **E2. ✅ Done** (2026-12-31): this plan marked done in planning.md M6. M6 itself stays
  open: the final API (dynamic properties, dirty rectangles) and its exit on aarch64, which
  has not been measured (D1i's and D1j's SIMD fall back to scalar there). Still to run, by
  the owner on a faster machine: Miri over D1i's and D1j's SIMD code (§1 criterion 3).

---

## 5. Decisions

- **RD1. rlottie is timed single-threaded** (decided by the owner 2026-12-27, A1). Our rlottie
  build has `LOTTIE_THREAD=ON`, with which even `renderSync` rasterizes on a pool of one thread
  per core. Lottier and tlottie use the caller's thread (Lottier's `parallel` feature is D2), so
  render timing builds a second rlottie with `LOTTIE_THREAD=OFF` (`build-release-st/`): the
  criteria compare per-core speed. Parse timing keeps the threaded build (parsing is not
  threaded either way).
- **RD2. Each engine renders with its defaults** (decided by the owner 2026-12-27, A1): what a
  caller gets out of the box. tlottie's curve tolerance is 0.125 px, Lottier's 0.25 px (D25,
  D35); the report says so.
- **RD3. Files render at their aspect ratio, longer side 512 px** (decided by the owner
  2026-12-27, A1). tlottie stretches the composition to the buffer while Lottier and rlottie fit
  and centre it; at the composition's own aspect ratio all three draw the same pixels, with no
  margins. D27 only scales down; here small files are scaled up too, so every file is measured
  at about the same pixel count.
- **RD4. The drawing check** (2026-12-27, A1): each timer reports the sum of the first frame's
  alpha, outside the timing; the report lists files where an engine's sum is more than 10% away
  from Lottier's. That is how "the files tlottie renders fully" (§1) is told apart without
  reading tlottie's feature list. Listed, not dropped: A3 decides whether those files leave the
  comparison.
- **RD5. A timer silent for 60 s is restarted after its file** (2026-12-27, A1). rlottie loops in
  its rasterizer (`gray_cubic_to`) on `repro_infinite_loop.json`; the file counts as failed for
  that engine, is named in the report, and the run goes on.
- **RD6. Phase B before Phase C** (decided by the owner 2026-12-27, closes O3). A1's worst files
  are static or nearly static ones, which rlottie and tlottie do not redraw; masked and matted
  files (Phase C) are no further behind than plain shapes (§2).
- **RD7. Coverage is kept per drawing, checked by equality; no static flags** (decided by the
  owner 2026-12-27, B1-B2). The `n`-th fill or stroke command of a frame keeps its coverage
  with its path, transform, rule or style and surface size; the next frame's `n`-th reuses it
  when all of those are equal (`==`), so a reused coverage is always what rasterizing gives.
  That needs no static analysis, and also catches animated properties holding still between
  keyframes. Slots by position, not by matching drawings across frames: a first version
  matched them with a cursor and a free list, and buffers moved between drawings of different
  sizes, so a second pass of an animation allocated (tests/alloc.rs). By position, each slot's
  buffers grow to the largest drawing it sees; a layer coming or going costs the drawings
  after it one frame. Kept coverage is capped at 8 MiB per player.
- **RD8. Masks and clips are kept too, clips by stamp** (decided by the owner 2026-12-27). The
  `n`-th masked layer keeps its combined mask coverage, keyed by every mask's fields and path
  and the size. The `n`-th clip (the viewport's first) keeps its coverage after the clip around
  it, keyed by path, transform, size and that clip's **stamp**; every clip has a stamp that
  changes whenever its coverage does, so what depends on a clip compares a number, not
  coverage. A kept drawing also keeps its coverage cut by its clip, with the clip's stamp,
  saving the `Spans::combine` per clipped drawing. One 8 MiB budget over all three. Clips stay
  in their per-depth buffers and the cache copies coverage in and out (`Spans::copy_from`), so
  every entry can give its memory back past the cap.

- **RD9. The plan closes on rlottie; tlottie is reported** (decided by the owner 2026-12-28,
  closes O1). §1's criteria 1 and 2 hold against rlottie (per-file median and total ≤ 1.0, every
  feature bucket ≤ 1.0), with 3 (nothing lost) and 4 (stop rule). tlottie draws a shape-only
  subset and, for a composition with no animated property, copies a kept frame (about 90 of 271
  files, about 33 µs each at 512 px): its numbers go in docs/benchmarks.md with that said,
  without a pass/fail bar. The 1.5x weak-spot bound against the faster reference is dropped with
  it.
- **RD10. The steady frame is D27's three frames** (decided by the owner 2026-12-28, closes O2):
  0, ½ and ¾ of a pass, rendered again by a player that has rendered them once, as
  `bench-compare --render` measures. Every frame of a pass would be closer to playback but needs
  thousands of frames per file and new timers in all three engines.
- **RD11. Files the drawing check flags stay in the comparison** (decided by the owner
  2026-12-28; RD4): named in the report and in docs/benchmarks.md, not dropped.

- **RD12. D1 closes by the stop rule** (decided by the owner 2026-12-30, after D1i). The last
  profile's costs above 5% of a typical frame are the rasterizer's per-cell work (`add_row`
  12%, `accumulate` 5.8%, `coverage`), `Surface::clear` (8.4%, at memory speed) and gradient
  painting (`fill_table_row` 7%, worked on in D1b, D1e, D1g, D1h). Cutting the per-cell work
  needs a redesign (integer fixed-point cells, for one), which moves coverage against D17's
  exact reference: not a D1 step. Clearing less is D3. *Reopened by the owner for D1j
  (2026-12-31), after the three-way run showed gradients still failing; closed again after
  it.*

## Open decisions

None. O3 (D3's contract: how a caller says its buffer still holds the last frame) moved
to planning.md M9 with D3 (the owner, 2026-12-31).

---

## 6. Results log

Every attempted change, kept or not: what, the numbers (fastest per case, old/new), the verdict.

- 2026-12-27, A1: the baseline above (no change to rendering).
- 2026-12-27, A2: the profile and allocation counts above (no change to rendering).
- 2026-12-27, B2: coverage kept per drawing (RD7). `bench-compare --render --ab main`
  (out/bench-compare/20261227-163743, load 2.4-3.6): steady per-file median **0.847**
  (0.756-0.938), total 0.782 (302.8 → 236.7 ms), 10th percentile 0.150 (static files up to
  12x faster). 45 of 286 files slower, by 4% on average and 15% at most (`pr_1763`,
  `issue_1854`: small, every drawing animated, so each frame pays the path copy and finds
  nothing). First frame median 1.019. Kept. Pixels: golden fixtures pass, corpus scores
  identical to 4 decimals (245 of 267); tests/alloc.rs passes; render fuzz 60 s clean. First
  frames allocate more (corpus: 60,247 allocations, 92.1 MB, from 33,361 and 61.8 MB): each
  slot's path copy and coverage.
- 2026-12-27, B2 for masks and clips (RD8). `bench-compare --render --ab main`
  (out/bench-compare/20261227-170110, load 2.5-2.9): total **0.749** (0.661-0.838; 236.6 →
  177.3 ms), per-file median 0.985 (0.931-1.040, within noise: most files have neither); by
  feature masks 0.737, precomps 0.869, trims 0.936, the rest 0.99-1.0. 94 files slower in that
  run (at most 16%); the 20 worst measured again, 5 rounds: median 0.999 (0.973-1.026), so
  noise, except `issue_1687`, `issue_1523` and `issue_2066` (2 ms), 10-14% slower in both runs,
  not looked into yet. Kept: the slower files add 2.7 ms over the corpus, the faster save
  62 ms. Pixels: golden fixtures pass, corpus scores identical; tests/alloc.rs passes; render
  fuzz 60 s clean. First frames: 67,354 allocations, 101.4 MB (from 60,247, 92.1 MB).
- 2026-12-27, C1 (span masks): **not kept**. Masked layers holding only fills and strokes with
  disjoint bounds, normal blend and no clip in effect, drawn without a layer: each drawing cut
  by the mask (kept, with a stamp) and faded by the layer's opacity. Took 206 of 382 masked
  layers in the masked and matted files; 154 more were inside a precomposition clip. On those
  68 files (5 rounds, load 2.5): per-file median 0.987 (0.955-1.018), total 0.972
  (0.922-1.022), within noise; `masks.json` 0.48, `like.json` 0.74, `cooking.json` 0.86.
  Pixels moved by at most one level (rounding once instead of twice); golden and corpus
  unchanged. Profile of those files before it: `Canvas::pop_matte` 10.7%,
  `blend_layer_run` 5.1%, layer compositing 3.5%, clearing 5.5%: the mattes are the larger
  cost, so the owner chose them next.
- 2026-12-27, C4 (mattes row by row): **kept**. `cargo bench -p lottier-raster --bench raster`
  `layer_luma_matte` (a layer, its matte, applied), old/new fastest over 2 rounds: 64 px 18.5 /
  15.6 µs, 256 px 254 / 190 µs, 512 px 981 / 731 µs; the control `layer_normal` equal in
  round 2 (11.54, 166, 667 µs). `bench-compare --render --ab main` on the 68 masked and matted
  files (5 rounds, load 4.4-6.3): per-file median **0.954** (0.915-0.992, every round agrees),
  total 0.912 (0.865-0.960); mattes 0.846; `matte.json` 0.499, `a_mountain.json` 0.501,
  `TypeFace/S.json` 0.563; `maps.json` 1.145 (alone; nothing else in it changed). Pixels
  identical by construction and test; golden fixtures pass; render fuzz 60 s clean.
- 2026-12-31, three-way after D1h and D1i (run by the owner; busy in round 1): §2 (no change
  to rendering).
- 2026-12-30, D1i (opaque edge pixels in 16-bit SIMD lanes): **kept**. Profile of the
  typical files after D1h (20 s, load 5.8-6.8, out/profile/d1i-typical.txt), self time:
  `Rasterizer::fill` 37.4%, `fill_solid_row` 14.1%, `Surface::clear` 9.1%, `fill_table_row`
  7.5%, `Spans::combine` 4.5%, `blend_layer_run` 4.5%, `push_clipped` 2.5%; with the
  rasterizer's parts out of line (d1i-split.txt): `add_row` 12.0%, `coverage` 8.9% (inflated
  by the call), `Surface::clear` 8.4%, `accumulate` 5.8%, `Spans::push` 4.5%,
  `first_nonzero` 4.3%, `emit_row` 3.9%; with `fill_solid_row`'s paths out of line
  (d1i-solid-split.txt): partial-coverage blending 11.7%, the opaque memory fill 3.2%, the
  rest 2.4%. Counted per pass: 0.57 M `fill_solid_row` calls, 3.0 M spans, 2.32 M partial
  (2.14 M opaque colour, 2.13 M of those one pixel; 0.18 M translucent). New bench
  `paint_stroked_ellipse` (a 1.5 px opaque stroke's outline: mostly edge pixels). Ceiling:
  main with the partial blend replaced by a one-byte write, 512 px 16.5 → 8.0 µs. Tried
  first, slower (fastest of 2 rounds, 512 px, main 16.5 µs): the four channels in 16-bit
  lanes of one `u64` (a 26-instruction serial chain) 18.1 µs, inside `fill_solid_row` or in
  a loop of its own; `[u16; 4]` arithmetic 25.4-25.9 µs (vectorized across pixels for long
  spans, four scalar `imul` chains for one pixel); and any branch on the colour inside
  `fill_solid_row`'s span loop made every span slower (even a plain store: 21.6 µs). Kept:
  SSE2 on one pixel, chosen once per fill. Divan, fastest of 2 rounds (load 3.2-3.8),
  old/new: `paint_stroked_ellipse` 64 px 2.05 / 1.58 µs, 256 px 8.2 / 6.2 µs, 512 px 16.5 /
  12.4 µs, 1024 px 35.4 / 26.6 µs; `paint_opaque` 64 px 1.28 / 1.02 µs, 512 px 22.6 /
  20.8 µs; translucent, gradients, clearing and filling level except `paint_radial_gradient`
  1024 px 2.57 / 2.62 ms (untouched code: layout). `bench-compare --render --ab main`
  (out/bench-compare/20261230-145250, 3 rounds, load 3.4-3.7): steady per-file median
  **0.984** (0.971-0.996; rounds 0.978, 0.985, 0.987), total 0.992 (0.904-1.080, within
  noise); plain shapes 0.968, the other buckets 0.984-0.994; first frame median 0.994. Its 8
  highest (up to 1.134) measured again, 5 rounds (20261230-145558, load 2.9): median 0.982,
  every file 0.977-1.001: noise. Golden fixtures pass, corpus summary identical to the last
  run; render fuzz 60 s clean. Miri not run to the end here (too slow on this machine; 7 of
  44 tests passed, not yet the SIMD ones): the owner runs it on a faster one. Two tests run
  fewer rounds under Miri now (`fill_opaque_row_equals_fill_solid_row` 40,
  `fill_table_row_equals_the_pixel_by_pixel_loop` 20).
- 2026-12-31, E1: the render comparison in docs/benchmarks.md (no change to rendering).
  `cargo bench -p lottier --bench render` again (fastest of 100, load about 3), against §2:
  every fixture faster (`gradient-fill-linear` 85.4 → 40.5 µs, `shape-stroke-dashes` 49.1 →
  31.4 µs, `layer-solid` 39.8 → 33.8 µs); `keyframes` 2 / 1000 35.2 / 41.0 → 37.8 / 43.4 µs
  (every frame differs, nothing reused; one run, not looked into). The bench-compare report's
  exit criteria now check RD9's bars (median, total and buckets against rlottie) and report
  tlottie without one; the 1.5x bound is gone. D3 and O3 moved to planning.md M9; E2.
- 2026-12-31, three-way after D1j (run by the owner, load 1.7-2.2): §2; every RD9 bar holds
  (no change to rendering).
- 2026-12-31, D1j (gradient indices through SSE2): **kept**. The gradient files slower than
  rlottie in every round of the three-way run (10 files, `render_loop` 20 s, load about 3
  after a reboot, out/profile/grad-slow.txt): `fill_table_row` 67.8%, `blend_layer_run`
  10.3%, `Rasterizer::fill` 8.1%; `issue_1732` 57% of their time. Counted per pass on it (3
  frames): 4.86 M radial pixels in chunks, 2.49 M of them in chunks that come out wholly
  transparent, 2.04 M blended, 0.34 M copied. Split (i1732-split.txt): positions 55.7%,
  layer compositing 17.7%, the transparency test 4.6%, colour lookup 3.4%. The positions
  loop had one `sqrtps` and 19 scalar `cvttss2si`; no `cvttps2dq` anywhere in the release
  binary, and no form of the clamp and `as i32` vectorized in a test (rustc 1.100.1). Divan,
  fastest of 2 rounds (load 3.1), old/new: `paint_radial_gradient` 64 px 15.8 / 10.3 µs,
  256 px 179 / 87 µs, 512 px 674 / 299 µs, 1024 px 2.62 / 1.10 ms;
  `paint_linear_gradient` 512 px 395 / 181 µs, 1024 px 1.52 / 0.65 ms; translucent 512 px
  461 / 248 µs; `paint_linear_gradient_vertical` 512 px and up (D1e's runs) and
  `clear_surface` level. `bench-compare --render --ab main` on the 35 gradient files
  (out/bench-compare/20261231-151244, 5 rounds, load 3.0-3.4): per-file median **0.719**
  (0.532-0.907; rounds 0.692-0.724), total **0.638**; highest `ripple_loading_animation`
  1.051. Whole corpus (20261231-151558, 3 rounds, load 3.1-3.4): total **0.876**
  (0.757-0.995; 97.4 → 85.3 ms), per-file median 0.998 (within noise: most files paint no
  gradient), gradients 0.708, every other bucket 0.990-1.010, first frame total 111.2 →
  97.6 ms. Its 8 highest (up to 1.183, none with a gradient) measured again, 5 rounds
  (20261231-151827, load 4.2): six 0.996-1.024; `issue_1979` 1.120 and
  `skottie-phonehub-connecting_min` 1.085 only from round 1 (rounds 2-5 0.994-1.011): noise.
  Golden fixtures pass, corpus summary identical; render fuzz 60 s clean; Miri not run (the
  owner runs it on a faster machine).
- 2026-12-29, D1h (linear gradients in chunks): **kept**. Divan, fastest of 2 rounds (load
  4.7-6.2), old/new: `paint_linear_gradient` 512 px 637 / 396 µs, 1024 px 2.50 / 1.32-1.52 ms;
  `paint_linear_gradient_translucent` 512 px 602 / 462 µs; `paint_linear_gradient_vertical`
  (its runs too short for D1e below 512 px) 256 px 166 / 108 µs; `paint_radial_gradient`
  512 px 664 / 674 µs (layout: its code paths are as on main). A first version used the
  branchy index pixel by pixel for radial gradients too: radial files 3-4% slower
  (out/bench-compare/20261229-190637); fixed. `bench-compare --render --ab main` on the 35
  gradient files (out/bench-compare/20261229-190925, 5 rounds, load 3.5-4.2): per-file
  median **0.917** (0.827-1.007; rounds 0.911-0.966), total **0.930** (36.6 → 34.1 ms);
  `gradient_pill` 0.599, `gradient_2` 0.605, `issue_2205` 0.727; radial files `issue_1762`
  0.952, `skottie-gradient-radial-highlight` 0.867, `issue_1732` 1.032, `waves_` 1.001;
  highest `pr_1734` 1.125 (small files, noise). rlottie on `skottie-gradient-opacity`, frame
  0 rendered directly: no pixel but white (Lottier: 168,912 coloured pixels). Golden
  fixtures pass, corpus identical; render fuzz 60 s clean.
- 2026-12-30, B3 and B4 profiled: **neither built**. `render_loop` for 20 s on each bucket
  (lists from `lottier info --json` over the render list, as the report's buckets: 10
  repeater files, 63 trim files; load about 5, Miri running alongside;
  out/profile/b34-rep.txt, b34-trim.txt). Repeaters: `Rasterizer::fill` 31.7%,
  `push_clipped` 12.3%, sorting lines 18.6%, `stroke::join` 5.4%, `fill_opaque_row` 4.5%;
  all scene work 2.2%, `extend_transformed` 0.7%; `repro_infinite_loop.json` is 61% of the
  time (6.9 ms a frame). Trims: `Rasterizer::fill` 41.1%, `Surface::clear` 12.0%,
  `fill_opaque_row` 10.5%, `Spans::combine` 6.3%; scene work 4.6%, measuring and trimming
  1.0% (`PathMeasure::push` 0.5%). Both buckets already beat rlottie (0.920, 0.984); what is
  left in them is rasterizing and clearing, D1's costs.
- 2026-12-28, three-way after D1e-D1g (run by the owner, plugged in): §2 (no change to
  rendering).
- 2026-12-28, D1g (radial indices through `i32`): **kept**. `issue_1762`, 9 ms a frame:
  `fill_table_row` 82%; its gradient pixels a pass (3 frames), 1.46 M from drawings whose
  coverage was rebuilt and 1.26 M reused with the same opacity (so a tlottie-style cache of
  painted gradient pixels would serve under half); 2.72 M radial, all in full-coverage spans
  of 16+ px with translucent tables (1.95 M blended). The index loop had 22 scalar
  `cvttss2si` and no vector conversion. `render_loop` on the file: 27.1 → 18.5 ms a pass.
  Divan, fastest of 2 rounds (load 3.7-4.0), old/new: `paint_radial_gradient` 256 px
  237-273 / 176 µs, 512 px 0.91-1.05 / 0.61 ms, 1024 px 3.6 / 2.36 ms; translucent linear
  and `paint_opaque` level. `bench-compare --render --ab main` on the 35 gradient files
  (out/bench-compare/20261228-230721, 5 rounds, load 2.4-4): total **0.804** (0.690-0.917;
  43.5 → 34.9 ms), per-file median 1.007 (within noise: most have no radial gradient);
  `waves_` 0.601, `skottie-gradient-radial-highlight` 0.609, `issue_1732` 0.712,
  `issue_1762` 0.753. Its 8 highest measured again, 5 rounds: median 0.976, total 0.971,
  noise. A mutation (`as i8`) fails the index test. Golden fixtures pass, corpus identical;
  render fuzz 60 s clean.
- 2026-12-28, C2 and C3 profiled: **neither built** (the owner's call). Counted per pass over
  the 68 masked and matted files (204 frames): 144 mattes, 106 with a source of one drawing,
  96 of them an opaque solid fill, 68 of those alpha mattes, 64 with content holding no nested
  layer (C2's case); 372 layers, 196 masked, 5 empty after the clip (all masked). Profile of
  those files (20 s, load 2.3-3.6, out/profile/c23-masked.txt, layer functions kept out of
  line): `fill_table_row` 25.4% (mostly `issue_1762`, 9 ms a frame, 22% of their time),
  `Rasterizer::fill` 24.2%, `fill_solid_row` 7.6%, `blend_layer_run` 7.0%, SIMD
  source-over 5.7% (layers and gradients), `Canvas::pop_matte` 5.5%, `Spans::combine` 5.0%,
  clearing 3.8% + 3.0% (layers); `layer_bounds`, `matching_push`, `build_mask`, `mask_reach`,
  `push_layer`, `pop_layer` each under 0.7%.
- 2026-12-28, loose ends. **`IconTransitions.json`'s late allocation: fixed.** A backtrace
  from the counting allocator put it in `DisplayList::clear`: `push_path` makes room in the
  free list for every path to come back, `give_back` did not, so a frame that gave paths back
  after its last `push_path` made the next `clear` grow the list (frame 0 after frame 118,
  first seen in the second pass). `give_back` now makes the same room; a unit test fails on
  the old code. `render_loop --allocs` over the render list: no file allocates in steady
  state; first frames 65,671 allocations, 99.5 MB. **`issue_1687`, `issue_1523`, `issue_2066`
  (10-14% slower after RD8): nothing to fix there.** `issue_2066` is now faster than rlottie
  (1.33 / 1.49 ms); the other two are tiny frames (23 and 49 µs) whose time is mostly
  `Surface::clear` (96% and 56%), so a few µs of per-frame bookkeeping show as 10%. Clearing
  less (only what the last frame drew) would change what the caller's buffer may hold between
  frames: an API decision, not taken.
- 2026-12-28, after D1f, a writer for the row being built (`Spans::row_writer`: the row's last
  span kept in a local, appended when the next run cannot merge): **not kept**. Measured
  first: edges leave stretches of written cells averaging 3.1 cells a row (81% of them 2-4
  cells: each segment writes its cell and the next), so dense coverage rows would turn about
  three one-pixel spans into one; the owner chose this cheap version to test whether that
  per-span bookkeeping is where the time goes. Same spans (a test against `push`, three
  mutations caught), but divan, fastest of 2 rounds (load 5-6.8), old/new: `fill_ellipse`
  512 px 47.6 / 52.1 µs, `fill_star` 58.2 / 62.9 µs, `fill_stroked_ellipse` 111 / 116 µs;
  with a sentinel span instead of `Option`, slower still (`fill_star` 58 / 70-72 µs).
  Reverted: the per-span bookkeeping is not the cost, so dense rows are not pursued.
- 2026-12-28, D1f (empty cells eight at a time in `emit_row`): **kept**. Profile of the
  typical files on main after D1e (20 s, load 2.4-2.7, out/profile/d1f-typical.txt):
  `Rasterizer::fill` 41%, `fill_solid_row` 12.5%, `fill_table_row` 9.5%, `Surface::clear`
  7.7%, `blend_layer_run` 4.0%, `Spans::combine` 3.8%, sorting lines 2.4%; with the
  rasterizer's parts kept out of line (d1f-split.txt): `emit_row` 15%, `add_row` 10.7%,
  `coverage` 8.3%, `accumulate` 5.4%, `Spans::push` 4.2%. Counted per pass: 3.17 M written
  cells, 0.62 M empty runs over 46.4 M cells, 1.6 M `add_row` calls over 2.7 M cells. Divan,
  fastest of 2 rounds (load 4.0), old/new at 512 / 1024 px: `fill_ellipse` 116.4 / 47.7 µs
  and 391.9 / 125.1 µs, `fill_star` 114.4 / 58.5 µs and 343 / 163.5 µs,
  `fill_stroked_ellipse` 176 / 102.4-113.2 µs and 550 / 257-295 µs. `bench-compare --render
  --ab main` (out/bench-compare/20261228-222400, 3 rounds, load 3.2-4.0): steady per-file
  median **0.943** (0.919-0.967, every round agrees), total **0.905** (113.5 → 102.7 ms);
  first frame median 0.858, total 137.2 → 115.5 ms; masks 0.894, repeaters 0.896, precomps
  0.900, plain shapes 0.957; at most `issue_2205` 1.150 (noise range). Golden
  fixtures pass, corpus identical (245 of 267); render fuzz 60 s clean.
- 2026-12-28, D1e (linear gradients run by run): **kept**. Why tlottie wins the worst
  gradient files: they are static and tlottie copies a kept frame (above; no frame cache for
  Lottier for now, the owner's call). Profile of the five worst: `fill_table_row` about 90%
  on the four static ones, rasterizing on `1667-firework`. A first version (runs from 4 px,
  a division per run, the two checks one after the other) was latency-bound: 2.4x slower at
  4 px runs. With the guess as one multiply-add per run, both checks independent and runs
  only from 8 px: a temporary example timing one fill at 512 px over tilts, old/new, runs of ~4 px 609 / 933 µs
  (why the 8 px floor), ~13 px 644 / 316 µs, ~26 px 619 / 184 µs, vertical 608 / 54 µs.
  With the choice inside `fill_table_row` its pixel by pixel loop measured 4% slower, so the
  surface chooses once per fill and `fill_table_row` is unchanged. Divan, fastest of 3 rounds
  (load 2.9-3.1), old/new: new bench `paint_linear_gradient_vertical` 512 px 627 / 319 µs,
  1024 px 2.46 / 0.64 ms; `paint_linear_gradient` 512 px 627 / 615 µs; translucent level;
  untouched code moved: `paint_opaque` 256 px 6.5 / 7.2 µs, radial 1024 px 3.82 / 4.13 ms
  (layout; the corpus decides). `bench-compare --render --ab main` on the 35 gradient files
  (out/bench-compare/20261228-190136, 5 rounds, load 2.8-3.1): total **0.927** (0.833-1.020),
  per-file median 0.990 (0.943-1.037, within noise); `gradient.json` 1061 → 69 µs,
  `issue_1407` 695 → 76 µs, `issue_1628` 0.438, `issue_1636` 0.589; at most `issue_1717`
  1.067 (noisy). Whole corpus (out/bench-compare/20261228-192219, 3 rounds, load
  2.9-4.3): per-file median 1.010 (0.980-1.040), total 1.008, within noise (most files paint
  no slow gradient); plain shapes 1.026, repeaters 1.077. Its 20 highest files measured
  again, 5 rounds (20261228-192439, load 2.6-2.8): median 0.993 (0.941-1.045), total 0.990,
  every round 1.001-1.006: noise. Golden fixtures pass, corpus identical (245 of 267);
  render fuzz 60 s clean.
- 2026-12-28, three-way after D1a-D1d (run by the owner): §2 (no change to rendering).
- 2026-12-27, D1d (`Spans::combine` over the covered rows only): **kept**. Divan, fastest of 2
  rounds, 512 px, old/new: new bench `clip_small_drawing` (a small drawing in a frame-sized
  clip) 11.4 / 2.63 µs, `mask_intersect` 33.4 / 23.2 µs, `mask_subtract_inverted` 37.0 /
  34.7 µs. `bench-compare --render --ab main` (out/bench-compare/20261227-191705, load
  3.4-5.4): total **0.954** (0.918-0.990), per-file median 0.993 (within noise: most files
  have no clip in effect); precomps 0.897, masks 0.924, mattes 0.946, trims 0.952;
  `confetti` 0.362, `heart` 0.530, `TypeFace/E` 0.565, `issue_965` 0.569. Highest
  `skottie-repeater` 1.151: deciding the walk took 512 evaluations a call, replaced by
  closed-form rules; then `render_loop` timed it level with main (0.74-0.77 ms both) and
  `confetti` at 1.85 → 0.65 ms. Golden fixtures and corpus identical.
- 2026-12-27, D1c, solid painting: **nothing kept**. One pass over the typical files: opaque
  full-coverage spans 1.25 M (124 M pixels, average 99), partial-coverage spans 4.64 M (5.2 M
  pixels, 99.5% one pixel long), translucent full-coverage 0.10 M (11 M pixels). Working out
  the colour-and-coverage terms once per span (so a loop over a long partial span could
  vectorize) measured no change on `paint_opaque` / `paint_translucent` and cannot help spans
  of one pixel: reverted. Left: per-span overhead of edge pixels (a different span layout, or
  overdraw culling for the opaque fills; neither started).
- 2026-12-27, D1c, clearing skipped under a full opaque first drawing: **kept** (the owner's
  call: exact and simple, a clear gain where it applies). New bench `clear_surface`: 512 px
  26.4 µs, 1024 px 110.8 µs. About 11% of corpus frames (307 of ~2,700) start with such a
  fill. `bench-compare --render --ab main` (out/bench-compare/20261227-185403, load 5.9-8.0):
  per-file median 0.995 (0.984-1.006), total 0.977, within noise; on the files it applies to,
  13 below 0.9: `loading_dots_2` 0.614, `skottie-phonehub-generic-error` 0.779,
  `vcTransition2` 0.787, `skottie-auto-orient-2` 0.818. Pixel test: a frame rendered over
  garbage equals one over zeros, and a background a pixel short still clears the rest.
  Golden fixtures and corpus identical.
- 2026-12-27, D1b (gradient painting): **kept**. Divan, fastest of 2 rounds, old/new at
  256 / 512 px: opaque linear 161.4 / 621 µs and 163.6 / 626.5 µs (level); translucent linear
  340.4 / 1341 µs and 156 / 597.5 µs (new bench `paint_linear_gradient_translucent`); radial
  338.3 / 1321 µs and 272 / 1047 µs. Tried on the way: a branch-free `table_index` everywhere
  and chunks for every full-coverage span made `issue_1895` 1.9x slower (its gradient is drawn
  but transparent on screen: the old branch returned index 0 at once, and the chunks did the
  work to throw it away) and opaque linear 4-8% slower; kept only where they win, and the
  transparent-span skip added, which makes `issue_1895` 2.1x faster instead. `bench-compare
  --render --ab main` on the 35 gradient files (5 rounds, load 5.7-6.4): total **0.756**
  (0.668-0.844), per-file median 1.006 (within noise: most paint small gradients);
  `issue_1895` 0.470, `issue_1887` 0.473, `issue_1854` 0.514, `skottie-gradient-opacity`
  0.522; at most `ripple_loading_animation` 1.138. Golden fixtures and corpus identical.
- 2026-12-27, three-way after B2, C4 and D1a: §2 (no change to rendering).
- 2026-12-27, D1a (runs of empty cells in `emit_row`): **kept**. `cargo bench -p lottier-raster
  --bench raster -- fill_`, old/new fastest over 2 rounds: ellipse 64 px 9.76 / 5.41 µs,
  256 px 104.7 / 33.3 µs, 512 px 390.8 / 100.5 µs, 1024 px 1.64 / 0.338 ms; star 512 px
  293.9 / 112.5 µs, 1024 px 1.085 / 0.311 ms. `bench-compare --render --ab main`
  (out/bench-compare/20261227-173754, load 2.5-3.3): steady per-file median **0.911**
  (0.865-0.957, every round agrees), total 0.799 (172.9 → 138.1 ms); first frame per-file
  median **0.774**, total 239.7 → 161.0 ms; precomps 0.808, masks 0.828, mattes 0.840, plain
  shapes 0.953. 78 files slower in steady state, at most 19% (`TypeFace/Y.json`), with
  bit-identical output and strictly less work: noise on files whose drawings come from the
  coverage cache. Golden fixtures pass; lottier and lottier-raster tests pass.
- 2026-12-27, B1's pool caching: not built; the A2 profile caps it at about 1.25% (RD7).
- 2026-12-27, before this plan (M5.8): fills and strokes that cannot change a pixel are culled,
  and the stroker's tolerance is floored. Kept for robustness, not speed: a fuzz input went from
  3.6 s to 18 ms for five frames; golden scores identical; fixtures unchanged (no fixture has
  such drawings).

---

## 7. Starting a session

Read CLAUDE.md, this file, planning.md §3.4, §3.5, §3.7 and decisions D16-D20, D25, D31-D35,
and docs/benchmarks.md. Branch from main. If `reference/` or `corpus/cache/` is missing,
re-clone the references (CLAUDE.md "Not a port") and run `cargo xtask corpus`; the corpus
golden references need `cargo xtask golden --corpus --update`. Pick the next open task in §4,
measure as in §3, record the outcome in §4 and §6, and keep the rules from CLAUDE.md: state any
new dependency first, `no_std + alloc`, no `unsafe` outside `lottier-raster`'s `simd` module,
no panics on file data, no allocation in steady state, one PR per piece of work.
