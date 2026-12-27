//! Live view of a `bench-compare` run.
//!
//! The runner keeps a [`State`] and renders it to a text frame (with ANSI colours) a few times a
//! second. The frame goes to `out/bench-compare/live.txt` (written atomically), is drawn in place
//! when stderr is a terminal, and `cargo xtask bench-watch` follows the file from any other
//! terminal. That keeps the viewer cheap: it reads one small file twice a second, so it costs far
//! less than a browser tab and does not disturb the timings.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{IsTerminal, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

use crate::stats::{self, Interval, Verdict};

/// One file's best time for one engine, over the rounds so far.
#[derive(Clone, Copy)]
pub struct Sample {
    pub bytes: u64,
    pub ok: bool,
    /// Fastest run.
    pub ns: u64,
    /// Median run in the round that gave the fastest.
    pub median_ns: u64,
    /// The slowest round's fastest run.
    pub round_worst: u64,
}

impl Sample {
    /// Folds in one more round's result for the same file.
    pub fn merge(&mut self, round: Sample) {
        self.round_worst = self.round_worst.max(round.ns);
        if round.ns < self.ns {
            self.ns = round.ns;
            self.median_ns = round.median_ns;
        }
    }
}

/// Heap use of one parse of one file (tools/parse-compare/alloc-count.c).
#[derive(Clone, Copy)]
pub struct Memory {
    /// Calls that allocate or resize.
    pub calls: u64,
    /// Bytes asked for in those calls.
    pub asked: u64,
    /// The most in use at once.
    pub peak: u64,
    /// In use once parsing is done: the result.
    pub held: u64,
}

/// What the run is doing now.
pub enum Phase {
    Building(String),
    Timing,
    /// Counting the allocations of an engine, after the timing.
    Counting(String),
    Done,
    Failed(String),
}

/// The engine being timed now.
pub struct Current {
    pub col: usize,
    pub round: usize,
    pub done: usize,
    pub file: String,
    pub started: Instant,
    pub total_ns: u64,
}

/// Everything the frame shows.
pub struct State {
    pub title: String,
    pub info: Vec<String>,
    /// Engine labels. `subject` is the one the others are compared with (its time on top).
    pub columns: Vec<String>,
    pub subject: usize,
    pub rounds: usize,
    pub files: Vec<String>,
    pub corpus_root: String,
    pub phase: Phase,
    pub passes_done: usize,
    /// `[round][col]`: total of that pass over the files the engine loaded.
    pub pass_totals: Vec<Vec<Option<u64>>>,
    /// Duration of each engine's last finished pass, for the time estimate.
    pub pass_time: Vec<Option<Duration>>,
    /// Best time per file and engine over all rounds so far.
    pub best: Vec<BTreeMap<String, Sample>>,
    /// `[round][col]`: each pass's fastest time per file it loaded.
    pub per_round: Vec<Vec<BTreeMap<String, u64>>>,
    /// `[col]`: heap use per file it loaded; empty where it was not counted.
    pub memory: Vec<BTreeMap<String, Memory>>,
    /// What is timed: "parse" or "render".
    pub what: &'static str,
    /// Rendering only: `[col]`, the first-frame time per file (`best` holds the steady frame).
    pub first: Vec<BTreeMap<String, Sample>>,
    /// Rendering only: `[col]`, the sum of the first frame's alpha per file it rendered.
    pub drawn: Vec<BTreeMap<String, u64>>,
    /// `[col]`: files its timer hung on (no output for a minute), skipped.
    pub timed_out: Vec<std::collections::BTreeSet<String>>,
    /// The groups files are compared in: by size for parsing ([`BUCKETS`]), by feature for
    /// rendering (`bucket_of`).
    pub buckets: Vec<String>,
    /// Rendering only: the buckets of each file, one bit per entry of `buckets`.
    pub bucket_of: BTreeMap<String, u32>,
    pub current: Option<Current>,
    pub log: Vec<String>,
    pub started: Instant,
    pub system: System,
    pub report: Option<PathBuf>,
}

