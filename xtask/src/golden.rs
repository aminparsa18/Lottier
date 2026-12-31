//! `cargo xtask golden [--update] [names…]`: Lottier's renders against lottie-web references
//! (planning.md §5, D21).
//!
//! `tests/golden/manifest.toml` lists the cases: a Lottie file, the frames to check, an output
//! size and an optional threshold. References are `tests/golden/refs/<stem>-f<frame>-<w>x<h>.png`,
//! made by lottie-web's SVG renderer in headless Chromium (`tools/golden/render.mjs`, Node)
//! with `--update`, and committed, so comparing needs no Node.
//!
//! Comparing renders each frame with Lottier, composites both images over black and over white
//! (references have straight alpha, Lottier premultiplied) and scores each pair with FLIP
//! (`flip.rs`); a case's score is the worse of the two. A case passes when its score is at most
//! its threshold. An HTML report (reference, Lottier, FLIP error map, side by side) goes to
//! `out/golden/<time>/index.html`.

use std::io::{BufWriter, Cursor};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use lottier::{Composition, PixelFormat, Player, Surface};
use serde::Deserialize;

use lottier_cli::flip::{self, DEFAULT_PPD, Rgb, magma};

const MANIFEST: &str = "tests/golden/manifest.toml";
const REFS: &str = "tests/golden/refs";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    /// The threshold of a case that gives none (mean FLIP).
    default_threshold: f32,
    #[serde(rename = "case")]
    cases: Vec<Case>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    /// The Lottie file, from the workspace root.
    file: String,
    /// Frames to compare.
    frames: Vec<f32>,
    /// Output size; the composition's size when missing.
    size: Option<[u32; 2]>,
    /// Highest mean FLIP that passes; the manifest's default when missing.
    threshold: Option<f32>,
    /// Why the threshold is above the default (required then).
    reason: Option<String>,
    /// For a dotLottie file: which animation (its initial one when missing).
    animation: Option<String>,
}

impl Case {
    /// The case's name: the file's stem, and the animation after `#` when one is named.
    fn stem(&self) -> String {
        let file = Path::new(&self.file)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("case");
        match &self.animation {
            Some(a) => format!("{file}#{a}"),
            None => file.to_owned(),
        }
    }
}

/// One frame of one case to compare.
pub(crate) struct Job {
    /// Names the frame in output and report files (no `/`).
    pub(crate) name: String,
    pub(crate) input: PathBuf,
    /// For a dotLottie input: which animation (the initial one when `None`).
    pub(crate) animation: Option<String>,
    pub(crate) frame: f32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) reference: PathBuf,
    /// Where lottie-web's errors for this reference are kept; `None` makes them fail
    /// `--update` instead (our own fixtures must render cleanly).
    pub(crate) error_file: Option<PathBuf>,
    pub(crate) threshold: f32,
}

