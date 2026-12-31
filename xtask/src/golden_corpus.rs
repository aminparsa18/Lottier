//! `cargo xtask golden --corpus [--update] [filters…]`: the corpus against lottie-web
//! (planning.md M5.2, D27).
//!
//! Every corpus file (corpus/manifest.toml, downloaded by `cargo xtask corpus`) is parsed and
//! sorted:
//! - **counted**: it loads and its `FeatureReport` uses no feature v1 cannot render and no
//!   image, as a layer or an asset (M7);
//! - **out of scope**: it loads but uses such a feature; rendered and reported, not counted;
//! - **excluded**: listed in `tests/golden/corpus.toml` with `exclude = true` and a reason;
//! - **rejected**: it does not load.
//!
//! Each loaded file is rendered at its in-point, its middle frame and 3/4 of the way through
//! (rounded down), at its own size fitted within 512 px, and compared as fixtures are
//! (`golden.rs`): a counted file passes when every frame is within its threshold, the
//! manifest's default or its own from `tests/golden/corpus.toml` (which needs a reason). A
//! reference lottie-web raised errors on counts as a failure unless the file is excluded.
//! D27's exit is met when at least 90% of the counted files pass; the command fails otherwise.
//!
//! References live in the gitignored cache, `corpus/cache/golden/<source>/<path>-f<frame>-
//! <w>x<h>.png`, with lottie-web's errors beside them in a `.err` file. `--update` renders the
//! missing ones (delete the folder to render all again). The report goes to
//! `out/golden/corpus-<time>/`: `index.html` (failing counted files first, worst first) and
//! `summary.txt`. Filters keep the files whose `source/path` contains any of them.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use lottier_format::Feature;
use serde::Deserialize;

use crate::golden::{self, Job, Outcome};