impl State {
    pub fn new(title: String, columns: Vec<String>, subject: usize, rounds: usize) -> State {
        let n = columns.len();
        State {
            title,
            info: Vec::new(),
            columns,
            subject,
            rounds,
            files: Vec::new(),
            corpus_root: String::new(),
            phase: Phase::Building(String::new()),
            passes_done: 0,
            pass_totals: vec![vec![None; n]; rounds],
            pass_time: vec![None; n],
            best: vec![BTreeMap::new(); n],
            per_round: vec![vec![BTreeMap::new(); n]; rounds],
            memory: vec![BTreeMap::new(); n],
            what: "parse",
            first: vec![BTreeMap::new(); n],
            drawn: vec![BTreeMap::new(); n],
            timed_out: vec![Default::default(); n],
            buckets: BUCKETS.iter().map(|b| b.0.to_string()).collect(),
            bucket_of: BTreeMap::new(),
            current: None,
            log: Vec::new(),
            started: Instant::now(),
            system: System::default(),
            report: None,
        }
    }

    /// Whether a file of `bytes` bytes at `path` is in bucket `b`.
    pub fn in_bucket(&self, b: usize, path: &str, bytes: u64) -> bool {
        if self.bucket_of.is_empty() {
            BUCKETS
                .get(b)
                .is_some_and(|&(_, lo, hi)| (lo..hi).contains(&bytes))
        } else {
            self.bucket_of
                .get(path)
                .is_some_and(|m| b < 32 && m & (1 << b) != 0)
        }
    }

    /// Shortens a corpus path for display.
    pub fn short<'a>(&self, path: &'a str) -> &'a str {
        let p = path
            .strip_prefix(&self.corpus_root)
            .or_else(|| path.strip_prefix("corpus/"))
            .unwrap_or(path);
        p.strip_prefix("cache/")
            .or_else(|| p.strip_prefix("files/"))
            .unwrap_or(p)
    }
}

// ---------------------------------------------------------------------------------------------
// Analysis, shared by the live frame and the final report.

/// The size buckets of planning-parser.md §1.
pub const BUCKETS: [(&str, u64, u64); 4] = [
    ("under 10 KB", 0, 10_000),
    ("10-100 KB", 10_000, 100_000),
    ("100 KB-1 MB", 100_000, 1_000_000),
    ("1 MB and over", 1_000_000, u64::MAX),
];

/// The subject against one other engine, on the files both load.
pub struct Versus {
    pub col: usize,
    pub n: usize,
    pub median: f64,
    pub p10: f64,
    pub p90: f64,
    pub min: f64,
    pub max: f64,
    pub slower: usize,
    /// Per bucket: files and median ratio.
    pub buckets: Vec<(usize, Option<f64>)>,
    /// Highest ratios first: (path, ratio).
    pub worst: Vec<(String, f64)>,
    /// Total ratio over the same files.
    pub total: f64,
    /// 95% intervals of the median and the total ratio, files and rounds combined (see
    /// `stats`). Only when asked for: the bootstrap takes a moment.
    pub ci: Option<(Interval, Interval)>,
    /// Median ratio within each finished round, from that round's passes alone.
    pub round_medians: Vec<f64>,
    /// Every per-file ratio, sorted.
    pub ratios: Vec<f64>,
}

impl Versus {
    pub fn verdict(&self) -> Option<Verdict> {
        self.ci.map(|(m, _)| Verdict::of(m))
    }
}

/// Totals over the files every engine with data loads, and the subject against each other one.
pub struct Summary {
    pub common: Vec<String>,
    pub common_bytes: u64,
    /// Per column, total over `common`; `None` for an engine with no data yet.
    pub totals: Vec<Option<u64>>,
    pub versus: Vec<Versus>,
    /// Per column, noisy files: (path, median/fastest, rounds' spread), worst first.
    pub noisy: Vec<Vec<(String, f64, f64)>>,
}

pub fn median(sorted: &[f64]) -> Option<f64> {
    let n = sorted.len();
    if n == 0 {
        return None;
    }
    let hi = *sorted.get(n / 2)?;
    if n % 2 == 1 {
        Some(hi)
    } else {
        Some((sorted.get(n / 2 - 1)? + hi) / 2.0)
    }
}

/// The median of `f` over the files in `files`, for column `col`; `None` if it was not counted.
pub fn memory_median(
    state: &State,
    col: usize,
    files: &[String],
    f: impl Fn(&Memory) -> u64,
) -> Option<f64> {
    let counted = state.memory.get(col)?;
    let mut v: Vec<f64> = files
        .iter()
        .filter_map(|p| Some(f(counted.get(p)?) as f64))
        .collect();
    v.sort_by(f64::total_cmp);
    median(&v)
}

