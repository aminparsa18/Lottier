//! `cargo xtask wasm [--no-images] [--test] [--serve [port]]`: builds the npm package `lottier`
//! (planning.md M8.4, D54) into `out/wasm/npm/` (`out/wasm/npm-no-images/` without image
//! decoders).
//!
//! - Builds `lottier-wasm` for `wasm32-unknown-unknown` (release) and runs `wasm-bindgen
//!   --target web`, which must be the version `Cargo.lock` pins (`cargo install
//!   wasm-bindgen-cli --version <v> --locked`); adds the ESM wrapper and its types
//!   (`crates/lottier-wasm/js/`), the README, the licence and a `package.json`. Prints the
//!   module's size, raw and compressed.
//! - `--test` runs `crates/lottier-wasm/tests/node.mjs` on the package with Node: fixtures render
//!   there with the same pixels (FNV-1a of the premultiplied bytes) and dirty rectangles as the
//!   native facade here, and the API's checks pass.
//! - `--serve [port]` serves `examples/web/` with the package and a few fixtures at
//!   `http://127.0.0.1:<port>/` (default 8080) until stopped.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crate::workspace_root;

/// Fixtures the Node test renders: `file@frame@width@height`. Shapes, gradients, masks, mattes,
/// precompositions, images (embedded and external), a sticker and a dotLottie archive.
const CASES: [&str; 12] = [
    "scene-basic.json@0@64@64",
    "scene-anim-shapes.json@12@80@60",
    "scene-gradient-radial.json@20@64@64",
    "scene-luma-matte.json@15@64@64",
    "scene-mask-anim.json@30@64@48",
    "scene-letterbox.json@5@96@40",
    "scene-image.json@10@100@100",
    "scene-image-masked.json@7@64@64",
    "layer-image-external.json@0@50@50",
    "layer-precomp.json@20@64@64",
    "containers/sticker.tgs@45@64@64",
    "containers/v2.lottie@3@64@64",
];

