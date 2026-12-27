// Shared by lottier-render.rs and tlottie-render.rs (`#[path] mod timing`). rlottie-render.cpp
// follows the same method by hand: keep them in step.
//
// Input: a list written by `cargo xtask bench-compare --render`, one file per line:
//     path \t width \t height \t frames
// where frames are space-separated and counted from the composition's in-point (D27's three:
// the in-point, the middle and 3/4 of the way, rounded down). Every file is read into memory
// before timing starts.
//
// Per file, two numbers (planning-render.md §1), each the fastest over repeated runs, repeated
// until 30 ms have passed and at least 5 runs:
// - first frame: make a player (or renderer) for the already parsed composition and render the
//   first frame; the player is dropped outside the timed region;
// - steady frame: one player renders every frame once to warm up; then each run renders the
//   frames in turn, and the time per frame is the run's time divided by the number of frames.
// The pixel buffer is the caller's and is not part of either.
//
// Output, one line per file, flushed as it goes (the xtask reads it live):
//     path \t bytes \t ok \t steady_best_ns \t runs \t steady_median_ns \t first_best_ns \t first_median_ns \t alpha
// ok is 0 when the file does not load or a frame fails to render; the numbers are then 0.
// alpha is the sum of the alpha channel of the first frame, rendered before timing: the xtask
// compares it between engines to flag files one of them draws much less of.

use std::io::Write;
use std::time::{Duration, Instant};

pub struct File {
    pub path: String,
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Counted from the in-point.
    pub frames: Vec<f32>,
}

pub fn read_files() -> Vec<File> {
    let list = std::env::args()
        .nth(1)
        .expect("usage: <timer> <render-list.txt>");
    std::fs::read_to_string(&list)
        .unwrap_or_else(|e| panic!("{list}: {e}"))
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| {
            let mut f = l.split('\t');
            let (Some(path), Some(w), Some(h), Some(frames)) =
                (f.next(), f.next(), f.next(), f.next())
            else {
                panic!("{list}: bad line `{l}`");
            };
            File {
                path: path.to_string(),
                bytes: std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}")),
                width: w.parse().expect("width"),
                height: h.parse().expect("height"),
                frames: frames
                    .split(' ')
                    .map(|x| x.parse().expect("frame"))
                    .collect(),
            }
        })
        .collect()
}

/// Repeats `f` until 30 ms have passed and it ran at least 5 times; returns the fastest run, the
/// number of runs and the median run. `f` returns the time it measured itself (so it can leave
/// set-up and drops out). `times` is a buffer reused between files.
pub fn best(
    times: &mut Vec<Duration>,
    mut f: impl FnMut() -> Duration,
) -> (Duration, u32, Duration) {
    times.clear();
    let start = Instant::now();
    while times.len() < 5 || start.elapsed() < Duration::from_millis(30) {
        times.push(f());
    }
    let runs = times.len();
    let mid = runs / 2;
    let (_, median, _) = times.select_nth_unstable(mid);
    let median = *median;
    let best = times.iter().copied().min().unwrap_or(median);
    (best, runs as u32, median)
}

/// Times every file of the list given as the first argument and prints one line each.
/// `render(player, buffer, frame, width, height)` renders one frame (counted from the in-point)
/// into `buffer`, sizing it first, and says whether it succeeded; `alpha(buffer)` sums the alpha
/// channel.
pub fn run<C, P, B: Default>(
    load: impl Fn(&[u8]) -> Option<C>,
    player: impl Fn(&C) -> P,
    mut render: impl FnMut(&mut P, &mut B, f32, u32, u32) -> bool,
    alpha: impl Fn(&B) -> u64,
) {
    let files = read_files();
    let mut out = std::io::stdout().lock();
    let mut times = Vec::with_capacity(1 << 16);
    let mut buf = B::default();
    for file in &files {
        let (w, h) = (file.width, file.height);
        let fail = |out: &mut std::io::StdoutLock| {
            let _ = writeln!(
                out,
                "{}\t{}\t0\t0\t0\t0\t0\t0\t0",
                file.path,
                file.bytes.len()
            );
            let _ = out.flush();
        };
        let Some(comp) = load(&file.bytes) else {
            fail(&mut out);
            continue;
        };
        let Some(&first) = file.frames.first() else {
            fail(&mut out);
            continue;
        };
        // What the first frame draws; then warm up, checking every frame renders.
        let mut p = player(&comp);
        if !render(&mut p, &mut buf, first, w, h) {
            fail(&mut out);
            continue;
        }
        let drawn = alpha(&buf);
        if !file
            .frames
            .iter()
            .all(|&f| render(&mut p, &mut buf, f, w, h))
        {
            fail(&mut out);
            continue;
        }
        let (first_best, _, first_median) = best(&mut times, || {
            let t = Instant::now();
            let mut p = std::hint::black_box(player(&comp));
            render(&mut p, &mut buf, first, w, h);
            let d = t.elapsed();
            drop(p);
            d
        });
        let n = file.frames.len() as u32;
        let (steady_best, runs, steady_median) = best(&mut times, || {
            let t = Instant::now();
            for &f in &file.frames {
                render(&mut p, &mut buf, f, w, h);
            }
            t.elapsed() / n
        });
        let _ = writeln!(
            out,
            "{}\t{}\t1\t{}\t{runs}\t{}\t{}\t{}\t{drawn}",
            file.path,
            file.bytes.len(),
            steady_best.as_nanos(),
            steady_median.as_nanos(),
            first_best.as_nanos(),
            first_median.as_nanos()
        );
        let _ = out.flush();
    }
}