/// Rendering: the sum of an engine's first-frame times over `files`, if it has them all.
pub fn first_total(state: &State, col: usize, files: &[String]) -> Option<u64> {
    let first = state.first.get(col)?;
    files
        .iter()
        .map(|p| first.get(p).filter(|x| x.ok).map(|x| x.ns))
        .sum()
}

/// The sum of `f` over the files in `files`, for column `col`; `None` if it was not counted.
pub fn memory_total(
    state: &State,
    col: usize,
    files: &[String],
    f: impl Fn(&Memory) -> u64,
) -> Option<u64> {
    let counted = state.memory.get(col).filter(|m| !m.is_empty())?;
    Some(files.iter().filter_map(|p| counted.get(p)).map(f).sum())
}

fn quantile(sorted: &[f64], q: f64) -> f64 {
    let i = ((sorted.len().saturating_sub(1)) as f64 * q) as usize;
    sorted.get(i).copied().unwrap_or(f64::NAN)
}

/// Summarizes the results so far; `with_ci` adds the bootstrap intervals.
pub fn summarize(state: &State, with_ci: bool) -> Summary {
    let with_data: Vec<usize> = (0..state.columns.len())
        .filter(|&c| state.best.get(c).is_some_and(|b| !b.is_empty()))
        .collect();
    let ok = |c: usize, p: &str| -> Option<Sample> {
        state
            .best
            .get(c)
            .and_then(|b| b.get(p))
            .copied()
            .filter(|s| s.ok)
    };
    let common: Vec<String> = state
        .files
        .iter()
        .filter(|p| !with_data.is_empty() && with_data.iter().all(|&c| ok(c, p).is_some()))
        .cloned()
        .collect();
    let common_bytes = common
        .iter()
        .filter_map(|p| ok(*with_data.first()?, p))
        .map(|s| s.bytes)
        .sum();
    let totals = (0..state.columns.len())
        .map(|c| {
            with_data
                .contains(&c)
                .then(|| common.iter().filter_map(|p| ok(c, p)).map(|s| s.ns).sum())
        })
        .collect();
    let mut versus = Vec::new();
    for &c in &with_data {
        if c == state.subject || !with_data.contains(&state.subject) {
            continue;
        }
        // On the files every engine loads, as planning-parser.md §1 measures.
        let ns: Vec<(u64, u64)> = common
            .iter()
            .filter_map(|p| Some((ok(state.subject, p)?.ns, ok(c, p)?.ns)))
            .filter(|&(_, o)| o > 0)
            .collect();
        let mut pairs: Vec<(String, u64, f64)> = common
            .iter()
            .filter_map(|p| {
                let s = ok(state.subject, p)?;
                let o = ok(c, p)?;
                (o.ns > 0).then(|| (p.clone(), s.bytes, s.ns as f64 / o.ns as f64))
            })
            .collect();
        if pairs.is_empty() {
            continue;
        }
        let total = ns.iter().map(|x| x.0).sum::<u64>() as f64
            / ns.iter().map(|x| x.1).sum::<u64>().max(1) as f64;
        // A round counts once both passes in it are done.
        let per_round: Vec<(f64, f64)> = state
            .per_round
            .iter()
            .enumerate()
            .filter(|(r, _)| {
                state.pass_totals.get(*r).is_some_and(|row| {
                    row.get(c).is_some_and(Option::is_some)
                        && row.get(state.subject).is_some_and(Option::is_some)
                })
            })
            .filter_map(|(_, row)| {
                let (a, b) = (row.get(state.subject)?, row.get(c)?);
                let pairs: Vec<(u64, u64)> = common
                    .iter()
                    .filter_map(|p| Some((*a.get(p)?, (*b.get(p)?).max(1))))
                    .collect();
                let mut r: Vec<f64> = pairs.iter().map(|&(x, y)| x as f64 / y as f64).collect();
                r.sort_by(f64::total_cmp);
                let total = pairs.iter().map(|x| x.0).sum::<u64>() as f64
                    / pairs.iter().map(|x| x.1).sum::<u64>().max(1) as f64;
                Some((median(&r)?, total))
            })
            .collect();
        let round_medians: Vec<f64> = per_round.iter().map(|x| x.0).collect();
        let round_totals: Vec<f64> = per_round.iter().map(|x| x.1).collect();
        let mut r: Vec<f64> = pairs.iter().map(|x| x.2).collect();
        r.sort_by(f64::total_cmp);
        let med = median(&r).unwrap_or(f64::NAN);
        let ci = if with_ci { stats::bootstrap(&ns) } else { None }.map(|(m, t)| {
            (
                stats::combine(med, m, &round_medians),
                stats::combine(total, t, &round_totals),
            )
        });
        let buckets = (0..state.buckets.len())
            .map(|k| {
                let mut b: Vec<f64> = pairs
                    .iter()
                    .filter(|x| state.in_bucket(k, &x.0, x.1))
                    .map(|x| x.2)
                    .collect();
                b.sort_by(f64::total_cmp);
                (b.len(), median(&b))
            })
            .collect();
        pairs.sort_by(|a, b| b.2.total_cmp(&a.2));
        versus.push(Versus {
            col: c,
            n: r.len(),
            median: med,
            p10: quantile(&r, 0.1),
            p90: quantile(&r, 0.9),
            min: r.first().copied().unwrap_or(f64::NAN),
            max: r.last().copied().unwrap_or(f64::NAN),
            slower: r.iter().filter(|&&x| x > 1.0).count(),
            buckets,
            worst: pairs.into_iter().take(8).map(|x| (x.0, x.2)).collect(),
            total,
            ci,
            round_medians,
            ratios: r,
        });
    }
    let noisy = state
        .best
        .iter()
        .map(|best| {
            let mut v: Vec<(String, f64, f64)> = state
                .files
                .iter()
                .filter_map(|p| {
                    let (spread, rounds) = stats::noise(best.get(p)?)?;
                    Some((p.clone(), spread, rounds))
                })
                .collect();
            v.sort_by(|a, b| (b.1.max(b.2)).total_cmp(&a.1.max(a.2)));
            v
        })
        .collect();
    Summary {
        common,
        common_bytes,
        totals,
        versus,
        noisy,
    }
}

