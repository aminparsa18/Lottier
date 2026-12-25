# Parse-speed timing programs

Used by `cargo xtask bench-compare` (see `xtask/src/bench.rs`), which builds them outside the
workspace into `target/bench-compare/` and runs them. Don't build them by hand.

| File | Times | Built from |
|---|---|---|
| `lottier-timer.rs` | `lottier_format::parse_json` | the working tree, or a git worktree of an older commit (`--ab`) |
| `tlottie-timer.rs` | `tlottie::Composition::parse` | `reference/tlottie` |
| `rlottie-timer.cpp` | `rlottie::Animation::loadFromData` (cache off) | `reference/rlottie` (CMake, static) |
| `timing.rs` | the method, shared by the two Rust programs | |

The method (planning-parser.md §3): all files in memory first; per file, repeat until 30 ms and at
least 5 runs, keep the fastest. Each program prints one line per file as it goes,
`path \t bytes \t ok \t best_ns \t runs \t median_ns`, which the xtask reads live. The median
run is used to flag files measured noisily. rlottie-timer.cpp repeats the
method by hand, so change it together with `timing.rs`.

`lottier-timer.rs` only uses `parse_json(&[u8], &LoadOptions)`, so A/B runs can build it against
any commit since M1.
