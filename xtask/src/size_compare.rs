//! `cargo xtask size-compare`: native library size of Lottier, tlottie and rlottie on Android and
//! iOS (planning.md M9), as a report and a summary card in `out/size-compare/<time>/`.
//!
//! Each engine in the smallest build it offers:
//! - Lottier: `lottier-capi` as `cargo xtask mobile` ships it (the `mobile` profile, PNG only);
//! - tlottie (`reference/tlottie`): its `release-size` profile (`opt-level = "z"`) with the
//!   `c-api` feature, built from a copy outside this workspace (it sits inside it);
//! - rlottie (`reference/rlottie`): its default `MinSizeRel`, with the image loader built in
//!   (`LOTTIE_MODULE=OFF`, not a second library); on Android the C++ library linked in
//!   (`c++_static`), as Lottier and tlottie carry Rust's std. On iOS its NEON path is turned off:
//!   it needs 32-bit ARM assembly that rlottie only builds for 32-bit ARM, so arm64 gets the
//!   portable code, as on Android (whose compiler does not define `__ARM_NEON__`).
//!
//! Android: the stripped `.so` for `arm64-v8a` and `x86_64`, which must export its engine's C
//! functions (a library whose functions were dropped would measure nothing). iOS (macOS only):
//! what the static library adds to a program linked for a device with dead code stripped, as an
//! app links it: `tools/size-compare/<engine>.c` (load from memory, render a frame, free)
//! against `empty.c`, both stripped. Needs `ANDROID_NDK_HOME`, CMake and Ninja.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crate::bench::{command_text, git_describe};
use crate::mobile::{self, ANDROID, ANDROID_API, IOS_DEVICE, copy, run_cmd, size};
use crate::svg;
use crate::workspace_root;

/// Top to bottom on the card; the last is the reference the ratios are to.
const ENGINES: [&str; 3] = ["lottier", "tlottie", "rlottie"];
/// Each engine's C function prefix, which its Android library must export.
const PREFIXES: [&str; 3] = ["lottier_", "tlottie_", "lottie_"];
/// iOS version the libraries and test programs are built for.
const IOS_MIN: &str = "12.0";

pub(crate) fn run(args: &[String]) -> ExitCode {
    if let Some(a) = args.first() {
        if a == "-h" || a == "--help" {
            println!("usage: cargo xtask size-compare");
            return ExitCode::SUCCESS;
        }
        eprintln!("unknown option `{a}`\nusage: cargo xtask size-compare");
        return ExitCode::FAILURE;
    }
    match run_inner() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask size-compare: {e}");
            ExitCode::FAILURE
        }
    }
}

/// One platform's row of sizes, in `ENGINES` order.
struct Row {
    label: String,
    detail: String,
    bytes: [u64; 3],
}

fn run_inner() -> Result<(), String> {
    let root = workspace_root();
    for (dir, file) in [("rlottie", "CMakeLists.txt"), ("tlottie", "Cargo.toml")] {
        if !root.join("reference").join(dir).join(file).is_file() {
            return Err(format!(
                "reference/{dir} is missing: git clone it (CLAUDE.md, \"Not a port\")"
            ));
        }
    }
    let work = root.join("target/size-compare");
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    // tlottie lives inside this workspace, where Cargo will not build it on its own.
    let tl_src = work.join("tlottie-src");
    let _ = std::fs::remove_dir_all(&tl_src);
    copy_tree(&root.join("reference/tlottie"), &tl_src)?;
    // target/ is inside this workspace too: make the copy a workspace of its own.
    let manifest = tl_src.join("Cargo.toml");
    let text =
        std::fs::read_to_string(&manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    if !text.lines().any(|l| l.trim() == "[workspace]") {
        std::fs::write(&manifest, format!("{text}\n[workspace]\n"))
            .map_err(|e| format!("{}: {e}", manifest.display()))?;
    }

    let mut rows = Vec::new();
    for (target, abi, prefix) in ANDROID {
        rows.push(android(&root, &work, &tl_src, target, abi, prefix)?);
    }
    if cfg!(target_os = "macos") {
        rows.push(ios(&root, &work, &tl_src)?);
    } else {
        println!("not macOS: iOS left out");
    }

    let stamp = command_text("date", &["+%Y%m%d-%H%M%S"]).unwrap_or_else(|| "run".into());
    let date = command_text("date", &["+%Y-%m-%d"]).unwrap_or_default();
    let out = root.join("out/size-compare").join(&stamp);
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let sha = |dir: &str| {
        let d = root.join("reference").join(dir);
        command_text(
            "git",
            &["-C", &d.to_string_lossy(), "rev-parse", "--short=9", "HEAD"],
        )
        .unwrap_or_else(|| "unknown".into())
    };
    let (tl_sha, rl_sha) = (sha("tlottie"), sha("rlottie"));
    let ndk = ndk_version().unwrap_or_else(|| "unknown".into());
    let commit = git_describe(&root);

    let report = report(&rows, &commit, &tl_sha, &rl_sha, &ndk, &date);
    let card = card(&rows, &tl_sha, &rl_sha, &ndk, &date);
    for (name, text) in [("report.md", &report), ("summary.svg", &card)] {
        let p = out.join(name);
        std::fs::write(&p, text).map_err(|e| format!("{}: {e}", p.display()))?;
        let last = root.join("out/size-compare").join(format!("last-{name}"));
        let _ = std::fs::write(last, text);
    }
    println!("\n{report}\nin {}", out.display());
    Ok(())
}

/// Copies a source tree, leaving out `target` and `.git`.
fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let entries = std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        if name == "target" || name == ".git" {
            continue;
        }
        let path = entry.path();
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if kind.is_dir() {
            copy_tree(&path, &to.join(&name))?;
        } else if kind.is_file() {
            copy(&path, &to.join(&name))?;
        }
    }
    Ok(())
}

