# 10. Premultiplied RGBA8 and BGRA8 surfaces

Date: 2026-12-26 (planning.md D16, was open decision O8). Status: accepted.

## Context

The caller hands Lottier a pixel buffer to render into (planning.md §3.6), so its format is part
of the public API and hard to change once bindings ship. Platforms disagree on the byte order:
browsers, wasm canvases and most image libraries use RGBA; Windows DIBs, Android bitmaps and
rlottie (ARGB32 premultiplied, stored B, G, R, A on little-endian machines) use BGRA. Compositing
is simplest and fastest on premultiplied colour, and every renderer we compare with blends that
way.

## Decision

`Surface` accepts two formats in M3: `Rgba8Premul` and `Bgra8Premul`, 8 bits per channel,
premultiplied alpha. Inside the rasterizer everything is premultiplied RGBA; the channel order is
applied only where pixels are loaded and stored, so the compositing loops (and their SIMD
versions) are the same for both. Colour maths runs on the stored (sRGB-encoded) values, as
browsers and so lottie-web blend.

## Consequences

- Callers on the common platforms render straight into their own buffers, with no conversion
  pass; rlottie users keep their buffer layout.
- Callers that need straight (unpremultiplied) alpha must convert; a helper can be added later
  without changing `Surface`.
- Other formats (16-bit, float, linear light) would be new `PixelFormat` variants, not a change
  to these two.
