# Releasing Lottier

Releases are made by hand from this checklist (planning.md D55): no release tool, and nothing
is published without the owner's go-ahead for that release. Versions move in lockstep: every
crate has the workspace's version.

What a release ships:

| What | Where | How |
|---|---|---|
| `lottier-geom`, `lottier-format`, `lottier-raster`, `lottier`, `lottier-cli` | crates.io | `cargo publish`, in that order |
| `liblottier` + `lottier.h` (Linux x86_64, macOS arm64 and x86_64, Windows x86_64) | GitHub release | `.github/workflows/release.yml`, on the tag |
| Android `liblottier.so` (`arm64-v8a`, `x86_64`) and iOS `Lottier.xcframework`, PNG only | GitHub release | the same workflow, through `cargo xtask mobile` |
| npm package `lottier` | npm | `npm publish` of the tarball the workflow attaches |

`lottier-capi`, `lottier-wasm` and `xtask` are not published to crates.io (`publish = false`).

## 1. Prepare (a pull request)

- [ ] `main` is green in CI, including `wasm-package`, `capi`, `capi-miri`, `mobile` and the
      fuzz jobs.
- [ ] On a Mac: `cargo xtask mobile` (CI builds Android only); compare `out/mobile/sizes.txt`
      with the last release's.
- [ ] Set the version in `Cargo.toml` (`[workspace.package] version`, and the `version` of the
      three entries in `[workspace.dependencies]`) and in the path dependencies that name one
      (`rg 'version = "' crates/*/Cargo.toml xtask/Cargo.toml`). Breaking changes in 0.x raise
      the minor version.
- [ ] `CHANGELOG.md`: the `Unreleased` section becomes `## [x.y.z] - YYYY-MM-DD` (today); for
      0.1.0, replace "unreleased" and the line about the date with the date.
- [ ] README and the guide: install lines name the version (`lottier = "x.y"`); remove "once
      released" for a first release.
- [ ] Local checks:
  ```sh
  cargo fmt --all --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test --workspace
  for c in lottier-geom lottier-format lottier-raster lottier; do
    cargo test -p "$c" --no-default-features
  done
  cargo +1.88 check -p lottier-geom -p lottier-format -p lottier-raster -p lottier -p lottier-cli
  cargo deny check
  cargo xtask golden
  cargo xtask golden --corpus       # pass rate at or above D27's 90%
  cargo xtask wasm --test
  cargo publish --dry-run -p lottier-geom -p lottier-format -p lottier-raster -p lottier -p lottier-cli
  ```
- [ ] Merge the pull request.

## 2. Tag (after the owner's go-ahead)

- [ ] On the merged `main`: `git tag -a vX.Y.Z -m "Lottier X.Y.Z"` and `git push origin vX.Y.Z`.
- [ ] The `Release` workflow checks the tag against the version, builds the C libraries and the
      npm tarball (after the Node check), and makes a **draft** release with them and the
      CHANGELOG section as notes. Check the assets: each C archive holds `include/lottier.h`,
      `lib/` (shared and static), `LICENSE`, `README.md`; the Android one `include/`,
      `jniLibs/<abi>/liblottier.so` and `sizes.txt`, the iOS one `Lottier.xcframework` and
      `sizes.txt` (the sizes are in each job's summary too).

## 3. Publish (after the owner's go-ahead)

- [ ] crates.io, in dependency order (each waits for the one before to be indexed; recent Cargo
      does that itself when given several packages):
  ```sh
  cargo publish -p lottier-geom -p lottier-format -p lottier-raster -p lottier -p lottier-cli
  ```
- [ ] npm, from the draft release's `lottier-X.Y.Z.tgz`: `npm publish lottier-X.Y.Z.tgz`
      (first time: `npm login`; the name `lottier` was free at 0.1.0).
- [ ] Publish the draft GitHub release.
- [ ] Check: `cargo install lottier-cli` installs `lottier`; docs.rs built every crate (each
      `[package.metadata.docs.rs]` sets its features); `npm view lottier version`.

## 4. After

- [ ] `CHANGELOG.md` gets a new empty `## Unreleased` section.
- [ ] planning.md: the release in the milestone's "Landed" notes.
- [ ] A version published by mistake is yanked (`cargo yank --version X.Y.Z <crate>`,
      `npm deprecate`), never deleted: others may depend on it.
