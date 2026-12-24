//! Prototype comparison: properties read with serde_json visitors vs a hand-written reader.
//!
//! `cargo bench -p lottier-format --features bench-internals --bench reader_proto`
//!
//! Needs the property snippets extracted from the corpus (one JSON value per line, files
//! `f32.jsonl`, `vec2.jsonl`, `vector.jsonl`, `bezier.jsonl`, made by
//! `benches/reader_proto_snippets.py`) in `$PROTO_SNIPPETS`, by default
//! `reference/parse-compare/snippets/`; without them it prints a message and exits. Results:
//! docs/benchmarks.md.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use lottier_format::__proto::{Which, parse_all, run};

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
            return;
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

    // 3. Share of full-file parse time spent on these properties (serde path).
    let list = root.join("reference/parse-compare/files.txt");
    if let Ok(list) = std::fs::read_to_string(list) {
        let files: Vec<Vec<u8>> = list.lines().filter_map(|p| std::fs::read(p).ok()).collect();
        let opts = lottier_format::LoadOptions::default();
        let full = best_of(rounds, || {
            for f in &files {
                let _ = std::hint::black_box(lottier_format::parse_json(f, &opts));
            }
        });
        println!(
            "\nfull parse of {} corpus files: {:.2} ms; these properties (serde): {:.2} ms = {:.0}%",
            files.len(),
            full.as_secs_f64() * 1e3,
            total_serde.as_secs_f64() * 1e3,
            total_serde.as_secs_f64() / full.as_secs_f64() * 100.0
        );
    }
    if !all_same {
        std::process::exit(1);
    }
}
