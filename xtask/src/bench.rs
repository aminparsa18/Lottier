//! `cargo xtask bench-compare`: parse speed of Lottier against rlottie and tlottie, or of the
//! working tree against an older commit (`--ab`). Method: planning-parser.md §3. With `--render`,
//! render speed instead (planning-render.md §3, task A1): the first and the steady frame per file.
//!
//! The timing programs live in `tools/parse-compare/` and `tools/render-compare/`. They are built outside the workspace (in
//! `target/bench-compare/`), because tlottie and rlottie come from `reference/`, which is never a
//! workspace dependency. Each prints one line per file as it goes; this module reads them live,
//! keeps the best time per file over all rounds, and writes a report to
//! `out/bench-compare/<time>/report.md`.

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read as _};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use lottier_format::Feature;

use crate::live::{self, Current, Display, Memory, Phase, Sample, State};
use crate::stats::{self, Verdict};

const HELP: &str = "\
usage: cargo xtask bench-compare [options]

Times parsing of every corpus file, per file: repeat until 30 ms and at least 5 runs, keep the
fastest; over several rounds, keep the best per file. Then counts each engine's heap allocations in
one more pass (macOS only). Follow it live from another terminal with
`cargo xtask bench-watch`.

With --render, times rendering instead (planning-render.md §3): the corpus files whose features
Lottier renders (D27's counted scope, exclusions aside), at their aspect ratio with the longer
side 512 px, at D27's three frames; per file the first frame (a new player) and the steady frame
(a warmed player). rlottie is built without its threads (LOTTIE_THREAD=OFF).

modes:
  (default)          Lottier (working tree) vs rlottie vs tlottie
  --ab <rev>         working tree vs <rev> (a commit, branch or tag), alternating old and new
  --ab-profile <p>   the working tree built with the release profile vs with the workspace's
                     profile <p> (such as mobile), alternating
  --render           render speed instead of parse speed (with either mode above)

options:
  --rounds <n>       rounds (default 3)
  --engines <list>   three-way only: lottier plus rlottie and/or tlottie, comma-separated
  --files <list>     a file with one path per line instead of the whole corpus
  --no-live          don't draw the dashboard on this terminal (the live file is still written)";

struct Options {
    rounds: usize,
    ab: Option<String>,
    /// `--ab-profile`: a profile of the workspace's Cargo.toml.
    ab_profile: Option<String>,
    engines: Vec<String>,
    files: Option<PathBuf>,
    live: bool,
    render: bool,
}

fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut o = Options {
        rounds: 3,
        ab: None,
        ab_profile: None,
        engines: vec!["lottier".into(), "rlottie".into(), "tlottie".into()],
        files: None,
        live: true,
        render: false,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().cloned().ok_or(format!("`{a}` needs a value"));
        match a.as_str() {
            "--rounds" => {
                o.rounds = value()?
                    .parse()
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or("--rounds needs a positive number")?;
            }
            "--ab" => o.ab = Some(value()?),
            "--ab-profile" => o.ab_profile = Some(value()?),
            "--engines" => {
                o.engines = value()?.split(',').map(|s| s.trim().to_string()).collect();
                if let Some(bad) = o
                    .engines
                    .iter()
                    .find(|e| !["lottier", "rlottie", "tlottie"].contains(&e.as_str()))
                {
                    return Err(format!("unknown engine `{bad}`"));
                }
                // Everything is reported as Lottier against the others.
                if !o.engines.iter().any(|e| e == "lottier") {
                    return Err("--engines must include lottier".to_string());
                }
                if o.engines.len() < 2 {
                    return Err("--engines needs lottier and at least one other".to_string());
                }
            }
            "--files" => o.files = Some(PathBuf::from(value()?)),
            "--no-live" => o.live = false,
            "--render" => o.render = true,
            "-h" | "--help" => return Err(HELP.to_string()),
            other => return Err(format!("unknown option `{other}`\n\n{HELP}")),
        }
    }
    if o.ab.is_some() && o.ab_profile.is_some() {
        return Err("--ab and --ab-profile compare different things: give one".to_string());
    }
    Ok(o)
}

/// One timing program, ready to run.
struct Engine {
    label: String,
    bin: PathBuf,
}

