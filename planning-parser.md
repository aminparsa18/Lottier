# Lottier: parser optimization plan

This file is the source of truth for making the Lottie parser (`lottier-format`) as fast as we
can. [planning.md](planning.md) stays the source of truth for everything else, and it records
the decision that **M2 does not start until this plan is done** (D13, 2026-12-25).

Keep this file current in the same change as the work: mark a finished task "✅ Done" with its
result (don't delete it), move a settled open decision to "Decisions" with its reason, and add
every attempted change to the results log, kept or not.

---

## 1. Goal and exit criteria

"Most optimized" is measured on the corpus files that Lottier, Samsung rlottie and tlottie all
load (500 of 531 today), with the method in §3. The plan is done when all of these hold:

1. **Faster than both references per file:** median Lottier/rlottie ≤ 1.0 and median
   Lottier/tlottie ≤ 1.0, and a lower total than both.
2. **No weak spot:** in every size bucket (under 10 KB, 10-100 KB, 100 KB-1 MB, 1 MB and over)
   the median against rlottie is ≤ 1.0, and no single file is slower than 1.5x tlottie. A file
   tlottie handles by doing less work (it ignores images and text) can be an exception, if
   docs/benchmarks.md says so with its numbers.
3. **Nothing lost:** same model for every corpus file (530 load, the same 1 intended rejection),
   all tests pass, limits enforced while reading, no `unsafe`, no panics on file data,
   `no_std + alloc`, error messages with byte offsets and JSON paths, the fuzz targets clean
   (the differential target for hours before the switch, see B3).
4. **Stop rule:** the last profile shows no remaining cost above 5% of parse time that a change
   could plausibly cut, or the last three attempted changes each gained less than 2%. If target 1
   cannot be met against tlottie, docs/benchmarks.md must say why, with numbers.

When they hold: mark this plan done in planning.md (D13), update docs/benchmarks.md, and M2 can
start.

---

## 2. Where we are (2026-12-25)

Per-file timing, Intel Core i5-1038NG7, macOS. Details in [docs/benchmarks.md](docs/benchmarks.md).

| | Total (500 common files) | Median / rlottie | Median / tlottie |
|---|---:|---:|---:|
| M1 baseline (serde_json) | 184-193 ms | 1.22-1.24 | 1.37-1.40 |
| After the first speed pass, on main | 160 ms | 1.13 | 1.26 |
| Reader prototype, whole files (431 files without text) | 0.80x the serde path | ~0.99 (projected from 0.88) | ~1.11 (projected) |

- **On main:** serde_json with hand-written visitors (D6), plus the first pass: base64 four
  characters at a time, borrowed keys, inline shape type strings, pooled shape lists, and the
  input checked for UTF-8 once (D12).
- **On branch `json-reader-proto`** (draft PR #5, commit `42f41a6`, not merged): a hand-written
  reader (`parse/reader.rs`, about 800 lines of safe Rust) and ports of everything except text,
  fonts, glyphs and slots (`parse/proto*.rs`), behind the dev-only feature `bench-internals`.
  It gives an identical model on all 431 files it reads and on 132,246 property snippets. A
  differential fuzz target (`fuzz/fuzz_targets/differential.rs`) has run 1.02 million inputs
  clean after one fix. The 16-byte string fast path from gjson.rs is in.
- **Known weak spots:** small files (median 0.90 on the reader, versus 0.75 over 1 MB); files with
  long base64 strings (`issue_1403.json`, 145 embedded JPEGs, is 1.08x slower on the reader);
  text files, which aren't measured yet and were the worst against tlottie (up to 6.5x).

---

## 3. How to measure (every change)

- **A change is kept only if it measures.** Run the old and new builds alternately, at least 3
  rounds, and keep the best time per file. Report the per-file median ratio and the total ratio.
  On this machine run-to-run noise is about ±1.5% on the median, more when the browser or editor
  is busy (load average 4-5). A change under 2% needs several runs to trust.
- **Results must be identical:** the model, warnings and features, compared on every corpus file
  (`reader_proto` does this), plus the differential fuzz target.
- **Tools:**
  - `cargo bench -p lottier-format --bench parse` (divan): self-tracking over time.
  - `cargo bench -p lottier-format --features bench-internals --bench reader_proto` (on the
    prototype branch): equivalence, then serde vs reader on snippets and whole files.
  - The three-way timers (Lottier, rlottie, tlottie) and the A/B script live in
    `reference/parse-compare/`, which is gitignored, so they don't exist in a fresh checkout.
    Task A1 fixes that.
  - Profiling: macOS `sample` on a loop binary, built with LTO off (`CARGO_PROFILE_RELEASE_LTO=false
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`) so functions stay visible; symbols through `c++filt`.
    Count allocations with a counting global allocator in the loop binary.
- **References:** Samsung rlottie built locally in `reference/rlottie` (CMake needs
  `-DCMAKE_POLICY_VERSION_MINIMUM=3.5`), tlottie in `reference/tlottie`. Never workspace
  dependencies (deny.toml forbids git dependencies).

---

## 4. Tasks

Do them roughly in order; A1 first, because every later task needs reproducible numbers.

### Phase A: tooling

- **A1. Reproducible comparison.** Move the three timing programs (same method: files in memory,
  repeat until 30 ms and 5 runs, keep the fastest), the A/B script and the analysis into the
  repository, outside the workspace (for example `tools/parse-compare/`, with its own
  `[workspace]`), building rlottie and tlottie from `reference/`. Or start
  `cargo xtask bench-compare` (planned for M6) with parsing only. Document it in CLAUDE.md
  Commands. Output: the table in §2, regenerated by one command.

### Phase B: switch to the hand-written reader

Planned path, following the prototype result (12-20% faster whole files, identical models). The
first session confirms it with the user (open decision P1) before B4.

- **B1. Port the rest to the reader:** text documents, animators and selectors (`text.rs`),
  fonts, glyphs (`chars`; their shapes reuse the shape reader), slots (the reader hands out the
  raw slice for `p`). Then measure the 99 files left out so far, text files in particular.
- **B2. Errors:** decide messages and offsets (the reader has exact byte offsets; the
  line/column conversion goes away). Make the differential target compare them too, and run the
  malformed-input and limit tests on both paths.
- **B3. Fuzz:** run the differential target for hours with a structured generator (as
  `parse_json` has) and add it to the CI fuzz job. Every crash or disagreement becomes a
  regression test.
- **B4. Swap:** `parse_json` uses the reader. Delete the serde visitors and the
  `bench-internals` prototype scaffolding, and drop `serde` and `serde_json` from
  `lottier-format` (check the fuzz crate and xtask still build). Write ADR 0008 superseding
  ADR 0001, update D6 in planning.md, update CHANGELOG.md if error messages change.

### Phase C: tuning on the reader

Each is a candidate, not a promise; measure, keep or revert, and log it in §6.

- **C1. Long strings and base64:** make `issue_1403.json` at least as fast as on serde_json
  (it is 1.08x slower). Options: a wider safe scan for string runs, decoding base64 straight from
  the input slice without copying it into a `String`, base64 eight characters at a time.
- **C2. Fast paths outside properties:** key dispatch (compare bytes, maybe switch on first byte
  and length), plain values in layer, shape and transform objects.
- **C3. Fixed cost per file:** profile files under 10 KB only: `Ctx::new`, `validate::finish`,
  `FeatureReport`, the first allocations of every arena.
- **C4. Record moves:** `Shape` is 312 bytes and `Layer` 568, copied on each return. Box rarely
  used large variants. **Changes public model types: ask first.**
- **C5. Pre-size arenas** (shapes, points, layers) from the input size.
- **C6. Strings in the model:** every `nm` and `mn` is its own `String` (about 74k per corpus
  pass). A shared string buffer with ranges, like points. **Public model change: ask first.**
- **C7. Allocation count:** 159k allocations per corpus pass on main. Find what is left with the
  counting allocator.

### Phase D: close-out

- **D1. simd-json (option 2):** confirm it does not fit (it needs `std`, a mutable copy of the
  input, and SIMD that wasm32 lacks by default; through serde it keeps the per-value cost), and
  drop it from D6.
- **D2. Final measurement:** run the full three-way comparison twice, update docs/benchmarks.md,
  check the exit criteria in §1 one by one, and record the result here and in planning.md (D13).

---

## 5. Decisions

- **PD1. Skipped values are still validated; no "squash" skip** (proposed 2026-12-25, confirm in
  the next session). Skipping by tracking only quotes and brackets measured no gain and would
  accept malformed JSON inside skipped values (`[1 2]`, `{"a" 1}`, `[1,]`), which serde_json,
  lottie-web and rlottie reject. That is against D9 (strict on structure).

## Open decisions

| # | Question | Recommendation |
|---|---|---|
| P1 | Replace serde_json with the hand-written reader (Phase B)? | Yes. 12-20% faster whole files, exact byte offsets, two fewer dependencies; the cost is owning about 800 lines of fuzzed JSON reader. Confirm before B4. |
| P2 | Public model changes for speed (C4 boxed variants, C6 string buffer)? | Decide per change once it has measured. Nothing outside `lottier-format` uses the model yet, so now is the cheap time. |

---

## 6. Results log

Every attempted change, kept or reverted. Ratios are new/old; below 1 is faster.

| Date | Change | Per-file median | Total | Kept |
|---|---|---:|---:|---|
| 2026-12-24 | base64 decoded four characters at a time | unchanged | 0.75 (largest file 66.9 -> 13.0 ms) | yes (#4) |
| 2026-12-24 | object keys taken from serde_json's borrowed slice | 0.95 | 0.976 | yes (#4) |
| 2026-12-24 | inline string for shape `ty`; pooled shape-list buffers | 0.99 (noise) | 0.972 | yes (#4) |
| 2026-12-25 | input checked for UTF-8 once, `&str` reader (D12) | 0.944 | 0.939 | yes (#4) |
| 2026-12-25 | keyframe-track arrays built in reused buffers | 1.000 | 0.984 (noise) | no |
| 2026-12-25 | JSON-path index updated in place, not pushed and popped | 1.004 | 1.014 | no |
| 2026-12-25 | reader prototype, properties only (snippets) | | 0.74 | prototype |
| 2026-12-25 | reader prototype, whole files (431 files) | 0.88 | 0.80 | prototype |
| 2026-12-25 | (a) 8-byte string scan on every string (gjson.rs idea) | 1.028 | 0.965 | no |
| 2026-12-25 | (a) 8-byte string scan after 16 plain bytes | 1.00 | 0.934 | yes (prototype) |
| 2026-12-25 | (b) squash skip of unknown values | 1.008 | 0.982 (noise) | no (and PD1) |

Don't retry the reverted ones without a new reason: allocation and path bookkeeping are not
where the time goes.

---

## 7. Starting a session

Read CLAUDE.md, this file, planning.md §7 (D6, D9, D12, D13) and docs/benchmarks.md. Check out
or rebase `json-reader-proto` for Phase B work. If `reference/` or `corpus/cache/` is missing,
re-clone the references (CLAUDE.md "Not a port") and run `cargo xtask corpus`. Pick the next
open task in §4, measure as in §3, record the outcome in §4 and §6, and keep the rules from
CLAUDE.md: state any new dependency first, `no_std + alloc`, no `unsafe` outside
`lottier-raster`'s `simd` module, no panics on file data, focused commits, a PR per piece of work.