/// `28.2.13676358`, from the NDK's `source.properties`.
fn ndk_version() -> Option<String> {
    let text = std::fs::read_to_string(mobile::ndk_root().ok()?.join("source.properties")).ok()?;
    text.lines()
        .find_map(|l| l.strip_prefix("Pkg.Revision"))
        .map(|v| v.trim_start_matches([' ', '=']).trim().to_string())
}

fn cargo() -> Command {
    Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
}

/// tlottie's library for `target` (`--crate-type staticlib` for iOS, its own cdylib otherwise);
/// returns the output directory.
fn build_tlottie(
    tl_src: &Path,
    work: &Path,
    target: &str,
    staticlib: bool,
    env: &[(String, PathBuf)],
) -> Result<PathBuf, String> {
    let mut cmd = cargo();
    cmd.current_dir(tl_src)
        .arg(if staticlib { "rustc" } else { "build" })
        .args(["--lib", "--profile", "release-size", "--features", "c-api"])
        .args(["--target", target])
        .env("CARGO_TARGET_DIR", work.join("tlottie-target"))
        .envs(env.iter().map(|(k, v)| (k, v)));
    if staticlib {
        cmd.args(["--crate-type", "staticlib"]);
    }
    run_cmd(&mut cmd)?;
    Ok(work
        .join("tlottie-target")
        .join(target)
        .join("release-size"))
}

/// rlottie's library with CMake and Ninja in `dir`, configured with `args`.
fn build_rlottie(root: &Path, dir: &Path, args: &[String]) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(dir);
    run_cmd(
        Command::new("cmake")
            .arg("-S")
            .arg(root.join("reference/rlottie"))
            .arg("-B")
            .arg(dir)
            .args(["-G", "Ninja", "-DCMAKE_POLICY_VERSION_MINIMUM=3.5"])
            .arg("-DLOTTIE_MODULE=OFF")
            .args(args),
    )?;
    // The library only: rlottie's examples do not all build for iOS.
    run_cmd(
        Command::new("cmake")
            .arg("--build")
            .arg(dir)
            .args(["--target", "rlottie"]),
    )
}