const EXCEPTIONS: &str = "tests/golden/corpus.toml";
const REFS: &str = "corpus/cache/golden";
/// The largest side a corpus file is rendered at (D27).
const MAX_SIDE: u32 = 512;
/// Where each sampled frame falls between the in-point and the out-point (D27).
const FRAME_POINTS: [f32; 3] = [0.0, 0.5, 0.75];
/// Share of counted files that must pass (D27).
const TARGET: f64 = 0.9;

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Exceptions {
    #[serde(default, rename = "file")]
    files: Vec<Exception>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Exception {
    /// `source/path`, as the report names the file.
    path: String,
    /// Highest mean FLIP that passes, above the default.
    threshold: Option<f32>,
    /// Leave the file out of the count.
    #[serde(default)]
    exclude: bool,
    /// Why: what the report showed.
    reason: String,
}

#[derive(Clone, Debug, PartialEq)]
enum Scope {
    Counted,
    /// Uses features beyond v1 (named).
    Beyond(Vec<&'static str>),
    Excluded(String),
    Rejected(String),
}

struct Entry {
    /// `source/path`, and `#id` for an animation of a dotLottie archive.
    label: String,
    input: PathBuf,
    /// For a dotLottie archive: which animation.
    animation: Option<String>,
    scope: Scope,
    frames: Vec<f32>,
    width: u32,
    height: u32,
    threshold: f32,
}

/// How a loaded file came out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Verdict {
    Passed,
    Failed,
    /// lottie-web raised errors while rendering a reference.
    ReferenceErrors,
    /// A reference is missing (run `--update`).
    Missing,
}

pub fn run(root: &Path, update: bool, filters: &[String]) -> ExitCode {
    match run_inner(root, update, filters) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("xtask golden --corpus: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run_inner(root: &Path, update: bool, filters: &[String]) -> Result<ExitCode, String> {
    let entries = entries(root, filters)?;
    if entries.is_empty() {
        return Err("no corpus file matches".into());
    }
    if update {
        let jobs: Vec<Job> = entries
            .iter()
            .flat_map(|e| jobs(root, e))
            .filter(|j| !j.reference.exists())
            .collect();
        if jobs.is_empty() {
            println!("every reference is there (delete {REFS}/ to render them again)");
            return Ok(ExitCode::SUCCESS);
        }
        println!(
            "rendering {} missing references with lottie-web…",
            jobs.len()
        );
        return Ok(if golden::update_refs(root, &jobs)? {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        });
    }
    compare(root, &entries)
}

/// Every corpus file matching `filters`, sorted into scopes, with its frames and size.
fn entries(root: &Path, filters: &[String]) -> Result<Vec<Entry>, String> {
    let manifest = crate::corpus_manifest(root)?;
    let default = golden::default_threshold(root)?;
    let exceptions = exceptions(root, default)?;
    let mut out = Vec::new();
    for file in &manifest.file {
        let label = format!("{}/{}", file.source, file.path);
        if !filters.is_empty() && !filters.iter().any(|f| label.contains(f.as_str())) {
            continue;
        }
        let source = manifest
            .source
            .iter()
            .find(|s| s.name == file.source)
            .ok_or(format!("{label}: unknown source"))?;
        let input = crate::local_path(root, source, file);
        let bytes = std::fs::read(&input)
            .map_err(|e| format!("{}: {e} (run `cargo xtask corpus` first)", input.display()))?;
        // A dotLottie archive counts once per animation, as `path#id`, rendered through
        // `Composition::from_dotlottie` (planning.md M7.7).
        let animations: Vec<Option<String>> = if bytes.starts_with(b"PK\x03\x04") {
            match lottier::DotLottie::read(&bytes, &Default::default()) {
                Ok(dl) => dl
                    .manifest()
                    .animations
                    .iter()
                    .map(|a| Some(a.id.clone()))
                    .collect(),
                Err(_) => vec![None],
            }
        } else {
            vec![None]
        };
        for animation in animations {
            let label = match &animation {
                Some(id) => format!("{label}#{id}"),
                None => label.clone(),
            };
            let exception = exceptions.iter().find(|e| e.path == label);
            let threshold = exception.and_then(|e| e.threshold).unwrap_or(default);
            let mut entry = Entry {
                label,
                input: input.clone(),
                animation: animation.clone(),
                scope: Scope::Counted,
                frames: Vec::new(),
                width: 0,
                height: 0,
                threshold,
            };
            let comp = match golden::load(&input, animation.as_deref()) {
                Ok(c) => c,
                Err(e) => {
                    entry.scope = Scope::Rejected(e);
                    out.push(entry);
                    continue;
                }
            };
            (entry.width, entry.height) = fit(comp.width(), comp.height());
            entry.frames = frames(comp.in_point(), comp.out_point());
            let report = comp.feature_report();
            // Embedded images are drawn since M7.4; external ones stay out (`unsupported`):
            // the corpus does not hold their files.
            let beyond: Vec<&'static str> = report.unsupported().map(Feature::name).collect();
            entry.scope = match exception {
                Some(e) if e.exclude => Scope::Excluded(e.reason.clone()),
                _ if !beyond.is_empty() => Scope::Beyond(beyond),
                _ => Scope::Counted,
            };
            out.push(entry);
        }
    }
    // An exception naming no corpus file is stale (only checked over the whole corpus).
    if filters.is_empty()
        && let Some(e) = exceptions
            .iter()
            .find(|e| !out.iter().any(|f| f.label == e.path))
    {
        return Err(format!("{EXCEPTIONS}: {} is not a corpus file", e.path));
    }
    Ok(out)
}

fn exceptions(root: &Path, default: f32) -> Result<Vec<Exception>, String> {
    let path = root.join(EXCEPTIONS);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{EXCEPTIONS}: {e}")),
    };
    let ex: Exceptions = toml::from_str(&text).map_err(|e| format!("{EXCEPTIONS}: {e}"))?;
    for e in &ex.files {
        if e.reason.trim().is_empty() {
            return Err(format!("{EXCEPTIONS}: {}: the reason is empty", e.path));
        }
        if e.threshold.is_some_and(|t| t <= default) {
            return Err(format!(
                "{EXCEPTIONS}: {}: a threshold must be above the default {default}",
                e.path
            ));
        }
    }
    Ok(ex.files)
}

/// The composition's size, scaled down to fit within `MAX_SIDE` (never up).
fn fit(w: u32, h: u32) -> (u32, u32) {
    let side = w.max(h).max(1);
    if side <= MAX_SIDE {
        return (w.max(1), h.max(1));
    }
    let scale = f64::from(MAX_SIDE) / f64::from(side);
    let s = |v: u32| ((f64::from(v) * scale).round() as u32).max(1);
    (s(w), s(h))
}

/// The in-point, the middle and 3/4 of the way to the out-point, rounded down, without
/// repeats (a file of one frame has one).
fn frames(ip: f32, op: f32) -> Vec<f32> {
    let span = if op > ip { op - ip } else { 0.0 };
    let mut out: Vec<f32> = Vec::new();
    for k in FRAME_POINTS {
        let f = (ip + span * k).floor();
        if !out.contains(&f) {
            out.push(f);
        }
    }
    out
}

/// A label made safe for one file name.
fn file_name(label: &str) -> String {
    label
        .chars()
        .map(|c| match c {
            '/' | '\\' | ' ' => '_',
            c => c,
        })
        .collect()
}

fn jobs(root: &Path, e: &Entry) -> Vec<Job> {
    if matches!(e.scope, Scope::Rejected(_)) {
        return Vec::new();
    }
    let stem = e.label.strip_suffix(".json").unwrap_or(&e.label);
    e.frames
        .iter()
        .map(|&frame| {
            let suffix = format!("-f{frame}-{}x{}", e.width, e.height);
            let reference = root.join(REFS).join(format!("{stem}{suffix}.png"));
            Job {
                name: format!("{}{suffix}", file_name(stem)),
                input: e.input.clone(),
                animation: e.animation.clone(),
                frame,
                width: e.width,
                height: e.height,
                error_file: Some(reference.with_extension("err")),
                reference,
                threshold: e.threshold,
            }
        })
        .collect()
}

/// One loaded file's frames, compared.
struct FileResult<'a> {
    entry: &'a Entry,
    outcomes: Vec<Outcome>,
    verdict: Verdict,
    /// The first lottie-web error, when there was one.
    error: Option<String>,
}

