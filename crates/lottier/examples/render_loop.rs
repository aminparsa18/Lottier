//! A loop over corpus files for profiling rendering (planning-render.md A2, §3).
//!
//! ```text
//! cargo run --release -p lottier --example render_loop -- [options] <file.json | list.txt>...
//! ```
//!
//! Inputs are Lottie files, or lists written by `cargo xtask bench-compare --render`
//! (`out/bench-compare/<time>/render-list.txt`: path, width, height and frames counted from the
//! in-point), which render exactly what the benchmark renders. A plain file renders at its aspect
//! ratio with the longer side `--size`, at `--frames` frames spread over one pass.
//!
//! Modes:
//! - (default) **loop**: one player per file, rendering every file's frames in turn until
//!   `--seconds` have passed, so a profiler can attach; then each file's share of the time.
//!   `--sample <out.txt>` runs macOS `sample` on this process for the loop's length.
//! - `--allocs`: per file, the heap allocations of the first frame (a new player) and of a second
//!   and third pass over the frames (steady state: planning.md §3.7 wants none), then the files
//!   that allocate in steady state.
//!
//! For a profile, build without LTO so functions stay visible (planning-render.md §3):
//! `CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
//! CARGO_PROFILE_RELEASE_DEBUG=line-tables-only cargo run --release -p lottier --example
//! render_loop -- --sample out/profile.txt <list>`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    missing_docs
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use lottier::{Composition, PixelFormat, Player, Surface};

// ---------------------------------------------------------------------------------------------
// Counting allocator: counts this thread's allocations while switched on (as tests/alloc.rs).

struct Counting;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static CALLS: Cell<u64> = const { Cell::new(0) };
    static BYTES: Cell<u64> = const { Cell::new(0) };
}

fn note(size: usize) {
    // `try_with`: thread-local storage may be gone while a thread shuts down.
    let _ = COUNTING.try_with(|on| {
        if on.get() {
            let _ = CALLS.try_with(|n| n.set(n.get() + 1));
            let _ = BYTES.try_with(|n| n.set(n.get() + size as u64));
        }
    });
}

// SAFETY: forwards every call to the system allocator unchanged; only counts.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        // SAFETY: the caller's contract is passed on unchanged.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: as above.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        // SAFETY: as above.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note(new_size);
        // SAFETY: as above.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// Calls and bytes allocated by `f` on this thread.
fn count<T>(f: impl FnOnce() -> T) -> (T, u64, u64) {
    CALLS.with(|n| n.set(0));
    BYTES.with(|n| n.set(0));
    COUNTING.with(|on| on.set(true));
    let r = f();
    COUNTING.with(|on| on.set(false));
    (r, CALLS.with(Cell::get), BYTES.with(Cell::get))
}

// ---------------------------------------------------------------------------------------------

const HELP: &str = "\
usage: render_loop [options] <file.json | list.txt>...

  --seconds <s>   loop length (default 10)
  --size <px>     longer side for plain files (default 512)
  --frames <n>    frames per plain file, spread over one pass (default 3: D27's 0, 1/2, 3/4)
  --sample <out>  run macOS `sample` on the loop, writing to <out>
  --allocs        count allocations instead of looping";

struct Job {
    path: String,
    width: u32,
    height: u32,
    /// Absolute frames.
    frames: Vec<f32>,
    player: Player,
    /// Time spent rendering this file in the loop.
    spent: Duration,
}

struct Options {
    seconds: f64,
    size: u32,
    frames: usize,
    sample: Option<String>,
    allocs: bool,
    inputs: Vec<String>,
}

fn options() -> Result<Options, String> {
    let mut o = Options {
        seconds: 10.0,
        size: 512,
        frames: 3,
        sample: None,
        allocs: false,
        inputs: Vec::new(),
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("`{a}` needs a value"));
        match a.as_str() {
            "--seconds" => o.seconds = value()?.parse().map_err(|_| "bad --seconds")?,
            "--size" => o.size = value()?.parse().map_err(|_| "bad --size")?,
            "--frames" => o.frames = value()?.parse().map_err(|_| "bad --frames")?,
            "--sample" => o.sample = Some(value()?),
            "--allocs" => o.allocs = true,
            "-h" | "--help" => return Err(HELP.into()),
            s if s.starts_with("--") => return Err(format!("unknown option `{s}`\n\n{HELP}")),
            _ => o.inputs.push(a),
        }
    }
    if o.inputs.is_empty() {
        return Err(HELP.into());
    }
    o.frames = o.frames.max(1);
    o.size = o.size.max(1);
    Ok(o)
}