pub fn run(args: &[String]) -> ExitCode {
    let mut update = false;
    let mut corpus = false;
    let mut names = Vec::new();
    for a in args {
        match a.as_str() {
            "--update" => update = true,
            "--corpus" => corpus = true,
            "-h" | "--help" => {
                println!(
                    "usage: cargo xtask golden [--update] [names…]\n       \
                     cargo xtask golden --corpus [--update] [filters…]\n\n\
                     compares Lottier's renders of the cases in {MANIFEST} with lottie-web\n\
                     references in {REFS}/ and writes a report to out/golden/<time>/;\n\
                     --update renders the references again (needs Node: see tools/golden/README.md);\n\
                     names (file stems) limit either to those cases;\n\
                     --corpus compares corpus files instead (planning.md D27): see golden_corpus.rs"
                );
                return ExitCode::SUCCESS;
            }
            s if s.starts_with('-') => {
                eprintln!("xtask golden: unknown option `{s}`");
                return ExitCode::FAILURE;
            }
            s => names.push(s.to_owned()),
        }
    }
    let root = crate::workspace_root();
    if corpus {
        return crate::golden_corpus::run(&root, update, &names);
    }
    let result = jobs(&root, &names).and_then(|jobs| {
        if update {
            update_refs(&root, &jobs)
        } else {
            compare(&root, &jobs)
        }
    });
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("xtask golden: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The manifest's default threshold, which corpus files share (planning.md D27).
pub(crate) fn default_threshold(root: &Path) -> Result<f32, String> {
    let text =
        std::fs::read_to_string(root.join(MANIFEST)).map_err(|e| format!("{MANIFEST}: {e}"))?;
    let manifest: Manifest = toml::from_str(&text).map_err(|e| format!("{MANIFEST}: {e}"))?;
    Ok(manifest.default_threshold)
}

fn jobs(root: &Path, names: &[String]) -> Result<Vec<Job>, String> {
    let text =
        std::fs::read_to_string(root.join(MANIFEST)).map_err(|e| format!("{MANIFEST}: {e}"))?;
    let manifest: Manifest = toml::from_str(&text).map_err(|e| format!("{MANIFEST}: {e}"))?;
    let mut jobs = Vec::new();
    for case in &manifest.cases {
        let stem = case.stem();
        let stem = stem.as_str();
        if !names.is_empty() && !names.iter().any(|n| n == stem) {
            continue;
        }
        let threshold = case.threshold.unwrap_or(manifest.default_threshold);
        if threshold > manifest.default_threshold && case.reason.is_none() {
            return Err(format!(
                "{MANIFEST}: {stem}: a threshold above the default needs a `reason`"
            ));
        }
        let input = root.join(&case.file);
        let [width, height] = match case.size {
            Some(s) => s,
            None => {
                let comp = load(&input, case.animation.as_deref())?;
                [comp.width(), comp.height()]
            }
        };
        if case.frames.is_empty() {
            return Err(format!("{MANIFEST}: {stem}: no frames"));
        }
        for &frame in &case.frames {
            let name = format!("{stem}-f{frame}-{width}x{height}");
            jobs.push(Job {
                reference: root.join(REFS).join(format!("{name}.png")),
                error_file: None,
                name,
                input: input.clone(),
                animation: case.animation.clone(),
                frame,
                width,
                height,
                threshold,
            });
        }
    }
    if jobs.is_empty() {
        return Err("no case matches".into());
    }
    Ok(jobs)
}

/// Renders the references with lottie-web (Node and Playwright).
pub(crate) fn update_refs(root: &Path, jobs: &[Job]) -> Result<bool, String> {
    let tool = root.join("tools/golden");
    if !tool.join("node_modules").is_dir() {
        return Err("tools/golden/node_modules is missing: run `npm ci` and \
             `npx playwright install chromium-headless-shell` in tools/golden"
            .into());
    }
    let out = root.join("out/golden");
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let unpacked = out.join("unpacked");
    let mut list: Vec<serde_json::Value> = Vec::with_capacity(jobs.len());
    for j in jobs {
        let input = lottie_web_input(j, &unpacked)?;
        let mut v = serde_json::json!({
            "input": input, "frame": j.frame, "width": j.width,
            "height": j.height, "output": j.reference,
        });
        if let (Some(e), Some(map)) = (&j.error_file, v.as_object_mut()) {
            map.insert("error_file".into(), serde_json::json!(e));
        }
        list.push(v);
    }
    let jobs_file = out.join("jobs.json");
    std::fs::write(&jobs_file, serde_json::Value::Array(list).to_string())
        .map_err(|e| format!("{}: {e}", jobs_file.display()))?;
    let status = Command::new("node")
        .arg(tool.join("render.mjs"))
        .arg(&jobs_file)
        .status()
        .map_err(|e| format!("node: {e} (is Node installed?)"))?;
    if !status.success() {
        return Err(format!("node render.mjs failed ({status})"));
    }
    println!("{} references rendered", jobs.len());
    Ok(true)
}

/// One compared frame.
pub(crate) struct Outcome {
    pub(crate) name: String,
    pub(crate) threshold: f32,
    /// Mean FLIP over black and over white; `None` when the reference is missing.
    pub(crate) scores: Option<(f32, f32)>,
}

impl Outcome {
    pub(crate) fn score(&self) -> Option<f32> {
        self.scores.map(|(b, w)| b.max(w))
    }

    pub(crate) fn passed(&self) -> bool {
        self.score().is_some_and(|s| s <= self.threshold)
    }
}

fn compare(root: &Path, jobs: &[Job]) -> Result<bool, String> {
    let stamp =
        crate::bench::command_text("date", &["+%Y%m%d-%H%M%S"]).unwrap_or_else(|| "run".into());
    let out = root.join("out/golden").join(stamp);
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut outcomes = Vec::new();
    for job in jobs {
        outcomes.push(compare_one(job, &out)?);
    }

    let report = out.join("index.html");
    std::fs::write(&report, html(&outcomes)).map_err(|e| format!("{}: {e}", report.display()))?;
    let mut ok = true;
    println!("{:<44} {:>8} {:>8} {:>9}", "case", "FLIP", "limit", "");
    for o in &outcomes {
        let verdict = match o.score() {
            None => "MISSING",
            Some(_) if o.passed() => "ok",
            Some(_) => "FAIL",
        };
        ok &= o.passed();
        let score = o.score().map_or("-".into(), |s| format!("{s:.4}"));
        println!(
            "{:<44} {score:>8} {:>8.4} {verdict:>9}",
            o.name, o.threshold
        );
    }
    println!(
        "report: {}",
        report.strip_prefix(root).unwrap_or(&report).display()
    );
    if outcomes.iter().any(|o| o.scores.is_none()) {
        println!("missing references: run `cargo xtask golden --update`");
    }
    Ok(ok)
}

/// Renders `job` with Lottier and scores it against its reference, writing Lottier's image,
/// a copy of the reference and the FLIP map into `out`.
pub(crate) fn compare_one(job: &Job, out: &Path) -> Result<Outcome, String> {
    let ours = render(job)?;
    write_png(
        &out.join(format!("{}-lottier.png", job.name)),
        job.width,
        job.height,
        &unpremultiply(&ours),
    )?;
    let missing = Outcome {
        name: job.name.clone(),
        threshold: job.threshold,
        scores: None,
    };
    let Ok(reference) = read_png(&job.reference) else {
        return Ok(missing);
    };
    if (reference.width, reference.height) != (job.width as usize, job.height as usize) {
        return Err(format!(
            "{}: {}x{}, expected {}x{} (run --update)",
            job.reference.display(),
            reference.width,
            reference.height,
            job.width,
            job.height
        ));
    }
    std::fs::copy(
        &job.reference,
        out.join(format!("{}-lottie-web.png", job.name)),
    )
    .map_err(|e| format!("{}: {e}", job.reference.display()))?;
    let (w, h) = (job.width as usize, job.height as usize);
    let score = |bg: f32| {
        let r = Rgb::over_straight(&reference.rgba, w, h, bg);
        let t = Rgb::over_premul(&ours, w, h, bg);
        flip::flip(&r, &t, DEFAULT_PPD)
            .ok_or_else(|| format!("{}: sizes differ", job.reference.display()))
    };
    let (black, white) = (score(0.0)?, score(1.0)?);
    let map: Vec<f32> = black
        .errors
        .iter()
        .zip(&white.errors)
        .map(|(a, b)| a.max(*b))
        .collect();
    write_png(
        &out.join(format!("{}-flip.png", job.name)),
        job.width,
        job.height,
        &magma(&map),
    )?;
    Ok(Outcome {
        scores: Some((black.mean, white.mean)),
        ..missing
    })
}

/// Loads a Lottie file through Lottier's own readers: JSON, `.tgs`, or animation `animation`
/// of a dotLottie archive (its initial one when `None`).
pub(crate) fn load(input: &Path, animation: Option<&str>) -> Result<Composition, String> {
    let shown = input.display();
    let bytes = std::fs::read(input).map_err(|e| format!("{shown}: {e}"))?;
    let comp = match animation {
        Some(id) => {
            let dl = lottier::DotLottie::read(&bytes, &Default::default())
                .map_err(|e| format!("{shown}: {e}"))?;
            Composition::from_dotlottie(&dl, id)
        }
        None => Composition::from_slice(&bytes),
    };
    comp.map_err(|e| match animation {
        Some(id) => format!("{shown}#{id}: {e}"),
        None => format!("{shown}: {e}"),
    })
}

/// What lottie-web is given for a job: the JSON itself, or for a container the JSON taken out
/// of it, with a dotLottie archive's images inlined as data URLs (lottie-web reads neither
/// container), written to `dir`.
fn lottie_web_input(job: &Job, dir: &Path) -> Result<PathBuf, String> {
    let shown = job.input.display();
    let bytes = std::fs::read(&job.input).map_err(|e| format!("{shown}: {e}"))?;
    let options = lottier::LoadOptions::default();
    let json = if bytes.starts_with(&[0x1F, 0x8B]) {
        lottier_format::gunzip(&bytes, &options).map_err(|e| format!("{shown}: {e}"))?
    } else if bytes.starts_with(b"PK\x03\x04") {
        let dl = lottier::DotLottie::read(&bytes, &options).map_err(|e| format!("{shown}: {e}"))?;
        let id = job.animation.as_deref().unwrap_or(dl.initial_id());
        let raw = dl
            .animation_json(id)
            .map_err(|e| format!("{shown}#{id}: {e}"))?;
        let mut doc: serde_json::Value =
            serde_json::from_slice(&raw).map_err(|e| format!("{shown}#{id}: {e}"))?;
        if let Some(assets) = doc.get_mut("assets").and_then(|a| a.as_array_mut()) {
            for a in assets {
                let p = a.get("p").and_then(|p| p.as_str()).unwrap_or("");
                if p.is_empty() || p.starts_with("data:") {
                    continue;
                }
                let u = a.get("u").and_then(|u| u.as_str()).unwrap_or("");
                let Some(Ok(image)) = dl.image(u, p) else {
                    continue;
                };
                let url = format!("data:{};base64,{}", mime(p), base64(&image));
                a["p"] = url.into();
                a["u"] = "".into();
                a["e"] = 1.into();
            }
        }
        doc.to_string().into_bytes()
    } else {
        return Ok(job.input.clone());
    };
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let out = dir.join(format!("{}.json", job.name));
    std::fs::write(&out, json).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(out)
}

fn mime(file: &str) -> &'static str {
    match file
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

/// Standard base64 with padding.
fn base64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let b = |i: usize| u32::from(c.get(i).copied().unwrap_or(0));
        let n = (b(0) << 16) | (b(1) << 8) | b(2);
        for k in 0..4 {
            out.push(if k <= c.len() {
                char::from(
                    A.get((n >> (18 - 6 * k) & 63) as usize)
                        .copied()
                        .unwrap_or(b'='),
                )
            } else {
                '='
            });
        }
    }
    out
}

