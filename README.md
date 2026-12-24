<p align="center"><img src="docs/images/banner.png" alt="A vector curve with bezier handles turning into anti-aliased pixels and filled shapes"></p>

# <img src="docs/images/logo.png" alt="" width="40" align="top"> Lottier

Lottier is a [Lottie](https://lottie.github.io/lottie-spec/) animation renderer written from
scratch in Rust. It parses `.json`, `.tgs` and `.lottie` files and renders any frame into a pixel
buffer you provide. It aims to be faster than rlottie, safe on untrusted input, and free of global
state, with a C API and WebAssembly bindings.

**Status: pre-alpha, nothing renders yet.** Milestone M1 (data model and parser) is in progress:
`lottier-format` parses Lottie JSON into a validated model with a report of the features a file
uses, and `lottier info <file>` describes a file. Rendering starts in M2–M4.

See [planning.md](planning.md) for goals, architecture, feature scope and milestones.

## Licence

MIT, see [LICENSE](LICENSE). Credits for adapted third-party work are in
[THIRD_PARTY.md](THIRD_PARTY.md).
