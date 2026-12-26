<p align="center"><img src="docs/images/banner.png" alt="A vector curve with bezier handles turning into anti-aliased pixels and filled shapes"></p>

# <img src="docs/images/logo.png" alt="" width="40" align="top"> Lottier

Lottier is a [Lottie](https://lottie.github.io/lottie-spec/) animation renderer written from
scratch in Rust. It parses `.json`, `.tgs` and `.lottie` files and renders any frame into a pixel
buffer you provide. It aims to be faster than rlottie, safe on untrusted input, and free of global
state, with a C API and WebAssembly bindings.

**Status: pre-alpha, nothing renders yet.** The data model and the parser are done:
`lottier-format` parses Lottie JSON into a validated model with a report of the features a file
uses, and `lottier info <file>` describes a file. `lottier-geom` has the geometry (M2): paths,
flattening, trimming, the Lottie shape builders, stroking and dashing. `lottier-raster` has the
rasterizer (M3): anti-aliased coverage, solid and gradient paint into premultiplied RGBA8 or
BGRA8 buffers, masks, offscreen layers, blend modes and track mattes, with SIMD for the hottest
blends. Whole animation frames render from M4.

See [planning.md](planning.md) for goals, architecture, feature scope and milestones.

## Parse speed and memory

On 500 public Lottie files that all three parsers load, Lottier takes 2.5x less time than
[rlottie](https://github.com/Samsung/rlottie) in total and 1.8x less than
[tlottie](https://github.com/dkaraush/tlottie), with 2.1x and 4.2x fewer heap allocations.

![Parse time, allocations and peak memory of Lottier, rlottie and tlottie](docs/images/parse-final.svg)

The three do different amounts of work: rlottie also decodes embedded images and builds its
render tree, and tlottie reads only shapes. Not every file is faster: Lottier is slower than rlottie
on 38 of the 500 and slower than tlottie on 172, mostly files with text, effects or images, which
tlottie skips. Method, machine and all numbers: [docs/benchmarks.md](docs/benchmarks.md). To
repeat it: `cargo xtask bench-compare`.

## Licence

MIT, see [LICENSE](LICENSE). Credits for adapted third-party work are in
[THIRD_PARTY.md](THIRD_PARTY.md).