/// Lottier's premultiplied RGBA render of a job.
fn render(job: &Job) -> Result<Vec<u8>, String> {
    let comp = load(&job.input, job.animation.as_deref())?;
    let (w, h) = (job.width as usize, job.height as usize);
    let mut px = vec![0; w * h * 4];
    let mut surface = Surface::new(
        &mut px,
        job.width,
        job.height,
        w * 4,
        PixelFormat::Rgba8Premul,
    )
    .map_err(|e| format!("{}: {e}", job.name))?;
    Player::new(comp)
        .render(job.frame, &mut surface)
        .map_err(|e| format!("{}: {e}", job.name))?;
    Ok(px)
}

fn unpremultiply(px: &[u8]) -> Vec<u8> {
    px.as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[r, g, b, a]| {
            let a32 = u32::from(a);
            let u = |c: u8| match a32 {
                0 => 0,
                _ => ((u32::from(c) * 255 + a32 / 2) / a32).min(255) as u8,
            };
            [u(r), u(g), u(b), a]
        })
        .collect()
}

/// The report page's head: style and title.
pub(crate) fn html_head(title: &str) -> String {
    format!(
        "<!doctype html><meta charset=utf-8><title>{title}</title><style>\
         body{{font:14px system-ui;margin:24px;background:#f4f4f4}}\
         table{{border-collapse:collapse}}td,th{{padding:6px 10px;text-align:left;vertical-align:top}}\
         tr{{border-bottom:1px solid #ddd}}.fail{{color:#b00;font-weight:600}}.ok{{color:#070}}\
         img{{image-rendering:pixelated;width:200px;background:\
         repeating-conic-gradient(#ccc 0 25%,#fff 0 50%) 0 0/16px 16px}}\
         </style><h1>{title}</h1>\
         <p>FLIP: worse of the images composited over black and over white (0 identical, 1 \
         opposite). Error map: the larger error per pixel of the two.</p>"
    )
}

