# Lottier: render optimization plan

This file is the source of truth for making rendering (`lottier`'s scene and backend,
`lottier-raster`, `lottier-geom`) as fast as we can, the performance half of M6.
[planning.md](planning.md) stays the source of truth for everything else; the parser has its
own finished plan, [planning-parser.md](planning-parser.md), which this one is modelled on.

Written at the end of M5 (2026-12-27). Nothing in it is started. The exit criteria (§1) and
the task order (§4) are proposals until the owner settles them (§5 "Open decisions").

Keep this file current in the same change as the work: mark a finished task "✅ Done" with its
result (don't delete it), move a settled open decision to "Decisions" with its reason, and add
every attempted change to the results log, kept or not.

---

## 1. Goal and exit criteria (proposed)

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

When they hold: mark this plan done in planning.md (M6), update docs/benchmarks.md.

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

There is no corpus timing and no comparison with rlottie or tlottie yet: `bench-compare` times
parsing only (its rendering half is task A1).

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
- **Tools (to build, Phase A):** corpus render timing in `cargo xtask bench-compare` (first and
  steady frame per file, three engines, the same statistics and report as parsing). Profiling as
  in planning-parser.md §3: macOS `sample` on a loop binary built with LTO off.
- **References:** Samsung rlottie and tlottie in `reference/` (CLAUDE.md), built by the xtask
  outside the workspace, never dependencies.

---

## 4. Tasks (proposed)

### Phase A: tooling
- **A1.** Rendering in `bench-compare`: render each common file at 512 px with all three engines
  (rlottie through its C API, tlottie through its Rust API, Lottier through `Player`), first
  frame and steady frames over a fixed set (D27's three frames), best of 3 rounds; the §2
  numbers, buckets and §1 criteria in the report; `--ab` as for parsing.
- **A2.** A corpus loop binary for profiling (one file or all, N frames), and allocation counts
  per frame for the first frame.
- **A3.** Record the starting numbers in §2 and §6 and settle §1 with the owner.

### Phase B: work not done twice
- **B1.** Static flags at compile time (§3.4): which layers, groups and shapes have no keyframes
  in range. Build their pool entries once per player, not per frame.
- **B2.** Cached coverage for static subtrees (§3.4): keep a static layer's spans until the
  output size changes; skip its scene work and rasterization entirely.
- **B3.** Repeater copies share their first copy's path with a transform per copy, instead of a
  transformed path copy each.
- **B4.** Individual trims: measure each shape once per frame (keep the lengths from the total
  pass for the cut).

### Phase C: fewer offscreen layers
- **C1.** A masked layer that draws one path, or drawings that do not overlap, composites
  through the mask coverage straight onto its parent (span masks, §3.5), without a layer.
- **C2.** The same for alpha mattes whose content is one drawing.
- **C3.** Layer bounds already cut layers to what they draw (D25); cull whole layers, masks and
  matte sources whose bounds miss the clip.

### Phase D: inner loops
- **D1.** Profile the corpus at 512 px and take the costs above 5% one by one: likely the
  stroker (joins inside curves), flattening, the rasterizer's accumulation and span output,
  gradient painting, and layer compositing (SIMD since M3, R7).
- **D2.** The `parallel` feature (§3.7): bands of one frame in parallel, if A1 shows frames long
  enough to gain.

### Phase E: close-out
- **E1.** docs/benchmarks.md gains the render comparison (method, machine, numbers).
- **E2.** Mark this plan done in planning.md.

---

## 5. Decisions

None yet.

## Open decisions

- **O1. Exit criteria (§1).** Per-file medians against both references, buckets by feature, the
  1.5x weak-spot bound, the stop rule: proposed above, to be settled once A1 gives the starting
  numbers.
- **O2. Which frames count as steady.** D27's three frames, every frame of one pass, or both.
- **O3. Order of Phase B and C.** Static caching (B1-B2) helps every sticker with a static
  background; fewer layers (C1-C3) helps masked and matted files. A1's buckets decide.

---

## 6. Results log

Every attempted change, kept or not: what, the numbers (fastest per case, old/new), the verdict.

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
