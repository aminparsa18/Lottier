//! Development tasks for Lottier, run with `cargo xtask <command>`.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::Deserialize;
use sha2::{Digest, Sha256};

mod bench;
mod golden;
mod golden_corpus;
mod live;
mod mobile;
mod size_compare;
mod stats;
mod svg;
mod wasm;

const USAGE: &str = "\
usage: cargo xtask <command>

commands:
  corpus [--check] [--offline]
                  download the test corpus listed in corpus/manifest.toml into corpus/cache/
                  and verify every file's SHA-256; --check then parses every file and
                  reports which load and which are rejected; --offline only verifies
  golden [--update] [names…]
                  compare Lottier's renders with lottie-web references (FLIP); report in
                  out/golden/; --update renders the references again (needs Node)
  golden --corpus [--update] [filters…]
                  the same over the corpus (planning.md D27): in-scope files at three frames,
                  references in corpus/cache/golden/; --update renders missing ones
  bench-compare [--render] [--ab <rev> | --ab-profile <p>] [--rounds n] [--engines list]
                [--files list] [--no-live]
                  parse (or render) speed: Lottier vs rlottie vs tlottie, the working tree vs
                  <rev>, or release vs profile <p>; report in out/bench-compare/ (--help)
  bench-watch     follow a running bench-compare live, from any terminal
  wasm [--no-images] [--test] [--serve [port]]
                  build the npm package `lottier` into out/wasm/npm/ (needs wasm-bindgen-cli at
                  Cargo.lock's version); --test checks it under Node against native renders;
                  --serve serves the demo page (examples/web) at http://127.0.0.1:8080/
  mobile [--android] [--ios] [--features list]
                  the C library for Android (jniLibs, needs ANDROID_NDK_HOME) and iOS (an
                  XCFramework, macOS only) with the mobile profile and PNG only, into
                  out/mobile/ with sizes.txt
  size-compare    native library size of Lottier, tlottie and rlottie on Android and iOS (needs
                  ANDROID_NDK_HOME, CMake, Ninja, reference/); report and card in
                  out/size-compare/";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(command) = args.first() else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    let rest = args.get(1..).unwrap_or(&[]);
    match command.as_str() {
        "corpus" => match corpus(rest) {
            Ok(code) => code,
            Err(e) => {
                eprintln!("xtask corpus: {e}");
                ExitCode::FAILURE
            }
        },
        "bench-compare" => bench::run(rest),
        "bench-watch" => live::watch(&workspace_root()),
        "golden" => golden::run(rest),
        "wasm" => wasm::run(rest),
        "mobile" => mobile::run(rest),
        "size-compare" => size_compare::run(rest),
        "-h" | "--help" | "help" => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("unknown command `{other}`\n\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct Manifest {
    pub(crate) source: Vec<Source>,
    pub(crate) file: Vec<File>,
}

#[derive(Deserialize)]
pub(crate) struct Source {
    pub(crate) name: String,
    repository: String,
    commit: String,
    license: String,
    committed: bool,
}

#[derive(Deserialize)]
pub(crate) struct File {
    pub(crate) source: String,
    pub(crate) path: String,
    sha256: String,
}

pub(crate) fn workspace_root() -> PathBuf {
    // xtask lives in <root>/xtask.
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default()
}

/// Reads corpus/manifest.toml.
pub(crate) fn corpus_manifest(root: &Path) -> Result<Manifest, String> {
    let text = std::fs::read_to_string(root.join("corpus/manifest.toml"))
        .map_err(|e| format!("corpus/manifest.toml: {e}"))?;
    toml::from_str(&text).map_err(|e| format!("corpus/manifest.toml: {e}"))
}

/// Where a corpus file lives locally: committed files in corpus/files, the rest in the cache.
pub(crate) fn local_path(root: &Path, source: &Source, file: &File) -> PathBuf {
    let dir = if source.committed { "files" } else { "cache" };
    root.join("corpus")
        .join(dir)
        .join(&source.name)
        .join(&file.path)
}

/// Local paths of every corpus file, in manifest order.
fn corpus_files(root: &Path) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(root.join("corpus/manifest.toml"))
        .map_err(|e| format!("corpus/manifest.toml: {e}"))?;
    let manifest: Manifest =
        toml::from_str(&text).map_err(|e| format!("corpus/manifest.toml: {e}"))?;
    let mut files = Vec::new();
    // Speed is compared on JSON, which every engine reads: the dotLottie archives (M7.7) are
    // left out.
    for file in manifest.file.iter().filter(|f| f.path.ends_with(".json")) {
        let source = manifest
            .source
            .iter()
            .find(|s| s.name == file.source)
            .ok_or(format!("{}: unknown source `{}`", file.path, file.source))?;
        files.push(
            local_path(root, source, file)
                .to_string_lossy()
                .into_owned(),
        );
    }
    Ok(files)
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Percent-encodes a repository path for a URL, keeping `/`.
fn encode_path(path: &str) -> String {
    let mut out = String::new();
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn download(url: &str, dest: &Path) -> Result<(), String> {
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = dest.with_extension("part");
    let status = Command::new("curl")
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--retry",
            "3",
            "--output",
        ])
        .arg(&tmp)
        .arg(url)
        .status()
        .map_err(|e| format!("could not run curl: {e}"))?;
    if !status.success() {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("curl failed for {url}"));
    }
    std::fs::rename(&tmp, dest).map_err(|e| format!("{}: {e}", dest.display()))
}

