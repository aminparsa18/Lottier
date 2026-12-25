//! Prototype comparison: properties read with serde_json visitors vs a hand-written reader.
//!
//! `cargo bench -p lottier-format --features bench-internals --bench reader_proto`
//!
//! Needs the property snippets extracted from the corpus (one JSON value per line, files
//! `f32.jsonl`, `vec2.jsonl`, `vector.jsonl`, `bezier.jsonl`, made by
//! `benches/reader_proto_snippets.py`) in `$PROTO_SNIPPETS`, by default
//! `reference/parse-compare/snippets/`; without them it prints a message and exits.
//!
//! Then whole files: every file listed in `reference/parse-compare/files.txt` (one path per
//! line) is parsed with the real parser (serde_json) and with the prototype reader
//! (`parse_file`); the results must be identical (same `Composition`, report included, or both
//! rejected). The
//! two paths are then timed per file, alternately, keeping the best time of each.
//! `PROTO_ONLY=files` skips the snippets, `PROTO_ONLY=snippets` the files. Results:
//! docs/benchmarks.md.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    missing_docs
)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use lottier_format::__proto::{FileResult, Which, parse_all, parse_file, run};
use lottier_format::Feature;

fn best_of(rounds: usize, mut f: impl FnMut()) -> Duration {
    let mut best = Duration::MAX;
    for _ in 0..rounds {
        let t = Instant::now();
        f();
        best = best.min(t.elapsed());
    }
    best
}

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let only = std::env::var("PROTO_ONLY").unwrap_or_default();
    let mut ok = true;
    if only != "files" {
        ok &= snippets(&root);
    }
    if only != "snippets" {
        ok &= files(&root);
    }
    if !ok {
        std::process::exit(1);
    }
}

fn snippets(root: &std::path::Path) -> bool {
    let dir = std::env::var_os("PROTO_SNIPPETS")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("reference/parse-compare/snippets"));
    let sets = [
        (Which::F32, "f32"),
        (Which::Vec2, "vec2"),
        (Which::Vector, "vector"),
        (Which::Bezier, "bezier"),
    ];
    let mut data = Vec::new();
    for (which, name) in sets {
        let Ok(text) = std::fs::read_to_string(dir.join(format!("{name}.jsonl"))) else {
            eprintln!(
                "reader_proto: no snippets in {} (see the file's doc)",
                dir.display()
            );
            return true;
        };
        data.push((which, name, text));
    }

    // 1. Both paths must agree on every snippet.
    let mut all_same = true;
    for (which, name, text) in &data {
        let lines: Vec<&str> = text.lines().collect();
        let mut diff = 0;
        let mut rejected = 0;
        for line in &lines {
            let a = run(*which, line, false);
            let b = run(*which, line, true);
            if a.is_none() {
                rejected += 1;
            }
            if a != b {
                if diff < 3 {
                    eprintln!(
                        "  {name} differs: {line:.200}\n    serde:  {a:?}\n    reader: {b:?}"
                    );
                }
                diff += 1;
            }
        }
        all_same &= diff == 0;
        println!(
            "{name:7} {:6} snippets ({:5.1} MB): {diff} differ, {rejected} rejected by both",
            lines.len(),
            text.len() as f64 / 1e6
        );
    }

    // 2. Timing: alternate the two paths, keep the best of each.
    let rounds = 7;
    let (mut total_serde, mut total_reader) = (Duration::ZERO, Duration::ZERO);
    println!(
        "\n{:7} {:>10} {:>10} {:>7}",
        "type", "serde", "reader", "ratio"
    );
    for (which, name, text) in &data {
        let lines: Vec<&str> = text.lines().collect();
        let (mut s, mut r) = (Duration::MAX, Duration::MAX);
        for _ in 0..rounds {
            s = s.min(best_of(1, || {
                parse_all(*which, &lines, false);
            }));
            r = r.min(best_of(1, || {
                parse_all(*which, &lines, true);
            }));
        }
        total_serde += s;
        total_reader += r;
        println!(
            "{name:7} {:>8.2}ms {:>8.2}ms {:>7.3}",
            s.as_secs_f64() * 1e3,
            r.as_secs_f64() * 1e3,
            r.as_secs_f64() / s.as_secs_f64()
        );
    }
    println!(
        "{:7} {:>8.2}ms {:>8.2}ms {:>7.3}",
        "all",
        total_serde.as_secs_f64() * 1e3,
        total_reader.as_secs_f64() * 1e3,
        total_reader.as_secs_f64() / total_serde.as_secs_f64()
    );

    all_same
}

/// Time of one call, best of `reps` alternating with the other path (done by the caller).
fn time_once(f: impl FnOnce()) -> Duration {
    let t = Instant::now();
    f();
    t.elapsed()
}

