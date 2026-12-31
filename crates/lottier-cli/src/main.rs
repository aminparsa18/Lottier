//! `lottier`: command line tool for Lottie files.
//!
//! `lottier info <file> [--json]` prints the canvas, timing, layer counts, assets, features
//! used, features Lottier v1 cannot render, and warnings. `lottier render` draws one frame to a
//! PNG (see [`render`]).

mod diff;
mod encode;
mod render;

use std::collections::BTreeMap;
use std::process::ExitCode;

use lottier_format::model::{AssetKind, AssetSource, Composition};
use lottier_format::{Error, LoadOptions};
use serde_json::json;

const USAGE: &str = "\
usage: lottier <command> [args]

commands:
  info <file> [--json]   describe a Lottie file (.json, .tgs or .lottie)
  render <file> -o <out> [--frame N | --frames A..B[:STEP]] [--format F] [--size WxH]
         [--background COLOR]
                         render frames: one frame to out.png (the first by default), a
                         numbered PNG sequence (-o out-%04d.png), or an animated .apng,
                         .gif or .webp (the whole animation by default; F names the format
                         when the extension does not). A..B: frames from A, before B, every
                         STEP (default 1); either end may be left out. At the composition's
                         size, transparent background; COLOR is #rrggbb or #rrggbbaa. A
                         GIF keeps pixels at half alpha or more, opaque.
  diff <a> <b> [--frame N | --frames A..B[:STEP]] [--size WxH] [--out heat.png]
       [--threshold T]
                         FLIP between two PNGs, or two animations rendered at the same
                         frames (the first by default) and size (a's by default): the
                         worse of the scores over black and over white, per frame. --out
                         writes heat maps (heat-%04d.png for several frames). Exit status
                         0, or 1 when a score is above T, 2 on errors.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("info") => info(args.get(1..).unwrap_or(&[])),
        Some("render") => render::run(args.get(1..).unwrap_or(&[]), USAGE),
        Some("diff") => diff::run(args.get(1..).unwrap_or(&[]), USAGE),
        Some("-h" | "--help" | "help") => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("unknown command `{other}`\n\n{USAGE}");
            ExitCode::FAILURE
        }
        None => {
            eprintln!("{USAGE}");
            ExitCode::FAILURE
        }
    }
}

fn info(args: &[String]) -> ExitCode {
    let mut json_out = false;
    let mut file = None;
    for a in args {
        match a.as_str() {
            "--json" => json_out = true,
            s if s.starts_with('-') => {
                eprintln!("unknown option `{s}`\n\n{USAGE}");
                return ExitCode::FAILURE;
            }
            s => file = Some(s.to_owned()),
        }
    }
    let Some(file) = file else {
        eprintln!("info: missing file\n\n{USAGE}");
        return ExitCode::FAILURE;
    };
    let bytes = match std::fs::read(&file) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{file}: {e}");
            return ExitCode::FAILURE;
        }
    };
    match lottier_format::parse(&bytes, &LoadOptions::default()) {
        Ok(comp) => {
            let mut summary = Summary::new(&comp);
            // A dotLottie archive: every animation in it, the one shown first marked.
            if let Ok(archive) = lottier_format::DotLottie::read(&bytes, &LoadOptions::default()) {
                summary.initial = Some(archive.initial_id().to_owned());
                summary.animations = archive
                    .manifest()
                    .animations
                    .iter()
                    .map(|a| a.id.clone())
                    .collect();
            }
            if json_out {
                println!("{}", summary.to_json(&file, &comp));
            } else {
                summary.print(&file, &comp);
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            if json_out {
                println!("{}", error_json(&file, &e));
            } else {
                eprintln!("{file}: {e}");
            }
            ExitCode::FAILURE
        }
    }
}

struct Summary {
    root_layers: BTreeMap<&'static str, usize>,
    all_layers: BTreeMap<&'static str, usize>,
    precomps: usize,
    embedded_images: usize,
    external_images: usize,
    other_assets: usize,
    /// The animations of a dotLottie archive, and the one `parse` reads.
    animations: Vec<String>,
    initial: Option<String>,
}

impl Summary {
    fn new(comp: &Composition) -> Self {
        let mut root_layers = BTreeMap::new();
        for l in comp.layer_slice(comp.root) {
            *root_layers.entry(l.kind.name()).or_insert(0) += 1;
        }
        let mut all_layers = BTreeMap::new();
        for l in &comp.layers {
            *all_layers.entry(l.kind.name()).or_insert(0) += 1;
        }
        let (mut precomps, mut embedded_images, mut external_images, mut other_assets) =
            (0, 0, 0, 0);
        for a in &comp.assets {
            match &a.kind {
                AssetKind::Precomp { .. } => precomps += 1,
                AssetKind::Image {
                    source: AssetSource::Embedded { .. },
                    ..
                } => {
                    embedded_images += 1;
                }
                AssetKind::Image {
                    source: AssetSource::External { .. },
                    ..
                } => {
                    external_images += 1;
                }
                _ => other_assets += 1,
            }
        }
        Self {
            root_layers,
            all_layers,
            precomps,
            embedded_images,
            external_images,
            other_assets,
            animations: Vec::new(),
            initial: None,
        }
    }