// ---------------------------------------------------------------------------------------------
// Rendering.

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const RED: &str = "\x1b[31m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const CYAN: &str = "\x1b[36m";

pub fn ms(ns: u64) -> String {
    let ms = ns as f64 / 1e6;
    // Two decimals below 10 ms (single frames), one above (totals).
    if ms < 10.0 {
        format!("{ms:.2} ms")
    } else {
        format!("{ms:.1} ms")
    }
}

pub fn clock(d: Duration) -> String {
    let s = d.as_secs();
    format!("{}:{:02}", s / 60, s % 60)
}

fn ratio(r: f64) -> String {
    let colour = if r <= 1.0 { GREEN } else { RED };
    format!("{colour}{r:>7.3}{RESET}")
}

/// Upper edges of the histogram bins for per-file ratios; one more bin above the last edge.
/// Finer near 1, where A/B results land.
pub const HIST_EDGES: [f64; 14] = [
    0.5, 0.67, 0.8, 0.9, 0.95, 0.98, 1.0, 1.02, 1.05, 1.1, 1.25, 1.5, 2.0, 3.0,
];

/// Files per bin (`HIST_EDGES.len() + 1` bins; a ratio equal to an edge goes in the bin above).
pub fn histogram(ratios: &[f64]) -> Vec<usize> {
    let mut bins = vec![0; HIST_EDGES.len() + 1];
    for &r in ratios {
        let i = HIST_EDGES.iter().take_while(|&&e| r >= e).count();
        if let Some(b) = bins.get_mut(i) {
            *b += 1;
        }
    }
    bins
}

/// Label of bin `i`, for example `0.90-0.95`, `< 0.50` or `>= 3.00`.
pub fn bin_label(i: usize) -> String {
    match (
        i.checked_sub(1).and_then(|j| HIST_EDGES.get(j)),
        HIST_EDGES.get(i),
    ) {
        (None, Some(hi)) => format!("< {hi:.2}"),
        (Some(lo), Some(hi)) => format!("{lo:.2}-{hi:.2}"),
        (Some(lo), None) => format!(">= {lo:.2}"),
        (None, None) => String::new(),
    }
}

/// Width of one bin in the sparkline.
const CELL: usize = 3;

/// One line: a block per bin, height by count, green below 1 and red above.
fn sparkline(ratios: &[f64]) -> String {
    const LEVELS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let bins = histogram(ratios);
    let max = bins.iter().copied().max().unwrap_or(0).max(1);
    let below_one = HIST_EDGES.iter().take_while(|&&e| e <= 1.0).count();
    let mut out = String::new();
    for (i, &n) in bins.iter().enumerate() {
        // Any file at all shows at least the lowest block.
        let level = if n == 0 {
            0
        } else {
            (n * 8).div_ceil(max).clamp(1, 8)
        };
        let ch = LEVELS.get(level).copied().unwrap_or(' ');
        let colour = if i < below_one { GREEN } else { RED };
        let _ = write!(
            out,
            "{colour}{}{RESET}",
            ch.to_string().repeat(CELL - 1) + " "
        );
    }
    out
}

/// The axis under the sparklines: a few bin edges at their positions.
fn sparkline_axis() -> String {
    let width = (HIST_EDGES.len() + 1) * CELL;
    let mut line = vec![' '; width + 4];
    for (i, e) in HIST_EDGES.iter().enumerate() {
        if ![0.5, 0.8, 1.0, 1.25, 2.0].contains(e) {
            continue;
        }
        // Edge i sits between bin i and bin i + 1.
        let at = (i + 1) * CELL - 1;
        let label = if *e == 1.0 {
            "1".to_string()
        } else {
            format!("{e}")
        };
        for (k, ch) in label.chars().enumerate() {
            if let Some(slot) = line.get_mut((at + k).saturating_sub(label.len() / 2)) {
                *slot = ch;
            }
        }
    }
    line.into_iter().collect::<String>().trim_end().to_string()
}

fn verdict_cell(v: Option<Verdict>) -> String {
    match v {
        Some(Verdict::Faster) => format!("{GREEN}{:>12}{RESET}", "faster"),
        Some(Verdict::Slower) => format!("{RED}{:>12}{RESET}", "slower"),
        Some(Verdict::Inconclusive) => format!("{YELLOW}{:>12}{RESET}", "within noise"),
        None => format!("{:>12}", ""),
    }
}

fn bar(fraction: f64, width: usize) -> String {
    let filled = ((fraction.clamp(0.0, 1.0)) * width as f64).round() as usize;
    format!(
        "{CYAN}{}{DIM}{}{RESET}",
        "█".repeat(filled),
        "░".repeat(width - filled.min(width))
    )
}

fn eta(state: &State) -> Option<Duration> {
    let cur = state.current.as_ref()?;
    let total_passes = state.rounds * state.columns.len();
    let files = state.files.len().max(1) as f64;
    let frac_cur = cur.done as f64 / files;
    // Remaining passes after the current one, each estimated from that engine's last pass (or
    // the current engine's pace when an engine hasn't run yet).
    let pace = cur.started.elapsed().as_secs_f64() / frac_cur.max(0.02);
    let per = |c: usize| {
        state
            .pass_time
            .get(c)
            .copied()
            .flatten()
            .map_or(pace, |d| d.as_secs_f64())
    };
    let mut rest = per(cur.col) * (1.0 - frac_cur);
    let order_left = total_passes.saturating_sub(state.passes_done + 1);
    let n = state.columns.len().max(1);
    for k in 0..order_left {
        rest += per((cur.col + 1 + k) % n);
    }
    Some(Duration::from_secs_f64(rest.max(0.0)))
}

/// Renders the frame. The first line is `#status <running|done|failed>` for `bench-watch`.
pub fn render(state: &State) -> String {
    let mut f = String::new();
    let (status, badge) = match &state.phase {
        Phase::Done => ("done", format!("{GREEN}● done{RESET}")),
        Phase::Failed(_) => ("failed", format!("{RED}● failed{RESET}")),
        _ => ("running", format!("{YELLOW}● running{RESET}")),
    };
    let _ = writeln!(f, "#status {status}");
    let _ = writeln!(
        f,
        " {BOLD}Lottier {} benchmark{RESET} · {}   {badge}",
        state.what, state.title
    );
    for line in &state.info {
        let _ = writeln!(f, " {DIM}{line}{RESET}");
    }
    let mut times = format!("elapsed {}", clock(state.started.elapsed()));
    if let Some(e) = eta(state) {
        let _ = write!(times, " · about {} left", clock(e));
    }
    let _ = writeln!(f, " {DIM}{times}{RESET}\n");

    match &state.phase {
        Phase::Building(what) => {
            let _ = writeln!(f, " {CYAN}▸{RESET} building {what}…\n");
        }
        Phase::Counting(what) => {
            let _ = writeln!(f, " {CYAN}▸{RESET} counting the allocations of {what}…\n");
        }
        Phase::Timing => {
            if let Some(cur) = &state.current {
                let n = state.files.len().max(1);
                let name = state.columns.get(cur.col).map_or("", String::as_str);
                let frac = cur.done as f64 / n as f64;
                let _ = writeln!(
                    f,
                    " {CYAN}▸{RESET} round {}/{} · {BOLD}{name}{RESET}  {}  {}/{}  {:.0}%",
                    cur.round + 1,
                    state.rounds,
                    bar(frac, 28),
                    cur.done,
                    n,
                    frac * 100.0
                );
                let _ = writeln!(f, "   {DIM}{}{RESET}\n", state.short(&cur.file));
            }
        }
        Phase::Done => {
            if let Some(r) = &state.report {
                let _ = writeln!(f, " {GREEN}finished{RESET}: report in {}\n", r.display());
            }
        }
        Phase::Failed(e) => {
            let _ = writeln!(f, " {RED}failed{RESET}: {e}\n");
        }
    }

    let sys = &state.system;
    let load_colour = match sys.load.first() {
        Some(&l) if l >= 4.0 => RED,
        Some(&l) if l >= 2.0 => YELLOW,
        _ => GREEN,
    };
    let load: Vec<String> = sys.load.iter().map(|l| format!("{l:.2}")).collect();
    let _ = write!(f, " machine   load {load_colour}{}{RESET}", load.join(" "));
    if sys.load.first().is_some_and(|&l| l >= 2.0) {
        let _ = write!(f, "  {load_colour}busy: expect noise{RESET}");
    }
    let _ = writeln!(f);
    if !sys.top.is_empty() {
        let _ = writeln!(f, "           {DIM}top cpu: {}{RESET}", sys.top.join(", "));
    }
    let _ = writeln!(f);

    // Pass totals per round.
    let w = 11;
    let _ = write!(f, " {DIM}pass totals{RESET}       ");
    for c in &state.columns {
        let _ = write!(f, "{c:>w$}");
    }
    let _ = writeln!(f);
    for (r, row) in state.pass_totals.iter().enumerate() {
        let _ = write!(f, "   round {:<10}", r + 1);
        for (c, t) in row.iter().enumerate() {
            let cell = match (t, &state.current) {
                (Some(t), _) => ms(*t),
                (None, Some(cur)) if cur.round == r && cur.col == c => {
                    format!("{}…", ms(cur.total_ns))
                }
                _ => "·".to_string(),
            };
            let _ = write!(f, "{cell:>w$}");
        }
        let _ = writeln!(f);
    }
    let _ = writeln!(f);

    // Best so far. The intervals only on the final frame: the bootstrap takes a moment.
    let s = summarize(state, matches!(state.phase, Phase::Done));
    let subject = state.columns.get(state.subject).map_or("", String::as_str);
    if s.versus.is_empty() {
        let _ = writeln!(
            f,
            " {DIM}comparison appears once two engines have run{RESET}"
        );
    } else {
        let final_ = matches!(state.phase, Phase::Done);
        let label = if final_ { "result" } else { "best so far" };
        let _ = write!(
            f,
            " {BOLD}{label}{RESET} · {} files all load ({:.1} MB)",
            s.common.len(),
            s.common_bytes as f64 / 1e6
        );
        let _ = writeln!(f);
        let _ = write!(f, "   {:<28}", format!("{subject} / other"));
        for v in &s.versus {
            let name = state.columns.get(v.col).map_or("", String::as_str);
            let _ = write!(f, "{:>12}", format!("vs {name}"));
        }
        let _ = writeln!(f);
        let _ = write!(f, "   {:<28}", "median per file");
        for v in &s.versus {
            let _ = write!(f, "     {}", ratio(v.median));
        }
        let _ = writeln!(f);
        let _ = write!(f, "   {:<28}", format!("{subject} slower on"));
        for v in &s.versus {
            let _ = write!(f, "{:>12}", format!("{}/{}", v.slower, v.n));
        }
        let _ = writeln!(f);
        for (b, name) in state.buckets.iter().enumerate() {
            let n = s
                .versus
                .first()
                .and_then(|v| v.buckets.get(b))
                .map_or(0, |x| x.0);
            let _ = write!(f, "   {DIM}{:<20}{:>6}{RESET}  ", name, format!("({n})"));
            for v in &s.versus {
                match v.buckets.get(b).and_then(|x| x.1) {
                    Some(m) => {
                        let _ = write!(f, "     {}", ratio(m));
                    }
                    None => {
                        let _ = write!(f, "{:>12}", "·");
                    }
                }
            }
            let _ = writeln!(f);
        }
        if s.versus.iter().any(|v| v.ci.is_some()) {
            let _ = write!(f, "   {:<28}", "95% interval");
            for v in &s.versus {
                let cell =
                    v.ci.map(|(m, _)| format!("{:.3}-{:.3}", m.lo, m.hi))
                        .unwrap_or_default();
                let _ = write!(f, "{cell:>12}");
            }
            let _ = writeln!(f);
            let _ = write!(f, "   {:<28}", "verdict");
            for v in &s.versus {
                let _ = write!(f, "{}", verdict_cell(v.verdict()));
            }
            let _ = writeln!(f);
        }
        let totals: Vec<String> = s
            .totals
            .iter()
            .enumerate()
            .filter_map(|(c, t)| Some(format!("{} {}", state.columns.get(c)?, ms((*t)?))))
            .collect();
        let _ = writeln!(f, "   total  {}", totals.join(" · "));
        // Distribution of per-file ratios, one line per comparison.
        let _ = writeln!(f, "   {DIM}per-file ratios{RESET}");
        for v in &s.versus {
            let name = state.columns.get(v.col).map_or("", String::as_str);
            let _ = writeln!(f, "   {:<12}{}", format!("vs {name}"), sparkline(&v.ratios));
        }
        let _ = writeln!(f, "   {:<12}{DIM}{}{RESET}", "", sparkline_axis());
        if let Some(v) = s.versus.last() {
            let name = state.columns.get(v.col).map_or("", String::as_str);
            let _ = writeln!(f, "   {DIM}highest {subject}/{name}:{RESET}");
            for (p, r) in v.worst.iter().take(3) {
                let _ = writeln!(f, "     {}  {}", ratio(*r), state.short(p));
            }
        }
    }

    let noisy: Vec<String> = s
        .noisy
        .iter()
        .enumerate()
        .filter_map(|(c, v)| Some(format!("{} {}", state.columns.get(c)?, v.len())))
        .collect();
    if state.passes_done > 0 {
        let any = s.noisy.iter().any(|v| !v.is_empty());
        let colour = if any { YELLOW } else { DIM };
        let _ = writeln!(
            f,
            "\n {DIM}noisy files{RESET}  {colour}{}{RESET}  {DIM}(median run > {}x fastest, or rounds > {}x apart){RESET}",
            noisy.join(" · "),
            stats::SPREAD_LIMIT,
            stats::ROUNDS_LIMIT
        );
    }

    if !state.log.is_empty() {
        let _ = writeln!(f, "\n {DIM}recent{RESET}");
        let skip = state.log.len().saturating_sub(6);
        for l in state.log.iter().skip(skip) {
            let _ = writeln!(f, "   {l}");
        }
    }
    f
}

// ---------------------------------------------------------------------------------------------
// Machine load: sampled now and then, cheaply.

#[derive(Default)]
pub struct System {
    pub load: Vec<f64>,
    pub top: Vec<String>,
    load_at: Option<Instant>,
    top_at: Option<Instant>,
}

impl System {
    /// Refreshes the load average every 2 s and the top processes every 10 s.
    pub fn refresh(&mut self, exclude: &[&str]) {
        if self
            .load_at
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(2))
        {
            self.load_at = Some(Instant::now());
            self.load = load_average();
        }
        if self
            .top_at
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(10))
        {
            self.top_at = Some(Instant::now());
            self.top = top_processes(exclude);
        }
    }
}