fn files(root: &std::path::Path) -> bool {
    let Ok(list) = std::fs::read_to_string(root.join("reference/parse-compare/files.txt")) else {
        eprintln!("reader_proto: no reference/parse-compare/files.txt (see the file's doc)");
        return true;
    };
    let files: Vec<(String, Vec<u8>)> = list
        .lines()
        .filter_map(|p| Some((p.to_string(), std::fs::read(p).ok()?)))
        .collect();

    let opts = lottier_format::LoadOptions::default();
    // 1. Same result on every file the prototype reads.
    let (mut same_ok, mut same_err, mut differ) = (0, 0, 0);
    // Files read by the prototype only since B1 (text, fonts, glyphs or slots), timed apart too.
    let mut timed: Vec<(&(String, Vec<u8>), bool)> = Vec::new();
    for f in &files {
        let a = parse_file(&f.1, &opts, false);
        let b = parse_file(&f.1, &opts, true);
        match (&a, &b) {
            (FileResult::Ok(x), FileResult::Ok(y)) if x == y => {
                same_ok += 1;
                let used = &x.report.used;
                let text = [
                    Feature::TextLayer,
                    Feature::Fonts,
                    Feature::Glyphs,
                    Feature::Slots,
                ]
                .into_iter()
                .any(|t| used.contains(t));
                timed.push((f, text));
            }
            (FileResult::Err(_), FileResult::Err(_)) => same_err += 1,
            _ => {
                if differ < 5 {
                    let short = |r: &FileResult| match r {
                        FileResult::Ok(_) => "Ok".to_string(),
                        FileResult::Err(e) => format!("Err({e})"),
                    };
                    eprintln!(
                        "  differs: {}\n    serde:  {}\n    reader: {}",
                        f.0,
                        short(&a),
                        short(&b)
                    );
                }
                differ += 1;
            }
        }
    }
    println!(
        "\nfiles   {} read: {same_ok} same model, {same_err} rejected by both, {differ} differ",
        files.len()
    );

    // 2. Timing: per file, alternate the two paths and keep the best of each.
    let mut rows = Vec::new();
    for &(f, text) in &timed {
        let (mut s, mut r) = (Duration::MAX, Duration::MAX);
        let est = time_once(|| {
            std::hint::black_box(parse_file(&f.1, &opts, false));
        });
        let reps = ((5e-3 / est.as_secs_f64().max(1e-7)) as usize).clamp(3, 200);
        for _ in 0..reps {
            s = s.min(time_once(|| {
                std::hint::black_box(parse_file(&f.1, &opts, false));
            }));
            r = r.min(time_once(|| {
                std::hint::black_box(parse_file(&f.1, &opts, true));
            }));
        }
        rows.push((f.0.as_str(), f.1.len(), s, r, text));
    }
    if rows.is_empty() {
        return differ == 0;
    }
    let total_s: Duration = rows.iter().map(|x| x.2).sum();
    let total_r: Duration = rows.iter().map(|x| x.3).sum();
    let mut ratios: Vec<f64> = rows
        .iter()
        .map(|x| x.3.as_secs_f64() / x.2.as_secs_f64())
        .collect();
    ratios.sort_by(f64::total_cmp);
    let pct = |p: f64| ratios[((ratios.len() - 1) as f64 * p).round() as usize];
    println!(
        "whole   {} files: serde {:.2} ms, reader {:.2} ms, total ratio {:.3}; per-file ratio \
         median {:.3}, p10 {:.3}, p90 {:.3}, min {:.3}, max {:.3}",
        rows.len(),
        total_s.as_secs_f64() * 1e3,
        total_r.as_secs_f64() * 1e3,
        total_r.as_secs_f64() / total_s.as_secs_f64(),
        pct(0.5),
        pct(0.1),
        pct(0.9),
        ratios[0],
        ratios[ratios.len() - 1]
    );
    for (lo, hi, name) in [
        (0, 10_000, "under 10 KB"),
        (10_000, 100_000, "10-100 KB"),
        (100_000, 1_000_000, "100 KB-1 MB"),
        (1_000_000, usize::MAX, "1 MB and over"),
    ] {
        let mut r: Vec<f64> = rows
            .iter()
            .filter(|x| x.1 >= lo && x.1 < hi)
            .map(|x| x.3.as_secs_f64() / x.2.as_secs_f64())
            .collect();
        if r.is_empty() {
            continue;
        }
        r.sort_by(f64::total_cmp);
        println!(
            "whole   {name:13} {:4} files: median ratio {:.3}",
            r.len(),
            r[r.len() / 2]
        );
    }
    for (text, name) in [(true, "text etc."), (false, "no text")] {
        let mut r: Vec<f64> = rows
            .iter()
            .filter(|x| x.4 == text)
            .map(|x| x.3.as_secs_f64() / x.2.as_secs_f64())
            .collect();
        if r.is_empty() {
            continue;
        }
        let s: f64 = rows
            .iter()
            .filter(|x| x.4 == text)
            .map(|x| x.2.as_secs_f64())
            .sum();
        let t: f64 = rows
            .iter()
            .filter(|x| x.4 == text)
            .map(|x| x.3.as_secs_f64())
            .sum();
        r.sort_by(f64::total_cmp);
        println!(
            "whole   {name:13} {:4} files: median ratio {:.3}, total ratio {:.3}, max {:.3}",
            r.len(),
            r[r.len() / 2],
            t / s,
            r[r.len() - 1]
        );
    }
    for want in [
        "rlottie/example/resource/loading.json",
        "lottie-web/test/animations/monster.json",
        "issue_1403.json",
        "skottie-invert-effect.json",
    ] {
        if let Some(x) = rows.iter().find(|x| x.0.ends_with(want)) {
            println!(
                "whole   {want}: serde {:.1} us, reader {:.1} us, ratio {:.3}",
                x.2.as_secs_f64() * 1e6,
                x.3.as_secs_f64() * 1e6,
                x.3.as_secs_f64() / x.2.as_secs_f64()
            );
        }
    }
    if let Ok(out) = std::env::var("PROTO_TSV") {
        let mut tsv = String::new();
        for x in &rows {
            tsv += &format!("{}\t{}\t{}\t{}\n", x.0, x.1, x.2.as_nanos(), x.3.as_nanos());
        }
        let _ = std::fs::write(out, tsv);
    }
    differ == 0
}
