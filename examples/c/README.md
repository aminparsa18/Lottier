# C example

`render.c` renders one frame of a Lottie file to a PPM image through Lottier's C API
(`crates/lottier-capi/include/lottier.h`), printing what the composition reports. It uses only
the C standard library besides `liblottier`.

Build the library first (from the repository root):

```sh
cargo build -p lottier-capi --release      # target/release: liblottier.{so,dylib,a}, lottier.dll(.lib)
```

Linux and macOS, against the shared library:

```sh
cc -std=c99 -Wall -Wextra -I crates/lottier-capi/include examples/c/render.c \
   -L target/release -llottier -Wl,-rpath,"$PWD/target/release" -o render
./render tests/fixtures/scene-image.json frame.ppm 10 256
```

Linux, against the static library (what CI runs under AddressSanitizer):

```sh
cc -std=c99 -fsanitize=address -g -I crates/lottier-capi/include examples/c/render.c \
   target/release/liblottier.a -lm -lpthread -ldl -o render
```

Windows (MSVC, from a developer prompt), against the DLL:

```bat
cl /W4 /I crates\lottier-capi\include examples\c\render.c target\release\lottier.dll.lib
copy target\release\lottier.dll .
render.exe tests\fixtures\scene-image.json frame.ppm 10 256
```

`render <animation> <out.ppm> [frame] [size]`: the frame defaults to the first, the size to
256 (square; the animation is fitted inside, centred). External images are read from beside the
animation by the resolver callback.
