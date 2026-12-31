# lottier-raster

The CPU rasterizer and compositor of [Lottier](https://github.com/aminparsa18/Lottier): exact
anti-aliased coverage as sparse spans, solid, gradient and image paints into premultiplied RGBA8
or BGRA8 buffers, mask operations on spans, offscreen layers with opacity, masks, blend modes
(normal, multiply, screen) and track mattes.

`unsafe` only in its SIMD module (SSE2, AVX2 and NEON blends, each tested equal to its scalar
version). `no_std` with `alloc`. MIT licence.