fn corpus(args: &[String]) -> Result<ExitCode, String> {
    let check = args.iter().any(|a| a == "--check");
    let offline = args.iter().any(|a| a == "--offline");
    if let Some(bad) = args.iter().find(|a| *a != "--check" && *a != "--offline") {
        return Err(format!("unknown option `{bad}`"));
    }
    let root = workspace_root();
    let text = std::fs::read_to_string(root.join("corpus/manifest.toml"))
        .map_err(|e| format!("corpus/manifest.toml: {e}"))?;
    let manifest: Manifest =
        toml::from_str(&text).map_err(|e| format!("corpus/manifest.toml: {e}"))?;

    // Fetch and verify, a few files at a time.
    let next = AtomicUsize::new(0);
    let fetched = AtomicUsize::new(0);
    let problems = Mutex::new(Vec::<String>::new());
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(file) = manifest.file.get(i) else {
                        break;
                    };
                    let Some(source) = manifest.source.iter().find(|s| s.name == file.source)
                    else {
                        push(
                            &problems,
                            format!("{}: unknown source `{}`", file.path, file.source),
                        );
                        continue;
                    };
                    if let Err(e) = ensure(&root, source, file, offline, &fetched) {
                        push(&problems, e);
                    }
                }
            });
        }
    });
    let problems = problems.into_inner().unwrap_or_default();
    let total = manifest.file.len();
    println!(
        "corpus: {total} files from {} sources, {} downloaded, {} problems",
        manifest.source.len(),
        fetched.load(Ordering::Relaxed),
        problems.len()
    );
    for s in &manifest.source {
        let n = manifest.file.iter().filter(|f| f.source == s.name).count();
        println!(
            "  {:<12} {n:>4} files  {:<13} {}@{}",
            s.name,
            s.license,
            s.repository,
            &s.commit[..12.min(s.commit.len())]
        );
    }
    for p in &problems {
        eprintln!("  problem: {p}");
    }
    if !problems.is_empty() {
        return Ok(ExitCode::FAILURE);
    }
    if check {
        return Ok(check_parse(&root, &manifest));
    }
    Ok(ExitCode::SUCCESS)
}

fn push(problems: &Mutex<Vec<String>>, p: String) {
    if let Ok(mut v) = problems.lock() {
        v.push(p);
    }
}

/// Makes sure a file is present locally with the right hash.
fn ensure(
    root: &Path,
    source: &Source,
    file: &File,
    offline: bool,
    fetched: &AtomicUsize,
) -> Result<(), String> {
    let dest = local_path(root, source, file);
    let good = |p: &Path| std::fs::read(p).is_ok_and(|b| sha256_hex(&b) == file.sha256);
    if good(&dest) {
        return Ok(());
    }
    if source.committed {
        return Err(format!(
            "{}: committed file missing or changed",
            dest.display()
        ));
    }
    if offline {
        return Err(format!("{}: missing (offline)", dest.display()));
    }
    let url = format!(
        "https://raw.githubusercontent.com/{}/{}/{}",
        source.repository,
        source.commit,
        encode_path(&file.path)
    );
    download(&url, &dest)?;
    fetched.fetch_add(1, Ordering::Relaxed);
    if good(&dest) {
        Ok(())
    } else {
        let _ = std::fs::remove_file(&dest);
        Err(format!("{url}: SHA-256 does not match the manifest"))
    }
}

/// Parses every corpus file and reports which load and which are rejected.
fn check_parse(root: &Path, manifest: &Manifest) -> ExitCode {
    let options = lottier_format::LoadOptions::default();
    let mut loaded = 0;
    let mut rejected = Vec::new();
    let mut unsupported: std::collections::BTreeMap<&'static str, usize> = Default::default();
    let mut warned = 0;
    for file in &manifest.file {
        let Some(source) = manifest.source.iter().find(|s| s.name == file.source) else {
            continue;
        };
        let path = local_path(root, source, file);
        let Ok(bytes) = std::fs::read(&path) else {
            rejected.push(format!("{}/{}: unreadable", source.name, file.path));
            continue;
        };
        // JSON, `.tgs` or dotLottie (its initial animation).
        match lottier_format::parse(&bytes, &options) {
            Ok(c) => {
                loaded += 1;
                for f in c.report.unsupported() {
                    *unsupported.entry(f.name()).or_default() += 1;
                }
                if !c.report.warnings.is_empty() {
                    warned += 1;
                }
            }
            Err(e) => rejected.push(format!("{}/{}: {e}", source.name, file.path)),
        }
    }
    println!(
        "parse: {loaded} loaded ({warned} with warnings), {} rejected, of {}",
        rejected.len(),
        manifest.file.len()
    );
    for r in &rejected {
        println!("  rejected: {r}");
    }
    let mut by_count: Vec<_> = unsupported.into_iter().collect();
    by_count.sort_by_key(|e| std::cmp::Reverse(e.1));
    let list: Vec<String> = by_count.iter().map(|(f, n)| format!("{f} {n}")).collect();
    println!("files using features v1 cannot render: {}", list.join(", "));
    ExitCode::SUCCESS
}