pub(crate) fn run(args: &[String]) -> ExitCode {
    match run_inner(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask wasm: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run_inner(args: &[String]) -> Result<(), String> {
    let (mut images, mut test, mut serve) = (true, false, None);
    let mut it = args.iter().peekable();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--no-images" => images = false,
            "--test" => test = true,
            "--serve" => {
                let port = match it.peek().and_then(|p| p.parse::<u16>().ok()) {
                    Some(p) => {
                        it.next();
                        p
                    }
                    None => 8080,
                };
                serve = Some(port);
            }
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    let root = workspace_root();
    let pkg = build(&root, images)?;
    if test {
        node_test(&root, &pkg)?;
    }
    if let Some(port) = serve {
        serve_site(&root, &pkg, port)?;
    }
    Ok(())
}

/// The `wasm-bindgen` version `Cargo.lock` pins.
fn locked_bindgen(root: &Path) -> Result<String, String> {
    let lock =
        std::fs::read_to_string(root.join("Cargo.lock")).map_err(|e| format!("Cargo.lock: {e}"))?;
    let mut lines = lock.lines();
    while let Some(l) = lines.next() {
        if l == "name = \"wasm-bindgen\""
            && let Some(v) = lines.next().and_then(|v| v.strip_prefix("version = \""))
        {
            return Ok(v.trim_end_matches('"').to_owned());
        }
    }
    Err("Cargo.lock has no wasm-bindgen".into())
}

fn run_cmd(cmd: &mut Command) -> Result<(), String> {
    let shown = format!("{cmd:?}");
    let status = cmd.status().map_err(|e| format!("{shown}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{shown} failed ({status})"))
    }
}

/// Builds the package; returns its directory.
fn build(root: &Path, images: bool) -> Result<PathBuf, String> {
    let want = locked_bindgen(root)?;
    let have = Command::new("wasm-bindgen")
        .arg("--version")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .unwrap_or_default();
    if have.split_whitespace().nth(1) != Some(want.as_str()) {
        return Err(format!(
            "wasm-bindgen {want} is needed (found {:?}): cargo install wasm-bindgen-cli --version {want} --locked",
            have.trim()
        ));
    }
    let mut cargo = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    cargo.current_dir(root).args([
        "build",
        "-p",
        "lottier-wasm",
        "--release",
        "--target",
        "wasm32-unknown-unknown",
    ]);
    if !images {
        cargo.arg("--no-default-features");
    }
    run_cmd(&mut cargo)?;
    let wasm = root.join("target/wasm32-unknown-unknown/release/lottier_wasm.wasm");
    let out = root
        .join("out/wasm")
        .join(if images { "npm" } else { "npm-no-images" });
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    run_cmd(
        Command::new("wasm-bindgen")
            .args(["--target", "web", "--out-name", "lottier_wasm", "--out-dir"])
            .arg(&out)
            .arg(&wasm),
    )?;
    let crate_dir = root.join("crates/lottier-wasm");
    for (from, to) in [
        ("js/lottier.js", "lottier.js"),
        ("js/lottier.d.ts", "lottier.d.ts"),
        ("README.md", "README.md"),
        ("LICENSE", "LICENSE"),
    ] {
        std::fs::copy(crate_dir.join(from), out.join(to)).map_err(|e| format!("{from}: {e}"))?;
    }
    // Written out, not through serde_json, which sorts keys: Node reads conditional exports in
    // order, and `types` must come first for TypeScript.
    let package = format!(
        r#"{{
  "name": "lottier",
  "version": "{}",
  "description": "A Lottie animation renderer in WebAssembly: .json, .tgs and .lottie files to pixels",
  "license": "MIT",
  "repository": {{ "type": "git", "url": "git+https://github.com/aminparsa18/Lottier.git" }},
  "keywords": ["lottie", "animation", "renderer", "wasm", "dotlottie"],
  "type": "module",
  "main": "lottier.js",
  "types": "lottier.d.ts",
  "exports": {{
    ".": {{ "types": "./lottier.d.ts", "default": "./lottier.js" }},
    "./lottier_wasm_bg.wasm": "./lottier_wasm_bg.wasm"
  }},
  "files": [
    "lottier.js", "lottier.d.ts", "lottier_wasm.js", "lottier_wasm.d.ts",
    "lottier_wasm_bg.wasm", "lottier_wasm_bg.wasm.d.ts", "README.md", "LICENSE"
  ],
  "sideEffects": false
}}
"#,
        env!("CARGO_PKG_VERSION")
    );
    let text = package;
    std::fs::write(out.join("package.json"), text).map_err(|e| format!("package.json: {e}"))?;
    let module = std::fs::read(out.join("lottier_wasm_bg.wasm")).map_err(|e| e.to_string())?;
    let packed = miniz_oxide::deflate::compress_to_vec(&module, 9);
    println!(
        "{}: module {} bytes ({} compressed){}",
        out.display(),
        module.len(),
        packed.len(),
        if images { "" } else { ", no image decoders" }
    );
    Ok(out)
}

/// FNV-1a, as `node.mjs` computes it.
fn fnv(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:x}")
}

/// The JSON line `node.mjs` prints for `case`, rendered natively.
fn native(fixtures: &Path, case: &str) -> Result<serde_json::Value, String> {
    let [file, frame, w, h] = case.split('@').collect::<Vec<_>>()[..] else {
        return Err(format!("bad case {case}"));
    };
    let num = |s: &str| s.parse::<f32>().map_err(|e| format!("{case}: {e}"));
    let (frame, w, h) = (num(frame)?, num(w)? as u32, num(h)? as u32);
    let bytes = std::fs::read(fixtures.join(file)).map_err(|e| format!("{file}: {e}"))?;
    let comp =
        lottier::Composition::from_slice_with_images(&bytes, &Default::default(), |_, name| {
            std::fs::read(fixtures.join("images").join(name)).ok()
        })
        .map_err(|e| format!("{file}: {e}"))?;
    let mut player = lottier::Player::new(comp.clone());
    let mut px = vec![0u8; (w * h * 4) as usize];
    let mut s = lottier::Surface::new(
        &mut px,
        w,
        h,
        w as usize * 4,
        lottier::PixelFormat::Rgba8Premul,
    )
    .map_err(|e| e.to_string())?;
    let rect = |r: lottier::PixelRect| serde_json::json!({"x": r.x, "y": r.y, "width": r.width, "height": r.height});
    let first = rect(
        player
            .render(comp.in_point(), &mut s)
            .map_err(|e| e.to_string())?,
    );
    let dirty = rect(player.render(frame, &mut s).map_err(|e| e.to_string())?);
    Ok(serde_json::json!({"case": case, "hash": fnv(s.data()), "first": first, "dirty": dirty}))
}