pub fn load_average() -> Vec<f64> {
    let text = std::fs::read_to_string("/proc/loadavg").ok().or_else(|| {
        let out = Command::new("sysctl")
            .args(["-n", "vm.loadavg"])
            .output()
            .ok()?;
        String::from_utf8(out.stdout).ok()
    });
    text.unwrap_or_default()
        .split_whitespace()
        .filter_map(|w| w.parse().ok())
        .take(3)
        .collect()
}

/// The three processes using the most CPU, apart from the benchmark itself.
fn top_processes(exclude: &[&str]) -> Vec<String> {
    let sort = if cfg!(target_os = "macos") {
        "-r"
    } else {
        "--sort=-pcpu"
    };
    let Ok(out) = Command::new("ps")
        .args(["-Ao", "pcpu=,comm=", sort])
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            let (cpu, cmd) = l.split_once(' ')?;
            let cpu: f64 = cpu.parse().ok()?;
            let name = cmd.trim().rsplit('/').next()?.to_string();
            Some((cpu, name))
        })
        .filter(|(cpu, name)| *cpu >= 1.0 && name != "ps" && !exclude.contains(&name.as_str()))
        .take(3)
        .map(|(cpu, name)| format!("{name} {cpu:.0}%"))
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Output: the live file, the terminal, and the watcher.

