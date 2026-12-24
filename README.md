# Lottier

Lottier is a [Lottie](https://lottie.github.io/lottie-spec/) animation renderer written from
scratch in Rust. It parses `.json`, `.tgs` and `.lottie` files and renders any frame into a pixel
buffer you provide. It aims to be faster than rlottie, safe on untrusted input, and free of global
state, with a C API and WebAssembly bindings.

**Status: pre-alpha. Nothing works yet.** The repository holds the workspace skeleton only.

See [planning.md](planning.md) for goals, architecture, feature scope and milestones.

## Licence

MIT, see [LICENSE](LICENSE). Credits for adapted third-party work are in
[THIRD_PARTY.md](THIRD_PARTY.md).