fn node_test(root: &Path, pkg: &Path) -> Result<(), String> {
    let fixtures = root.join("tests/fixtures");
    let output = Command::new("node")
        .arg(root.join("crates/lottier-wasm/tests/node.mjs"))
        .arg(pkg)
        .arg(&fixtures)
        .args(CASES)
        .output()
        .map_err(|e| format!("node: {e} (Node 20 or later is needed)"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        return Err(format!(
            "node.mjs failed ({}):\n{stdout}{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let mut lines = stdout.lines();
    for case in CASES {
        let got: serde_json::Value = lines
            .next()
            .and_then(|l| serde_json::from_str(l).ok())
            .ok_or_else(|| format!("node.mjs printed nothing for {case}"))?;
        let want = native(&fixtures, case)?;
        if got != want {
            return Err(format!("{case}: wasm {got} differs from native {want}"));
        }
        println!("{case}: same pixels and dirty rectangles as native");
    }
    let api: serde_json::Value = lines
        .next()
        .and_then(|l| serde_json::from_str(l).ok())
        .ok_or("node.mjs did not finish its API checks")?;
    if api != serde_json::json!({"api": "ok"}) {
        return Err(format!("node.mjs: {api}"));
    }
    println!("node: {} cases and the API checks pass", CASES.len());
    Ok(())
}

/// Copies the demo, the package and a few fixtures into `out/wasm/site/`, then serves it.
fn serve_site(root: &Path, pkg: &Path, port: u16) -> Result<(), String> {
    let site = root.join("out/wasm/site");
    let _ = std::fs::remove_dir_all(&site);
    copy_dir(&root.join("examples/web"), &site)?;
    copy_dir(pkg, &site.join("lottier"))?;
    let samples = site.join("samples");
    std::fs::create_dir_all(&samples).map_err(|e| e.to_string())?;
    for f in [
        "scene-anim-shapes.json",
        "scene-image.json",
        "containers/sticker.tgs",
        "containers/v1.lottie",
    ] {
        let name = Path::new(f).file_name().unwrap_or_default();
        std::fs::copy(root.join("tests/fixtures").join(f), samples.join(name))
            .map_err(|e| format!("{f}: {e}"))?;
    }
    let listener =
        TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("port {port}: {e}"))?;
    println!(
        "serving {} at http://127.0.0.1:{port}/ (Ctrl-C to stop)",
        site.display()
    );
    for stream in listener.incoming().flatten() {
        let _ = answer(&site, stream);
    }
    Ok(())
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if path.is_dir() {
            copy_dir(&path, &to.join(entry.file_name()))?;
        } else {
            std::fs::copy(&path, to.join(entry.file_name()))
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(())
}

/// One GET request: a file under `site` (no `..`), with the media type WebAssembly needs.
fn answer(site: &Path, mut stream: std::net::TcpStream) -> std::io::Result<()> {
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line)?;
    let path = line.split_whitespace().nth(1).unwrap_or("/");
    let path = path.split('?').next().unwrap_or("/");
    let rel = if path.ends_with('/') {
        format!("{path}index.html")
    } else {
        path.to_owned()
    };
    let file = (!rel.contains(".."))
        .then(|| site.join(rel.trim_start_matches('/')))
        .and_then(|p| std::fs::read(&p).ok().map(|b| (p, b)));
    let Some((p, body)) = file else {
        return stream.write_all(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
    };
    let mime = match p.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript",
        Some("css") => "text/css",
        Some("wasm") => "application/wasm",
        Some("json") => "application/json",
        Some("png") => "image/png",
        _ => "application/octet-stream",
    };
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(&body)
}
