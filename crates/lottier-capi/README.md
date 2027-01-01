# lottier-capi

The C API of [Lottier](https://github.com/aminparsa18/Lottier), a Lottie animation renderer:
`liblottier` (shared and static) and the header [`include/lottier.h`](include/lottier.h), made
by `cbindgen` from this crate's source (planning.md D51-D53).

```sh
cargo build -p lottier-capi --release
```

Opaque handles (`lottier_composition`, `lottier_player`, `lottier_dotlottie`,
`lottier_load_options`), status codes with an error the caller owns (no global state), external
images through a callback, rendering into the caller's RGBA8 or BGRA8 buffer with a dirty
rectangle. A composition may be shared between threads; a player is used by one at a time. The
example in [`examples/c`](../../examples/c) renders a frame to a PPM file.

After changing the API, regenerate the header (CI checks it):

```sh
cbindgen --config crates/lottier-capi/cbindgen.toml --crate lottier-capi \
  --output crates/lottier-capi/include/lottier.h
```

Features: `images` (the default) is `png`, `jpeg` and `webp`, the image decoders and about a
quarter of the library. Without one, an image in that format loads with a warning and draws
nothing: `--no-default-features --features png` keeps PNG only.

Android and iOS: `cargo xtask mobile` builds `jniLibs/<abi>/liblottier.so` (`arm64-v8a`,
`x86_64`; needs `ANDROID_NDK_HOME`) and, on macOS, `Lottier.xcframework` (with a module map for
Swift), PNG only, with the workspace's `mobile` profile: 1.03 MB for `arm64-v8a` against
1.6 MB for a release build with every decoder, at the same parse and render speed.

Not published to crates.io; prebuilt libraries, Android and iOS included, come with GitHub
releases. MIT licence.