impl FileResult<'_> {
    fn worst(&self) -> f32 {
        self.outcomes
            .iter()
            .filter_map(Outcome::score)
            .fold(0.0, f32::max)
    }
}

fn compare(root: &Path, entries: &[Entry]) -> Result<ExitCode, String> {
    let stamp =
        crate::bench::command_text("date", &["+%Y%m%d-%H%M%S"]).unwrap_or_else(|| "run".into());
    let out = root.join("out/golden").join(format!("corpus-{stamp}"));
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;

    // Every frame of every loaded file, compared on all cores.
    let all: Vec<(usize, Job)> = entries
        .iter()
        .enumerate()
        .flat_map(|(i, e)| jobs(root, e).into_iter().map(move |j| (i, j)))
        .collect();
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<Result<Outcome, String>>>> =
        Mutex::new((0..all.len()).map(|_| None).collect());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some((_, job)) = all.get(i) else { break };
                    let r = golden::compare_one(job, &out);
                    if let Ok(mut v) = results.lock()
                        && let Some(slot) = v.get_mut(i)
                    {
                        *slot = Some(r);
                    }
                }
            });
        }
    });
    let results = results.into_inner().map_err(|_| "a worker panicked")?;

    let mut files: Vec<FileResult<'_>> = Vec::new();
    for ((i, job), r) in all.iter().zip(results) {
        let outcome = r.ok_or("a frame was not compared")??;
        let entry = entries.get(*i).ok_or("bad index")?;
        if files.last().is_none_or(|f| !std::ptr::eq(f.entry, entry)) {
            files.push(FileResult {
                entry,
                outcomes: Vec::new(),
                verdict: Verdict::Passed,
                error: None,
            });
        }
        let Some(f) = files.last_mut() else { continue };
        let error = job
            .error_file
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok());
        let verdict = if let Some(e) = error {
            f.error
                .get_or_insert_with(|| e.lines().next().unwrap_or("").to_owned());
            Verdict::ReferenceErrors
        } else if outcome.score().is_none() {
            Verdict::Missing
        } else if outcome.passed() {
            Verdict::Passed
        } else {
            Verdict::Failed
        };
        f.verdict = f.verdict.max(verdict);
        f.outcomes.push(outcome);
    }

    let summary = summary(entries, &files);
    print!("{summary}");
    std::fs::write(out.join("summary.txt"), &summary)
        .map_err(|e| format!("{}: {e}", out.display()))?;
    let report = out.join("index.html");
    std::fs::write(&report, html(entries, &files, &summary))
        .map_err(|e| format!("{}: {e}", report.display()))?;
    println!(
        "report: {}",
        report.strip_prefix(root).unwrap_or(&report).display()
    );
    let counted = files
        .iter()
        .filter(|f| f.entry.scope == Scope::Counted)
        .count();
    let passed = files
        .iter()
        .filter(|f| f.entry.scope == Scope::Counted && f.verdict == Verdict::Passed)
        .count();
    let met = counted > 0 && passed as f64 >= TARGET * counted as f64;
    Ok(if met {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn summary(entries: &[Entry], files: &[FileResult<'_>]) -> String {
    let counted: Vec<&FileResult<'_>> = files
        .iter()
        .filter(|f| f.entry.scope == Scope::Counted)
        .collect();
    let n = |v: Verdict| counted.iter().filter(|f| f.verdict == v).count();
    let passed = n(Verdict::Passed);
    let rate = if counted.is_empty() {
        0.0
    } else {
        100.0 * passed as f64 / counted.len() as f64
    };
    let mut by_feature: BTreeMap<&str, usize> = BTreeMap::new();
    let mut out_of_scope = 0;
    let mut excluded = 0;
    let mut rejected = Vec::new();
    for e in entries {
        match &e.scope {
            Scope::Beyond(fs) => {
                out_of_scope += 1;
                for f in fs {
                    *by_feature.entry(f).or_default() += 1;
                }
            }
            Scope::Excluded(_) => excluded += 1,
            Scope::Rejected(why) => rejected.push(format!("{}: {why}", e.label)),
            Scope::Counted => {}
        }
    }
    let mut by_feature: Vec<_> = by_feature.into_iter().collect();
    by_feature.sort_by_key(|e| std::cmp::Reverse(e.1));
    let features: Vec<String> = by_feature.iter().map(|(f, c)| format!("{f} {c}")).collect();

    let mut s = String::new();
    let _ = writeln!(
        s,
        "corpus: {} files: {} counted, {out_of_scope} out of scope, {excluded} excluded, {} rejected",
        entries.len(),
        counted.len(),
        rejected.len()
    );
    let _ = writeln!(
        s,
        "counted: {passed} pass ({rate:.1}%), {} fail, {} with lottie-web errors, {} missing a reference; \
         target {:.0}% (D27): {}",
        n(Verdict::Failed),
        n(Verdict::ReferenceErrors),
        n(Verdict::Missing),
        TARGET * 100.0,
        if rate >= TARGET * 100.0 && !counted.is_empty() {
            "met"
        } else {
            "not met"
        }
    );
    let _ = writeln!(s, "out of scope, by feature: {}", features.join(", "));
    for r in &rejected {
        let _ = writeln!(s, "rejected: {r}");
    }
    let mut failing: Vec<&&FileResult<'_>> = counted
        .iter()
        .filter(|f| f.verdict != Verdict::Passed)
        .collect();
    failing.sort_by(|a, b| b.worst().total_cmp(&a.worst()));
    if !failing.is_empty() {
        let _ = writeln!(s, "counted files that fail, worst first:");
    }
    for f in failing {
        let what = match f.verdict {
            Verdict::Failed => format!("{:.4} (limit {:.4})", f.worst(), f.entry.threshold),
            Verdict::ReferenceErrors => format!(
                "lottie-web errors: {}",
                f.error.as_deref().unwrap_or_default()
            ),
            Verdict::Missing => "missing reference (run --update)".into(),
            Verdict::Passed => String::new(),
        };
        let _ = writeln!(s, "  {:<72} {what}", f.entry.label);
    }
    s
}

fn html(entries: &[Entry], files: &[FileResult<'_>], summary: &str) -> String {
    let mut s = golden::html_head("Lottier against lottie-web: corpus");
    let escape = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;");
    let _ = write!(s, "<pre>{}</pre>", escape(summary));
    let section = |s: &mut String, title: &str, mut list: Vec<&FileResult<'_>>| {
        if list.is_empty() {
            return;
        }
        list.sort_by(|a, b| b.worst().total_cmp(&a.worst()));
        let _ = write!(s, "<h2>{title} ({})</h2>{}", list.len(), golden::TABLE_HEAD);
        for f in list {
            let note = match (&f.entry.scope, &f.error) {
                (_, Some(e)) => format!(" (lottie-web: {})", escape(e)),
                (Scope::Beyond(fs), _) => format!(" (uses {})", fs.join(", ")),
                (Scope::Excluded(why), _) => format!(" (excluded: {})", escape(why)),
                _ => String::new(),
            };
            let _ = write!(
                s,
                "<tr><th colspan=6>{}{note}</th></tr>",
                escape(&f.entry.label)
            );
            for o in &f.outcomes {
                s.push_str(&golden::html_row(o));
            }
        }
        s.push_str("</table>");
    };
    let counted = |f: &&FileResult<'_>| f.entry.scope == Scope::Counted;
    section(
        &mut s,
        "Counted, failing",
        files
            .iter()
            .filter(|f| counted(f) && f.verdict != Verdict::Passed)
            .collect(),
    );
    section(
        &mut s,
        "Counted, passing",
        files
            .iter()
            .filter(|f| counted(f) && f.verdict == Verdict::Passed)
            .collect(),
    );
    section(
        &mut s,
        "Out of scope",
        files
            .iter()
            .filter(|f| matches!(f.entry.scope, Scope::Beyond(_)))
            .collect(),
    );
    section(
        &mut s,
        "Excluded",
        files
            .iter()
            .filter(|f| matches!(f.entry.scope, Scope::Excluded(_)))
            .collect(),
    );
    let rejected: Vec<&Entry> = entries
        .iter()
        .filter(|e| matches!(e.scope, Scope::Rejected(_)))
        .collect();
    if !rejected.is_empty() {
        let _ = write!(s, "<h2>Rejected ({})</h2><ul>", rejected.len());
        for e in rejected {
            if let Scope::Rejected(why) = &e.scope {
                let _ = write!(s, "<li>{}: {}</li>", escape(&e.label), escape(why));
            }
        }
        s.push_str("</ul>");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_fit_within_512_and_never_grow() {
        assert_eq!(fit(100, 50), (100, 50));
        assert_eq!(fit(512, 512), (512, 512));
        assert_eq!(fit(1024, 768), (512, 384));
        assert_eq!(fit(1920, 1080), (512, 288));
        assert_eq!(fit(3000, 1), (512, 1));
        assert_eq!(fit(0, 0), (1, 1));
    }

    #[test]
    fn frames_at_in_point_middle_and_three_quarters() {
        assert_eq!(frames(0.0, 60.0), [0.0, 30.0, 45.0]);
        assert_eq!(frames(10.0, 21.0), [10.0, 15.0, 18.0]);
        // Rounded down, repeats dropped: a two-frame file has frames 0 and 1 only once each.
        assert_eq!(frames(0.0, 2.0), [0.0, 1.0]);
        assert_eq!(frames(5.0, 5.0), [5.0]);
        assert_eq!(frames(5.0, 1.0), [5.0]);
    }

    #[test]
    fn exceptions_need_a_reason_and_a_higher_threshold() {
        let parse = |t: &str| -> Result<Exceptions, String> {
            toml::from_str(t).map_err(|e| e.to_string())
        };
        assert!(parse("").unwrap().files.is_empty());
        assert!(parse("[[file]]\npath = \"a\"\nthreshold = 0.05").is_err());
        assert!(parse("[[file]]\npath = \"a\"\nreason = \"x\"\nfoo = 1").is_err());
        let ok = parse("[[file]]\npath = \"a\"\nexclude = true\nreason = \"x\"").unwrap();
        assert!(ok.files[0].exclude);
    }

    #[test]
    fn labels_become_one_file_name() {
        assert_eq!(file_name("skia/a b/c.json"), "skia_a_b_c.json");
    }
}