pub fn live_path(root: &Path) -> PathBuf {
    root.join("out/bench-compare/live.txt")
}

/// Where frames go.
pub struct Display {
    file: PathBuf,
    tty: bool,
    last: Option<Instant>,
    printed_log: usize,
}

impl Display {
    pub fn new(root: &Path, live: bool) -> Display {
        Display {
            file: live_path(root),
            tty: live && std::io::stderr().is_terminal(),
            last: None,
            printed_log: 0,
        }
    }

    /// Draws the frame, at most four times a second unless `force`.
    pub fn show(&mut self, state: &State, force: bool) {
        if !force
            && self
                .last
                .is_some_and(|t| t.elapsed() < Duration::from_millis(250))
        {
            return;
        }
        self.last = Some(Instant::now());
        let frame = render(state);
        let tmp = self.file.with_extension("tmp");
        if std::fs::write(&tmp, &frame).is_ok() {
            let _ = std::fs::rename(&tmp, &self.file);
        }
        if self.tty {
            draw(&strip_status(&frame), "");
        } else {
            // Not a terminal (for example run in the background): print new log lines only.
            let mut out = std::io::stdout().lock();
            for l in state.log.iter().skip(self.printed_log) {
                let _ = writeln!(out, "{l}");
            }
            self.printed_log = state.log.len();
        }
    }
}

