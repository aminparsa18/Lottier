// Shared by lottier-timer.rs and tlottie-timer.rs (`#[path] mod timing`). rlottie-timer.cpp
// follows the same method by hand: keep them in step.
//
// Method: every file is read into memory before timing starts. Per file, the parse is repeated
// until 30 ms have passed and it ran at least 5 times, and the fastest run is kept. The parsed
// value is dropped outside the timed region.
//
// Output, one line per file, flushed as it goes (the xtask reads it live):
//     path \t bytes \t ok (1 or 0) \t best_ns \t runs \t median_ns
// The median run is there to spot files measured noisily (median far above the fastest).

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

/// Repeats `f` until 30 ms have passed and it ran at least 5 times; returns the fastest run, the
/// number of runs and the median run. `times` is a buffer reused between files.
pub fn best<T>(times: &mut Vec<Duration>, mut f: impl FnMut() -> T) -> (Duration, u32, Duration) {
    times.clear();
    let start = Instant::now();
    while times.len() < 5 || start.elapsed() < Duration::from_millis(30) {
        let t = Instant::now();
        let r = std::hint::black_box(f());
        let d = t.elapsed();
        drop(r);
        times.push(d);
    }
    let runs = times.len();
    let mid = runs / 2;
    let (_, median, _) = times.select_nth_unstable(mid);
    let median = *median;
    let best = times.iter().copied().min().unwrap_or(median);
    (best, runs as u32, median)
}

/// Times `parse` on every file in the list given as the first argument and prints one line each.
pub fn run<T, E>(mut parse: impl FnMut(&[u8]) -> Result<T, E>) {
    let files = read_files();
    let mut out = std::io::stdout().lock();
    let mut times = Vec::with_capacity(1 << 16);
    for (path, bytes) in &files {
        let ok = parse(bytes).is_ok() as u8;
        let (t, runs, median) = best(&mut times, || parse(bytes));
        let _ = writeln!(
            out,
            "{path}\t{}\t{ok}\t{}\t{runs}\t{}",
            bytes.len(),
            t.as_nanos(),
            median.as_nanos()
        );
        let _ = out.flush();
    }
}
