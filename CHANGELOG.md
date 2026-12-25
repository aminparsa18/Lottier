# Changelog

All notable changes to Lottier's public API are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## Unreleased

### Added
- `lottier-format`: `parse_json(bytes, &LoadOptions) -> Result<Composition, Error>` and the full
  data model in `lottier_format::model`: every layer type, every shape item, text, effects, masks,
  track mattes, assets, markers, fonts, glyphs and slots; `Property<T>` (static or keyframe
  `Track<T>`), bezier points and gradient stops in shared buffers.
- `lottier-format`: `LoadOptions` limits with safe defaults, the `Limit` enum, and a single
  `Error` enum with byte offset and JSON path.
- `lottier-format`: `FeatureReport`: features used (`Feature`), features v1 cannot render, and
  grouped warnings (`Warning`, `WarningKind`).
- `lottier-cli`: `lottier info <file> [--json]`.
- Workspace skeleton: `lottier`, `lottier-geom`, `lottier-format` and `lottier-raster` crates,
  with no public API yet.
- `lottier-format`: `WarningKind::InvalidUtf8`.

### Changed
- `lottier-format`: input that is not valid UTF-8 is no longer rejected when the bad bytes are
  inside strings; each invalid byte is read as `?` and reported as `WarningKind::InvalidUtf8`
  (lottie-web plays such files). Invalid bytes outside strings are still a syntax error at the
  same offset.
- `lottier-format`: error paths inside `slots` now name the slot (`slots.<id>.p`).

### Fixed
- `lottier-format`: a legacy text document (`t.d` without `k`) with a key Lottier does not read
  was rejected with a syntax error; the key is now skipped.