/// A report table's header row.
pub(crate) const TABLE_HEAD: &str = "<table><tr><th>case</th><th>FLIP</th><th>limit</th>\
     <th>lottie-web</th><th>Lottier</th><th>FLIP map</th></tr>";

/// One report row: the frame's scores and its three images.
pub(crate) fn html_row(o: &Outcome) -> String {
    let (class, score) = match o.score() {
        None => ("fail", "missing reference".to_owned()),
        Some(v) => (
            if o.passed() { "ok" } else { "fail" },
            format!(
                "{v:.4}<br><small>black {:.4}<br>white {:.4}</small>",
                o.scores.map_or(0.0, |s| s.0),
                o.scores.map_or(0.0, |s| s.1)
            ),
        ),
    };
    let n = &o.name;
    format!(
        "<tr><td>{n}</td><td class={class}>{score}</td><td>{:.4}</td>\
         <td><img src=\"{n}-lottie-web.png\"></td><td><img src=\"{n}-lottier.png\"></td>\
         <td><img src=\"{n}-flip.png\"></td></tr>",
        o.threshold
    )
}

fn html(outcomes: &[Outcome]) -> String {
    let mut s = html_head("Lottier against lottie-web");
    s.push_str(TABLE_HEAD);
    for o in outcomes {
        s.push_str(&html_row(o));
    }
    s.push_str("</table>");
    s
}

