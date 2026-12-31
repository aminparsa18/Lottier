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

Not published to crates.io; prebuilt libraries come with GitHub releases. MIT licence.
