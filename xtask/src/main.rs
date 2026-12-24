//! Development tasks for Lottier, run with `cargo xtask <command>`.

use std::process::ExitCode;

const USAGE: &str = "\
usage: cargo xtask <command>

commands:
  corpus          download the test corpus listed in corpus/manifest.toml
  golden          compare renders against reference images (--update to regenerate)
  bench-compare   speed table against rlottie and tlottie";

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(command) = args.next() else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    let milestone = match command.as_str() {
        "corpus" => "M1",
        "golden" => "M4",
        "bench-compare" => "M6",
        "-h" | "--help" | "help" => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        other => {
            eprintln!("unknown command `{other}`\n\n{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    eprintln!("xtask {command}: not implemented yet ({milestone})");
    ExitCode::FAILURE
}