pub fn run(args: &[String]) -> ExitCode {
    let opts = match parse_args(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let root = crate::workspace_root();
    let (title, labels, subject) = match (&opts.ab, &opts.ab_profile) {
        (Some(rev), _) => (
            format!("A/B: {rev} → working tree"),
            vec!["old".to_string(), "new".to_string()],
            1,
        ),
        (None, Some(profile)) => (
            format!("A/B: release → {profile} profile"),
            vec!["old".to_string(), "new".to_string()],
            1,
        ),
        (None, None) => {
            let subject = opts
                .engines
                .iter()
                .position(|e| e == "lottier")
                .unwrap_or(0);
            ("three-way".to_string(), opts.engines.clone(), subject)
        }
    };
    let mut state = State::new(title, labels, subject, opts.rounds);
    if opts.render {
        state.what = "render";
    }
    state.corpus_root = format!("{}/", root.join("corpus").display());
    let mut display = Display::new(&root, opts.live);
    let out_root = root.join("out/bench-compare");
    let result = std::fs::create_dir_all(&out_root)
        .map_err(|e| format!("{}: {e}", out_root.display()))
        .and_then(|()| run_inner(&root, &opts, &mut state, &mut display));
    match result {
        Ok(report) => {
            state.phase = Phase::Done;
            state.report = Some(report.clone());
            state.current = None;
            display.show(&state, true);
            match std::fs::read_to_string(&report) {
                Ok(text) => println!("\n{text}"),
                Err(e) => eprintln!("{}: {e}", report.display()),
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            state.phase = Phase::Failed(e.lines().next().unwrap_or("").to_string());
            state.current = None;
            display.show(&state, true);
            eprintln!("xtask bench-compare: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run_inner(
    root: &Path,
    opts: &Options,
    state: &mut State,
    display: &mut Display,
) -> Result<PathBuf, String> {
    // Files.
    let files = match &opts.files {
        Some(list) => std::fs::read_to_string(list)
            .map_err(|e| format!("{}: {e}", list.display()))?
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| l.trim().to_string())
            .collect(),
        None => crate::corpus_files(root)?,
    };
    if let Some(missing) = files.iter().find(|p| !Path::new(p).is_file()) {
        return Err(format!(
            "{missing}: missing (run `cargo xtask corpus` to download the corpus)"
        ));
    }
    state.files = files;

    let stamp = command_text("date", &["+%Y%m%d-%H%M%S"]).unwrap_or_else(|| "run".into());
    let out_dir = root.join("out/bench-compare").join(&stamp);
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;
    let list = out_dir.join("files.txt");
    let list = if opts.render {
        let (text, skipped) = render_list(state)?;
        let list = out_dir.join("render-list.txt");
        std::fs::write(&list, text).map_err(|e| format!("{}: {e}", list.display()))?;
        state.log.push(format!(
            "{} files to render; {skipped} left out (rejected, or a feature Lottier does not render)",
            state.files.len()
        ));
        list
    } else {
        std::fs::write(&list, state.files.join("\n") + "\n")
            .map_err(|e| format!("{}: {e}", list.display()))?;
        list
    };

    let commit = git_describe(root);
    let machine = machine();
    state.info = vec![
        format!(
            "{commit} · {} files · {} rounds · {}",
            state.files.len(),
            state.rounds,
            out_dir.strip_prefix(root).unwrap_or(&out_dir).display()
        ),
        machine.clone(),
    ];
    let log = |state: &mut State, display: &mut Display, msg: String| {
        state.log.push(msg);
        display.show(state, true);
    };

    // Build.
    let build = root.join("target/bench-compare");
    let mut engines = Vec::new();
    let mut old_rev = None;
    if let Some(rev) = &opts.ab {
        let sha = command_text(
            "git",
            &[
                "-C",
                &root.to_string_lossy(),
                "rev-parse",
                "--verify",
                &format!("{rev}^{{commit}}"),
            ],
        )
        .ok_or(format!("`{rev}` is not a commit"))?;
        old_rev = Some(sha.clone());
        state.phase = Phase::Building(format!("worktree for {rev} ({})", short_sha(&sha)));
        display.show(state, true);
        let tree = build.join("ab-old");
        checkout(root, &tree, &sha)?;
        state.phase = Phase::Building(format!("lottier-timer for {rev}"));
        let old_dir = build.join("old");
        let old = build_lottier(root, &tree, &old_dir, opts.render, None, state, display)?;
        engines.push(Engine {
            label: "old".into(),
            bin: old,
        });
        state.phase = Phase::Building("lottier-timer for the working tree".into());
        let new_dir = build.join("new");
        let new = build_lottier(root, root, &new_dir, opts.render, None, state, display)?;
        engines.push(Engine {
            label: "new".into(),
            bin: new,
        });
    } else if let Some(name) = &opts.ab_profile {
        let profile = Some(workspace_profile(root, name)?);
        state.phase = Phase::Building("lottier-timer, release profile".into());
        display.show(state, true);
        let old_dir = build.join("old");
        let old = build_lottier(root, root, &old_dir, opts.render, None, state, display)?;
        engines.push(Engine {
            label: "old".into(),
            bin: old,
        });
        state.phase = Phase::Building(format!("lottier-timer, {name} profile"));
        display.show(state, true);
        let new_dir = build.join("new");
        let new = build_lottier(root, root, &new_dir, opts.render, profile, state, display)?;
        engines.push(Engine {
            label: "new".into(),
            bin: new,
        });
    } else {
        for name in &opts.engines {
            state.phase = Phase::Building(format!("{name} timer"));
            display.show(state, true);
            let r = opts.render;
            let bin = match name.as_str() {
                "lottier" => {
                    let dir = build.join("lottier");
                    build_lottier(root, root, &dir, r, None, state, display)?
                }
                "tlottie" => build_tlottie(root, &build.join("tlottie"), r, state, display)?,
                _ => build_rlottie(root, &build, r, state, display)?,
            };
            engines.push(Engine {
                label: name.clone(),
                bin,
            });
        }
    }
    log(state, display, format!("built {} timers", engines.len()));

    // Time.
    let mut loads = Vec::new();
    let n = engines.len();
    for round in 0..state.rounds {
        for k in 0..n {
            // Rotate the order every round so no engine always runs first.
            let col = if opts.ab.is_some() || opts.ab_profile.is_some() {
                if round % 2 == 0 { k } else { n - 1 - k }
            } else {
                (k + round) % n
            };
            let Some(engine) = engines.get(col) else {
                continue;
            };
            let tsv = out_dir.join(format!("round{}-{}.tsv", round + 1, engine.label));
            time_engine(engine, col, round, &list, &tsv, state, display)?;
            let total = state
                .pass_totals
                .get(round)
                .and_then(|r| r.get(col))
                .copied()
                .flatten();
            let loaded = state
                .best
                .get(col)
                .map_or(0, |b| b.values().filter(|s| s.ok).count());
            let msg = format!(
                "round {} {}: {} in {}, {loaded} loaded",
                round + 1,
                engine.label,
                total.map(live::ms).unwrap_or_default(),
                state
                    .pass_time
                    .get(col)
                    .copied()
                    .flatten()
                    .map(live::clock)
                    .unwrap_or_default()
            );
            log(state, display, msg);
        }
        // At the round's end: the 1-minute average still carries a build at the start.
        loads.push(live::load_average().first().copied().unwrap_or(f64::NAN));
    }

    if cfg!(target_os = "macos") && !opts.render {
        let lib = build_counter(root, &build, state, display)?;
        for (col, engine) in engines.iter().enumerate() {
            state.phase = Phase::Counting(engine.label.clone());
            display.show(state, true);
            let tsv = out_dir.join(format!("allocs-{}.tsv", engine.label));
            count_allocations(engine, col, &lib, &list, &tsv, state)?;
        }
        log(state, display, "counted allocations".into());
    }

    // Best per file, then the report.
    for (col, e) in engines.iter().enumerate() {
        let mut s = String::new();
        if let Some(best) = state.best.get(col) {
            let first = state.first.get(col);
            for p in &state.files {
                if let Some(x) = best.get(p) {
                    let _ = write!(s, "{p}\t{}\t{}\t{}", x.bytes, x.ok as u8, x.ns);
                    // Rendering: the first frame after the steady one.
                    if let Some(f) = first.and_then(|f| f.get(p)) {
                        let _ = write!(s, "\t{}", f.ns);
                    }
                    let _ = writeln!(s);
                }
            }
        }
        let path = out_dir.join(format!("best-{}.tsv", e.label));
        std::fs::write(&path, s).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let meta = Meta {
        stamp,
        commit,
        machine,
        loads,
        old_rev,
        // `--ab-profile` has no old commit: `ab` alone says what is compared.
        ab: opts.ab.clone().or_else(|| {
            opts.ab_profile
                .as_ref()
                .map(|p| format!("release profile → {p} profile"))
        }),
    };
    let card = summary_card(state, &meta);
    if let Some(svg) = &card {
        let p = out_dir.join("summary.svg");
        std::fs::write(&p, svg).map_err(|e| format!("{}: {e}", p.display()))?;
        let _ = std::fs::write(root.join("out/bench-compare/last-summary.svg"), svg);
    }
    let image = |file: &str| {
        if card.is_some() {
            format!("![Summary]({file})\n\n")
        } else {
            String::new()
        }
    };
    let report = report(state, &meta);
    let path = out_dir.join("report.md");
    std::fs::write(&path, with_image(&report, &image("summary.svg")))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let _ = std::fs::write(
        root.join("out/bench-compare/last-report.md"),
        with_image(&report, &image("last-summary.svg")),
    );
    Ok(path)
}

/// The feature buckets of planning-render.md §1 (2): a file is in every bucket whose features it
/// uses, and in "plain shapes" when it uses none of them.
const RENDER_BUCKETS: [(&str, &[Feature]); 7] = [
    ("plain shapes", &[]),
    (
        "gradients",
        &[Feature::GradientFill, Feature::GradientStroke],
    ),
    ("masks", &[Feature::Masks]),
    ("mattes", &[Feature::AlphaMatte, Feature::LumaMatte]),
    ("trims", &[Feature::Trim]),
    ("repeaters", &[Feature::Repeater]),
    ("precomps", &[Feature::PrecompLayer]),
];

/// The longest side a file is rendered at (planning-render.md §1).
const RENDER_SIDE: u32 = 512;

/// The fractions of the way from the in-point to the out-point rendered (D27).
const RENDER_FRAMES: [f32; 3] = [0.0, 0.5, 0.75];

/// Keeps the files of `state.files` that Lottier loads and fully renders (D27's counted scope:
/// no feature v1 leaves out, no image; exclusions are about matching lottie-web, not speed, so
/// they stay), sets their feature buckets, and returns the timers' list
/// (`path \t width \t height \t frames`, frames counted from the in-point) and how many files
/// were left out.
fn render_list(state: &mut State) -> Result<(String, usize), String> {
    let mut list = String::new();
    let mut kept = Vec::new();
    let mut buckets = std::collections::BTreeMap::new();
    let all = std::mem::take(&mut state.files);
    for path in &all {
        let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        let Ok(comp) = lottier::Composition::from_slice(&bytes) else {
            continue;
        };
        let report = comp.feature_report();
        let images = [
            Feature::ImageLayer,
            Feature::EmbeddedImage,
            Feature::ExternalImage,
        ];
        if report.unsupported().next().is_some() || images.iter().any(|&f| report.uses(f)) {
            continue;
        }
        let mut mask = 0u32;
        for (b, (_, features)) in RENDER_BUCKETS.iter().enumerate() {
            if features.iter().any(|&f| report.uses(f)) {
                mask |= 1 << b;
            }
        }
        if mask == 0 {
            mask = 1;
        }
        let (w, h) = (comp.width().max(1), comp.height().max(1));
        let scale = f64::from(RENDER_SIDE) / f64::from(w.max(h));
        let side = |v: u32| ((f64::from(v) * scale).round() as u32).max(1);
        let span = (comp.out_point() - comp.in_point()).max(0.0);
        let mut frames: Vec<u32> = Vec::new();
        for k in RENDER_FRAMES {
            let f = (span * k).floor() as u32;
            if !frames.contains(&f) {
                frames.push(f);
            }
        }
        let frames: Vec<String> = frames.iter().map(u32::to_string).collect();
        let _ = writeln!(
            list,
            "{path}\t{}\t{}\t{}",
            side(w),
            side(h),
            frames.join(" ")
        );
        buckets.insert(path.clone(), mask);
        kept.push(path.clone());
    }
    let skipped = all.len() - kept.len();
    state.files = kept;
    state.buckets = RENDER_BUCKETS.iter().map(|b| b.0.to_string()).collect();
    state.bucket_of = buckets;
    Ok((list, skipped))
}

/// Runs one timing program over the file list, updating the state as each line arrives.
fn time_engine(
    engine: &Engine,
    col: usize,
    round: usize,
    list: &Path,
    tsv: &Path,
    state: &mut State,
    display: &mut Display,
) -> Result<(), String> {
    state.phase = Phase::Timing;
    let started = Instant::now();
    state.current = Some(Current {
        col,
        round,
        done: 0,
        file: String::new(),
        started,
        total_ns: 0,
    });
    display.show(state, true);
    let exclude = [
        "lottier-timer",
        "rlottie-timer",
        "tlottie-timer",
        "lottier-render",
        "rlottie-render",
        "tlottie-render",
    ];
    // The list, to restart after a file that hangs.
    let entries: Vec<String> = std::fs::read_to_string(list)
        .map_err(|e| format!("{}: {e}", list.display()))?
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect();
    let mut lines = String::new();
    let mut from = 0;
    loop {
        let part = if from == 0 {
            list.to_path_buf()
        } else {
            let p = tsv.with_extension(format!("from{from}.txt"));
            let rest = entries.get(from..).unwrap_or_default().join("\n") + "\n";
            std::fs::write(&p, rest).map_err(|e| format!("{}: {e}", p.display()))?;
            p
        };
        let mut child = Command::new(&engine.bin)
            .arg(&part)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{}: {e}", engine.bin.display()))?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let mut stderr = child.stderr.take().ok_or("no stderr")?;
        let (tx, rx) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let err_reader = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = stderr.read_to_string(&mut s);
            s
        });
        let mut got = 0;
        let mut last = Instant::now();
        let mut hung = false;
        loop {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(line) => {
                    record_line(state, col, round, &line);
                    lines.push_str(&line);
                    lines.push('\n');
                    got += 1;
                    last = Instant::now();
                }
                Err(mpsc::RecvTimeoutError::Timeout) if last.elapsed() > FILE_TIMEOUT => {
                    hung = true;
                    let _ = child.kill();
                    break;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            state.system.refresh(&exclude);
            display.show(state, false);
        }
        let _ = reader.join();
        let err = err_reader.join().unwrap_or_default();
        let status = child.wait().map_err(|e| e.to_string())?;
        if hung {
            // The file after the last one reported: record it as failed, go on after it.
            let at = from + got;
            if let Some(path) = entries.get(at).and_then(|e| e.split('\t').next()) {
                let line = format!("{path}\t0\t0\t0\t0\t0");
                record_line(state, col, round, &line);
                lines.push_str(&line);
                lines.push('\n');
                if let Some(t) = state.timed_out.get_mut(col) {
                    t.insert(path.to_string());
                }
                state.log.push(format!(
                    "{}: no result for {}s on {}, skipped",
                    engine.label,
                    FILE_TIMEOUT.as_secs(),
                    state.short(path)
                ));
            }
            from = at + 1;
            if from < entries.len() {
                continue;
            }
            break;
        }
        if !status.success() {
            std::fs::write(tsv, &lines).map_err(|e| format!("{}: {e}", tsv.display()))?;
            return Err(format!("{} timer failed ({status}):\n{err}", engine.label));
        }
        break;
    }
    std::fs::write(tsv, &lines).map_err(|e| format!("{}: {e}", tsv.display()))?;
    let total = state.current.as_ref().map_or(0, |c| c.total_ns);
    if let Some(cell) = state
        .pass_totals
        .get_mut(round)
        .and_then(|r| r.get_mut(col))
    {
        *cell = Some(total);
    }
    if let Some(t) = state.pass_time.get_mut(col) {
        *t = Some(started.elapsed());
    }
    state.passes_done += 1;
    state.current = None;
    Ok(())
}

/// How long a timer may go without printing a line before the file it is on counts as failed
/// and the timer is restarted after it (rlottie loops for ever in its rasterizer on some files).
const FILE_TIMEOUT: Duration = Duration::from_secs(60);

/// Folds one line of a timer's output into the state.
fn record_line(state: &mut State, col: usize, round: usize, line: &str) {
    let mut parts = line.split('\t');
    let (Some(path), Some(bytes), Some(ok), Some(ns)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return;
    };
    let ns = ns.parse().unwrap_or(u64::MAX);
    // parts: runs, then median_ns; rendering adds the first frame's best and median, and the
    // first frame's alpha sum.
    let median_ns = parts.nth(1).and_then(|m| m.parse().ok()).unwrap_or(ns);
    let sample = Sample {
        bytes: bytes.parse().unwrap_or(0),
        ok: ok == "1",
        ns,
        median_ns,
        round_worst: ns,
    };
    if let (Some(f), Some(fm), Some(a)) = (parts.next(), parts.next(), parts.next()) {
        if let (Some(m), Ok(a), true) = (state.drawn.get_mut(col), a.parse(), sample.ok) {
            m.insert(path.to_string(), a);
        }
        let f = f.parse().unwrap_or(u64::MAX);
        let first = Sample {
            ns: f,
            median_ns: fm.parse().unwrap_or(f),
            round_worst: f,
            ..sample
        };
        if let Some(m) = state.first.get_mut(col) {
            m.entry(path.to_string())
                .and_modify(|e| e.merge(first))
                .or_insert(first);
        }
    }
    if let Some(best) = state.best.get_mut(col) {
        best.entry(path.to_string())
            .and_modify(|e| e.merge(sample))
            .or_insert(sample);
    }
    if sample.ok
        && let Some(m) = state.per_round.get_mut(round).and_then(|r| r.get_mut(col))
    {
        m.insert(path.to_string(), ns);
    }
    if let Some(cur) = &mut state.current {
        cur.done += 1;
        cur.file = path.to_string();
        if sample.ok {
            cur.total_ns += sample.ns;
        }
    }
}

/// Runs one timing program with `--allocs` and the allocation counter loaded.
fn count_allocations(
    engine: &Engine,
    col: usize,
    lib: &Path,
    list: &Path,
    tsv: &Path,
    state: &mut State,
) -> Result<(), String> {
    let out = Command::new(&engine.bin)
        .arg(list)
        .arg("--allocs")
        .env("DYLD_INSERT_LIBRARIES", lib)
        .output()
        .map_err(|e| format!("{}: {e}", engine.bin.display()))?;
    if !out.status.success() {
        return Err(format!(
            "{} allocation count failed ({}):\n{}",
            engine.label,
            out.status,
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    std::fs::write(tsv, text.as_bytes()).map_err(|e| format!("{}: {e}", tsv.display()))?;
    record_allocations(state, col, &text);
    Ok(())
}

/// Folds an allocation count's output (`allocs-<engine>.tsv`) into the state.
fn record_allocations(state: &mut State, col: usize, text: &str) {
    let Some(counted) = state.memory.get_mut(col) else {
        return;
    };
    for line in text.lines() {
        let mut parts = line.split('\t');
        let (Some(path), Some(_bytes), Some(ok)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let numbers: Vec<u64> = parts.filter_map(|n| n.parse().ok()).collect();
        if ok == "1"
            && let [calls, asked, peak, held] = *numbers.as_slice()
        {
            let m = Memory {
                calls,
                asked,
                peak,
                held,
            };
            counted.insert(path.to_string(), m);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Building the timing programs.

/// The library that counts allocations (macOS).
fn build_counter(
    root: &Path,
    build: &Path,
    state: &mut State,
    display: &mut Display,
) -> Result<PathBuf, String> {
    let lib = build.join("alloc-count.dylib");
    let mut cmd = Command::new("cc");
    cmd.args(["-O2", "-dynamiclib", "-o"])
        .arg(&lib)
        .arg(root.join("tools/parse-compare/alloc-count.c"));
    state.phase = Phase::Building("allocation counter".into());
    wait_with_display(cmd, state, display)?;
    Ok(lib)
}

fn toml_str(p: &Path) -> String {
    let s = p
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    format!("\"{s}\"")
}

/// A profile of the workspace's Cargo.toml, for `--ab-profile`.
struct Profile {
    name: String,
    /// Its `[profile.<name>]` tables, package overrides included, as TOML.
    toml: String,
}

/// Reads profile `name` from the workspace's Cargo.toml. It must inherit `release`: the
/// generated crate's release profile is the workspace's, so it keeps the same meaning there.
fn workspace_profile(root: &Path, name: &str) -> Result<Profile, String> {
    let path = root.join("Cargo.toml");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let doc: toml::Table = text
        .parse()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let table = doc
        .get("profile")
        .and_then(|p| p.get(name))
        .and_then(toml::Value::as_table)
        .ok_or(format!("{}: no [profile.{name}]", path.display()))?;
    if table.get("inherits").and_then(toml::Value::as_str) != Some("release") {
        return Err(format!(
            "[profile.{name}] must inherit \"release\" to be compared with it"
        ));
    }
    let mut profiles = toml::Table::new();
    profiles.insert(name.to_string(), toml::Value::Table(table.clone()));
    let mut wrapper = toml::Table::new();
    wrapper.insert("profile".to_string(), toml::Value::Table(profiles));
    let toml = toml::to_string(&wrapper).map_err(|e| format!("[profile.{name}]: {e}"))?;
    Ok(Profile {
        name: name.to_string(),
        toml,
    })
}

/// A one-binary crate for a timing program.
struct TimerCrate<'a> {
    /// Where its manifest and target directory go.
    dir: &'a Path,
    name: &'a str,
    source: &'a Path,
    /// Its `[dependencies]` line.
    dependency: &'a str,
    /// The lock file to copy, so dependency versions match the source tree's.
    lock: &'a Path,
    /// Built with this profile instead of release.
    profile: Option<&'a Profile>,
}

/// Writes the crate and builds it; returns the binary.
fn build_crate(
    krate: &TimerCrate,
    state: &mut State,
    display: &mut Display,
) -> Result<PathBuf, String> {
    let TimerCrate {
        dir,
        name,
        source,
        dependency,
        lock,
        profile,
    } = *krate;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let manifest = format!(
        "# Generated by `cargo xtask bench-compare`.\n\
         [package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n\n\
         [workspace]\n\n\
         [[bin]]\nname = \"{name}\"\npath = {}\n\n\
         [dependencies]\n{dependency}\n\n\
         [profile.release]\nopt-level = 3\nlto = \"fat\"\ncodegen-units = 1\ndebug = \"line-tables-only\"\n\
         {}",
        toml_str(source),
        profile.map_or("", |p| p.toml.as_str())
    );
    let manifest_path = dir.join("Cargo.toml");
    std::fs::write(&manifest_path, manifest)
        .map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    // Same dependency versions as the source tree.
    if lock.is_file() {
        let _ = std::fs::copy(lock, dir.join("Cargo.lock"));
    }
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let mut cmd = Command::new(cargo);
    let profile_name = profile.map_or("release", |p| p.name.as_str());
    cmd.args([
        "build",
        "--profile",
        profile_name,
        "--quiet",
        "--manifest-path",
    ])
    .arg(&manifest_path)
    .env("CARGO_TARGET_DIR", dir.join("target"));
    wait_with_display(cmd, state, display)?;
    Ok(dir.join("target").join(profile_name).join(name))
}

fn build_lottier(
    root: &Path,
    source_root: &Path,
    dir: &Path,
    render: bool,
    profile: Option<Profile>,
    state: &mut State,
    display: &mut Display,
) -> Result<PathBuf, String> {
    let (name, source, dep) = if render {
        (
            "lottier-render",
            "tools/render-compare/lottier-render.rs",
            format!(
                "lottier = {{ path = {} }}",
                toml_str(&source_root.join("crates/lottier"))
            ),
        )
    } else {
        (
            "lottier-timer",
            "tools/parse-compare/lottier-timer.rs",
            format!(
                "lottier-format = {{ path = {} }}",
                toml_str(&source_root.join("crates/lottier-format"))
            ),
        )
    };
    let krate = TimerCrate {
        dir,
        name,
        source: &root.join(source),
        dependency: &dep,
        lock: &source_root.join("Cargo.lock"),
        profile: profile.as_ref(),
    };
    build_crate(&krate, state, display)
}

fn build_tlottie(
    root: &Path,
    dir: &Path,
    render: bool,
    state: &mut State,
    display: &mut Display,
) -> Result<PathBuf, String> {
    let tl = root.join("reference/tlottie");
    if !tl.join("Cargo.toml").is_file() {
        return Err(format!(
            "{} missing: git clone https://github.com/dkaraush/tlottie reference/tlottie",
            tl.display()
        ));
    }
    // Rendering needs its CPU renderer (`cpu`, a default feature parsing leaves out).
    let (name, source, features) = if render {
        (
            "tlottie-render",
            "tools/render-compare/tlottie-render.rs",
            "\"std\", \"cpu\"",
        )
    } else {
        (
            "tlottie-timer",
            "tools/parse-compare/tlottie-timer.rs",
            "\"std\"",
        )
    };
    let dep = format!(
        "tlottie = {{ path = {}, default-features = false, features = [{features}] }}",
        toml_str(&tl)
    );
    let krate = TimerCrate {
        dir,
        name,
        source: &root.join(source),
        dependency: &dep,
        lock: &tl.join("Cargo.lock"),
        profile: None,
    };
    build_crate(&krate, state, display)
}

fn build_rlottie(
    root: &Path,
    build: &Path,
    render: bool,
    state: &mut State,
    display: &mut Display,
) -> Result<PathBuf, String> {
    let rl = root.join("reference/rlottie");
    if !rl.join("CMakeLists.txt").is_file() {
        return Err(format!(
            "{} missing: git clone https://github.com/Samsung/rlottie reference/rlottie",
            rl.display()
        ));
    }
    // Rendering uses a second build without rlottie's threads: with them it rasterizes on a pool
    // of one thread per core, where Lottier and tlottie use the caller's thread only.
    let (lib_dir, threads) = if render {
        (rl.join("build-release-st"), "-DLOTTIE_THREAD=OFF")
    } else {
        (rl.join("build-release"), "-DLOTTIE_THREAD=ON")
    };
    let lib = lib_dir.join("librlottie.a");
    if !lib.is_file() {
        state.phase = Phase::Building("rlottie library (cmake, takes a few minutes)".into());
        let mut cmd = Command::new("cmake");
        cmd.arg("-S").arg(&rl).arg("-B").arg(&lib_dir).args([
            "-DCMAKE_BUILD_TYPE=Release",
            "-DBUILD_SHARED_LIBS=OFF",
            "-DLOTTIE_TEST=OFF",
            "-DLOTTIE_EXAMPLE=OFF",
            "-DLOTTIE_MODULE=OFF",
            "-DCMAKE_POLICY_VERSION_MINIMUM=3.5",
            threads,
        ]);
        wait_with_display(cmd, state, display)?;
        let mut cmd = Command::new("cmake");
        cmd.arg("--build").arg(&lib_dir).args(["--parallel"]);
        wait_with_display(cmd, state, display)?;
    }
    let (src, bin) = if render {
        (
            root.join("tools/render-compare/rlottie-render.cpp"),
            build.join("rlottie/rlottie-render"),
        )
    } else {
        (
            root.join("tools/parse-compare/rlottie-timer.cpp"),
            build.join("rlottie/rlottie-timer"),
        )
    };
    let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let fresh = match (modified(&bin), modified(&src), modified(&lib)) {
        (Some(b), Some(s), Some(l)) => b > s && b > l,
        _ => false,
    };
    if !fresh {
        state.phase = Phase::Building("rlottie timer".into());
        if let Some(dir) = bin.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let mut cmd = Command::new("c++");
        cmd.args(["-std=c++17", "-O3", "-DNDEBUG", "-I"])
            .arg(rl.join("inc"))
            .arg(&src)
            .arg(&lib)
            .arg("-lpthread")
            .arg("-o")
            .arg(&bin);
        wait_with_display(cmd, state, display)?;
    }
    Ok(bin)
}

/// Runs a build command, keeping the dashboard's clock ticking; returns its output on failure.
fn wait_with_display(
    mut cmd: Command,
    state: &mut State,
    display: &mut Display,
) -> Result<(), String> {
    let program = format!("{:?}", cmd.get_program());
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not run {program}: {e}"))?;
    // One thread per pipe: reading them one after the other would deadlock once the child
    // fills the other pipe's buffer (for example a build printing pages of warnings).
    fn drain(pipe: Option<impl std::io::Read + Send + 'static>) -> std::thread::JoinHandle<String> {
        std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_string(&mut s);
            }
            s
        })
    }
    let out = drain(child.stdout.take());
    let err = drain(child.stderr.take());
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        state.system.refresh(&[]);
        display.show(state, false);
        std::thread::sleep(Duration::from_millis(250));
    };
    let output = out.join().unwrap_or_default() + &err.join().unwrap_or_default();
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} failed ({status}):\n{output}"))
    }
}

/// Puts `tree` (a git worktree of `root`) at commit `sha`.
fn checkout(root: &Path, tree: &Path, sha: &str) -> Result<(), String> {
    let git = |args: &[&str], dir: &Path| -> Result<(), String> {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .map_err(|e| format!("git: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {}: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr)
            ))
        }
    };
    if tree.join(".git").exists() {
        git(&["checkout", "--quiet", "--force", "--detach", sha], tree)
    } else {
        let _ = git(&["worktree", "prune"], root);
        let t = tree.to_string_lossy();
        git(
            &["worktree", "add", "--quiet", "--force", "--detach", &t, sha],
            root,
        )
    }
}

// ---------------------------------------------------------------------------------------------
// Machine and source description.

pub(crate) fn command_text(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn short_sha(sha: &str) -> &str {
    sha.get(..9).unwrap_or(sha)
}

pub(crate) fn git_describe(root: &Path) -> String {
    let r = root.to_string_lossy();
    let sha = command_text("git", &["-C", &r, "rev-parse", "--short=9", "HEAD"])
        .unwrap_or_else(|| "unknown".into());
    let branch = command_text("git", &["-C", &r, "branch", "--show-current"]).unwrap_or_default();
    let dirty = Command::new("git")
        .args(["-C", &r, "status", "--porcelain", "--untracked-files=no"])
        .output()
        .is_ok_and(|o| !o.stdout.is_empty());
    format!(
        "{branch}{}{sha}{}",
        if branch.is_empty() { "" } else { " @ " },
        if dirty { " + uncommitted changes" } else { "" }
    )
}

fn machine() -> String {
    let cpu = command_text("sysctl", &["-n", "machdep.cpu.brand_string"]).or_else(|| {
        std::fs::read_to_string("/proc/cpuinfo").ok().and_then(|c| {
            c.lines()
                .find(|l| l.starts_with("model name"))
                .and_then(|l| l.split_once(':'))
                .map(|(_, v)| v.trim().to_string())
        })
    });
    let os = command_text("sw_vers", &["-productVersion"])
        .map(|v| format!("macOS {v}"))
        .or_else(|| command_text("uname", &["-sr"]));
    format!(
        "{}, {}",
        cpu.unwrap_or_else(|| "unknown CPU".into()),
        os.unwrap_or_else(|| "unknown OS".into())
    )
}

// ---------------------------------------------------------------------------------------------
// Report.

struct Meta {
    stamp: String,
    commit: String,
    machine: String,
    loads: Vec<f64>,
    old_rev: Option<String>,
    ab: Option<String>,
}

fn report(state: &State, meta: &Meta) -> String {
    let s = live::summarize(state, true);
    let col = |c: usize| state.columns.get(c).map_or("", String::as_str);
    let subject = col(state.subject);
    let render = state.what == "render";
    let what = if render {
        "Render speed"
    } else {
        "Parse speed"
    };
    let mut r = String::new();
    match (&meta.ab, &meta.old_rev) {
        (Some(rev), Some(sha)) => {
            let _ = writeln!(
                r,
                "# {what} A/B: {rev} ({}) → working tree\n",
                short_sha(sha)
            );
        }
        (Some(profiles), None) => {
            let _ = writeln!(r, "# {what} A/B: {profiles}\n");
        }
        (None, _) => {
            let _ = writeln!(r, "# {what}: {}\n", state.columns.join(" vs "));
        }
    }
    let loads: Vec<String> = meta.loads.iter().map(|l| format!("{l:.1}")).collect();
    let _ = writeln!(
        r,
        "{} · {} · {}. {} files, {} rounds, best time per file. Load average at each round's \
         end: {}.\n",
        meta.stamp,
        meta.commit,
        meta.machine,
        state.files.len(),
        state.rounds,
        loads.join(", ")
    );
    if render {
        let _ = write!(
            r,
            "Rendering (planning-render.md §3): the corpus files Lottier fully renders (D27's \
             counted scope, exclusions kept), at their aspect ratio with the longer side \
             {RENDER_SIDE} px, at D27's three frames. **Steady frame**: a player that has \
             rendered those frames renders them again, time per frame. **First frame**: a new \
             player for the parsed composition renders the in-point."
        );
        if meta.ab.is_none() {
            let _ = write!(
                r,
                " Each engine at its defaults (curve tolerance: Lottier 0.25 px, tlottie \
                 0.125 px); rlottie built with LOTTIE_THREAD=OFF so all three use one thread. \
                 tlottie renders a shape-only subset: see the drawing check."
            );
        }
        let _ = writeln!(r, "\n");
    }
    if meta.loads.iter().filter(|&&l| l >= 2.0).count() * 2 > meta.loads.len() {
        let _ = writeln!(
            r,
            "**The machine was busy (load average 2 or more) during this run: expect more noise \
             than the ±1.5% of planning-parser.md §3.**\n"
        );
    }

    if meta.ab.is_some()
        && let Some(v) = s.versus.first()
    {
        let _ = writeln!(r, "**{}**\n", headline(v));
    }

    // Loads and rejections.
    let mut loaded = Vec::new();
    for (c, best) in state.best.iter().enumerate() {
        let n = best.values().filter(|x| x.ok).count();
        loaded.push(format!("{} {n}", col(c)));
    }
    let _ = writeln!(
        r,
        "Loaded: {}, of {}.",
        loaded.join(", "),
        state.files.len()
    );
    for (c, best) in state.best.iter().enumerate() {
        let rejected: Vec<&str> = state
            .files
            .iter()
            .filter(|p| best.get(*p).is_some_and(|x| !x.ok))
            .map(|p| state.short(p))
            .collect();
        if !rejected.is_empty() && rejected.len() <= 40 {
            let _ = writeln!(r, "- rejected by {}: {}", col(c), rejected.join(", "));
        } else if !rejected.is_empty() {
            let _ = writeln!(r, "- rejected by {}: {} files", col(c), rejected.len());
        }
    }
    for (c, hung) in state.timed_out.iter().enumerate() {
        if !hung.is_empty() {
            let names: Vec<&str> = hung.iter().map(|p| state.short(p)).collect();
            let _ = writeln!(
                r,
                "- {} gave no result for {} s, skipped (counted among its rejections): {}",
                col(c),
                FILE_TIMEOUT.as_secs(),
                names.join(", ")
            );
        }
    }

    let mb = s.common_bytes as f64 / 1e6;
    if render {
        let _ = writeln!(r, "\n## Summary ({} files all render)\n", s.common.len());
        let _ = writeln!(
            r,
            "| | Steady frame, total | Steady frame, median file | First frame, total | \
             First frame, median file |"
        );
        let _ = writeln!(r, "|---|---:|---:|---:|---:|");
        for (c, t) in s.totals.iter().enumerate() {
            if let Some(t) = t {
                let median = |m: Option<&std::collections::BTreeMap<String, Sample>>| {
                    let mut v: Vec<f64> = s
                        .common
                        .iter()
                        .filter_map(|p| m?.get(p).map(|x| x.ns as f64))
                        .collect();
                    v.sort_by(f64::total_cmp);
                    live::median(&v).map_or(String::new(), |x| live::ms(x as u64))
                };
                let first = live::first_total(state, c, &s.common)
                    .map(live::ms)
                    .unwrap_or_default();
                let _ = writeln!(
                    r,
                    "| {} | {} | {} | {first} | {} |",
                    col(c),
                    live::ms(*t),
                    median(state.best.get(c)),
                    median(state.first.get(c))
                );
            }
        }
    } else {
        let _ = writeln!(
            r,
            "\n## Summary ({} files all load, {mb:.1} MB)\n",
            s.common.len()
        );
        let _ = writeln!(r, "| | Total | Throughput |");
        let _ = writeln!(r, "|---|---:|---:|");
        for (c, t) in s.totals.iter().enumerate() {
            if let Some(t) = t {
                let mbps = if *t > 0 { mb / (*t as f64 / 1e9) } else { 0.0 };
                let _ = writeln!(r, "| {} | {} | {mbps:.0} MB/s |", col(c), live::ms(*t));
            }
        }
    }
    let _ = writeln!(
        r,
        "\nPer file, {subject} time / other time (below 1: {subject} is faster){}:\n",
        if render { ", steady frame" } else { "" }
    );
    let _ = writeln!(
        r,
        "| | Median | 10th pct | 90th pct | Min | Max | {subject} slower on |"
    );
    let _ = writeln!(r, "|---|---:|---:|---:|---:|---:|---:|");
    for v in &s.versus {
        let _ = writeln!(
            r,
            "| {subject} / {} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {} of {} |",
            col(v.col),
            v.median,
            v.p10,
            v.p90,
            v.min,
            v.max,
            v.slower,
            v.n
        );
    }
    significance(&mut r, state, &s);
    ratio_histograms(&mut r, state, &s);
    if render {
        let _ = write!(
            r,
            "\nMedian ratio by feature (steady frame):\n\n| Feature | Files |"
        );
    } else {
        let _ = write!(r, "\nMedian ratio by file size:\n\n| Size | Files |");
    }
    for v in &s.versus {
        let _ = write!(r, " {subject} / {} |", col(v.col));
    }
    let _ = write!(r, "\n|---|---:|");
    for _ in &s.versus {
        let _ = write!(r, "---:|");
    }
    let _ = writeln!(r);
    for (b, name) in state.buckets.iter().enumerate() {
        let n = s
            .versus
            .first()
            .and_then(|v| v.buckets.get(b))
            .map_or(0, |x| x.0);
        let _ = write!(r, "| {name} | {n} |");
        for v in &s.versus {
            match v.buckets.get(b).and_then(|x| x.1) {
                Some(m) => {
                    let _ = write!(r, " {m:.3} |");
                }
                None => {
                    let _ = write!(r, " |");
                }
            }
        }
        let _ = writeln!(r);
    }
    for v in &s.versus {
        let _ = writeln!(r, "\nHighest {subject} / {}:\n", col(v.col));
        for (p, x) in &v.worst {
            let size = state
                .best
                .get(state.subject)
                .and_then(|b| b.get(p))
                .map_or(0, |x| x.bytes);
            let _ = writeln!(
                r,
                "- {x:.3} `{}` ({:.1} KB)",
                state.short(p),
                size as f64 / 1e3
            );
        }
    }

    if render {
        first_frames(&mut r, state, &s);
        drawing_check(&mut r, state, &s);
    }
    memory(&mut r, state, &s);
    noisy_files(&mut r, state, &s);

    if meta.ab.is_none() {
        if render {
            render_exit_criteria(&mut r, state, &s);
        } else {
            exit_criteria(&mut r, state, &s);
        }
    }

    let _ = write!(
        r,
        "\n## Pass totals (each engine's loaded files)\n\n| Round |"
    );
    for c in &state.columns {
        let _ = write!(r, " {c} |");
    }
    let _ = write!(r, "\n|---|");
    for _ in &state.columns {
        let _ = write!(r, "---:|");
    }
    let _ = writeln!(r);
    for (i, row) in state.pass_totals.iter().enumerate() {
        let _ = write!(r, "| {} |", i + 1);
        for t in row {
            let _ = write!(r, " {} |", t.map(live::ms).unwrap_or_default());
        }
        let _ = writeln!(r);
    }
    r
}

/// planning-parser.md §1, targets 1 and 2.
fn exit_criteria(r: &mut String, state: &State, s: &live::Summary) {
    let find = |name: &str| {
        let c = state.columns.iter().position(|x| x == name)?;
        s.versus.iter().find(|v| v.col == c)
    };
    let (Some(rl), Some(tl)) = (find("rlottie"), find("tlottie")) else {
        return;
    };
    let total = |name: &str| {
        let c = state.columns.iter().position(|x| x == name)?;
        s.totals.get(c).copied().flatten()
    };
    let mark = |ok: bool| if ok { "[x]" } else { "[ ]" };
    let _ = writeln!(r, "\n## Exit criteria (planning-parser.md §1)\n");
    let interval = |v: &live::Versus| {
        v.ci.map(|(m, _)| format!(" (95% interval {:.3}-{:.3})", m.lo, m.hi))
            .unwrap_or_default()
    };
    let _ = writeln!(
        r,
        "- {} median Lottier/rlottie ≤ 1.0: {:.3}{}",
        mark(rl.median <= 1.0),
        rl.median,
        interval(rl)
    );
    let _ = writeln!(
        r,
        "- {} median Lottier/tlottie ≤ 1.0: {:.3}{}",
        mark(tl.median <= 1.0),
        tl.median,
        interval(tl)
    );
    if let (Some(l), Some(a), Some(b)) = (total("lottier"), total("rlottie"), total("tlottie")) {
        let _ = writeln!(
            r,
            "- {} total lower than both: {} vs {} and {}",
            mark(l < a && l < b),
            live::ms(l),
            live::ms(a),
            live::ms(b)
        );
    }
    let buckets: Vec<String> = rl
        .buckets
        .iter()
        .filter_map(|(_, m)| m.map(|m| format!("{m:.3}")))
        .collect();
    let all = rl.buckets.iter().all(|(_, m)| m.is_none_or(|m| m <= 1.0));
    let _ = writeln!(
        r,
        "- {} every size bucket's median vs rlottie ≤ 1.0: {}",
        mark(all),
        buckets.join(", ")
    );
    let tl_col = state.columns.iter().position(|x| x == "tlottie");
    let over: Vec<String> = tl_col
        .map(|c| {
            state
                .files
                .iter()
                .filter_map(|p| {
                    let a = state.best.get(state.subject)?.get(p).filter(|x| x.ok)?;
                    let b = state.best.get(c)?.get(p).filter(|x| x.ok && x.ns > 0)?;
                    let x = a.ns as f64 / b.ns as f64;
                    (x > 1.5).then(|| format!("`{}` {x:.2}", state.short(p)))
                })
                .collect()
        })
        .unwrap_or_default();
    let _ = writeln!(
        r,
        "- {} no file slower than 1.5x tlottie: {} over{}{}",
        mark(over.is_empty()),
        over.len(),
        if over.is_empty() { "" } else { ": " },
        over.iter().take(12).cloned().collect::<Vec<_>>().join(", ")
    );
}

/// Rendering: the first frame, per file, against each other engine.
fn first_frames(r: &mut String, state: &State, s: &live::Summary) {
    let subject = state.columns.get(state.subject).map_or("", String::as_str);
    let ns = |c: usize, p: &str| {
        let x = state.first.get(c)?.get(p)?;
        (x.ok && x.ns > 0).then_some(x.ns as f64)
    };
    let _ = writeln!(
        r,
        "\n## First frame\n\nPer file, {subject} / other, a new player's first frame (below 1: \
         {subject} is faster):\n\n| | Median | 10th pct | 90th pct | {subject} slower on |\n\
         |---|---:|---:|---:|---:|"
    );
    let mut worst = Vec::new();
    for (c, name) in state.columns.iter().enumerate() {
        if c == state.subject {
            continue;
        }
        let mut v: Vec<(f64, &String)> = s
            .common
            .iter()
            .filter_map(|p| Some((ns(state.subject, p)? / ns(c, p)?, p)))
            .collect();
        if v.is_empty() {
            continue;
        }
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        let ratios: Vec<f64> = v.iter().map(|x| x.0).collect();
        let q = |f: f64| {
            ratios
                .get(((ratios.len() - 1) as f64 * f).round() as usize)
                .copied()
                .unwrap_or(f64::NAN)
        };
        let _ = writeln!(
            r,
            "| {subject} / {name} | {:.3} | {:.3} | {:.3} | {} of {} |",
            live::median(&ratios).unwrap_or(f64::NAN),
            q(0.1),
            q(0.9),
            ratios.iter().filter(|&&x| x > 1.0).count(),
            ratios.len()
        );
        let top: Vec<String> = v
            .iter()
            .rev()
            .take(5)
            .map(|(x, p)| format!("{x:.2} `{}`", state.short(p)))
            .collect();
        worst.push(format!("- highest vs {name}: {}", top.join(", ")));
    }
    let _ = writeln!(r);
    for w in worst {
        let _ = writeln!(r, "{w}");
    }
}

/// How far an engine's first-frame alpha sum may be from the subject's before the file is
/// flagged as drawn differently.
const DRAWN_TOLERANCE: f64 = 0.1;

/// Rendering: files an engine draws noticeably more or less of than the subject (the sum of the
/// first frame's alpha more than `DRAWN_TOLERANCE` apart). A feature it does not render, or a
/// different reading of the file; its times on those files are not like for like.
fn drawing_check(r: &mut String, state: &State, s: &live::Summary) {
    let subject = state.columns.get(state.subject).map_or("", String::as_str);
    let _ = writeln!(
        r,
        "\n## Drawing check\n\nFiles where an engine's first frame covers more than {:.0}% more \
         or less than {subject}'s (sum of alpha): a feature it skips, or a different reading of \
         the file. Their times are not like for like.\n",
        DRAWN_TOLERANCE * 100.0
    );
    for (c, name) in state.columns.iter().enumerate() {
        if c == state.subject {
            continue;
        }
        let mut off: Vec<(f64, &String)> = s
            .common
            .iter()
            .filter_map(|p| {
                let a = *state.drawn.get(state.subject)?.get(p)? as f64;
                let b = *state.drawn.get(c)?.get(p)? as f64;
                let x = if a > 0.0 {
                    b / a
                } else if b > 0.0 {
                    f64::INFINITY
                } else {
                    1.0
                };
                ((x - 1.0).abs() > DRAWN_TOLERANCE).then_some((x, p))
            })
            .collect();
        off.sort_by(|a, b| (a.0 - 1.0).abs().total_cmp(&(b.0 - 1.0).abs()).reverse());
        let list: Vec<String> = off
            .iter()
            .take(15)
            .map(|(x, p)| format!("`{}` {x:.2}", state.short(p)))
            .collect();
        let _ = writeln!(
            r,
            "- {name}: {} of {}{}{}",
            off.len(),
            s.common.len(),
            if off.is_empty() { "" } else { "; drawn / " },
            if off.is_empty() {
                String::new()
            } else {
                format!("{subject}'s: {}", list.join(", "))
            }
        );
    }
}

/// planning-render.md §1 as settled in RD9: criteria 1 and 2 against rlottie (3 and 4 are
/// checked outside this run); tlottie's numbers reported without a bar.
fn render_exit_criteria(r: &mut String, state: &State, s: &live::Summary) {
    let find = |name: &str| {
        let c = state.columns.iter().position(|x| x == name)?;
        s.versus.iter().find(|v| v.col == c)
    };
    let Some(rl) = find("rlottie") else {
        return;
    };
    let total = |name: &str| {
        let c = state.columns.iter().position(|x| x == name)?;
        s.totals.get(c).copied().flatten()
    };
    let mark = |ok: bool| if ok { "[x]" } else { "[ ]" };
    let interval = |v: &live::Versus| {
        v.ci.map(|(m, _)| format!(" (95% interval {:.3}-{:.3})", m.lo, m.hi))
            .unwrap_or_default()
    };
    let _ = writeln!(
        r,
        "\n## Exit criteria (planning-render.md §1, RD9; steady frames)\n"
    );
    let _ = writeln!(
        r,
        "- {} median Lottier/rlottie ≤ 1.0: {:.3}{}",
        mark(rl.median <= 1.0),
        rl.median,
        interval(rl)
    );
    if let (Some(l), Some(a)) = (total("lottier"), total("rlottie")) {
        let _ = writeln!(
            r,
            "- {} total lower than rlottie's: {} vs {}",
            mark(l < a),
            live::ms(l),
            live::ms(a)
        );
    }
    let buckets: Vec<String> = rl
        .buckets
        .iter()
        .zip(&state.buckets)
        .filter_map(|((n, m), name)| m.map(|m| format!("{name} {m:.3} ({n})")))
        .collect();
    let all = rl.buckets.iter().all(|(_, m)| m.is_none_or(|m| m <= 1.0));
    let _ = writeln!(
        r,
        "- {} every feature bucket's median vs rlottie ≤ 1.0: {}",
        mark(all),
        buckets.join(", ")
    );
    if let Some(tl) = find("tlottie") {
        let tot = match (total("lottier"), total("tlottie")) {
            (Some(l), Some(t)) => format!(", total {} vs {}", live::ms(l), live::ms(t)),
            _ => String::new(),
        };
        let _ = writeln!(
            r,
            "\nReported, no bar (RD9: tlottie draws a shape-only subset and copies a kept frame \
             for static compositions): median Lottier/tlottie {:.3}{}{tot}.",
            tl.median,
            interval(tl)
        );
    }
}

fn verdict_text(v: Option<Verdict>) -> &'static str {
    match v {
        Some(Verdict::Faster) => "faster",
        Some(Verdict::Slower) => "slower",
        Some(Verdict::Inconclusive) => "within noise",
        None => "",
    }
}

/// One sentence for the top of an A/B report.
fn headline(v: &live::Versus) -> String {
    let Some((m, _)) = v.ci else {
        return format!(
            "Median new/old {:.3} (too few files for an interval).",
            v.median
        );
    };
    let rounds = if v.round_medians.len() < 2 {
        "one round only: the interval leaves out run-to-run drift, use 3 or more".to_string()
    } else if v.round_medians.iter().all(|&x| x < 1.0) || v.round_medians.iter().all(|&x| x > 1.0) {
        "every round agrees".to_string()
    } else {
        "the rounds disagree".to_string()
    };
    let what = match v.verdict() {
        Some(Verdict::Faster) => "New is faster",
        Some(Verdict::Slower) => "New is slower",
        _ => "No measurable difference",
    };
    format!(
        "{what}: per-file median new/old {:.3} (95% interval {:.3}-{:.3}), {rounds}.",
        v.median, m.lo, m.hi
    )
}

/// The bootstrap intervals and the per-round medians.
fn significance(r: &mut String, state: &State, s: &live::Summary) {
    let col = |c: usize| state.columns.get(c).map_or("", String::as_str);
    let subject = col(state.subject);
    let _ = writeln!(
        r,
        "\nIs the difference real? 95% intervals combining which files are in the corpus (a \
         bootstrap, 2,000 resamples) and how much the rounds differ (a t interval over each round's \
         own median); see xtask/src/stats.rs. \"Faster\" or \"slower\" needs the whole interval \
         on one side of 1.\n"
    );
    let _ = writeln!(
        r,
        "| | Median (95% interval) | Total ratio (95% interval) | Each round's median | Verdict |"
    );
    let _ = writeln!(r, "|---|---:|---:|---:|---|");
    for v in &s.versus {
        let (mi, ti) = match v.ci {
            Some((m, t)) => (
                format!(" ({:.3}-{:.3})", m.lo, m.hi),
                format!(" ({:.3}-{:.3})", t.lo, t.hi),
            ),
            None => Default::default(),
        };
        let rounds: Vec<String> = v.round_medians.iter().map(|x| format!("{x:.3}")).collect();
        let _ = writeln!(
            r,
            "| {subject} / {} | {:.3}{mi} | {:.3}{ti} | {} | {} |",
            col(v.col),
            v.median,
            v.total,
            rounds.join(", "),
            verdict_text(v.verdict())
        );
    }
}

/// Heap use of one parse, over the files every engine loads.
fn memory(r: &mut String, state: &State, s: &live::Summary) {
    if state.memory.iter().all(|m| m.is_empty()) {
        return;
    }
    let _ = writeln!(
        r,
        "\n## Memory ({} files all load)\n\nHeap allocations of one parse per file, counted in a \
         separate pass (tools/parse-compare/alloc-count.c). Peak: the most in use at once, with the \
         allocator's rounding. Held: still in use when the parse returns, which is the result.\n\n\
         | | Allocations, total | Bytes asked for, total | Allocations, median file | Peak, median \
         file | Held, median file | Highest peak |\n|---|---:|---:|---:|---:|---:|---:|",
        s.common.len()
    );
    let kb = |v: f64| format!("{:.1} KB", v / 1e3);
    for (c, name) in state.columns.iter().enumerate() {
        let median =
            |f: fn(&Memory) -> u64| live::memory_median(state, c, &s.common, f).unwrap_or(f64::NAN);
        let total = |f: fn(&Memory) -> u64| live::memory_total(state, c, &s.common, f).unwrap_or(0);
        let highest = s
            .common
            .iter()
            .filter_map(|p| state.memory.get(c)?.get(p))
            .map(|m| m.peak)
            .max()
            .unwrap_or(0);
        let _ = writeln!(
            r,
            "| {name} | {} | {:.1} MB | {:.0} | {} | {} | {:.1} MB |",
            total(|m| m.calls),
            total(|m| m.asked) as f64 / 1e6,
            median(|m| m.calls),
            kb(median(|m| m.peak)),
            kb(median(|m| m.held)),
            highest as f64 / 1e6
        );
    }
    let subject = state.columns.get(state.subject).map_or("", String::as_str);
    for (c, name) in state.columns.iter().enumerate() {
        if c == state.subject {
            continue;
        }
        let ratio = |f: fn(&Memory) -> u64| {
            let mut v: Vec<f64> = s
                .common
                .iter()
                .filter_map(|p| {
                    let a = state.memory.get(state.subject)?.get(p)?;
                    let b = state.memory.get(c)?.get(p)?;
                    Some(f(a) as f64 / f(b).max(1) as f64)
                })
                .collect();
            v.sort_by(f64::total_cmp);
            let more = v.iter().filter(|&&x| x > 1.0).count();
            (live::median(&v).unwrap_or(f64::NAN), more)
        };
        let (calls, calls_more) = ratio(|m| m.calls);
        let (peak, peak_more) = ratio(|m| m.peak);
        let _ = writeln!(
            r,
            "\nPer file, {subject} / {name}: allocations median {calls:.3} (more on {calls_more} \
             files), peak median {peak:.3} (higher on {peak_more})."
        );
    }
}

/// Files whose runs scattered or whose rounds disagreed.
fn noisy_files(r: &mut String, state: &State, s: &live::Summary) {
    let _ = writeln!(
        r,
        "\n## Noisy files\n\nMedian run more than {}x the fastest (runs scattered), or best times more \
         than {}x apart between rounds. A few are normal; many, or the same ones in every run, mean the \
         machine was busy or the file needs a closer look.\n",
        stats::SPREAD_LIMIT,
        stats::ROUNDS_LIMIT
    );
    for (c, list) in s.noisy.iter().enumerate() {
        let name = state.columns.get(c).map_or("", String::as_str);
        let loaded = state
            .best
            .get(c)
            .map_or(0, |b| b.values().filter(|x| x.ok).count());
        let _ = writeln!(r, "- {name}: {} of {loaded}", list.len());
        for (p, spread, rounds) in list.iter().take(8) {
            let _ = writeln!(
                r,
                "  - `{}`: median/fastest {spread:.2}, rounds {rounds:.2}",
                state.short(p)
            );
        }
    }
}

/// Per-file ratio distribution, one histogram per comparison.
fn ratio_histograms(r: &mut String, state: &State, s: &live::Summary) {
    let subject = state.columns.get(state.subject).map_or("", String::as_str);
    for v in &s.versus {
        let name = state.columns.get(v.col).map_or("", String::as_str);
        let bins = live::histogram(&v.ratios);
        let max = bins.iter().copied().max().unwrap_or(0).max(1);
        let _ = writeln!(
            r,
            "\nPer-file {subject} / {name}, files per ratio range:\n\n```"
        );
        for (i, n) in bins.iter().enumerate() {
            let bar = if *n == 0 { 0 } else { (n * 40).div_ceil(max) };
            let _ = writeln!(r, "{:>11} │{:<40} {n}", live::bin_label(i), "█".repeat(bar));
        }
        let _ = writeln!(r, "```");
    }
}

/// Puts `image` (markdown) right after the report's title line.
fn with_image(report: &str, image: &str) -> String {
    match report.split_once("\n\n") {
        Some((title, rest)) => format!("{title}\n\n{image}{rest}"),
        None => format!("{report}\n\n{image}"),
    }
}

/// The SVG summary card (svg.rs), with a title, subtitle and footer for this run.
fn summary_card(state: &State, meta: &Meta) -> Option<String> {
    let s = live::summarize(state, true);
    // The stamp is YYYYMMDD-HHMMSS.
    let date = match (
        meta.stamp.get(..4),
        meta.stamp.get(4..6),
        meta.stamp.get(6..8),
    ) {
        (Some(y), Some(m), Some(d)) => format!("{y}-{m}-{d}"),
        _ => meta.stamp.clone(),
    };
    // "Intel(R) Core(TM) i5-1038NG7 CPU @ 2.00GHz" -> "Intel Core i5-1038NG7 2.00GHz".
    let machine = meta
        .machine
        .replace("(R)", "")
        .replace("(TM)", "")
        .replace(" CPU", "")
        .replace(" @ ", " ");
    let sha = meta.commit.rsplit(" @ ").next().unwrap_or(&meta.commit);
    let footer = format!(
        "{machine} · {} · best of {} round{} · {date}",
        sha.replace(" + uncommitted changes", " + changes"),
        state.rounds,
        if state.rounds == 1 { "" } else { "s" }
    );
    let mode = if state.what == "render" {
        crate::svg::Mode::Render
    } else {
        crate::svg::Mode::Parse
    };
    let has = |name: &str| state.columns.iter().any(|c| c == name);
    let note = match mode {
        crate::svg::Mode::Parse if has("rlottie") => {
            "rlottie's numbers include decoding embedded images and building its renderer tree; \
             tlottie reads a smaller, shape-only model."
        }
        crate::svg::Mode::Render if has("tlottie") => {
            "Each engine at its defaults, on one thread. tlottie draws a shape-only subset, and \
             copies a frame it kept when nothing is animated."
        }
        crate::svg::Mode::Render if has("rlottie") => "Each engine at its defaults, on one thread.",
        _ => "",
    };
    let what = match mode {
        crate::svg::Mode::Render => "render speed",
        crate::svg::Mode::Parse if state.memory.iter().any(|m| !m.is_empty()) => {
            "parse speed and memory"
        }
        crate::svg::Mode::Parse => "parse speed",
    };
    let files = match mode {
        crate::svg::Mode::Render => {
            format!("Lottie files, {RENDER_SIDE} px on the longer side")
        }
        crate::svg::Mode::Parse => "Lottie files".to_string(),
    };
    let (title, subtitle) = match (&meta.ab, &meta.old_rev) {
        (Some(rev), Some(sha)) => {
            let verdict = s.versus.first().map(headline).unwrap_or_default();
            (
                format!("Lottier {what}: {rev} ({}) → working tree", short_sha(sha)),
                format!("Lower is better; relative to the old commit. {verdict}"),
            )
        }
        (Some(profiles), None) => {
            let verdict = s.versus.first().map(headline).unwrap_or_default();
            (
                format!("Lottier {what}: {profiles}"),
                format!("Lower is better; relative to the release profile. {verdict}"),
            )
        }
        (None, _) => {
            let others: Vec<&str> = state
                .columns
                .iter()
                .enumerate()
                .filter(|(c, _)| *c != state.subject)
                .map(|(_, n)| n.as_str())
                .collect();
            (
                format!("Lottier {what} vs {}", others.join(" and ")),
                format!(
                    "{} {files}. Lower is better; bars and ratios are relative to {}.",
                    s.common.len(),
                    if others.contains(&"rlottie") {
                        "rlottie"
                    } else {
                        others.last().copied().unwrap_or("")
                    }
                ),
            )
        }
    };
    crate::svg::summary(
        state,
        &s,
        mode,
        &crate::svg::Text {
            title: &title,
            subtitle: &subtitle,
            note,
            footer: &footer,
        },
    )
}

#[cfg(test)]
mod card_tests {
    use super::*;

    /// Rebuilds a three-way run's state and meta from its directory: the round TSVs replayed as
    /// the timers' output, the allocation counts, and report.md's run line.
    fn state_from_run(dir: &Path) -> Result<(State, Meta), String> {
        let read = |name: &str| {
            std::fs::read_to_string(dir.join(name)).map_err(|e| format!("{name}: {e}"))
        };
        let columns: Vec<String> = ["lottier", "rlottie", "tlottie"]
            .iter()
            .filter(|e| dir.join(format!("best-{e}.tsv")).is_file())
            .map(|e| e.to_string())
            .collect();
        let rounds = (1..)
            .take_while(|r| dir.join(format!("round{r}-lottier.tsv")).is_file())
            .count();
        let mut state = State::new("three-way".into(), columns.clone(), 0, rounds);
        let render = dir.join("render-list.txt").is_file();
        let lines = |text: String| -> Vec<String> {
            text.lines()
                .filter_map(|l| l.split('\t').next())
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect()
        };
        if render {
            state.what = "render";
            state.files = lines(read("render-list.txt")?);
            render_list(&mut state)?;
        } else {
            state.files = lines(read("files.txt")?);
        }
        for round in 0..rounds {
            for (col, e) in columns.iter().enumerate() {
                let text = read(&format!("round{}-{e}.tsv", round + 1))?;
                for line in text.lines() {
                    record_line(&mut state, col, round, line);
                }
                let total = state
                    .per_round
                    .get(round)
                    .and_then(|r| r.get(col))
                    .map(|m| m.values().sum());
                if let Some(t) = state
                    .pass_totals
                    .get_mut(round)
                    .and_then(|r| r.get_mut(col))
                {
                    *t = total;
                }
            }
        }
        for (col, e) in columns.iter().enumerate() {
            if let Ok(text) = read(&format!("allocs-{e}.tsv")) {
                record_allocations(&mut state, col, &text);
            }
        }
        // "<stamp> · <commit> · <machine>. <files> files, ..."
        let report = read("report.md")?;
        let run = report
            .lines()
            .find(|l| l.matches(" · ").count() >= 2)
            .ok_or("report.md: no run line")?;
        let mut parts = run.splitn(3, " · ");
        let (Some(stamp), Some(commit), Some(rest)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err("report.md: run line".into());
        };
        let machine = rest.split_once(". ").map_or(rest, |x| x.0);
        let meta = Meta {
            stamp: stamp.to_string(),
            commit: commit.to_string(),
            machine: machine.to_string(),
            loads: Vec::new(),
            old_rev: None,
            ab: None,
        };
        Ok((state, meta))
    }

    /// `BENCH_RUN=out/bench-compare/<time> cargo test -p xtask regenerate_card -- --ignored`
    /// writes that run's card again, with this svg.rs, as `summary.regenerated.svg` next to it.
    /// Needs the corpus cache for a render run (its feature buckets come from the files).
    #[test]
    #[ignore = "needs a bench-compare run directory: set BENCH_RUN"]
    fn regenerate_card() {
        let Ok(run) = std::env::var("BENCH_RUN") else {
            panic!("set BENCH_RUN to a bench-compare run directory");
        };
        let dir = crate::workspace_root().join(run);
        let (state, meta) = state_from_run(&dir).unwrap_or_else(|e| panic!("{e}"));
        let Some(svg) = summary_card(&state, &meta) else {
            panic!("no card: fewer than two engines or no common file");
        };
        let out = dir.join("summary.regenerated.svg");
        std::fs::write(&out, svg).unwrap_or_else(|e| panic!("{}: {e}", out.display()));
        println!("{}", out.display());
    }
}
