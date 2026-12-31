//! Names the shared library as it is installed, not where Cargo built it (planning.md D53):
//! `@rpath/liblottier.dylib` on macOS, the soname `liblottier.so` on Linux. Without this a
//! prebuilt dylib names a path on the machine that built it.

fn main() {
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("macos" | "ios") => {
            println!("cargo:rustc-cdylib-link-arg=-Wl,-install_name,@rpath/liblottier.dylib");
        }
        Ok("linux" | "android" | "freebsd") => {
            println!("cargo:rustc-cdylib-link-arg=-Wl,-soname,liblottier.so");
        }
        _ => {}
    }
}
