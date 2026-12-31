# lottier-format

The Lottie data model and parser of [Lottier](https://github.com/aminparsa18/Lottier). It reads
Lottie JSON, Telegram `.tgs` stickers (gzip) and dotLottie archives (zip) into an immutable,
index-based model of the whole format, with a report of the features a file uses and what was
wrong but recoverable.

```rust
let json = br#"{"v":"5.7.4","fr":30,"ip":0,"op":60,"w":100,"h":100,"layers":[]}"#;
let comp = lottier_format::parse(json, &lottier_format::LoadOptions::default())?;
assert_eq!(comp.frame_count(), 60.0);
```

Built for untrusted input: a hand-written pull reader, every quantity that grows with the input
bounded by `LoadOptions`, no panics, and errors with a byte offset and a JSON path. Its own gzip
and zip readers (over `miniz_oxide`) keep it `no_std` with `alloc`.

Features: `std`, `gzip`, `dotlottie`; all on by default. To render, use the
[`lottier`](https://crates.io/crates/lottier) crate. MIT licence; credits for adapted work are in
the repository's [THIRD_PARTY.md](https://github.com/aminparsa18/Lottier/blob/main/THIRD_PARTY.md).
