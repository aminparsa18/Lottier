# Parse speed and memory: timing programs

Used by `cargo xtask bench-compare` (see `xtask/src/bench.rs`), which builds them outside the
workspace into `target/bench-compare/` and runs them. Don't build them by hand.

| File | Times | Built from |
|---|---|---|
| `lottier-timer.rs` | `lottier_format::parse_json` | the working tree, or a git worktree of an older commit (`--ab`) |
| `tlottie-timer.rs` | `tlottie::Composition::parse` | `reference/tlottie` |
| `rlottie-timer.cpp` | `rlottie::Animation::loadFromData` (cache off) | `reference/rlottie` (CMake, static) |
| `timing.rs` | the method, shared by the two Rust programs | |
| `alloc-count.c` | nothing: counts heap allocations (macOS) | a library loaded into the programs above |

The method (planning-parser.md §3): all files in memory first; per file, repeat until 30 ms and at
least 5 runs, keep the fastest. Each program prints one line per file as it goes,
`path \t bytes \t ok \t best_ns \t runs \t median_ns`, which the xtask reads live. The median
run is used to flag files measured noisily. rlottie-timer.cpp repeats the
method by hand, so change it together with `timing.rs`.

`lottier-timer.rs` only uses `parse_json(&[u8], &LoadOptions)`, so A/B runs can build it against
any commit since M1.

**Memory.** After the timing rounds, bench-compare runs each program once more with `--allocs` and
`alloc-count.c` loaded (`DYLD_INSERT_LIBRARIES`), so the timed runs carry no counting. It replaces
the system's `malloc` family for the whole process, which counts Rust and C++ in the same way. Each
file is parsed once to warm up, then once counted:
`path \t bytes \t ok \t calls \t bytes asked for \t peak bytes \t bytes held by the result`. The
counts are the same every time, so one pass is enough. On other systems the pass is skipped.
