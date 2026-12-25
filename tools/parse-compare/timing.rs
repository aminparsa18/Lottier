// Shared by lottier-timer.rs and tlottie-timer.rs (`#[path] mod timing`). rlottie-timer.cpp
// follows the same method by hand: keep them in step.
//
// Method: every file is read into memory before timing starts. Per file, the parse is repeated
// until 30 ms have passed and it ran at least 5 times, and the fastest run is kept. The parsed
// value is dropped outside the timed region.
//
// Output, one line per file, flushed as it goes (the xtask reads it live):
//     path \t bytes \t ok (1 or 0) \t best_ns \t runs

use std::io::Write;
use std::time::{Duration, Instant};

pub fn read_files() -> Vec<(String, Vec<u8>)> {
    let list = std::env::args().nth(1).expect("usage: <timer> <file-list.txt>");
    std::fs::read_to_string(&list)
        .unwrap_or_else(|e| panic!("{list}: {e}"))
        .lines()
        .filter(|l| !l.is_empty())
        .map(|p| (p.to_string(), std::fs::read(p).unwrap_or_else(|e| panic!("{p}: {e}"))))
        .collect()
}

/// Repeats `f` until 30 ms have passed and it ran at least 5 times; returns the fastest run.
pub fn best<T>(mut f: impl FnMut() -> T) -> (Duration, u32) {
    let start = Instant::now();
    let mut best = Duration::MAX;
    let mut runs = 0u32;
    while runs < 5 || start.elapsed() < Duration::from_millis(30) {
        let t = Instant::now();
        let r = std::hint::black_box(f());
        let d = t.elapsed();
        drop(r);
        best = best.min(d);
        runs += 1;
    }
    (best, runs)
}

/// Times `parse` on every file in the list given as the first argument and prints one line each.
pub fn run<T, E>(mut parse: impl FnMut(&[u8]) -> Result<T, E>) {
    let files = read_files();
    let mut out = std::io::stdout().lock();
    for (path, bytes) in &files {
        let ok = parse(bytes).is_ok() as u8;
        let (t, runs) = best(|| parse(bytes));
        let _ = writeln!(out, "{path}\t{}\t{ok}\t{}\t{runs}", bytes.len(), t.as_nanos());
        let _ = out.flush();
    }
}