fn android(
    root: &Path,
    work: &Path,
    tl_src: &Path,
    target: &str,
    abi: &str,
    prefix: &str,
) -> Result<Row, String> {
    let bin = mobile::ndk_bin()?;
    let exe = if cfg!(windows) { ".cmd" } else { "" };
    let clang = bin.join(format!("{prefix}{ANDROID_API}-clang{exe}"));
    let var = target.to_uppercase().replace('-', "_");
    let env = [
        (format!("CARGO_TARGET_{var}_LINKER"), clang.clone()),
        (format!("CC_{}", target.replace('-', "_")), clang.clone()),
        (
            format!("AR_{}", target.replace('-', "_")),
            bin.join("llvm-ar"),
        ),
    ];
    let lottier = mobile::cargo_build(root, target, "png", &env)?.join("liblottier.so");
    let tlottie = build_tlottie(tl_src, work, target, false, &env)?.join("libtlottie.so");
    let rl_dir = work.join(format!("rlottie-{abi}"));
    let toolchain = mobile::ndk_root()?.join("build/cmake/android.toolchain.cmake");
    build_rlottie(
        root,
        &rl_dir,
        &[
            format!("-DCMAKE_TOOLCHAIN_FILE={}", toolchain.display()),
            format!("-DANDROID_ABI={abi}"),
            format!("-DANDROID_PLATFORM={ANDROID_API}"),
            "-DANDROID_STL=c++_static".into(),
        ],
    )?;
    let rlottie = rl_dir.join("librlottie.so");

    let mut bytes = [0; 3];
    let libs = [lottier, tlottie, rlottie];
    for (((slot, lib), engine), prefix) in bytes.iter_mut().zip(&libs).zip(ENGINES).zip(PREFIXES) {
        let stripped = work.join("android").join(abi).join(format!("{engine}.so"));
        if let Some(dir) = stripped.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        run_cmd(
            Command::new(bin.join(format!("llvm-strip{}", std::env::consts::EXE_SUFFIX)))
                .arg("-o")
                .arg(&stripped)
                .arg(lib),
        )?;
        check_exports(&bin, &stripped, prefix)?;
        *slot = size(&stripped)?;
    }
    Ok(Row {
        label: format!("Android {abi}"),
        detail: "stripped .so".into(),
        bytes,
    })
}

/// Fails unless `lib` exports functions named `prefix…`.
fn check_exports(bin: &Path, lib: &Path, prefix: &str) -> Result<(), String> {
    let nm = bin.join(format!("llvm-nm{}", std::env::consts::EXE_SUFFIX));
    let out = Command::new(&nm)
        .args(["-D", "--defined-only"])
        .arg(lib)
        .output()
        .map_err(|e| format!("{}: {e}", nm.display()))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let n = text
        .lines()
        .filter(|l| {
            l.split_whitespace()
                .last()
                .is_some_and(|s| s.starts_with(prefix))
        })
        .count();
    if n == 0 {
        return Err(format!(
            "{} exports no {prefix}* function: it would measure nothing",
            lib.display()
        ));
    }
    Ok(())
}

fn ios(root: &Path, work: &Path, tl_src: &Path) -> Result<Row, String> {
    let env = [(
        "IPHONEOS_DEPLOYMENT_TARGET".to_string(),
        PathBuf::from(IOS_MIN),
    )];
    let lottier = mobile::cargo_build(root, IOS_DEVICE, "png", &env)?.join("liblottier.a");
    let tlottie = build_tlottie(tl_src, work, IOS_DEVICE, true, &env)?.join("libtlottie.a");
    let rl_dir = work.join("rlottie-ios");
    build_rlottie(
        root,
        &rl_dir,
        &[
            "-DCMAKE_SYSTEM_NAME=iOS".into(),
            "-DCMAKE_OSX_ARCHITECTURES=arm64".into(),
            format!("-DCMAKE_OSX_DEPLOYMENT_TARGET={IOS_MIN}"),
            "-DBUILD_SHARED_LIBS=OFF".into(),
            "-DCMAKE_CXX_FLAGS=-U__ARM_NEON__".into(),
        ],
    )?;
    let rlottie = rl_dir.join("librlottie.a");

    let programs = root.join("tools/size-compare");
    let link = |name: &str, include: Option<PathBuf>, lib: Option<&Path>| -> Result<u64, String> {
        let output = work.join("ios").join(name);
        if let Some(dir) = output.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let mut cmd = Command::new("xcrun");
        cmd.args(["--sdk", "iphoneos", "clang", "-target"])
            .arg(format!("arm64-apple-ios{IOS_MIN}"))
            .args([
                "-std=c99",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-Os",
                "-Wl,-dead_strip",
            ])
            .arg("-I")
            .arg(&programs);
        if let Some(dir) = include {
            cmd.arg("-I").arg(dir);
        }
        cmd.arg(programs.join(format!("{name}.c")));
        if let Some(lib) = lib {
            cmd.arg(lib);
        }
        if name == "rlottie" {
            cmd.arg("-lc++");
        }
        run_cmd(cmd.arg("-o").arg(&output))?;
        run_cmd(Command::new("xcrun").arg("strip").arg(&output))?;
        size(&output)
    };
    let empty = link("empty", None, None)?;
    let added = |n: u64| n.saturating_sub(empty);
    let bytes = [
        added(link(
            "lottier",
            Some(root.join("crates/lottier-capi/include")),
            Some(&lottier),
        )?),
        added(link(
            "tlottie",
            Some(root.join("reference/tlottie/include")),
            Some(&tlottie),
        )?),
        added(link(
            "rlottie",
            Some(root.join("reference/rlottie/inc")),
            Some(&rlottie),
        )?),
    ];
    Ok(Row {
        label: "iOS arm64".into(),
        detail: "added to a linked app".into(),
        bytes,
    })
}

