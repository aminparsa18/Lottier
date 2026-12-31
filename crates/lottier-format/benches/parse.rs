//! Parse-speed benchmarks over the corpus listed in `corpus/manifest.toml`.
//!
//! `cargo bench -p lottier-format --bench parse`. Committed files (`corpus/files/`) are always
//! there; the rest comes from `cargo xtask corpus` into `corpus/cache/`. Without the cache, the
//! benchmarks that need it are left out with a message, so a fresh checkout never fails.
//!
//! The comparison with rlottie and tlottie is in `docs/benchmarks.md`.

// A benchmark is test code: a missing or broken manifest should stop it loudly.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used, missing_docs)]

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use divan::Bencher;
use divan::counter::BytesCount;
use lottier_format::LoadOptions;

/// Representative files, by role, as `source/path` from the manifest. Chosen from the
/// 2026-12-24 corpus (docs/benchmarks.md).
const SAMPLES: &[(&str, &str)] = &[
    (
        "smallest",
        "lottie-spec/tests/animations/valid/unknown-layer.json",
    ),
    (
        "median",
        "skia/resources/skottie/skottie-invert-effect.json",
    ),
    // 8.9 MB, almost all of it 145 base64 JPEGs in `data:` URLs.
    ("largest", "lottie-ios/Tests/Samples/Issues/issue_1403.json"),
    // 4.7 MB of shapes and keyframes, no images.
    (
        "largest_no_images",
        "lottie-web/test/animations/monster.json",
    ),
    // 11 text layers and 52 font glyphs.
    ("text_heavy", "lottie-web/test/animations/banner.json"),
    // 2323 shape items.
    ("shape_heavy", "rlottie/example/resource/loading.json"),
];

struct Corpus {
    /// Every manifest file that is present: (`source/path`, bytes, committed).
    files: Vec<(String, Vec<u8>, bool)>,
    /// Manifest files not found locally.
    missing: usize,
}

static CORPUS: LazyLock<Corpus> = LazyLock::new(load_corpus);

fn load_corpus() -> Corpus {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus");
    let text = std::fs::read_to_string(root.join("manifest.toml")).expect("corpus/manifest.toml");
    let manifest: toml::Table = text
        .parse()
        .expect("corpus/manifest.toml is not valid TOML");
    let array = |key: &str| {
        manifest
            .get(key)
            .and_then(toml::Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let str_of = |v: &toml::Value, key: &str| {
        v.get(key)
            .and_then(toml::Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let sources: Vec<(String, bool)> = array("source")
        .iter()
        .map(|s| {
            let committed = s
                .get("committed")
                .and_then(toml::Value::as_bool)
                .unwrap_or(false);
            (str_of(s, "name"), committed)
        })
        .collect();
    let mut files = Vec::new();
    let mut missing = 0;
    for f in array("file") {
        let (source, path) = (str_of(&f, "source"), str_of(&f, "path"));
        // JSON parse speed: the dotLottie archives (M7.7) are left out.
        if !path.ends_with(".json") {
            continue;
        }
        let committed = sources
            .iter()
            .find(|(name, _)| *name == source)
            .is_some_and(|(_, c)| *c);
        let dir: PathBuf = root
            .join(if committed { "files" } else { "cache" })
            .join(&source);
        match std::fs::read(dir.join(&path)) {
            Ok(bytes) => files.push((format!("{source}/{path}"), bytes, committed)),
            Err(_) => missing += 1,
        }
    }
    Corpus { files, missing }
}

fn find(name: &str) -> Option<&'static [u8]> {
    CORPUS
        .files
        .iter()
        .find(|(n, _, _)| n == name)
        .map(|(_, b, _)| b.as_slice())
}

/// The sample roles whose file is present.
fn samples() -> Vec<&'static str> {
    SAMPLES
        .iter()
        .filter(|(_, path)| find(path).is_some())
        .map(|(role, _)| *role)
        .collect()
}

fn parse_all<'a>(bencher: Bencher, files: impl Iterator<Item = &'a [u8]>) {
    let files: Vec<&[u8]> = files.collect();
    let options = LoadOptions::default();
    let bytes: usize = files.iter().map(|f| f.len()).sum();
    bencher.counter(BytesCount::new(bytes)).bench(|| {
        for &f in &files {
            // A few corpus files are rejected on purpose; rejecting is part of the work.
            let _ = divan::black_box(lottier_format::parse_json(divan::black_box(f), &options));
        }
    });
}

fn main() {
    let c = &*CORPUS;
    if c.missing > 0 {
        eprintln!(
            "parse bench: {} corpus files are missing (run `cargo xtask corpus`); \
             benchmarking only the {} present, and skipping `corpus` and absent samples",
            c.missing,
            c.files.len()
        );
    }
    divan::main();
}

/// `["all"]` when every manifest file is present, otherwise nothing, so `corpus` is left out
/// rather than measuring a different set of files.
fn whole() -> Vec<&'static str> {
    if CORPUS.missing == 0 {
        vec!["all"]
    } else {
        Vec::new()
    }
}

/// The whole corpus (531 files, about 31 MB) in one iteration. Needs the cache.
#[divan::bench(args = whole(), sample_count = 20, sample_size = 1)]
fn corpus(bencher: Bencher, _files: &str) {
    parse_all(bencher, CORPUS.files.iter().map(|(_, b, _)| b.as_slice()));
}

/// The committed files only (the Lottie spec's samples): always present.
#[divan::bench]
fn committed(bencher: Bencher) {
    parse_all(
        bencher,
        CORPUS
            .files
            .iter()
            .filter(|(_, _, committed)| *committed)
            .map(|(_, b, _)| b.as_slice()),
    );
}

/// One representative file per role (see `SAMPLES`).
#[divan::bench(args = samples())]
fn sample(bencher: Bencher, role: &str) {
    let path = SAMPLES
        .iter()
        .find(|(r, _)| *r == role)
        .map(|(_, p)| *p)
        .unwrap();
    let bytes = find(path).unwrap();
    let options = LoadOptions::default();
    bencher
        .counter(BytesCount::of_slice(bytes))
        .bench(|| lottier_format::parse_json(divan::black_box(bytes), &options));
}
