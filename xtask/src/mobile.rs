//! `cargo xtask mobile [--android] [--ios] [--features <list>]`: the C library for Android and
//! iOS (planning.md M9), built with the workspace's `mobile` profile and, by default, PNG as
//! the only image format, into `out/mobile/`:
//!
//! - `android/`: `jniLibs/<abi>/liblottier.so` for `arm64-v8a` and `x86_64` (the layout Gradle
//!   reads), API level 21, linked with the NDK in `ANDROID_NDK_HOME`, `ANDROID_NDK_ROOT` or
//!   `ANDROID_NDK_LATEST_HOME`; plus `include/lottier.h`;
//! - `Lottier.xcframework` (macOS only): the static library for iOS devices (`arm64`) and the
//!   simulator (`arm64` and `x86_64`, one fat library), with `lottier.h` and a module map so
//!   Swift can `import Lottier`.
//!
//! Each library is checked by linking `examples/c/render.c` against it. Sizes go to
//! `out/mobile/sizes.txt`: each `.so` (stripped by the profile), and for iOS the static
//! library and what it adds to the linked example (dead code stripped, as an app links it).
//! Without `--android` or `--ios`, builds Android, and iOS on macOS.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crate::workspace_root;

const USAGE: &str = "usage: cargo xtask mobile [--android] [--ios] [--features <list>]";

/// Android ABIs: (Rust target, ABI directory, NDK clang prefix).
pub(crate) const ANDROID: [(&str, &str, &str); 2] = [
    (
        "aarch64-linux-android",
        "arm64-v8a",
        "aarch64-linux-android",
    ),
    ("x86_64-linux-android", "x86_64", "x86_64-linux-android"),
];
/// The oldest Android API level Rust supports.
pub(crate) const ANDROID_API: u32 = 21;
pub(crate) const IOS_DEVICE: &str = "aarch64-apple-ios";
const IOS_SIMULATOR: [&str; 2] = ["aarch64-apple-ios-sim", "x86_64-apple-ios"];
/// Rust's oldest iOS target, given to clang when linking the example.
const IOS_MIN: &str = "10.0";

pub(crate) fn run(args: &[String]) -> ExitCode {
    match run_inner(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask mobile: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run_inner(args: &[String]) -> Result<(), String> {
    let (mut android, mut ios, mut features) = (false, false, "png".to_string());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--android" => android = true,
            "--ios" => ios = true,
            "--features" => {
                features = it.next().ok_or("--features needs a list")?.clone();
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            other => return Err(format!("unknown option `{other}`\n{USAGE}")),
        }
    }
    if !android && !ios {
        android = true;
        ios = cfg!(target_os = "macos");
    }
    let root = workspace_root();
    let out = root.join("out/mobile");
    if out.exists() {
        std::fs::remove_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    let mut sizes = format!("features: {features}\n");
    if android {
        build_android(&root, &out, &features, &mut sizes)?;
    }
    if ios {
        build_ios(&root, &out, &features, &mut sizes)?;
    }
    let path = out.join("sizes.txt");
    std::fs::write(&path, &sizes).map_err(|e| format!("{}: {e}", path.display()))?;
    print!("\n{sizes}");
    println!("in {}", out.display());
    Ok(())
}

pub(crate) fn run_cmd(cmd: &mut Command) -> Result<(), String> {
    let shown = format!("{cmd:?}");
    let status = cmd.status().map_err(|e| format!("{shown}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{shown} failed ({status})"))
    }
}

/// `cargo build` of the C library for `target` with the mobile profile; returns the output
/// directory.
pub(crate) fn cargo_build(
    root: &Path,
    target: &str,
    features: &str,
    env: &[(String, PathBuf)],
) -> Result<PathBuf, String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let mut cmd = Command::new(cargo);
    cmd.current_dir(root).args([
        "build",
        "-p",
        "lottier-capi",
        "--profile",
        "mobile",
        "--no-default-features",
        "--target",
        target,
    ]);
    if !features.is_empty() {
        cmd.args(["--features", features]);
    }
    cmd.envs(env.iter().map(|(k, v)| (k, v)));
    run_cmd(&mut cmd)?;
    Ok(root.join("target").join(target).join("mobile"))
}

pub(crate) fn size(path: &Path) -> Result<u64, String> {
    std::fs::metadata(path)
        .map(|m| m.len())
        .map_err(|e| format!("{}: {e}", path.display()))
}

pub(crate) fn copy(from: &Path, to: &Path) -> Result<(), String> {
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::copy(from, to)
        .map(|_| ())
        .map_err(|e| format!("{} -> {}: {e}", from.display(), to.display()))
}

/// The Android NDK's directory, from the environment.
pub(crate) fn ndk_root() -> Result<PathBuf, String> {
    [
        "ANDROID_NDK_HOME",
        "ANDROID_NDK_ROOT",
        "ANDROID_NDK_LATEST_HOME",
    ]
    .iter()
    .find_map(|v| std::env::var_os(v).filter(|p| !p.is_empty()))
    .map(PathBuf::from)
    .ok_or_else(|| "set ANDROID_NDK_HOME to the Android NDK (28 or later)".to_string())
}