/// A decoded PNG as straight 8-bit RGBA.
pub struct Png {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

pub fn read_png(path: &Path) -> Result<Png, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let size = reader.output_buffer_size().ok_or("PNG too large")?;
    let mut buf = vec![0; size];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    buf.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[r, g, b]| [r, g, b, 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buf
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|&[v, a]| [v, v, v, a])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&v| [v, v, v, 255]).collect(),
        png::ColorType::Indexed => return Err(format!("{}: palette not expanded", path.display())),
    };
    Ok(Png {
        width: info.width as usize,
        height: info.height as usize,
        rgba,
    })
}

fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut enc = png::Encoder::new(BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc
        .write_header()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    writer
        .write_image_data(rgba)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    writer
        .finish()
        .map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_rules() {
        let m: Manifest = toml::from_str(
            "default_threshold = 0.05\n[[case]]\nfile = \"a.json\"\nframes = [0, 5]\nsize = [10, 20]\n",
        )
        .unwrap();
        assert_eq!(m.cases[0].stem(), "a");
        assert!(
            toml::from_str::<Manifest>(
                "default_threshold = 0.05\n[[case]]\nfile=\"a\"\nframes=[0]\nwat=1\n"
            )
            .is_err()
        );
    }

    #[test]
    fn compositing_agrees_for_straight_and_premultiplied() {
        // Half-transparent red: straight (255, 0, 0, 128), premultiplied (128, 0, 0, 128).
        let s = Rgb::over_straight(&[255, 0, 0, 128], 1, 1, 1.0);
        let p = Rgb::over_premul(&[128, 0, 0, 128], 1, 1, 1.0);
        for c in 0..3 {
            assert!(
                (s.pixels[0][c] - p.pixels[0][c]).abs() < 0.003,
                "{:?} {:?}",
                s.pixels,
                p.pixels
            );
        }
    }

    #[test]
    fn outcome_needs_a_reference_and_a_score_within_the_threshold() {
        let o = |scores| Outcome {
            name: String::new(),
            threshold: 0.05,
            scores,
        };
        assert!(o(Some((0.01, 0.05))).passed());
        assert!(!o(Some((0.01, 0.06))).passed());
        assert!(!o(None).passed());
    }
}