fn strip_status(frame: &str) -> String {
    frame
        .lines()
        .filter(|l| !l.starts_with("#status"))
        .map(|l| format!("{l}\n"))
        .collect()
}

/// Redraws the screen in place: cursor home, each line cleared to its end, rest cleared.
fn draw(frame: &str, footer: &str) {
    let mut s = String::from("\x1b[H");
    for l in frame.lines() {
        s.push_str(l);
        s.push_str("\x1b[K\n");
    }
    s.push_str(footer);
    s.push_str("\x1b[K\x1b[J");
    let mut err = std::io::stderr().lock();
    let _ = err.write_all(s.as_bytes());
    let _ = err.flush();
}

/// `cargo xtask bench-watch`: follows the live file until interrupted.
pub fn watch(root: &Path) -> std::process::ExitCode {
    let path = live_path(root);
    let _ = std::io::stderr().write_all(b"\x1b[2J");
    loop {
        let frame = std::fs::read_to_string(&path).ok();
        let age = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok());
        let footer = match (&frame, age) {
            (None, _) => format!(
                " waiting for a run (cargo xtask bench-compare) to write {}",
                path.display()
            ),
            (Some(fr), Some(age)) if fr.starts_with("#status running") && age.as_secs() >= 10 => {
                format!(
                    " {YELLOW}no update for {} s: the run may have stopped{RESET} · Ctrl-C to quit",
                    age.as_secs()
                )
            }
            (Some(_), Some(age)) => format!(
                " {DIM}updated {:.0} s ago · Ctrl-C to quit{RESET}",
                age.as_secs_f64().floor()
            ),
            (Some(_), None) => String::new(),
        };
        draw(&strip_status(frame.as_deref().unwrap_or("")), &footer);
        std::thread::sleep(Duration::from_millis(500));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn histogram_bins_and_labels() {
        let bins = histogram(&[0.1, 0.5, 0.99, 1.0, 1.01, 5.0]);
        assert_eq!(bins.len(), HIST_EDGES.len() + 1);
        assert_eq!(bins.iter().sum::<usize>(), 6);
        assert_eq!(bins.first(), Some(&1)); // 0.1
        assert_eq!(bins.get(1), Some(&1)); // 0.5 goes in the bin above its edge
        assert_eq!(bins.get(6), Some(&1)); // 0.99: 0.98-1.00
        assert_eq!(bins.get(7), Some(&2)); // 1.0 and 1.01: 1.00-1.02
        assert_eq!(bins.last(), Some(&1)); // 5.0
        assert_eq!(bin_label(0), "< 0.50");
        assert_eq!(bin_label(7), "1.00-1.02");
        assert_eq!(bin_label(HIST_EDGES.len()), ">= 3.00");
    }
}