/// Loads one file; `size` and `frames` (from the in-point) come from a list, or are chosen.
fn job(path: &str, listed: Option<(u32, u32, Vec<f32>)>, o: &Options) -> Result<Job, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let comp = Composition::from_slice(&bytes).map_err(|e| format!("{path}: {e}"))?;
    let (ip, op) = (comp.in_point(), comp.out_point());
    let (width, height, frames) = match listed {
        Some((w, h, f)) => (w, h, f.iter().map(|x| ip + x).collect()),
        None => {
            let (w, h) = (comp.width().max(1), comp.height().max(1));
            let scale = f64::from(o.size) / f64::from(w.max(h));
            let side = |v: u32| ((f64::from(v) * scale).round() as u32).max(1);
            let span = (op - ip).max(0.0);
            let mut frames: Vec<f32> = Vec::new();
            let points: Vec<f32> = if o.frames == 3 {
                vec![0.0, 0.5, 0.75]
            } else {
                (0..o.frames).map(|k| k as f32 / o.frames as f32).collect()
            };
            for k in points {
                let f = ip + (span * k).floor();
                if !frames.contains(&f) {
                    frames.push(f);
                }
            }
            (side(w), side(h), frames)
        }
    };
    Ok(Job {
        path: path.to_string(),
        width,
        height,
        frames,
        player: Player::new(comp),
        spent: Duration::ZERO,
    })
}

fn jobs(o: &Options) -> Result<Vec<Job>, String> {
    let mut out = Vec::new();
    for input in &o.inputs {
        if !input.ends_with(".txt") {
            out.push(job(input, None, o)?);
            continue;
        }
        let text = std::fs::read_to_string(input).map_err(|e| format!("{input}: {e}"))?;
        for line in text.lines().filter(|l| !l.is_empty()) {
            let f: Vec<&str> = line.split('\t').collect();
            let [path, w, h, frames] = f[..] else {
                return Err(format!("{input}: bad line `{line}`"));
            };
            let parse = |s: &str| s.parse().map_err(|_| format!("{input}: bad line `{line}`"));
            let frames = frames
                .split(' ')
                .map(|x| {
                    x.parse::<f32>()
                        .map_err(|_| format!("{input}: bad frame `{x}`"))
                })
                .collect::<Result<_, _>>()?;
            match job(path, Some((parse(w)?, parse(h)?, frames)), o) {
                Ok(j) => out.push(j),
                // A file Lottier rejects: the benchmark leaves it out too.
                Err(e) => eprintln!("skipped: {e}"),
            }
        }
    }
    Ok(out)
}

fn render(player: &mut Player, pixels: &mut Vec<u8>, frame: f32, w: u32, h: u32) {
    pixels.resize(w as usize * h as usize * 4, 0);
    let mut surface =
        Surface::new(pixels, w, h, w as usize * 4, PixelFormat::Bgra8Premul).expect("surface");
    player.render(frame, &mut surface).expect("render");
}