/// The NDK's clang and LLVM tools for this host.
pub(crate) fn ndk_bin() -> Result<PathBuf, String> {
    let ndk = ndk_root()?;
    let host = match std::env::consts::OS {
        "macos" => "darwin-x86_64",
        "linux" => "linux-x86_64",
        "windows" => "windows-x86_64",
        other => return Err(format!("no NDK toolchain for {other}")),
    };
    let bin = ndk.join("toolchains/llvm/prebuilt").join(host).join("bin");
    if bin.is_dir() {
        Ok(bin)
    } else {
        Err(format!("{}: not an NDK toolchain", bin.display()))
    }
}

fn build_android(
    root: &Path,
    out: &Path,
    features: &str,
    sizes: &mut String,
) -> Result<(), String> {
    let bin = ndk_bin()?;
    let exe = if cfg!(windows) { ".cmd" } else { "" };
    let header = root.join("crates/lottier-capi/include/lottier.h");
    copy(&header, &out.join("android/include/lottier.h"))?;
    for (target, abi, prefix) in ANDROID {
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
        let dir = cargo_build(root, target, features, &env)?;
        let so = out.join("android/jniLibs").join(abi).join("liblottier.so");
        copy(&dir.join("liblottier.so"), &so)?;
        // The example links against it as an app's native code would.
        let example = out.join(format!("render-{abi}"));
        run_cmd(
            Command::new(&clang)
                .args(["-std=c99", "-Wall", "-Wextra", "-Werror", "-I"])
                .arg(root.join("crates/lottier-capi/include"))
                .arg(root.join("examples/c/render.c"))
                .arg("-L")
                .arg(out.join("android/jniLibs").join(abi))
                .args(["-llottier", "-o"])
                .arg(&example),
        )?;
        std::fs::remove_file(&example).map_err(|e| format!("{}: {e}", example.display()))?;
        let _ = writeln!(sizes, "android {abi}: liblottier.so {} bytes", size(&so)?);
    }
    Ok(())
}

fn build_ios(root: &Path, out: &Path, features: &str, sizes: &mut String) -> Result<(), String> {
    let work = out.join("ios-work");
    let device = cargo_build(root, IOS_DEVICE, features, &[])?.join("liblottier.a");
    let mut sims = Vec::new();
    for target in IOS_SIMULATOR {
        sims.push(cargo_build(root, target, features, &[])?.join("liblottier.a"));
    }
    std::fs::create_dir_all(work.join("sim")).map_err(|e| e.to_string())?;
    let sim = work.join("sim/liblottier.a");
    run_cmd(
        Command::new("xcrun")
            .args(["lipo", "-create", "-output"])
            .arg(&sim)
            .args(&sims),
    )?;
    // Headers with a module map, so Swift can `import Lottier`.
    let headers = work.join("include");
    copy(
        &root.join("crates/lottier-capi/include/lottier.h"),
        &headers.join("lottier.h"),
    )?;
    let map = headers.join("module.modulemap");
    std::fs::write(
        &map,
        "module Lottier {\n    header \"lottier.h\"\n    export *\n}\n",
    )
    .map_err(|e| format!("{}: {e}", map.display()))?;
    run_cmd(
        Command::new("xcodebuild")
            .arg("-create-xcframework")
            .arg("-library")
            .arg(&device)
            .arg("-headers")
            .arg(&headers)
            .arg("-library")
            .arg(&sim)
            .arg("-headers")
            .arg(&headers)
            .arg("-output")
            .arg(out.join("Lottier.xcframework")),
    )?;

    // What the library adds to an app: the example linked for a device with dead code
    // stripped, against the same example with no Lottier call at all left to the linker.
    let linked = work.join("render");
    let link = |output: &Path, with_library: bool| -> Result<u64, String> {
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
                "-I",
            ])
            .arg(root.join("crates/lottier-capi/include"));
        if with_library {
            cmd.arg(root.join("examples/c/render.c")).arg(&device);
        } else {
            cmd.args(["-x", "c", "-"]);
        }
        cmd.arg("-o").arg(output);
        if with_library {
            run_cmd(&mut cmd)?;
        } else {
            use std::io::Write as _;
            let shown = format!("{cmd:?}");
            let mut child = cmd
                .stdin(std::process::Stdio::piped())
                .spawn()
                .map_err(|e| format!("{shown}: {e}"))?;
            child
                .stdin
                .take()
                .ok_or("no stdin")?
                .write_all(b"int main(void) { return 0; }\n")
                .map_err(|e| e.to_string())?;
            let status = child.wait().map_err(|e| e.to_string())?;
            if !status.success() {
                return Err(format!("{shown} failed ({status})"));
            }
        }
        run_cmd(Command::new("xcrun").arg("strip").arg(output))?;
        size(output)
    };
    let with = link(&linked, true)?;
    let without = link(&work.join("empty"), false)?;
    let _ = writeln!(
        sizes,
        "ios arm64: liblottier.a {} bytes; adds {} bytes to a linked, stripped app \
         (examples/c/render.c)",
        size(&device)?,
        with.saturating_sub(without)
    );
    std::fs::remove_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    Ok(())
}