    fn print(&self, file: &str, comp: &Composition) {
        let counts = |m: &BTreeMap<&str, usize>| {
            m.iter()
                .map(|(k, v)| format!("{v} {k}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        println!("{file}");
        if let Some(name) = &comp.name {
            println!("  name:         {name}");
        }
        println!(
            "  version:      {}{}",
            comp.version.as_deref().unwrap_or("?"),
            comp.metadata
                .generator
                .as_deref()
                .map(|g| format!(" ({g})"))
                .unwrap_or_default()
        );
        println!("  container:    {}", comp.container.name());
        if let Some(initial) = &self.initial {
            let ids: Vec<String> = self
                .animations
                .iter()
                .map(|id| {
                    if id == initial {
                        format!("{id} (shown)")
                    } else {
                        id.clone()
                    }
                })
                .collect();
            println!("  animations:   {}", ids.join(", "));
        }
        println!("  size:         {} x {}", comp.width, comp.height);
        println!("  frame rate:   {} fps", comp.frame_rate);
        println!(
            "  duration:     {} frames ({}..{}), {:.3} s",
            comp.frame_count(),
            comp.in_point,
            comp.out_point,
            comp.duration_seconds()
        );
        println!(
            "  root layers:  {} ({})",
            comp.root.len,
            counts(&self.root_layers)
        );
        println!(
            "  all layers:   {} ({})",
            comp.layers.len(),
            counts(&self.all_layers)
        );
        println!("  shape items:  {}", comp.shapes.len());
        println!(
            "  assets:       {} precomps, {} embedded images, {} external images, {} other",
            self.precomps, self.embedded_images, self.external_images, self.other_assets
        );
        if !comp.markers.is_empty() {
            println!("  markers:      {}", comp.markers.len());
        }
        let used: Vec<_> = comp.report.used.iter().map(|f| f.name()).collect();
        println!("  features:     {}", used.join(", "));
        let unsupported: Vec<_> = comp.report.unsupported().map(|f| f.name()).collect();
        if unsupported.is_empty() {
            println!("  unsupported:  none");
        } else {
            println!("  unsupported:  {}", unsupported.join(", "));
        }
        if comp.report.expression_count > 0 {
            println!("  expressions:  {}", comp.report.expression_count);
        }
        if comp.report.warnings.is_empty() {
            println!("  warnings:     none");
        } else {
            println!("  warnings:");
            for w in &comp.report.warnings {
                println!("    - {w}");
            }
        }
    }

    fn to_json(&self, file: &str, comp: &Composition) -> serde_json::Value {
        json!({
            "file": file,
            "ok": true,
            "name": comp.name,
            "version": comp.version,
            "generator": comp.metadata.generator,
            "container": comp.container.name(),
            "tgs": comp.tgs,
            "animations": self.animations,
            "initial_animation": self.initial,
            "width": comp.width,
            "height": comp.height,
            "frame_rate": comp.frame_rate,
            "in_point": comp.in_point,
            "out_point": comp.out_point,
            "frames": comp.frame_count(),
            "duration_seconds": comp.duration_seconds(),
            "root_layers": self.root_layers,
            "all_layers": self.all_layers,
            "shape_items": comp.shapes.len(),
            "assets": {
                "precomps": self.precomps,
                "embedded_images": self.embedded_images,
                "external_images": self.external_images,
                "other": self.other_assets,
            },
            "markers": comp.markers.iter().map(|m| json!({
                "name": m.name, "time": m.time, "duration": m.duration,
            })).collect::<Vec<_>>(),
            "features": comp.report.used.iter().map(|f| f.name()).collect::<Vec<_>>(),
            "unsupported": comp.report.unsupported().map(|f| f.name()).collect::<Vec<_>>(),
            "expressions": comp.report.expression_count,
            "warnings": comp.report.warnings.iter().map(|w| json!({
                "message": w.kind.message(), "path": w.path, "count": w.count,
            })).collect::<Vec<_>>(),
        })
    }
}

fn error_json(file: &str, e: &Error) -> serde_json::Value {
    json!({
        "file": file,
        "ok": false,
        "error": e.to_string(),
        "offset": e.offset(),
        "path": e.path(),
    })
}