fn main() -> ExitCode {
    let o = match options() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let mut jobs = match jobs(&o) {
        Ok(j) => j,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    if o.allocs {
        allocs(&mut jobs);
    } else {
        looping(&mut jobs, &o);
    }
    ExitCode::SUCCESS
}

/// Renders every file's frames in turn until the time is up, then each file's share.
fn looping(jobs: &mut [Job], o: &Options) {
    let mut pixels = Vec::new();
    // Warm up: every player renders its frames once.
    for j in jobs.iter_mut() {
        for &f in &j.frames {
            render(&mut j.player, &mut pixels, f, j.width, j.height);
        }
    }
    let length = Duration::from_secs_f64(o.seconds.max(0.1));
    let mut sampler = o.sample.as_ref().map(|out| {
        let secs = length.as_secs().max(1).to_string();
        std::process::Command::new("sample")
            .args([&std::process::id().to_string(), &secs, "-file", out])
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("run `sample` (macOS)")
    });
    let start = Instant::now();
    let mut passes = 0u64;
    while start.elapsed() < length {
        for j in jobs.iter_mut() {
            let t = Instant::now();
            for &f in &j.frames {
                render(&mut j.player, &mut pixels, f, j.width, j.height);
            }
            j.spent += t.elapsed();
        }
        passes += 1;
    }
    let total: Duration = jobs.iter().map(|j| j.spent).sum();
    let frames: usize = jobs.iter().map(|j| j.frames.len()).sum();
    println!(
        "{} files, {passes} passes of {frames} frames in {:.1} s: {:.3} ms per pass",
        jobs.len(),
        total.as_secs_f64(),
        total.as_secs_f64() * 1e3 / passes.max(1) as f64
    );
    let mut by_time: Vec<&Job> = jobs.iter().collect();
    by_time.sort_by_key(|j| std::cmp::Reverse(j.spent));
    println!("\nshare of the time, per frame:");
    for j in by_time.iter().take(25) {
        println!(
            "{:6.2}%  {:8.3} ms  {}",
            100.0 * j.spent.as_secs_f64() / total.as_secs_f64().max(1e-9),
            j.spent.as_secs_f64() * 1e3 / (passes.max(1) * j.frames.len() as u64) as f64,
            j.path
        );
    }
    if let Some(s) = &mut sampler {
        let _ = s.wait();
        if let Some(out) = &o.sample {
            println!("\nprofile: {out} (its \"Sort by top of stack\" section lists self time)");
        }
    }
}

/// Allocations of the first frame and of a second pass, per file.
fn allocs(jobs: &mut [Job]) {
    let mut pixels = Vec::new();
    println!("first calls\tfirst KB\tpass 2 calls\tpass 3 calls\tfile");
    let (mut first_calls, mut first_bytes) = (0u64, 0u64);
    let mut steady = Vec::new();
    for j in jobs.iter_mut() {
        let (w, h) = (j.width, j.height);
        let first = j.frames[0];
        // Size the buffer first: it belongs to the caller.
        pixels.resize(w as usize * h as usize * 4, 0);
        let comp = j.player.composition().clone();
        let ((), calls, bytes) = count(|| {
            let mut p = Player::new(comp);
            render(&mut p, &mut pixels, first, w, h);
            j.player = p;
        });
        for &f in &j.frames {
            render(&mut j.player, &mut pixels, f, w, h);
        }
        let mut pass = || {
            count(|| {
                for &f in &j.frames {
                    render(&mut j.player, &mut pixels, f, w, h);
                }
            })
            .1
        };
        // Two passes: allocations in the second only are a late warm-up, in both a leak.
        let (second, third) = (pass(), pass());
        println!(
            "{calls}\t{:.1}\t{second}\t{third}\t{}",
            bytes as f64 / 1e3,
            j.path
        );
        first_calls += calls;
        first_bytes += bytes;
        if second + third > 0 {
            steady.push((second, third, j.path.clone()));
        }
    }
    println!(
        "\n{} files; first frames: {first_calls} allocations, {:.1} MB in all",
        jobs.len(),
        first_bytes as f64 / 1e6
    );
    if steady.is_empty() {
        println!("no file allocates in steady state");
    } else {
        steady.sort_by(|a, b| b.cmp(a));
        println!(
            "{} files allocate in steady state (pass 2, pass 3):",
            steady.len()
        );
        for (a, b, p) in steady.iter().take(25) {
            println!("  {a}\t{b}\t{p}");
        }
    }
}