fn kb(n: u64) -> String {
    format!("{:.0} KB", n as f64 / 1e3)
}

fn report(rows: &[Row], commit: &str, tl: &str, rl: &str, ndk: &str, date: &str) -> String {
    let mut r = String::new();
    let _ = writeln!(
        r,
        "# Native library size: Lottier, tlottie, rlottie\n\n\
         {date} · {commit} · tlottie {tl} · rlottie {rl} · NDK {ndk}, API {ANDROID_API} · iOS {IOS_MIN}\n"
    );
    let _ = writeln!(
        r,
        "| | Lottier | tlottie | rlottie | Lottier / rlottie | Lottier / tlottie |\n|---|---:|---:|---:|---:|---:|"
    );
    for row in rows {
        let [l, t, rl] = row.bytes;
        let _ = writeln!(
            r,
            "| {} ({}) | {} | {} | {} | {:.2} | {:.2} |",
            row.label,
            row.detail,
            kb(l),
            kb(t),
            kb(rl),
            l as f64 / rl as f64,
            l as f64 / t as f64
        );
    }
    let _ = writeln!(
        r,
        "\nBytes: {}.\n",
        rows.iter()
            .map(|row| format!(
                "{} {}",
                row.label,
                row.bytes.map(|b| b.to_string()).join(" / ")
            ))
            .collect::<Vec<_>>()
            .join("; ")
    );
    r.push_str(
        "Each engine in the smallest build it offers:\n\
         - **Lottier**: `lottier-capi` as `cargo xtask mobile` ships it (`mobile` profile: release, \
         no unwinding, stripped), PNG the only image format. Draws shapes, gradients, masks, \
         mattes and images; reads `.json`, `.tgs` and `.lottie`.\n\
         - **tlottie**: its `release-size` profile (`opt-level = \"z\"`, slower than its release \
         build) with the `c-api` feature. Draws a shape-only subset: no images, masks or mattes.\n\
         - **rlottie**: its default `MinSizeRel`, the stb image loader built in \
         (`LOTTIE_MODULE=OFF`); on Android with the C++ library linked in (`c++_static`). On iOS \
         it uses the system's C++ library, which an app does not pay for, and its portable code \
         (its NEON path needs 32-bit ARM assembly).\n\n\
         Android: the stripped `.so`, which must export its engine's C functions. iOS: how much \
         a program linked for a device (dead code stripped, then stripped) grows with the \
         engine: `tools/size-compare/<engine>.c` loads a file from memory, renders a frame and \
         frees it, against `empty.c`.\n",
    );
    r
}

fn card(rows: &[Row], tl: &str, rl: &str, ndk: &str, date: &str) -> String {
    let columns: Vec<String> = ENGINES.iter().map(|s| s.to_string()).collect();
    let groups: Vec<(String, String, Vec<Option<f64>>)> = rows
        .iter()
        .map(|row| {
            (
                row.label.clone(),
                row.detail.clone(),
                row.bytes.iter().map(|&b| Some(b as f64)).collect(),
            )
        })
        .collect();
    let note = "Lottier: mobile profile, PNG only. tlottie: opt-level \"z\", shapes only. \
                rlottie: MinSizeRel, image loader in; on iOS the system C++ library is not counted.";
    let footer =
        format!("{date} · tlottie {tl} · rlottie {rl} · NDK {ndk} · cargo xtask size-compare");
    svg::sizes(
        &columns,
        &groups,
        &svg::Text {
            title: "Native library size: Lottier, tlottie, rlottie",
            subtitle: "Android and iOS; lower is better, ratios relative to rlottie",
            note,
            footer: &footer,
        },
    )
}
